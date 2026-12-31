import { test, assert, readText, runInNewContext } from "./harness.js";

const speechSource = await readText("assets/shell/08-speech-broker.js");
const settle = async () => { for (let i = 0; i < 40; i++) await Promise.resolve(); };
const plain = value => JSON.parse(JSON.stringify(value));
const AUDIO_BYTES = [1, 2, 3];
const VOICES = [{ id: "pocket_alba" }, { id: "pocket_marius" }];
const OTHER_VOICES = [{ id: "pocket_vera" }];

function audioBuffer() {
  const buffer = new ArrayBuffer(AUDIO_BYTES.length);
  new Uint8Array(buffer).set(AUDIO_BYTES);
  return buffer;
}

function voicesResponse(status, body) {
  return { status, ok: status >= 200 && status < 300, json: async () => body };
}

const okVoices = (voices, { enabled, maxChars = 1500 } = {}) =>
  () => Promise.resolve(voicesResponse(200, { enabled: enabled ?? voices.length > 0, voices, maxChars }));
const failStatus = status => () => Promise.resolve(voicesResponse(status, { error: "busy" }));
const failNetwork = () => () => Promise.reject(new Error("network"));
const failJson = () => () => Promise.resolve({ status: 200, ok: true, json: async () => { throw new Error("bad json"); } });
const malformedVoices = () => () => Promise.resolve(voicesResponse(200, { enabled: true, maxChars: 1500 }));

function pendingVoices() {
  let release, fail;
  const promise = new Promise((resolve, reject) => { release = resolve; fail = reject; });
  return {
    handler: () => promise,
    succeed: (voices, options) => release(voicesResponse(200, { enabled: options?.enabled ?? voices.length > 0, voices, maxChars: options?.maxChars ?? 1500 })),
    failStatus: status => release(voicesResponse(status, { error: "busy" })),
    failNetwork: () => fail(new Error("network")),
  };
}

function pendingSpeech() {
  let resolve, reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return {
    handler: (_url, init) => {
      const signal = init && init.signal;
      if (signal) {
        if (signal.aborted) reject(Object.assign(new Error("aborted"), { name: "AbortError" }));
        else signal.addEventListener("abort", () => reject(Object.assign(new Error("aborted"), { name: "AbortError" })), { once: true });
      }
      return promise;
    },
    release: () => resolve({ status: 200, ok: true, arrayBuffer: async () => audioBuffer() }),
    fail: error => reject(error),
  };
}

const audioSpeech = () => () => Promise.resolve({ status: 200, ok: true, arrayBuffer: async () => audioBuffer() });

function loadBroker({ voiceHandlers = [], speechHandlers = [] } = {}) {
  const calls = [], messages = [], audioMessages = [], loadListeners = [];
  const frame = {
    addEventListener: (type, listener) => { if (type === "load") loadListeners.push(listener); },
    contentWindow: {
      postMessage: message => audioMessages.push({ type: message.type, requestId: message.requestId, mime: message.mime, audio: Array.from(new Uint8Array(message.audio)) }),
    },
  };
  const fetch = (url, init = {}) => {
    calls.push({ url, method: init.method || "GET", body: init.body, headers: init.headers });
    const handlers = url.endsWith("/speech/voices") ? voiceHandlers : url.endsWith("/speech") ? speechHandlers : null;
    const handler = handlers && handlers.shift();
    if (!handler) return Promise.reject(new Error(`unexpected fetch ${init.method || "GET"} ${url}`));
    return handler(url, init);
  };
  const api = runInNewContext(speechSource + `
    ({ hello: ttsHello, request: ttsRequest, cancel: ttsCancel, reset: ttsReset,
       setCapturePaused: function (value) { ttsCapturePaused = value === true; },
       voices: function () { return ttsVoices; },
       requested: function () { return ttsRequested; } })`, { artifactId: "artifact-1", fetch, frame, postToFrame: (type, extra) => messages.push(plain(Object.assign({ type }, extra))), AbortController });
  return { api, calls, messages, audioMessages, load: () => loadListeners.slice().forEach(listener => listener()) };
}

const readyMessages = h => h.messages.filter(m => m.type === "tts:ready");
const errorMessages = h => h.messages.filter(m => m.type === "tts:error");

test("hello reports voices and a request for a listed voice returns audio", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES, { maxChars: 900 })], speechHandlers: [audioSpeech()] });
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 900 }]);
  assert.deepEqual(h.calls.map(c => `${c.method} ${c.url}`), ["GET /artifact-1/speech/voices"]);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.deepEqual(plain(h.calls.at(-1)), { url: "/artifact-1/speech", method: "POST", body: JSON.stringify({ text: "Hello", voice: "pocket_alba" }), headers: { "content-type": "application/json" } });
  assert.deepEqual(h.audioMessages, [{ type: "tts:audio", requestId: "r1", mime: "audio/wav", audio: AUDIO_BYTES }]);
  assert.deepEqual(errorMessages(h), []);
});

test("a request before any hello is rejected as bad_voice", async () => {
  const h = loadBroker();
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.deepEqual(errorMessages(h), [{ type: "tts:error", requestId: "r1", error: "bad_voice" }]);
  assert.deepEqual(h.calls, []);
});

test("a second hello answered 429 keeps the working list and requests still return audio", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), failStatus(429)], speechHandlers: [audioSpeech()] });
  h.api.hello();
  await settle();
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 }]);
  assert.deepEqual(plain(h.api.voices()), VOICES);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_marius" });
  await settle();
  assert.deepEqual(h.audioMessages, [{ type: "tts:audio", requestId: "r1", mime: "audio/wav", audio: AUDIO_BYTES }]);
  assert.deepEqual(errorMessages(h), []);
});

test("a second hello whose fetch rejects keeps the working list", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), failNetwork()], speechHandlers: [audioSpeech()] });
  h.api.hello();
  await settle();
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 }]);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
  assert.deepEqual(errorMessages(h), []);
});

test("an older hello failing after a newer one succeeds does not disable speech", async () => {
  const older = pendingVoices(), newer = pendingVoices();
  const h = loadBroker({ voiceHandlers: [older.handler, newer.handler], speechHandlers: [audioSpeech()] });
  h.api.hello();
  h.api.hello();
  newer.succeed(VOICES);
  await settle();
  older.failStatus(429);
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 }]);
  assert.deepEqual(plain(h.api.voices()), VOICES);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
});

test("an older hello rejecting after a newer one succeeds does not disable speech", async () => {
  const older = pendingVoices(), newer = pendingVoices();
  const h = loadBroker({ voiceHandlers: [older.handler, newer.handler], speechHandlers: [audioSpeech()] });
  h.api.hello();
  h.api.hello();
  newer.succeed(VOICES);
  await settle();
  older.failNetwork();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 }]);
  assert.deepEqual(plain(h.api.voices()), VOICES);
});

test("an older hello succeeding after a newer one succeeds does not replace the newer list", async () => {
  const older = pendingVoices(), newer = pendingVoices();
  const h = loadBroker({ voiceHandlers: [older.handler, newer.handler], speechHandlers: [audioSpeech()] });
  h.api.hello();
  h.api.hello();
  newer.succeed(OTHER_VOICES, { maxChars: 800 });
  await settle();
  older.succeed(VOICES);
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: OTHER_VOICES, maxChars: 800 }]);
  assert.deepEqual(plain(h.api.voices()), OTHER_VOICES);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  h.api.request({ requestId: "r2", text: "Hello", voice: "pocket_vera" });
  await settle();
  assert.deepEqual(errorMessages(h), [{ type: "tts:error", requestId: "r1", error: "bad_voice" }]);
  assert.equal(h.audioMessages.length, 1);
  assert.equal(h.audioMessages[0].requestId, "r2");
});

test("an older hello succeeding after a newer one failed does not replace the newer answer", async () => {
  const older = pendingVoices(), newer = pendingVoices();
  const h = loadBroker({ voiceHandlers: [older.handler, newer.handler, okVoices(VOICES)] });
  h.api.hello();
  h.api.hello();
  newer.failStatus(429);
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: false, voices: [], maxChars: 1500 }]);
  older.succeed(VOICES);
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: false, voices: [], maxChars: 1500 }]);
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 });
});

test("the first hello failing reports disabled, and the next hello retries and succeeds", async () => {
  const h = loadBroker({ voiceHandlers: [failStatus(429), okVoices(VOICES)], speechHandlers: [audioSpeech()] });
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: false, voices: [], maxChars: 1500 }]);
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 });
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
});

test("the first hello whose fetch rejects reports disabled, and the next hello retries and succeeds", async () => {
  const h = loadBroker({ voiceHandlers: [failNetwork(), okVoices(VOICES)] });
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: false, voices: [], maxChars: 1500 }]);
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 });
});

test("a successful disabled answer after a working list disables speech", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), okVoices([], { enabled: false })] });
  h.api.hello();
  await settle();
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: false, voices: [], maxChars: 1500 });
  assert.deepEqual(plain(h.api.voices()), []);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.deepEqual(errorMessages(h), [{ type: "tts:error", requestId: "r1", error: "bad_voice" }]);
});

test("a successful enabled answer after a disabled one re-enables speech", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices([], { enabled: false }), okVoices(VOICES)] });
  h.api.hello();
  await settle();
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 });
});

test("a failure after a successful disabled answer keeps speech disabled without a new answer", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices([], { enabled: false }), failStatus(500)] });
  h.api.hello();
  await settle();
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: false, voices: [], maxChars: 1500 }]);
});

test("a malformed voices answer does not replace a working list", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), malformedVoices()] });
  h.api.hello();
  await settle();
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 }]);
  assert.deepEqual(plain(h.api.voices()), VOICES);
});

test("a voices answer whose JSON cannot be parsed reports disabled when no list works yet", async () => {
  const h = loadBroker({ voiceHandlers: [failJson(), okVoices(VOICES)] });
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: false, voices: [], maxChars: 1500 }]);
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 });
});

test("a request during a second hello in flight still uses the working list", async () => {
  const pending = pendingVoices();
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), pending.handler], speechHandlers: [audioSpeech()] });
  h.api.hello();
  await settle();
  h.api.hello();
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
  pending.succeed(OTHER_VOICES);
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: true, voices: OTHER_VOICES, maxChars: 1500 });
});

test("a speech request in flight is not disturbed when a hello answer disables speech", async () => {
  const speech = pendingSpeech();
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), okVoices([], { enabled: false })], speechHandlers: [speech.handler] });
  h.api.hello();
  await settle();
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: false, voices: [], maxChars: 1500 });
  speech.release();
  await settle();
  assert.deepEqual(h.audioMessages, [{ type: "tts:audio", requestId: "r1", mime: "audio/wav", audio: AUDIO_BYTES }]);
});

test("cancelling an unknown request does not disturb a hello in flight", async () => {
  const pending = pendingVoices();
  const h = loadBroker({ voiceHandlers: [pending.handler], speechHandlers: [audioSpeech()] });
  h.api.hello();
  h.api.cancel({ requestId: "nope" });
  pending.succeed(VOICES);
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 }]);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
});

test("cancelling an in-flight speech request while a hello is in flight leaves the hello alone", async () => {
  const speech = pendingSpeech(), pending = pendingVoices();
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), pending.handler], speechHandlers: [speech.handler, audioSpeech()] });
  h.api.hello();
  await settle();
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  h.api.hello();
  h.api.cancel({ requestId: "r1" });
  await settle();
  assert.deepEqual(h.audioMessages, []);
  assert.deepEqual(errorMessages(h), []);
  pending.succeed(VOICES);
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 });
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
});

test("two speech requests at once are allowed and a third is busy until one is cancelled", async () => {
  const first = pendingSpeech(), second = pendingSpeech();
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES)], speechHandlers: [first.handler, second.handler, audioSpeech()] });
  h.api.hello();
  await settle();
  h.api.request({ requestId: "r1", text: "One", voice: "pocket_alba" });
  h.api.request({ requestId: "r2", text: "Two", voice: "pocket_alba" });
  h.api.request({ requestId: "r3", text: "Three", voice: "pocket_alba" });
  await settle();
  assert.deepEqual(errorMessages(h), [{ type: "tts:error", requestId: "r3", error: "busy" }]);
  h.api.cancel({ requestId: "r1" });
  h.api.request({ requestId: "r3", text: "Three", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
  assert.equal(h.audioMessages[0].requestId, "r3");
  second.release();
  await settle();
  assert.equal(h.audioMessages.length, 2);
});

test("a hello while speech is capture-paused keeps the working list for after unpausing", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), failStatus(429)], speechHandlers: [audioSpeech()] });
  h.api.hello();
  await settle();
  h.api.setCapturePaused(true);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  h.api.hello();
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 }]);
  h.api.setCapturePaused(false);
  h.api.request({ requestId: "r2", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
  assert.deepEqual(errorMessages(h), [{ type: "tts:error", requestId: "r1", error: "unavailable" }]);
});

test("a frame load before any hello does not fetch voices", async () => {
  const h = loadBroker();
  h.load();
  await settle();
  assert.deepEqual(h.calls, []);
  assert.deepEqual(h.messages, []);
  assert.equal(h.api.requested(), false);
});

test("a frame load after a hello refetches and a stale pre-load answer is ignored", async () => {
  const beforeLoad = pendingVoices(), afterLoad = pendingVoices();
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), beforeLoad.handler, afterLoad.handler], speechHandlers: [audioSpeech()] });
  h.api.hello();
  await settle();
  h.api.hello();
  h.load();
  assert.deepEqual(h.calls.map(c => c.url), ["/artifact-1/speech/voices", "/artifact-1/speech/voices", "/artifact-1/speech/voices"]);
  beforeLoad.succeed(OTHER_VOICES);
  await settle();
  assert.deepEqual(readyMessages(h), [{ type: "tts:ready", enabled: true, voices: VOICES, maxChars: 1500 }]);
  assert.deepEqual(plain(h.api.voices()), []);
  afterLoad.succeed(OTHER_VOICES, { maxChars: 700 });
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: true, voices: OTHER_VOICES, maxChars: 700 });
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_vera" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
});

test("a frame load whose refetch fails tells the new document speech is disabled", async () => {
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), failStatus(429)] });
  h.api.hello();
  await settle();
  h.load();
  await settle();
  assert.deepEqual(readyMessages(h).at(-1), { type: "tts:ready", enabled: false, voices: [], maxChars: 1500 });
  assert.deepEqual(plain(h.api.voices()), []);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.deepEqual(errorMessages(h), [{ type: "tts:error", requestId: "r1", error: "bad_voice" }]);
});

test("a frame load aborts an in-flight speech request and the id can be reused", async () => {
  const speech = pendingSpeech();
  const h = loadBroker({ voiceHandlers: [okVoices(VOICES), okVoices(VOICES)], speechHandlers: [speech.handler, audioSpeech()] });
  h.api.hello();
  await settle();
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  h.load();
  await settle();
  assert.deepEqual(h.audioMessages, []);
  assert.deepEqual(errorMessages(h), []);
  h.api.request({ requestId: "r1", text: "Hello", voice: "pocket_alba" });
  await settle();
  assert.equal(h.audioMessages.length, 1);
});
