-- Additive v1 extension. T07 operations with no evidence cannot be adopted.
CREATE TABLE IF NOT EXISTS file_evidence (
  operation_id TEXT PRIMARY KEY NOT NULL REFERENCES file_ops(operation_id) ON DELETE CASCADE,
  approval_id TEXT UNIQUE NOT NULL REFERENCES approvals(id) ON DELETE CASCADE,
  root_identity TEXT NOT NULL,
  parent_identity TEXT NOT NULL,
  relative_path TEXT NOT NULL,
  temp_name TEXT NOT NULL,
  staged_identity TEXT
) STRICT;

CREATE TABLE IF NOT EXISTS file_reviews (
  operation_id TEXT PRIMARY KEY NOT NULL REFERENCES file_ops(operation_id) ON DELETE CASCADE,
  reason TEXT NOT NULL,
  acknowledged_at TEXT
) STRICT;

CREATE VIEW IF NOT EXISTS unresolved_files AS
  SELECT f.operation_id, f.run_id, s.id session_id, s.workspace_id, f.phase, f.checked_at
  FROM file_ops f JOIN runs r ON r.id=f.run_id JOIN sessions s ON s.id=r.session_id
  WHERE f.checked_at IS NULL OR f.phase NOT IN
    ('unchanged','verified','target_present','original_present','acknowledged');
