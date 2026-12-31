# Screenshot gallery

Screenshots 01–24 show Artifact MCP v1.35.0, taken from the released binary on an isolated local
server at schema 46. The library holds 22 fictional artifacts in the `northwind` organization, four
of them archived, with three folders, one member account, a short feedback thread, and three
revisions of one artifact. The sample pages come from the built-in starters and from pages about
Arty, the project's mascot. No production data or credentials appear in these images. They use the
light theme. Screenshot 24 is newer: it shows the compact phone viewer with a made-up trail planner.

Captures use Chrome in headless mode with reduced motion. Desktop pages use a 1440 × 900 viewport
and are saved at 1600 × 1000. The folder dialogs are cropped to their rendered bounds at 1.5 times
their size. The phone examples use a 390 × 844 viewport at twice the size; they demonstrate browser
viewport emulation, not a physical device test. Titles use the self-hosted Fraunces face. The
capture host maps the system UI font to Inter. The server had no speech worker, so the Listen
pictures use a sample voice list and show the player before playback.

## Library

| Library | Card actions |
|---|---|
| [![Library with artifact cards](01-gallery-admin-grid.png)](01-gallery-admin-grid.png) | [![Actions for one artifact](02-gallery-admin-actions.png)](02-gallery-admin-actions.png) |
| Search, category, sort, and layout sit above the cards. Favorites, review, archive, and folders are in the sidebar. | The More menu holds history, folders, sharing, Listen, download, archive, and delete. |

| List layout | Member view |
|---|---|
| [![List layout](03-gallery-admin-list.png)](03-gallery-admin-list.png) | [![Library as a member sees it](04-gallery-member-grid.png)](04-gallery-member-grid.png) |
| Rows keep the preview, metadata, and actions together. | Members see their own organization, without hidden artifacts or administration. |

| Archive | Tidy up |
|---|---|
| [![Archive page](20-archive.png)](20-archive.png) | [![Tidy up suggestions](21-tidy-up.png)](21-tidy-up.png) |
| Archived artifacts leave the library and agent listings. Their links still work. | Each suggestion gives its reason. Nothing is archived until you choose. |

## Folders

| Shelf | Contact sheets |
|---|---|
| [![Shelf with a folder pinned open](09-library-reel-shelf.png)](09-library-reel-shelf.png) | [![Contact sheets folder covers](10-library-contact-sheets.png)](10-library-contact-sheets.png) |
| Hover to preview, click to pin, and drag artifacts into folders. | Each folder cover shows several artifact previews. |

| Ribbons | Create a folder |
|---|---|
| [![Folder ribbons](11-library-gallery-ribbons.png)](11-library-gallery-ribbons.png) | [![New folder dialog with a live preview](12-folder-create.png)](12-folder-create.png) |
| Reorder folders by dragging, or collapse them. | Set the name, description, cover, and color while viewing the folder preview. |

| Delete a folder | Create a folder on a phone |
|---|---|
| [![Delete folder confirmation](13-folder-delete.png)](13-folder-delete.png) | [![New folder dialog on a phone](14-folder-create-mobile.png)](14-folder-create-mobile.png) |
| The confirmation names the folder and explains that its artifacts stay. | The same fields and preview fit a 390-pixel screen. |

## Studio

| Studio | Present |
|---|---|
| [![Studio with one artifact open](15-studio.png)](15-studio.png) | [![Presentation view](16-studio-present.png)](16-studio-present.png) |
| The artifact, its latest note, and the other artifacts in the same list. | Only the artifact and an exit button. |

| Feedback | Version history |
|---|---|
| [![Feedback panel](05-viewer-feedback.png)](05-viewer-feedback.png) | [![Version history panel](06-viewer-history.png)](06-viewer-history.png) |
| Notes and replies sit beside the sandboxed artifact. A note can pin to a point or region. | View, compare, or restore a retained revision. |

| Compare versions | Listen player |
|---|---|
| [![Two versions split by a divider](19-compare-versions.png)](19-compare-versions.png) | [![Compact Listen player above an ebook](17-listen-player.png)](17-listen-player.png) |
| Drag the divider between an earlier version and the current one. | Play, skip, and read from a section without leaving the page. |

| Listen workspace | Starters |
|---|---|
| [![Listen workspace](18-listen-workspace.png)](18-listen-workspace.png) | [![Starter catalog](22-starters.png)](22-starters.png) |
| Playback, chapters, bookmarks, and voice settings, with the artifact below. | Ten samples with the instructions an agent needs to adapt them. |

## Administration

| Organizations | Publisher keys |
|---|---|
| [![Organization administration](07-admin-organizations.png)](07-admin-organizations.png) | [![Publisher keys](08-admin-publisher-keys.png)](08-admin-publisher-keys.png) |
| Manage who can sign in, publishing categories, and delivery for one organization. | Issue and revoke scoped keys, and assign an owner for future publications. |

## Phone

| Library | Studio |
|---|---|
| [![Library on a phone](23-library-mobile.png)](23-library-mobile.png) | [![Studio on a phone](24-studio-mobile.png)](24-studio-mobile.png) |
| Scopes and filters scroll in rows above the cards. | The artifact fills the page under one bar. More holds the other controls. |

[Return to the README](../../README.md).
