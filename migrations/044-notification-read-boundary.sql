-- Existing watermarks include the entire second. New ones record the IDs already
-- present in that second, so later inserts are visible even with a tied timestamp.
ALTER TABLE notification_reads ADD COLUMN seen_ids TEXT;
