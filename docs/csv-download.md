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
