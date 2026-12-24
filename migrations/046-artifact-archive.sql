-- NULL is in the library. A time is in the archive, out of lists but still open by link.
ALTER TABLE artifacts ADD COLUMN archived_at TEXT;
-- Someone chose to keep it, so Tidy up leaves it alone for a while.
ALTER TABLE artifacts ADD COLUMN kept_at TEXT;
-- Administrator visits are not audience analytics, but they do show that an artifact is in use.
ALTER TABLE artifacts ADD COLUMN last_opened_at TEXT;
