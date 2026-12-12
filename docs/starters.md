# Built-in starters

A starter supplies sample HTML and guidance for adapting and publishing it. Documents give
an agent a structure for a brief, report, snapshot, proposal, or runbook. Internal tools
also show how to keep shared records in viewer state. The repository ships the Phase A catalog.

## Add a starter

1. Create `starters/<slug>/manifest.json` and `starters/<slug>/index.html`. Use lowercase
   ASCII letters and digits in segments separated by single hyphens. A slug can contain
   up to 64 bytes. Register the manifest in `starters/index.rs` in its intended display order.
2. Set `schema` to `1`, `source` to `builtin`, and `kind` to `document` or `tool`.
   Supply a name, summary, guidance, capabilities in `uses`, and license information.
   A tool also describes replacements in `replaces` and declares its data schema version,
   state key budget, and migration plan in `data`. Replacement names are display text.
   Select capabilities from `src/starters/capability.rs`. Each capability has a wire name,
   UI label, and prompt description. Select only capabilities the sample uses.
3. Add the card caption, local cover identifier, and synthetic prompt example to
   `presentation`. Put any sample-only runtime fixtures under `preview`. Use CSS custom
   properties on `:root` for the sample's visual design. Check both themes, label controls,
   set the document language, and test at 320 pixels. Use local assets and synthetic data.
4. Register the finished body in `starters/documents.rs` or `starters/tools.rs`. The
   manifest index and body registration use the same slug. The catalog validates all
   indexed metadata and serves entries with registered bodies.

For a standalone page the registration looks like this.

```rust
BodyRegistration {
    slug: "example",
    body: StarterBody::Single(EmbeddedFile {
        path: "index.html",
        content: include_str!("example/index.html"),
    }),
}
```

For a bundle, use `StarterBody::Bundle { entry, files }` and include `bundle` in `uses`.
Name the HTML entry explicitly and register each UTF-8 file using `include_str!`. The
paths in that list use relative URL-unreserved ASCII segments separated by `/`.
Each path has a single spelling. The index is used for both inventory and exact file
lookup. Keep `manifest.json`, license material, and preview fixtures outside the
list of publishable files. The release image compiles these sources into the binary.

Publish attribution has its own format check. It accepts the same slug syntax, with an
optional `org:` or `community:` prefix. The prefix counts toward the 64-byte limit.
`parse_attribution` preserves the supplied value, including slugs that are absent from the catalog.

## Licensing

Use original Apache-2.0 samples with `{ "spdx": "Apache-2.0", "notice": null }`.
The built-in catalog accepts `Apache-2.0`, `MIT`, `BSD-2-Clause`, and `BSD-3-Clause` SPDX
identifiers. For third-party material include its attribution in the manifest's
`license.notice` and the required copyright, license, and notice text in the repository
`NOTICE` and source as applicable. Record the source and check the original license
before copying code or assets. Review the notice with the sample.

## State for internal tools

Keep editable records in org-scope viewer state. The current signed-in viewer shell
provides the bridge. Use viewer scope for personal data such as checklist progress.
An opaque viewer handle can attribute actions. The server grants org-state access at
artifact level. Approval routing and vote budgets in the sample are workflow checks
inside the artifact.

Each declared state key holds an envelope with a schema version and an array of records.
Give every record a stable `id`.

```json
{ "v": 1, "items": [{ "id": "task-1", "title": "Review the draft", "status": "open" }] }
```

The viewer state service allows 64 keys per artifact, scope, and viewer, and 256 KiB
per value. A tool starter declares 1 to 16 keys and documents its actual budget in
`guidance`. Start with one compact key for the tool. Keep activity with its item and
keep the value within the server's limit.

### Write and retry

1. Read the key and keep its revision. Use revision `0` for an absent value.
2. Apply the intended change by item ID and preserve the other fields.
   Send `ifRevision` with every `state:set` message. The shell sends it to the state
   API as `if_revision`.
3. Wait for acknowledgement before writing the same key again. On a revision conflict,
   re-read the current value, recheck the workflow rule, and apply the pending edit
   to that value. Retry up to three times. Show an error if the write still conflicts.

Public shares, raw delivery, and revision views have no viewer-state bridge. Internal
request and approval samples require a sign-in for shared records. Producer snapshots
and event appends use authorized MCP operations. Keep viewer edits in state.

Web Push reminders require opted-in recipients, and an artifact can arm up to 16
reminders. Use named data queries for operator-configured connections. Show a disconnected
state when the binding is unavailable.

### Migrate saved values

Keep manifest `schema` and tool `data.schema_version` separate. Bump the tool data version
when a stored record shape changes. On read, run the tool's migration steps for a lower
version and write the new envelope with the read revision. If that write conflicts,
re-read and migrate the newer value as needed. Handle the v0 fixture and each supported
older version. Preserve record IDs, user data, and fields unrelated to the migration.
Keep an unsupported newer value intact and report that the artifact needs an update.

The tools each use one org key. Kanban uses `board` with version 2. Requests use
`requests`, retro uses `retro`, and ops uses `notes`, all with version 1.

## Catalog adapter

MCP consumers call `crate::starters::builtin_catalog()`. Use
`list(kind, uses)` for manifest-only discovery and `get(slug)` for exact lookup.
`read(slug, path)` gives `StarterRead::Body` for a standalone root,
`StarterRead::Bundle` for a bundle root, and `StarterRead::File` for an indexed bundle
file. The caller owns wire paging. A file supplies its path, MIME type, and UTF-8 content.
For synthetic tests construct a source with `StarterCatalog::from_embedded`.

The workspace renderer uses `entries(kind, uses)` and registers
`src/render/starter_card.rs` as `render::starter_card`. Build the card with
`StarterCard::from(entry)` when iterating catalog entries. Keep the page's
Askama template under `crate::render`, extend `workspace-shell.html`, and supply a
`WorkspaceShell` with `WorkspaceSection::Starters`. Fill the shell's existing
`header_content`, `nav_organization`, `nav_status`, and `nav_folders` blocks as needed.
Use `StarterKind::label()` and `StarterCapability::label()` for display.
Populate the capability filter from the registered entries.
Build prompt content from the manifest's summary, guidance, tool data, and
`StarterCapability::description()`. The card's example gives synthetic topic, audience,
and source text for the prompt form.

Preview delivery uses `StarterEntry::entry_file()` at the frame root and
`StarterEntry::file(path)` for an exact asset path. Use `StarterEntry::preview()`
to configure the isolated browser adapter. Each `state` fixture declares a `scope`
and `key`. An omitted `initial` starts with an absent key at revision zero.
`queries` maps named `binding` and `operation` pairs to synthetic `data` for a
`data:result` message. The ops sample queries `service-status` / `status` and receives
`{ "rows": [...] }` with service IDs, names, regions, versions, status, latency, error rate,
and uptime. An optional `teammate` fixture patches an existing item in a declared org key
by `item_id`. Enable that action only when the fixture is present and its item exists.
Keep preview state per frame session, using synthetic viewer handles and fixtures in memory.

### Tool samples and CSV

All four tool bodies are original, standalone Apache-2.0 HTML. Their shared client
is inlined byte-for-byte from `starters/state-client.js`. Opening a previously
unused key shows an empty workspace. The first edit writes against revision zero.

| Starter | Org key | Current version | Legacy upgrade |
| --- | --- | ---: | --- |
| Kanban tracker | `board` | 2 | Wrap v0 cards in `items`. Add missing labels and item activity to v1. |
| Request and approval queue | `requests` | 1 | Wrap v0 requests and preserve their decision history. |
| Retro board | `retro` | 1 | Wrap v0 notes and deduplicate viewer votes. |
| Live ops dashboard | `notes` | 1 | Convert v0 notes keyed by service to items with stable service IDs. |

Kanban and the request queue can schedule a due-date reminder for opted-in
viewers. The request queue assigns a teammate as reviewer when they take a request.
Only that reviewer can decide it. The dashboard queries the configured
`service-status` binding and `status` operation and keeps only team notes and
acknowledgements in viewer state.

Each tool requests CSV export with `download:csv`, an ASCII `.csv` basename and
rectangular rows of string cells including the header. The trusted viewer
confirms each export and creates the local file. The tools omit private viewer
handles, activity attribution, and connection credentials.
