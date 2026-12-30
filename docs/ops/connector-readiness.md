# Artifact MCP connector-readiness checklist

Run this checklist for each connector release and attach the evidence to the release or rollout
ticket. A checked item needs a link to test output, configuration review, or an operational owner;
the checklist itself is not evidence.

## Historical release evidence (2026-07-29)

- Release candidate: cache-free `Dockerfile.rust` build, promoted only after the isolated Rust
  server passed the browser, protocol, parity, security, and operations gates below.
- Protocol: both MCP versions, discovery, resources, typed outputs, the review App, durable tasks,
  and the deliberately absent Skills extension are covered by the 472-test native suite and the
  black-box conformance replay.
- Authorization: the former 212-test Node suite, 472-test Rust suite, and 52-test cross-runtime
  Playwright suite covered admin/recorded-owner controls and concealed same-org/cross-org denials.
- Browser: the isolated Rust release candidate completed the admin and member release audit with
  zero console errors, page errors, or failed requests. The README screenshots are captures from
  that server using fictional organizations and artifacts.
- Operations: Rust formatting and Clippy, npm dependency audit, Compose validation,
  Prometheus rule validation, `/health`, `/metrics`, backup verification, rollback capture, and
  live legacy/modern MCP smoke results are recorded in the deployment log and GitHub issue
  closure comments.
- At that release, enterprise OAuth remained disabled in production pending the IdP/topology
  decision tracked by PBI-074. The optional OAuth implementation and its fail-closed behavior were
  tested, but the release did not claim a configured enterprise connector.

## PBI-074 decision (2026-12-04)

[ADR-0027](../adr/0027-built-in-oauth-authorization-server.md) resolves PBI-074 with a built-in
authorization server. People approve connections behind Cloudflare Access; machine endpoints
bypass Access; the existing resource-server verifier checks the issued tokens and their grant on
every request. The external-issuer mode remains available but is not used together with it.

## Protocol and discovery

- [ ] Both `2025-06-18` and `2026-07-28` conformance suites pass.
- [ ] `server/discover` reports the deployed server version, supported versions, cache scope, and
      only configured extensions.
- [ ] Modern `MCP-Protocol-Version`, `Mcp-Method`, and encoded `Mcp-Name` headers are validated
      against per-request metadata.
- [ ] Tools, resources, templates, typed outputs, and MCP App negotiation match the published
      schemas; legacy responses are unchanged.

## Authentication and authorization

- [ ] The protected-resource metadata URL is reachable from the connector.
- [ ] OAuth issuer, exact audience, JWKS URL, allowed algorithms, maximum token lifetime, and
      clock tolerance match the authorization-server configuration.
- [ ] Required scopes are least-privilege and a missing scope produces HTTP 403 plus the correct
      challenge.
- [ ] API-key compatibility is intentionally enabled or disabled and rollback credentials are
      tested.
- [ ] Admin-or-owner rules pass for visibility, sharing, and deletion; cross-org access remains
      concealed.
- [ ] For the built-in authorization server (ADR-0027): `MCP_OAUTH_AS_SIGNING_KEY` is stored as a
      deployment secret, `MCP_OAUTH_AS_REDIRECT_ORIGINS` names only the expected client origins,
      and the derived issuer equals the public origin byte for byte.
- [ ] `MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS` is `0` unless an administrator needs one connection
      across all organizations; if `1`, `MCP_OAUTH_AS_ADMIN_GRANT_SCOPES` is the narrowest set
      that works (default `artifacts:read`).
- [ ] The machine OAuth paths in `docs/DEPLOY-CLOUDFLARE.md` bypass Access, and
      `/oauth/authorize` plus `/settings/oauth` stay behind Access. Check with an unauthenticated
      `curl` that each bypassed path returns JSON, not an Access login page.
- [ ] A fresh connection completes discovery, registration, consent, token exchange, userinfo,
      one read-only tool call, refresh rotation and revocation, without token material in logs.
- [ ] A revoked grant, a reused refresh token and a replayed authorization code each make the
      next MCP request return 401.
- [ ] Offboarding: remove the person's explicit membership on the Administration page, which
      revokes their OAuth grants for that organization. If they reach the organization only by
      email domain, also revoke their grants with
      `UPDATE oauth_grants SET revoked_at = unixepoch(), revoked_reason = 'operator' WHERE email = '<email>' AND revoked_at IS NULL;`
      and `DELETE FROM oauth_refresh_tokens WHERE grant_id IN (SELECT grant_id FROM oauth_grants WHERE email = '<email>');`
      on the production database.

## Privacy and security

- [ ] MCP App CSP remains deny-by-default with no undeclared permissions.
- [ ] Artifact HTML stays inside the existing sandbox and is not copied into App HTML.
- [ ] Logs and metrics contain no tokens, Authorization headers, identities, organizations,
      artifact contents, raw arguments, raw resource URIs, or JSON-RPC ids.
- [ ] `/metrics` is reachable by Prometheus but excluded from the public `/mcp` bypass rule.
- [ ] Invalid auth, scope, protocol metadata, payload sizes, and output schemas fail closed.

## Testing and operations

- [ ] `cargo fmt --check`, clippy with warnings denied, the complete Rust suite, and the HTTP
      conformance suite pass.
- [ ] Browser QA passes for the MCP review App at desktop and mobile sizes with no console errors.
- [ ] Prometheus scrape succeeds and `ops/prometheus/artifact-mcp-alerts.yml` passes `promtool`.
- [ ] A success, authentication failure, authorization failure, validation failure, server
      failure, cancellation, and output-validation failure can be observed with safe dimensions.
- [ ] On-call ownership, support intake, status communication, and the observability runbook are
      linked from the rollout ticket.

## Rollout and rollback

- [ ] Deploy to a canary connector or tenant first and record baseline error/latency metrics.
- [ ] Confirm legacy traffic and modern traffic both remain healthy during the observation window.
- [ ] Record the previous image digest, database backup/restore point, and exact rollback command.
- [ ] Roll back on output-validation failure, sustained server errors, auth-wide failure, or a
      security/privacy regression.
- [ ] After rollback, verify `/health`, one legacy tool call, one modern discovery request, one
      scoped OAuth call, and metrics ingestion.
- [ ] To disable the built-in authorization server, unset `MCP_OAUTH_AS_SIGNING_KEY` and restart.
      Its endpoints then return 404, issued tokens stop verifying, and API keys keep working. The
      `oauth_*` tables can stay; they hold only hashes and grant metadata.
