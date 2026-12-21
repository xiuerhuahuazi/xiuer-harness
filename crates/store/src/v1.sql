CREATE TABLE workspaces (
  id TEXT PRIMARY KEY NOT NULL,
  root TEXT NOT NULL,
  identity TEXT NOT NULL,
  name TEXT NOT NULL,
  opened_at TEXT NOT NULL,
  UNIQUE(root, identity)
) STRICT;

CREATE TABLE sessions (
  id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=32 AND id NOT GLOB '*[^0-9a-f]*'),
  workspace_id TEXT NOT NULL REFERENCES workspaces(id),
  pi_id TEXT UNIQUE NOT NULL CHECK(length(pi_id)=32 AND pi_id NOT GLOB '*[^0-9a-f]*'),
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  mode TEXT NOT NULL DEFAULT 'read' CHECK(mode='read'),
  revision INTEGER NOT NULL DEFAULT 0,
  has_history INTEGER NOT NULL DEFAULT 0,
  deleting INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE runs (
  id TEXT PRIMARY KEY NOT NULL,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  client_request_id TEXT NOT NULL,
  input_digest BLOB NOT NULL,
  epoch TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('starting','running','cancelling','interrupted','failed','cancelled','completed')),
  stop_requested INTEGER NOT NULL DEFAULT 0,
  error_code TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE(session_id,client_request_id)
) STRICT;

-- Reserve the review boundary before T08 starts producing operation records.
CREATE TABLE file_ops (
  operation_id TEXT PRIMARY KEY NOT NULL,
  run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
  phase TEXT NOT NULL,
  checked_at TEXT
) STRICT;

CREATE INDEX sessions_by_workspace ON sessions(workspace_id,updated_at);
CREATE INDEX runs_by_session ON runs(session_id,created_at);
CREATE INDEX operations_by_run ON file_ops(run_id);
PRAGMA user_version=1;
