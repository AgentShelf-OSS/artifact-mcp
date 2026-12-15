ALTER TABLE gallery_preferences ADD COLUMN workspace_layout TEXT NOT NULL DEFAULT 'library'
  CHECK (workspace_layout IN ('library', 'studio'));
ALTER TABLE gallery_preferences ADD COLUMN library_theme TEXT
  CHECK (library_theme IN ('light', 'dark'));
ALTER TABLE gallery_preferences ADD COLUMN studio_theme TEXT
  CHECK (studio_theme IN ('light', 'dark'));
ALTER TABLE gallery_preferences ADD COLUMN studio_discovery_dismissed INTEGER NOT NULL DEFAULT 0
  CHECK (studio_discovery_dismissed IN (0, 1));
