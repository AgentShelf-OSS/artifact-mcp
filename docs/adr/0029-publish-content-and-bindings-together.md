# 29. Publish content and data bindings together

Date: 2026-12-31

## Status

Proposed

- Issue: #70
- Builds on: ADR-0002 (artifact lifecycle), ADR-0009 (live data), ADR-0015 (publish by key),
  ADR-0023 (stale-base guard)
- Leaves open: #69 (data contract versions, bindings of a restored revision)

## Context

A live dashboard needs two things that agree: its HTML and its binding manifest. Today they are two
calls. `publish_artifact` or `update_artifact` changes the HTML, then `set_data_bindings` changes the
manifest. This has three effects:

- If the second call fails, the new HTML stays published with the old manifest, or with none.
- Between the calls, a viewer can load the new HTML with the old manifest.
- A tab that still shows the old HTML gets the new manifest on its next request.

## Decision

`publish_artifact`, `publish_bundle` and `update_artifact` accept an optional `bindings` object, in
the same form as `set_data_bindings`. The new content and the new manifest become visible in one
database transaction. Without `bindings`, the three tools behave and answer exactly as before.
`set_data_bindings` stays for changes to the manifest alone.

### When the manifest is applied

An update already hides the artifact while it works: it writes a durability intent first, and reads
skip an artifact that has one. The last transaction deletes the intent, and the artifact is visible
again. That transaction is the commit marker for the manifest too.

1. Validate the manifest and lock out other binding and source changes.
2. Write the intent. The new manifest is stored in the intent row.
3. Stage the body, commit the metadata, put the body in place. This is the current code.
4. In the final transaction: finish the audit receipt, apply the manifest, delete producer data of
   changed bindings, delete the intent.

Until step 4 the old manifest and its producer data are untouched. An undo therefore has nothing to
restore, and startup recovery applies the manifest from the intent row when it completes the
publication.

### Failures

| Failure | Content | Bindings and producer data |
|---|---|---|
| Invalid manifest, source of another organization, no permission | Old | Old |
| Staging fails | Old, staged body removed | Old |
| Revision conflict or failed metadata transaction | Old | Old |
| Body swap fails, the server undoes the update | Old | Old, never changed |
| Crash before the metadata commit | Old after startup recovery | Old |
| Crash after the metadata commit, before the final transaction | New after startup recovery | New, applied by recovery |
| The final transaction fails | Hidden until startup recovery, then new. This is the current behavior. | New, applied by recovery |

Recovery does not check the sources again. If an operator removed a source from the configuration
file while the server was down, the dashboard reports the source as not found, as it does today.

### Rules

| Subject | Rule |
|---|---|
| Permission | The write policy and the `artifacts:publish` scope, which both existing calls already need. |
| Same content, changed bindings | The manifest is applied in one transaction. There is no new revision, because the content did not change. |
| Same content, same bindings | Nothing changes. |
| Unchanged binding | Keeps its snapshots and events, as in `set_data_bindings`. |
| Audit | The publication event, and one `data_bindings.update` event when the manifest changed. |
| Result | The answer has a `bindings` field when the request had one. |
| Organization | If the artifact moved to another organization after the check, the call reports a conflict. |
| Not included | `patch_artifact` and `restore_artifact`. Both keep the current manifest, as today. |

### Retries

There is no idempotency key and no table of stored results. The current rules already give a safe
retry:

- An update that repeats the same content and bindings changes nothing.
- With `expected_revision`, a repeated update reports a conflict and publishes nothing.
- A publication with `artifact_key` finds the artifact it created and changes nothing.
- A publication without `artifact_key` creates a second artifact, as today. The documentation tells
  publishers to use a key.

`expected_revision` stays optional. It is the documented way to refuse an update when somebody else
published in between.

### Tabs that are already open

The bindings row gets a `min_revision`: the artifact revision that the manifest was published with.
Only a combined call that changes the manifest raises it. The viewer shell sends the revision it
loaded with each live-data request. If that revision is lower than `min_revision`, the server
answers `stale_revision`, and it reads the manifest and `min_revision` in one query.

- The shell stops the stream, does not retry, and reports
  `{ state: "unavailable", reason: "stale_revision" }` to the artifact.
- The viewer shows a line: "This artifact was updated. Reload to reconnect its live data." It does
  not reload by itself, because the page can hold unsaved input.
- A content-only update does not make open tabs stale. Neither does `set_data_bindings`.
- A shell that sends no revision was loaded before this release. It keeps the current behavior.

An open stream continues when its own binding did not change. When the binding changed, the stream
ends as it does today, and the reconnect gets `stale_revision`.

### Structure

- `data::bindings` keeps the only code that writes a manifest. The transaction body of
  `set_bindings_inner` becomes a function on a transaction, with three callers: `set_data_bindings`,
  the final lifecycle transaction, and recovery.
- The data broker returns a prepared manifest: validated, and holding the broker's write lock. The
  lifecycle store accepts only this type, so an unchecked manifest cannot reach it.
- Lock order: broker write lock, then lifecycle gate, then a pooled connection. Nothing takes the
  broker lock while it holds the gate.
- One migration adds two columns: `artifact_durability_intents.bindings` (nullable text) and
  `artifact_data_bindings.min_revision` (integer, default 0).

## Alternatives

| Alternative | Why not |
|---|---|
| Write the manifest in the metadata transaction | The body swap can still fail after it. An undo must then restore the old manifest and the producer data that the change deleted. |
| Undo the content when the second call fails | Viewers see the new content in between, and the undo can fail too. |
| A new `publish_dashboard` tool | A third way to publish, with the same arguments and rules. |
| An idempotency key with stored results | A new table with a lifetime and cleanup, for cases the current rules cover. |
| Compare the exact current revision for open tabs | Every text correction would disconnect every open dashboard. |

## Consequences

- A dashboard is published completely or not at all, also after a crash.
- After the migration, an older release refuses to start on the database. A rollback needs the
  matching release or a backup from before the upgrade.
- Producer writes for all artifacts wait while a publication with bindings runs, and that includes
  its wait for the lifecycle gate. Publications without bindings do not hold them up.
- The contract of three tools changes, so the recorded contracts change on purpose.
- `cargo xtask publish-data-artifact` makes one call instead of two. An older server refuses the
  unknown argument, so nothing is published halfway.

## Delivery

1. **Storage.** The migration, the prepared manifest, the final transaction, recovery, and a fault
   test for every row of the failure table.
2. **Open tabs.** `min_revision` in the live-data routes, the shell, and a browser test with a
   dashboard that is open during an update.
3. **Tools.** The `bindings` argument, the documentation, the recorded contracts, and the script.

The argument comes last, so no release offers it without the protection for open tabs.
