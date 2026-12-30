// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman

import { assert, readText, runInNewContext, setImmediate, test } from "./harness.js";

const source = await readText("starters/state-client.js");
const shell = await readText("assets/shell/01-state-broker.js");
const createBroker = runInNewContext(`${shell}\ncreateViewerStateBroker`, { TextEncoder });
const flush = () => new Promise(resolve => setImmediate(resolve));
const viewer = { id: "preview-viewer", name: "Preview viewer" };
const board = (...items) => ({ v: 1, items });
const item = (id, title, fields = {}) => ({ id, title, ...fields });
const rename = (id, title) => ({ type: "rename", id, title });

function migrate(value) {
  if (value === null) return board();
  if (value.v === 1) return value;
  if (value.v !== 0) throw new Error("Unsupported board version");
  return { ...value, v: 1, items: value.items.map(({ label, ...record }) => ({ ...record, title: label })) };
}

function apply(value, operation, author) {
  if (operation.type === "add") {
    if (value.items.some(record => record.id === operation.id)) return value;
    return { ...value, items: [...value.items, item(operation.id, operation.title, { author: author.id })] };
  }
  if (operation.type !== "rename") throw new Error("Unknown board operation");
  if (!value.items.some(record => record.id === operation.id)) return value;
  return {
    ...value,
    items: value.items.map(record => record.id === operation.id ? { ...record, title: operation.title } : record),
  };
}

function harness(post = () => {}) {
  const requests = [], snapshots = [], errors = [];
  let receive, timeout;
  const parent = {
    postMessage(message, origin) {
      assert.equal(origin, "*");
      requests.push(structuredClone(message));
      post(requests.at(-1));
    },
  };
  const frame = {
    parent,
    addEventListener(event, handler) { assert.equal(event, "message"); receive = handler; },
    setTimeout(callback, ms) { assert.equal(ms, 1000); timeout = callback; return 1; },
    clearTimeout(id) { assert.equal(id, 1); timeout = undefined; },
  };
  runInNewContext(source, { window: frame, structuredClone: value => structuredClone(value) });

  function reply(data, from = parent) { receive({ source: from, data: structuredClone(data) }); }
  function send(type, fields) { reply({ type, key: "board", scope: "org", ...fields }); }
  return {
    frame, requests, snapshots, errors, reply, send,
    open(options = {}) {
      return frame.StarterState.open({ key: "board", migrate, apply, onValue: snapshot => {
        snapshots.push(structuredClone(snapshot));
      }, onError: error => errors.push(error), ...options });
    },
    ready(fields = {}) {
      reply({ type: "state:ready", enabled: true, scope: "org", scopes: ["org", "viewer"], viewer, ...fields });
    },
    expire() { assert.equal(typeof timeout, "function"); timeout(); },
    value(value, revision, fields) { send("state:value", { value, revision, ...fields }); },
    conflict(value, revision) {
      send("state:value", { value, revision, conflict: true });
      send("state:error", { reason: "conflict" });
    },
    saved(revision, fields) { send("state:saved", { revision, ...fields }); },
  };
}

const get = (key = "board", scope = "org") => ({ type: "state:get", scope, key });
const put = (value, ifRevision, key = "board", scope = "org") => ({ type: "state:set", scope, key, value, ifRevision });

test("the canonical script can be copied into one inline script verbatim", () => {
  assert.ok(source.endsWith("\n"));
  assert.doesNotMatch(source, /<\/script/i);
  const marker = '<script data-starter-state-client>\n';
  const html = `${marker}${source}</script><script>/* Body-owned code */</script>`;
  const sections = html.split(marker);
  assert.equal(sections.length, 2);
  assert.equal(sections[1].split("</script>")[0], source);
});

test("one handshake, cached then fresh values, and only matching parent, scope and key", async () => {
  const h = harness();
  const shared = h.open();
  const privateBoard = h.open({ scope: "viewer", onValue: undefined });
  assert.throws(() => h.open(), /already open/);
  assert.deepEqual(h.requests, [{ type: "state:hello" }]);
  h.reply({ type: "state:ready", enabled: false }, {});
  h.ready();
  assert.deepEqual(structuredClone(await shared.ready), { enabled: true, viewer });
  const current = shared.load();
  const personal = privateBoard.load();
  await flush();
  assert.deepEqual(h.requests.slice(1), [get(), get("board", "viewer")]);
  h.reply({ ...get(), type: "state:value", value: board(item("a", "wrong window")), revision: 2 }, {});
  h.value(board(item("a", "private")), 9, { scope: "viewer" });
  h.value(board(item("a", "wrong key")), 123, { key: "other" });
  assert.equal(h.snapshots.length, 0);
  assert.deepEqual(structuredClone(await personal), { value: board(item("a", "private")), revision: 9 });

  const cached = board(item("a", "cached"));
  const fresh = board(item("a", "fresh"));
  h.value(cached, 2);
  assert.deepEqual(structuredClone(await current), { value: cached, revision: 2 });
  h.value(fresh, 3);
  await flush();
  assert.deepEqual(h.snapshots, [{ value: cached, revision: 2 }, { value: fresh, revision: 3 }]);
  const changed = shared.mutate(rename("a", "edited"));
  await flush();
  assert.deepEqual(h.requests.at(-1), put(board(item("a", "edited")), 3));
  h.saved(4);
  await changed;
  assert.equal(h.errors.length, 0);
});

test("the first edit uses revision zero and same-key edits wait for an acknowledgement", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const first = state.mutate({ ...rename("a", "first"), type: "add" });
  const second = state.mutate(rename("a", "second"));
  await flush();
  assert.deepEqual(h.requests.slice(1), [get()]);
  h.value(null, 0);
  await flush();
  const firstValue = board(item("a", "first", { author: viewer.id }));
  assert.deepEqual(h.requests.slice(1), [get(), put(firstValue, 0)]);
  h.saved(1, { scope: "viewer" });
  h.saved(1, { key: "other" });
  h.saved(4);
  await flush();
  assert.equal(h.requests.length, 3);
  h.saved(1);
  assert.deepEqual(await first, { value: firstValue, revision: 1 });
  await flush();
  const secondValue = board(item("a", "second", { author: viewer.id }));
  assert.deepEqual(h.requests.at(-1), put(secondValue, 1));
  h.saved(2);
  assert.deepEqual(await second, { value: secondValue, revision: 2 });
});

test("loading an absent key renders a new default without writing it", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const loaded = state.load();
  await flush();
  h.value(null, 0);
  assert.deepEqual(structuredClone(await loaded), { value: board(), revision: 0 });
  await flush();
  assert.deepEqual(h.snapshots, [{ value: board(), revision: 0 }]);
  assert.deepEqual(h.requests.slice(1), [get()]);

  const edited = state.mutate({ ...rename("a", "First edit"), type: "add" });
  const expected = board(item("a", "First edit", { author: viewer.id }));
  await flush();
  assert.deepEqual(h.requests.slice(1), [get(), put(expected, 0)]);
  h.saved(1);
  assert.deepEqual(await edited, { value: expected, revision: 1 });
});

test("a stale migration rereads and leaves a teammate's completed migration intact", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const loaded = state.load();
  await flush();
  const legacy = { v: 0, items: [{ id: "a", label: "Draft", owner: "a" }], group: "demo" };
  h.value(legacy, 2);
  await flush();
  assert.deepEqual(h.requests.at(-1), put({ ...board(item("a", "Draft", { owner: "a" })), group: "demo" }, 2));

  const newerLegacy = { ...legacy, items: [...legacy.items, { id: "b", label: "Added" }] };
  h.conflict(newerLegacy, 3);
  await flush();
  assert.deepEqual(h.requests.at(-1), get());
  h.value(newerLegacy, 3);
  await flush();
  assert.deepEqual(h.requests.at(-1), put({ ...board(item("a", "Draft", { owner: "a" }), item("b", "Added")), group: "demo" }, 3));

  const newer = { ...board(item("a", "Reviewed", { owner: "a" }), item("b", "Added")), group: "demo" };
  h.conflict(newer, 4);
  await flush();
  assert.deepEqual(h.requests.at(-1), get());
  h.value(newer, 4);
  assert.deepEqual(structuredClone(await loaded), { value: newer, revision: 4 });
  assert.deepEqual(h.requests.filter(message => message.type === "state:set").map(message => message.ifRevision), [2, 3]);
});

test("a late fresh legacy value still migrates, and an unsupported version never writes", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const loaded = state.load();
  await flush();
  h.value(board(), 2);
  await loaded;
  h.value({ v: 0, items: [{ id: "a", label: "Old" }] }, 3);
  await flush();
  assert.deepEqual(h.requests.at(-1), put(board(item("a", "Old")), 3));
  h.saved(4);
  await flush();
  const future = state.load();
  const rejected = assert.rejects(future, /Unsupported board version/);
  await flush();
  h.value({ v: 2, items: [] }, 5);
  await rejected;
  assert.deepEqual(h.requests.at(-1), get());
  assert.equal(h.requests.filter(message => message.type === "state:set").length, 1);
  assert.equal(h.errors.length, 0);
  h.value({ v: 3, items: [] }, 6);
  await flush();
  assert.equal(h.errors.length, 1);
  assert.match(h.errors[0].message, /Unsupported board version/);
});

test("missing and explicitly disabled bridges stay disabled, even after a late reply", async () => {
  for (const disabledReply of [false, true]) {
    const h = harness();
    const state = h.open();
    if (disabledReply) h.ready({ enabled: false });
    else h.expire();
    assert.deepEqual(structuredClone(await state.ready), { enabled: false, viewer: null });
    h.ready();
    h.value({ v: 0, items: [] }, 1);
    await assert.rejects(state.load(), /disabled/);
    await assert.rejects(state.mutate(rename("a", "in memory only")), /disabled/);
    assert.deepEqual(h.requests, [{ type: "state:hello" }]);
  }
});

test("a non-conflict failure rejects without retry and releases the lane", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const first = state.mutate(rename("a", "rejected"));
  const rejected = assert.rejects(first, error => error.reason === "forbidden");
  await flush();
  h.value(board(item("a", "before")), 2);
  await flush();
  h.send("state:error", { reason: "forbidden" });
  await rejected;
  assert.deepEqual(h.requests.slice(1), [get(), put(board(item("a", "rejected")), 2)]);
  const next = state.mutate(rename("a", "explicit new edit"));
  await flush();
  assert.deepEqual(h.requests.at(-1), put(board(item("a", "explicit new edit")), 2));
  h.saved(3);
  await next;
});

test("conflict retries replay one edit by ID at most three times and surface the latest value", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const operation = rename("a", "Mine");
  const edited = state.mutate(operation);
  operation.title = "Changed by caller after submit";
  const latest = revision => ({ ...board(item("b", `Teammate ${revision}`), item("a", "Their title", { tag: revision })), group: "demo" });
  let exhausted;
  const rejected = assert.rejects(edited, error => {
    exhausted = error;
    return error.reason === "conflict";
  });
  await flush();
  for (let revision = 10; revision <= 13; revision++) {
    assert.deepEqual(h.requests.at(-1), get());
    h.value(latest(revision), revision);
    await flush();
    const attempted = latest(revision);
    attempted.items[1].title = "Mine";
    assert.deepEqual(h.requests.at(-1), put(attempted, revision));
    h.conflict(latest(revision + 1), revision + 1);
    await flush();
  }
  await rejected;
  assert.deepEqual(exhausted.current, { value: latest(14), revision: 14 });
  assert.equal(h.requests.filter(message => message.type === "state:get").length, 4);
  assert.equal(h.requests.filter(message => message.type === "state:set").length, 4);
});

test("a late conflict spends the acknowledged edit's remaining retry budget", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const saved = state.mutate(rename("a", "Mine"));
  await flush();
  const other = board(item("a", "Other"));
  h.value(other, 1);
  await flush();
  h.conflict(other, 2);
  await flush();
  assert.deepEqual(h.requests.at(-1), get());
  h.value(other, 2);
  await flush();
  assert.deepEqual(h.requests.at(-1), put(board(item("a", "Mine")), 2));
  h.saved(3);
  await saved;
  h.conflict(other, 3);
  for (let revision = 3; revision <= 4; revision++) {
    await flush();
    assert.deepEqual(h.requests.at(-1), get());
    h.value(other, revision);
    await flush();
    assert.deepEqual(h.requests.at(-1), put(board(item("a", "Mine")), revision));
    h.conflict(other, revision + 1);
  }
  await flush();
  assert.deepEqual(h.requests.filter(message => message.type === "state:set").map(message => message.ifRevision), [1, 2, 3, 4]);
  assert.equal(h.errors.length, 1);
  assert.equal(h.errors[0].reason, "conflict");
  assert.deepEqual(h.errors[0].current, { value: other, revision: 5 });
});

test("a late add conflict keeps the existing record with the same ID", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const saved = state.mutate({ type: "add", id: "a", title: "Mine" });
  await flush();
  h.value(board(), 1);
  await flush();
  h.saved(2);
  await saved;
  const existing = board(item("a", "Already saved", { author: viewer.id, tag: "reviewed" }));
  h.conflict(existing, 2);
  await flush();
  assert.deepEqual(h.requests.at(-1), get());
  h.value(existing, 2);
  await flush();
  assert.equal(h.requests.filter(message => message.type === "state:set").length, 1);
  assert.deepEqual(h.snapshots.at(-1), { value: existing, revision: 2 });
  assert.equal(h.errors.length, 0);
});

function productionBroker({ initial, draft, beforeWrite = () => {} }) {
  const h = harness(message => broker.handle({ source: h.frame, data: message }));
  const cache = new Map(draft ? [["artifact-state:artifact:board", JSON.stringify({ ...initial, draft })]] : []);
  const timers = new Map();
  const writes = [], replies = [];
  let server = initial;
  const broker = createBroker({
    artifactId: "artifact", enabled: true, viewerId: viewer.id, viewerName: viewer.name,
    frame: () => h.frame,
    post: message => queueMicrotask(() => {
      replies.push(structuredClone(message));
      h.reply(message);
    }),
    storage: {
      getItem: key => cache.get(key) ?? null,
      setItem: (key, entry) => cache.set(key, entry),
      removeItem: key => cache.delete(key),
    },
    setTimer(callback, ms) { assert.equal(ms, 500); timers.set(callback, callback); return callback; },
    clearTimer: timer => timers.delete(timer),
    async fetch(path, init) {
      const reply = (status, body) => ({ status, ok: status < 400, json: async () => body });
      if (!path.startsWith("/artifact/state/board")) return reply(200, { keys: [] });
      if (!init) return reply(200, server);
      const write = JSON.parse(init.body);
      writes.push(write);
      await beforeWrite(write, writes.length);
      if (write.if_revision !== server.revision) return reply(409, { error: "conflict", ...server });
      server = { value: write.value, revision: server.revision + 1 };
      return reply(200, { revision: server.revision });
    },
  });

  return {
    ...h, timers, writes, replies,
    get server() { return server; },
    set server(entry) { server = entry; },
    advance() {
      assert.equal(timers.size, 1);
      const [run] = timers.values();
      timers.clear();
      run();
    },
  };
}

test("the production broker carries a conditional replay through to acknowledgement", async () => {
  const h = productionBroker({ initial: { value: board(item("a", "Initial", { tag: "a" })), revision: 1 } });
  const state = h.open();
  await state.load();
  const saved = state.mutate(rename("a", "Mine"));
  await flush();
  // A teammate updates the same record and adds another one before our PUT.
  h.server = {
    value: board(item("b", "Teammate"), item("a", "Initial", { tag: "new tag" })), revision: 2,
  };
  h.advance();
  await flush();
  h.advance();
  const expected = board(item("b", "Teammate"), item("a", "Mine", { tag: "new tag" }));
  assert.deepEqual(await saved, { value: expected, revision: 3 });
  assert.deepEqual(h.writes.map(write => write.if_revision), [1, 2]);
  assert.deepEqual(h.server.value, expected);
});

test("the production broker's recovered draft acknowledgement cannot lose a new edit", async () => {
  const initial = { value: board(item("a", "Initial")), revision: 1 };
  const recovered = board(item("a", "Recovered"), item("b", "From draft"));
  let releaseDraft;
  const h = productionBroker({
    initial, draft: { value: recovered, ifRevision: 1 },
    beforeWrite: (_, count) => count === 1 ? new Promise(resolve => { releaseDraft = resolve; }) : undefined,
  });
  const state = h.open();
  await state.load();
  h.advance();
  assert.deepEqual(h.writes, [{ value: recovered, if_revision: 1 }]);

  const saved = state.mutate(rename("a", "New edit"));
  await flush();
  const expected = board(item("a", "New edit"), item("b", "From draft"));
  assert.deepEqual(h.requests.at(-1), put(expected, 1));
  releaseDraft();
  await flush();
  assert.deepEqual(h.server, { value: recovered, revision: 2 });
  h.advance();
  await flush();
  assert.deepEqual(h.requests.slice(-2), [get(), put(expected, 2)]);
  h.advance();
  await saved;
  await flush();
  assert.deepEqual(h.writes.map(write => write.if_revision), [1, 1, 2]);
  assert.deepEqual(h.server, { value: expected, revision: 3 });
  assert.deepEqual(h.snapshots.at(-1), h.server);
  assert.equal(h.errors.length, 0);
});

test("a late conflict lets a newer pending edit save both operations without overwriting it", async () => {
  const initial = { value: board(item("a", "Initial")), revision: 1 };
  const recovered = board(item("a", "Recovered"), item("b", "From draft"));
  let releaseDraft, releaseStale;
  const h = productionBroker({
    initial, draft: { value: recovered, ifRevision: 1 },
    beforeWrite(_, count) {
      if (count === 1) return new Promise(resolve => { releaseDraft = resolve; });
      if (count === 2) return new Promise(resolve => { releaseStale = resolve; });
    },
  });
  const state = h.open();
  await state.load();
  h.advance();
  const first = state.mutate(rename("a", "First edit"));
  await flush();
  releaseDraft();
  await first;
  h.advance();
  const later = state.mutate(rename("a", "Later edit"));
  await flush();
  const expected = board(item("a", "Later edit"), item("b", "From draft"));
  assert.deepEqual(h.requests.at(-1), put(expected, 2));
  releaseStale();
  await flush();
  h.advance();
  assert.deepEqual(await later, { value: expected, revision: 3 });
  await flush();
  assert.equal(h.timers.size, 0);
  assert.deepEqual(h.writes.map(write => write.if_revision), [1, 1, 2]);
  assert.deepEqual(h.server, { value: expected, revision: 3 });
  assert.equal(h.errors.length, 0);
});

// Run every scheduled broker job, including work queued by late responses. A
// pending promise with no remaining timer is a failure, even if the PUT landed.
async function drain(h, operation) {
  let result;
  operation.then(value => { result = { value }; }, error => { result = { error }; });
  await flush();
  for (let round = 0; h.timers.size && round < 6; round++) {
    h.advance();
    await flush();
  }
  assert.equal(h.timers.size, 0);
  assert.ok(result, "The client left a request unsettled");
  if (result.error) throw result.error;
  return result.value;
}

const recoveredBoard = board(item("a", "Recovered"), item("b", "Before"));
const teammateBoard = (title = "Recovered") => ({
  ...board(item("c", "Teammate"), item("b", "Before"), item("a", title, { tag: "shared" })),
  owner: "team",
});
const mergedBoard = (title = "A") => ({
  ...board(item("c", "Teammate"), item("b", "B"), item("a", title, { tag: "shared" })),
  owner: "team",
});

async function provisionalEdit() {
  let releaseDraft;
  const h = productionBroker({
    initial: { value: board(item("a", "Initial")), revision: 1 },
    draft: { value: recoveredBoard, ifRevision: 1 },
    beforeWrite: (_, count) => count === 1 ? new Promise(resolve => { releaseDraft = resolve; }) : undefined,
  });
  const state = h.open();
  await state.load();
  h.advance();
  const first = state.mutate(rename("a", "A"));
  await flush();
  releaseDraft();
  await flush();
  assert.deepEqual(await first, { value: board(item("a", "A"), item("b", "Before")), revision: 2 });
  assert.deepEqual(h.server, { value: recoveredBoard, revision: 2 });
  assert.equal(h.timers.size, 1);
  h.server = { value: teammateBoard(), revision: 3 };
  return { h, state };
}

test("the 409 outranks a queued draft labelled with the same revision during replay", async () => {
  const { h, state } = await provisionalEdit();
  // A starts before B replaces the queued job. B is still in the broker cache
  // when A's 409 arrives, so the mandatory reread echoes A+B without c.
  const second = state.mutate(rename("b", "B"));
  h.advance();
  const actual = await drain(h, second);
  assert.deepEqual(h.writes.map(write => write.if_revision), [1, 1, 3]);
  assert.deepEqual(h.requests.slice(-2), [get(), put(mergedBoard(), 3)]);
  assert.deepEqual(h.server, { value: mergedBoard(), revision: 4 });
  assert.deepEqual(actual, h.server);
  assert.deepEqual(h.snapshots.at(-1), h.server);
  assert.equal(h.errors.length, 0);
});

test("refresh before coalescing preserves the provisional edit and teammate fields", async () => {
  const { h, state } = await provisionalEdit();
  await state.load();
  await flush();
  assert.deepEqual(h.snapshots.at(-1), h.server);
  const actual = await drain(h, state.mutate(rename("b", "B")));
  assert.deepEqual(h.writes.map(write => write.if_revision), [1, 3]);
  assert.deepEqual(h.server, { value: mergedBoard(), revision: 4 });
  assert.deepEqual(actual, h.server);
  assert.deepEqual(h.snapshots.at(-1), h.server);
  assert.equal(h.errors.length, 0);
});

test("after a genuine save even a teammate's exact reversal survives refresh and a new edit", async () => {
  const h = productionBroker({ initial: { value: recoveredBoard, revision: 1 } });
  const state = h.open();
  await state.load();
  const first = await drain(h, state.mutate(rename("a", "A")));
  assert.deepEqual(first, h.server);
  assert.equal(h.server.value.items[0].title, "A");
  h.server = { value: teammateBoard(), revision: 3 };
  await state.load();
  await flush();
  assert.deepEqual(h.snapshots.at(-1), h.server);
  const actual = await drain(h, state.mutate(rename("b", "B")));
  assert.deepEqual(h.server, { value: mergedBoard("Recovered"), revision: 4 });
  assert.deepEqual(actual, h.server);
  assert.deepEqual(h.writes.map(write => write.if_revision), [1, 3]);
  assert.equal(h.errors.length, 0);
});

test("identical coalesced and reverted conflicts report the uncertain edit for review", async () => {
  const pending = await provisionalEdit();
  const h = productionBroker({ initial: { value: recoveredBoard, revision: 1 } });
  const state = h.open();
  await state.load();
  await drain(h, state.mutate(rename("a", "A")));
  h.server = { value: teammateBoard(), revision: 3 };

  // Without a refresh, B replaces the still queued A in the first history.
  // In the second, the teammate reverted a real save. The frame sees exactly
  // the same messages. Replaying A unconditionally would overwrite the revert.
  for (const run of [pending, { h, state }]) {
    const actual = await drain(run.h, run.state.mutate(rename("b", "B")));
    assert.deepEqual(run.h.server, { value: mergedBoard("Recovered"), revision: 4 });
    assert.deepEqual(actual, run.h.server);
    assert.equal(run.h.errors.length, 1);
    const [error] = run.h.errors;
    assert.equal(error.reason, "conflict");
    assert.deepEqual(error.current, { value: teammateBoard(), revision: 3 });
    assert.deepEqual(error.operations, [rename("a", "A")]);
  }
  assert.deepEqual(h.requests, pending.h.requests);
  assert.deepEqual(h.replies, pending.h.replies);
  assert.equal(h.writes[0].value.items[0].title, "A");
  assert.equal(pending.h.writes[0].value.items[0].title, "Recovered");
});

test("a failed write after a provisional acknowledgement reports the background failure", async () => {
  let releaseDraft;
  const h = productionBroker({
    initial: { value: board(), revision: 1 },
    draft: { value: recoveredBoard, ifRevision: 1 },
    beforeWrite(_, count) {
      if (count === 1) return new Promise(resolve => { releaseDraft = resolve; });
      throw new Error("network");
    },
  });
  const state = h.open();
  await state.load();
  h.advance();
  const first = state.mutate(rename("a", "A"));
  await flush();
  releaseDraft();
  await drain(h, first);
  assert.equal(h.errors.length, 1);
  assert.equal(h.errors[0].reason, "network");
  assert.deepEqual(h.server, { value: recoveredBoard, revision: 2 });
  assert.equal(h.writes.length, 2);
});

test("overlapping conflicts retain both operations when the newer PUT has already drained", async () => {
  const h = harness();
  const state = h.open();
  h.ready();
  const first = state.mutate(rename("a", "A"));
  await flush();
  h.value(recoveredBoard, 1);
  await flush();
  h.saved(2);
  await first;

  const second = state.mutate(rename("b", "B"));
  await flush();
  h.conflict(teammateBoard(), 3);
  await flush();
  assert.deepEqual(h.requests.at(-1), get());
  h.conflict(teammateBoard(), 3);
  h.value(teammateBoard(), 3);
  await flush();
  assert.deepEqual(h.requests.at(-1), put(mergedBoard(), 3));
  h.saved(4);
  assert.deepEqual(await second, { value: mergedBoard(), revision: 4 });
  assert.equal(h.errors.length, 0);
});

test("without a background handler an ambiguous reversal rejects for review", async () => {
  const h = productionBroker({ initial: { value: recoveredBoard, revision: 1 } });
  const state = h.open({ onError: undefined });
  await state.load();
  await drain(h, state.mutate(rename("a", "A")));
  h.server = { value: teammateBoard(), revision: 3 };
  await assert.rejects(drain(h, state.mutate(rename("b", "B"))), error => {
    assert.deepEqual(error.operations, [rename("a", "A")]);
    assert.deepEqual(error.current, h.server);
    return error.reason === "conflict";
  });
  assert.deepEqual(h.server, { value: teammateBoard(), revision: 3 });
});
