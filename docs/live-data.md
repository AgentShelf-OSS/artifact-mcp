# Live data and PR Watch

Publish HTML once, then deliver current JSON data without rewriting the artifact. An artifact can
combine several APIs through named bindings. The authenticated viewer shell owns one event stream
and passes data into its sandboxed iframe. Artifact code keeps its opaque origin and cannot call
`fetch`, XHR or WebSocket. It can still send data out in other ways (see the 2026-11-22 amendment to
[ADR-0003](adr/0003-sandbox-untrusted-artifact-html.md)), so bind a source to an artifact only when
its publisher may see that data. See [ADR-0009](adr/0009-live-data-via-named-sources-and-shell-broker.md) and
[issue #58](https://github.com/AgentShelf-OSS/artifact-mcp/issues/58).

```mermaid
flowchart LR
  APIs[Configured HTTP APIs] --> Broker[Artifact MCP data broker]
  Producer -->|MCP snapshots and events|Broker
  Agent -->|MCP HTML and bindings|Broker
  Broker -->|Authenticated JSON and one event stream|Shell[Viewer shell]
  Shell -->|postMessage|HTML[Sandboxed artifact]
```

## Configure sources

Set `ARTIFACT_DATA_SOURCES_FILE` to a JSON file readable by the server. Copy the
[PR Watch source example](../ops/data-sources.pr-watch.example.json), set its `org` to the exact
organization that will own the artifact, and confirm the server can reach its `base_url`. For a
Docker installation with the existing `/data` volume, place the operator file in that volume and
set `ARTIFACT_DATA_SOURCES_FILE=/data/data-sources.json`. The server reads it at startup.

A data source belongs to one organization and defines named operations and subscriptions. HTTP
operations use GET requests with configured paths. Parameters are explicitly declared, validated,
and either inserted into a path placeholder or sent as query parameters. The browser cannot choose
a URL or pass arbitrary headers. Redirects are refused.

```json
{
  "sources": [{
    "id": "metrics-api",
    "org": "agentshelf",
    "kind": "http",
    "base_url": "https://api.example.com",
    "headers_env": { "Authorization": "METRICS_API_AUTHORIZATION" },
    "operations": {
      "summary": {
        "path": "/metrics",
        "params": { "days": { "type": "integer", "minimum": 1, "maximum": 90 } }
      }
    },
    "subscriptions": {
      "summary": { "transport": "poll", "operation": "summary", "interval_ms": 30000 }
    }
  }]
}
```

`headers_env` maps header names to environment variable names. Supply the complete header value,
such as a bearer authorization value, through the deployment's secret manager. Discovery and
viewer messages never expose those values or the source URL. Unset referenced variables fail
configuration validation.

Subscriptions support `sse`, `poll`, and `push`. SSE sources specify a path and the event names to
forward. Poll subscriptions periodically invoke an operation without required parameters. Each
subscription has an independent connection status and replay position. A failed upstream retries
without disconnecting other bindings.

### POST and streaming operations

An HTTP operation may set `"method": "POST"` to send its parameters as a typed JSON body instead of
a query string. POST operations allow up to 32 parameters and strings up to 16384 characters; the
serialized body may not exceed 64 KiB. An operation may also set `"stream": true` when its upstream
answers newline-delimited JSON (`application/x-ndjson`). Streaming operations may use a
`timeout_ms` up to 120000, and `max_bytes` bounds the whole stream. A pause of more than 30 seconds
between lines ends it. See [ADR-0017](adr/0017-broker-post-and-streaming-operations.md).

```json
"chat": {
  "path": "/chat/stream", "method": "POST", "stream": true, "timeout_ms": 70000,
  "params": {
    "session": { "type": "string", "required": true, "max_length": 64 },
    "msg": { "type": "string", "required": true, "max_length": 2000 }
  }
}
```

## Discover and bind through MCP

`list_data_sources` returns the caller's available sources, their public parameter definitions,
and subscription transports. An administrator may specify `org`. `get_data_bindings` reads an
artifact's manifest. `set_data_bindings` replaces that manifest after checking publisher write
permissions and source organization.

```json
{
  "id": "ARTIFACT_ID",
  "bindings": {
    "reviews": {
      "source": "pr-watch",
      "operations": ["status", "runs", "run_detail", "run_routes", "route_detail", "daily", "analytics"],
      "subscriptions": ["events"]
    },
    "metrics": {
      "source": "metrics-api",
      "operations": ["summary"],
      "subscriptions": ["summary"]
    }
  }
}
```

Administrators can manage persisted sources and artifact bindings in
[the Connections workspace](#manage-connections-in-administration). Operator-file sources
remain available as read-only entries.

Publish the HTML and the manifest in one call with `bindings` on `publish_artifact` or
`publish_bundle`, or with `update_artifact` for an existing artifact. The manifest is applied
together with the content or not at all, and the answer carries the `bindings` field as
`set_data_bindings` returns it. Omit `bindings` to keep the current manifest; `{}` removes all
bindings. An `update_artifact` with `bindings` and no content changes only the manifest.

```json
{
  "html": "<script>/* ... */</script>",
  "title": "PR Watch",
  "bindings": {
    "reviews": {
      "source": "pr-watch",
      "operations": ["status"],
      "subscriptions": ["events"]
    }
  }
}
```

Use `set_data_bindings` when the HTML does not change and open tabs can use the new manifest. A
publication without an `artifact_key` creates a new artifact each time, so use a key if you may have
to retry it. To make sure that nobody else changed the artifact, send `expected_revision` with
`update_artifact`.

Operators and administrators configure sources; a publisher chooses only among those sources.
At most eight bindings and sixteen concurrent subscriptions belong to an artifact connection.
Changing a binding's definition clears its producer data. Unchanged bindings retain their data.

## Use the artifact client

The current authenticated viewer injects `window.artifact.data` before artifact scripts. Wait for
its readiness result before showing connected content. Raw documents, public shares, retained
revisions, and exported files opened outside the viewer have no live-data capability; show a
disconnected state when the client is unavailable or reports `enabled: false`. An initial
`enabled: false` can also be the no-answer fallback described below, so register `onStatus`
before giving up on a connection.

```js
const client = window.artifact?.data;
const connection = client ? await client.ready : { enabled: false };
async function connect() {
  const status = await client.query("reviews", "status");
  renderStatus(status);
  const stop = client.subscribe("reviews", "events", event => {
    if (event.event === "data:status") renderConnection(event.data.state);
    else if (event.event === "data:resync") reloadStatus();
    else renderEvent(event.data);
  });
  // Do not call stop on pagehide: a page restored from the back/forward
  // cache keeps its subscriptions and the shell resumes the stream. Call
  // stop only when the artifact itself no longer wants the subscription.
}
if (!client) {
  showDisconnected();
} else if (connection.enabled) {
  await connect();
} else {
  // The shell may still answer late; connect when its state becomes enabled.
  showDisconnected();
  client.onStatus(({ state }) => {
    if (state === "enabled") void connect().catch(showDisconnected);
  });
}
```

`artifact.data.onStatus(callback)` reports the live state as `{ state, enabled, bindings }`.
The callback is called once, asynchronously, with the status at registration, and then once for
each change. It returns an unsubscribe function, which may be called repeatedly. A non-function
callback throws a `TypeError`, and a callback that throws does not affect other callbacks.

The states are `connecting` (no answer yet: `query` and `stream` wait, and subscriptions are
held), `enabled` (a valid `data:ready` with `enabled: true`; final), `disabled` (the shell
answered `enabled: false`; final, and a later `data:ready` does not change it), and
`unavailable` (no answer within about 1,100 ms: `ready` has already resolved to
`{ enabled: false, bindings: {} }`, `query` and `stream` reject at once with `data_unavailable`,
and held subscriptions get one `data:status` envelope with state `reconnecting` and stay
registered). A later valid `data:ready` from the shell moves `unavailable` to `enabled` or
`disabled`, so a page that showed a disconnected state after `ready` can connect when the state
becomes `enabled`.

For a streaming operation, `stream(binding, operation, params, onChunk, { signal })` calls `onChunk`
for each line as it arrives and resolves with the last line. Without the SDK, send `data:query` with
`stream: true`; the shell answers with `data:chunk { requestId, data }` messages and a final
`data:result` carrying the last chunk. Calling `query` on a streaming operation returns only its
last line.

`query(binding, operation, params, { signal })` returns the upstream JSON value and supports
cancellation with an AbortSignal. `subscribe(binding, subscription, callback)` returns an
unsubscribe function. Event envelopes contain `binding`, `subscription`, `event`, `id`, and `data`.

The broker preserves selected upstream event names and IDs. Combined replay cursors contain an
independent ID for each subscription. A replay gap tells the client to reload authoritative data.

A rejected subscription is reported through the same callback, exactly once, as a status
envelope: `{ binding, subscription, event: "data:status", id: "", data: { state: "unavailable", reason } }`.
`reason` is always one of `bad_params`, `not_found`, or `data_unavailable`; upstream detail is
never forwarded. The shell is the authority for the sixteen unique-topic and sixty-four request
limits, and the client also reports a rejection locally for invalid names, its own
sixty-four-request bound, or when live data is disabled. A failed subscription is removed and
receives no later events, while other subscriptions are unaffected. A non-function `callback`
throws a `TypeError` synchronously. The unsubscribe function is still returned for a rejected
call: local rejections are delivered asynchronously after `subscribe` returns, and calling the
unsubscribe function before delivery suppresses that delivery. Repeated unsubscribe calls are a
no-op after the first. Rejection is not retried automatically; call `subscribe` again to retry.

Capacity is different: when a stream is rejected because a live-data limit is reached, the
subscription stays registered and the viewer sees `{ state: "unavailable", reason: "capacity_exceeded" }`.
The shell retries the stream after 30 seconds and reports `connected` when a later attempt is
admitted. Which limit was reached is never disclosed.

### Pausing while hidden

When the viewer page becomes hidden, or opens in a background tab, the shell waits 30 seconds before pausing the event
stream. Coming back to the page before that wait ends changes nothing. When the wait ends,
the shell closes the stream, cancels a waiting retry, keeps the subscriptions and the
cursor, and sends each subscription one `data:status` envelope with state `paused` (a
subscription status, not an `onStatus` state). A `pagehide` from the back/forward cache
(`event.persisted === true`) pauses at once, without the wait. While paused, a new
subscription is accepted and gets the `paused` status, and an unsubscribe removes its
subscription; nothing opens a stream.

When the page becomes visible again, the shell opens the stream at once from the kept
cursor, with the retry delay starting again at one second. The normal `connected` status
follows from the server; no extra status is sent for the resume. A `pageshow` with
`persisted === true` resumes the same way when the page is visible. If every subscription
was unsubscribed while paused, no stream is opened. Queries and `stream()` calls are not
affected by the page merely being hidden.

Browsers may delay timers of hidden pages, so the pause can come later than 30 seconds
from the shell's point of view; the 30 seconds is a minimum grace, not a guarantee. After
a long pause the cursor may be too old for replay: the server then sends `data:resync`,
and the artifact should reload authoritative data with a query, as it does for any gap.

### When the artifact was updated with its bindings

A tab can still show old HTML when the artifact is updated together with its bindings. The old HTML
must not use the new bindings, so the tab becomes stale until it is reloaded:

- The viewer shows "This artifact was updated. Reload to reconnect its live data." with a Reload
  button. It never reloads by itself.
- Each subscription gets one `data:status` envelope with state `unavailable` and reason
  `stale_revision`. The shell closes the event stream and does not retry. A new subscription gets
  the same envelope.
- `query` and `stream` reject with `stale_revision`. If the old HTML had not connected yet, `ready`
  resolves with `enabled: false`.

An update of the content alone never makes a tab stale, and neither does `set_data_bindings`.

The shell sends the revision it shows with each request: `?revision=N` on `GET /:id/data` and
`GET /:id/data/events`, and `revision` in the body of the two `POST` routes. A stale request gets
`409` with `{"error":"stale_revision"}`. `GET /:id/data/events` answers 200 with one `data:status`
event instead, because EventSource cannot read a failed response. A request without a revision is
not checked.

The viewer uses `GET /:id/data` to read bindings, `POST /:id/data/query` for queries,
`POST /:id/data/stream` for streaming operations (`{"chunk":…}` lines, then `{"done":true}` or one
`{"error":…}` line), and
`GET /:id/data/events` for a multiplexed SSE stream. Viewer authentication, organization checks,
and the existing request-authenticity policy protect these routes.

## Receive producer writes through MCP

Configure a source with `kind: "push"`, operations that expose snapshot keys, and push subscriptions:

```json
{
  "id": "deployments",
  "org": "agentshelf",
  "kind": "push",
  "operations": { "status": { "key": "status" } },
  "subscriptions": { "events": { "transport": "push" } }
}
```

Bind it to an artifact, then have the producer call `set_artifact_data` with
`{ id, binding, key, value }` to update a snapshot. Call `append_artifact_events` with
`{ id, binding, subscription, events: [{ id, event, data }] }` to append a batch. Producer calls use
publisher bearer authentication and artifact write permissions. No model invocation is needed.

Snapshot writes return a revision. Event writes return accepted and duplicate counts. Reusing an
event ID is idempotent within that artifact, binding, and subscription while the event is retained.
Snapshots and events persist independently from HTML, so writes never create HTML revisions.

## Export and publish PR Watch

The [PR Watch source configuration](../ops/data-sources.pr-watch.example.json) exposes status,
history, run and route details, daily aggregates, analytics, and events. Its
[binding manifest](../ops/data-bindings.pr-watch.example.json) uses the binding name `reviews`.
History and analytics operations allow thirty seconds because the LAN API can take more than ten
seconds to answer. Status keeps the default ten-second timeout.
The dashboard export comes from the maintained Bun implementation in the adjacent
`pr-review-daemon` repository, preserving the standalone dashboard's design and behavior.

Export the dashboard from that repository:

```sh
bun scripts/export-dashboard-artifact.ts --output /tmp/pr-watch.html
```

Then publish the resulting HTML and binding manifest from Artifact MCP:

```sh
cargo xtask publish-data-artifact \
  --mcp https://YOUR_ARTIFACT_HOST/mcp \
  --html /path/to/pr-watch.html \
  --bindings ops/data-bindings.pr-watch.example.json \
  --title 'PR Watch'
```

Supply `ARTIFACT_MCP_API_KEY` through your secret manager. An admin key can use `--org` to select
the artifact organization. Add `--artifact-id` to update an existing dashboard at the same URL.
Add `--expected-revision N` as well to update only if the artifact is still at revision `N`. If it
has changed, the publisher shows the server's error, and the HTML and the bindings stay as they
were. Without this option, an update replaces the HTML without a revision guard.
The publisher checks source discovery first, then sends the HTML and its bindings in one call. If
that call fails, neither is changed.

### Managed publishing on pve1

Neil's pve1 installation has a scoped launcher that fetches the selected
organization token from Infisical. It runs this same publisher:

```sh
homelab-artifact-publish --org homelab \
  --html /path/to/dashboard.html \
  --bindings /path/to/bindings.json \
  --title 'Dashboard'
```

Choose `agentshelf`, `trustedtech`, `cairn`, or `homelab`. This choice selects
an existing manager reference. The launcher pins the approved MCP endpoint
and does not pass the publisher's administrator `--org` option. It does not read
the repository `.env` or accept inherited credentials as a fallback. It is
maintained separately, so check that it accepts `--expected-revision` before you
rely on that option.

An empty manifest, `{"bindings": {}}`, is valid for static HTML. For live data,
select sources available to the chosen organization. The publisher checks source
discovery before writing. The local repository `.env` remains a separate
development Compose input and is not removed by this publishing workflow.

Add `--artifact-id ID` to update a known artifact. Updates replace its HTML;
add `--expected-revision N` to guard the update against a newer revision, and
coordinate with its owner when you do not. Binding
assignment is a separate write and can fail after HTML publication. See the
homelab client contract at
`/root/homelab-automation/services/homelab-secrets/README.md` for installation
and the private missing-secret flow. Other hosts must use their own approved
manager delivery; do not copy pve1's reader bootstrap into a repository.

PR Watch's regular JSON requests and its live event tail use the bridge in exported mode. The
standalone dashboard continues to use its own API. Artifact viewers never enter a dashboard token
or contact the LAN API directly. The current LAN deployment is reachable without login; a
dashboard deployment requiring cookie-based login needs a server-side authentication adapter.

## Limits and operations

- With no registered sources, existing artifacts continue working with live data disabled.
- Source registration is limited to 32 sources with 16 operations and subscriptions per source.
- Query responses and SSE frames are bounded to one MiB. HTTP operations default to a ten-second
  timeout and can specify `max_bytes` and `timeout_ms` within the supported bounds.
- Poll intervals are between one second and one minute.
- The Rust server admits at most `LIVE_DATA_MAX_STREAMS` live viewer streams in total, with
  per-organization and per-viewer sub-limits (see [configuration](configuration.md)). A request
  that would exceed a limit is rejected immediately with `capacity_exceeded`; the viewer sees
  an `unavailable` status and the shell retries after 30 seconds, reporting `connected` when a
  later attempt is admitted. Upstream connections close when the viewer disconnects.
- One viewer stream holds at most 32 queued envelopes and at most 4 MiB of queued envelope JSON,
  whichever comes first; a larger envelope counts as the whole 4 MiB and is sent alone. A slow
  viewer makes the server wait rather than drop events. Topics that wait for a place are served in
  turn, so a busy topic cannot hold back a quiet one for long. Events are lost only when the viewer's cursor
  falls out of the 1,000 retained events for a topic; then the viewer gets one `data:resync` for
  that topic and the retained events replay from the oldest retained event. Delivery to the
  browser does not prove the artifact has handled an event: the cursor advances when the server
  takes an envelope from its queue, not when artifact code runs.
- Producer snapshots are at most 256 KiB each. Event batches contain at most 100 events and one MiB
  of data. Each push subscription retains at most 1,000 events.
- HTML history does not preserve the current state of a remote API. Historical representations
  remain disconnected.
- The configured server must reach its upstream APIs. Deployment of the upgraded server and
  operator configuration is an owner-run operation; publication follows deployment.

## Manage connections in administration

Open `/settings/connections`, or select **Connections** in Settings. Only administrators
can read this workspace and its APIs. Select an organization or search for a connection.
Each entry shows its origin, transports, health, and number of connected artifacts.

Select **New connection** to create a managed HTTP API or producer channel. Add named
operations and subscriptions. HTTP operations specify a GET path, bounded parameters,
a timeout, and a response size limit. HTTP subscriptions use an SSE path or poll a named
operation. Producer channels use snapshot keys and push subscriptions. Save the connection
before granting its operations to an artifact.

Credential references map a header name to an environment variable name, for example
`Authorization` → `ARTIFACT_DATA_CREDENTIAL_METRICS`. A managed connection may reference
only variables named `ARTIFACT_DATA_CREDENTIAL_<NAME>`, where `<NAME>` uses uppercase
letters, digits, and underscores. It cannot set `Host`, `Cookie`, `Connection`,
`Content-Length`, or `Transfer-Encoding`. A connection also chooses its upstream host, so
without this rule an administrator could send any process secret, such as a bot token, to a
host they control. Saving a connection that breaks the rule returns
`credential_reference_not_allowed`.

The **Environment variable** list offers each `ARTIFACT_DATA_CREDENTIAL_` variable that the
server process has. The server sends names only. To add a choice, set the variable wherever
the deployment supplies its environment, such as a Docker `.env` file, a systemd
`EnvironmentFile`, or a secret manager, then restart the server. A saved reference that the
server lacks stays selected and is marked unavailable. The editor offers only variables the
server has; to stage a connection before its variable is deployed, create it through the
administration API, which accepts any name that follows the prefix rule.

Supply the value in protected deployment configuration. The workspace never accepts or
returns the value. A saved connection with missing references reports `config_error` and
cannot make requests until those variables are available. A connection saved before the
prefix rule, with a reference outside it, also reports `config_error` and lists that
reference as missing, even when the variable is set. Startup logs a warning with the id of
each such connection. Rename the variable in deployment configuration, then update the
reference.

Every administrator can send the value of any `ARTIFACT_DATA_CREDENTIAL_` variable to a
connection they create, and therefore to any host. Give that prefix only to credentials
that administrators may use, and give operator-source credentials other names. File-defined operator connections remain
read-only and may reference any variable. Their startup validation remains strict.

**Test connection** performs one bounded GET for a selected HTTP operation, or checks a
producer channel's configuration. The result shows timing and response metadata. It does
not show upstream payloads or headers. Health records activity observed since this server
process started. No timestamp means no activity has been observed.

`idle` means no activity has been observed. `connected` means a check, query, or event
succeeded. `unavailable` and `reconnecting` identify failed requests or streams awaiting
another attempt. `disabled` suspends data access, while `config_error` identifies missing
credential references. Use the last query and event timestamps to assess data freshness;
a connected state alone does not guarantee recent events. Retry counts reset after success.

After an upstream failure, subscriptions retry with increasing delays up to thirty seconds.
Other sources keep running. Correct the endpoint or restore upstream service, then use
**Refresh health** to inspect the next success. A **Test connection** check can verify a
named HTTP operation. Supply missing environment variables through deployment configuration
and restart the server to load their values.

The **Connected artifacts** section links to affected artifacts and opens their binding
editor. Removing or changing a binding clears that binding's producer data. Unchanged
bindings keep their data. A connection cannot be deleted while a current artifact binds
it. Its organization and capabilities also cannot be removed while bindings use them.
Disable a connection to retain its configuration and bindings while suspending its data
access. Re-enable it to resume the affected subscriptions.

Managed changes take effect without an application restart. Only subscriptions for the
changed source reconnect and resynchronize. Other sources continue. Concurrent edits use
a version check: reload the connection if another administrator has changed it. Source
changes and their privacy-safe audit records commit in the same database transaction.

### Administration API

These routes require verified administrator identity. Every unsafe request also needs the
existing same-origin mutation signal (`X-Artifact-Mutation: 1`). Responses use no-store.
The frontend uses the same source and binding validation as MCP.

| Route | Purpose |
| --- | --- |
| `GET /settings/data-sources?org=acme` | List connection views, organization names, and the names of the managed credential variables the server has |
| `GET /settings/data-sources/:id` | Inspect configuration, health and version |
| `POST /settings/data-sources` | Create `{definition, enabled}` |
| `PATCH /settings/data-sources/:id` | Replace `{definition, enabled, expected_version}` |
| `POST /settings/data-sources/:id/enable` or `/disable` | Change state with `{expected_version}` |
| `POST /settings/data-sources/:id/test` | Check `{operation, params}` for HTTP; `{}` for push |
| `GET /settings/data-sources/:id/impact` | List current affected artifacts and deletion eligibility |
| `DELETE /settings/data-sources/:id` | Delete an unused connection with `{expected_version}` |
| `GET /settings/data-bindings/:artifactId` | Read current artifact binding grants |
| `PUT /settings/data-bindings/:artifactId` | Replace `{bindings}` and reconcile changed bindings |

Managed definitions are durable SQLite records. Source IDs are immutable and must be unique
across both origins. A startup collision fails with a corrective error; it never silently
overrides a source. Back up the database and the operator source file together.
