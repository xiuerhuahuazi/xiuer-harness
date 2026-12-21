-- Only projects created by the host can be practice projects. A folder picker
-- selection, even one inside the OS temp folder, never inserts a grant here.
CREATE TABLE IF NOT EXISTS practice_projects (
  workspace_id TEXT PRIMARY KEY NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  identity TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS approvals (
  id TEXT PRIMARY KEY NOT NULL,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  call_id TEXT NOT NULL,
  window_id TEXT NOT NULL,
  target_identity TEXT NOT NULL,
  before_hash TEXT NOT NULL,
  after_hash TEXT NOT NULL,
  expires_at INTEGER NOT NULL,
  decision TEXT NOT NULL CHECK(decision IN
    ('pending','approved','rejected','expired','cancelled','superseded','conflict')),
  decided_at TEXT,
  operation_id TEXT UNIQUE,
  UNIQUE(run_id,call_id)
) STRICT;
UPDATE approvals SET decision='superseded',decided_at=CURRENT_TIMESTAMP WHERE decision='pending';
UPDATE file_ops SET phase='needs_review' WHERE phase='intent' AND operation_id IN
  (SELECT operation_id FROM approvals WHERE operation_id IS NOT NULL);
