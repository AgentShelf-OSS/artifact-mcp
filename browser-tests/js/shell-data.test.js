import { test, assert, readText, runInNewContext, setImmediate, readShell } from "./harness.js";

const sdk = await readText("assets/artifact-data-client.js");
const shell = await readShell();
const brokerStart = shell.indexOf("  function createViewerDataBroker(options)");
const brokerEnd = shell.indexOf("\n  var dataBroker=", brokerStart);
let brokerFetch = () => Promise.reject(new Error("missing fetch"));
const brokerContext = { AbortController, Map, Promise, encodeURIComponent, JSON, Error, setTimeout, clearTimeout, fetch: (...args) => brokerFetch(...args), EventSource: class {} };
const createDataBroker = runInNewContext(shell.slice(brokerStart, brokerEnd) + "\ncreateViewerDataBroker", brokerContext);

function harness() {
  const messages = [], handlers = [], timers = [], listeners = new Map();
  const parent = { postMessage: message => messages.push(message) };
  const window = { parent, addEventListener: (type, handler) => { if (!listeners.has(type)) listeners.set(type, []); listeners.get(type).push(handler); if (type === "message") handlers.push(handler); }, setTimeout: (fn, ms) => { timers.push({ fn, ms }); return timers.length; } };
  runInNewContext(sdk, { window, setTimeout: window.setTimeout, clearTimeout: () => {}, Map, Promise, Error, AbortController });
  return { window, parent, messages, handlers, timers, receive(data, source = parent) { handlers.forEach(handler => handler({ data, source })); }, fire(type, event = {}) { (listeners.get(type) || []).forEach(handler => handler(event)); } };
}

async function flush() { await new Promise(resolve => setImmediate(resolve)); await Promise.resolve(); }

// The harness records client timers without running them. Firing a delay runs every
// not-yet-run timer scheduled with that delay (retryHello schedules the next one).
function fireTimers(h, ms) {
  const due = h.timers.filter(timer => timer.ms === ms && !timer.ran);
  due.forEach(timer => { timer.ran = true; timer.fn(); });
  return due.length;
}
function expireReady(h) {
  for (let i = 0; i < 11; i++) fireTimers(h, 100);
  fireTimers(h, 1100);
}
function helloCount(h) { return h.messages.filter(message => message.type === "data:hello").length; }
function collectStatuses(h) {
  const statuses = [];
  const unsubscribe = h.window.artifact.data.onStatus(value => statuses.push(JSON.parse(JSON.stringify(value))));
  return { statuses, unsubscribe };
}

function brokerClient(bindings) {
  const calls = [], brokerMessages = [], events = [], frame = {};
  class FakeEventSource {
    constructor(url) { this.url = url; this.handlers = {}; this.closed = false; events.push(this); }
    addEventListener(type, callback) { (this.handlers[type] ||= []).push(callback); }
    close() { this.closed = true; }
    emit(type, value, lastEventId = "") { (this.handlers[type] || []).forEach(callback => callback({ data: JSON.stringify(value), lastEventId })); }
  }
  brokerFetch = (url, init) => { calls.push({ url, init }); return Promise.resolve({ ok: true, json: async () => ({ bindings }) }); };
  brokerContext.EventSource = FakeEventSource;
  const broker = createDataBroker({ enabled: true, artifactId: "artifact", revision: 3, frame: () => frame, post: message => brokerMessages.push(JSON.parse(JSON.stringify(message))) });
  const h = harness();
  return { broker, brokerMessages, events, frame, calls, h };
}

async function handshake(ctx) {
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  const ready = ctx.brokerMessages.find(message => message.type === "data:ready");
  assert.ok(ready && ready.enabled === true, "expected a ready message from the broker");
  ctx.h.receive(ready);
  await ctx.h.window.artifact.data.ready;
  ctx.brokerMessages.length = 0;
}

function deliver(ctx) { ctx.brokerMessages.splice(0).forEach(message => ctx.h.receive(message)); }

function feedSubscribes(ctx) { ctx.h.messages.filter(message => message.type === "data:subscribe").forEach(message => ctx.broker.handle({ source: ctx.frame, data: message })); }

test("SDK performs source-checked handshake and query", async () => {
  const h = harness();
  assert.deepEqual(JSON.parse(JSON.stringify(h.messages)), [{ type: "data:hello" }]);
  const state = h.window.artifact.data.ready;
  h.receive({ type: "data:ready", enabled: true, bindings: { reviews: { operations: { status: {} } } } });
  assert.deepEqual(JSON.parse(JSON.stringify(await state)), { enabled: true, bindings: { reviews: { operations: { status: {} } } } });
  await Promise.resolve();
  const result = h.window.artifact.data.query("reviews", "status", {});
  await Promise.resolve();
  const query = h.messages.at(-1);
  assert.equal(query.type, "data:query");
  h.receive({ type: "data:result", requestId: query.requestId, data: { ok: true } });
  assert.deepEqual(JSON.parse(JSON.stringify(await result)), { ok: true });
  h.receive({ type: "data:ready", enabled: true }, {});
  assert.equal(h.messages.length, 2);
});

test("SDK subscriptions are synchronous and callbacks receive envelopes", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  const unsubscribe = h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await Promise.resolve();
  const subscribe = h.messages.at(-1);
  assert.equal(subscribe.type, "data:subscribe");
  h.receive({ type: "data:event", requestId: subscribe.requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { type: "provider_event" } });
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { type: "provider_event" } }]);
  unsubscribe();
  assert.equal(h.messages.at(-1).type, "data:unsubscribe");
});

test("SDK routes multiplexed events to exactly one callback per request", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const first = [], second = [];
  const stopFirst = h.window.artifact.data.subscribe("reviews", "events", value => first.push(value.id));
  const stopSecond = h.window.artifact.data.subscribe("reviews", "events", value => second.push(value.id));
  await Promise.resolve();
  const requests = h.messages.filter(message => message.type === "data:subscribe");
  h.receive({ type: "data:event", requestId: requests[0].requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "a", data: {} });
  h.receive({ type: "data:event", requestId: requests[1].requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "b", data: {} });
  assert.deepEqual(first, ["a"]);
  assert.deepEqual(second, ["b"]);
  stopFirst();
  h.receive({ type: "data:event", requestId: requests[1].requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "c", data: {} });
  assert.deepEqual(first, ["a"]);
  assert.deepEqual(second, ["b", "c"]);
  stopSecond();
});

test("historical broker capability stays disabled and does not fetch", () => {
  const calls = [], messages = [], frame = {};
  const broker = createDataBroker({ enabled: false, artifactId: "old", frame: () => frame, post: message => messages.push(message) });
  assert.equal(broker.handle({ source: frame, data: { type: "data:hello" } }), true);
  assert.deepEqual(JSON.parse(JSON.stringify(messages)), [{ type: "data:ready", enabled: false, bindings: {} }]);
  assert.equal(calls.length, 0);
});

test("a viewer without live bindings reports a disabled capability", async () => {
  const messages = [], frame = {};
  brokerFetch = () => Promise.resolve({ ok: true, json: async () => ({ bindings: {} }) });
  const broker = createDataBroker({ enabled: true, artifactId: "unbound", frame: () => frame, post: message => messages.push(message) });
  broker.handle({ source: frame, data: { type: "data:hello" } });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(JSON.parse(JSON.stringify(messages)), [{ type: "data:ready", enabled: false, bindings: {} }]);
});

test("real shell broker multiplexes callbacks, cursors, status, and source checks", async () => {
  const calls = [], messages = [], frame = {}, events = [];
  class FakeEventSource {
    constructor(url) { this.url = url; this.handlers = {}; this.closed = false; events.push(this); }
    addEventListener(type, callback) { (this.handlers[type] ||= []).push(callback); }
    close() { this.closed = true; }
    emit(type, value, lastEventId = "") { (this.handlers[type] || []).forEach(callback => callback({ data: JSON.stringify(value), lastEventId })); }
  }
  brokerFetch = (url, init) => { calls.push({ url, init }); return Promise.resolve({ ok: true, json: async () => ({ bindings: { reviews: { operations: ["status"], subscriptions: ["events"] } } }) }); };
  const contextBroker = createDataBroker;
  brokerContext.EventSource = FakeEventSource;
  const broker = createDataBroker({ enabled: true, artifactId: "artifact", frame: () => frame, post: message => messages.push(JSON.parse(JSON.stringify(message))) });
  assert.equal(broker.handle({ source: {}, data: { type: "data:hello" } }), false);
  broker.handle({ source: frame, data: { type: "data:hello" } });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls.length, 1);
  broker.handle({ source: frame, data: { type: "data:subscribe", requestId: "one", binding: "reviews", subscription: "events" } });
  broker.handle({ source: frame, data: { type: "data:subscribe", requestId: "two", binding: "reviews", subscription: "events" } });
  assert.equal(events.length, 2);
  events[1].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }, "7");
  assert.deepEqual(messages.filter(message => message.type === "data:event").map(message => message.requestId), ["one", "two"]);
  broker.handle({ source: frame, data: { type: "data:unsubscribe", requestId: "one", binding: "reviews", subscription: "events" } });
  events[2].emit("data:status", { state: "reconnecting" });
  events[2].emit("data:resync", { reason: "gap" });
  const tail = messages.slice(-2);
  assert.deepEqual(tail.map(message => [message.requestId, message.event, message.data]), [["two", "data:status", { state: "reconnecting" }], ["two", "data:resync", { reason: "gap" }]]);
  broker.handle({ source: frame, data: { type: "data:subscribe", requestId: "three", binding: "reviews", subscription: "events" } });
  assert.match(events.at(-1).url, /cursor=/);
  broker.close();
  assert.equal(events.at(-1).closed, true);
  void contextBroker;
});

test("rejected subscription delivers exactly one sanitized failure through the legacy callback", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  const unsubscribe = h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  h.receive({ type: "data:error", requestId, reason: "data_unavailable" });
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  h.receive({ type: "data:error", requestId, reason: "data_unavailable" });
  h.receive({ type: "data:event", requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "9", data: {} });
  assert.equal(received.length, 1);
  assert.equal(typeof unsubscribe, "function");
});

test("subscription error preserves approved reasons and sanitizes provider detail", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const seen = {};
  const subscribe = async (topic, reason) => {
    const received = [];
    h.window.artifact.data.subscribe("reviews", topic, value => received.push(value));
    await flush();
    const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
    h.receive({ type: "data:error", requestId, reason });
    seen[topic] = received;
  };
  await subscribe("bad", "bad_params");
  await subscribe("missing", "not_found");
  await subscribe("provider", "provider exploded at https://upstream.example/?token=secret");
  await subscribe("other", "too_large");
  assert.deepEqual(JSON.parse(JSON.stringify(seen.bad)), [{ binding: "reviews", subscription: "bad", event: "data:status", id: "", data: { state: "unavailable", reason: "bad_params" } }]);
  assert.deepEqual(JSON.parse(JSON.stringify(seen.missing)), [{ binding: "reviews", subscription: "missing", event: "data:status", id: "", data: { state: "unavailable", reason: "not_found" } }]);
  assert.deepEqual(JSON.parse(JSON.stringify(seen.provider)), [{ binding: "reviews", subscription: "provider", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  assert.deepEqual(JSON.parse(JSON.stringify(seen.other)), [{ binding: "reviews", subscription: "other", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  for (const received of Object.values(seen)) assert.equal("requestId" in received[0], false);
  assert.doesNotMatch(JSON.stringify(seen.provider), /upstream|token|secret/);
});

test("failed subscription receives no later events while others continue", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const first = [], second = [];
  h.window.artifact.data.subscribe("reviews", "events", value => first.push(value));
  h.window.artifact.data.subscribe("metrics", "summary", value => second.push(value));
  await flush();
  const requests = h.messages.filter(message => message.type === "data:subscribe");
  h.receive({ type: "data:error", requestId: requests[0].requestId, reason: "data_unavailable" });
  h.receive({ type: "data:event", requestId: requests[0].requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  h.receive({ type: "data:event", requestId: requests[1].requestId, binding: "metrics", subscription: "summary", event: "dashboard-event", id: "2", data: { n: 1 } });
  h.receive({ type: "data:event", requestId: requests[1].requestId, binding: "metrics", subscription: "summary", event: "data:status", id: "", data: { state: "reconnecting" } });
  assert.deepEqual(JSON.parse(JSON.stringify(first)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  assert.deepEqual(JSON.parse(JSON.stringify(second)), [
    { binding: "metrics", subscription: "summary", event: "dashboard-event", id: "2", data: { n: 1 } },
    { binding: "metrics", subscription: "summary", event: "data:status", id: "", data: { state: "reconnecting" } },
  ]);
});

test("second listener on an existing topic has independent request and error state", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const first = [], second = [];
  h.window.artifact.data.subscribe("reviews", "events", value => first.push(value));
  h.window.artifact.data.subscribe("reviews", "events", value => second.push(value));
  await flush();
  const requests = h.messages.filter(message => message.type === "data:subscribe");
  assert.notEqual(requests[0].requestId, requests[1].requestId);
  h.receive({ type: "data:error", requestId: requests[0].requestId, reason: "data_unavailable" });
  h.receive({ type: "data:event", requestId: requests[1].requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "b", data: {} });
  assert.deepEqual(JSON.parse(JSON.stringify(first)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  assert.deepEqual(JSON.parse(JSON.stringify(second)), [{ binding: "reviews", subscription: "events", event: "dashboard-event", id: "b", data: {} }]);
});

test("error after unsubscribe is ignored", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  const unsubscribe = h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  unsubscribe();
  h.receive({ type: "data:error", requestId, reason: "data_unavailable" });
  h.receive({ type: "data:event", requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  assert.deepEqual(received, []);
});

test("foreign source subscription error is ignored", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  h.receive({ type: "data:error", requestId, reason: "data_unavailable" }, {});
  assert.deepEqual(received, []);
  h.receive({ type: "data:event", requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  assert.equal(received.length, 1);
});

test("unsubscribe after rejection is idempotent and emits no duplicate error", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  const unsubscribe = h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  h.receive({ type: "data:error", requestId, reason: "data_unavailable" });
  unsubscribe();
  unsubscribe();
  await flush();
  assert.equal(received.length, 1);
  assert.ok(h.messages.filter(message => message.type === "data:unsubscribe").length <= 1);
  h.receive({ type: "data:error", requestId, reason: "data_unavailable" });
  assert.equal(received.length, 1);
});

test("repeated unsubscribe emits at most one data:unsubscribe", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  const unsubscribe = h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  unsubscribe();
  unsubscribe();
  unsubscribe();
  assert.equal(h.messages.filter(message => message.type === "data:unsubscribe").length, 1);
  h.receive({ type: "data:event", requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  assert.deepEqual(received, []);
});

test("non-function callback throws TypeError synchronously", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  for (const callback of [undefined, null, "not-a-function", 42]) {
    let error;
    try { h.window.artifact.data.subscribe("reviews", "events", callback); } catch (caught) { error = caught; }
    assert.ok(error, "expected subscribe to throw for a non-function callback");
    assert.equal(error.name, "TypeError");
    assert.match(String(error.message), /callback/);
  }
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
});

test("invalid subscription names report bad_params without posting or allocating an id", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const first = [], second = [], third = [];
  const stopFirst = h.window.artifact.data.subscribe("bad name", "events", value => first.push(value));
  const stopSecond = h.window.artifact.data.subscribe("reviews", "", value => second.push(value));
  const stopThird = h.window.artifact.data.subscribe(42, "events", value => third.push(value));
  for (const stop of [stopFirst, stopSecond, stopThird]) assert.equal(typeof stop, "function");
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(first)), [{ binding: "bad name", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "bad_params" } }]);
  assert.deepEqual(JSON.parse(JSON.stringify(second)), [{ binding: "reviews", subscription: "", event: "data:status", id: "", data: { state: "unavailable", reason: "bad_params" } }]);
  assert.deepEqual(JSON.parse(JSON.stringify(third)), [{ binding: 42, subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "bad_params" } }]);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId, "data-1");
  h.receive({ type: "data:event", requestId: "data-1", binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  assert.equal(received.length, 1);
});

test("unsubscribing before a local error is delivered suppresses it", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  const unsubscribe = h.window.artifact.data.subscribe("bad name", "events", value => received.push(value));
  unsubscribe();
  await flush();
  assert.deepEqual(received, []);
});

test("65th local subscription reports data_unavailable without allocating an entry", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const stops = [];
  for (let i = 0; i < 64; i++) stops.push(h.window.artifact.data.subscribe("reviews", "events", () => {}));
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 64);
  const received = [];
  const stopExtra = h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  assert.equal(typeof stopExtra, "function");
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 64);
  stopExtra();
  await flush();
  assert.equal(received.length, 1);
  stops[0]();
  const later = [];
  h.window.artifact.data.subscribe("reviews", "events", value => later.push(value));
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId, "data-65");
  h.receive({ type: "data:event", requestId: "data-65", binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  assert.equal(later.length, 1);
});

test("unsubscribe before ready suppresses the subscribe post", async () => {
  const h = harness();
  const unsubscribe = h.window.artifact.data.subscribe("reviews", "events", () => {});
  unsubscribe();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
});

test("pagehide unsubscribes active subscriptions and ignores later errors", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  h.fire("pagehide");
  assert.equal(h.messages.filter(message => message.type === "data:unsubscribe" && message.requestId === requestId).length, 1);
  h.receive({ type: "data:error", requestId, reason: "data_unavailable" });
  h.receive({ type: "data:event", requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  assert.deepEqual(received, []);
});

test("subscription while disabled reports data_unavailable", async () => {
  const h = harness();
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  h.receive({ type: "data:ready", enabled: false, bindings: {} });
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
});

test("real shell broker denies an unbound subscription and the client reports it", async () => {
  const ctx = brokerClient({ reviews: { subscriptions: ["events"] } });
  await handshake(ctx);
  const received = [];
  ctx.h.window.artifact.data.subscribe("reviews", "forbidden", value => received.push(value));
  await flush();
  feedSubscribes(ctx);
  deliver(ctx);
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "forbidden", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
});

test("real shell broker rejects the 17th unique topic and the first 16 stay active", async () => {
  const bindings = {};
  for (let i = 0; i < 17; i++) bindings["t" + i] = { subscriptions: ["events"] };
  const ctx = brokerClient(bindings);
  await handshake(ctx);
  const received = Array.from({ length: 17 }, () => []);
  for (let i = 0; i < 17; i++) {
    const index = i;
    ctx.h.window.artifact.data.subscribe("t" + i, "events", value => received[index].push(value));
  }
  await flush();
  feedSubscribes(ctx);
  deliver(ctx);
  assert.deepEqual(JSON.parse(JSON.stringify(received[16])), [{ binding: "t16", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  for (let i = 0; i < 16; i++) assert.deepEqual(received[i], []);
  ctx.events.at(-1).emit("artifact-data", { binding: "t0", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }, "7");
  deliver(ctx);
  assert.deepEqual(JSON.parse(JSON.stringify(received[0])), [{ binding: "t0", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }]);
  for (let i = 1; i < 16; i++) assert.deepEqual(received[i], []);
});

test("pagehide plus the documented unsubscribe-on-pagehide sends at most one data:unsubscribe", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const unsubscribe = h.window.artifact.data.subscribe("reviews", "events", () => {});
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  h.window.addEventListener("pagehide", unsubscribe, { once: true });
  h.fire("pagehide");
  assert.equal(h.messages.filter(message => message.type === "data:unsubscribe" && message.requestId === requestId).length, 1);
});

test("pagehide before data:ready does not post data:subscribe afterwards", async () => {
  const h = harness();
  h.window.artifact.data.subscribe("reviews", "events", () => {});
  h.fire("pagehide");
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
  assert.ok(h.messages.filter(message => message.type === "data:unsubscribe").length <= 1);
});

test("pagehide suppresses a pending local rejection", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  h.window.artifact.data.subscribe("bad name", "events", value => received.push(value));
  h.fire("pagehide");
  await flush();
  assert.deepEqual(received, []);
});

test("real shell broker rejects a duplicate requestId and keeps the first subscription", async () => {
  const ctx = brokerClient({ reviews: { subscriptions: ["events"] } });
  await handshake(ctx);
  const message = { type: "data:subscribe", requestId: "dup", binding: "reviews", subscription: "events" };
  assert.equal(ctx.broker.handle({ source: ctx.frame, data: message }), true);
  assert.deepEqual(ctx.brokerMessages, []);
  assert.equal(ctx.broker.handle({ source: ctx.frame, data: { ...message } }), true);
  assert.deepEqual(JSON.parse(JSON.stringify(ctx.brokerMessages)), [{ type: "data:error", requestId: "dup", reason: "data_unavailable" }]);
  ctx.brokerMessages.length = 0;
  ctx.events.at(-1).emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }, "7");
  assert.deepEqual(JSON.parse(JSON.stringify(ctx.brokerMessages)), [{ type: "data:event", requestId: "dup", binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }]);
});

test("late data:ready after the timeout enables queries, subscriptions, and reports recovered bindings", async () => {
  const h = harness();
  const { statuses } = collectStatuses(h);
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  expireReady(h);
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(await h.window.artifact.data.ready)), { enabled: false, bindings: {} });
  assert.deepEqual(statuses, [
    { state: "connecting", enabled: false, bindings: {} },
    { state: "unavailable", enabled: false, bindings: {} },
  ]);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
  h.receive({ type: "data:ready", enabled: true, bindings: { reviews: { operations: ["status"], subscriptions: ["events"] } } });
  await flush();
  assert.deepEqual(statuses.at(-1), { state: "enabled", enabled: true, bindings: { reviews: { operations: ["status"], subscriptions: ["events"] } } });
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 1);
  const result = h.window.artifact.data.query("reviews", "status", {});
  await flush();
  const query = h.messages.filter(message => message.type === "data:query").at(-1);
  h.receive({ type: "data:result", requestId: query.requestId, data: { ok: true } });
  assert.deepEqual(JSON.parse(JSON.stringify(await result)), { ok: true });
  // ready is one-shot: the late answer changed status only, not the resolved value.
  assert.deepEqual(JSON.parse(JSON.stringify(await h.window.artifact.data.ready)), { enabled: false, bindings: {} });
});

test("late data:ready after the timeout can settle as disabled", async () => {
  const h = harness();
  const { statuses } = collectStatuses(h);
  expireReady(h);
  await flush();
  h.receive({ type: "data:ready", enabled: false, bindings: {} });
  await flush();
  assert.deepEqual(statuses, [
    { state: "connecting", enabled: false, bindings: {} },
    { state: "unavailable", enabled: false, bindings: {} },
    { state: "disabled", enabled: false, bindings: {} },
  ]);
  await assert.rejects(() => h.window.artifact.data.query("reviews", "status", {}), { message: "data_unavailable" });
  h.receive({ type: "data:ready", enabled: true, bindings: { reviews: {} } });
  await flush();
  assert.equal(statuses.length, 3);
  await assert.rejects(() => h.window.artifact.data.query("reviews", "status", {}), { message: "data_unavailable" });
});

test("explicit disabled response is final and ignores a later enabled ready", async () => {
  const h = harness();
  const { statuses } = collectStatuses(h);
  h.receive({ type: "data:ready", enabled: false, bindings: {} });
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(await h.window.artifact.data.ready)), { enabled: false, bindings: {} });
  assert.deepEqual(statuses, [
    { state: "connecting", enabled: false, bindings: {} },
    { state: "disabled", enabled: false, bindings: {} },
  ]);
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } }]);
  await assert.rejects(() => h.window.artifact.data.query("reviews", "status", {}), { message: "data_unavailable" });
  const hellos = helloCount(h);
  h.receive({ type: "data:ready", enabled: true, bindings: { reviews: {} } });
  fireTimers(h, 100);
  fireTimers(h, 1100);
  await flush();
  assert.equal(statuses.length, 2);
  assert.equal(helloCount(h), hellos);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
  await assert.rejects(() => h.window.artifact.data.query("reviews", "status", {}), { message: "data_unavailable" });
});

test("duplicate data:ready from the parent is ignored after the first answer", async () => {
  const h = harness();
  const { statuses } = collectStatuses(h);
  h.receive({ type: "data:ready", enabled: true, bindings: { reviews: { operations: ["status"] } } });
  await flush();
  h.receive({ type: "data:ready", enabled: false, bindings: {} });
  h.receive({ type: "data:ready", enabled: true, bindings: { other: {} } });
  await flush();
  assert.deepEqual(statuses, [
    { state: "connecting", enabled: false, bindings: {} },
    { state: "enabled", enabled: true, bindings: { reviews: { operations: ["status"] } } },
  ]);
  assert.deepEqual(JSON.parse(JSON.stringify(await h.window.artifact.data.ready)), { enabled: true, bindings: { reviews: { operations: ["status"] } } });
});

test("forged data:ready from a foreign source does not change connecting state", async () => {
  const h = harness();
  const { statuses } = collectStatuses(h);
  h.receive({ type: "data:ready", enabled: true, bindings: { reviews: {} } }, {});
  h.receive({ type: "data:ready", enabled: false, bindings: {} }, {});
  await flush();
  assert.deepEqual(statuses, [{ state: "connecting", enabled: false, bindings: {} }]);
  const result = h.window.artifact.data.query("reviews", "status", {});
  let settled = false;
  result.then(() => { settled = true; }, () => { settled = true; });
  await flush();
  assert.equal(settled, false);
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
  h.receive({ type: "data:ready", enabled: true, bindings: { reviews: {} } });
  await flush();
  const query = h.messages.filter(message => message.type === "data:query").at(-1);
  h.receive({ type: "data:result", requestId: query.requestId, data: { ok: true } });
  assert.deepEqual(JSON.parse(JSON.stringify(await result)), { ok: true });
});

test("hello retries are bounded and stop after a ready", async () => {
  const h = harness();
  for (let i = 0; i < 5; i++) fireTimers(h, 100);
  assert.equal(helloCount(h), 6);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  for (let i = 0; i < 5; i++) fireTimers(h, 100);
  fireTimers(h, 1100);
  assert.equal(helloCount(h), 6);
});

test("hello retries stop after the timeout and a late ready does not resume them", async () => {
  const h = harness();
  expireReady(h);
  const hellos = helloCount(h);
  for (let i = 0; i < 5; i++) fireTimers(h, 100);
  assert.equal(helloCount(h), hellos);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  for (let i = 0; i < 5; i++) fireTimers(h, 100);
  assert.equal(helloCount(h), hellos);
});

test("query made while connecting is dispatched when a valid ready arrives", async () => {
  const h = harness();
  const result = h.window.artifact.data.query("reviews", "status", {});
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  const query = h.messages.filter(message => message.type === "data:query").at(-1);
  h.receive({ type: "data:result", requestId: query.requestId, data: { ok: true } });
  assert.deepEqual(JSON.parse(JSON.stringify(await result)), { ok: true });
});

test("query made while connecting rejects when ready is disabled and sends nothing", async () => {
  const h = harness();
  const result = h.window.artifact.data.query("reviews", "status", {});
  h.receive({ type: "data:ready", enabled: false, bindings: {} });
  await assert.rejects(result, { message: "data_unavailable" });
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
});

test("query made while connecting rejects on timeout and is not replayed by a late ready", async () => {
  const h = harness();
  const result = h.window.artifact.data.query("reviews", "status", {});
  expireReady(h);
  await assert.rejects(result, { message: "data_unavailable" });
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
});

test("query in unavailable rejects at once without waiting or sending", async () => {
  const h = harness();
  expireReady(h);
  await flush();
  await assert.rejects(() => h.window.artifact.data.query("reviews", "status", {}), { message: "data_unavailable" });
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
});

test("query aborted while waiting for readiness rejects promptly with AbortError and sends nothing", async () => {
  const h = harness();
  const controller = new AbortController();
  let outcome;
  const result = h.window.artifact.data.query("reviews", "status", {}, { signal: controller.signal });
  result.then(() => { outcome = "resolved"; }, error => { outcome = error; });
  controller.abort();
  await flush();
  assert.ok(outcome instanceof Error, "expected the aborted query to settle without waiting for readiness");
  assert.equal(outcome.name, "AbortError");
  expireReady(h);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
});

test("stream aborted while waiting for readiness rejects promptly and sends nothing", async () => {
  const h = harness();
  const controller = new AbortController();
  let outcome;
  const result = h.window.artifact.data.stream("concierge", "chat", { msg: "hi" }, () => {}, { signal: controller.signal });
  result.then(() => { outcome = "resolved"; }, error => { outcome = error; });
  controller.abort();
  await flush();
  assert.ok(outcome instanceof Error, "expected the aborted stream to settle without waiting for readiness");
  assert.equal(outcome.name, "AbortError");
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
});

test("onStatus reports the current status asynchronously and each change", async () => {
  const h = harness();
  const { statuses } = collectStatuses(h);
  assert.deepEqual(statuses, []);
  await flush();
  assert.deepEqual(statuses, [{ state: "connecting", enabled: false, bindings: {} }]);
  h.receive({ type: "data:ready", enabled: true, bindings: { reviews: {} } });
  await flush();
  assert.deepEqual(statuses, [
    { state: "connecting", enabled: false, bindings: {} },
    { state: "enabled", enabled: true, bindings: { reviews: {} } },
  ]);
  const late = collectStatuses(h);
  assert.deepEqual(late.statuses, []);
  await flush();
  assert.deepEqual(late.statuses, [{ state: "enabled", enabled: true, bindings: { reviews: {} } }]);
});

test("onStatus unsubscribe stops later notifications and is repeatable", async () => {
  const h = harness();
  const { statuses, unsubscribe } = collectStatuses(h);
  await flush();
  assert.equal(statuses.length, 1);
  unsubscribe();
  unsubscribe();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(statuses.length, 1);
});

test("onStatus with a non-function callback throws TypeError synchronously", async () => {
  const h = harness();
  for (const callback of [undefined, null, "not-a-function", 42]) {
    let error;
    try { h.window.artifact.data.onStatus(callback); } catch (caught) { error = caught; }
    assert.ok(error, "expected onStatus to throw for a non-function callback");
    assert.equal(error.name, "TypeError");
    assert.match(String(error.message), /callback/);
  }
  await flush();
});

test("a throwing onStatus callback does not affect other callbacks or the client", async () => {
  const h = harness();
  h.window.artifact.data.onStatus(() => { throw new Error("boom"); });
  const { statuses } = collectStatuses(h);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.deepEqual(statuses, [
    { state: "connecting", enabled: false, bindings: {} },
    { state: "enabled", enabled: true, bindings: {} },
  ]);
  const result = h.window.artifact.data.query("reviews", "status", {});
  await flush();
  const query = h.messages.filter(message => message.type === "data:query").at(-1);
  h.receive({ type: "data:result", requestId: query.requestId, data: { ok: true } });
  assert.deepEqual(JSON.parse(JSON.stringify(await result)), { ok: true });
});

test("an onStatus callback that unsubscribes a later listener prevents its notification", async () => {
  const h = harness();
  let stopSecond;
  h.window.artifact.data.onStatus(value => { if (value.state === "enabled" && stopSecond) stopSecond(); });
  const second = [];
  stopSecond = h.window.artifact.data.onStatus(value => second.push(JSON.parse(JSON.stringify(value))));
  await flush();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.deepEqual(second, [{ state: "connecting", enabled: false, bindings: {} }]);
});

test("an onStatus callback can call back into the client on recovery", async () => {
  const h = harness();
  let queried;
  h.window.artifact.data.onStatus(value => {
    if (value.state === "enabled") {
      queried = h.window.artifact.data.query("reviews", "status", {});
      h.window.artifact.data.subscribe("reviews", "events", () => {});
    }
  });
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 1);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 1);
  const query = h.messages.filter(message => message.type === "data:query").at(-1);
  h.receive({ type: "data:result", requestId: query.requestId, data: { ok: true } });
  assert.deepEqual(JSON.parse(JSON.stringify(await queried)), { ok: true });
});

test("subscription made while unavailable is kept, reports reconnecting once, and starts on a late ready", async () => {
  const h = harness();
  expireReady(h);
  await flush();
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "reconnecting" } }]);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 1);
  assert.equal(received.length, 1);
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  h.receive({ type: "data:event", requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  assert.equal(received.length, 2);
});

test("subscription made while connecting reports reconnecting on timeout and starts on a late ready", async () => {
  const h = harness();
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  expireReady(h);
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "reconnecting" } }]);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 1);
  assert.equal(received.length, 1);
});

test("subscription made while unavailable is rejected when a late ready is disabled", async () => {
  const h = harness();
  expireReady(h);
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  h.receive({ type: "data:ready", enabled: false, bindings: {} });
  await flush();
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [
    { binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "reconnecting" } },
    { binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "data_unavailable" } },
  ]);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
});

test("unsubscribe while connecting suppresses a late start", async () => {
  const h = harness();
  const unsubscribe = h.window.artifact.data.subscribe("reviews", "events", () => {});
  unsubscribe();
  expireReady(h);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
});

test("pagehide while connecting rejects waiting queries and starts nothing", async () => {
  const h = harness();
  const { statuses } = collectStatuses(h);
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  let outcome;
  const result = h.window.artifact.data.query("reviews", "status", {});
  result.then(() => { outcome = "resolved"; }, error => { outcome = error; });
  h.fire("pagehide");
  await flush();
  assert.ok(outcome instanceof Error, "expected the waiting query to settle on pagehide");
  assert.equal(outcome.name, "AbortError");
  assert.deepEqual(statuses, []);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:query").length, 0);
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 0);
  assert.deepEqual(statuses, []);
  assert.deepEqual(received, []);
});

test("pagehide after the timeout stops hello and suppresses status callbacks", async () => {
  const h = harness();
  expireReady(h);
  const hellos = helloCount(h);
  const { statuses } = collectStatuses(h);
  h.fire("pagehide");
  await flush();
  assert.deepEqual(statuses, []);
  for (let i = 0; i < 5; i++) fireTimers(h, 100);
  assert.equal(helloCount(h), hellos);
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.deepEqual(statuses, []);
});

// Issue #214: reconnect the live-data stream after a fatal EventSource error.

function reconnectClient(initialBindings = { reviews: { subscriptions: ["events"] } }) {
  const messages = [], events = [], timers = new Map(), scheduled = [];
  let nextTimer = 1, bindings = initialBindings, throwing = false, fetchImpl = null;
  const defaultFetch = () => Promise.resolve({ ok: true, json: async () => ({ bindings }) });
  const setTimer = (fn, ms) => { const id = nextTimer++; timers.set(id, { fn, ms }); scheduled.push(ms); return id; };
  const clearTimer = (id) => { timers.delete(id); };
  class FakeEventSource {
    constructor(url) {
      if (throwing) throw new Error("event source unavailable");
      this.url = url; this.handlers = {}; this.closed = false; this.readyState = 0; events.push(this);
    }
    addEventListener(type, callback) { (this.handlers[type] ||= []).push(callback); }
    close() { this.closed = true; this.readyState = 2; }
    emit(type, value, lastEventId = "") { (this.handlers[type] || []).forEach(callback => callback({ data: JSON.stringify(value), lastEventId })); }
    fireError() { if (this.onerror) this.onerror.call(this); }
    fireOpen() { this.emit("open", {}); }
  }
  brokerFetch = (...args) => (fetchImpl || defaultFetch)(...args);
  brokerContext.EventSource = FakeEventSource;
  const frame = {};
  const broker = createDataBroker({
    enabled: true, artifactId: "artifact", revision: 3, frame: () => frame,
    post: message => messages.push(JSON.parse(JSON.stringify(message))),
    setTimer, clearTimer,
  });
  return {
    broker, messages, events, timers, scheduled, frame,
    setBindings(next) { bindings = next; },
    setFetch(next) { fetchImpl = next; },
    setThrowing(value) { throwing = value; },
    subscribe(requestId, binding = "reviews", subscription = "events") {
      broker.handle({ source: frame, data: { type: "data:subscribe", requestId, binding, subscription } });
    },
    unsubscribe(requestId, binding = "reviews", subscription = "events") {
      broker.handle({ source: frame, data: { type: "data:unsubscribe", requestId, binding, subscription } });
    },
    pendingDelays() { return [...timers.values()].map(timer => timer.ms); },
    runNextTimer() {
      const first = timers.entries().next();
      assert.ok(!first.done, "expected a pending retry timer");
      timers.delete(first.value[0]);
      first.value[1].fn();
    },
    runDelay(ms) {
      for (const [id, timer] of timers) {
        if (timer.ms === ms) { timers.delete(id); timer.fn(); return; }
      }
      assert.fail("expected a pending timer of " + ms + " ms, got " + JSON.stringify([...timers.values()].map(timer => timer.ms)));
    },
    hide() { broker.hide(); },
    show() { broker.show(); },
    pause() { broker.pause(); },
    current() { return events.at(-1); },
  };
}

async function reconnectHandshake(ctx) {
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  const ready = ctx.messages.find(message => message.type === "data:ready");
  assert.ok(ready && ready.enabled === true, "expected a ready message from the broker");
  ctx.messages.length = 0;
}

function fatal(ctx, source = ctx.current()) { source.readyState = 2; source.fireError(); }

function subscriptionsIn(url) {
  return JSON.parse(decodeURIComponent(url.split("subscriptions=")[1].split("&")[0]));
}

test("fatal error reconnects after one second with the cursor preserved", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.events[0].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }, "7");
  assert.deepEqual(ctx.messages.filter(message => message.type === "data:event").map(message => message.requestId), ["one"]);
  ctx.messages.length = 0;
  fatal(ctx);
  assert.deepEqual(ctx.messages, [{ type: "data:event", requestId: "one", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "reconnecting" } }]);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  assert.equal(ctx.events.length, 1);
  ctx.runNextTimer();
  assert.equal(ctx.events.length, 2);
  assert.match(ctx.events[1].url, /cursor=7/);
  assert.deepEqual(subscriptionsIn(ctx.events[1].url), [{ binding: "reviews", subscription: "events" }]);
  assert.deepEqual(ctx.pendingDelays(), []);
  ctx.messages.length = 0;
  ctx.events[1].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "8", data: { n: 2 } }, "8");
  assert.deepEqual(ctx.messages.filter(message => message.type === "data:event").map(message => message.id), ["8"]);
});

test("repeated fatal errors double the delay and cap at thirty seconds", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  const expected = [1000, 2000, 4000, 8000, 16000, 30000, 30000];
  for (const delay of expected) {
    fatal(ctx);
    assert.deepEqual(ctx.pendingDelays(), [delay]);
    ctx.runNextTimer();
  }
  assert.deepEqual(ctx.scheduled, expected);
});

test("a successful open resets the reconnect delay", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.runNextTimer();
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [2000]);
  ctx.runNextTimer();
  ctx.current().fireOpen();
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
});

test("CONNECTING and OPEN errors leave retry to the browser and schedule no timer", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.current().readyState = 0;
  ctx.current().fireError();
  ctx.current().readyState = 1;
  ctx.current().fireError();
  assert.equal(ctx.messages.filter(message => message.event === "data:status" && message.data.state === "reconnecting").length, 2);
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 1);
});

test("capacity rejection closes the source and retries once after thirty seconds with the cursor kept", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.events[0].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }, "7");
  ctx.messages.length = 0;
  ctx.events[0].emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  assert.deepEqual(ctx.messages, [{ type: "data:event", requestId: "one", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "capacity_exceeded" } }], "status sent once with the reason");
  assert.equal(ctx.events[0].closed, true, "the rejected source is closed");
  assert.deepEqual(ctx.pendingDelays(), [30000], "exactly one thirty-second retry");
  assert.equal(ctx.events.length, 1, "no new source before the retry");
  ctx.runNextTimer();
  assert.equal(ctx.events.length, 2, "exactly one open EventSource after the retry");
  assert.match(ctx.events[1].url, /cursor=7/, "cursor kept across the retry");
  assert.deepEqual(ctx.pendingDelays(), []);
  ctx.messages.length = 0;
  ctx.events[1].emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  assert.deepEqual(ctx.pendingDelays(), [30000], "a second rejection waits thirty seconds again");
  assert.equal(ctx.events[1].closed, true);
});

test("after a capacity retry is accepted a later fatal error waits one second again", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.events[0].emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.runNextTimer();
  ctx.current().fireOpen();
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
});

test("unsubscribing the last subscription cancels the capacity retry timer", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.events[0].emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.unsubscribe("one");
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 1, "no source is created for the remaining subscriptions");
});

test("subscribe and unsubscribe during a capacity wait leave one timer", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.subscribe("two");
  ctx.current().emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.subscribe("three");
  assert.deepEqual(ctx.pendingDelays(), [], "the subscribe rebuild cancels the pending retry");
  assert.equal(ctx.events.length, 3, "one replacement source");
  ctx.current().emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.unsubscribe("three");
  assert.deepEqual(ctx.pendingDelays(), [], "the unsubscribe rebuild cancels the pending retry");
  assert.equal(ctx.events.length, 4);
});

test("status reasons other than capacity_exceeded are not forwarded", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.current().emit("data:status", { state: "unavailable", reason: "some_other_detail" });
  assert.deepEqual(ctx.messages, [{ type: "data:event", requestId: "one", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable" } }]);
});

test("unsubscribe of one subscription cancels the retry timer and rebuilds for the rest", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.subscribe("two");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.unsubscribe("one");
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 3);
  ctx.messages.length = 0;
  ctx.events[2].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: {} }, "7");
  assert.deepEqual(ctx.messages.filter(message => message.type === "data:event").map(message => message.requestId), ["two"]);
});

test("unsubscribe of the last subscription cancels the retry timer and creates no source", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.unsubscribe("one");
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 1);
});

test("close cancels the retry timer and late events from the old source are ignored", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.broker.close();
  assert.deepEqual(ctx.pendingDelays(), []);
  ctx.messages.length = 0;
  fatal(ctx, ctx.events[0]);
  ctx.events[0].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: {} }, "7");
  assert.deepEqual(ctx.messages, []);
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 1);
});

test("subscribe while a retry timer is waiting rebuilds immediately and keeps the doubled delay", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.subscribe("two");
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 2);
  ctx.messages.length = 0;
  ctx.events[1].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: {} }, "7");
  assert.deepEqual(ctx.messages.filter(message => message.type === "data:event").map(message => message.requestId), ["one", "two"]);
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [2000]);
});

test("late error, open and message from a replaced source are ignored", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  ctx.runNextTimer();
  fatal(ctx);
  ctx.runNextTimer();
  const replaced = ctx.current();
  ctx.subscribe("two");
  assert.equal(replaced.closed, true);
  ctx.messages.length = 0;
  replaced.readyState = 2;
  replaced.fireError();
  replaced.fireOpen();
  replaced.emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "99", data: {} }, "99");
  assert.deepEqual(ctx.messages, []);
  assert.deepEqual(ctx.pendingDelays(), []);
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [4000]);
  ctx.runNextTimer();
  assert.doesNotMatch(ctx.current().url, /cursor=/);
});

test("a constructor that throws reports unavailable, leaves no timer, and a later subscribe retries", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.setThrowing(true);
  ctx.subscribe("one");
  assert.deepEqual(ctx.messages, [{ type: "data:event", requestId: "one", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable" } }]);
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 0);
  ctx.setThrowing(false);
  ctx.subscribe("two");
  assert.equal(ctx.events.length, 1);
  assert.deepEqual(ctx.pendingDelays(), []);
});

test("a data:hello that disables bindings leaves the retry timer to rebuild", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.setBindings({});
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  const ready = ctx.messages.find(message => message.type === "data:ready");
  assert.ok(ready && ready.enabled === false, "expected a disabled ready message");
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.runNextTimer();
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 1);
});

test("a hello that disables then enables again still opens one source when the timer fires", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.events[0].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }, "7");
  ctx.messages.length = 0;
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.setBindings({});
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  assert.equal(ctx.messages.filter(message => message.type === "data:ready").at(-1).enabled, false);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.setBindings({ reviews: { subscriptions: ["events"] } });
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  assert.equal(ctx.messages.filter(message => message.type === "data:ready").at(-1).enabled, true);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.runNextTimer();
  assert.equal(ctx.events.length, 2);
  assert.match(ctx.events[1].url, /cursor=7/);
  assert.deepEqual(subscriptionsIn(ctx.events[1].url), [{ binding: "reviews", subscription: "events" }]);
  assert.deepEqual(ctx.pendingDelays(), []);
});

test("a data:hello that stays enabled leaves a pending retry timer alone", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.runNextTimer();
  assert.equal(ctx.events.length, 2);
});

// Issue #65: pause live-data streams while the viewer page is hidden.

// Case list (each is covered by a test below unless noted as impossible or
// already covered): hidden then visible within 30 s; hidden for longer;
// hidden while a retry is waiting; hidden while the capacity wait runs;
// visible before that wait ends; subscribe / unsubscribe / unsubscribe of
// the last while paused; data:hello while paused; persisted pagehide with
// and without a hidden event; pageshow while still hidden; several quick
// changes; a late event from the closed stream. A hide after close cannot
// happen through the wiring (close is terminal), so only close cancelling a
// pending pause timer is asserted. The browser events that call the broker are
// covered in browser-tests/tests/e2e/s23_live_data_pause.rs. Queries are not paused in the broker:
// pause closes only the EventSource, so query handling is untouched and is
// covered by the pre-existing query tests.

test("hidden then visible within thirty seconds leaves the stream untouched", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  ctx.runNextTimer();
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [2000]);
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [2000, 30000]);
  assert.equal(ctx.events.length, 2);
  ctx.show();
  assert.deepEqual(ctx.pendingDelays(), [2000], "the pause timer is cancelled, the retry is left alone");
  assert.equal(ctx.events.length, 2);
  assert.equal(ctx.events[1].closed, false);
  ctx.runNextTimer();
  assert.equal(ctx.events.length, 3);
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [4000], "the doubled delay survives a short hide");
});

test("hidden for thirty seconds pauses, keeps the cursor, and resumes with a reset delay", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.subscribe("two");
  ctx.current().emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }, "7");
  fatal(ctx);
  ctx.runNextTimer();
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [2000]);
  ctx.messages.length = 0;
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [2000, 30000]);
  ctx.runDelay(30000);
  assert.deepEqual(ctx.pendingDelays(), [], "the pause cancels the waiting retry");
  assert.equal(ctx.events.length, 3, "the pause opens no replacement stream");
  assert.deepEqual(ctx.messages.filter(message => message.event === "data:status").map(message => [message.requestId, message.data]), [
    ["one", { state: "paused" }], ["two", { state: "paused" }],
  ]);
  ctx.messages.length = 0;
  ctx.show();
  assert.equal(ctx.events.length, 4);
  assert.match(ctx.events[3].url, /cursor=7/, "the cursor is kept across the pause");
  assert.deepEqual(ctx.messages, [], "resume sends no extra status; connected follows from the server");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000], "resume restarts the retry delay at one second");
});

test("hidden while a retry is waiting pauses instead of opening the stream", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  fatal(ctx);
  assert.deepEqual(ctx.pendingDelays(), [1000]);
  ctx.hide();
  ctx.runDelay(30000);
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 1, "the cancelled retry opened no stream");
  assert.equal(ctx.messages.at(-1).data.state, "paused");
  ctx.show();
  assert.equal(ctx.events.length, 2);
});

test("hidden while the capacity wait runs pauses after both timers fire and resumes once", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.current().emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [30000, 30000], "the retry and the pause timer are distinct");
  ctx.runNextTimer();
  ctx.runNextTimer();
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 2, "the retry opened a stream before the pause fired");
  assert.equal(ctx.events[1].closed, true, "the pause closed it again");
  assert.equal(ctx.messages.at(-1).data.state, "paused");
  ctx.show();
  assert.equal(ctx.events.length, 3);
  assert.deepEqual(ctx.pendingDelays(), []);
});

test("visible before the capacity wait ends cancels only the pause timer", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.current().emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [30000, 30000]);
  ctx.show();
  assert.deepEqual(ctx.pendingDelays(), [30000], "the capacity retry survives");
  assert.equal(ctx.events.length, 1);
  ctx.runNextTimer();
  assert.equal(ctx.events.length, 2);
});

test("subscribe while paused is accepted, gets paused, and is included on resume", async () => {
  const ctx = reconnectClient({ reviews: { subscriptions: ["events"] }, metrics: { subscriptions: ["summary"] } });
  await reconnectHandshake(ctx);
  ctx.subscribe("one", "reviews", "events");
  ctx.hide();
  ctx.runDelay(30000);
  ctx.messages.length = 0;
  ctx.subscribe("two", "metrics", "summary");
  assert.deepEqual(ctx.messages, [{ type: "data:event", requestId: "two", binding: "metrics", subscription: "summary", event: "data:status", id: "", data: { state: "paused" } }]);
  assert.equal(ctx.events.length, 1, "nothing opens while paused");
  assert.deepEqual(ctx.pendingDelays(), []);
  ctx.show();
  assert.equal(ctx.events.length, 2);
  assert.deepEqual(subscriptionsIn(ctx.events[1].url), [
    { binding: "reviews", subscription: "events" }, { binding: "metrics", subscription: "summary" },
  ]);
  ctx.messages.length = 0;
  ctx.events[1].emit("artifact-data", { binding: "metrics", subscription: "summary", event: "dashboard-event", id: "3", data: {} }, "3");
  assert.deepEqual(ctx.messages.filter(message => message.type === "data:event").map(message => message.requestId), ["two"]);
});

test("unsubscribe while paused removes the subscription and resuming with none opens no stream", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.subscribe("two");
  ctx.hide();
  ctx.runDelay(30000);
  const pausedSources = ctx.events.length;
  ctx.unsubscribe("two");
  assert.equal(ctx.events.length, pausedSources);
  assert.deepEqual(ctx.pendingDelays(), []);
  ctx.unsubscribe("one");
  ctx.show();
  assert.equal(ctx.events.length, pausedSources, "no subscription is left to resume");
  assert.deepEqual(ctx.pendingDelays(), []);
});

test("unsubscribing one while paused resumes only the remaining subscription", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.subscribe("two");
  ctx.hide();
  ctx.runDelay(30000);
  const pausedSources = ctx.events.length;
  ctx.unsubscribe("one");
  ctx.show();
  assert.equal(ctx.events.length, pausedSources + 1);
  ctx.events.at(-1).emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "5", data: {} }, "5");
  assert.deepEqual(ctx.messages.filter(message => message.type === "data:event" && message.id === "5").map(message => message.requestId), ["two"]);
});

test("data:hello while paused still answers ready but opens no stream", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.hide();
  ctx.runDelay(30000);
  ctx.messages.length = 0;
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  assert.deepEqual(ctx.messages.filter(message => message.type === "data:ready"), [{ type: "data:ready", enabled: true, bindings: { reviews: { subscriptions: ["events"] } } }]);
  assert.equal(ctx.events.length, 1);
  assert.deepEqual(ctx.pendingDelays(), []);
  ctx.show();
  assert.equal(ctx.events.length, 2);
});

test("persisted pagehide pauses at once without the thirty second wait", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.events[0].emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "7", data: { n: 1 } }, "7");
  ctx.messages.length = 0;
  ctx.pause();
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events[0].closed, true);
  assert.deepEqual(ctx.messages, [{ type: "data:event", requestId: "one", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "paused" } }]);
  ctx.show();
  assert.equal(ctx.events.length, 2);
  assert.match(ctx.events[1].url, /cursor=7/);
});

test("persisted pagehide after a hidden event cancels the pause timer and pauses once", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.messages.length = 0;
  ctx.pause();
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.messages.filter(message => message.data && message.data.state === "paused").length, 1);
  ctx.pause();
  assert.equal(ctx.messages.filter(message => message.data && message.data.state === "paused").length, 1, "a second immediate pause does not repeat the status");
});

test("several quick hide and show changes keep at most one timer and one stream", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [30000], "a duplicate hide adds no second timer");
  ctx.show();
  assert.deepEqual(ctx.pendingDelays(), []);
  ctx.hide();
  ctx.show();
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.runDelay(30000);
  assert.equal(ctx.events.length, 1, "the first hide never paused");
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [], "a hide while paused adds no timer");
  ctx.show();
  ctx.show();
  assert.equal(ctx.events.length, 2, "a duplicate show opens no second stream");
  assert.equal(ctx.messages.filter(message => message.data && message.data.state === "paused").length, 1);
});

test("late events from the paused stream are ignored", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.hide();
  ctx.runDelay(30000);
  ctx.messages.length = 0;
  const closed = ctx.events[0];
  closed.emit("artifact-data", { binding: "reviews", subscription: "events", event: "dashboard-event", id: "9", data: {} }, "9");
  closed.emit("data:status", { state: "connected" });
  closed.readyState = 2;
  closed.fireError();
  assert.deepEqual(ctx.messages, []);
  assert.deepEqual(ctx.pendingDelays(), []);
  assert.equal(ctx.events.length, 1);
});

test("close cancels a pending pause timer", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.hide();
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.broker.close();
  assert.deepEqual(ctx.pendingDelays(), []);
});

test("persisted pagehide keeps client subscriptions and rejects running and waiting queries", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  let outcome;
  const result = h.window.artifact.data.query("reviews", "status", {});
  result.then(() => { outcome = "resolved"; }, error => { outcome = error; });
  await flush();
  const queryId = h.messages.filter(message => message.type === "data:query").at(-1).requestId;
  h.fire("pagehide", { persisted: true });
  await flush();
  assert.ok(outcome instanceof Error && outcome.name === "AbortError", "a running query is aborted on persisted pagehide");
  assert.ok(h.messages.some(message => message.type === "data:cancel" && message.requestId === queryId), "the running query is cancelled with the shell");
  assert.equal(h.messages.filter(message => message.type === "data:unsubscribe").length, 0, "the subscription is kept, not unsubscribed");
  h.fire("pageshow", { persisted: true });
  h.receive({ type: "data:event", requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} }]);
});

test("persisted pagehide while connecting keeps the subscription and restarts hello on pageshow", async () => {
  const h = harness();
  const { statuses } = collectStatuses(h);
  h.window.artifact.data.subscribe("reviews", "events", () => {});
  let outcome;
  const result = h.window.artifact.data.query("reviews", "status", {});
  result.then(() => { outcome = "resolved"; }, error => { outcome = error; });
  fireTimers(h, 100);
  const hellosBeforeHide = helloCount(h);
  h.fire("pagehide", { persisted: true });
  await flush();
  assert.ok(outcome instanceof Error && outcome.name === "AbortError", "a waiting query is aborted on persisted pagehide");
  fireTimers(h, 100);
  assert.equal(helloCount(h), hellosBeforeHide, "the hello loop stops while hidden");
  h.fire("pageshow", { persisted: true });
  assert.equal(helloCount(h), hellosBeforeHide + 1, "the hello loop runs again on restore");
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await flush();
  assert.equal(h.messages.filter(message => message.type === "data:subscribe").length, 1, "the kept subscription starts on ready");
  assert.deepEqual(statuses, [
    { state: "connecting", enabled: false, bindings: {} },
    { state: "enabled", enabled: true, bindings: {} },
  ]);
});

test("explicit stop between persisted pagehide and pageshow is final", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const first = [], second = [];
  const stopFirst = h.window.artifact.data.subscribe("reviews", "events", value => first.push(value));
  h.window.artifact.data.subscribe("reviews", "events", value => second.push(value));
  await flush();
  const requests = h.messages.filter(message => message.type === "data:subscribe");
  h.fire("pagehide", { persisted: true });
  stopFirst();
  assert.deepEqual(h.messages.filter(message => message.type === "data:unsubscribe").map(message => message.requestId), [requests[0].requestId]);
  const postedBeforeShow = h.messages.length;
  h.fire("pageshow", { persisted: true });
  await flush();
  assert.equal(h.messages.length, postedBeforeShow, "pageshow re-posts nothing; the stopped subscription stays stopped");
  h.receive({ type: "data:event", requestId: requests[0].requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "1", data: {} });
  h.receive({ type: "data:event", requestId: requests[1].requestId, binding: "reviews", subscription: "events", event: "dashboard-event", id: "2", data: {} });
  assert.deepEqual(first, []);
  assert.deepEqual(second.map(value => value.id), ["2"]);
});

// ADR-0029: a shell that shows older HTML than its bindings belong to is stale until a reload.

function staleFetch(bindings) {
  return (url) => url.split("?")[0].endsWith("/data")
    ? Promise.resolve({ ok: true, json: async () => ({ bindings }) })
    : Promise.resolve({ ok: false, json: async () => ({ error: "stale_revision" }) });
}
const staleBindings = { reviews: { operations: ["status"], subscriptions: ["events"] } };

test("the shell sends its revision with the manifest, event stream, and query requests", async () => {
  const ctx = brokerClient({ reviews: { operations: ["status"], subscriptions: ["events"] } });
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  assert.equal(ctx.calls[0].url, "/artifact/data?revision=3");
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:subscribe", requestId: "one", binding: "reviews", subscription: "events" } });
  assert.match(ctx.events[0].url, /^\/artifact\/data\/events\?subscriptions=/);
  assert.match(ctx.events[0].url, /&revision=3$/);
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:query", requestId: "q1", binding: "reviews", operation: "status", params: {} } });
  await flush();
  assert.equal(ctx.calls.at(-1).url, "/artifact/data/query");
  assert.deepEqual(JSON.parse(ctx.calls.at(-1).init.body), { binding: "reviews", operation: "status", params: {}, revision: 3 });
});

test("a stale status from the event stream closes it, reports once, and never reopens", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.subscribe("two");
  const opened = ctx.events.length;
  ctx.messages.length = 0;
  ctx.current().emit("data:status", { state: "unavailable", reason: "stale_revision" });
  assert.deepEqual(ctx.messages, [
    { type: "data:event", requestId: "one", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "stale_revision" } },
    { type: "data:event", requestId: "two", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "stale_revision" } },
  ], "one stale envelope per subscription, and no retry is scheduled");
  assert.equal(ctx.current().closed, true);
  assert.deepEqual(ctx.pendingDelays(), []);
  ctx.show();
  ctx.hide();
  assert.equal(ctx.events.length, opened, "hidden and shown again opens no stream in a stale shell");
});

test("a stale query answer during the capacity wait cancels the wait and the stream", async () => {
  const ctx = reconnectClient(staleBindings);
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.current().emit("data:status", { state: "unavailable", reason: "capacity_exceeded" });
  assert.deepEqual(ctx.pendingDelays(), [30000]);
  ctx.setFetch(staleFetch(staleBindings));
  ctx.messages.length = 0;
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:query", requestId: "q1", binding: "reviews", operation: "status", params: {} } });
  await flush();
  assert.deepEqual(ctx.messages, [
    { type: "data:error", requestId: "q1", reason: "stale_revision" },
    { type: "data:event", requestId: "one", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "stale_revision" } },
  ]);
  assert.deepEqual(ctx.pendingDelays(), [], "the capacity wait is cancelled");
  assert.equal(ctx.events.length, 1, "no stream is opened while stale");
});

test("a stale query answer while hidden does not resume the stream on show", async () => {
  const ctx = reconnectClient(staleBindings);
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.hide();
  ctx.runDelay(30000);
  ctx.setFetch(staleFetch(staleBindings));
  ctx.messages.length = 0;
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:query", requestId: "q1", binding: "reviews", operation: "status", params: {} } });
  await flush();
  assert.deepEqual(ctx.messages.filter(m => m.type === "data:error"), [{ type: "data:error", requestId: "q1", reason: "stale_revision" }]);
  assert.deepEqual(ctx.messages.filter(m => m.type === "data:event").map(m => m.data), [{ state: "unavailable", reason: "stale_revision" }]);
  ctx.show();
  assert.equal(ctx.events.length, 1, "showing a stale shell opens no stream");
});

test("a stale answer while another query waits leaves the waiting query to its own answer", async () => {
  const ctx = reconnectClient();
  const deferred = [];
  ctx.setFetch((url) => {
    if (url.split("?")[0].endsWith("/data")) return Promise.resolve({ ok: true, json: async () => ({ bindings: { reviews: { operations: ["status"], subscriptions: ["events"] } } }) });
    return new Promise(resolve => deferred.push(resolve));
  });
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:query", requestId: "first", binding: "reviews", operation: "status", params: {} } });
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:query", requestId: "second", binding: "reviews", operation: "status", params: {} } });
  await flush();
  assert.equal(deferred.length, 2);
  ctx.messages.length = 0;
  deferred[0]({ ok: false, json: async () => ({ error: "stale_revision" }) });
  await flush();
  assert.deepEqual(ctx.messages.filter(m => m.requestId === "first"), [{ type: "data:error", requestId: "first", reason: "stale_revision" }]);
  assert.equal(ctx.events[0].closed, true, "the first stale answer closes the stream");
  deferred[1]({ ok: true, json: async () => ({ data: { ok: true } }) });
  await flush();
  assert.deepEqual(ctx.messages.filter(m => m.requestId === "second"), [{ type: "data:result", requestId: "second", data: { ok: true } }], "the waiting query still gets its own answer");
});

test("two waiting queries that are both stale report it once to each subscription", async () => {
  const ctx = reconnectClient(staleBindings);
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.setFetch(staleFetch(staleBindings));
  ctx.messages.length = 0;
  for (const requestId of ["q1", "q2"]) ctx.broker.handle({ source: ctx.frame, data: { type: "data:query", requestId, binding: "reviews", operation: "status", params: {} } });
  await flush();
  assert.deepEqual(ctx.messages.filter(m => m.type === "data:error").map(m => m.requestId), ["q1", "q2"]);
  assert.equal(ctx.messages.filter(m => m.type === "data:event").length, 1);
});

test("a stale shell is not paused by the back/forward cache", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.current().emit("data:status", { state: "unavailable", reason: "stale_revision" });
  ctx.messages.length = 0;
  ctx.broker.pause();
  ctx.show();
  assert.deepEqual(ctx.messages, [], "the reason stays the last status");
  assert.equal(ctx.events.length, 1);
});

test("a stale first hello reports disabled, and a later hello stays disabled without fetching", async () => {
  const ctx = reconnectClient();
  let fetches = 0;
  ctx.setFetch((url) => { fetches += 1; return url.split("?")[0].endsWith("/data")
    ? Promise.resolve({ ok: false, json: async () => ({ error: "stale_revision" }) })
    : Promise.reject(new Error("unexpected fetch")); });
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  assert.deepEqual(ctx.messages, [{ type: "data:ready", enabled: false, bindings: {} }]);
  assert.equal(fetches, 1);
  ctx.messages.length = 0;
  ctx.broker.handle({ source: ctx.frame, data: { type: "data:hello" } });
  await flush();
  assert.deepEqual(ctx.messages, [{ type: "data:ready", enabled: false, bindings: {} }]);
  assert.equal(fetches, 1, "the frame reloading in a stale shell does not fetch again");
});

test("a new subscription in a stale shell gets the stale envelope, stays registered, and can unsubscribe", async () => {
  const ctx = reconnectClient();
  await reconnectHandshake(ctx);
  ctx.subscribe("one");
  ctx.current().emit("data:status", { state: "unavailable", reason: "stale_revision" });
  ctx.messages.length = 0;
  ctx.subscribe("two");
  assert.deepEqual(ctx.messages, [{ type: "data:event", requestId: "two", binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "stale_revision" } }]);
  assert.equal(ctx.events.length, 1, "the new subscription opens no stream");
  ctx.unsubscribe("two");
  assert.equal(ctx.events.length, 1);
  assert.deepEqual(ctx.pendingDelays(), []);
});

test("the client forwards stale_revision for a failed subscription and keeps it unavailable", async () => {
  const h = harness();
  h.receive({ type: "data:ready", enabled: true, bindings: {} });
  await h.window.artifact.data.ready;
  const received = [];
  h.window.artifact.data.subscribe("reviews", "events", value => received.push(value));
  await flush();
  const requestId = h.messages.filter(message => message.type === "data:subscribe").at(-1).requestId;
  h.receive({ type: "data:error", requestId, reason: "stale_revision" });
  assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ binding: "reviews", subscription: "events", event: "data:status", id: "", data: { state: "unavailable", reason: "stale_revision" } }]);
});
