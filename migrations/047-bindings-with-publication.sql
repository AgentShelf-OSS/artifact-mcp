-- The binding manifest that a running publication applies when it completes (ADR-0029). NULL when
-- the publication does not change bindings.
ALTER TABLE artifact_durability_intents ADD COLUMN bindings TEXT;
-- The artifact revision that the current manifest was published with. Viewers that loaded an older
-- revision are stale. 0 when the manifest was never published together with content.
ALTER TABLE artifact_data_bindings ADD COLUMN min_revision INTEGER NOT NULL DEFAULT 0;
