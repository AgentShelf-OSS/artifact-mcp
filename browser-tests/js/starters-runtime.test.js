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
          <button type="button" id="starter-rebuild" hidden>Rebuild</button><button id="starter-edit-inputs">Edit inputs</button><button id="starter-copy-prompt">Copy</button>
        </section>
      </section>`;
    let copied;
    runInNewContext(promptScript, {
      document: doc, navigator: { clipboard: { async writeText(text) { copied = text; } } },
      window: doc.defaultView,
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

test("prompt drafts survive browser Back for the same signed-in viewer and include manual prompt edits", async () => {
  const frames = [];
  const values = new Map();
  const storage = {
    getItem(key) { return values.get(key) || null; },
    setItem(key, value) { values.set(key, String(value)); },
    removeItem(key) { values.delete(key); },
  };
  function page(origin, identity = "viewer@example.test", session = storage, rejectClipboard = false) {
    const frame = document.createElement("iframe");
    frames.push(frame);
    document.body.append(frame);
    const doc = frame.contentDocument;
    const sampleOpener = origin === "catalog"
      ? '<a data-preview-starter href="https://example.test/starters/brief">Sample</a>'
      : "";
    doc.body.innerHTML = `
      <div class="workspace-identity"><strong>${identity}</strong></div>
      <li class="starter-card" data-starter="brief"></li><li class="starter-card" data-starter="kanban-tracker"></li>
      <div data-starter="brief" data-starter-name="Decision brief" data-starter-summary="Compare options"
        data-starter-template="{{topic}} | {{audience}} | {{sources}}">
        <button data-use-starter>Use decision brief</button>${sampleOpener}
      </div>
      ${origin === "catalog" ? `<div data-starter="kanban-tracker" data-starter-name="Kanban tracker" data-starter-summary="Track the work"
        data-starter-template="{{topic}} | {{audience}} | {{sources}}"><button data-use-starter>Use Kanban tracker</button>
        <a data-preview-starter href="https://example.test/starters/kanban-tracker">Sample</a></div>` : ""}
      <a href="https://example.test/settings">Administration</a>
      <section id="starter-prompt" hidden>
        <a id="starter-prompt-all" href="https://example.test/starters?catalog=1">All starters</a>
        <a id="starter-prompt-sample" href="https://example.test/starters/brief">Try sample</a>
        <button id="starter-prompt-close">Close</button><h2 id="starter-prompt-title"></h2>
        <form id="starter-prompt-form"><p id="starter-prompt-summary"></p>
          <input name="topic" required maxlength="250"><input name="audience" maxlength="250">
          <textarea name="sources" maxlength="2000"></textarea>
          <button type="button" id="starter-example">Example</button><button type="submit">Review</button>
        </form><p id="starter-prompt-instructions"></p>
        <section id="starter-prompt-review" hidden><textarea id="starter-prompt-text"></textarea>
          <p id="starter-copy-status"></p><button type="button" id="starter-rebuild" hidden>Rebuild from inputs</button><button type="button" id="starter-edit-inputs">Edit inputs</button>
          <button type="button" id="starter-copy-prompt">Copy</button></section>
      </section>
      <dialog id="starter-handoff-status"><p data-handoff-message></p>
        <textarea data-handoff-copy-area hidden></textarea><div data-handoff-actions></div>
        <form method="dialog"><button autofocus>Stay here</button><a data-handoff-leave>Leave without saving</a></form></dialog>`;
    if (origin === "sample") {
      doc.body.insertAdjacentHTML("afterbegin", '<a data-back-to-starters href="https://example.test/starters?catalog=1&q=kanban&kind=tool&starter=kanban-tracker">All starters</a>');
    }
    const copied = [];
    const view = frame.contentWindow;
    runInNewContext(promptScript, {
      document: doc, window: view,
      navigator: { clipboard: { async writeText(text) {
        if (rejectClipboard) throw new Error("clipboard unavailable");
        copied.push(text);
      } } },
      URL, sessionStorage: session, location: new URL(origin === "catalog"
        ? "https://example.test/starters?catalog=1" : "https://example.test/starters/brief?q=kanban&kind=tool&starter=kanban-tracker"),
    });
    // Prevent real navigation after the handoff listener has saved the draft.
    doc.addEventListener("click", event => {
      if (event.target.closest("a")) event.preventDefault();
    });
    return {doc, window: view, copied, get: selector => doc.querySelector(selector)};
  }

  try {
    const catalog = page("catalog");
    catalog.get("[data-use-starter]").click();
    catalog.get("[name=topic]").value = "Plan the launch";
    catalog.get("[name=audience]").value = "The release team";
    catalog.get("[name=sources]").value = "Roadmap and risk notes";
    catalog.get("[type=submit]").click();
    catalog.get("#starter-prompt-text").value = "Carefully edited prompt text";
    catalog.get("#starter-prompt-text").dispatchEvent(new Event("input", {bubbles:true}));
    catalog.get("#starter-prompt-sample").click();
    assert.ok(values.has("artifact-starter-prompt-handoff-v1"));

    const sample = page("sample");
    assert.equal(values.has("artifact-starter-prompt-handoff-v1"), true,
      "the per-tab draft snapshot stays available for browser Back");
    sample.get("[data-use-starter]").click();
    assert.equal(sample.get("#starter-prompt-all").getAttribute("href"),
      "https://example.test/starters?catalog=1&q=kanban&kind=tool&starter=kanban-tracker",
      "sample prompt returns to the filtered catalog and selected starter");
    sample.get("#starter-prompt-close").click();
    sample.get("[data-use-starter]").click();
    assert.equal(sample.get("[name=topic]").value, "Plan the launch");
    assert.equal(sample.get("[name=audience]").value, "The release team");
    assert.equal(sample.get("[name=sources]").value, "Roadmap and risk notes");
    assert.equal(sample.get("#starter-prompt-text").value, "Carefully edited prompt text");
    sample.get("#starter-prompt-all").click();

    const returned = page("catalog");
    returned.get("[data-use-starter]").click();
    assert.equal(returned.get("[name=topic]").value, "Plan the launch");
    assert.equal(returned.get("#starter-prompt-text").value, "Carefully edited prompt text");
    returned.get("#starter-prompt-sample").click();
    assert.ok(values.has("artifact-starter-prompt-handoff-v1"));

    // Returning from the sample's page-level link must carry the draft even when
    // the prompt editor is closed on that page.
    const sampleHome = page("sample");
    sampleHome.get("[data-back-to-starters]").click();
    assert.ok(values.has("artifact-starter-prompt-handoff-v1"));
    const catalogAfterSample = page("catalog");
    catalogAfterSample.get("[data-use-starter]").click();
    assert.equal(catalogAfterSample.get("[name=topic]").value, "Plan the launch");
    assert.equal(catalogAfterSample.get("#starter-prompt-text").value, "Carefully edited prompt text");

    // Closing the editor keeps its draft available when the user then opens the sample.
    const closed = page("catalog");
    closed.get("[data-use-starter]").click();
    closed.get("[name=topic]").value = "A closed editor draft";
    closed.get("[name=topic]").dispatchEvent(new Event("input", {bubbles:true}));
    closed.get("#starter-prompt-text").value = "A closed manual edit";
    closed.get("#starter-prompt-text").dispatchEvent(new Event("input", {bubbles:true}));
    closed.get("#starter-prompt-close").click();
    const drawer = closed.doc.createElement("dialog");
    drawer.innerHTML = '<a href="https://example.test/starters?catalog=1">Starters</a>';
    closed.doc.body.append(drawer);
    drawer.showModal();
    drawer.querySelector("a").click();
    assert.equal(drawer.open, false, "same-page Starters dismisses navigation");
    closed.get("[data-use-starter]").click();
    assert.equal(closed.get("#starter-prompt-text").value, "A closed manual edit");
    closed.get("#starter-prompt-close").click();
    closed.get("[data-preview-starter]").click();
    assert.ok(values.has("artifact-starter-prompt-handoff-v1"));
    const sampleAfterClose = page("sample");
    sampleAfterClose.get("[data-use-starter]").click();
    assert.equal(sampleAfterClose.get("[name=topic]").value, "A closed editor draft");
    assert.equal(sampleAfterClose.get("#starter-prompt-text").value, "A closed manual edit");
    sampleAfterClose.get("#starter-prompt-all").click();
    assert.ok(values.has("artifact-starter-prompt-handoff-v1"));

    const wrongViewer = page("sample", "different@example.test");
    assert.equal(values.has("artifact-starter-prompt-handoff-v1"), false, "other viewer cannot consume the draft");
    wrongViewer.get("[data-use-starter]").click();
    assert.equal(wrongViewer.get("[name=topic]").value, "");
    assert.equal(wrongViewer.get("#starter-prompt-text").value, "");

    // Other workspace destinations also preserve the active editor, including
    // a return through Administration.
    const adminHop = page("catalog");
    adminHop.get("[data-use-starter]").click();
    adminHop.get("[name=topic]").value = "Keep through administration";
    adminHop.get("[name=topic]").dispatchEvent(new Event("input", {bubbles:true}));
    adminHop.get("a[href$='/settings']").click();
    assert.ok(values.has("artifact-starter-prompt-handoff-v1"));

    const afterAdmin = page("catalog");
    afterAdmin.get("[data-use-starter]").click();
    assert.equal(afterAdmin.get("[name=topic]").value, "Keep through administration");
    afterAdmin.get("#starter-prompt-close").click();
    afterAdmin.get("a[href$='/settings']").click();
    assert.ok(values.has("artifact-starter-prompt-handoff-v1"), "a closed editor survives the same trip");

    // Keep an earlier draft when a blank or different starter is active during
    // another full-page hop. The snapshot remains available in this tab.
    for (const secondTopic of ["", "Plan the board migration"]) {
      const multi = page("catalog");
      const uses = multi.doc.querySelectorAll("[data-use-starter]");
      uses[0].click();
      multi.get("[name=topic]").value = "Plan the mountain trip";
      multi.get("[name=topic]").dispatchEvent(new Event("input", {bubbles:true}));
      multi.get("#starter-prompt-text").value = "Trip prompt edited by hand";
      multi.get("#starter-prompt-text").dispatchEvent(new Event("input", {bubbles:true}));
      multi.get("#starter-prompt-close").click();
      uses[1].click();
      if (secondTopic) {
        multi.get("[name=topic]").value = secondTopic;
        multi.get("[name=topic]").dispatchEvent(new Event("input", {bubbles:true}));
      }
      multi.get("#starter-prompt-sample").click();
      const onSample = page("sample");
      assert.equal(values.has("artifact-starter-prompt-handoff-v1"), true);
      onSample.get("[data-back-to-starters]").click();
      const backAtCatalog = page("catalog");
      backAtCatalog.get("[data-use-starter]").click();
      assert.equal(backAtCatalog.get("[name=topic]").value, "Plan the mountain trip");
      assert.equal(backAtCatalog.get("#starter-prompt-text").value, "Trip prompt edited by hand");
      backAtCatalog.get("#starter-prompt-close").click();
      backAtCatalog.doc.querySelectorAll("[data-use-starter]")[1].click();
      assert.equal(backAtCatalog.get("[name=topic]").value, secondTopic);
    }

    const failingStorage = {getItem() { return null; }, removeItem() {}, setItem() { throw new Error("blocked"); }};
    const blockedAdmin = page("catalog", "viewer@example.test", failingStorage);
    blockedAdmin.get("[data-use-starter]").click();
    blockedAdmin.get("[name=topic]").value = "Keep through administration";
    blockedAdmin.get("[name=topic]").dispatchEvent(new Event("input", {bubbles:true}));
    blockedAdmin.get("a[href$='/settings']").click();
    assert.equal(blockedAdmin.get("#starter-prompt").hidden, false, "failed handoff blocks Administration navigation");
    assert.equal(blockedAdmin.get("#starter-handoff-status").open, true);
    assert.equal(blockedAdmin.get("[data-handoff-leave]").href, "https://example.test/settings");

    const blockedClosedAdmin = page("sample", "viewer@example.test", failingStorage);
    blockedClosedAdmin.get("[data-use-starter]").click();
    blockedClosedAdmin.get("[name=topic]").value = "Keep closed through administration";
    blockedClosedAdmin.get("[name=topic]").dispatchEvent(new Event("input", {bubbles:true}));
    blockedClosedAdmin.get("#starter-prompt-text").value = "A closed manual edit";
    blockedClosedAdmin.get("#starter-prompt-text").dispatchEvent(new Event("input", {bubbles:true}));
    blockedClosedAdmin.get("#starter-prompt-close").click();
    blockedClosedAdmin.get("a[href$='/settings']").click();
    assert.equal(blockedClosedAdmin.get("#starter-prompt").hidden, false,
      "failed handoff reopens a closed editor and blocks Administration navigation");
    assert.equal(blockedClosedAdmin.get("#starter-prompt-text").value, "A closed manual edit");
    assert.equal(blockedClosedAdmin.get("#starter-handoff-status").open, true);

    const blocked = page("catalog", "viewer@example.test", failingStorage);
    blocked.get("[data-use-starter]").click();
    blocked.get("[name=topic]").value = "Keep this draft";
    blocked.get("#starter-prompt-sample").click();
    assert.equal(blocked.get("#starter-handoff-status").open, true, "failed handoff opens recovery");
    assert.equal(blocked.get("#starter-handoff-status [data-handoff-actions] button").textContent, "Copy brief");

    const incomplete = page("catalog", "viewer@example.test", failingStorage);
    incomplete.get("[data-use-starter]").click();
    const type = (field, value) => {
      incomplete.get(field).value = value;
      incomplete.get(field).dispatchEvent(new Event("input", {bubbles: true}));
    };
    type("[name=topic]", "Obsolete topic");
    type("[name=topic]", "");
    type("[name=sources]", "New material");
    incomplete.get("#starter-prompt-sample").click();
    incomplete.get("[data-handoff-actions] button").click();
    await Promise.resolve();
    assert.equal(incomplete.copied.at(-1), "Sources: New material");
    assert.equal(incomplete.get("[data-handoff-leave]").href, "https://example.test/starters/brief");
    assert.equal(incomplete.get("#starter-handoff-status").open, true);

    incomplete.get("#starter-handoff-status").close();
    type("[name=topic]", "First topic");
    type("#starter-prompt-text", "Edited by hand");
    type("[name=audience]", "Updated team");
    assert.equal(incomplete.get("#starter-prompt-text").value, "Edited by hand");
    incomplete.get("#starter-rebuild").click();
    assert.equal(incomplete.get("#starter-prompt-text").value, "First topic | Updated team | New material");

    const blockedClosed = page("catalog", "viewer@example.test", failingStorage);
    blockedClosed.get("[data-use-starter]").click();
    blockedClosed.get("[name=topic]").value = "Keep this closed draft";
    blockedClosed.get("[name=topic]").dispatchEvent(new Event("input", {bubbles:true}));
    blockedClosed.get("#starter-prompt-close").click();
    blockedClosed.get("[data-preview-starter]").click();
    assert.equal(blockedClosed.get("#starter-handoff-status").open, true, "failed handoff opens recovery");
    assert.equal(blockedClosed.get("#starter-prompt").hidden, false, "single draft can still be edited");

    // If the saved draft's starter is absent from the destination page, keep a
    // visible recovery panel with copy and explicit leave actions.
    const unknownDraft = {
      version: 2,
      identity: "viewer@example.test",
      slug: "kanban-tracker",
      drafts: {"kanban-tracker": {fields: {topic: "Keep this sample draft", audience: "", sources: ""},
        prompt: "Copy this sample prompt", promptEdited: true}},
      expiresAt: Date.now() + 60_000,
    };
    const failingOtherStorage = {
      getItem() { return JSON.stringify(unknownDraft); },
      removeItem() {},
      setItem() { throw new Error("blocked"); },
    };
    const blockedOtherSample = page("sample", "viewer@example.test", failingOtherStorage);
    blockedOtherSample.get("[data-back-to-starters]").click();
    assert.equal(blockedOtherSample.get("#starter-handoff-status").open, true);
    assert.equal(blockedOtherSample.get("#starter-handoff-status").querySelector("[data-handoff-leave]").textContent,
      "Leave without saving");
    assert.equal(blockedOtherSample.get("#starter-handoff-status").querySelector("[data-handoff-copy-area]").hidden, true);
    assert.equal(blockedOtherSample.doc.activeElement, blockedOtherSample.get("#starter-handoff-status [autofocus]"),
      "failed hidden-page handoff focuses the visible recovery panel");
    blockedOtherSample.get("#starter-handoff-status").querySelector("[data-handoff-actions] button").click();
    await Promise.resolve();
    assert.match(blockedOtherSample.copied.at(-1), /Manual prompt:\nCopy this sample prompt/);
    blockedOtherSample.get("#starter-handoff-status [autofocus]").click();
    assert.equal(blockedOtherSample.get("#starter-handoff-status").open, false);
  } finally {
    frames.forEach(frame => frame.remove());
  }
});
