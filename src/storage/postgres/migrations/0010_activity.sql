CREATE INDEX changes_hlc ON changes(hlc, seq);
ALTER TABLE device_tokens ADD COLUMN last_seen_at BIGINT;
ALTER TABLE device_tokens ADD COLUMN pull_cursor BIGINT CHECK (pull_cursor >= 0);
ALTER TABLE device_tokens ADD COLUMN device_id TEXT COLLATE "C" CHECK (length(device_id) BETWEEN 1 AND 64);
