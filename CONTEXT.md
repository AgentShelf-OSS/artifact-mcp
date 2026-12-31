# artifact-mcp context

This document is the domain and architecture source of truth for maintainers and coding agents. The README explains how to run the product; the decision records in `docs/adr/` explain why its major seams have their present shape.

## Purpose

artifact-mcp is a private, multi-tenant publishing gallery. Authorized AI agents publish HTML through MCP, and authenticated people browse only the artifacts belonging to their organization. An administrator can browse all organizations and manage publisher keys.

The application is a dependency-light modular monolith: one server process, one SQLite database, one artifact directory, and server-rendered HTML/CSS/JavaScript. The server is written in Rust. The Node compatibility twin was retired in ADR-0024.

## Domain language

- **Artifact** — published HTML content plus its metadata. Updates, patches, restores, metadata edits, and keyed republishing can change the artifact. Retained content revisions are immutable.
- **Single-page artifact** — an artifact whose body is one self-contained `.html` file.
- **Bundle** — an artifact whose body is a directory of relative-path files and one HTML entry file.
- **Artifact record** — the SQLite metadata row for an artifact.
- **Artifact key** — an optional, publisher-chosen name such as `project/topic` that is unique within one organization. Publishing again with the same key updates that artifact in place, under the `update_artifact` policy, instead of creating a duplicate. Deletion frees the key; a move to another organization removes it. See `docs/adr/0015-publish-upsert-by-artifact-key.md`.
- **Stale base** — a full-content update whose body was built from a revision older than the current one and would discard work added since then. The server finds the base by segment similarity with retained revisions, then warns, refuses, or ignores by `STALE_GUARD` mode; `discard_newer: true` overrides. See `docs/adr/0023-stale-base-guard.md`.
- **Artifact body** — the file or directory containing the artifact’s bytes.
- **Organization (org)** — the tenant key shared by publisher credentials, viewers, and artifacts.
- **Publisher** — an AI agent using a bearer key to call MCP tools. `client_id` identifies the key that published an artifact.
- **Viewer** — a person authenticated by Cloudflare Access. Their verified email resolves to one organization.
- **Administrator** — a viewer allowed to browse all organizations and create or revoke publisher keys. An admin publisher key may target an explicit organization.
- **Publisher key** — a revocable, per-organization upload credential. Only its hash is stored; the secret is displayed once.
- **OAuth grant** — a person's approval, on the consent page, for one OAuth client to act for them in one organization with named scopes. The built-in authorization server issues short-lived access tokens and rotating refresh tokens under a grant. Revoking the grant, reusing a refresh token, or replaying a code ends it. See `docs/adr/0027-built-in-oauth-authorization-server.md`.
- **OAuth subject** — the opaque `oasub_…` identifier for one person. It is the publisher `client_id` for anything a built-in OAuth token publishes, so those artifacts belong to the person, not to the client.
- **Reaction** — a viewer’s favorite flag and sentiment vote (`-1`, `0`, or `1`) for an artifact.
- **Gallery** — the organization-scoped artifact index.
- **Collection** — an organization-owned topic grouping that references existing artifacts. The gallery calls a collection a folder. An artifact can belong to several collections in its organization.
- **Collection membership** — a reference between a collection and an artifact. It does not copy the artifact or change its access, category, or content revision.
- **Library presentation** — the viewer's chosen display of collections: Reel Shelf, Contact Sheets, or Gallery Ribbons. All artifacts remains an ungrouped gallery presentation.
- **Gallery preference** — display choices belonging to the verified viewer, including presentation, preview size, artifact layout, collection order, and collapsed ribbons.
- **Workspace appearance** — the verified account's color theme for every page. It applies across organizations and leaves gallery presentation preferences independent. The API still accepts the former layout and per-layout themes, but the layout no longer changes a page.
- **Library and Studio** — the two page layouts. A page that lists artifacts uses Library; an open artifact uses Studio. Neither is a setting. Up to 900 px wide, Studio is a compact page: the artifact fills it under one bar and owns the only scroll area, and the More sheet holds the description and the controls that do not fit.
- **Viewer set** — the list an artifact was opened from: a folder, a search or a filtered library, in the order shown. It stays in that browser tab. The viewer's Back link, arrows, position and bottom strip follow it (the compact page keeps the arrows and position in the More sheet and has no strip); without one they follow the artifact's organization.
- **Viewer shell** — trusted application chrome around a sandboxed raw artifact.
- **Data source**: An API or producer channel belonging to one organization. It exposes named operations and subscriptions while keeping connection settings and credentials on the server.
- **Managed connection**: A data source whose configuration an administrator maintains in the Connections workspace.
- **Operator connection**: A data source whose configuration the deployment operator maintains. Administrators can inspect it but cannot change it in the Connections workspace.
- **Artifact binding**: An artifact's named grant to selected operations and subscriptions from a data source. One artifact can bind several sources.
- **Live data**: Runtime JSON snapshots and events delivered through the viewer shell. Its lifetime is separate from artifact HTML revisions and viewer state.
- **Streaming operation**: a live-data operation whose upstream answers newline-delimited JSON; the broker relays each line to the artifact as `data:chunk` before the final `data:result`. POST operations send typed JSON bodies. See ADR-0017.
- **Voice catalog**: the operator's Pocket voice list with tags (`POCKET_TTS_VOICE_CATALOG`), which drives the searchable Listen voice picker. See ADR-0020.
- **Artifact library**: `GET /api/library`, the viewer's visible artifacts grouped by organization (no hidden or archived uploads), used by native media libraries such as Android Auto. See ADR-0019.
- **Archive**: artifacts taken out of the library lists by a person (`archived_at`). Links still open them and folders remember them. Different from `hidden`, which only unlists. See ADR-0028.
- **Tidy up**: the library view that suggests finished-looking artifacts for the archive. Rules only suggest; a person archives or keeps. See ADR-0028.
- **Listen saved place**: the Listen checkpoint for one artifact (and bundle page). The browser keeps it in `localStorage`; for signed-in viewers it is also kept in viewer-scope state key `listen-place`, and the newer copy by `savedAt` wins. Native hosts with `media.progress` also receive Listen's position, chapters and failure reasons. See ADR-0022.
- **Native host**: the Artifact MCP Android app hosting the viewer. The shell detects it through an origin-scoped `ArtifactNative` channel and relays consented background location, car audio (including location-triggered audio) and notifications to the artifact. Browsers report `native:ready {available:false}`. See ADR-0018.
- **Viewer geolocation**: a one-shot position the viewer shell reads for its artifact after the viewer allows it for that artifact (once or always). Artifacts send `geo:request` and receive `geo:position` or `geo:error`. See ADR-0016.
- **Viewer state**: JSON values belonging to an artifact in a chosen viewer state scope. State survives artifact revisions. An artifact treats state as disabled when no viewer shell answers its `state:hello` within about one second.
- **Viewer state scope**: The audience for a state key. `org` shares the value with viewers who can access the artifact and is the default. `viewer` restricts the value to the authenticated person who owns it, including when that person is an administrator.
- **Viewer handle**: An opaque, stable viewer ID and a display name that an artifact can use for attribution. A handle does not grant access to another viewer's private state.
- **Reminder**: A named, scheduled notification for an artifact in `org` or `viewer` scope. Setting the key again replaces its time and text. When it fires, the server sends it by Web Push to opted-in viewers. An artifact can have at most 16 armed reminders.
- **Push subscription**: One browser or device that a viewer registered for Web Push. The endpoint is stored encrypted and must belong to an allowlisted push service. A viewer can have at most 10.
- **Push opt-in**: A viewer's per-artifact consent to receive that artifact's reminders. A reminder reaches a viewer only with an opt-in and at least one push subscription.
- **Raw delivery** — artifact bytes served from `/raw/:id` or `/raw/:id/*`.
- **Storage reconciliation** — inspection and recovery of interrupted staging/trash operations, plus reporting of missing or orphan bodies.

## Invariants

1. A non-admin publisher can only publish into the organization fixed by its key; an `org` argument cannot override it.
2. A non-admin viewer can only list, open, react to, or delete artifacts in their resolved organization.
3. Cross-organization reads are concealed as `404`, so artifact identifiers do not disclose tenant membership.
4. Raw artifact HTML is untrusted. Artifact HTML delivery through `src/http/artifact_response.rs` receives a CSP `sandbox` directive without `allow-same-origin`; the viewer iframe also omits `allow-same-origin`. Trusted application HTML does not receive this sandbox directive.
5. Bundle paths are relative, normalized, and traversal-guarded. Storage limits apply before publication completes.
6. An artifact record and body represent one lifecycle. Publication uses staging, deletion uses trash, reactions cascade on deletion, and startup reconciliation recovers interrupted moves where possible.
7. SQLite schema changes are ordered, transactional migrations recorded in `schema_migrations`.
8. MCP tool schemas are runtime contracts, not documentation only. Unknown, missing, or wrongly typed arguments produce JSON-RPC invalid-params errors.
9. Persistent data, secrets, repository metadata, and local planning files are excluded from Docker build contexts.
10. Artifact code is denied `fetch`, XHR, WebSocket, EventSource and beacons, and viewer state crosses the sandbox only through the shell bridge. This is not full network isolation: WebRTC, popups, form submission and requests to the allowed presentation hosts can still carry data out. Treat everything a broker gives an artifact as visible to its publisher. In the viewer shell the artifact frame cannot navigate to another origin. See the 2026-11-22 amendment to ADR-0003.
11. Viewer-scope rows are readable and writable only by their owner; the bridge exposes a viewer handle, never an email. Administrators have no cross-viewer access to this scope.
12. Live-data bindings can reference only sources belonging to the artifact's organization. Artifact code cannot select upstream URLs, headers, or credentials. Raw, historical, and public-share representations have no live-data capability.
13. Scene capture is an opt-in shell capability for an authenticated current single-page view of an exactly reviewed artifact revision. Raw, historical, bundle, and public-share views have no capture capability. The shell validates the current tab and crops to the reviewed scene before upload. See `docs/adr/0011-reviewed-scene-capture-via-viewer-shell.md`.

## Trust model

The authentication paths are:

- `POST /mcp` is bypassed by Cloudflare Access and authenticated by a publisher bearer key or a scoped OAuth access token. `src/security/oauth.rs` validates OAuth tokens; `src/http/routes/mcp/admission.rs` enforces tool scopes.
- Human routes are protected by Cloudflare Access. In production, `src/security/identity.rs` verifies the Access JWT before deriving viewer email, organization, and administrator status.
- The optional built-in OAuth authorization server (`src/security/oauth_server/`, routes in `src/http/routes/oauth.rs`) serves its machine endpoints outside Access and its consent page (`/oauth/authorize`) and grants page (`/settings/oauth`) behind Access. A built-in token is accepted only while its grant is live and the person still resolves to the token's organization.
- Operational audit routes `/audit/events` and `/audit/export` authenticate publisher bearer credentials in `src/http/routes/mcp/routes.rs`; `src/security/audit/query.rs` requires OAuth audit scopes and rejects legacy API keys.

The application shell is trusted code. Published artifact code is untrusted. CSP sandboxing gives raw HTML an opaque origin, including when it is opened directly, but the current deployment still delivers trusted and untrusted documents from one hostname. A separate artifact-delivery origin remains a defense-in-depth option; see ADR-0003.

## Module map

- `src/main.rs` — production composition entrypoint: configuration, adapters, startup reconciliation, health check, and listener.
- `src/lib.rs` — library root that declares the application modules and exports the router composition seam.
- `src/app.rs` — HTTP application module. `build_router()` takes `AppDeps` with production or test adapters and never binds a listener.
- `src/adapters/` — production implementations of the application ports, wired to stores and integrations.
- `src/data/` — tenant-scoped live-source registry, bindings, transport, events, and streams.
- `src/error.rs` — domain, HTTP, and JSON-RPC error mappings.
- `src/integrations/` — integration declarations for application services and provider adapters.
- `src/model/` — domain model declarations.
- `src/model/artifact_public_view.rs` — public metadata projection for MCP and HTTP; adapters explicitly select fields and preserve their wire order.
- `src/observability.rs` — privacy-safe, low-cardinality MCP telemetry.
- `src/ops/` — operator commands for backup, backup verification, and Web Push keys.
- `src/ports/` — object-safe application port interfaces.
- `src/startup/` — ordered startup stages for the production binary.
- `src/security/access.rs` — organization and administrator policy, including concealed-read decisions.
- `src/security/auth.rs` / `src/security/identity.rs` — publisher-key authentication and Cloudflare viewer identity. These are security-critical modules.
- `src/mcp/dispatch.rs` / `src/mcp/tool_defs.rs` / `src/mcp/validation.rs` — MCP method dispatch, declared tool schemas, and request validation.
- `src/config/` (entry `src/config/mod.rs`) — runtime configuration, including the upload and HTTP-envelope limits.
- `src/artifacts/` — artifact lifecycle module: publication, reads, deletion, and storage reconciliation.
- `src/persistence/db.rs` / `src/persistence/migrations.rs` — SQLite opening, the connection pool, and ordered schema evolution. The migration bodies live in `src/persistence/migrations/`, grouped by schema range. Some migrations load shared SQL from the top-level `migrations/` directory.
- `src/persistence/artifact_rows.rs` — shared artifact metadata columns and by-name SQLite row decoding for lifecycle and feedback queries.
- `src/persistence/keys.rs` / `src/persistence/reactions.rs` — publisher-key and reaction persistence.
- `src/persistence/state.rs`: viewer-state persistence, transactional revision checks, and per-artifact limits.
- `src/http/routes/state.rs`: authenticated viewer-state HTTP routes. The viewer shell (`assets/shell/01-state-broker.js`) brokers state messages, caches reads, and debounces writes.
- `src/ports/state.rs` / `src/persistence/viewer_state_service.rs`: the authorization-gated viewer-state interface and its shared-pool SQLite adapter.
- `src/http/artifact_response.rs` — raw-delivery response policy, including HTML sandbox headers. Viewer state does not alter raw, historical, or public-share response bodies. Those views have no shell; artifacts treat state as disabled if no `state:ready` arrives within about one second of `state:hello`.
- `src/render/portal.rs` / `src/render/settings.rs` with `templates/` — server-rendered gallery, viewer shell, not-found, and key-management pages.

The main real seam is `build_router()`: `src/main.rs` assembles the production adapters, while the HTTP tests in `tests/native/` provide deterministic adapters. Storage also exposes `ArtifactStore::new_for_test()` so lifecycle tests can use temporary SQLite and filesystem adapters.

## Supported workflows

### Publish

1. Authenticate the publisher key.
2. Validate the JSON-RPC call against the advertised tool schema.
3. Resolve the target organization from the key.
   With an artifact key that already names an artifact in that organization, apply the update policy and update that artifact in place instead (ADR-0015).
4. Write the artifact body to a staging path.
5. Insert the artifact record and rename the staged body to its final path.
6. Return the stable viewer URL.

### View and react

1. Verify the viewer identity and resolve its organization.
2. Apply artifact access policy before reading bytes or rendering metadata.
3. Render the viewer shell or deliver raw content with the appropriate headers.
4. Validate reaction input and upsert the viewer’s reaction.

### Delete

1. Apply publisher ownership or viewer organization/admin policy.
2. Move the artifact body to a transient trash path.
3. Delete the artifact record; SQLite cascades its reactions.
4. Remove trash after success, or restore it if database deletion fails.

### Start and recover

1. Open SQLite, enable foreign keys and WAL, and apply unapplied migrations.
2. Reconcile transient storage paths: recover bodies for live records and remove unreferenced staging/trash remnants.
3. Report unresolved missing or orphan bodies without deleting orphan content.

## Verification and operations

- `cargo test --workspace --all-targets --locked` runs the root server and `xtask` workspace tests, including persistence, MCP, and HTTP integration tests.
- `cargo test --manifest-path preview-renderer/Cargo.toml --locked` runs the renderer workspace tests. `cargo test --manifest-path browser-tests/Cargo.toml --locked` runs the browser tests in `chrome-headless-shell`; journey and reader targets also require `ARTIFACT_MCP_BIN`.
- Build with `docker compose build`; `.dockerignore` must prevent `.env` and `data/` from entering the image.
- Deployment is an owner-run operation; repository changes should not deploy automatically.
