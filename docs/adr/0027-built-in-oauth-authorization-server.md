# 27. Built-in OAuth authorization server

Date: 2026-12-04

## Status

Accepted

- Resolves: PBI-074, the IdP/topology decision for MCP OAuth in `docs/ops/connector-readiness.md`
- Builds on: ADR-0013 (MCP collection principals), ADR-0008 (opaque viewer identity)
- Does not change: API-key authentication (`MCP_API_KEYS_ENABLED`), the external-issuer
  resource-server mode, or Cloudflare Access protection of human routes

## Context

Artifact MCP is an OAuth 2.0 protected resource. `src/security/oauth.rs` verifies JWT access
tokens from an external issuer (`MCP_OAUTH_ISSUER`, `MCP_OAUTH_AUDIENCE`,
`MCP_OAUTH_JWKS_URL`). Production keeps that path off because no authorization server was
chosen (PBI-074).

OAuth-only MCP clients now need this server. The first is the AgentShelf Organization MCP
gateway, whose API-key path is being retired. The gateway acts for one AgentShelf user and needs:

- authorization code with PKCE and an exact redirect URI;
- RFC 8414 authorization-server metadata and the RFC 8707 `resource` parameter;
- RFC 7591 dynamic client registration (DCR) for public or confidential clients;
- `none`, `client_secret_post` or `client_secret_basic` client authentication;
- a stable subject, through OIDC `sub`, a userinfo endpoint or a token field;
- refresh-token rotation and RFC 7009 revocation.

Its metadata checks require HTTPS, endpoints on the issuer's registrable site and no redirects.
Later clients (claude.ai and ChatGPT connectors) need the same profile.

Every person who can approve a grant already signs in through Cloudflare Access. The server
already verifies the Access JWT and maps the email to one organization (`AccessViewerIdentity`).

## Options

| Option | Fit | Cost | Risk |
|---|---|---|---|
| A. External IdP (Cloudflare Access for SaaS, Auth0, Keycloak) | Needs DCR, `resource` binding and an `org` claim mapped from our own membership tables. Few hosted IdPs give all three without custom code. | A new service or paid tenant, plus claim mapping that duplicates `org_email_members`. | Org membership lives in two places and drifts. |
| B. Built-in authorization server (chosen) | Reuses the Access identity, org resolution and scope model already in the binary. | About 2,500 lines of Rust and one migration. | We own the security-critical code. The profile below keeps it small. |
| C. Keep API keys for OAuth-only clients | Does not work. The gateway and hosted connectors accept only OAuth. | None | Blocks the integration. |

## Decision

Add an optional authorization server to the existing binary. It is enabled only when
`MCP_OAUTH_AS_SIGNING_KEY` is set. When enabled, the resource-server configuration points at the
server itself, and the existing verifier (`OAuthAuthenticator`) checks every issued token.

### Profile

The profile is the smallest set that the gateway and the MCP authorization specification need.

| Item | Value |
|---|---|
| Issuer | `PUBLIC_BASE_URL` without a trailing slash. It must be an origin with no path. |
| Metadata | `/.well-known/oauth-authorization-server` (RFC 8414) and the existing RFC 9728 document |
| Endpoints | `/oauth/authorize`, `/oauth/token`, `/oauth/register`, `/oauth/revoke`, `/oauth/jwks`, `/oauth/userinfo` |
| Grants | `authorization_code` and `refresh_token` only |
| PKCE | Required, `S256` only |
| Response | `code` with `response_mode=query`. Every redirect carries `iss` (RFC 9207). |
| Client authentication | `none`, `client_secret_post`, `client_secret_basic` |
| Access token | ES256 JWT, `typ: at+jwt` (RFC 9068), default lifetime 600 s |
| Refresh token | Opaque, rotated on every use, 14-day idle lifetime, 30-day grant lifetime |
| Subject | Opaque per-person `sub`, returned by `/oauth/userinfo` and in the access token |

Out of scope: OpenID Connect (`id_token`, `openid` scope), implicit and password grants,
client credentials, device flow, PAR, DPoP, JWT client authentication, RFC 7592 client
management, token introspection, consent memory ("skip consent next time") and `audit:*` scopes.
Each can be added later without changing the stored format.

### Identity and organization

`/oauth/authorize` runs behind Cloudflare Access. It resolves the viewer with the same
`ViewerIdentity` port as every human route. An anonymous viewer gets no consent page.

- A non-admin viewer can only grant access to their own resolved organization.
- An administrator chooses one registered organization on the consent page. By default a token
  never carries the `admin` organization. This keeps a delegated token inside one tenant, so
  cross-organization access stays concealed (404) for OAuth callers.
- **All-organizations grants (opt-in).** With `MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS=1`, an
  administrator may instead choose "All organizations". The token then carries the `admin`
  organization, so it can read every tenant, as the administrator does in the gallery. It is
  capped to `MCP_OAUTH_AS_ADMIN_GRANT_SCOPES`, which defaults to `artifacts:read`; requested
  scopes outside the cap are dropped, and the choice is hidden when nothing requested is inside
  it. The request-time check rejects the token as soon as the person stops being an
  administrator, the switch is turned off, or the cap no longer covers the grant's scopes.
  `list_artifacts` for a built-in all-organizations grant lists every organization's artifacts;
  admin API keys and external-issuer `admin` tokens keep listing only the rows they published.
  Members cannot choose this option. The consent ticket records the scopes the page showed for
  this choice, and a cap change before submission needs fresh consent. When the cap includes a
  write scope, the page states that it covers every artifact in every organization.

### Policy changes revoke grants

A grant that fails the request-time check because of policy (organization, administrator status,
the all-organizations switch or cap) is revoked durably, so restoring the policy later never
revives it. At startup the server also revokes every all-organizations grant that the current
switch and cap no longer allow, before serving requests. The token endpoint applies the same
check before it writes a grant at code exchange, and before it spends a refresh token, so a
refused exchange or refresh writes nothing.
- Scopes are the intersection of the requested scopes and `artifacts:read`, `artifacts:publish`,
  `artifacts:review`, `artifacts:visibility` and `artifacts:delete`. A missing `scope` means
  `artifacts:read`. If nothing remains after the intersection, the request fails with
  `invalid_scope`.
- The token role is `reader` when the only scope is `artifacts:read`, otherwise `author`. Scope
  checks (`required_scope`) and the existing owner and organization rules both still apply.
- `list_shares` returns raw share tokens, which are reusable read credentials. It therefore needs
  `artifacts:visibility` (share management), not `artifacts:read`, for every OAuth token.
- The consent ticket records the organization the page showed. If a member's organization
  changes before they press Allow, the approval is refused and must start again.
- The subject is a random `oasub_` identifier stored once per email (`oauth_subjects`). It is
  the publisher `client_id` for anything the token publishes. Artifacts published through
  OAuth therefore belong to the person, not to the OAuth client, and keep the same owner when
  a client registers again.

### Request-time grant check

A JWT stays valid until it expires, so revocation alone would wait up to the token lifetime.
Each issued access token carries a grant ID (`gid`). The verifier looks the grant up on every
request and rejects the token when:

- the grant is revoked or past its absolute expiry;
- the person no longer resolves to the token's organization (non-admin), or no longer is an
  administrator (admin-chosen organization);
- an admin-chosen organization was deleted.

Revocation, reuse detection and membership changes take effect on the next request. The check
costs two indexed SQLite reads per MCP request.

### Offboarding

The server cannot read Cloudflare Access policy membership. It sees only the app's own
organization mapping (explicit members, registered domains, `ORG_EMAIL_DOMAINS`). Three controls
limit how long a person removed from Access keeps a connected app:

- Removing a person's explicit membership on the Administration page revokes their grants for
  that organization at once. With Access sync enabled, this is the same action that removes them
  from the Access policy.
- A grant lasts at most 30 days by default (`MCP_OAUTH_AS_GRANT_TTL_S`). Renewal needs a new
  consent behind Access, which re-checks the Access policy.
- A person removed only in Cloudflare Access, whose email still maps to the organization by
  domain, keeps an existing grant until it expires. Operators must also revoke that person's
  grants. The offboarding step is in `docs/ops/connector-readiness.md`.

### Token formats and storage

- **Signing key.** One P-256 private key in `MCP_OAUTH_AS_SIGNING_KEY`, using the same encoding
  as `WEB_PUSH_VAPID_PRIVATE_KEY` (base64url, 32-byte scalar). It is a deployment secret, like
  `WEBHOOK_ENC_KEY` and the VAPID key, and never enters the database. The `kid` is the RFC 7638
  thumbprint of the public key. Signatures use the RustCrypto `p256` crate (ECDSA with RFC 6979
  nonces), which the binary already uses for Web Push. Verification uses the existing
  `jsonwebtoken` path.
- **Rotation.** Move the current key to `MCP_OAUTH_AS_PREVIOUS_SIGNING_KEYS` and set a new
  current key. Previous keys are published in the JWKS and accepted for verification, never
  used to sign. Remove a previous key after the access-token lifetime has passed. Refresh
  tokens do not depend on the signing key, so rotation does not disconnect clients.
- **Opaque secrets.** Authorization codes, refresh tokens, client secrets and consent tickets
  are 256-bit random values. Only their SHA-256 hashes are stored, as publisher API keys are.
  A database read cannot recover a usable credential.
- **Form tokens.** The grants page protects each revoke form with an HMAC derived from the
  signing key by HKDF-SHA-256, bound to the viewer's email and the grant ID.

### Threat model

| Threat | Control |
|---|---|
| Stolen authorization code | PKCE S256 is required; the code lives 120 s and is single use. A second redemption revokes the grant issued from it (RFC 6749 §4.1.2). |
| Open redirect or code injection through `redirect_uri` | Exact string match against the registered URIs. A bad client or redirect URI shows an error page and never redirects. Registration accepts HTTPS URIs and loopback HTTP URIs (RFC 8252) without fragments. `MCP_OAUTH_AS_REDIRECT_ORIGINS` can restrict registration to named origins. |
| Mix-up attack | The callback carries `iss`, and metadata advertises `authorization_response_iss_parameter_supported`. |
| Consent phishing by a registered client | The consent page shows the redirect origin next to the untrusted client name, marks the client as self-registered, and lists every scope and the organization. In production, set `MCP_OAUTH_AS_REDIRECT_ORIGINS`. |
| Cross-site consent submission | The consent form posts a single-use 10-minute ticket bound to the viewer's email. The CSRF gate also requires same-origin fetch metadata or `Origin`. The page sets `frame-ancestors 'none'`. |
| Token used at another resource | `resource` must equal the MCP resource URI and becomes `aud`. The verifier requires the exact audience. |
| Stolen refresh token | Rotation on every use. Presenting a used refresh token revokes the whole grant and its tokens. |
| Revoked person keeps access | The request-time grant check above. |
| Cross-tenant access | One organization per token by default. The `admin` organization only through the opt-in all-organizations grant, read-only by default, re-checked against admin status and the switch on every request. Existing concealed-404 policy applies unchanged. |
| A leaked all-organizations connection | Off by default. When enabled, capped to `artifacts:read` unless the operator widens the cap; ends when the switch is turned off or the person stops being an administrator; listed on the grants page as "All organizations". |
| Unauthenticated registration flood | Ingress admission rate-limits `POST /oauth/*` per source as mutations. Bodies are capped at 16 KiB and read under the ingress body deadline, so a stalled upload cannot hold a mutation permit. The capacity check and insert run in one transaction. Clients with no grant are pruned after 24 hours, finished grants after 30 days, expired refresh tokens at once, and registration stops at 10,000 clients. |
| Stolen code presented by another client | Code consumption is bound to the authenticated client inside the transaction. Another client's attempt changes nothing and cannot revoke the grant. |
| Signing-key disclosure | The key is a deployment secret outside the database. Rotate it as described above, and revoke grants if a compromise is suspected. |
| Token leakage in logs | Tokens and secrets use redacting types and are never logged. Responses set `Cache-Control: no-store`. |

### Cloudflare Access topology

`/oauth/authorize` and `/settings/oauth` stay behind Access, because they need the person's
identity. Machine endpoints must be reachable without Access, as `/mcp` already is. Their
bypass list is in `docs/DEPLOY-CLOUDFLARE.md`.

## Consequences

- PBI-074 is resolved: production can enable MCP OAuth with no external IdP.
- The server now holds a signing key and grant state. Backups include the new tables. Losing the
  key invalidates outstanding access tokens only, because refresh tokens are opaque.
- Each MCP request with a built-in token adds two SQLite reads.
- Members manage their grants at `/settings/oauth`.
- The external-issuer mode keeps working. The two modes are exclusive: when the built-in server
  is enabled, any explicitly set `MCP_OAUTH_ISSUER`, `MCP_OAUTH_AUDIENCE` and
  `MCP_OAUTH_JWKS_URL` must equal the derived values.
