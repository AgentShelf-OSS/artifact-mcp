# Configuration reference

Artifact MCP reads configuration from environment variables. Copy `.env.example` to `.env` for a
local Docker installation. Keep production secrets in the secret store used by your deployment,
not in the repository.

The [getting started guide](../GETTING_STARTED.md) identifies the smallest local configuration and
the additional values required behind Cloudflare Access.

## Publishing credentials

Set `ARTIFACT_DATA_SOURCES_FILE` to an operator-owned JSON file to enable named live-data sources.
An unset value leaves sources disabled. Invalid configuration prevents startup. The file contains
source definitions and references to credential environment variables, never resolved credentials.
See [live-data setup](live-data.md) and the [PR Watch example](../ops/data-sources.pr-watch.example.json).

Live viewer streams are capacity-bounded with three positive-integer settings, each at most
1024: `LIVE_DATA_MAX_STREAMS` (default 64), `LIVE_DATA_MAX_STREAMS_PER_ORG` (default 16),
and `LIVE_DATA_MAX_STREAMS_PER_VIEWER` (default 4). A per-organization value cannot exceed the
total and a per-viewer value cannot exceed the per-organization value. Setting one explicitly
above its parent prevents startup; a default above its parent is lowered to the parent instead.

| Variable | Purpose |
|---|---|
| `ARTIFACT_API_KEYS` | Bootstrap keys in comma-separated `clientId:org:secret` form. SQLite becomes authoritative after the first boot. |
| `MCP_API_KEYS_ENABLED` | Enables API-key compatibility. Defaults to `1`. Set it to `0` only with complete, verified OAuth configuration (an external issuer or the built-in authorization server). |
| `MCP_JSON_LIMIT` | Optional JSON-envelope size limit. The default remains above the configured bundle cap. |

## Security audit ledger

| Variable | Purpose |
|---|---|
| `AUDIT_LEDGER_HMAC_KEY` | HMAC key for the append-only security audit chain. Required for every startup: the server refuses to start without it. Canonical base64 encoding of exactly 32 random bytes. |

Generate it once and put the printed value in `.env`:

```bash
openssl rand -base64 32
```

Keep the key outside the database and its backups, and never change it: with a different key, the
server does not start on an existing database. Key rotation is not supported. See the
[audit ledger protocol](security-audit-ledger.md).

If startup reports that the audit ledger chain head cannot be verified with the configured
key, see [the audit ledger protocol](security-audit-ledger.md) for what the message means.

## OAuth

| Variable | Purpose |
|---|---|
| `MCP_OAUTH_ISSUER` | Exact expected token issuer, using HTTPS. Required with the audience and JWKS URL. |
| `MCP_OAUTH_AUDIENCE` | Expected resource audience. |
| `MCP_OAUTH_JWKS_URL` | HTTPS JSON Web Key Set endpoint for asymmetric token verification. Configure its final URL directly; redirects are rejected. |
| `MCP_OAUTH_ALLOW_LOOPBACK_HTTP` | Development exception. Defaults to `0`; exactly `1` permits HTTP only on parsed loopback hosts. |
| `MCP_OAUTH_ALLOWED_ALGS` | Allowed asymmetric JWT algorithms. Defaults to `RS256`. |
| `MCP_OAUTH_MAX_TOKEN_LIFETIME_S` | Maximum accepted access-token lifetime. Defaults to `3600`. |
| `MCP_OAUTH_CLOCK_TOLERANCE_S` | Clock tolerance for token checks. Defaults to `30`. |

The server requires HTTPS for both the issuer and verification-key URL. These URLs must not
contain credentials or fragments. Verification-key retrieval rejects every redirect, including
HTTPS-to-HTTPS redirects, so a redirect cannot downgrade the connection to HTTP. Direct HTTPS
retrieval retains the existing key cache and rotation behavior.

For an intentional local HTTP development setup, explicitly set
`MCP_OAUTH_ALLOW_LOOPBACK_HTTP=1` alongside the complete issuer, audience, and JWKS configuration.
The exception permits exactly the parsed hostname `localhost`, IPv4 loopback addresses in
`127.0.0.0/8`, and IPv6 loopback `::1`. It rejects LAN addresses and lookalikes such as
`localhost.example.com`. Keep the exception disabled in production.

When upgrading an existing HTTP configuration, move both endpoints to HTTPS before restarting.
Local development may instead opt into the loopback exception. If a JWKS URL redirects, replace
it with the final HTTPS endpoint. Keep `MCP_OAUTH_ISSUER` equal to the token's exact `iss` claim;
changing its scheme also requires the authorization server to issue that value. Deployments
without the OAuth triple continue to use API keys without this setting.

OAuth tokens must contain `sub` or `client_id`, `org`, integer `iat` and `exp` values, and an
explicit `scope` string or `scp` string or array. Artifact MCP recognizes these scopes:

- `artifacts:read`
- `artifacts:publish`
- `artifacts:review`
- `artifacts:visibility`
- `artifacts:delete`

Configured deployments publish RFC 9728 metadata at `/.well-known/oauth-protected-resource`.
Insufficient scope returns HTTP 403 with a `WWW-Authenticate` challenge that names the required
scope.

## Built-in OAuth authorization server

[ADR-0027](adr/0027-built-in-oauth-authorization-server.md) adds an optional authorization server,
so OAuth-only MCP clients (for example the AgentShelf Organization MCP gateway) can connect without
an external identity provider. It is off unless `MCP_OAUTH_AS_SIGNING_KEY` is set. API keys keep
working while it is on.

| Variable | Purpose |
|---|---|
| `MCP_OAUTH_AS_SIGNING_KEY` | Enables the server. A P-256 private key: the base64url (no padding) encoding of a 32-byte scalar, the same format as `WEB_PUSH_VAPID_PRIVATE_KEY`. Store it as a deployment secret. |
| `MCP_OAUTH_AS_PREVIOUS_SIGNING_KEYS` | Optional comma-separated retired keys. They are published in the JWKS and accepted for verification, never used to sign. |
| `MCP_OAUTH_AS_ACCESS_TOKEN_TTL_S` | Access-token lifetime. Defaults to `600`. At least `60`, and no more than `MCP_OAUTH_MAX_TOKEN_LIFETIME_S`. |
| `MCP_OAUTH_AS_REFRESH_TOKEN_TTL_S` | Idle lifetime of each refresh token. Defaults to `1209600` (14 days). |
| `MCP_OAUTH_AS_GRANT_TTL_S` | Absolute lifetime of a grant, after which the person must approve again behind Access. Defaults to `2592000` (30 days). |
| `MCP_OAUTH_AS_REDIRECT_ORIGINS` | Optional comma-separated origins, such as `https://agentshelf.example.com`. When set, dynamic registration accepts only redirect URIs on these origins. Set it in production. |
| `MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS` | `1` lets an administrator choose "All organizations" on the consent page. Defaults to `0`. Turning it off and restarting revokes every existing all-organizations grant permanently; turning it back on does not restore them. |
| `MCP_OAUTH_AS_ADMIN_GRANT_SCOPES` | The most an all-organizations grant may hold, as a comma- or space-separated list of `artifacts:*` scopes. Defaults to `artifacts:read`. Narrowing it and restarting permanently revokes grants that exceed it. Write scopes here apply to every artifact in every organization, including other people's. |

When the server is enabled:

- `PUBLIC_BASE_URL` must be an HTTPS origin with no path. It becomes the issuer. HTTP is accepted
  only for a loopback host with `MCP_OAUTH_ALLOW_LOOPBACK_HTTP=1`.
- The resource-server settings are derived: `MCP_OAUTH_ISSUER` is the issuer,
  `MCP_OAUTH_AUDIENCE` is `${issuer}/mcp`, `MCP_OAUTH_JWKS_URL` is `${issuer}/oauth/jwks`, and
  `MCP_OAUTH_ALLOWED_ALGS` is `ES256`. Leave them unset; an explicit value that differs is a
  startup error. Tokens are verified in process with the published keys.
- A viewer identity mode is required (Cloudflare Access JWT, or loopback header trust for
  development), because `/oauth/authorize` identifies the person approving the request.

Generate a signing key with any tool that produces 32 random bytes, for example:

```bash
python3 -c 'import secrets,base64;print(base64.urlsafe_b64encode(secrets.token_bytes(32)).rstrip(b"=").decode())'
```

To rotate the key, move the current value to `MCP_OAUTH_AS_PREVIOUS_SIGNING_KEYS`, set a new
`MCP_OAUTH_AS_SIGNING_KEY`, and restart. Remove the previous key after the access-token lifetime
has passed. Refresh tokens are opaque database records, so rotation does not disconnect clients.

The server publishes RFC 8414 metadata at `/.well-known/oauth-authorization-server` and serves:

| Endpoint | Purpose |
|---|---|
| `/oauth/authorize` | Authorization code with PKCE `S256` only. Shows a consent page with the client name, its redirect origin, the scopes and the organization. |
| `/oauth/token` | `authorization_code` and `refresh_token` grants. Client authentication is `client_secret_post`, `client_secret_basic` or `none`. |
| `/oauth/register` | RFC 7591 dynamic client registration. Redirect URIs must be HTTPS or loopback HTTP, without fragments, and match exactly at authorization time. |
| `/oauth/revoke` | RFC 7009 revocation of a refresh or access token; it ends the whole grant. |
| `/oauth/jwks` | The public signing keys. |
| `/oauth/userinfo` | Returns `{"sub": …}` for a live access token. |
| `/settings/oauth` | Signed-in people list and revoke their own connected apps. |

Issued tokens carry an opaque per-person `sub`, the OAuth `client_id`, the organization, the
granted `scope` and a grant ID. The resource server checks the grant on every request, so
revocation, refresh-token reuse and organization membership changes take effect immediately.
A member's token covers their own organization. An administrator chooses one registered
organization on the consent page or, when `MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS=1`, "All
organizations". That grant carries the `admin` organization, is capped to
`MCP_OAUTH_AS_ADMIN_GRANT_SCOPES` (read-only by default), and lists every organization's artifacts.
It stops working as soon as the person is no longer an administrator. The server
grants only `artifacts:*` scopes; `audit:*` scopes are never issued. A request without `scope`
receives `artifacts:read`. For every OAuth token, `list_shares` requires `artifacts:visibility`,
because it returns reusable share tokens. Removing a person's explicit membership revokes their
grants for that organization.

See [Built-in OAuth authorization server](DEPLOY-CLOUDFLARE.md#built-in-oauth-authorization-server)
for the Cloudflare Access paths that must bypass login.

## Viewer identity and public URLs

| Variable | Purpose |
|---|---|
| `PUBLIC_BASE_URL` | Canonical public URL used to generate links. Defaults to `http://localhost:3480`. |
| `CF_ACCESS_TEAM_DOMAIN` | Cloudflare Access team domain used for JWT verification. Configure it with `CF_ACCESS_AUD`. |
| `CF_ACCESS_AUD` | Expected Access application audience. |
| `REQUIRE_ACCESS_JWT` | Set to `1` to refuse startup unless both Access JWT values are present. |
| `ACCESS_CLOCK_TOLERANCE_S` | Access JWT clock tolerance in seconds. Defaults to `60`. Keep the host synchronized with NTP. |
| `TRUST_ACCESS_HEADERS` | Set to `1` only for loopback local development. It trusts a spoofable identity header. |
| `ADMIN_EMAILS` | Comma-separated administrator email addresses. |
| `ADMIN_EMAIL_DOMAINS` | Email domains whose verified members are administrators. |
| `ORG_EMAIL_DOMAINS` | Optional `domain:org` bootstrap mappings. The registry managed in Settings becomes authoritative. |

Viewer organization resolution checks configured administrators, explicit email mappings,
registered domains, `ORG_EMAIL_DOMAINS`, and finally the verified email domain. An explicit member
mapping assigns an already authenticated viewer to an organization. By default it does not change
Cloudflare Access or send an invitation. The server can optionally synchronize explicit
members as described below.

### Automatic explicit-email login access

When enabled, adding or removing a specific email, or deleting an organization, wakes a background
task that synchronizes the union of all organizations' explicit member emails to one dedicated
Cloudflare Access policy. It also reconciles on startup and every 60 seconds, repairing missed
updates and retrying failures. SQLite membership is the durable source of truth; local edits commit
even when Cloudflare is unavailable. Settings displays pending, synced, error, or disabled status.
The status covers the complete explicit-email list, not just the selected organization.

Cloudflare grants entry to the application. The application's organization checks continue to
control private artifact access. Domain and administrator policies are independent and untouched.
Removing an explicit member does not revoke access granted through another policy or through the
application's existing domain mapping. Cloudflare sessions are not explicitly revoked by this task.
Membership changes and edge-policy changes are not atomic; allow time for reconciliation and
Cloudflare propagation. A successful sync confirms the policy contents, not email delivery.

Configure this on the server:

| Variable | Meaning |
| --- | --- |
| `ACCESS_SYNC_ENABLED` | `1` enables synchronization; default `0`. |
| `ACCESS_SYNC_API_TOKEN` | Scoped Cloudflare API token with Access application/policy read and write permission for the selected account. Kept server-side and redacted in diagnostics. |
| `ACCESS_SYNC_ACCOUNT_ID` | Account containing the application. |
| `ACCESS_SYNC_APPLICATION_ID` | Access application protecting `PUBLIC_BASE_URL`'s hostname. |
| `ACCESS_SYNC_POLICY_ID` | Dedicated, non-reusable Allow policy named `Artifact member emails`. Its email list is fully managed by the app. |

Before enabling:

1. Create a dedicated application policy named `Artifact member emails`, action Allow, with exact
   email Include rules. Do not add domain rules, Require conditions, or unrelated exclusions to it.
   Do not reuse this policy on another application.
2. Configure the IDs and scoped token in the server's protected environment file. Do not copy a
   global Cloudflare API key into the application. Keep one active runtime managing this policy.
3. Enable sync and restart the Rust service. Verify Settings reports synced before testing a fresh
   email-code request. No invitation or code is sent automatically.
4. Remove redundant manual exact-email grants only after verifying synchronization. For example,
   the earlier `Book Club members` policy would otherwise continue granting those addresses login
   even after their removal from the managed list. Preserve independent domain and admin grants.

An empty membership list is represented by Include Everyone plus Exclude Everyone in the dedicated
policy, so it grants nobody access. Unexpected policy structure, target mismatches, or API failures
are reported as errors and retried without changing other policies. Disabling sync stops updates
and leaves the last Cloudflare policy in place; it does not revoke its grants. For rollback, disable
sync and manage that policy manually using a saved policy snapshot.

## Application and network

| Variable | Purpose |
|---|---|
| `APP_NAME` | Portal name. Defaults to `Artifact Index`. |
| `APP_BRAND` | Compact portal mark. Defaults to `A`. |
| `HOST_BIND` | Host publish address. Defaults to loopback-only `127.0.0.1`. |
| `TRUSTED_PROXY_CIDRS` | Optional Cloudflare or proxy CIDRs allowed to supply `CF-Connecting-IP`. The server ignores `X-Forwarded-For`. |
| `INGRESS_*` | Header, URI, body, JSON complexity, concurrency, render-queue, and token-bucket limits. `.env.example` contains the conservative defaults. |

Cloudflare Access protects the tunnel hostname, not an origin port reached directly. Keep the
origin on a private network or bind it to loopback. See [Cloudflare deployment](DEPLOY-CLOUDFLARE.md)
and [ingress controls](ops/ingress-controls.md).

## Content and retention limits

| Variable | Default | Purpose |
|---|---:|---|
| `MAX_ARTIFACT_BYTES` | 2 MB | Maximum self-contained artifact body. |
| `MAX_BUNDLE_BYTES` | 8 MB | Maximum total multi-file bundle size. |
| `MAX_BUNDLE_FILES` | 100 | Maximum number of files in one bundle. |
| `MAX_HISTORY` | 20 | Retained revisions per artifact. |
| `MAX_HISTORY_BYTES` | 50 MB | Maximum recorded total size of retained old revisions per artifact. The newest three old revisions always stay, even over the limit; a `MAX_HISTORY` below three wins. Applies after each update or restore, and removed revisions cannot be restored. |
| `FEEDBACK_MAX_BODY` | 4000 | Maximum feedback body length. |
| `STALE_GUARD` | `warn` | Stale-base guard mode for full-content updates: `warn`, `enforce`, or `off`. See ADR-0023. |
| `STALE_GUARD_MIN_SEGMENTS` | 20 | Minimum discarded segments before an update counts as stale. |
| `STALE_GUARD_MIN_SHARE` | 0.10 | Minimum share of the newer work that must be discarded, in (0, 1]. |

## Discord

| Variable | Purpose |
|---|---|
| `WEBHOOK_ENC_KEY` | A 32-byte base64 AES-256-GCM key for stored integration secrets. Existing Discord webhook URLs retain a plaintext fallback when it is unset. Organization bot credentials require it. |
| `DISCORD_BOT_TOKEN` | Process-only migration fallback for an organization with an existing pilot connection. Save an organization credential in Settings to retire it. |
| `DISCORD_INBOUND_ENABLED` | Operator switch for explicitly authorized two-way Discord Gateway consumption. Defaults to `0`. |

Generate `WEBHOOK_ENC_KEY` once and keep it with the deployment's protected credentials:

```bash
openssl rand -base64 32
```

When the key first appears, the server encrypts compatible plaintext webhook rows in place.
Encrypted and plaintext rows can coexist during rollout.

## Web Push reminders

Artifacts can schedule reminders that reach opted-in viewers as Web Push notifications, also when
the phone is locked ([ADR-0012](adr/0012-scheduled-reminders-via-web-push.md),
[contract](web-push-reminders.md)).

| Variable | Default | Purpose |
|---|---|---|
| `WEB_PUSH_VAPID_PRIVATE_KEY` | unset | base64url (no padding) of the raw 32-byte P-256 VAPID private key. Unset turns the feature off. |
| `WEB_PUSH_SUBJECT` | unset | `mailto:` or `https:` contact URL sent to push services. Required when the key is set. |
| `WEB_PUSH_ENDPOINT_HOSTS` | Google, Mozilla, Apple, and Microsoft push hosts | Comma-separated host allowlist for subscription endpoints. `*.example.com` matches subdomains only. |

The feature is enabled only when the key and subject are valid and `WEBHOOK_ENC_KEY` is also set,
because subscription endpoints are stored encrypted with that key. An invalid key, subject, or host
list stops startup. Generate a key pair with the server binary (with the container image:
`docker run --rm artifact-mcp:local web-push-keys`):

```bash
artifact-mcp web-push-keys
```

Put the printed `WEB_PUSH_VAPID_PRIVATE_KEY` line in the deployment's protected credentials. The
server derives the public key. Rotating the VAPID key, or `WEBHOOK_ENC_KEY`, makes every stored
subscription unusable; each viewer must turn notifications on again for each device.

On iPhone and iPad, Web Push needs iOS 16.4 or later and the site added to the Home Screen. The
viewer shell shows "Add to Home Screen to get notifications" in Safari outside Home Screen mode.

The service worker (`/sw.js`), the manifest (`/manifest.webmanifest`), and the icons (`/icons/*`)
contain no private data, and the application serves them without a viewer check. Browsers and iOS
can fetch the manifest and icons without cookies. If Home Screen icons or the app name fail to load
behind Cloudflare Access, add an Access bypass policy for `/manifest.webmanifest` and `/icons/*`.

Installing from an artifact page gives an app for that artifact only: it uses
`/{id}/manifest.webmanifest`, which needs a signed-in viewer of the artifact's organization. Do not
add `/{id}/manifest.webmanifest` to an Access bypass. On iOS, open the artifact page and use
**Share → Add to Home Screen**. Installing from the library gives the general "Artifacts" app. See
[Install one artifact as its own app](web-push-reminders.md#install-one-artifact-as-its-own-app).

### Rotate the webhook encryption key

Do not overwrite the old key while encrypted rows still need it.

1. While the old key is active, record each webhook's event subscriptions and copy its complete URL
   from Discord's integration settings. Artifact MCP only displays a mask.
2. Remove the event subscriptions from those registrations. Keep the registrations and old key in
   place while the durable-delivery queue drains. Follow the [replacement runbook](ops/discord-durable-delivery.md#replacing-a-discord-webhook-safely).
3. Delete the drained registrations in Settings. Stop the application and back up the data volume
   with the old key.
4. Generate and install the new key. Restart the application, recreate the webhooks, run the Test
   action, and restore their subscriptions.

This procedure creates a notification outage, but it does not strand queued work or write decrypted
URLs back to SQLite. A no-outage rotation would require a future dual-key migration.

## Persistent previews

| Variable | Purpose |
|---|---|
| `PREVIEW_RENDERER_URL` | Internal renderer base URL. Leave it unset for gallery placeholders and Discord text-only notifications. |
| `PREVIEW_RENDER_TIMEOUT_MS` | Renderer timeout. Defaults to `8000`. |
| `PREVIEW_VIEWPORT` | Standard preview size for notifications and MCP. Defaults to `1200x630`. Gallery cards use a separate `720x384` viewport. |
| `PREVIEW_MAX_PNG_BYTES` | Largest accepted and persisted renderer response. Defaults to `7500000`. |
| `PREVIEW_RENDERER_TOKEN` | Optional shared bearer token, sent as `authorization: Bearer <token>` with every render request. 32 to 4096 printable ASCII characters without spaces. Unset sends no header. |
| `PREVIEW_RENDERER_TOKEN_FILE` | Path of a file that holds the token instead, read once at startup; one trailing newline is removed. Setting both is a startup error. |

Enable the Compose profile after setting `PREVIEW_RENDERER_URL=http://artifact-preview:3000`:

```bash
docker compose --profile preview up -d --build
docker compose exec artifact-preview /usr/local/bin/artifact-preview smoke
```

The sidecar is the Rust `artifact-preview` binary driving a pinned Chrome for Testing
`chrome-headless-shell` over a DevTools pipe. Its own settings are `RENDER_TIMEOUT_MS` (default
`7000`, kept below `PREVIEW_RENDER_TIMEOUT_MS`), `CHROME_HEADLESS_SHELL` (the image sets it), and
`CHROME_SANDBOX` (default off; see below). See
[`preview-renderer/README.md`](../preview-renderer/README.md) for the full list, the isolation design,
and the browser upgrade procedure.

### Shared renderer token

The token is defence in depth: the internal-only network stays the main control. When the
renderer has the same value as `RENDER_TOKEN` (or `RENDER_TOKEN_FILE`), it answers
`401 {"error":"unauthorized"}` to a render request without the token. Compose passes the one
`PREVIEW_RENDERER_TOKEN` value from `.env` to both services, so set it there and recreate both
containers:

```bash
echo "PREVIEW_RENDERER_TOKEN=$(openssl rand -hex 32)" >> .env
docker compose --profile preview up -d
```

The server never logs the token, and `Debug` output redacts it. A renderer without a token ignores
the header, so for separate hosts, set the token on the server first and then on the renderer. A
render that fails (including a `401`) leaves the placeholder in place, as any renderer failure
does.

### Preview isolation

The sidecar renders untrusted HTML. Keep its container boundary intact:

- Run it as a non-root user with a read-only root filesystem.
- Drop Linux capabilities and retain `no-new-privileges` and the supplied seccomp profile.
- Keep it on the internal-only network with resource limits and browser request blocking.
- Do not publish its port, attach it to the tunnel, mount application data, or provide secrets
  other than the shared renderer token.

Compose leaves the renderer's `CHROME_SANDBOX` setting unset, so Chromium runs without its own
sandbox (`--no-sandbox`) and the container restrictions above are the boundary. Chromium's
sandbox needs unprivileged user namespaces inside the container. Docker's default seccomp profile
refuses the namespace flags to a container without `CAP_SYS_ADMIN`, and AppArmor can refuse them
on Ubuntu hosts. The supplied `seccomp_profile.json` itself allows them, but the sandbox has not
been tested in the container. A native host that allows user namespaces can set
`CHROME_SANDBOX=1`; see [`preview-renderer/README.md`](../preview-renderer/README.md#chromium-sandbox-chrome_sandbox).

Each single-file artifact can have two PNGs under `DATA_DIR/previews/<artifact-id>/`.
The standard preview is `<body_sha256>.png`. The gallery renders the page a second time
at a narrower width and stores `<body_sha256>.gallery720.png`. Include both files in
capacity planning and backups. Startup removes partial or orphaned previews and fills in
missing sizes at low priority. Cards can show the standard preview until the gallery image
is ready. Bundles use the placeholder in the current release.
If the sidecar is unavailable, publishing continues and notifications fall back to text.

[Return to the documentation index](README.md).

## Local narration

Narration adds a Listen player to authenticated artifact viewers. It is disabled
by default and requires a private speech worker. See the [worker setup and
ereader format](../ops/tts/README.md). Restart the service after changing these values.

| Variable | Purpose |
|---|---|
| `TTS_ENABLED` | Set to `1` to enable narration for authorized artifacts. |
| `TTS_ARTIFACT_IDS` | Optional comma-separated allowlist. A nonempty list also preserves legacy trial enablement when `TTS_ENABLED` is unset. Clear this list as well as setting `TTS_ENABLED=0` to disable narration. |
| `POCKET_TTS_VOICE_CATALOG` | Optional path to a Pocket voice catalog JSON file (ADR-0020): up to 400 voices with labels, gains and picker tags (gender, accent, style, source). It is re-read when the file changes; an invalid file is logged and ignored. |
| `TTS_WORKER_URL` | Private HTTP(S) base URL for the Kokoro worker. Never sent to the artifact. |
| `TTS_WORKER_TOKEN_FILE` | Path to the worker bearer token, readable by the artifact service account. Never include the token itself in HTML or environment settings. |
| `POCKET_TTS_WORKER_URL` | Optional private Pocket TTS worker URL. Adds 21 preset English Pocket voices. It can be the only configured worker. |
| `POCKET_TTS_WORKER_TOKEN_FILE` | Optional separate Pocket token file; defaults to `TTS_WORKER_TOKEN_FILE`. |
| `POCKET_TTS_EXTRA_VOICES` | Optional comma-separated Pocket voice entries: `id:Label[:gainDb]`. `id` uses lowercase letters, digits, and underscores; it cannot duplicate a built-in Pocket preset. Label is 1–40 printable characters without commas or colons. `gainDb` is optional and must be a decimal from `-12` to `12`. At most 32 entries are allowed. The worker must have a matching `id.safetensors` voice file. Invalid values stop startup. |
| `MOSS_TTS_WORKER_URL` | Optional private MOSS-TTS Nano ONNX worker URL. Adds its configured English voices alongside the other engines. |
| `MOSS_TTS_WORKER_TOKEN_FILE` | Optional separate MOSS worker token file; defaults to `TTS_WORKER_TOKEN_FILE`. |
| `TTS_WORKER_CONCURRENCY` | Concurrent requests allowed for each configured worker. Integer 1–8; defaults to `3`. Requests beyond the limit receive `429` and `Retry-After: 2`. |

See [Pocket deployment and comparison](../ops/pocket-tts/README.md).

Qwen3-TTS can be added with `QWEN_TTS_WORKER_URL` pointing to the
[authenticated adapter](../ops/qwen-tts/README.md). `QWEN_TTS_WORKER_TOKEN_FILE`
defaults to `TTS_WORKER_TOKEN_FILE`. Restart artifact-mcp after configuration changes.

Set `QWEN_TTS_CUSTOM_VOICES_ENABLED=1` only after the adapter’s CustomVoice model
is available. Set `QWEN_TTS_REFERENCE_VOICE_ENABLED=0` for preset-only deployments.
Qwen and Pocket use progressive PCM playback through `/speech/stream`; Kokoro and MOSS retain WAV playback.

MOSS-TTS Nano is an optional CPU-oriented WAV worker. Configure `MOSS_TTS_WORKER_URL`
only after its authenticated worker is running; the artifact server exposes the
worker's fixed English voice IDs when the URL and token are valid. MOSS does not
accept Qwen style instructions, and narration requests for its voices remain
bounded by the same 1,500-character and 4 MiB limits.

The viewer remembers the selected voice and playback speed locally in the browser.
E-reader paragraphs are split at sentence boundaries where supported, with a
bounded one-paragraph prefetch to reduce gaps between paragraphs. The player’s
Preview paragraph control uses the same current paragraph for quick voice and
style comparisons.

### Managed live-data connections

Administrators can manage additional sources at `/settings/connections`. These definitions
are stored in SQLite and load on startup. `ARTIFACT_DATA_SOURCES_FILE` still defines
operator-owned sources, which appear read-only. Source IDs must be unique across both
origins. Credential values remain environment configuration; administration stores only
`headers_env` reference names, and those names must start with `ARTIFACT_DATA_CREDENTIAL_`.
Operator-owned sources may reference any variable. See [connection management](live-data.md#manage-connections-in-administration)
for edits, health checks, binding impact, and API contracts.
