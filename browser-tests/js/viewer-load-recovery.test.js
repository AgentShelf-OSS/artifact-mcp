import { assert, readShell, readText, runInNewContext, setImmediate, test } from "./harness.js";

const shell = await readShell();
const delays = shell.slice(shell.indexOf("  function viewerRetryDelay"), shell.indexOf("  var shellConfig="));
const recent = shell.slice(shell.indexOf("  var recentError="), shell.indexOf("  document.addEventListener('workspace-layout-change',function(event){if(event.detail&&event.detail.layout==='studio')reviewLoadRecent"));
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
  const catalog = shell.slice(shell.indexOf("    async function voiceCatalog"), shell.indexOf("    function loadVoices"));
  const entry = shell.slice(shell.indexOf("  const initialPanel ="), shell.indexOf("  });", shell.indexOf("  const initialPanel =")) + 5);
  for (const [panel, statuses, leave, expected] of [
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
      if (leave) cancel({isTrusted:true,target:{closest:()=>true}});
      retry();
      await settle();
    }
    assert.equal(result,expected);
    assert.equal(statuses.length,0);
  }
});

test("Studio groups reading options before permissions and Library restores them to chapters", async () => {
  const start = shell.indexOf("    const resumeButton = box.querySelector");
  const end = shell.indexOf("    placeLayoutActions();", start);
  assert.ok(start >= 0 && end > start);
  const box = document.createElement("div");
  box.innerHTML = '<div class="vreader-intro-actions"></div><div class="vreader-chapter-heading"><button id="vreader-resume"></button></div>' +
    '<div class="vreader-navigator"><div class="vreader-options"></div></div><div class="vreader-side"><button class="vreader-permissions"></button></div>';
  const options = box.querySelector(".vreader-options");
  const dataset = {workspaceLayout:"studio"};
  const place = runInNewContext(shell.slice(start,end) + "\nplaceLayoutActions", {box,document:{documentElement:{dataset}}});
  place();
  assert.equal(box.querySelector(".vreader-side .vreader-options + .vreader-permissions"),box.querySelector(".vreader-permissions"));
  dataset.workspaceLayout = "library";
  place();
  assert.equal(box.querySelector(".vreader-navigator .vreader-options"),options);
  assert.match(await readText("assets/viewer-reader.css"), /html\[data-workspace-layout="studio"\] \.vreader-panel \.vreader-options \{ grid-template-columns: minmax\(0,1fr\); \}/);
});

function viewer(statuses) {
  const root = document.createElement("div");
  root.innerHTML = '<select id="studio-organization" disabled></select><section id="vrecent"><div id="vrecent-error" hidden><span role="status"></span><button>Try again</button></div><ul></ul></section>';
  const timers = new Map();
  const requests = [];
  const load = runInNewContext(delays + recent + "\nreviewLoadRecent", {
    document: { getElementById: id => root.querySelector("#" + id), createElement: tag => document.createElement(tag) },
    Option, reviewOrg: "one", reviewRoot: {dataset:{workspaceLayout:"studio"}},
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
  return { load, timers, requests, picker: root.querySelector("select"), error: root.querySelector("#vrecent-error"), root };
}

test("a throttled Studio load retries once and restores recent links and organization switching", async () => {
  const v = viewer([429, 200]);
  v.load();
  await settle();
  assert.equal(v.error.hidden, false);
  assert.equal(v.picker.disabled, true);
  assert.deepEqual([...v.timers.values()], [2000]);
  [...v.timers.keys()][0]();
  await settle();
  assert.equal(v.error.hidden, true);
  assert.equal(v.picker.disabled, false);
  assert.equal(v.picker.options.length, 3);
  assert.equal(v.root.querySelector("a").getAttribute("href"), "/current");
  assert.equal(v.timers.size, 0);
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
  assert.equal(v.picker.disabled, false);
});
