# Frontend maintenance

This guide describes the current Artifact MCP UI contract. Keep the Rust renderer, the shared assets, and browser behavior aligned when changing a surface.

## Design and layout contract

The visual language is warm paper and brass: a warm off-white ground (warm near-black in dark), paper cards, and brass for focus, the active state, and the primary action in each form or dialog. The gallery follows the operating-system dark setting when no theme is saved. Keep controls compact and information-dense. Interface text uses one sans family (`--font-ui`), titles use Fraunces (`--font-title`), and monospace (`--font-mono`) is only for identifiers and code.

- The Gallery is a top-toolbar library with no left filter rail. It uses three columns by default, two below `1120px`, and one below `760px`; in grid mode, cards in the same row share a height and each row sizes to its content. The View menu holds folder display, grid or list layout, and preview size.
- The full artifact view is a focused viewer shell. It does not include the global Gallery masthead; the shell's Back control returns to the library. Keep artifact content in the sandboxed iframe and keep viewer actions in the trusted shell/inspector.
- Up to `900px` the viewer is compact: one 48px bar, then the artifact from edge to edge with the only scroll area. The rules are one block headed `Compact viewer` in `assets/viewer-review.css`. `reviewPlaceControls` in `assets/shell/19-viewer-review.js` moves the real buttons between the bar and the More sheet at the same widths (`900px`, and `600px` for favorite, pin, share, and present). It moves nodes instead of copying them, so each control keeps one id, state, and listener. Use `focusControl` to return focus, because a control in the closed sheet cannot take it.
- Settings, not-found, sign-in, and access-retry pages use the same saved-theme foundation. MCP review is a trusted local review surface with its own self-contained styles; the November 2026 refresh did not change it.
- Interactive targets must remain usable on narrow screens: the mobile rules use at least 44px controls, no horizontal overflow, visible `:focus-visible` treatment, reduced-motion handling, and forced-colors fallbacks.

## Renderer and state boundaries

The Rust server renders pages through Askama templates. A change to HTML structure, inline assets, escaping, or sandbox attributes can change the HTTP conformance goldens and browser journeys. Review those diffs as contract changes.

Keep viewer identity, permissions, feedback, and artifact configuration in the private page HTML. Keep theme startup before paint. Changes to an embedded Rust asset require a new binary build.

`src/render/portal/assets.rs` serves shared styles and scripts from `/assets/<sha256>/<name>` with an immutable cache header. The viewer loads three groups of code:

| Code | Delivery | Reason |
|---|---|---|
| Theme startup, `viewer-boot.js`, and the shell in `assets/shell/parts.txt` | Inline | A sandboxed page can call a frame broker as soon as it runs. A separate file could arrive after that call. |
| `viewer.css`, `workspace.css`, `workspace.js` | Shared files in the page | They are the same for every artifact, so the browser downloads them once. |
| `reader.js`, the Listen player in `assets/shell/reader-parts.txt` | Shared file, requested when the page is idle | An artifact does not need it to open. |

A page from one version can ask for a file that another version does not have, for example during a rollback. The first performance release kept files inline for this reason; see [the follow-up QA](performance/web-interface-qa-20261005.md). The gallery and the viewer now accept that short window. `14-reader-start.js` retries `reader.js` once, and Listen then reports that it is unavailable. Reloading the page gets matching files.

The player reads shell state only through the object that `14-reader-start.js` passes to `createArtifactReader`. Pass values that change, such as the current bundle page, as getters. Code that looks up player elements must also run on the `artifact-reader-created` event, because the player does not exist when the shell starts.

The viewer sends `anchor:hello` after its message listener is ready and after iframe loads. The sandboxed anchor bridge replies with its page identity and current positions. Preserve the source checks on both sides so a late application script can recover readiness without accepting messages from other frames.

The small inline `assets/viewer-boot.js` bootstrap retains one early `state:hello` from the artifact frame. The shell removes that listener and replays the normalized handshake through the existing state broker. It queues no state reads or mutations and starts no requests for artifacts that do not use state. Keep this bootstrap before the iframe.


Gallery sort metadata and collection indexes assume that canonical cards stay in place until navigation, apart from deletion and sorting. A new flow that inserts or replaces cards must invalidate those caches and the card-enhancement signatures. Preserve search checks that reject repeated sorting and repeated enhancement when the card set and collection membership have not changed.

The current browser state keys are:

- `localStorage["artifact-theme"]` — the selected light/dark theme, bootstrapped before paint.
- `localStorage["artifact-layout"]` — Gallery grid/list preference.
- `sessionStorage["artifact-library-state"]` — Gallery filters, sort, query, and scroll position.
- `sessionStorage["artifact-library-return"]` — one-shot marker used when returning from a library-opened artifact. The bfcache `pageshow` path clears a stale marker.

When changing these keys, update both the URL/session restoration behavior and the corresponding Gallery tests. Direct viewer visits should not inherit a library return snapshot.

## Security boundaries

Published HTML is untrusted. Keep the viewer iframe sandbox as `allow-scripts allow-popups allow-forms allow-modals`, without `allow-same-origin`. Raw delivery also receives the CSP sandbox policy. Preserve relative bundle-path normalization and traversal guards.

All request-derived values in templates must be escaped. Keep CSRF/mutation protections and the `x-artifact-mutation` signaling path intact; UI styling must not weaken route authorization, tenant scoping, or concealed-read behavior. The trusted shell must not expose secrets to artifact content. The MCP review asset is intentionally self-contained and declares a restrictive CSP; review changes against `assets/mcp-review-app.html` before adding a dependency or external resource.

## Ownership and file map

- Gallery markup: `templates/gallery.html`; composition and projections: `src/render/portal.rs` and `src/render/view_models.rs`.
- Gallery behavior and layout: `assets/portal/`, `assets/portal.css`. The gallery script is one closure split into numbered parts. `assets/portal/parts.txt` lists their order; `src/render/portal.rs` joins them with `concat!`, and browser tests use `readParts("assets/portal")`. Add each new part to both lists in the same position. A unit test checks the lists and assembled script.
- Full viewer shell and feedback inspector: `templates/artifact-shell.html`, `assets/shell/`, `assets/shell.css`, with shell projections in `src/render/portal.rs`.
  The viewer shell is one closure split into numbered parts under `assets/shell/`. `assets/shell/parts.txt` lists the order; `src/render/portal/templates.rs` joins the parts with `concat!` in that order, and `readShell()` in `browser-tests/js/harness.js` does the same for the browser tests. The Listen player is a second script: `reader-parts.txt` lists its parts, `READER_SCRIPT` joins them, and tests use `readReader()`. A part alone is not valid JavaScript. To add a part, add the file, list it in `parts.txt` or `reader-parts.txt`, and add its `include_str!` at the same position; a unit test fails when the lists differ.
- Administration: `templates/settings.html`, `src/render/settings.rs`, `assets/settings.js`, `assets/settings.css`.
- Access states: `templates/not-found.html`, `templates/not-signed-in.html`, `templates/access-retry.html` and their matching `assets/not-found.css`, `assets/not-signed-in.css`, `assets/access-retry.css`.
- Trusted MCP review surface: `assets/mcp-review-app.html`.
- Design tokens and surface styling: the `UI refresh (2026-11)` block at the end of each stylesheet. It sets the fonts, palette, and radii. Add new visual rules after it. Use `--font-title` (Fraunces, `assets/fonts/fraunces-v1.woff2`, served from `/fonts/`) for page, folder, and card titles, and `--font-mono` only for identifiers and code. See [`docs/design/ui-refresh-2026-11.md`](design/ui-refresh-2026-11.md).
- Anchored comment interactions are owned by PBI-086. Coordinate changes to marker, composer, inspector, and feedback projection behavior with that implementation rather than duplicating it in Gallery code.

## Focused verification

From the repository root:

```sh
export CHROME_HEADLESS_SHELL=/path/to/chrome-headless-shell-linux64/chrome-headless-shell
cargo test --manifest-path browser-tests/Cargo.toml --test js -- gallery-library-layout admin-access-visual-contract portal
cargo test --test native u15_render
```

The browser-asset tests run in Chrome for Testing `chrome-headless-shell`, driven from Rust. Use the version pinned in `preview-renderer/Dockerfile`. See [`browser-tests/README.md`](../browser-tests/README.md).

For browser behavior, run the end-to-end journeys in `browser-tests/tests/e2e`. They start a disposable Rust server with its own data directory; see [`browser-tests/README.md`](../browser-tests/README.md). Run the focused suites:

```sh
cargo build --release --locked
ARTIFACT_MCP_BIN=$PWD/target/release/artifact-mcp \
  cargo test --manifest-path browser-tests/Cargo.toml --locked --test e2e -- 01-gallery 02-viewer 08-settings
```

Use separate throwaway data directories and disposable test keys. Never point the harness at production data. For a broad contract check, run `cargo test --manifest-path browser-tests/Cargo.toml --locked` and `cargo test --all-targets --locked` from the repository root.

## Screenshot refresh

The canonical visual evidence is in [`docs/screenshots/`](screenshots/). Refresh screenshots when a layout, breakpoint, theme, access state, settings surface, viewer shell, or comment interaction changes—not for copy-only or test-only edits. Capture the same named states and viewport/theme combinations used by the browser journeys in `browser-tests/tests/e2e/`, review desktop/tablet/phone and light/dark output, then replace only the affected images. Keep screenshots free of credentials, real artifact content, and production identifiers. Record the validating command and affected state in the change description.

## Starters

The Starters pages extend the shared workspace template. Registered bodies supply
the card data, available capability filters, examples, and prompt guidance. The catalog
stores its search and filters in the URL so browser Back restores them. Use
`/starters?catalog=1` for links to the catalog because `/starters` may be the URL
of a readable legacy artifact.

The sample uses a separate page and an opaque-origin iframe. The preview CSP permits
scripts and style from that sample's registered files, plus inline sample code.
The parent runs only the local preview adapter. Fixture state, named queries,
reminders, and the inspector live in memory. Reset and page exit discard the frame
and its state. CSV uses the same request shape as the published viewer. It validates
the rows and asks for confirmation in the parent for each file.

Run the browser-tests `starters` target against the server binary. Set
`ARTIFACT_UI_EVIDENCE` to a writable directory to capture the catalog and sample
at 1440 and 390 pixels in both themes. The integrated cases exercise the five
document bodies and the published viewer's CSV confirmation.
