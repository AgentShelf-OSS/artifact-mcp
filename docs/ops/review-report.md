# Review report

`artifact-mcp review-report` prints one JSON document of aggregate review
metrics for the last `--days` days. It is computed only from rows the server
already stores: no telemetry, no new table, no migration.

## Running it

```sh
artifact-mcp review-report [--days N] [DATA_DIR]
```

`N` is a whole number from 1 to 3650 (default 30). `DATA_DIR` defaults to
`$ARTIFACT_MCP_DATA_DIR`, else `./data`, as with `backup`. The report is
printed to stdout and nothing else is; errors go to stderr. Exit codes match
the other operator commands: 0 success, 1 failure, 2 usage error.

The database is opened read-only (`mode=ro`, with a 5-second busy timeout)
and never migrated, so the report can run while the server is writing. A
missing database, or a schema version this binary does not know, is an error
with exit code 1 and no file is created.

In the container image there is no shell. Run it as an override command
against the running image, as with the other operator commands:

```sh
docker run --rm -v artifact-mcp-data:/data artifact-mcp \
  review-report --days 30 /data
```

## Example

```json
{
  "generated_at": "2026-12-29T12:00:00Z",
  "window_days": 30,
  "window_start": "2026-11-29T12:00:00Z",
  "percentile_method": "nearest-rank",
  "notes": ["..."],
  "not_measurable": ["..."],
  "organizations": [
    {
      "organization": "alpha",
      "artifacts": {
        "published": 5,
        "with_at_least_one_thread": 4,
        "time_to_first_thread_hours": { "median": 2.0, "p90": 47.0 }
      },
      "threads": {
        "opened": 9,
        "anchored": 5,
        "resolved": 4,
        "time_to_resolution_hours": { "median": 18.0, "p90": 24.0 },
        "open_older_than_7_days": 3
      },
      "time_to_first_resolved_thread_hours": { "median": 24.0, "p90": 25.0 },
      "discord_deliveries": {
        "created": 6,
        "accepted": 1,
        "dead_letter": 1,
        "still_waiting": 4
      }
    }
  ],
  "total": { "...": "same shape, without \"organization\"" }
}
```

Both window bounds are inclusive: a row exactly at `window_start` or exactly
at `generated_at` counts. Organizations are the union of artifact/feedback
organizations and outbox tenants, so an organization with only deliveries
still appears. The `total` block pools every organization's raw samples, so
its percentiles are computed over all values, not averaged from per-
organization percentiles.

## What each number means

Durations are hours rounded to one decimal. A duration that would be
negative (a thread stored before its artifact) counts as 0. Percentiles use
the nearest-rank method: rank `ceil(p * n)` into the sorted sample. A
percentile over no values is `null`, never 0.

- `artifacts.published` — artifacts whose `created_at` (first publication;
  updates leave it alone) is in the window. Archived and hidden artifacts
  are included.
- `artifacts.with_at_least_one_thread` — of those, how many have at least
  one top-level feedback row anywhere in the database.
- `artifacts.time_to_first_thread_hours` — hours from publication to the
  earliest top-level feedback row, over the artifacts that have one. The
  thread itself need not be in the window.
- `time_to_first_resolved_thread_hours` — hours from publication to the
  earliest resolved top-level feedback row, over artifacts published in
  the window that have one.
- `threads.opened` — top-level feedback rows (`parent_id` is null) created
  in the window. Replies are not threads.
- `threads.anchored` — of those, how many have both `anchor_x` and
  `anchor_y` set.
- `threads.resolved` — of those, how many have `resolved_at` set at report
  time.
- `threads.time_to_resolution_hours` — hours from opening to `resolved_at`,
  over the resolved ones.
- `threads.open_older_than_7_days` — of those still open, how many were
  opened more than 7 days before `generated_at` (exactly 7 days old does
  not count).
- `discord_deliveries.created` — `provider_delivery_outbox` rows for the
  Discord provider created in the window.
- `discord_deliveries.accepted` — of those, state `accepted`.
- `discord_deliveries.dead_letter` — of those, state `dead_letter`
  (delivery given up).
- `discord_deliveries.still_waiting` — of those, every other state
  (`ready`, `leased`, `retry`, `blocked`, ...).

Attribution follows the current stored values: artifacts are attributed to
their current organization and feedback follows the artifact on an
organization move, while outbox rows keep the tenant stored at enqueue
time.

## What it does not cover

- **Deleted artifacts.** Deleting an artifact deletes its feedback with it,
  so deleted work is not counted anywhere.
- **Stale anchors.** Only the browser can work out whether an anchor still
  matches the current artifact body; the database stores anchor
  coordinates, not a staleness result. This is listed in the document's
  `not_measurable` array.
- **Approvals.** There is no approval concept or approval record stored.
- **Earlier resolutions.** Reopening a thread clears `resolved_at`, so a
  thread that was resolved and reopened looks exactly like one that was
  never resolved. `resolved` and the resolution durations only ever reflect
  the current state.
- **Old deliveries.** This binary prunes no outbox rows, so delivery counts
  cover every retained row created in the window. If a future retention
  policy removes rows, counts for older windows will only cover retained
  rows.

## Privacy

The report contains aggregates only. It never includes an email, a person's
name, a title, a comment, or an artifact or thread ID — only counts,
percentiles, organization names, and delivery states.
