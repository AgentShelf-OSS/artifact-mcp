# 28. Artifact archive and Tidy up

Date: 2026-12-24

## Status

Accepted

- Builds on: ADR-0012 (folders), ADR-0015 (publish by key)
- Does not change: who may open an artifact, public links, or `hidden`

## Context

A busy organization has several hundred artifacts. Finished batches, old drafts and one-off
reports sit beside current work in the gallery, the viewer, folders and agent listings. The only
ways to clear them are deletion, which cannot be undone, and `hidden`. An administrator still sees
hidden artifacts among the others, and hiding changes the update time, so a cleanup would move old
work to the top of the library.

## Decision

Add a nullable `archived_at` time to an artifact.

| Subject | Rule |
|---|---|
| Lists | The gallery, search, folders and their counts, viewer navigation, `/api/library`, `list_artifacts`, `get_collection` and MCP resource listing leave archived artifacts out. |
| Finding | The gallery has an Archive destination. A search says how many matches are in the archive. `list_artifacts` returns `archived_count` and accepts `include_archived`. |
| Links | The viewer, raw pages and public links keep working. Archiving is not access control. |
| Kept data | Folder membership, revisions, feedback, favorites and state stay. Restoring puts the artifact back in its folders. |
| Update time | Archiving and restoring do not change `updated_at`. |
| New content | A content or metadata update, or a restored revision, returns the artifact to the library. A failed update keeps it archived. |
| Permission | The verified uploader or an administrator, as for hide and delete. MCP uses the delete policy and the `artifacts:visibility` scope. |
| Audit | One `artifact.archive` or `artifact.unarchive` event for each artifact that changes. |

`POST /api/archive` and `archive_artifacts` take up to 100 artifacts in one transaction. The HTTP
action is `archive`, `keep` or `undo`. `keep` says that an artifact belongs in the library: it
restores an archived one, and Tidy up leaves it alone for 180 days. `undo` only reverses an
archive. `archive_artifacts` with `archived: false` means `keep`. Both report `changed`, `unchanged` and `refused`. `refused` does not tell a missing artifact from one
in another organization.

### Tidy up

The library suggests artifacts that look finished. The rules run when the gallery loads. There is
no job, no model and no stored list. A person archives or keeps the suggestions; nothing is
archived automatically.

| Rule | Limit |
|---|---|
| Its category is Archive or Archived | None |
| Nobody has opened it | 60 days since its last content change |
| Part of a batch: three or more names that share their first words, from one publisher | 14 days without use, for every member |
| Opened before | 180 days without use |

"Use" is a content change or a visit. Category and visibility edits do not count, because they
also change `updated_at`. Administrator visits are recorded in `last_opened_at` at most once a day.
They stay out of audience analytics. Older administrator visits are unknown, so the three rules about
use count only the days since migration 46 ran. They stay silent for the first 14, 60 and 180 days.

An artifact is never suggested when it is hidden, is a favorite, has a public link, feedback, live
data, saved state or an armed reminder, or was kept in the last 180 days. A viewer sees only
suggestions that they may archive. The library mentions five or more suggestions at most once a
week in each browser.

The rules were compared with a hand-made list of 326 artifacts in one organization that its
administrator accepted, with 112 selected for the archive. The category and batch rules suggested
47, and 44 of them were selected. Without the limit on recorded days, "nobody has opened it" added
24, and only 4 were selected: the others were mostly reference documents that administrators may
have read.

## Alternatives

- **Use `hidden`.** It means "unlisted", and administrators work with hidden artifacts in the main
  list. Two meanings in one flag would make either one unreliable.
- **An Archive folder.** An artifact can be in several folders, so folder membership cannot take
  it out of the library or out of its other folders.
- **A weekly job or a model that files artifacts.** The rules need no history beyond the
  database, and a list that is computed on request is never out of date.
- **Delete with a recovery period.** Old links in chats and tickets would stop working.

## Consequences

- An agent that looks for its earlier work with `list_artifacts` can miss an archived artifact.
  `archived_count` tells it to look again. Publishing with the same `artifact_key` still updates
  the archived artifact.
- A page that a job updates every hour returns to the library at the next update. That is
  intended, because it is current work.
- An older server version ignores the column and lists archived artifacts again. Nothing is lost.
