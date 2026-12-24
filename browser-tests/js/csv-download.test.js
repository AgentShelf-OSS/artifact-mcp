import { test, assert, readText, runInNewContext } from "./harness.js";

const part = await readText("assets/shell/16-csv-download.js");
const encode = runInNewContext(part + "\nencodeViewerCsv", { TextEncoder });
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
