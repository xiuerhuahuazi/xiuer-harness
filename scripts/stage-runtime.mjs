// Run through npm so the production install uses the exact same npm CLI and cache.
import { execFileSync } from "node:child_process";
import {
  cpSync, existsSync, lstatSync, mkdtempSync, readFileSync,
  readdirSync, renameSync, rmSync, writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { createHash } from "node:crypto";
import { strict as assert } from "node:assert";

const json = path => JSON.parse(readFileSync(path, "utf8"));
const root = json("package.json");
const worker = "packages/pi-worker";
const spec = json(worker + "/package.json");
const windows = process.platform === "win32";
assert.equal(process.versions.node, root.engines.node);
assert.equal(process.arch, process.env.XIUER_TARGET_ARCH);
const node = windows ? "node.exe" : "node";
const license = join(dirname(process.execPath), windows ? "." : "..", "LICENSE");
const stage = mkdtempSync("target/stage-");
const runtime = join(stage, "runtime");
const copy = (file, dest = file) => cpSync(file, join(runtime, dest), { recursive: true });

try {
  // Reify only the worker's production graph. Never copy the developer's node_modules.
  for (const file of ["package.json", "package-lock.json", ...root.workspaces.map(p => p + "/package.json")]) {
    copy(file);
  }
  execFileSync(process.execPath, [process.env.npm_execpath, "ci", "--ignore-scripts", "--omit=dev",
    "--workspace", spec.name, "--no-audit", "--no-fund", "--no-bin-links", "--offline"],
    { cwd: runtime, stdio: "inherit" });
  const link = join(runtime, "node_modules", spec.name);
  assert(lstatSync(link).isSymbolicLink());
  rmSync(link, { recursive: true });
  rmSync(join(runtime, "apps"), { recursive: true });
  for (const file of ["package.json", "package-lock.json", "node_modules/.package-lock.json"]) {
    rmSync(join(runtime, file), { force: true });
  }
  for (const [name, version] of Object.entries(spec.dependencies)) {
    assert.equal(json(join(runtime, "node_modules", name, "package.json")).version, version);
  }
  copy(process.execPath, node);
  copy(license, "NODE-LICENSE.txt");
  copy("scripts/runtime.mjs", "runtime.mjs");
  copy("contracts/bridge.v1.schema.json");
  for (const name of ["history", "index", "mock", "network", "provider", "sdk", "wire"]) {
    copy(worker + "/dist/" + name + ".js");
  }
  // The manifest is for checking the installed copy against build output in A26.
  const files = {};
  for (const file of readdirSync(runtime, { recursive: true }).sort()) {
    const path = join(runtime, file);
    const stat = lstatSync(path);
    assert(!stat.isSymbolicLink(), "Unexpected runtime link");
    if (stat.isDirectory()) continue;
    assert(stat.isFile());
    if (/\.(?:map|d\.[cm]?ts)$/.test(path) ||
        (path.endsWith(".node") && !path.includes(process.platform + "-" + process.arch))) {
      rmSync(path);
      continue;
    }
    files[file.replaceAll("\\", "/")] = createHash("sha256").update(readFileSync(path)).digest("hex");
  }
  const manifest = { node: root.engines.node, arch: process.arch, files };
  writeFileSync(join(runtime, "manifest.json"), JSON.stringify(manifest));
  console.log("Staged " + Object.keys(files).length + " runtime files");
  const target = process.env.XIUER_STAGE;
  assert(target && /^runtime-[a-f0-9]{32}$/.test(target) && !existsSync(join("target", target)));
  renameSync(runtime, join("target", target));
} finally {
  rmSync(stage, { recursive: true, force: true });
}
