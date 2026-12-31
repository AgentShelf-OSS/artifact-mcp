import { assert, readReader, readShell, readText, runInNewContext, setImmediate, test } from "./harness.js";

const shell = await readShell();
const reader = await readReader();
const delays = shell.slice(shell.indexOf("  function viewerRetryDelay"), shell.indexOf("  var shellConfig="));
const recentStart = Math.min(shell.indexOf("  // Six artifacts at a time."), shell.indexOf("  var recentError="));
const recent = shell.slice(recentStart, shell.indexOf("  reviewLoadRecent();\n\n", recentStart));
const settle = () => new Promise(resolve => setImmediate(resolve));

test("optional loads wait a bounded time after a rate limit", () => {
  const delay = runInNewContext(delays + "\nviewerRetryDelay", {});
  const response = (status, value) => ({ status, headers: { get: () => value } });
  assert.equal(delay(response(200, "5")), 0);
  assert.equal(delay(response(429, "17")), 17_000);
  assert.equal(delay(response(503, "0")), 1000, "zero retries soon, not after a minute");
  assert.equal(delay(response(429, null)), 10_000, "a missing header uses a short default");
  assert.equal(delay(response(429, "soon")), 10_000);
  assert.equal(delay(response(429, "99999")), 300_000, "the wait is capped at five minutes");
});

test("a requested reader waits through one retry and respects subsequent navigation", async () => {
  const catalog = reader.slice(reader.indexOf("    async function voiceCatalog"), reader.indexOf("    function loadVoices"));
  const entry = shell.slice(shell.indexOf("  const initialPanel ="), shell.indexOf("  });", shell.indexOf("  const initialPanel =")) + 5);
  // "tap" is a control that leaves the reader on its way, such as a reaction.
  for (const [panel, statuses, leave, expected] of [
    ["listen",[429,200],"tap","compact"],
    ["reader",[429,200],false,"full"], ["listen",[429,200],false,"compact"],
    ["reader",[429,200],true,""], ["listen",[429,429],false,"unavailable"],
    ["reader",[403],false,"unavailable"],
  ]) {
    let retry, cancel, enabled = false, result = "";
    const context = {
      artifactId:"book", window:{location:{search:"?panel="+panel}}, URLSearchParams,
      fetch:async () => {
        const status = statuses.shift();
        return {status,ok:status===200,headers:{get:()=>"2"},json:async () => ({enabled:true})};
      },
      setTimeout(callback, ms) { assert.equal(ms,2000); retry = callback; },
      document:{addEventListener(_,handler) { cancel = handler; },removeEventListener() {},querySelector:()=>null},
      nativeReader:{canListen:()=>enabled}, activeInspector:null, paintViewerDevices() {},
      announce() { result = "unavailable"; },
      moreMenu:{querySelector:selector => ({click() { result = selector.includes("compact") ? "compact" : "full"; }})},
    };
    context.readerReady = runInNewContext(delays + catalog + "\nvoiceCatalog()",context).then(data => { enabled = !!data?.enabled; });
    runInNewContext(entry,context);
    await settle();
    if (retry) {
      assert.equal(result,"");
      if (leave) cancel({isTrusted:true,target:{closest:()=>({matches:selector => leave === "tap" && selector.includes(".vreact")})}});
      retry();
      await settle();
    }
    assert.equal(result,expected);
    assert.equal(statuses.length,0);
  }
});

test("the player groups reading options before permissions", async () => {
  const start = reader.indexOf("    const resumeButton = box.querySelector"), end = reader.indexOf("    side.append(readingOptions, permissionsButton);\n", start);
  assert.ok(start >= 0 && end > start);
  const box = document.createElement("div");
  box.innerHTML = '<div class="vreader-intro-actions"></div><div class="vreader-chapter-heading"><button id="vreader-resume"></button></div>' +
    '<div class="vreader-navigator"><div class="vreader-options"></div></div><div class="vreader-side"><button class="vreader-permissions"></button></div>';
  runInNewContext(reader.slice(start, end) + "    side.append(readingOptions, permissionsButton);", { box, document });
  assert.ok(box.querySelector(".vreader-side .vreader-options + .vreader-permissions"));
  assert.match(await readText("assets/viewer-reader.css"), /html\[data-workspace-layout="studio"\] \.vreader-panel \.vreader-options \{ grid-template-columns: minmax\(0,1fr\); \}/);
});

function viewer(statuses, viewerSet = null, reviewCompact = { matches: false }) {
  const root = document.createElement("div");
  root.innerHTML = '<section id="vrecent"><h2 id="vrecent-title">Recently updated</h2><div id="vrecent-error" hidden><span role="status"></span><button>Try again</button></div><ul></ul></section>';
  const timers = new Map();
  const requests = [];
  const load = runInNewContext(delays + recent + "\nreviewLoadRecent", {
    document: { getElementById: id => root.querySelector("#" + id), createElement: tag => document.createElement(tag) },
    Option, reviewOrg: "one", viewerSet, reviewCompact, sessionStorage: { getItem: () => null, setItem() {} },
    reviewRecentLoaded: false, reviewRecent: root.querySelector("section"), reviewRecentList: root.querySelector("ul"),
    artifactId: "current", historicalView: false,
    setTimeout(fn, delay) { timers.set(fn, delay); return fn; },
    clearTimeout(fn) { timers.delete(fn); },
    async fetch(url) {
      requests.push(url);
      const status = statuses.shift();
      return { status, ok: status === 200, headers: new Headers({"Retry-After":"2"}),
        json: async () => ({orgs:[{org:"one", artifacts:[{id:"current"}]}, {org:"two"}]}) };
    }
  });
  return { load, timers, requests, error: root.querySelector("#vrecent-error"), root };
}

test("a throttled Studio load retries once and restores recent links", async () => {
  const v = viewer([429, 200]);
  v.load();
  await settle();
  assert.equal(v.error.hidden, false);
  assert.deepEqual([...v.timers.values()], [2000]);
  [...v.timers.keys()][0]();
  await settle();
  assert.equal(v.error.hidden, true);
  assert.equal(v.root.querySelector("a").getAttribute("href"), "/current");
  assert.equal(v.timers.size, 0);
});

test("a small screen loads the strip only after it becomes wide enough to show it", async () => {
  const compact = { matches: true };
  const v = viewer([200], null, compact);
  v.load();
  await settle();
  assert.deepEqual(v.requests, []);
  compact.matches = false;
  v.load();
  await settle();
  assert.equal(v.requests.length, 1);
});

test("manual retry cancels the pending timer and a failed automatic retry stays actionable", async () => {
  const v = viewer([503, 429, 429, 200]);
  v.load();
  await settle();
  v.error.querySelector("button").click();
  assert.equal(v.timers.size, 0);
  await settle();
  [...v.timers.keys()][0]();
  await settle();
  assert.equal(v.timers.size, 0);
  assert.equal(v.error.hidden, false);
  v.error.querySelector("button").click();
  await settle();
  assert.equal(v.requests.length, 4);
});

test("the strip shows the list an artifact was opened from without asking the server", async () => {
  const items = Array.from({ length: 14 }, (_, index) => ({ id: index === 8 ? "current" : "a" + index, title: "Item " + index, category: "", thumbnail: index ? "https://elsewhere.test/x" : "" }));
  const v = viewer([], { label: "Launch", folder: "Launch", items, index: 8 });
  v.load();
  await settle();
  assert.deepEqual(v.requests, []);
  assert.equal(v.root.querySelector("#vrecent-title").textContent, "Launch");
  const links = [...v.root.querySelectorAll("a")];
  assert.deepEqual(links.map(link => link.getAttribute("href")), ["/a6", "/a7", "/current", "/a9", "/a10", "/a11"], "it opens on the page with this artifact");
  assert.equal(links[2].getAttribute("aria-current"), "page");
  assert.ok(links.every(link => link.querySelector("img").getAttribute("src").startsWith("/thumbnails/")), "only this server's covers are used");
});

test("a saved list is used only when it holds the open artifact", () => {
  const source = shell.slice(shell.indexOf("  function parseViewerSet"), shell.indexOf("  var viewerSet=null;"));
  const parse = runInNewContext(source + "\nparseViewerSet", {});
  const text = value => JSON.stringify(value);
  const set = parse(text({ label: "Launch", folder: "Launch", items: [{ id: "one" }, { id: "../bad" }, null, { id: "two" }] }), "two");
  assert.deepEqual([set.label, set.folder, set.index, set.items.length], ["Launch", "Launch", 1, 2]);
  assert.equal(parse(text({ label: "x".repeat(200), items: [{ id: "one" }] }), "one").label.length, 80);
  for (const value of [null, "", "{", text([]), text({ label: "", items: [{ id: "one" }] }), text({ label: "A", items: "one" }), text({ label: "A", items: [{ id: "two" }] })]) {
    assert.equal(parse(value, "one"), null);
  }
});

test("the Listen player loads once, retries one failed request and then reports that it is unavailable", async () => {
  const source = shell.slice(shell.indexOf("  function loadReaderScript()"), shell.indexOf("  function scheduleOptionalViewerWork"));
  for (const [outcomes, expected] of [[["load"], 1], [["error", "load"], 1], [["error", "error"], 0]]) {
    const added = [], events = [], capture = [], results = [...outcomes];
    let created = 0, page = "a.html";
    const window = { createArtifactReader(shell) {
      created++;
      assert.equal(shell.currentPage, "a.html");
      page = "b.html";
      assert.equal(shell.currentPage, "b.html", "the player sees the page the viewer shows now");
      return { setCaptureActive: active => capture.push(active), loadVoices: () => "voices" };
    } };
    const document = {
      createElement: () => ({ remove() {} }),
      head: { append(script) { added.push(script.src); queueMicrotask(() => results.shift() === "load" ? script.onload() : script.onerror()); } },
      dispatchEvent: event => events.push(event.type),
    };
    const context = { window, document, Event, Promise, Error, setTimeout: callback => callback(), shellConfig: { readerSrc: "/assets/x/reader.js" }, nativeReader: null, ttsCapturePaused: true };
    for (const name of ["frame", "moreMenu", "moreToggle", "commentToggle", "closeMore", "configLiteral", "artifactId", "isBundle", "historicalView", "postToFrame", "nativeBroker", "viewerRetryDelay", "paintViewerDevices", "reviewEnterWorkspace", "VOICE_GAIN_DB", "commentMode"]) context[name] = null;
    Object.defineProperty(context, "currentPage", { get: () => page, enumerable: true });
    const result = await runInNewContext(source + "\nstartReader", context)();
    assert.deepEqual(added, outcomes.map(() => "/assets/x/reader.js"));
    assert.equal(created, expected);
    assert.equal(result, expected ? "voices" : undefined);
    assert.deepEqual(events, expected ? ["artifact-reader-created"] : []);
    assert.deepEqual(capture, expected ? [true] : [], "a cast that started first still pauses the player");
  }
});
