# 28. Artifact archive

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

`POST /api/archive` and `archive_artifacts` take up to 100 artifacts in one transaction. They
report `changed`, `unchanged` and `refused`. `refused` does not tell a missing artifact from one
in another organization.

## Alternatives

- **Use `hidden`.** It means "unlisted", and administrators work with hidden artifacts in the main
  list. Two meanings in one flag would make either one unreliable.
- **An Archive folder.** An artifact can be in several folders, so folder membership cannot take
  it out of the library or out of its other folders.
- **Delete with a recovery period.** Old links in chats and tickets would stop working.

## Consequences

- An agent that looks for its earlier work with `list_artifacts` can miss an archived artifact.
  `archived_count` tells it to look again. Publishing with the same `artifact_key` still updates
  the archived artifact.
- A page that a job updates every hour returns to the library at the next update. That is
  intended, because it is current work.
- An older server version ignores the column and lists archived artifacts again. Nothing is lost.
