// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//
// Canonical source for standalone starters. Copy this whole file, including its
// final LF, immediately after an opening <script data-starter-state-client> tag
// and LF. Put the closing script tag on the next line. Keep sample functions in
// a separate script. In each body suite, split the raw HTML on the opening tag
// and LF, require exactly one copy, and compare the text up to the closing tag
// with readText("starters/state-client.js"). Compare source text before parsing
// HTML so the parser cannot normalize line endings.
//
// const state = StarterState.open({ key, scope, migrate, apply, onValue, onError });
// await state.ready -> { enabled, viewer: { id, name } | null }
// await state.load() -> { value, revision }
// await state.mutate({ type, id, ...fields }) -> { value, revision }
//
// scope defaults to "org". Use "viewer" for private progress. Open each scope/key
// once. Use ready to choose a body-owned temporary mode or a sign-in message.
// load and mutate reject with error.reason="disabled" when the bridge is absent.
// onValue receives each usable snapshot, including later fresh reads and saves.
// onError receives background bridge or migration errors. Handle rejections from
// explicit load and mutate calls in the sample's UI too. When retries run out,
// error.reason is "conflict" and error.current holds the latest conflict payload.
// The broker can acknowledge a recovered draft at the same revision as a new
// write. The result may be provisional until a late conflict is replayed. Use
// onValue for the displayed state and onError for a failed background replay.
//
// migrate(value) receives a detached stored value (null for an absent key).
// Return the input reference when current, a new value for an older version, and
// a usable empty value for absence. Throw on an unsupported newer version. The
// client stores migrations only for existing keys. apply(value, operation, viewer)
// finds operation.id in the latest migrated value, checks the current workflow
// rules, and returns a new value preserving unrelated records and fields. Return
// value unchanged for a no-op. Both functions are synchronous and deterministic.
// Keep their inputs immutable.
// Build stable IDs and other edit inputs once, before calling mutate. An add
// must return the input unchanged if its ID already exists. A vote must also
// be idempotent. When a coalesced conflict cannot be distinguished from a
// teammate reversing a saved edit, onError receives reason "conflict", current,
// and operations for explicit review. Without onError the pending mutation
// rejects instead. Never automatically re-submit these operations.
//
// Preview parent: only answer the preview iframe. Reply to state:hello with
// state:ready (enabled, scope:"org", scopes:["org","viewer"], synthetic viewer,
// keys, viewerKeys). For a scoped state:get, echo scope and key in state:value
// with {value, revision}; use null and 0 for absence. For state:set, compare
// ifRevision with that same memory entry. On success store value, advance the
// revision, and send state:saved with scope, key and revision. On conflict send
// state:value with the current value, revision and conflict:true, followed by
// state:error with the same scope and key and reason:"conflict". Reset memory
// with the preview session. The same inline body works in the published viewer.
(function (window) {
  "use strict";

  const parent = window.parent;
  const lanes = new Map();
  let handshake;
  let finishHandshake;

  function ready() {
    if (!handshake) {
      handshake = new Promise(resolve => {
        const timer = window.setTimeout(() => finishHandshake({ enabled: false }), 1000);
        finishHandshake = message => {
          window.clearTimeout(timer);
          finishHandshake = undefined;
          resolve(message);
        };
      });
      parent.postMessage({ type: "state:hello" }, "*");
    }
    return handshake;
  }

  window.addEventListener("message", event => {
    if (parent === window || event.source !== parent) return;
    const message = event.data;
    if (!message || typeof message !== "object") return;
    if (message.type === "state:ready") {
      finishHandshake?.(message);
      return;
    }
    const scope = message.scope === undefined ? "org" : message.scope;
    if ((scope === "org" || scope === "viewer") && typeof message.key === "string") {
      lanes.get(`${scope}:${message.key}`)?.(message);
    }
  });

  function failure(reason, current) {
    return Object.assign(new Error(`Starter state: ${reason}`), { reason, current });
  }

  function validRevision(revision) {
    return Number.isSafeInteger(revision) && revision >= 0;
  }

  function open({ key, scope = "org", migrate, apply, onValue, onError }) {
    const report = onError ?? (() => {});
    if ((scope !== "org" && scope !== "viewer") || typeof key !== "string" ||
        !/^[A-Za-z0-9._-]{1,64}(?![\s\S])/.test(key)) {
      throw new TypeError("Invalid starter state scope or key");
    }
    const lane = `${scope}:${key}`;
    if (lanes.has(lane)) throw new Error(`Starter state already open: ${lane}`);

    let current;
    let viewer = null;
    let pending;
    let conflict;
    let lastSave;
    let recovery;
    let started = false;
    let tail = Promise.resolve();

    function enqueue(task) {
      const job = tail.then(task);
      tail = job.catch(() => {});
      return job;
    }

    function remember(snapshot) {
      current = snapshot;
      if (!onValue) return;
      let value;
      try {
        value = migrate(structuredClone(snapshot.value));
      } catch (error) {
        return { error };
      }
      try {
        onValue({ value, revision: snapshot.revision });
      } catch (error) {
        report(error);
      }
    }

    function request(type, fields = {}, attempt) {
      return new Promise((resolve, reject) => {
        pending = { type, fields, attempt, resolve, reject };
        try {
          parent.postMessage({ type, scope, key, ...fields }, "*");
        } catch (error) {
          pending = undefined;
          reject(error);
        }
      });
    }

    function receive(message) {
      if (!started) return;
      const job = pending;
      if (message.type === "state:value" && validRevision(message.revision) &&
          Object.hasOwn(message, "value")) {
        const snapshot = { value: message.value, revision: message.revision };
        if (message.conflict === true) {
          conflict = snapshot;
          return;
        }
        // A GET may echo a queued draft with the revision of the server
        // value underneath it. Keep a paired 409 or a fresh read at that
        // revision as the base. The echo is evidence of pending work only.
        const rereading = job?.type === "state:get" && job.attempt;
        const pinned = current?.revision === snapshot.revision &&
          (rereading || (lastSave && lastSave.revision !== snapshot.revision));
        const invalid = !pinned && remember(snapshot);
        if (job?.type === "state:get") {
          pending = undefined;
          if (invalid) job.reject(invalid.error);
          else job.resolve(snapshot);
        } else if (invalid) {
          report(invalid.error);
        } else {
          // A cached reply can finish a read before a fresher value arrives.
          // Check that later value for migrations on the same write queue.
          enqueue(() => write({ operations: [], retries: 0 })).catch(report);
        }
      } else if (message.type === "state:saved" && job?.type === "state:set" &&
                 message.revision === job.fields.ifRevision + 1 && validRevision(message.revision)) {
        pending = undefined;
        const saved = { value: job.fields.value, revision: message.revision };
        lastSave = { attempt: job.attempt, ...saved };
        remember(saved);
        job.resolve(structuredClone(saved));
      } else if (message.type === "state:error" && typeof message.reason === "string") {
        const snapshot = message.reason === "conflict" ? conflict : undefined;
        conflict = undefined;
        if (snapshot) remember(snapshot);
        const error = failure(message.reason, snapshot && structuredClone(snapshot));

        if (snapshot && job?.type === "state:set" && job.fields.ifRevision === snapshot.revision) {
          // This 409 belongs to an older PUT. The set at this very revision
          // already includes it. Keep both intents if that set also conflicts.
          if (lastSave) combine(job.attempt, lastSave.attempt);
          lastSave = undefined;
          return;
        }
        if (snapshot && job?.type === "state:get" && job.attempt?.previous) {
          // Both overlapping PUTs conflicted before the reread completed.
          job.attempt.overlap = true;
          return;
        }
        if (snapshot && lastSave && job?.type !== "state:set") {
          recovery = { attempt: lastSave.attempt, error };
          lastSave = undefined;
          enqueue(recover);
          return;
        }
        if (!job) {
          if (!snapshot) lastSave = undefined;
          report(error);
          return;
        }
        pending = undefined;
        if (job.type === "state:set") {
          if (snapshot) job.attempt.previous = lastSave;
          lastSave = undefined;
        }
        job.reject(error);
      }
    }

    function combine(attempt, earlier) {
      attempt.operations.unshift(...earlier.operations);
      attempt.retries = Math.max(attempt.retries, earlier.retries);
    }

    function replay(value, operations) {
      return operations.reduce((base, op) =>
        apply(base, structuredClone(op), structuredClone(viewer)), value);
    }

    function same(a, b) {
      // The broker stores and echoes the JSON representation of the set.
      return JSON.stringify(a) === JSON.stringify(b);
    }

    function draftEcho(reply, sent, server) {
      return reply.revision === server.revision &&
        same(reply.value, sent) && !same(reply.value, server.value);
    }

    function reviewUncertain(operations) {
      // A single 409 without a draft echo could mean a queued edit was
      // replaced, or a teammate undid a genuine save. Check whether the
      // previous intent still holds without committing it a second time.
      const base = migrate(structuredClone(current.value));
      const error = failure("conflict", structuredClone(current));
      try {
        if (same(replay(base, operations), base)) return;
      } catch (cause) {
        // The latest workflow rules may now forbid the earlier operation.
        error.cause = cause;
      }
      error.operations = structuredClone(operations);
      if (!onError) throw error;
      onError(error);
    }

    async function reread(attempt, error, sent) {
      if (attempt.retries >= 3) throw error;
      const reply = await request("state:get", {}, attempt);
      const previous = attempt.previous;
      attempt.previous = undefined;
      if (previous) {
        if (attempt.overlap || draftEcho(reply, sent, error.current)) {
          // The broker still had our newer set queued when the older PUT
          // conflicted. Rebuild both edits in order on the server snapshot.
          combine(attempt, previous.attempt);
        } else {
          reviewUncertain(previous.attempt.operations);
        }
      }
      if (attempt.retries >= 3) throw error;
      attempt.retries++;
    }

    async function recover() {
      const job = recovery;
      if (!job) return;
      recovery = undefined;
      try {
        await reread(job.attempt, job.error);
        await write(job.attempt);
      } catch (error) {
        report(error);
      }
    }

    async function write(attempt) {
      if (recovery) await recover();
      while (true) {
        const { value, revision } = current;
        const input = structuredClone(value);
        const migrated = migrate(input);
        const needsMigration = revision > 0 && migrated !== input;
        if (lastSave && revision !== lastSave.revision && (attempt.operations.length || needsMigration)) {
          // A refresh advanced the broker's cache while our acknowledged set
          // might still be queued. Only a pending draft shadows that new value
          // on a second GET. Probe before a new set can replace the queued job.
          const prior = lastSave;
          const reply = await request("state:get", {}, attempt);
          if (recovery) await recover();
          if (lastSave === prior) {
            lastSave = undefined;
            if (draftEcho(reply, prior.value, { revision, value })) {
              combine(attempt, prior.attempt);
            }
          }
          continue;
        }
        const next = replay(migrated, attempt.operations);
        if (next === migrated && !needsMigration) {
          return { value: next, revision };
        }
        try {
          return await request("state:set", { value: next, ifRevision: revision }, attempt);
        } catch (error) {
          if (recovery) await recover();
          if (error.reason !== "conflict" || !error.current) throw error;
          await reread(attempt, error, next);
        }
      }
    }

    lanes.set(lane, receive);
    const availability = ready().then(message => {
      const scopes = Array.isArray(message.scopes) ? message.scopes : ["org"];
      const enabled = message.enabled === true && scopes.includes(scope);
      if (enabled && typeof message.viewer?.id === "string" && typeof message.viewer.name === "string") {
        viewer = { id: message.viewer.id, name: message.viewer.name };
      }
      return Object.freeze({ enabled, viewer: structuredClone(viewer) });
    });

    function run(operation) {
      return enqueue(async () => {
        const { enabled } = await availability;
        if (!enabled) throw failure("disabled");
        started = true;
        if (!operation || !current) await request("state:get");
        return write({ operations: operation ? [operation] : [], retries: 0 });
      });
    }

    return {
      ready: availability,
      load: () => run(),
      async mutate(operation) {
        if (typeof operation?.type !== "string" || typeof operation.id !== "string" || !operation.id) {
          throw new TypeError("A starter mutation needs a type and stable item ID");
        }
        return run(structuredClone(operation));
      },
    };
  }

  window.StarterState = { open };
})(window);
