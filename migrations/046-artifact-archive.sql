-- NULL is in the library. A time is in the archive, out of lists but still open by link.
ALTER TABLE artifacts ADD COLUMN archived_at TEXT;
