// Executed by the installed Node in an isolated acceptance directory.
import { strict as assert } from "node:assert";
import { createHash } from "node:crypto";
import { dirname, join } from "node:path";
import { readFileSync } from "node:fs";

const root = dirname(process.execPath);
const manifest = JSON.parse(readFileSync(join(root, "manifest.json"), "utf8"));
assert.equal(process.arch, manifest.arch);
assert.equal(process.versions.node, manifest.node);
if (process.argv[2] === "verify") {
  for (const [file, expected] of Object.entries(manifest.files)) {
    const bytes = readFileSync(join(root, file));
    assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, file);
  }
  console.log("Verified " + Object.keys(manifest.files).length + " installed runtime files");
} else {
  const { DatabaseSync } = await import("node:sqlite");
  const db = new DatabaseSync(join(process.argv[3], "history/index.sqlite3"), { allowExtension: false });
  if (process.argv[2] === "conflict") {
    db.exec("CREATE INDEX recent_sessions ON sessions(updated_at)");
  } else if (process.argv[2] === "repair") {
    assert.equal(db.prepare("PRAGMA user_version").get().user_version, 1);
    db.exec("DROP INDEX recent_sessions");
  } else if (process.argv[2] === "legacy") {
    // Only the synthetic fixture has this shape. Reproduce T09's exact schema and Pi tree.
    assert.equal(db.prepare("SELECT count(*) n FROM sessions").get().n, 1);
    assert.equal(db.prepare("SELECT model FROM sessions").get().model, "sdk-fixture");
    db.exec("BEGIN; DROP INDEX recent_sessions; PRAGMA user_version=1; COMMIT");
  } else {
    assert.equal(process.argv[2], "upgraded");
    assert.equal(db.prepare("PRAGMA user_version").get().user_version, 2);
    assert.equal(db.prepare("PRAGMA integrity_check").get().integrity_check, "ok");
  }
  db.close();
}
