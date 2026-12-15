import { assert, readText, runInNewContext, test } from "./harness.js";

const source = await readText("assets/starters-runtime.js");
const window = {};
runInNewContext(source, { window, TextEncoder, structuredClone });
const { create, encodeCsv } = window.StarterPreviewRuntime;
const csv = (rows, filename = "sample.csv") => encodeCsv({ type: "download:csv", filename, rows });

test("CSV escapes cells, preserves Unicode and CRLF, and neutralizes formulas", () => {
  assert.deepEqual(structuredClone(csv([["Text", "Status"], ['é, "quote"\nline', "  =foo"], ["+sum", "\t@macro"]])), {
    filename: "sample.csv", rowCount: 2,
    content: '"Text","Status"\r\n"é, ""quote""\nline","\'  =foo"\r\n"\'+sum","\'\t@macro"\r\n',
  });
});

test("CSV rejects foreign protocols, malformed cells and filename tricks", () => {
  for (const name of ["https://x/y.csv", "../x.csv", "x\\y.csv", "x.csv\n", "x.txt", "é.csv", "x".repeat(61) + ".csv"]) {
    assert.equal(csv([["Header"]], name), null);
  }
  for (const rows of [[], [[]], [["H"], ["a", "b"]], [["H"], [23]], [["H"], [new Uint8Array(1)]],
    [Array(65).fill("x")], Array(10002).fill(["x"]), [["😀".repeat(262144)]], [['"'.repeat(524288)]]]) {
    assert.equal(csv(rows), null);
  }
  assert.equal(encodeCsv({ type: "download:file", filename: "x.csv", rows: [["x"]] }), null);
  assert.equal(encodeCsv({ type: "download:csv", filename: "x.csv", url: "https://example.test", rows: [["x"]] }), null);
  assert.equal(csv([["x".repeat(1024 * 1024 - 4)]]).content.length, 1024 * 1024);
  assert.equal(csv([["x".repeat(1024 * 1024 - 3)]]), null);
});

const fixtures = {
  state: [
    { scope: "org", key: "board", initial: { v: 2, items: [{ id: "one", title: "Before" }] } },
    { scope: "viewer", key: "progress", initial: null },
  ],
  queries: [{ binding: "service-status", operation: "status", data: { rows: [{ id: "test" }] } }],
  teammate: { key: "board", item_id: "one", patch: { title: "Teammate" } },
};

function adapter() {
  const events = [];
  const runtime = create(fixtures, { reminders: true, post: message => events.push(structuredClone(message)), log() {} });
  return {
    simulate: runtime.simulate,
    send(message) {
      runtime.handle(message);
      return events.splice(0);
    },
  };
}

test("preview state isolates viewer and org slots, conflicts and reset", () => {
  const first = adapter();
  const ready = first.send({ type: "state:hello" })[0];
  assert.deepEqual(ready.viewer, { name: "Sample viewer", id: "sample-viewer" });
  assert.deepEqual(ready.keys, [{ key: "board", revision: 1 }]);
  assert.deepEqual(ready.viewerKeys, []);
  assert.equal(first.send({ type: "state:get", scope: "viewer", key: "board" })[0].reason, "bad_key");
  assert.equal(first.send({ type: "state:get", scope: "viewer", key: "progress" })[0].revision, 0);
  assert.equal(first.send({ type: "state:set", scope: "viewer", key: "progress", value: [] })[0].reason, "bad_key");
  assert.equal(first.send({ type: "state:set", scope: "viewer", key: "progress", value: [], ifRevision: 0 })[0].revision, 1);
  assert.equal(first.simulate(), true);
  const stale = first.send({ type: "state:set", key: "board", value: { v: 2, items: [] }, ifRevision: 1 });
  assert.equal(stale[0].value.items[0].title, "Teammate");
  assert.equal(stale[0].revision, 2);
  assert.equal(stale[0].conflict, true);
  assert.equal(stale[1].reason, "conflict");
  const second = adapter();
  assert.equal(second.send({ type: "state:get", key: "board" })[0].value.items[0].title, "Before");
  assert.equal(second.send({ type: "state:get", scope: "viewer", key: "progress" })[0].revision, 0);
});

test("preview data and reminders are limited to named fixtures and the reminder budget", () => {
  const runtime = adapter();
  const query = { type: "data:query", requestId: "test", binding: "service-status", operation: "status", params: {} };
  assert.equal(runtime.send(query)[0].data.rows[0].id, "test");
  assert.equal(runtime.send({ ...query, operation: "elsewhere" })[0].reason, "bad_params");
  assert.equal(runtime.send({ ...query, stream: true })[0].reason, "bad_params");
  const reminder = { type: "reminder:set", title: "Synthetic", requestId: "repeat", delaySeconds: 3600 };
  for (let index = 0; index < 16; index += 1) {
    assert.equal(runtime.send({ ...reminder, key: `key-${index}` })[0].type, "reminder:saved");
  }
  assert.equal(runtime.send({ ...reminder, key: "overflow" })[0].reason, "reminder_limit");
  assert.equal(runtime.send({ ...reminder, type: "reminder:clear", key: "key-0" })[0].type, "reminder:cleared");
  assert.equal(runtime.send({ ...reminder, key: "overflow" })[0].type, "reminder:saved");
});

const catalogScript = await readText("assets/starters-catalog.js");
const promptScript = await readText("assets/starters-prompt.js");

test("catalogue restores replacement search, counts capabilities, and carries filters into a sample", () => {
  const doc = document.implementation.createHTMLDocument();
  doc.body.innerHTML = `
    <input id="starter-search">
    <select id="starter-feature"><option value="">Any</option><option value="csv-export" data-label="CSV export">CSV export</option></select>
    <div class="starter-tabs">
      <button data-kind="all"><small></small></button>
      <button data-kind="document"><small></small></button>
      <button data-kind="tool"><small></small></button>
    </div>
    <button id="clear-starter-filters"></button><span id="starter-count"></span>
    <div id="starter-grid">
      <div class="starter-card" data-starter="brief" data-starter-kind="document" data-starter-uses="">
        <button aria-controls="brief" data-select-starter>Decision brief</button>
      </div>
      <div class="starter-card" data-starter="tracker" data-starter-kind="tool" data-starter-uses="csv-export">
        <button aria-controls="tracker" data-select-starter>Kanban tracker</button>
      </div>
      <section id="brief"><h2>Decision brief</h2><a data-preview-starter href="/starters/brief">Try sample</a></section>
      <section id="tracker"><h2>Kanban tracker</h2><p>Replaces Trello</p><a data-preview-starter href="/starters/tracker">Try sample</a></section>
    </div>
    <div id="starter-empty" hidden></div>`;
  const location = new URL("https://test.invalid/starters?catalog=1&q=trello+tracker&kind=tool&uses=csv-export");
  const history = { replaceState(_state, _title, url) { location.href = url.href; } };
  runInNewContext(catalogScript, {
    document: doc, window: new EventTarget(), URL, URLSearchParams, location, history,
  });
  const get = selector => doc.querySelector(selector);
  assert.equal(get("#starter-count").textContent, "1");
  assert.equal(get("[data-starter=brief]").hidden, true);
  assert.equal(get("#tracker").hidden, false);
  assert.equal(get("[data-label]").textContent, "CSV export (1)");
  assert.equal(
    get("#tracker a").getAttribute("href"),
    "/starters/tracker?q=trello+tracker&kind=tool&uses=csv-export&starter=tracker",
  );
  get("[data-kind=document]").click();
  assert.equal(get("#starter-empty").hidden, false);
  assert.equal(get("[data-label]").textContent, "CSV export (0)");
  get("#clear-starter-filters").click();
  assert.equal(location.search, "?catalog=1");
  assert.equal(get("#starter-count").textContent, "2");
  assert.equal(get("#brief").hidden, false);
});

test("prompt review preserves manual text until regeneration and copies the edited draft", async () => {
  const testFrame = document.createElement("iframe");
  document.body.append(testFrame);
  try {
    const doc = testFrame.contentDocument;
    doc.body.innerHTML = `
      <div data-starter="brief" data-starter-name="Decision brief" data-starter-summary="Compare options"
        data-starter-template="{{topic}} | {{audience}} | {{sources}}" data-example-topic="Pick a queue">
        <button data-use-starter>Use</button>
      </div>
      <section id="starter-prompt" hidden><a id="starter-prompt-sample"></a>
        <h2 id="starter-prompt-title"></h2><button id="starter-prompt-close">Close</button>
        <form id="starter-prompt-form">
          <p id="starter-prompt-summary"></p>
          <input name="topic" required><input name="audience"><textarea name="sources"></textarea>
          <button type="button" id="starter-example">Example</button><button type="submit">Review</button>
        </form>
        <p id="starter-prompt-instructions"></p>
        <section id="starter-prompt-review" hidden>
          <textarea id="starter-prompt-text"></textarea><p id="starter-copy-status"></p>
          <button id="starter-edit-inputs">Edit inputs</button><button id="starter-copy-prompt">Copy</button>
        </section>
      </section>`;
    let copied;
    runInNewContext(promptScript, {
      document: doc, navigator: { clipboard: { async writeText(text) { copied = text; } } },
    });
    const get = selector => doc.querySelector(selector);
    get("[data-use-starter]").click();
    assert.equal(get("#starter-prompt-title").textContent, "Decision brief");
    get("#starter-example").click();
    get("[type=submit]").click();
    assert.equal(get("#starter-prompt-text").value, "Pick a queue | Confirm the intended audience with me. | Ask me for the source material before building.");
    assert.equal(get("#starter-prompt-text").selectionStart, 0);
    get("#starter-prompt-text").value = "My edited prompt";
    get("#starter-edit-inputs").click();
    assert.equal(doc.activeElement, get("[name=topic]"));
    assert.equal(get("#starter-prompt-review").hidden, false);
    get("#starter-copy-prompt").click();
    await Promise.resolve();
    assert.equal(copied, "My edited prompt");
    get("[name=topic]").value = "Use {{sources}} literally";
    get("[name=topic]").dispatchEvent(new Event("input", {bubbles:true}));
    get("[type=submit]").click();
    assert.ok(get("#starter-prompt-text").value.startsWith("Use {{sources}} literally |"));
  } finally {
    testFrame.remove();
  }
});
