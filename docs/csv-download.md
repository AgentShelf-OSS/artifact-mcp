# CSV downloads in the artifact viewer

In a signed-in current artifact viewer, the sandboxed artifact can request a CSV export.
Send this message from the artifact frame. Include a header row, even when there are no data rows.

```js
parent.postMessage({
  type: "download:csv",
  filename: "kanban-tracker.csv",
  rows: [["Title", "Stage"], ["Example", "Doing"]],
}, "*");
```

`filename` must be at most 64 ASCII characters, start with a letter or digit, and end in lowercase
`.csv`. The remaining characters can be letters, digits, periods, underscores or hyphens. Two
consecutive periods are invalid. `rows` must be a rectangular array of string arrays with 1–64
columns and at most 10,001 rows including the header. The finished UTF-8 file may be at most 1 MiB.
The viewer quotes every field, doubles quotes inside fields, and ends each record with CRLF. It
prefixes an apostrophe to formula-like fields that start with `=`, `+`, `-`, or `@`, including after
whitespace, and to fields that start with a tab, carriage return, or line feed.

The viewer shows the filename and the number of data rows in a confirmation dialog. Each download
requires its own confirmation. Cancel, Escape, dismissal, navigation, or a reload or replacement
of the frame discards the pending request. The viewer accepts one request at a time from the active
sandbox frame. It ignores invalid messages and does not send a reply.

After confirmation, the viewer creates a local `text/csv` Blob and releases its temporary URL.
The bridge takes no URL or binary payload and makes no network or storage requests. Raw pages,
public share pages, and historical views have no CSV bridge. The existing Download HTML link is
independent. Starter previews use a separate local adapter.

## Text files

The same broker also saves a plain text file. Send exactly these three keys from the artifact
frame; the text is saved as it is, including for `.json`, which is not parsed.

```js
parent.postMessage({
  type: "download:text",
  filename: "diary.md",
  text: "# Diary\n\nDay one.\n",
}, "*");
```

The file name follows the CSV rules: at most 64 ASCII characters, starting with a letter or
digit, with letters, digits, periods, underscores or hyphens, and no two consecutive periods.
The extension decides the type and must be lowercase: `.txt` (`text/plain`), `.md`
(`text/markdown`), or `.json` (`application/json`), all with `charset=utf-8`. `.html` and `.svg`
are refused because a saved file opens outside the viewer's sandbox. `text` must be a non-empty
string whose UTF-8 form is at most 1 MiB.

The viewer shows the file name, the size in bytes or KB, and a preview of the first 20 lines
and at most 2,000 characters as plain text. If the preview is cut, the dialog says so. Each
download requires its own confirmation, one request of either kind waits at a time, and the
same frame, navigation, and no-reply rules as CSV apply. After confirmation, the viewer creates
a local Blob of the matching type and releases its temporary URL. Raw pages, public share pages,
and historical views have no text bridge either.
