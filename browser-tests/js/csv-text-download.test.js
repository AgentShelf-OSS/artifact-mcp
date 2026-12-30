import { test, assert, readText, runInNewContext } from "./harness.js";

const part = await readText("assets/shell/16-download.js");
const encode = runInNewContext(part + "\nencodeViewerCsv", { TextEncoder });
// Tolerate the pre-change shell so the new cases fail individually, not at load.
const encodeText = runInNewContext(
  part + "\ntypeof encodeViewerText === 'function' ? encodeViewerText : null", { TextEncoder });
const formatSize = runInNewContext(
  part + "\ntypeof formatViewerDownloadSize === 'function' ? formatViewerDownloadSize : null", { TextEncoder });
const textRequest = (text, filename = "notes.md") => ({ type: "download:text", filename, text });
const needText = () => assert.ok(encodeText, "encodeViewerText is not defined");
const request = (rows, filename = "report-1.2.csv") => ({ type: "download:csv", filename, rows });

test("quotes fields and protects formula prefixes with UTF-8 and CRLF output", () => {
  const result = encode(request([
    ["Title", "Value", "Notes", "Other"],
    ['RÉSUMÉ, "draft"', "  =2+2", "line 1\nline 2", "\uFEFF  +45"],
    ["\ttext", "  @SUM(12)", "-12", "   safe"],
  ]));
  assert.deepEqual(structuredClone(result), {
    filename: "report-1.2.csv", rowCount: 2,
    content: `"Title","Value","Notes","Other"\r\n"RÉSUMÉ, ""draft""","'  =2+2","line 1\nline 2","'\uFEFF  +45"\r\n"'\ttext","'  @SUM(12)","'-12","   safe"\r\n`,
    previewRows: [
      ["Title", "Value", "Notes", "Other"],
      ["RÉSUMÉ, \"draft\"", "'  =2+2", "line 1\nline 2", "'\uFEFF  +45"],
      ["'\ttext", "'  @SUM(12)", "'-12", "   safe"],
    ],
  });
  assert.equal(encode(request([["Header"]])).rowCount, 0);
});

test("rejects other types, URLs, unsafe filenames, binary, and nonrectangular data", () => {
  const header = [["Header"]];
  for (const filename of ["", "../a.csv", ".a.csv", "a..b.csv", "a/b.csv", "a\\b.csv", "a.csv\n",
    "a.csv\0", "a.CSV", "a.xlsx", "hé.csv", "https://example.com/a.csv", "a".repeat(61) + ".csv"]) {
    assert.equal(encode(request(header, filename)), null, JSON.stringify(filename));
  }
  const invalid = [
    null, {}, { ...request(header), type: "download:request" },
    { ...request(header), url: "https://example.test/report.csv" },
    { ...request(header), bytes: new Uint8Array([1]) },
    ...[[], [[]], [["a"], ["b", "c"]], [[1]], [Array(2)], [[{}]], [["a"], "b"],
      [[new Uint8Array([1])]], Array(10002).fill([""]), [Array(65).fill("")]].map(rows => request(rows)),
  ];
  for (const message of invalid) assert.equal(encode(message), null);
  assert.equal(encode(request([Array(64).fill("")], "a".repeat(60) + ".csv")).rowCount, 0);
  assert.equal(encode(request(Array(10001).fill([""]))).rowCount, 10000);
});

test("previews only a few bounded rows using spreadsheet-safe values", () => {
  const result = encode(request([
    ["Name", "Value"], ["A", "1"], ["B", "2"], ["C", "3"], ["D", "4"], ["E", "5"], ["F", "6"],
  ]));
  assert.equal(result.rowCount, 6);
  assert.equal(result.previewRows.length, 5);
  assert.equal(result.previewRows[0][0], "Name");
  assert.equal(result.previewRows.at(-1)[0], "D");
  const long = encode(request([["Value"], ["x".repeat(500)]]));
  assert.equal(long.previewRows[1][0].length, 160);
});

test("counts encoded bytes including CRLF, escaping and spreadsheet protection", () => {
  const max = 1024 * 1024;
  const value = "é".repeat((max - 4) / 2);
  const exact = encode(request([[value]]));
  assert.equal(new TextEncoder().encode(exact.content).length, max);
  for (const oversized of [value + "a", "a".repeat(max), '"'.repeat(max / 2), "=" + "x".repeat(max - 5)]) {
    assert.equal(encode(request([[oversized]])), null);
  }
  const twoRows = [["a"], ["x".repeat(max - 9)]];
  assert.equal(new TextEncoder().encode(encode(request(twoRows)).content).length, max);
  twoRows[1][0] += "x";
  assert.equal(encode(request(twoRows)), null);
});

test("text downloads accept the three extensions, save the text as it is, and report size", () => {
  needText();
  assert.deepEqual(structuredClone(encodeText(textRequest("# Diary\n\nDay one.\n"))), {
    filename: "notes.md", mime: "text/markdown;charset=utf-8",
    content: "# Diary\n\nDay one.\n", sizeBytes: new TextEncoder().encode("# Diary\n\nDay one.\n").length,
    preview: "# Diary\n\nDay one.\n", truncated: false,
  });
  assert.equal(encodeText(textRequest("plain", "a.txt")).mime, "text/plain;charset=utf-8");
  // .json is not parsed: invalid JSON still saves exactly as sent.
  assert.equal(encodeText(textRequest("{not json", "a.json")).mime, "application/json;charset=utf-8");
  assert.equal(encodeText(textRequest("a.html.txt", "a.html.txt")).filename, "a.html.txt");
  assert.equal(encodeText(textRequest("x", "a".repeat(60) + ".txt")).filename.length, 64);
  assert.equal(encodeText(textRequest("x", "a".repeat(61) + ".md")).filename.length, 64);
});

test("text downloads reject other extensions and unsafe filenames, sharing the CSV rules", () => {
  needText();
  for (const filename of ["", "a.html", "a.svg", "a.csv", "a.txt.html", "a.xml", "a", "a.TXT",
    "a.MD", "a.Json", ".txt", ".md", "a..txt", "a..md", "a/txt", "a\\b.txt", "a.txt\n",
    "a.txt\r", "a.txt\0", "hé.txt", "../a.txt", "https://example.com/a.txt",
    "a".repeat(61) + ".txt", "a".repeat(62) + ".md", "a".repeat(61) + ".json"]) {
    assert.equal(encodeText(textRequest("x", filename)), null, JSON.stringify(filename));
  }
});

test("text downloads require exactly type, filename and text as own properties", () => {
  needText();
  const invalid = [
    null, [], {}, "download:text", { ...textRequest("x"), type: "download:csv" },
    { ...textRequest("x"), url: "https://example.test/a.txt" },
    { ...textRequest("x"), extra: 1 }, { type: "download:text", filename: "a.txt" },
    { type: "download:text", text: "x" }, { type: "download:text", filename: "a.txt", text: "" },
    { type: "download:text", filename: "a.txt", text: 42 },
    { type: "download:text", filename: "a.txt", text: ["x"] },
    { type: "download:text", filename: "a.txt", text: new Uint8Array([120]) },
    { type: "download:text", filename: 42, text: "x" },
  ];
  for (const message of invalid) assert.equal(encodeText(message), null);
  const inherited = Object.create({ filename: "a.txt", text: "x" });
  inherited.type = "download:text";
  assert.equal(encodeText(inherited), null);
});

test("text downloads enforce the 1 MiB UTF-8 cap, including multi-byte characters", () => {
  needText();
  const max = 1024 * 1024;
  assert.equal(encodeText(textRequest("a".repeat(max))).sizeBytes, max);
  assert.equal(encodeText(textRequest("a".repeat(max + 1))), null);
  // Two-byte and four-byte characters: the UTF-16 length alone must not decide.
  assert.equal(encodeText(textRequest("é".repeat(max / 2))).sizeBytes, max);
  assert.equal(encodeText(textRequest("é".repeat(max / 2 + 1))), null);
  assert.equal(encodeText(textRequest("\u{1F600}".repeat(max / 4))).sizeBytes, max);
  assert.equal(encodeText(textRequest("\u{1F600}".repeat(max / 4 + 1))), null);
  assert.equal(encodeText(textRequest("a".repeat(max * 2))), null);
});

test("text previews keep at most 20 lines and 2000 characters and say when cut", () => {
  needText();
  const twenty = Array.from({ length: 20 }, (_, i) => "line " + i).join("\n");
  assert.equal(encodeText(textRequest(twenty)).truncated, false);
  assert.equal(encodeText(textRequest(twenty + "\n")).truncated, false);
  assert.equal(encodeText(textRequest(twenty + "\nline 20")).truncated, true);
  assert.equal(encodeText(textRequest(twenty + "\nline 20")).preview, twenty);
  assert.equal(encodeText(textRequest("x".repeat(2000))).truncated, false);
  const longLine = encodeText(textRequest("x".repeat(2001)));
  assert.equal(longLine.truncated, true);
  assert.equal(longLine.preview.length, 2000);
  const script = encodeText(textRequest("<script>alert(1)</script>"));
  assert.equal(script.preview, "<script>alert(1)</script>");
  assert.equal(script.truncated, false);
});

test("download sizes read as bytes or KB", () => {
  assert.ok(formatSize, "formatViewerDownloadSize is not defined");
  assert.equal(formatSize(0), "0 bytes");
  assert.equal(formatSize(1), "1 byte");
  assert.equal(formatSize(512), "512 bytes");
  assert.equal(formatSize(1024), "1 KB");
  assert.equal(formatSize(1536), "1.5 KB");
  assert.equal(formatSize(1024 * 1024), "1024 KB");
});

// --- Broker: one pending download of either kind, active frame only. ---

function makeBrokerHarness() {
  const dialogs = [];
  const resolvers = [];
  const fakeWindow = {
    location: { href: "https://viewer.test/artifact" },
    navigation: undefined,
    addEventListener() {},
    ArtifactDialogs: {
      confirm(options) {
        const dialog = document.createElement("dialog");
        dialog.className = "artifact-confirm-dialog";
        dialog.innerHTML = '<div class="artifact-confirm-body"><p></p></div>' +
          '<button type="submit">Confirm</button>';
        document.body.appendChild(dialog);
        try { dialog.showModal(); } catch { dialog.setAttribute("open", ""); }
        dialogs.push({ options, dialog });
        return new Promise(resolve => resolvers.push(resolve));
      },
    },
  };
  const createBroker = runInNewContext(
    part + "\ntypeof createViewerDownloadBroker === 'function' ? createViewerDownloadBroker : null",
    { TextEncoder, document, window: fakeWindow, URL, Blob, MutationObserver, setTimeout });
  assert.ok(createBroker, "createViewerDownloadBroker is not defined");
  const frame = document.createElement("iframe");
  frame.id = "download-test-frame-" + Math.random().toString(36).slice(2);
  document.body.appendChild(frame);
  const broker = createBroker(frame, () => {});
  return { createBroker, frame, broker, dialogs, resolvers, fakeWindow,
    cleanup() { for (const { dialog } of dialogs) dialog.remove(); frame.remove(); } };
}

const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const csvEvent = (h, filename = "report.csv") => ({
  data: { type: "download:csv", filename, rows: [["Header"], ["example"]] },
  source: h.frame.contentWindow, origin: "null",
});
const textEvent = (h, filename = "notes.md", text = "# Hi\n") => ({
  data: { type: "download:text", filename, text },
  source: h.frame.contentWindow, origin: "null",
});

test("broker holds one pending download: a text request waits behind a CSV one and vice versa", async () => {
  const h = makeBrokerHarness();
  try {
    assert.equal(h.broker.handle(csvEvent(h)), true);
    assert.equal(h.dialogs.length, 1);
    assert.equal(h.broker.status().pending, true);
    assert.equal(h.broker.handle(textEvent(h)), true);
    assert.equal(h.dialogs.length, 1, "text request must wait behind the CSV confirmation");
    h.resolvers.shift()(false);
    await tick();
    assert.equal(h.broker.status().pending, false);
    assert.equal(h.broker.handle(textEvent(h)), true);
    assert.equal(h.dialogs.length, 2);
    assert.equal(h.dialogs[1].options.title, "Download text file?");
    assert.equal(h.dialogs[1].options.subject, "notes.md");
    assert.match(h.dialogs[1].options.message, /5 bytes/);
    assert.equal(h.dialogs[1].options.action, "Download text file");
    assert.match(h.dialogs[1].dialog.textContent, /# Hi/);
    assert.equal(h.dialogs[1].dialog.querySelector(".viewer-text-preview pre").textContent, "# Hi\n");
    // The other way round: a CSV request waits behind a text confirmation.
    assert.equal(h.broker.handle(csvEvent(h, "second.csv")), true);
    assert.equal(h.dialogs.length, 2, "CSV request must wait behind the text confirmation");
    h.resolvers.shift()(false);
    await tick();
    assert.equal(h.broker.handle(csvEvent(h, "second.csv")), true);
    assert.equal(h.dialogs.length, 3);
    assert.equal(h.dialogs[2].options.title, "Download CSV?");
    h.resolvers.shift()(false);
    await tick();
  } finally { h.cleanup(); }
});

test("broker drops text requests from another window, origin, open dialog, or with an invalid message", async () => {
  const h = makeBrokerHarness();
  try {
    assert.equal(h.broker.handle({ ...textEvent(h), source: {} }), true);
    assert.equal(h.broker.handle({ ...textEvent(h), origin: "https://evil.test" }), true);
    assert.equal(h.broker.handle(textEvent(h, "evil.html")), true);
    assert.equal(h.dialogs.length, 0);
    assert.equal(h.broker.handle({ data: { type: "download:confirm" }, source: h.frame.contentWindow, origin: "null" }), false);
    const blocker = document.createElement("dialog");
    blocker.setAttribute("open", "");
    document.body.appendChild(blocker);
    assert.equal(h.broker.handle(textEvent(h)), true);
    assert.equal(h.dialogs.length, 0);
    blocker.remove();
    assert.equal(h.broker.handle(textEvent(h)), true);
    assert.equal(h.dialogs.length, 1);
    h.resolvers.shift()(false);
    await tick();
  } finally { h.cleanup(); }
});
