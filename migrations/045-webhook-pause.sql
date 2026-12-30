-- While paused the normal event list is empty. Resume restores this selection.
ALTER TABLE org_webhooks ADD COLUMN paused_events TEXT;
