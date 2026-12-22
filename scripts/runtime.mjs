// Release-only entry. Do not resolve missing packages from a parent directory,
// a global installation or the selected project, even when launched from there.
import { registerHooks } from "node:module";
import { readFileSync } from "node:fs";
import { isAbsolute, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL(".", import.meta.url));
const manifest = JSON.parse(readFileSync(new URL("manifest.json", import.meta.url), "utf8"));
if (process.arch !== manifest.arch || process.versions.node !== manifest.node) {
  throw new Error("RUNTIME_MISMATCH");
}
registerHooks({
  resolve(specifier, context, nextResolve) {
    const resolved = nextResolve(specifier, context);
    if (resolved.url.startsWith("node:")) return resolved;
    const path = relative(root, fileURLToPath(resolved.url));
    if (isAbsolute(path) || !Object.hasOwn(manifest.files, path.split(sep).join("/"))) {
      throw new Error("RUNTIME_INCOMPLETE");
    }
    return resolved;
  },
});

switch (process.argv[2]) {
  case "sdk": await import("./packages/pi-worker/dist/sdk.js"); break;
  case "mock": await import("./packages/pi-worker/dist/mock.js"); break;
  default: throw new Error("BAD_ENTRY");
}
