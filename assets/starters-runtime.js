/* The preview adapter has no persistent storage, production broker, or network client. */
(function (window) {
  "use strict";

  const validKey = value => typeof value === "string" && /^[A-Za-z0-9._-]{1,64}(?![\s\S])/.test(value);
  const object = value => value !== null && typeof value === "object" && !Array.isArray(value);
  const encoder = new TextEncoder();
  const maxCsv = 1024 * 1024;

  /** Validate bounds before encoding and count UTF-8 bytes including quoting and CRLF. */
  function encodeCsv(message) {
    if (!object(message) || message.type !== "download:csv" ||
        Object.keys(message).length !== 3) return null;
    const { filename, rows } = message;
    if (typeof filename !== "string" || filename.length > 64 ||
        !/^[A-Za-z0-9][A-Za-z0-9._-]*\.csv(?![\s\S])/.test(filename) || filename.includes("..") ||
        !Array.isArray(rows) || rows.length < 1 || rows.length > 10001 ||
        !Array.isArray(rows[0]) || rows[0].length < 1 || rows[0].length > 64) return null;
    const columns = rows[0].length;
    let allowance = maxCsv;
    const lines = [];
    for (const row of rows) {
      if (!Array.isArray(row) || row.length !== columns) return null;
      // UTF-8 always takes at least as many bytes as a string's UTF-16 length.
      allowance -= columns - 1 + 2;
      const cells = [];
      for (const value of row) {
        if (typeof value !== "string" || value.length + 2 > allowance) return null;
        const escaped = /^[\s\uFEFF]*[=+@-]|^[\t\r\n]/.test(value) ? "'" + value : value;
        const field = '"' + escaped.replace(/"/g, '""') + '"';
        allowance -= encoder.encode(field).length;
        if (allowance < 0) return null;
        cells.push(field);
      }
      lines.push(cells.join(","));
    }
    return { filename, rowCount: rows.length - 1, content: lines.join("\r\n") + "\r\n" };
  }

  /**
   * @param {{state: {scope: "org"|"viewer", key: string, initial: unknown}[],
   *          queries: {binding: string, operation: string, data: unknown}[],
   *          teammate: null|{key: string, item_id: string, patch: Object}}} fixtures
   * @param {{reminders: boolean, post: function(Object), log: function(string)}} options
   */
  function create(fixtures, { reminders, post, log }) {
    const identity = Object.freeze({ id: "sample-viewer", name: "Sample viewer" });
    const slots = new Map(fixtures.state.map(({ scope, key, initial }) => [
      `${scope}:${key}`, { scope, key, value: structuredClone(initial), revision: initial === null ? 0 : 1 },
    ]));
    const schedule = new Map();
    const queries = new Map();
    for (const query of fixtures.queries) {
      if (!queries.has(query.binding)) queries.set(query.binding, new Map());
      queries.get(query.binding).set(query.operation, query.data);
    }

    function send(type, payload) {
      post({ type, ...payload });
    }

    function state(message) {
      const { type, key } = message;
      const scope = message.scope ?? "org";
      if (type === "state:hello") {
        const keys = kind => Array.from(slots.values()).filter(slot => slot.scope === kind && slot.revision > 0)
          .map(slot => ({ key: slot.key, revision: slot.revision }));
        send("state:ready", { enabled: slots.size > 0, scope: "org", scopes: ["org", "viewer"],
          viewer: identity, keys: keys("org"), viewerKeys: keys("viewer") });
        return;
      }

      const reply = { scope, key };
      if (scope !== "org" && scope !== "viewer") {
        send("state:error", { ...reply, reason: "bad_scope" });
        return;
      }
      const slot = validKey(key) && slots.get(`${scope}:${key}`);
      if (!slot) {
        send("state:error", { ...reply, reason: "bad_key" });
        return;
      }

      function read(conflict) {
        send("state:value", { ...reply, value: slot.value, revision: slot.revision, ...(conflict ? { conflict: true } : {}) });
      }
      if (type === "state:get") {
        log(`Read ${scope}/${key}, revision ${slot.revision}`);
        read(false);
        return;
      }
      if (type !== "state:set") return;
      if (!Number.isSafeInteger(message.ifRevision) || message.ifRevision < 0) {
        send("state:error", { ...reply, reason: "bad_key" });
        return;
      }

      let serialized;
      try {
        serialized = JSON.stringify(message.value);
      } catch (_) {
        send("state:error", { ...reply, reason: "bad_value" });
        return;
      }
      if (!serialized || serialized.length > 256 * 1024 || encoder.encode(serialized).length > 256 * 1024) {
        send("state:error", { ...reply, reason: "too_large" });
        return;
      }
      if (message.ifRevision !== slot.revision) {
        log(`Conflict on ${scope}/${key}, current revision ${slot.revision}`);
        read(true);
        send("state:error", { ...reply, reason: "conflict" });
        return;
      }
      slot.value = JSON.parse(serialized);
      slot.revision += 1;
      log(`Wrote ${scope}/${key}, revision ${slot.revision}`);
      send("state:saved", { ...reply, revision: slot.revision });
    }

    function data(message) {
      const { type, requestId, binding, operation, params } = message;
      if (type === "data:hello") {
        const bindings = Object.fromEntries(Array.from(queries, ([name, operations]) =>
          [name, { operations: Array.from(operations.keys()), subscriptions: [] }]));
        send("data:ready", { enabled: queries.size > 0, bindings });
      }
      if (type !== "data:query" || !validKey(requestId)) return;
      const available = queries.get(binding);
      if (message.stream === true || !object(params) || Object.keys(params).length || !available?.has(operation)) {
        send("data:error", { requestId, reason: "bad_params" });
        return;
      }
      log(`Queried fixture ${binding} / ${operation}`);
      send("data:result", { requestId, data: available.get(operation) });
    }

    function reminder(message) {
      const { type, key, requestId, title, body } = message;
      const scope = message.scope ?? "org";
      if (type === "reminder:hello") {
        send("reminder:ready", { enabled: reminders, optedIn: reminders, permission: "granted", needsInstall: false });
        return;
      }
      if (type !== "reminder:set" && type !== "reminder:clear") return;
      const reply = { key, scope, requestId };
      const reject = reason => send("reminder:error", { ...reply, reason });
      if (!reminders) return reject("disabled");
      if (!validKey(key) || !validKey(requestId)) return reject("bad_key");
      if (scope !== "org" && scope !== "viewer") return reject("bad_scope");
      const name = `${scope}:${key}`;
      if (type === "reminder:clear") {
        schedule.delete(name);
        log(`Cleared local reminder ${key}`);
        send("reminder:cleared", reply);
        return;
      }
      const now = Math.floor(Date.now() / 1000);
      const hasDelay = message.delaySeconds !== undefined;
      const time = hasDelay ? message.delaySeconds : message.fireAt;
      const fireAt = hasDelay ? now + time : time;
      if (!Number.isSafeInteger(time) || fireAt <= now || fireAt > now + 366 * 86400 ||
          (hasDelay && message.fireAt !== undefined)) return reject("bad_time");
      if (typeof title !== "string" || !title.trim() || title.length > 80 ||
          (body !== undefined && (typeof body !== "string" || body.length > 240))) return reject("bad_text");
      if (!schedule.has(name) && schedule.size >= 16) return reject("reminder_limit");
      schedule.set(name, { title, body, fireAt });
      log(`Scheduled local reminder ${key}`);
      send("reminder:saved", { ...reply, fireAt });
    }

    return {
      handle(message) {
        if (!object(message) || typeof message.type !== "string") return;
        if (message.type.startsWith("state:")) state(message);
        if (message.type.startsWith("data:")) data(message);
        if (message.type.startsWith("reminder:")) reminder(message);
      },
      simulate() {
        const teammate = fixtures.teammate;
        const slot = teammate && slots.get(`org:${teammate.key}`);
        if (!Array.isArray(slot?.value?.items) || !slot.value.items.some(item => item.id === teammate.item_id)) return false;
        slot.value = { ...slot.value, items: slot.value.items.map(item =>
          item.id === teammate.item_id ? { ...item, ...teammate.patch } : item) };
        slot.revision += 1;
        log(`Teammate edited org/${slot.key}, revision ${slot.revision}`);
        return true;
      },
    };
  }

  window.StarterPreviewRuntime = Object.freeze({ create, encodeCsv });
})(window);
