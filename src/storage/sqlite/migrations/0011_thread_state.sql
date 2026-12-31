ALTER TABLE nodes ADD COLUMN thread_status TEXT CHECK (thread_status IN ('open', 'closed'));
ALTER TABLE nodes ADD COLUMN thread_stated_at INTEGER CHECK ((thread_status IS NULL) = (thread_stated_at IS NULL));
