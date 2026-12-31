import { test, assert, readText, runInNewContext } from "./harness.js";

const source = await readText("assets/actions.js");
const settle = async () => { for (let i = 0; i < 60; i++) await Promise.resolve(); };
const plain = value => JSON.parse(JSON.stringify(value));

function okJson(body) {
  return { ok: true, status: 200, json: async () => body };
}
function httpError(status) {
  return { ok: false, status, json: async () => ({}) };
}
function deferred() {
  let resolve, reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

function harness({
  dataset = {},
  search = "",
  hasConfig = true,
  hasFrame = true,
  listHandler = () => okJson({ enabled: true, actions: ["check-live-signals", "analyze-differences"] }),
  actionHandler = (url, _init, attempt) => okJson({
    id: "run-" + attempt,
    action: decodeURIComponent(url.slice("/artifact-1/actions/".length)),
  }),
} = {}) {
  const calls = [], messages = [], listeners = new Map();
  let listAttempts = 0, actionAttempts = 0;
  const config = hasConfig ? {
    dataset: {
      artifactId: JSON.stringify("artifact-1"),
      stateEnabled: "1",
      isBundle: "0",
      ...dataset,
    },
  } : null;
  const frameWindow = { postMessage(message) { messages.push(plain(message)); } };
  const frame = hasFrame ? { contentWindow: frameWindow } : null;
  const window = { addEventListener(type, fn) { listeners.set(type, fn); } };
  const document = { getElementById(id) { return id === "shell-config" ? config : id === "vframe" ? frame : null; } };
  const fetchMock = (url, init = {}) => {
    const isList = url === "/artifact-1/actions";
    const attempt = isList ? ++listAttempts : ++actionAttempts;
    calls.push({
      url,
      method: init.method || "GET",
      headers: init.headers || {},
      body: init.body,
      hasSignal: Boolean(init.signal),
    });
    try {
      return Promise.resolve().then(() => isList ? listHandler(url, init, attempt) : actionHandler(url, init, attempt));
    } catch (error) {
      return Promise.reject(error);
    }
  };
  runInNewContext(source, {
    document, location: { search }, window, fetch: fetchMock,
    AbortController, URLSearchParams,
    setTimeout: (...args) => setTimeout(...args),
    clearTimeout: (...args) => clearTimeout(...args),
  });
  return {
    calls, messages,
    send(data, from = frameWindow) {
      const fn = listeners.get("message");
      if (fn) fn({ source: from, data });
    },
    listAttempts: () => listAttempts,
    actionAttempts: () => actionAttempts,
  };
}

test("hello reports enabled and grants from a successful list", async () => {
  const h = harness();
  h.send({ type: "action:hello" });
  await settle();
  assert.deepEqual(h.messages, [
    { type: "action:ready", enabled: true, actions: ["check-live-signals", "analyze-differences"] },
  ]);
  assert.equal(h.listAttempts(), 1);
});

test("a failed list request is not cached: the second hello retries and reports enabled", async () => {
  const h = harness({
    listHandler: (_url, _init, attempt) => attempt === 1
      ? httpError(429)
      : okJson({ enabled: true, actions: ["check-live-signals"] }),
  });
  h.send({ type: "action:hello" });
  await settle();
  assert.deepEqual(h.messages.at(-1), { type: "action:ready", enabled: false, actions: [] });
  assert.equal(h.listAttempts(), 1);
  h.send({ type: "action:hello" });
  await settle();
  assert.deepEqual(h.messages.at(-1), { type: "action:ready", enabled: true, actions: ["check-live-signals"] });
  assert.equal(h.listAttempts(), 2);
});

test("list failures of every kind are not cached: the next hello retries", async () => {
  const failures = [
    () => httpError(429),
    () => httpError(500),
    () => { throw new Error("offline"); },
    () => ({ ok: true, status: 200, json: async () => { throw new Error("bad json"); } }),
  ];
  for (const fail of failures) {
    const h = harness({
      listHandler: (_url, _init, attempt) => attempt === 1 ? fail() : okJson({ enabled: true, actions: ["check-live-signals"] }),
    });
    h.send({ type: "action:hello" });
    await settle();
    assert.deepEqual(h.messages.at(-1), { type: "action:ready", enabled: false, actions: [] });
    h.send({ type: "action:hello" });
    await settle();
    assert.deepEqual(h.messages.at(-1), { type: "action:ready", enabled: true, actions: ["check-live-signals"] });
    assert.equal(h.listAttempts(), 2);
  }
});

test("action:start as the second message retries a failed list and starts the action", async () => {
  const h = harness({
    listHandler: (_url, _init, attempt) => attempt === 1
      ? httpError(429)
      : okJson({ enabled: true, actions: ["check-live-signals"] }),
  });
  h.send({ type: "action:hello" });
  await settle();
  assert.deepEqual(h.messages.at(-1), { type: "action:ready", enabled: false, actions: [] });
  h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" });
  await settle();
  assert.deepEqual(h.messages.at(-1), {
    type: "action:result", requestId: "r1", run: { id: "run-1", action: "check-live-signals" },
  });
  assert.equal(h.listAttempts(), 2);
  assert.equal(h.actionAttempts(), 1);
  const call = h.calls.at(-1);
  assert.equal(call.url, "/artifact-1/actions/check-live-signals");
  assert.equal(call.method, "POST");
  assert.equal(call.headers["Content-Type"], "application/json");
  assert.equal(call.headers["x-artifact-mutation"], "1");
  assert.equal(Object.keys(call.headers).length, 2);
  assert.deepEqual(JSON.parse(call.body), { request_id: "r1" });
  assert.equal(call.hasSignal, true);
});

test("action:start as the first message errors on a failed list, then a second start retries and starts", async () => {
  const h = harness({
    listHandler: (_url, _init, attempt) => attempt === 1
      ? httpError(429)
      : okJson({ enabled: true, actions: ["check-live-signals"] }),
  });
  h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" });
  await settle();
  assert.deepEqual(h.messages, [{ type: "action:error", requestId: "r1", reason: "action_unavailable" }]);
  assert.equal(h.actionAttempts(), 0);
  h.send({ type: "action:start", requestId: "r2", action: "check-live-signals" });
  await settle();
  assert.equal(h.messages.at(-1).type, "action:result");
  assert.equal(h.messages.at(-1).requestId, "r2");
  assert.equal(h.listAttempts(), 2);
  assert.equal(h.actionAttempts(), 1);
});

test("action:status as the second message retries a failed list and reads the action", async () => {
  const h = harness({
    listHandler: (_url, _init, attempt) => attempt === 1
      ? httpError(429)
      : okJson({ enabled: true, actions: ["check-live-signals"] }),
  });
  h.send({ type: "action:hello" });
  await settle();
  h.send({ type: "action:status", requestId: "s1", action: "check-live-signals" });
  await settle();
  assert.deepEqual(h.messages.at(-1), {
    type: "action:result", requestId: "s1", run: { id: "run-1", action: "check-live-signals" },
  });
  assert.equal(h.listAttempts(), 2);
  const call = h.calls.at(-1);
  assert.equal(call.method, "GET");
  assert.deepEqual(call.headers, {});
  assert.equal(call.body, undefined);
  assert.equal(call.hasSignal, true);
});

test("a failed retry is not cached either: fail, fail, then succeed", async () => {
  const h = harness({
    listHandler: (_url, _init, attempt) => attempt < 3
      ? httpError(429)
      : okJson({ enabled: true, actions: ["check-live-signals"] }),
  });
  for (let i = 0; i < 3; i++) {
    h.send({ type: "action:hello" });
    await settle();
  }
  assert.deepEqual(h.messages, [
    { type: "action:ready", enabled: false, actions: [] },
    { type: "action:ready", enabled: false, actions: [] },
    { type: "action:ready", enabled: true, actions: ["check-live-signals"] },
  ]);
  assert.equal(h.listAttempts(), 3);
});

test("a successful disabled answer is cached and concurrent hellos share one request", async () => {
  const h = harness({ listHandler: () => okJson({ enabled: false, actions: [] }) });
  h.send({ type: "action:hello" });
  h.send({ type: "action:hello" });
  h.send({ type: "action:hello" });
  await settle();
  assert.equal(h.listAttempts(), 1);
  assert.deepEqual(h.messages, [
    { type: "action:ready", enabled: false, actions: [] },
    { type: "action:ready", enabled: false, actions: [] },
    { type: "action:ready", enabled: false, actions: [] },
  ]);
  h.send({ type: "action:hello" });
  await settle();
  assert.equal(h.listAttempts(), 1);
});

test("concurrent hello, start and status share one successful list request", async () => {
  const gate = deferred();
  const h = harness({
    listHandler: () => gate.promise.then(() => okJson({ enabled: true, actions: ["check-live-signals", "analyze-differences"] })),
  });
  h.send({ type: "action:hello" });
  h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" });
  h.send({ type: "action:status", requestId: "s1", action: "analyze-differences" });
  assert.equal(h.listAttempts(), 1);
  gate.resolve();
  await settle();
  assert.equal(h.listAttempts(), 1);
  assert.equal(h.actionAttempts(), 2);
  assert.deepEqual(h.messages, [
    { type: "action:ready", enabled: true, actions: ["check-live-signals", "analyze-differences"] },
    { type: "action:result", requestId: "r1", run: { id: "run-1", action: "check-live-signals" } },
    { type: "action:result", requestId: "s1", run: { id: "run-2", action: "analyze-differences" } },
  ]);
});

test("concurrent messages after a failed load share one retry", async () => {
  const gate = deferred();
  const h = harness({
    listHandler: (_url, _init, attempt) => attempt === 1
      ? httpError(429)
      : gate.promise.then(() => okJson({ enabled: true, actions: ["check-live-signals"] })),
  });
  h.send({ type: "action:hello" });
  await settle();
  assert.deepEqual(h.messages.at(-1), { type: "action:ready", enabled: false, actions: [] });
  h.send({ type: "action:hello" });
  h.send({ type: "action:hello" });
  h.send({ type: "action:hello" });
  assert.equal(h.listAttempts(), 2);
  gate.resolve();
  await settle();
  assert.equal(h.listAttempts(), 2);
  assert.deepEqual(h.messages.slice(1), [
    { type: "action:ready", enabled: true, actions: ["check-live-signals"] },
    { type: "action:ready", enabled: true, actions: ["check-live-signals"] },
    { type: "action:ready", enabled: true, actions: ["check-live-signals"] },
  ]);
});

for (const order of [["hello", "start"], ["start", "hello"]]) {
  test(`a retry in flight is shared: ${order.join(", then ")}`, async () => {
    const gate = deferred();
    const h = harness({
      listHandler: (_url, _init, attempt) => attempt === 1
        ? httpError(429)
        : gate.promise.then(() => okJson({ enabled: true, actions: ["check-live-signals"] })),
    });
    const messages = {
      hello: { type: "action:hello" },
      start: { type: "action:start", requestId: "r1", action: "check-live-signals" },
    };
    h.send(messages.hello);
    await settle();
    for (const name of order) h.send(messages[name]);
    assert.equal(h.listAttempts(), 2);
    gate.resolve();
    await settle();
    assert.equal(h.actionAttempts(), 1);
    // The hello answers as soon as the list resolves; the start still waits on its action fetch.
    assert.deepEqual(h.messages.slice(1), [
      { type: "action:ready", enabled: true, actions: ["check-live-signals"] },
      { type: "action:result", requestId: "r1", run: { id: "run-1", action: "check-live-signals" } },
    ]);
  });
}

test("a start waiting on the list errors without an action request when the list resolves disabled", async () => {
  const gate = deferred();
  const h = harness({ listHandler: () => gate.promise.then(() => okJson({ enabled: false, actions: [] })) });
  h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" });
  gate.resolve();
  await settle();
  assert.deepEqual(h.messages, [{ type: "action:error", requestId: "r1", reason: "action_unavailable" }]);
  assert.equal(h.actionAttempts(), 0);
});

test("a successful enabled answer is cached for later hellos and starts", async () => {
  const h = harness();
  h.send({ type: "action:hello" });
  await settle();
  h.send({ type: "action:hello" });
  h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" });
  await settle();
  assert.equal(h.listAttempts(), 1);
  assert.equal(h.messages.length, 3);
  assert.deepEqual(h.messages.at(-1), {
    type: "action:result", requestId: "r1", run: { id: "run-1", action: "check-live-signals" },
  });
});

test("a failed action request does not clear the cached list or disable later actions", async () => {
  const h = harness({
    actionHandler: (_url, _init, attempt) => attempt === 1
      ? httpError(500)
      : okJson({ id: "run-" + attempt, action: "check-live-signals" }),
  });
  h.send({ type: "action:hello" });
  await settle();
  h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" });
  await settle();
  assert.deepEqual(h.messages.at(-1), { type: "action:error", requestId: "r1", reason: "action_unavailable" });
  h.send({ type: "action:hello" });
  await settle();
  assert.deepEqual(h.messages.at(-1), {
    type: "action:ready", enabled: true, actions: ["check-live-signals", "analyze-differences"],
  });
  h.send({ type: "action:start", requestId: "r2", action: "check-live-signals" });
  await settle();
  assert.equal(h.messages.at(-1).type, "action:result");
  assert.equal(h.listAttempts(), 1);
  assert.equal(h.actionAttempts(), 2);
});

test("start and status for an ungranted action error without an action request", async () => {
  const h = harness({ listHandler: () => okJson({ enabled: true, actions: ["check-live-signals"] }) });
  h.send({ type: "action:start", requestId: "r1", action: "analyze-differences" });
  h.send({ type: "action:status", requestId: "s1", action: "analyze-differences" });
  await settle();
  assert.deepEqual(h.messages, [
    { type: "action:error", requestId: "r1", reason: "action_unavailable" },
    { type: "action:error", requestId: "s1", reason: "action_unavailable" },
  ]);
  assert.equal(h.actionAttempts(), 0);
  assert.equal(h.listAttempts(), 1);
});

test("invalid request ids and messages from other sources make no action request", async () => {
  const h = harness();
  h.send({ type: "action:hello" });
  await settle();
  for (const requestId of ["", "bad id!", 123, "x".repeat(65)]) {
    h.send({ type: "action:start", requestId, action: "check-live-signals" });
  }
  h.send({ type: "action:hello" }, {});
  h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" }, {});
  await settle();
  assert.equal(h.messages.length, 1);
  assert.equal(h.actionAttempts(), 0);
  assert.equal(h.listAttempts(), 1);
});

test("concurrent starts are capped at four in flight while the list is in flight", async () => {
  const listGate = deferred(), actionGate = deferred();
  const h = harness({
    listHandler: () => listGate.promise.then(() => okJson({ enabled: true, actions: ["check-live-signals"] })),
    actionHandler: (url, _init, attempt) => actionGate.promise.then(() => okJson({
      id: "run-" + attempt, action: decodeURIComponent(url.slice("/artifact-1/actions/".length)),
    })),
  });
  for (let i = 1; i <= 5; i++) {
    h.send({ type: "action:start", requestId: "r" + i, action: "check-live-signals" });
  }
  assert.equal(h.listAttempts(), 1);
  listGate.resolve();
  await settle();
  assert.equal(h.actionAttempts(), 4);
  assert.deepEqual(h.messages, [{ type: "action:error", requestId: "r5", reason: "action_unavailable" }]);
  actionGate.resolve();
  await settle();
  assert.equal(h.messages.filter(m => m.type === "action:result").length, 4);
  assert.equal(h.listAttempts(), 1);
});

test("a successful list with non-boolean enabled and non-array actions caches as disabled", async () => {
  const h = harness({ listHandler: () => okJson({ enabled: "yes", actions: "check-live-signals" }) });
  h.send({ type: "action:hello" });
  await settle();
  h.send({ type: "action:hello" });
  await settle();
  assert.deepEqual(h.messages, [
    { type: "action:ready", enabled: false, actions: [] },
    { type: "action:ready", enabled: false, actions: [] },
  ]);
  assert.equal(h.listAttempts(), 1);
});

test("pages where actions do not apply make no request", async () => {
  const variants = [
    { dataset: { stateEnabled: "0" } },
    { dataset: { isBundle: "1" } },
    { search: "?v=2" },
    { search: "?revision=3" },
  ];
  for (const variant of variants) {
    const h = harness(variant);
    h.send({ type: "action:hello" });
    h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" });
    h.send({ type: "action:status", requestId: "s1", action: "check-live-signals" });
    await settle();
    assert.deepEqual(h.calls, [], JSON.stringify(variant));
    assert.deepEqual(h.messages, [
      { type: "action:ready", enabled: false, actions: [] },
      { type: "action:error", requestId: "r1", reason: "action_unavailable" },
      { type: "action:error", requestId: "s1", reason: "action_unavailable" },
    ], JSON.stringify(variant));
  }
});

test("missing shell-config or vframe makes no request and registers no handler", async () => {
  for (const variant of [{ hasConfig: false }, { hasFrame: false }]) {
    const h = harness(variant);
    h.send({ type: "action:hello" });
    h.send({ type: "action:start", requestId: "r1", action: "check-live-signals" });
    await settle();
    assert.deepEqual(h.calls, [], JSON.stringify(variant));
    assert.deepEqual(h.messages, [], JSON.stringify(variant));
  }
});
