import { test, assert, readText, readShell, runInNewContext } from "./harness.js";

const shell = await readShell();
const start = shell.indexOf("  // Viewer review protocol.");
const end = shell.indexOf("  // End viewer review protocol.", start);
assert.ok(start > 0 && end > start, "the shell carries the viewer review protocol");
const raw = runInNewContext(
  shell.slice(start, end) + "\n({ parseDeckMessage, deckGoMessage, parseViewPosition, reviewCompareEscape, reviewArrowDecision, reviewDeckTarget })",
  {},
);
// Results cross from the sandbox realm; compare them as plain data.
const plain = (value) => (value === null || value === undefined ? value : JSON.parse(JSON.stringify(value)));
const protocol = Object.fromEntries(Object.entries(raw).map(([name, fn]) => [name, (...args) => plain(fn(...args))]));
const frameView = await readText("assets/viewer-frame-view.js") + await readText("assets/viewer-frame-escape.js");
const template = (await readText("templates/artifact-shell.html")) + (await readText("templates/artifact-shell-config.html"));
const review = await readText("templates/artifact-viewer-review.html");
const css = await readText("assets/viewer-review.css");

test("deck state requires the current version and instance with bounded integers", () => {
  const { parseDeckMessage } = protocol;
  assert.deepEqual(parseDeckMessage({ type: "artifact-deck:state", version: 1, instance: "a1", index: 2, count: 5 }, "a1"), { kind: "state", index: 2, count: 5 });
  assert.deepEqual(parseDeckMessage({ type: "artifact-deck:ready", version: 1 }, ""), { kind: "ready" });
  for (const message of [
    { type: "artifact-deck:state", version: 1, instance: "old", index: 0, count: 5 },
    { type: "artifact-deck:state", version: 2, instance: "a1", index: 0, count: 5 },
    { type: "artifact-deck:state", version: 1, instance: "a1", index: 5, count: 5 },
    { type: "artifact-deck:state", version: 1, instance: "a1", index: -1, count: 5 },
    { type: "artifact-deck:state", version: 1, instance: "a1", index: 0.5, count: 5 },
    { type: "artifact-deck:state", version: 1, instance: "a1", index: 0, count: 0 },
    { type: "artifact-deck:state", version: 1, instance: "a1", index: 0, count: 1001 },
    { type: "artifact-deck:state", version: 1, instance: "a1", index: "1", count: 5 },
    { type: "artifact-deck:go", version: 1, instance: "a1", index: 1 },
    { type: "artifact-deck:ready", version: "1" },
    ["artifact-deck:state"],
    null,
  ]) assert.equal(parseDeckMessage(message, "a1"), null, JSON.stringify(message));
  assert.equal(parseDeckMessage({ type: "artifact-deck:state", version: 1, instance: "", index: 0, count: 1 }, ""), null);
});

test("go-to commands are clamped to the reported deck", () => {
  const { deckGoMessage } = protocol;
  assert.deepEqual(deckGoMessage("a1", 9, 5), { type: "artifact-deck:go", version: 1, instance: "a1", index: 4 });
  assert.deepEqual(deckGoMessage("a1", -3, 5), { type: "artifact-deck:go", version: 1, instance: "a1", index: 0 });
  assert.deepEqual(deckGoMessage("a1", 2.7, 5), { type: "artifact-deck:go", version: 1, instance: "a1", index: 2 });
  assert.equal(deckGoMessage("", 1, 5), null);
  assert.equal(deckGoMessage("a1", Number.NaN, 5), null);
  assert.equal(deckGoMessage("a1", 1, 0), null);
});

test("view positions accept only bounded request IDs and sections", () => {
  const { parseViewPosition } = protocol;
  assert.deepEqual(parseViewPosition({ type: "view:position", requestId: "v3", y: 640, section: "plate", restored: true }), { requestId: "v3", y: 640, section: "plate", restored: true });
  assert.equal(parseViewPosition({ type: "view:position", requestId: "<x>", y: 1, section: "" }), null);
  assert.equal(parseViewPosition({ type: "view:position", requestId: "v1", y: Infinity, section: "" }), null);
  assert.equal(parseViewPosition({ type: "view:position", requestId: "v1", y: 1, section: "x".repeat(129) }), null);
  assert.equal(parseViewPosition({ type: "view:escape" }), null);
});

test("compare Escape accepts only an unhandled message from the active comparison frame", () => {
  const { reviewCompareEscape } = protocol;
  const source = {};
  const event = { source, data: { type: "view:escape" } };
  assert.equal(reviewCompareEscape(event, source, true, "review", false), true);
  assert.equal(reviewCompareEscape(event, {}, true, "review", false), false);
  assert.equal(reviewCompareEscape(event, source, false, "review", false), false);
  assert.equal(reviewCompareEscape(event, source, true, "present", false), false);
  assert.equal(reviewCompareEscape(event, source, true, "review", true), false);
  assert.equal(reviewCompareEscape({ source, data: ["view:escape"] }, source, true, "review", false), false);
  assert.equal(reviewCompareEscape({ source, data: { type: "artifact-deck:ready" } }, source, true, "review", false), false);
});

test("one arrow decision covers review, decks and Present", () => {
  const { reviewArrowDecision, reviewDeckTarget } = protocol;
  assert.equal(reviewArrowDecision({ view: "review", deck: false }, "ArrowRight"), "artifact");
  assert.equal(reviewArrowDecision({ view: "expanded", deck: false }, "ArrowLeft"), "artifact");
  assert.equal(reviewArrowDecision({ view: "present", deck: false }, "ArrowRight"), "none");
  assert.equal(reviewArrowDecision({ view: "review", deck: true }, "ArrowRight"), "deck");
  assert.equal(reviewArrowDecision({ view: "present", deck: true }, "End"), "deck");
  assert.equal(reviewArrowDecision({ view: "review", deck: false }, "Home"), "none");
  assert.equal(reviewArrowDecision({ view: "present", deck: true }, "Escape"), "none");
  assert.equal(reviewDeckTarget("Home", 3, 5), 0);
  assert.equal(reviewDeckTarget("End", 1, 5), 4);
  assert.equal(reviewDeckTarget("ArrowLeft", 1, 5), 0);
  assert.equal(reviewDeckTarget("ArrowRight", 1, 5), 2);
});

function frameHarness({ scrollY = 0, location } = {}) {
  const listeners = {}, documentListeners = {};
  let modal = null;
  const posted = [];
  const parent = { postMessage: (message, origin) => posted.push({ message: JSON.parse(JSON.stringify(message)), origin }) };
  const section = { id: "plate", tagName: "SECTION", parentElement: null, isConnected: true, getBoundingClientRect: () => ({ top: -100, height: 400 }) };
  const box = { top: -20, height: 100 };
  const block = { id: "", tagName: "P", parentElement: section, isConnected: true, getBoundingClientRect: () => ({ ...box }) };
  const scrolls = [];
  let overlayOpen = false;
  let target = { matches: () => false, closest: () => null };
  const window = {
    scrollY,
    innerWidth: 800,
    addEventListener: (type, listener) => { listeners[type] = listener; },
    getComputedStyle: () => ({ display: "block", visibility: "visible" }),
    scrollBy: (x, y) => { scrolls.push([x, y]); box.top -= y; window.scrollY += y; },
  };
  window.parent = parent;
  const document = {
    body: {}, documentElement: {}, elementFromPoint: () => block, querySelector: () => overlayOpen ? {} : null,
    querySelectorAll: () => modal ? [{ getClientRects: () => modal.shown ? [{}] : [] }] : [],
    addEventListener: (type, listener) => { documentListeners[type] = listener; },
  };
  runInNewContext(frameView, { window, document, location, URL, Array, getComputedStyle: window.getComputedStyle });
  return {
    posted,
    scrolls,
    box,
    window,
    fire(type, event = {}) { listeners[type](event); },
    send(data, source = parent) { listeners.message({ source, data }); },
    key(key, defaultPrevented = false) { listeners.keydown({ key, defaultPrevented, target: {}, composedPath: () => [target] }); },
    target(value) { target = value; },
    overlay(value) { overlayOpen = value; },
    modal(value) { modal = value; },
    follow(link) { documentListeners.click({ target: { closest: () => link } }); return link.href; },
  };
}

test("the guest view helper keeps a reading place and reports unhandled Escape", () => {
  const h = frameHarness({ scrollY: 900 });
  h.send({ type: "view:hold", requestId: "v1" });
  assert.deepEqual(h.posted.at(-1), { message: { type: "view:position", requestId: "v1", y: 900, section: "plate" }, origin: "*" });
  h.box.top = 60;
  h.send({ type: "view:restore", requestId: "v2" });
  assert.deepEqual(h.scrolls, [[0, 80]]);
  assert.deepEqual(h.posted.at(-1).message, { type: "view:position", requestId: "v2", y: 980, section: "plate", restored: true });
  h.key("Escape");
  assert.deepEqual(h.posted.at(-1).message, { type: "view:escape" });
  const count = h.posted.length;
  h.key("Escape", true);
  h.key("ArrowRight");
  h.send({ type: "view:hold", requestId: "<bad>" });
  h.send({ type: "view:hold", requestId: "v3" }, {});
  h.send({ type: "artifact-deck:go", version: 1, instance: "x", index: 1 });
  assert.equal(h.posted.length, count, "handled keys, foreign sources and deck commands stay with the document");
});

test("the guest view helper leaves Escape to overlays and editable controls", () => {
  const h = frameHarness();
  h.overlay(true);
  h.key("Escape");
  assert.equal(h.posted.length, 0, "a nested dialog or popover gets Escape first");
  h.overlay(false);
  h.target({ matches: (selector) => selector.includes("input"), closest: () => null });
  h.key("Escape");
  assert.equal(h.posted.length, 0, "editable controls get Escape first");
  h.target({ matches: () => false, closest: () => null });
  h.key("Escape");
  assert.deepEqual(h.posted.at(-1).message, { type: "view:escape" });
});

test("a custom modal keeps Escape until it closes", () => {
  const h = frameHarness();
  h.modal({ shown: true });
  h.key("Escape");
  assert.equal(h.posted.length, 0);
  h.modal({ shown: false });
  h.key("Escape");
  assert.equal(h.posted.length, 1, "a hidden modal does not hold Escape");
});

test("pages opened inside an earlier bundle version keep the comparison helper", () => {
  const origin = "https://artifacts.test";
  const h = frameHarness({ location: { origin, pathname: "/raw/book/rev/2/index.html" } });
  assert.equal(h.follow({ href: origin + "/raw/book/rev/2/two.html#top" }), origin + "/raw/book/rev/2/two.html?compare=1#top");
  for (const href of [origin + "/raw/book/rev/3/two.html", origin + "/raw/book/rev/2/two.html?x=1", "https://elsewhere.test/raw/book/rev/2/two.html"]) {
    assert.equal(h.follow({ href }), href);
  }
  assert.equal(h.follow({ href: origin + "/raw/book/rev/2/two.html", target: "_blank" }), origin + "/raw/book/rev/2/two.html");
  const current = frameHarness({ location: { origin, pathname: "/raw/book/index.html" } });
  assert.equal(current.follow({ href: origin + "/raw/book/two.html" }), origin + "/raw/book/two.html");
});

test("a late restore leaves a new reading position alone", () => {
  const h = frameHarness({ scrollY: 900 });
  h.send({ type: "view:hold", requestId: "v1" });
  // The reader jumped to another section before the two animation frames elapsed.
  h.window.scrollY += 540;
  h.box.top -= 540;
  h.send({ type: "view:restore", requestId: "v2" });
  h.fire("resize");
  assert.deepEqual(h.scrolls, []);
  assert.equal(h.posted.at(-1).message.y, 1440);
});

test("the guest helper keeps the place across a late frame resize until the reader scrolls", () => {
  const h = frameHarness({ scrollY: 900 });
  h.send({ type: "view:hold", requestId: "v1" });
  h.send({ type: "view:restore", requestId: "v2" });
  assert.deepEqual(h.scrolls, [], "the frame has not changed size yet");
  // The out-of-process frame learns its new width after the restore and reflows.
  h.box.top = -140;
  h.fire("resize");
  assert.deepEqual(h.scrolls, [[0, -120]]);
  assert.deepEqual(h.posted.at(-1).message, { type: "view:position", requestId: "resize", y: 780, section: "plate", restored: true });
  h.fire("scroll");
  h.box.top = 40;
  h.fire("resize");
  assert.deepEqual(h.scrolls, [[0, -120], [0, 60]], "the helper's own scroll does not end the hold");
  // The reader scrolls; later resizes leave the document where the reader put it.
  h.fire("wheel");
  h.box.top = 200;
  h.fire("resize");
  assert.equal(h.scrolls.length, 2);
  // A scrollbar drag shows up only as a scroll away from the kept place.
  h.send({ type: "view:hold", requestId: "v3" });
  h.send({ type: "view:restore", requestId: "v4" });
  const count = h.scrolls.length;
  h.box.top = -300;
  h.fire("scroll");
  h.fire("resize");
  assert.equal(h.scrolls.length, count);
  // A resize can run before the scroll event of a move the reader (or a script) already made.
  h.send({ type: "view:hold", requestId: "v5" });
  h.box.top = -20;
  h.send({ type: "view:restore", requestId: "v6" });
  const before = h.scrolls.length;
  h.window.scrollY += 2400;
  h.box.top -= 2400;
  h.fire("resize");
  h.fire("scroll");
  h.box.top = 500;
  h.fire("resize");
  assert.equal(h.scrolls.length, before, "the helper never pulls the reader back");
});

test("the guest helper leaves the top of a document alone", () => {
  const h = frameHarness({ scrollY: 0 });
  h.send({ type: "view:hold", requestId: "v1" });
  h.send({ type: "view:restore", requestId: "v2" });
  assert.deepEqual(h.scrolls, []);
});

test("the viewer keeps one sandboxed frame and an empty, narrower compare frame", () => {
  assert.equal((template.match(/id="vframe"/g) || []).length, 1);
  assert.match(template, /<div class="vstage" id="vstage"><iframe class="vframe" id="vframe" src="\{\{ anchor_raw_src \}\}" title="\{\{ title \}\}" sandbox="allow-scripts allow-popups allow-forms allow-modals" allow="fullscreen"><\/iframe>/);
  assert.match(template, /<iframe class="vcompare-frame" id="vcompare-frame" title="Earlier version of \{\{ title \}\}" sandbox="allow-scripts" referrerpolicy="no-referrer" tabindex="-1"><\/iframe>/);
  for (const hook of ["vanchor-overlay", "vanchor-composer", "vinspector", "shell-config", "vshow-tools", "vcompare-reveal"]) {
    assert.match(template, new RegExp(`id="${hook}"`), hook);
  }
  for (const hook of ["vshare-toggle", "vexpand", "vpresent", "vdeck-nav", "vcomment-toggle"]) {
    assert.match(review, new RegExp(`id="${hook}"`), hook);
  }
  assert.match(review, /data-workspace-slot="review-toolbar"/);
  assert.match(review, /data-workspace-slot="review-listen"/);
  assert.doesNotMatch(css, /\.vframe[^{]*\{[^}]*display:\s*none/);
});

test("Library desktop navigation yields to the drawer and owns Escape while open", () => {
  const start = shell.indexOf("  // The shared drawer moves this navigation subtree");
  const end = shell.indexOf("  function reviewToken()", start);
  const media = {};
  const popover = new EventTarget();
  const trigger = new EventTarget();
  let open = true;
  let frame;
  popover.matches = (selector) => {
    assert.equal(selector, ":popover-open");
    return open;
  };
  popover.hidePopover = () => { open = false; };
  runInNewContext(shell.slice(start, end), {
    document: {
      querySelector: () => popover,
      getElementById: () => trigger,
    },
    matchMedia: (query) => {
      assert.equal(query, "(max-width: 910px)");
      return { addEventListener: (type, listener) => { media[type] = listener; } };
    },
    requestAnimationFrame: (callback) => { frame = callback; },
  });

  const escape = { key: "Escape", calls: 0, stopPropagation() { this.calls++; } };
  for (const node of [popover, trigger]) {
    const event = new Event("keydown");
    event.key = escape.key;
    event.stopPropagation = escape.stopPropagation.bind(escape);
    node.dispatchEvent(event);
  }
  assert.equal(escape.calls, 2);
  media.change({ matches: false });
  assert.equal(frame, undefined);
  media.change({ matches: true });
  assert.equal(open, true, "the shared drawer has a chance to move focus first");
  frame();
  assert.equal(open, false);
});

test("dismissing guidance focuses the first visible story action", () => {
  const start = shell.indexOf("  if(reviewGuideDismiss)");
  const end = shell.indexOf("  if(reviewGuideActions)", start);
  const frame = document.createElement("iframe");
  document.body.append(frame);
  try {
    const doc = frame.contentDocument;
    doc.body.innerHTML = `<section><button>Dismiss</button></section>
      <div class="vstory-actions"><button>Favorite</button><button>History</button></div>`;
    const [dismiss, favorite, history] = doc.querySelectorAll("button");
    const guide = doc.querySelector("section");
    runInNewContext(shell.slice(start, end), {
      document: doc, reviewGuide: guide, reviewGuideDismiss: dismiss,
      reviewVisible: button => button.getClientRects().length > 0,
      localStorage: { setItem() {} }, REVIEW_GUIDE_KEY: "test",
    });
    for (const hidden of [true, false]) {
      guide.hidden = false;
      favorite.hidden = hidden;
      dismiss.focus();
      dismiss.click();
      assert.ok(guide.hidden);
      assert.equal(doc.activeElement, hidden ? history : favorite);
    }
  } finally {
    frame.remove();
  }
});

test("Present hides and disables every private review surface", () => {
  const rule = css.slice(css.indexOf('html[data-viewer-view="present"] .artifact-workspace :is('));
  const hidden = rule.slice(0, rule.indexOf("{"));
  for (const selector of ["#workspace-rail", ".artifact-workspace-header", ".vbar", ".vstory", ".vinspector", ".vanchor-overlay", ".vanchor-composer", ".vcompare-layer", ".studio-discovery"]) {
    assert.ok(hidden.includes(selector), selector);
  }
  const privateList = shell.slice(shell.indexOf("var REVIEW_PRIVATE="), shell.indexOf(";", shell.indexOf("var REVIEW_PRIVATE=")));
  for (const selector of ["#workspace-rail", ".artifact-workspace-header", ".vbar", "#vstory", "#vinspector", "#vanchor-overlay", "#vanchor-composer", "#vcompare-layer"]) {
    assert.ok(privateList.includes(selector), selector);
  }
});

test("the frame dispatcher routes view and deck messages only after its source guard", () => {
  const guard = shell.indexOf("if(!frame||event.source!==frame.contentWindow)return;var data=event.data;if(!data||typeof data!=='object')return;");
  const route = shell.indexOf("if(reviewHandleFrame(data))return;");
  assert.ok(guard > 0 && route > guard && route - guard < 200);
  assert.ok(shell.indexOf("function reviewHandleFrame") < guard, "the review part loads before frame dispatch");
  const compare = shell.slice(shell.indexOf("// The comparison frame may send only Escape"));
  assert.match(compare.slice(0, 600), /event\.source!==compareFrame\.contentWindow/);
  assert.match(compare.slice(0, 600), /parseDeckMessage\(event\.data,deckCompare\.instance\)/);
  assert.match(compare, /reviewCompareEscape\(event,compareFrame\.contentWindow,compareOpen,reviewView,reviewTrustedDialogOpen\(\)\)/);
  assert.match(compare, /reviewCompareClose\(\);reviewCompareReturnFocus\(\);return/);
});

test("viewer navigation totals track the selected organization including zero-count scopes", async () => {
  const source = await readText("assets/shell/19-viewer-library.js");
  const totals = runInNewContext(source.slice(0, source.indexOf("  function setupViewerLibrary")) + "\nviewerScopeTotals");
  const rows = [
    {org:"alpha", all:202, favorites:3, review:4, hidden:1, archived:5},
    {org:"beta", all:6, favorites:1, review:0, hidden:2, archived:0},
  ];
  assert.deepEqual(plain(totals(rows, "all")), {all:208, favorites:4, review:4, hidden:3, archived:5});
  assert.deepEqual(plain(totals(rows, "beta")), {all:6, favorites:1, review:0, hidden:2, archived:0});
  assert.deepEqual(plain(totals([], "all")), {all:0, favorites:0, review:0, hidden:0, archived:0});
});

test("viewer All artifacts clears a saved search and carries only the chosen organization", async () => {
  const source = await readText("assets/shell/19-viewer-library.js");
  const href = runInNewContext(source.slice(0, source.indexOf("  function setupViewerLibrary")) + "\nviewerLibraryHref", { URL });
  const all = template.match(/href="([^"]+)" data-ui="nav-artifacts"/)[1].replaceAll("&amp;", "&");
  const base = new URL(all, "https://example.test");
  assert.equal(href(base.href, "alpha"), "/?browse=1&view=all&org=alpha");
  base.searchParams.set("org", "alpha");
  assert.equal(href(base.href, "all"), "/?browse=1&view=all");
  assert.equal(href("https://example.test/?view=favorites", "beta"), "/?view=favorites&browse=1&org=beta");
});

// The compare slice in 19-viewer-review.js, driven with a deferred history fetch.
// Current revision is 5, so the history answer below offers 4, 3, 2 and 1.
const compareRevisions = [{ revision: 4, title: "Fourth" }, { revision: 3 }, { revision: 2 }, { revision: 1 }];
const flushPromises = async () => { for (let i = 0; i < 20; i++) await Promise.resolve(); };
function compareHarness() {
  const events = { fetch: 0, announces: [], closed: [], opened: [], threads: [], focuses: [] };
  const pending = [];
  let inspectorOpenState = false, inspectorSheet = false;
  function baseEl(name) {
    return {
      name, hidden: true, textContent: "", value: "50", children: [], dataset: {},
      style: { setProperty(key, value) { this[key] = value; } },
      isConnected: true, getClientRects: () => [{}],
      focus() { events.focuses.push(this.name); },
      getAttribute(key) { return this._attrs?.[key] ?? null; },
      setAttribute(key, value) { (this._attrs ??= {})[key] = value; },
      removeAttribute(key) { if (this._attrs) delete this._attrs[key]; },
      addEventListener() {}, querySelectorAll: () => [], querySelector: () => null,
      appendChild(child) { this.children.push(child); }, closest: () => null,
    };
  }
  const compareSelect = baseEl("select");
  const selectChildren = [];
  Object.defineProperties(compareSelect, {
    children: { get: () => selectChildren },
    value: { get: () => compareSelect._value ?? selectChildren[0]?.value ?? "", set: (v) => { compareSelect._value = v; } },
    textContent: { get: () => "", set: (v) => { if (v === "") { selectChildren.length = 0; compareSelect._value = undefined; } } },
    appendChild: { value: (child) => selectChildren.push(child) },
  });
  const compareFrame = baseEl("compare-frame");
  Object.defineProperties(compareFrame, {
    src: { get: () => compareFrame._src, set: (v) => { compareFrame._src = v; } },
    getAttribute: { value: (key) => (key === "src" ? compareFrame._src ?? null : null) },
    removeAttribute: { value: (key) => { if (key === "src") compareFrame._src = undefined; } },
  });
  const compareBar = baseEl("compare-bar"), compareLayer = baseEl("compare-layer"),
    compareReveal = baseEl("reveal"), compareStatus = baseEl("status"), compareClose = baseEl("compare-close");
  const moreToggle = baseEl("more-toggle");
  const inspector = { classList: { contains: (name) => (name === "open" ? inspectorOpenState : name === "is-sheet" ? inspectorSheet : false) } };
  const sandbox = {
    document: {
      activeElement: moreToggle, addEventListener() {},
      createElement: (tag) => ({ tag, value: "", textContent: "" }),
    },
    fetch(url) { events.fetch++; return new Promise((resolve, reject) => pending.push({ resolve, reject })); },
    history: { replaceState() {} }, location: { href: "https://example.test/art1" }, URL,
    artifactId: "art1", isBundle: false, reviewRevision: 5,
    reviewRoot: { dataset: {} }, reviewPresentButton: baseEl("present"), deckCompare: { ready: true, instance: "deck" },
    compareBar, compareLayer, compareFrame, compareSelect, compareReveal, compareStatus, compareClose,
    inspector, activeInspector: null, lastInspectorFocus: moreToggle,
    announce: (message, isError) => events.announces.push({ message, isError }),
    closeShellMenus: () => {},
    inspectorClosePanel: (options) => { events.closed.push(options); inspectorOpenState = false; sandbox.activeInspector = null; },
    inspectorOpen: (mode, source, docked) => { events.opened.push({ mode, source: source?.name, docked }); inspectorOpenState = true; sandbox.activeInspector = mode; },
    inspectorContent: { openFeedbackThread: (threadId) => events.threads.push(threadId) },
    paintGuide: () => {}, setTimeout,
    reviewVisible: (node) => !!(node && node.isConnected && node.getClientRects().length),
  };
  const start = shell.indexOf("  // Compare an earlier revision");
  const end = shell.indexOf("  // Contextual guidance", start);
  assert.ok(start > 0 && end > start, "the shell carries the compare slice");
  const api = runInNewContext(shell.slice(start, end) + "\n({ reviewCompareOpen, reviewCompareClose, reviewCompareReturnFocus })", sandbox);
  function source(name, threadId) {
    const el = baseEl(name);
    el.closest = (selector) => (threadId && selector === ".vfb-thread" ? { dataset: { threadId } } : null);
    return el;
  }
  return {
    events, api, compareFrame, compareSelect, compareBar, compareReveal, moreToggle,
    source,
    setInspector(mode, sheet = false) { inspectorOpenState = true; inspectorSheet = sheet; sandbox.activeInspector = mode; },
    closeInspector() { inspectorOpenState = false; sandbox.activeInspector = null; },
    answer(rows = compareRevisions) { pending.shift().resolve({ ok: true, json: () => Promise.resolve({ revisions: rows }) }); },
    failAnswer(error = "Could not load versions.") { pending.shift().resolve({ ok: false, json: () => Promise.resolve({ error }) }); },
    rejectAnswer(error) { pending.shift().reject(error); },
    async settle() { await flushPromises(); },
    async flushFocus() { await new Promise((resolve) => setTimeout(resolve, 0)); await flushPromises(); },
  };
}

test("the last Compare choice while versions load wins, on one history request", async () => {
  const h = compareHarness();
  h.setInspector("history");
  const first = h.source("history-4"), last = h.source("history-2");
  h.api.reviewCompareOpen(first, 4);
  h.api.reviewCompareOpen(last, 2);
  assert.equal(h.events.fetch, 1, "overlapping choices share one history request");
  h.answer();
  await h.settle();
  assert.equal(h.compareFrame.src, "/raw/art1/rev/2?compare=1", "the last choice is shown");
  assert.equal(h.compareSelect.value, "2");
  assert.equal(h.compareBar.hidden, false);
  assert.equal(h.events.closed.length, 1, "the inspector is closed once, by the shown choice");
  assert.equal(h.events.announces.length, 0);
});

test("a failed history request is not cached and the next choice retries", async () => {
  const h = compareHarness();
  h.setInspector("history");
  const first = h.source("history-4");
  h.api.reviewCompareOpen(first, 4);
  h.failAnswer();
  await h.settle();
  assert.equal(h.compareBar.hidden, true, "nothing is shown after a failure");
  assert.equal(h.events.announces.length, 1);
  assert.deepEqual(h.events.focuses, ["history-4"], "focus returns to the failed choice");
  const second = h.source("history-3");
  h.api.reviewCompareOpen(second, 3);
  assert.equal(h.events.fetch, 2, "the next choice fetches again");
  h.answer();
  await h.settle();
  assert.equal(h.compareFrame.src, "/raw/art1/rev/3?compare=1");
});

test("a shared failure announces and refocuses only the last choice", async () => {
  const h = compareHarness();
  h.setInspector("history");
  h.api.reviewCompareOpen(h.source("history-4"), 4);
  h.api.reviewCompareOpen(h.source("history-2"), 2);
  h.rejectAnswer(new Error("network down"));
  await h.settle();
  assert.equal(h.events.fetch, 1);
  assert.equal(h.events.announces.length, 1, "one shared failure is announced once");
  assert.deepEqual(h.events.focuses, ["history-2"], "only the last choice gets focus back");
  assert.equal(h.compareBar.hidden, true);
});

test("closing the comparison after two choices returns focus to the last chosen control", async () => {
  const h = compareHarness();
  h.setInspector("history");
  h.api.reviewCompareOpen(h.source("history-4"), 4);
  h.api.reviewCompareOpen(h.source("history-2"), 2);
  h.answer();
  await h.settle();
  h.api.reviewCompareClose();
  h.api.reviewCompareReturnFocus();
  await h.flushFocus();
  assert.deepEqual(h.events.opened, [{ mode: "history", source: "more-toggle", docked: true }]);
  assert.equal(h.events.focuses.at(-1), "history-2", "focus returns to the last chosen control");
});

test("closing after a feedback choice reopens that thread and focuses its control", async () => {
  const h = compareHarness();
  h.setInspector("feedback");
  h.api.reviewCompareOpen(h.source("history-4"), 4);
  h.api.reviewCompareOpen(h.source("feedback-2", "thread-1"), 2);
  h.answer();
  await h.settle();
  assert.equal(h.compareFrame.src, "/raw/art1/rev/2?compare=1");
  h.api.reviewCompareClose();
  h.api.reviewCompareReturnFocus();
  await h.flushFocus();
  assert.deepEqual(h.events.opened, [{ mode: "feedback", source: "more-toggle", docked: true }]);
  assert.deepEqual(h.events.threads, ["thread-1"]);
  assert.equal(h.events.focuses.at(-1), "feedback-2");
});

test("a single choice from the More menu and from ?compare= behaves as before", async () => {
  const fromMenu = compareHarness();
  fromMenu.api.reviewCompareOpen(fromMenu.moreToggle);
  fromMenu.answer();
  await fromMenu.settle();
  assert.equal(fromMenu.events.fetch, 1);
  assert.equal(fromMenu.compareSelect.value, "4", "no revision choice shows the first row");
  assert.equal(fromMenu.compareFrame.src, "/raw/art1/rev/4?compare=1");
  fromMenu.api.reviewCompareClose();
  fromMenu.api.reviewCompareReturnFocus();
  assert.equal(fromMenu.events.opened.length, 0, "no inspector was open, so none is reopened");
  assert.equal(fromMenu.events.focuses.at(-1), "more-toggle");

  const fromQuery = compareHarness();
  fromQuery.api.reviewCompareOpen(fromQuery.moreToggle, 2);
  fromQuery.answer();
  await fromQuery.settle();
  assert.equal(fromQuery.events.fetch, 1);
  assert.equal(fromQuery.compareSelect.value, "2");
  assert.equal(fromQuery.compareFrame.src, "/raw/art1/rev/2?compare=1");

  const unknown = compareHarness();
  unknown.api.reviewCompareOpen(unknown.moreToggle, 99);
  unknown.answer();
  await unknown.settle();
  assert.equal(unknown.compareSelect.value, "4", "an unknown revision falls back to the first row");
});

test("a More menu choice supersedes an earlier history choice while versions load", async () => {
  const h = compareHarness();
  h.setInspector("history");
  h.api.reviewCompareOpen(h.source("history-2"), 2);
  h.closeInspector();
  h.api.reviewCompareOpen(h.moreToggle);
  h.answer();
  await h.settle();
  assert.equal(h.events.fetch, 1);
  assert.equal(h.compareSelect.value, "4", "the last choice, with no revision, shows the first row");
  h.api.reviewCompareClose();
  h.api.reviewCompareReturnFocus();
  assert.equal(h.events.opened.length, 0, "closing returns to the More menu, not the earlier history choice");
  assert.equal(h.events.focuses.at(-1), "more-toggle");
});

test("closing or switching the inspector while versions load leaves the comparison closed", async () => {
  const closed = compareHarness();
  closed.setInspector("history");
  closed.api.reviewCompareOpen(closed.source("history-4"), 4);
  closed.closeInspector();
  closed.answer();
  await closed.settle();
  assert.equal(closed.compareBar.hidden, true, "a closed inspector aborts the pending choice");
  assert.equal(closed.compareFrame.src, undefined);
  assert.equal(closed.events.closed.length, 0);

  const switched = compareHarness();
  switched.setInspector("history");
  switched.api.reviewCompareOpen(switched.source("history-4"), 4);
  switched.setInspector("feedback");
  switched.answer();
  await switched.settle();
  assert.equal(switched.compareBar.hidden, true, "switching tabs aborts the pending choice");
  // The answer was cached, so a fresh choice from the new tab still works without a fetch.
  switched.api.reviewCompareOpen(switched.source("feedback-2", "thread-9"), 2);
  await switched.settle();
  assert.equal(switched.events.fetch, 1);
  assert.equal(switched.compareFrame.src, "/raw/art1/rev/2?compare=1");

  const reopened = compareHarness();
  reopened.setInspector("history");
  reopened.api.reviewCompareOpen(reopened.source("history-4"), 4);
  reopened.closeInspector();
  reopened.setInspector("history");
  reopened.answer();
  await reopened.settle();
  assert.equal(reopened.compareFrame.src, "/raw/art1/rev/4?compare=1", "reopening the same tab before the answer still shows it");
});

test("loaded revisions are reused without another history request", async () => {
  const h = compareHarness();
  h.api.reviewCompareOpen(h.source("first"), 4);
  h.answer();
  await h.settle();
  h.api.reviewCompareClose();
  h.api.reviewCompareReturnFocus();
  h.api.reviewCompareOpen(h.source("second"), 2);
  await h.settle();
  assert.equal(h.events.fetch, 1);
  assert.equal(h.compareFrame.src, "/raw/art1/rev/2?compare=1");
});
