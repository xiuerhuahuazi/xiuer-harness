-- Additive v1 extension. Presence in workspaces alone never grants file access.
CREATE TABLE IF NOT EXISTS workspace_access (
  workspace_id TEXT PRIMARY KEY NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  identity TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS tool_calls (
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  call_id TEXT NOT NULL,
  name TEXT NOT NULL CHECK(name IN ('workspace_list','workspace_read','workspace_patch')),
  args_digest BLOB NOT NULL,
  relative_path TEXT,
  status TEXT NOT NULL CHECK(status IN ('running','completed','failed','cancelled','interrupted')),
  result_code TEXT,
  elapsed_ms INTEGER,
  entry_count INTEGER,
  truncated INTEGER,
  PRIMARY KEY (run_id,call_id)
) STRICT;

UPDATE tool_calls SET status='interrupted', result_code='RESTART' WHERE status='running';
