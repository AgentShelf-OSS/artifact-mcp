// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
import { assert, readText, test } from "./harness.js";

const markup = await readText("assets/connections.html");
const script = await readText("assets/connections.js");
const api = "/settings/data-sources";
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

const source = {
  id: "capacity", org: "test", enabled: true, version: 1, origin: "managed", artifact_count: 0,
  definition: {
    id: "capacity", org: "test", kind: "http", base_url: "https://example.test",
    operations: {regional: {
      path: "/capacity", method: "POST", stream: true,
      params: {
        region: {type: "string", required: true, enum: ["west", "east"], default: "west"},
        limit: {type: "integer", minimum: 0, required: true, default: 0},
        include_idle: {type: "boolean", default: false}
      }
    }},
    subscriptions: {changes: {transport: "poll", operation: "regional", interval_ms: 5000}}
  }
};
const route = api + "/" + source.id;
const registry = {connections: [source], orgs: ["test"]};

async function connections(registryResponse = registry) {
  const frame = document.createElement("iframe");
  const loaded = new Promise(resolve => frame.addEventListener("load", resolve, {once:true}));
  frame.src = "/__harness__/blank.html";
  document.body.append(frame);
  await loaded;
  const context = frame.contentWindow, doc = context.document;
  const pending = [];
  context.fetch = (url, options) => new Promise(resolve => pending.push({url, options, resolve}));
  doc.body.innerHTML = '<main id="settings-content" data-settings-org="test">' + markup + '</main>';
  const $ = selector => doc.querySelector(selector);
  $("#connections-workspace").hidden = false;

  async function reply(url, data, method = "GET") {
    const index = pending.findIndex(call => call.url === url && call.options.method === method);
    assert.ok(index !== -1, "Expected " + method + " " + url);
    const [{options, resolve}] = pending.splice(index, 1);
    resolve({ok:true, json:async () => data});
    await tick();
    return options.body ? JSON.parse(options.body) : undefined;
  }

  const submit = selector => $(selector).dispatchEvent(new context.Event("submit", {bubbles:true, cancelable:true}));
  const click = selector => $(selector).click();
  context.eval(script);
  await reply(api, registryResponse);
  click('[data-connection-id="capacity"]');
  await reply(route, source);
  await reply(route + "/impact", {artifacts: [], can_delete: true});
  return {context, $, reply, submit, click, dispose: () => frame.remove()};
}

test("layout-connections finds a producer by its stored kind and display label", async () => {
  const producer = {
    id: "events", org: "test", enabled: true, version: 1, origin: "managed", artifact_count: 0,
    definition: {id: "events", org: "test", kind: "push", operations: {}, subscriptions: {}}
  };
  const page = await connections({...registry, connections: [source, producer]});
  try {
    const search = page.$("#conn-search");
    for (const term of ["push", "Producer channel"]) {
      search.value = term;
      search.dispatchEvent(new page.context.Event("input", {bubbles: true}));
      assert.equal(page.$("#conn-result-count").textContent, "1 shown", term);
      assert.ok(page.$('[data-connection-id="events"]'), term);
    }
  } finally {
    page.dispose();
  }
});

test("layout-connections runs the saved operation with exact typed inputs and reports the result", async () => {
  const page = await connections();
  try {
    page.$('#conn-test-params [data-field="region"]').value = "east";
    page.$('#conn-test-params [data-field="limit"]').value = "0";
    page.$('#conn-operations [data-field="name"]').value = "unsaved";
    page.submit("#conn-test-form");
    const request = await page.reply(route + "/test", {
      ok: true, elapsed_ms: 12, summary: {bytes: 34, response_type: "object"}
    }, "POST");
    assert.deepEqual(request, {operation: "regional", params: {region: "east", limit: 0, include_idle: false}});
    await page.reply(api, registry);
    assert.equal(page.$("#conn-test-result").textContent, "Check passed · 12 ms · 34 bytes · object");
    assert.equal(page.$("#conn-test").disabled, false);

    page.$('#conn-operations [data-field="name"]').value = "regional";
    page.submit("#conn-form");
    const save = await page.reply(route, source, "PATCH");
    assert.equal(save.definition.operations.regional.method, "POST");
    assert.equal(save.definition.operations.regional.stream, true);
    assert.equal(save.definition.subscriptions.changes.operation, "regional");
    await page.reply(api, registry);
    await page.reply(route, source);
    await page.reply(route + "/impact", {artifacts: [], can_delete: true});
  } finally {
    page.dispose();
  }
});

test("layout-connections ignores a picker reply after the settings organization changes", async () => {
  const page = await connections();
  try {
    page.click("#conn-start-binding");
    const settings = page.$("#settings-content");
    settings.dataset.settingsOrg = "another";
    settings.dispatchEvent(new page.context.Event("settings-context-change"));
    await page.reply(route + "/binding-candidates", {artifacts: [{id: "abc123", title: "Earlier organization"}]});
    assert.equal(page.$("#conn-binding-dialog").open, false);
    assert.equal(page.$("#conn-binding-artifact").options.length, 0);
    await page.reply(api, registry);
    assert.equal(page.$('[data-connection-id="capacity"]'), null);
  } finally {
    page.dispose();
  }
});
