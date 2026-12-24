import { test, assert, readReader, readShell, runInNewContext, setImmediate } from "./harness.js";

const shell = await readReader();
const start = shell.indexOf("    const placeSync = (() => {");
const end = shell.indexOf("\n    function validCheckpoint", start);
assert.ok(start >= 0 && end > start, "reader place synchronizer is present in the trusted shell");

function createSync({ initialLocal, responses, isBundle = false, cache = new Map() }) {
  let nextTimer = 0, now = 10_000;
  const timers = new Map(), storage = cache, requests = [];
  if (initialLocal) storage.set("place:", JSON.stringify(initialLocal));
  const context = {
    artifactId: "artifact", shellConfig: {stateEnabled:"1"}, historicalView:false, isBundle,
    configLiteral: () => "viewer", placeKey: page => isBundle ? "artifact-reader-place:" + JSON.stringify(["artifact","viewer",page]) : "place:" + page,
    pageOfKey: key => JSON.parse(key.slice("artifact-reader-place:".length))[2],
    refreshSaved() {}, TextEncoder, Set, Map, Object, Number, JSON, Promise, Error,
    Date: {now: () => now, parse: Date.parse},
    localStorage: {
      get length() { return storage.size; },
      key: i => [...storage.keys()][i],
      getItem: key => storage.get(key) || null,
      setItem: (key, value) => storage.set(key, value),
      removeItem: key => storage.delete(key),
    },
    setTimeout(callback, delay) { const id = ++nextTimer; timers.set(id, {callback, due:now+delay}); return id; },
    clearTimeout(id) { timers.delete(id); },
    fetch: async (url, init) => {
      const request = {url, init}; requests.push(request);
      const response = responses.shift();
      if (!response) throw new Error("unexpected state request");
      if (response.reject) throw new Error("offline");
      return {status:response.status, ok:response.status < 400, headers:{get:name => response.headers?.[name.toLowerCase()] || null}, json:async () => response.body};
    },
  };
  const source = shell.slice(start, end) + "\nplaceSync";
  const sync = runInNewContext(source, context);
  async function flush() { for (let i=0; i<16; i++) await Promise.resolve(); }
  async function advance(ms) {
    now += ms;
    const due = [...timers.entries()].filter(([, timer]) => timer.due <= now);
    for (const [id, timer] of due) { timers.delete(id); timer.callback(); }
    await flush();
  }
  return {sync, storage, requests, timers, flush, advance};
}

const bundleKey = (page, viewer = "viewer", artifact = "artifact") => "artifact-reader-place:" + JSON.stringify([artifact,viewer,page]);
const checkpoint = offset => ({version:2,fingerprint:"book-v1",mode:"page",ordinal:1,chunk:0,offset,start:0,end:3,voice:"recorded",rate:"1",scopeKey:"",recorded:true});
const entry = (savedAt, offset) => ({version:2,current:checkpoint(offset),scopes:{},bookmark:null,savedAt});
const server = (revision, savedAt, offset) => ({revision,value:{version:1,pages:{"":{savedAt,place:{version:2,current:checkpoint(offset),scopes:{},bookmark:null}}}}});

test("a failed initial read keeps a stale local copy from overwriting newer server progress", async () => {
  const h = createSync({initialLocal:entry(100,0),responses:[{status:429},{status:200,body:server(8,200,19)}]});
  const ready = h.sync.load();
  await h.flush();
  assert.equal(h.requests.length,1);
  await h.advance(5000);
  await ready;
  assert.equal(h.requests.length,2);
  assert.equal(h.requests.some(request => request.init?.method === "PUT"),false);
  assert.equal(JSON.parse(h.storage.get("place:")).current.offset,19);
});

test("playback saved during an outage is reconciled by timestamp after the server is read", async () => {
  const h = createSync({initialLocal:entry(100,0),responses:[
    {reject:true},
    {status:200,body:server(12,300,27)},
    {status:200,body:{revision:13}},
  ]});
  const ready = h.sync.load();
  await h.flush();
  const changed = entry(400,4);
  h.storage.set("place:",JSON.stringify(changed));
  h.sync.save("",changed);
  await h.advance(5000);
  await ready;
  assert.equal(JSON.parse(h.storage.get("place:")).current.offset,4);
  h.sync.flush(true);
  await h.flush();
  const write = h.requests.find(request => request.init?.method === "PUT");
  assert.ok(write);
  assert.equal(JSON.parse(write.init.body).if_revision,12);
  assert.equal(JSON.parse(write.init.body).value.pages[""].place.current.offset,4);
  await h.flush();
});

test("a conflict adopts newer remote progress and does not retry an obsolete local write", async () => {
  const h = createSync({initialLocal:entry(100,0),responses:[
    {status:200,body:server(5,100,0)},
    {status:409,body:server(6,300,30)},
  ]});
  await h.sync.load();
  const changed = entry(200,4);
  h.storage.set("place:",JSON.stringify(changed));
  h.sync.save("",changed);
  h.sync.flush(true);
  await h.flush();
  assert.equal(h.requests.filter(request => request.init?.method === "PUT").length,1);
  assert.equal(JSON.parse(h.storage.get("place:")).current.offset,30);
});

test("read retry honors Retry-After before retrying a rate limited state read", async () => {
  const h = createSync({initialLocal:entry(100,0),responses:[
    {status:429,headers:{"retry-after":"17"}},
    {status:200,body:server(2,200,19)},
  ]});
  const ready = h.sync.load();
  await h.flush();
  await h.advance(16_999);
  assert.equal(h.requests.length,1);
  await h.advance(1);
  await ready;
  assert.equal(h.requests.length,2);
  assert.equal(JSON.parse(h.storage.get("place:")).current.offset,19);
});

test("a local-only checkpoint uploads with revision zero after the server confirms it has no value", async () => {
  const h = createSync({initialLocal:entry(500,6),responses:[{status:404},{status:200,body:{revision:1}}]});
  await h.sync.load();
  await h.advance(20_000);
  assert.equal(h.requests[1].init.method,"PUT");
  assert.equal(JSON.parse(h.requests[1].init.body).if_revision,0);
  assert.deepEqual(JSON.parse(h.requests[1].init.body).value.pages[""].place.current,checkpoint(6));
});

test("a new offline bundle checkpoint merges with the other pages at the recovered revision", async () => {
  const remote = server(7, 100, 10);
  remote.value.pages.first = remote.value.pages[""];
  delete remote.value.pages[""];
  const h = createSync({isBundle:true, responses:[{reject:true}, {status:200,body:remote}, {status:200,body:{revision:8}}]});
  await h.sync.load();
  const saved = entry(200, 30);
  h.storage.set(bundleKey("second"), JSON.stringify(saved));
  h.sync.save("second", saved);
  h.sync.flush(true);
  assert.equal(h.requests.length, 1);
  await h.advance(5000);
  h.sync.flush(true);
  await h.flush();
  const body = JSON.parse(h.requests.at(-1).init.body);
  assert.equal(body.if_revision, 7);
  assert.equal(body.value.pages.first.place.current.offset, 10);
  assert.equal(body.value.pages.second.place.current.offset, 30);
});

test("clearing the last page cannot erase progress saved later on a second device", async () => {
  const h = createSync({responses:[{status:200,body:server(5,100,10)}, {status:409,body:server(6,11_000,23)}]});
  await h.sync.load();
  h.storage.delete("place:");
  h.sync.clear("");
  await h.flush();
  const write = h.requests[1].init;
  assert.equal(write.method, "PUT");
  assert.deepEqual(JSON.parse(write.body), {if_revision:5,value:{version:1,pages:{},cleared:{"":10000}}});
  assert.equal(JSON.parse(h.storage.get("place:")).current.offset,23);
  await h.advance(60_000);
  assert.equal(h.requests.length,2);
});

test("a rejected checkpoint remains local without repeated unauthorized writes", async () => {
  const h = createSync({initialLocal:entry(500,6), responses:[{status:404}, {status:403}]});
  await h.sync.load();
  h.sync.flush(true);
  await h.flush();
  await h.advance(60_000);
  h.sync.flush(true);
  assert.equal(h.requests.length, 2);
  assert.equal(JSON.parse(h.storage.get("place:")).current.offset,6);
});

test("a paused tab cannot refresh an old position after another tab saves or finishes", () => {
  const source = shell.slice(shell.indexOf("    function updateStoredPlace"), shell.indexOf("    function saveBookmark"));
  let cached, writes = 0;
  const player = {
    queueKey:"book", position:0, epoch:1, wants:true, refreshSaved() {}, pageOfKey: () => "",
    localStorage: { getItem: () => cached, setItem: (_, value) => { cached = value; } },
    placeSync: { save() { writes++; } }, checkpointAtCurrent: () => checkpoint(4),
  };
  const save = runInNewContext(source + "\nsavePlace", player);
  save();
  player.wants = false;
  const newer = JSON.stringify(entry(20_000,20));
  cached = newer;
  save(true);
  assert.equal(cached,newer);
  cached = null;
  save(true);
  assert.equal(cached,null);
  assert.equal(writes,1);
  // A deliberate backwards seek while paused is still a real action.
  player.checkpointAtCurrent = () => checkpoint(2);
  save();
  assert.equal(JSON.parse(cached).current.offset,2);
});

test("a finished position stays cleared across browsers but a later offline save wins", async () => {
  const a = createSync({responses:[{status:200,body:server(3,9000,4)},{status:200,body:{revision:4}}]});
  await a.sync.load();
  a.storage.delete("place:");
  a.sync.clear("");
  await a.flush();
  const cleared = {revision:4,value:JSON.parse(a.requests[1].init.body).value};
  const b = createSync({initialLocal:entry(9000,4),responses:[{status:200,body:cleared}]});
  await b.sync.load();
  b.sync.flush(true);
  assert.equal(b.storage.has("place:"),false);
  assert.equal(b.requests.length,1);
  const c = createSync({initialLocal:entry(11000,9),responses:[{status:200,body:cleared},{status:200,body:{revision:5}}]});
  await c.sync.load();
  c.sync.flush(true);
  assert.equal(JSON.parse(c.requests[1].init.body).value.pages[""].savedAt,11000);
});

test("a legacy empty single-page revision discards only a cache predating completion", async () => {
  const remote = {revision:9,updated_at:"1970-01-01 00:00:10",value:{version:1,pages:{}}};
  for (const savedAt of [9000,11000]) {
    const h = createSync({initialLocal:entry(savedAt,7),responses:[{status:200,body:remote},{status:200,body:{revision:10}}]});
    await h.sync.load();
    h.sync.flush(true);
    assert.equal(h.storage.has("place:"),savedAt===11000);
    assert.equal(h.requests.length,savedAt===11000 ? 2 : 1);
  }
});

test("bundle reload discovers a local-only page without incorporating another viewer or artifact", async () => {
  const remote = server(8,100,7);
  remote.value.pages.first = remote.value.pages[""];
  delete remote.value.pages[""];
  const cache = new Map([bundleKey("second"),bundleKey("secret","other"),bundleKey("hidden","viewer","elsewhere"),bundleKey("bad")].map(key => [key,key===bundleKey("bad") ? "invalid" : JSON.stringify(entry(200,12))]));
  const h = createSync({cache,isBundle:true,responses:[{status:200,body:remote},{status:200,body:{revision:9}}]});
  await h.sync.load();
  h.sync.flush(true);
  const write = JSON.parse(h.requests[1].init.body);
  assert.equal(write.if_revision,8);
  assert.deepEqual(Object.keys(write.value.pages).sort(),["first","second"]);
  assert.equal(write.value.pages.second.place.current.offset,12);
});

test("offline completion survives a restart and syncs against the last known page", async () => {
  const cache = new Map();
  const offline = createSync({cache, responses:[{reject:true}]});
  await offline.sync.load();
  offline.sync.clear("");
  const online = createSync({cache, responses:[{status:200,body:server(4,100,2)}, {status:200,body:{revision:5}}]});
  await online.sync.load();
  online.sync.flush(true);
  assert.equal(cache.has("place:"), false);
  assert.deepEqual(JSON.parse(online.requests[1].init.body), {if_revision:4,value:{version:1,pages:{},cleared:{"":10000}}});
});

test("a legacy completion conflict re-reads the server time before retrying a save", async () => {
  const empty = {revision:6,value:{version:1,pages:{}}};
  const h = createSync({initialLocal:entry(500,5),responses:[
    {status:200,body:server(5,100,1)}, {status:409,body:empty},
    {status:200,body:{...empty,updated_at:"1970-01-01 00:00:10"}},
  ]});
  await h.sync.load();
  h.sync.flush(true);
  await h.flush();
  await h.advance(5000);
  assert.equal(h.storage.has("place:"),false);
  assert.equal(h.requests.length,3);
  assert.equal(h.requests.filter(r => r.init.method === "PUT").length,1);
});

test("bundle sync bounds cached pages and clears without repeatedly uploading evicted entries", async () => {
  const cache = new Map();
  const cleared = {};
  for (let i=1; i<=20; i++) {
    const value = entry(i,1);
    value.scopes = {long:"a".repeat(3500)};
    cache.set(bundleKey("page"+i), JSON.stringify(value));
    cleared["finished"+i] = i;
  }
  cache.set('artifact-reader-cleared:["artifact","viewer"]',JSON.stringify(cleared));
  const h = createSync({cache,isBundle:true,responses:[{status:404},{status:200,body:{revision:1}}]});
  await h.sync.load();
  h.sync.flush(true);
  await h.flush();
  const value = JSON.parse(h.requests[1].init.body).value;
  assert.ok(new TextEncoder().encode(JSON.stringify(value)).length <= 48*1024);
  assert.ok(Object.keys(value.pages).length <= 16 && value.pages.page20 && !value.pages.page1);
  assert.equal(Object.keys(value.cleared).length,16);
  assert.equal(value.cleared.finished20,20);
  value.pages = Object.fromEntries(Object.entries(value.pages).reverse());
  const restart = createSync({cache,isBundle:true,responses:[{status:200,body:{revision:1,value}}]});
  await restart.sync.load();
  restart.sync.flush(true);
  assert.equal(restart.requests.length,1);
});

test("offline clears from separate sessions and tabs accumulate instead of replacing each other", async () => {
  const cache = new Map();
  const first = createSync({cache, isBundle:true, responses:[{reject:true}]});
  await first.sync.load();
  first.sync.clear("one", true);
  // A browser restart, still offline, finishes a second page.
  const second = createSync({cache, isBundle:true, responses:[{reject:true}]});
  await second.sync.load();
  second.sync.clear("two", true);
  // A tab that loaded before both clears finishes a third page.
  const key = 'artifact-reader-cleared:["artifact","viewer"]', stored = cache.get(key);
  cache.delete(key);
  const early = createSync({cache, isBundle:true, responses:[{reject:true}]});
  await early.sync.load();
  cache.set(key, stored);
  early.sync.clear("three", true);
  assert.deepEqual(Object.keys(JSON.parse(cache.get(key))).sort(), ["one","three","two"]);
  const remote = server(4, 100, 2);
  remote.value.pages.one = remote.value.pages[""]; remote.value.pages.two = remote.value.pages[""]; remote.value.pages.three = remote.value.pages[""];
  delete remote.value.pages[""];
  const online = createSync({cache, isBundle:true, responses:[{status:200,body:remote}, {status:200,body:{revision:5}}]});
  await online.sync.load();
  online.sync.flush(true);
  const body = JSON.parse(online.requests[1].init.body);
  assert.deepEqual(body.value.pages, {}, "no finished page comes back from the server");
  assert.deepEqual(Object.keys(body.value.cleared).sort(), ["one","three","two"]);
});

test("completion keeps another browser's older bookmark but an explicit clear removes it", async () => {
  const pinned = {...entry(9000,4), current:null, bookmark:checkpoint(12)};
  for (const [cleared, kept] of [[{at:9500,done:true}, true], [9500, false]]) {
    const h = createSync({initialLocal:pinned, responses:[
      {status:200,body:{revision:3,value:{version:1,pages:{},cleared:{"":cleared}}}},
      {status:200,body:{revision:4}},
    ]});
    await h.sync.load();
    h.sync.flush(true);
    await h.flush();
    assert.equal(h.storage.has("place:"), kept);
    if (kept) {
      const local = JSON.parse(h.storage.get("place:"));
      assert.equal(local.current, null);
      assert.equal(local.bookmark.offset, 12);
      const body = JSON.parse(h.requests[1].init.body).value;
      assert.equal(body.pages[""].place.bookmark.offset, 12);
      assert.deepEqual(body.cleared, {"":{at:9500,done:true}});
      // The uploaded state is stable: reading it back needs no further write.
      const again = createSync({initialLocal:local, responses:[{status:200,body:{revision:4,value:body}}]});
      await again.sync.load();
      again.sync.flush(true);
      assert.equal(again.requests.length, 1);
    } else assert.equal(h.requests.length, 1);
  }
});

test("a timestamp far ahead of this clock cannot outrank a later save", async () => {
  const hour = 3_600_000;
  const remote = server(6, 10_000 + hour, 30);
  remote.value.cleared = {other:10_000 + hour};
  const h = createSync({initialLocal:entry(9000,1), responses:[{status:200,body:remote},{status:200,body:{revision:7}}]});
  await h.sync.load();
  await h.advance(1000);
  const later = entry(11_000,4);
  h.storage.set("place:", JSON.stringify(later));
  h.sync.save("", later);
  h.sync.flush(true);
  await h.flush();
  const body = JSON.parse(h.requests.at(-1).init.body).value;
  assert.equal(body.pages[""].place.current.offset, 4);
  assert.equal(body.pages[""].savedAt, 11_000);
  assert.equal(body.cleared.other, 10_000, "a future clear is treated as written on load");
});

test("a save after a known clear wins even when this clock runs behind", async () => {
  const h = createSync({responses:[{status:200,body:{revision:2,value:{version:1,pages:{},cleared:{"":9800}}}},{status:200,body:{revision:3}}]});
  await h.sync.load();
  const slow = entry(9000,6);
  h.storage.set("place:", JSON.stringify(slow));
  h.sync.save("", slow);
  h.sync.flush(true);
  await h.flush();
  assert.equal(JSON.parse(h.storage.get("place:")).savedAt, 9801);
  const body = JSON.parse(h.requests.at(-1).init.body).value;
  assert.equal(body.pages[""].savedAt, 9801);
  assert.equal(body.pages[""].place.current.offset, 6);
  assert.equal(body.cleared, undefined, "the superseded clear is dropped");
});

test("a place stored before anything was heard does not count as progress", () => {
  const source = shell.slice(shell.indexOf("    function placeSeconds"), shell.indexOf("    function refreshSaved"));
  let saved = null;
  const context = { recordingRevision: 4, chapterOrder: [], mode: "page", savedPlace: () => saved };
  const run = (values = {}) => runInNewContext(source + "\n({ placeHasProgress, playContinues })", { ...context, ...values });
  const live = (values) => ({ mode: "page", ordinal: 0, chunk: 0, offset: 0, ...values });
  const { placeHasProgress } = run();
  assert.equal(placeHasProgress(null), false);
  assert.equal(placeHasProgress(live({ offset: 0.4 })), false);
  assert.equal(placeHasProgress(live({ offset: 3 })), true);
  assert.equal(placeHasProgress(live({ ordinal: 2 })), true);
  assert.equal(placeHasProgress(live({ chunk: 1 })), true);
  assert.equal(placeHasProgress(live({ chapterIndex: 0 })), false);
  assert.equal(placeHasProgress(live({ chapterIndex: 3 })), true, "the start of a later chapter is progress");
  assert.equal(run({ chapterOrder: [3, 4] }).placeHasProgress(live({ chapterIndex: 3 })), false, "a book can start at any chapter number");
  assert.equal(placeHasProgress(live({ recorded: true, recordingRevision: 4, chapterTime: 0 })), false);
  assert.equal(placeHasProgress(live({ recorded: true, recordingRevision: 4, chapterTime: 95 })), true);
  saved = live({ offset: 8 });
  assert.equal(run().playContinues(), true);
  assert.equal(run({ mode: "selection" }).playContinues(), false, "Play reads the selection instead");
  saved = live({ offset: 8, mode: "section" });
  assert.equal(run().playContinues(), false, "Play does not continue another kind of reading");
});

test("Resume waits for the first server read and then uses the newest place", async () => {
  const from = shell.indexOf("    get('resume').onclick = () => {"), source = shell.slice(from, shell.indexOf("    function skip(direction)", from));
  assert.ok(from >= 0 && source.length > 0);
  async function press({ settled, cancel = false, place = "newer" }) {
    const button = {}, calls = [];
    let arrive;
    const player = {
      get: () => button, wants:false, queue:[], extraction:"", loading:false,
      placeSync: {settled: () => settled, ready:new Promise(resolve => { arrive = resolve; })},
      resumePlace: () => place, resumeSaved: () => calls.push("resume"), startFromSaved: () => calls.push("start"),
      status() {}, paint() {}, streamingVoice: () => false, ensureAudioContext() {},
    };
    runInNewContext(source, player);
    button.onclick();
    const early = [...calls];
    if (cancel) player.wants = false;
    arrive();
    await new Promise(resolve => setImmediate(resolve));
    return [early.join(), calls.join()];
  }
  assert.deepEqual(await press({settled:true}), ["resume","resume"]);
  assert.deepEqual(await press({settled:false}), ["","resume"]);
  assert.deepEqual(await press({settled:false, cancel:true}), ["",""], "pausing while it waits cancels it");
  assert.deepEqual(await press({settled:false, place:null}), ["","start"], "finished elsewhere: start over, as Play does");
});

test("server times without a zone are read as UTC", async () => {
  const viewer = await readShell(), line = viewer.match(/function serverTime\(value\)\{.*\}/)[0];
  const serverTime = runInNewContext(line + "\nserverTime", {});
  const utc = Date.UTC(2026, 11, 24, 4, 45, 58);
  for (const value of ["2026-12-24 04:45:58", "2026-12-24T04:45:58", "2026-12-24T04:45:58Z", "2026-12-23T21:45:58-07:00"]) assert.equal(serverTime(value), utc, value);
  for (const value of ["", null, "soon"]) assert.ok(Number.isNaN(serverTime(value)));
  assert.match(viewer, /function relativeAge\(value\)\{var when=serverTime\(value\)/);
});
