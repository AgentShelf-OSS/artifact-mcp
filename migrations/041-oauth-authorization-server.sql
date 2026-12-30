-- ADR-0027: built-in OAuth authorization server. Every credential column stores a SHA-256 hex
-- hash; no table holds a usable code, refresh token, client secret or consent ticket.
CREATE TABLE IF NOT EXISTS oauth_clients (
  client_id TEXT PRIMARY KEY,
  secret_hash TEXT,
  auth_method TEXT NOT NULL CHECK (auth_method IN ('none', 'client_secret_post', 'client_secret_basic')),
  client_name TEXT NOT NULL,
  redirect_uris TEXT NOT NULL,
  grant_types TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  CHECK ((auth_method = 'none') = (secret_hash IS NULL))
);
CREATE TABLE IF NOT EXISTS oauth_subjects (
  email TEXT PRIMARY KEY COLLATE NOCASE,
  subject TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS oauth_consent_requests (
  ticket_hash TEXT PRIMARY KEY,
  email TEXT NOT NULL COLLATE NOCASE,
  client_id TEXT NOT NULL REFERENCES oauth_clients(client_id) ON DELETE CASCADE,
  redirect_uri TEXT NOT NULL,
  scope TEXT NOT NULL,
  state TEXT,
  code_challenge TEXT NOT NULL,
  resource TEXT NOT NULL,
  org TEXT,
  admin_mode INTEGER NOT NULL CHECK (admin_mode IN (0, 1)),
  all_orgs_scope TEXT,
  expires_at INTEGER NOT NULL,
  CHECK ((admin_mode = 1) = (org IS NULL))
);
CREATE INDEX IF NOT EXISTS oauth_consent_requests_expiry ON oauth_consent_requests(expires_at);
CREATE TABLE IF NOT EXISTS oauth_grants (
  grant_id TEXT PRIMARY KEY,
  client_id TEXT NOT NULL REFERENCES oauth_clients(client_id) ON DELETE CASCADE,
  subject TEXT NOT NULL,
  email TEXT NOT NULL COLLATE NOCASE,
  org TEXT NOT NULL,
  admin_chosen INTEGER NOT NULL CHECK (admin_chosen IN (0, 1)),
  role TEXT NOT NULL CHECK (role IN ('reader', 'author')),
  scope TEXT NOT NULL,
  resource TEXT NOT NULL,
  refresh_allowed INTEGER NOT NULL CHECK (refresh_allowed IN (0, 1)),
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  last_used_at INTEGER,
  revoked_at INTEGER,
  revoked_reason TEXT
);
CREATE INDEX IF NOT EXISTS oauth_grants_email ON oauth_grants(email);
CREATE INDEX IF NOT EXISTS oauth_grants_client ON oauth_grants(client_id);
CREATE TABLE IF NOT EXISTS oauth_authorization_codes (
  code_hash TEXT PRIMARY KEY,
  client_id TEXT NOT NULL REFERENCES oauth_clients(client_id) ON DELETE CASCADE,
  redirect_uri TEXT NOT NULL,
  code_challenge TEXT NOT NULL,
  resource TEXT NOT NULL,
  scope TEXT NOT NULL,
  subject TEXT NOT NULL,
  email TEXT NOT NULL COLLATE NOCASE,
  org TEXT NOT NULL,
  admin_chosen INTEGER NOT NULL CHECK (admin_chosen IN (0, 1)),
  role TEXT NOT NULL CHECK (role IN ('reader', 'author')),
  expires_at INTEGER NOT NULL,
  consumed_at INTEGER,
  replayed_at INTEGER,
  grant_id TEXT REFERENCES oauth_grants(grant_id) ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS oauth_authorization_codes_expiry ON oauth_authorization_codes(expires_at);
CREATE TABLE IF NOT EXISTS oauth_refresh_tokens (
  token_hash TEXT PRIMARY KEY,
  grant_id TEXT NOT NULL REFERENCES oauth_grants(grant_id) ON DELETE CASCADE,
  expires_at INTEGER NOT NULL,
  used_at INTEGER
);
CREATE INDEX IF NOT EXISTS oauth_refresh_tokens_grant ON oauth_refresh_tokens(grant_id);
