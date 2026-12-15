// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
import { assert, readText, test } from "./harness.js";

const settingsScript = await readText("assets/settings.js");
const connectionsScript = await readText("assets/connections.js");
const connectionsPanel = await readText("assets/connections.html");
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

async function sandbox(markup, hash = "") {
  const frame = document.createElement("iframe");
  const loaded = new Promise(resolve => frame.addEventListener("load", resolve, {once:true}));
  frame.src = "/__harness__/blank.html" + (hash ? "#" + hash : "");
  document.body.append(frame);
  await loaded;
  const window = frame.contentWindow;
  const documentInFrame = window.document;
  documentInFrame.body.innerHTML = markup;
  const pending = [];
  window.fetch = (url, options) => new Promise(resolve => pending.push({url, options, resolve}));
  const query = selector => documentInFrame.querySelector(selector);

  return {
    window, query,
    run(script) { window.eval(script); },
    dispose() { frame.remove(); },
    async reply(url, body, method) {
      const index = pending.findIndex(request => request.url === url && (!method || (request.options?.method || 'GET') === method));
      assert.ok(index >= 0, "Expected pending request for " + url);
      pending.splice(index, 1)[0].resolve({ok:true, status:200, json:async () => body});
      await tick();
    },
    click(selector) { query(selector).click(); },
    async hash(value) {
      const event = new Promise(resolve => window.addEventListener("hashchange", resolve, {once:true}));
      window.location.hash = value;
      await event;
    },
    change(selector, value, event = "input") {
      const control = query(selector);
      control.value = value;
      control.dispatchEvent(new window.Event(event, {bubbles:true}));
    }
  };
}

const tabs = ["organizations","keys","notifications","connections"];
function settingsFixture(orgs) {
  return `<main id="settings-content">
    <h1 id="settings-heading"></h1><aside id="settings-directory-slot"></aside>
    <button data-settings-org-picker id="picker"><span data-settings-org-name></span></button>
    <dialog id="settings-org-dialog"><header class="settings-dialog-header"></header><div id="settings-org-directory"><input id="org-search"><button id="new-org-trigger"></button>
      <div id="org-list">${orgs.map(org => `<button data-org-select="${org}" data-org-label="${org}">${org}</button>`).join("")}
        <p id="org-no-match" hidden></p>
      </div></div>
    </dialog>
    ${tabs.map(tab => `<button data-admin-tab="${tab}" id="settings-tab-${tab}">${tab}</button>
      <section id="${tab}-workspace" data-workspace="${tab}"></section>`).join("")}
    <div id="org-details">${orgs.map(org => `<article data-org-detail="${org}"></article>`).join("")}
      <dialog id="org-create-dialog"><section id="new-org-detail" hidden>
        <button id="org-new-close" type="button"></button>
        <form id="org-new"><input id="o-name"><button id="org-new-cancel" type="button"></button></form>
      </section></dialog><section id="no-org-detail" hidden></section>
    </div>
    <input id="key-search"><select id="key-status-filter"><option value="all">All</option></select>
    <input type="checkbox" id="key-all-organizations">
    <table><tbody id="keys">${orgs.map(org => `<tr data-id="${org}" data-org="${org}" data-status="active" data-search="${org}"></tr>`).join("")}
        <tr id="key-empty"></tr>
    </tbody></table>
    <button id="open-key-issue"></button>
    <dialog id="key-issue-dialog"><section id="key-issue" hidden>
      <form id="key-form"><select id="org"><option value=""></option>${orgs.map(org => `<option>${org}</option>`).join("")}</select></form>
      <div id="reveal"><span id="secret"></span><span id="usage"></span><p id="copy-guidance"></p></div>
      <button id="key-issue-close" type="button"></button>
    </section></dialog>
    <div id="key-owner-records"></div><div id="no-notification-detail"></div>
    <div id="notification-panels">${orgs.map(org => `
      <section data-discussion-org="${org}">
        <p data-discussion-connection></p><span data-thread-status></span><p data-recovery-status></p>
        <form class="discussion-config">
          <input name="botToken"><input type="checkbox" name="enabled"><button type="submit"></button>
        </form>
        <form class="discussion-destination-config">
          <select name="webhookId"><option value=""></option><option value="one">First rule</option></select>
          <input name="label"><button type="submit"></button>
          <button type="button" class="discussion-destination-remove"></button><p data-discussion-destination></p>
        </form>
        <div class="discussion-actions"><button class="discussion-recover"></button><button class="discussion-remove"></button></div><button class="discussion-refresh"></button><p class="discussion-status"></p>
      </section>`).join("")}
    </div>
  </main>`;
}

test("settings validates legacy hashes against real rows and search keeps the active organization", async () => {
  const page = await sandbox(settingsFixture(["alpha","beta"]), "tab=unknown&org=deleted");
  try {
    page.run(settingsScript);
    const main = page.query("#settings-content");
    assert.equal(main.dataset.settingsTab, "organizations");
    assert.equal(main.dataset.settingsOrg, "alpha");
    assert.equal(page.window.location.hash, "#tab=organizations&org=alpha");
    assert.equal(page.query("#settings-directory-slot #org-list").id, "org-list");
    page.click("#picker");
    assert.equal(page.query("#settings-org-dialog #org-list").id, "org-list");
    page.change("#org-search", "beta");
    assert.equal(main.dataset.settingsOrg, "alpha");
    assert.equal(page.query('[data-org-select="alpha"]').hidden, true);
    assert.equal(page.query('[data-org-detail="alpha"]').hidden, false);
    page.click('[data-org-select="beta"]');
    assert.equal(main.dataset.settingsOrg, "beta");
    await page.hash("tab=keys&org=beta");
    assert.equal(page.query('#keys [data-org="alpha"]').hidden, true);
    assert.equal(page.query('#keys [data-org="beta"]').hidden, false);
    assert.equal(page.query("#org").value, "beta");
    assert.equal(page.query("#settings-tab-keys").tabIndex, 0);
    assert.equal(page.query("#settings-tab-organizations").tabIndex, -1);
    page.click("#key-all-organizations");
    assert.equal(page.query('#keys [data-org="alpha"]').hidden, false);
    assert.equal(main.dataset.settingsOrg, "beta");
    await page.hash("tab=keys&org=deleted");
    assert.equal(page.query("#org").value, "alpha");
    assert.equal(page.query('#keys [data-org="beta"]').hidden, true);
  } finally {
    page.dispose();
  }
});

test("empty registry preserves the selected tab and offers organization creation", async () => {
  const page = await sandbox(settingsFixture([]), "tab=notifications&org=missing");
  try {
    page.run(settingsScript);
    assert.equal(page.window.location.hash, "#tab=notifications");
    assert.equal(page.query("#no-notification-detail").hidden, false);
    assert.equal(page.query("#open-key-issue").disabled, true);
    page.click("#picker");
    page.click("#new-org-trigger");
    assert.equal(page.query("#new-org-detail").hidden, false);
    assert.equal(page.window.location.hash, "#tab=organizations");
  } finally {
    page.dispose();
  }
});

test("late Discord reads cannot restore a prior visit to the same organization", async () => {
  const page = await sandbox(settingsFixture(["alpha","beta"]), "tab=notifications&org=alpha");
  try {
    page.run(settingsScript);
    const alpha = page.query('[data-discussion-org="alpha"]');
    alpha.querySelector('[name="botToken"]').value = "synthetic-draft";
    await page.hash("tab=notifications&org=beta");
    await page.hash("tab=notifications&org=alpha");
    assert.equal(alpha.querySelector('[name="botToken"]').value, "");
    const threading = "/settings/orgs/alpha/discord-threading";
    const destination = "/settings/orgs/alpha/discord-discussion";
    await page.reply(threading, {credential:"configured", enabled:true});
    await page.reply(destination, {configured:true, webhookId:"one", label:"Previous visit"});
    assert.equal(alpha.querySelector("[data-discussion-connection]").textContent, "Checking credential status…");
    assert.equal(alpha.querySelector('[name="label"]').value, "");
    await page.reply(threading, {credential:"missing", enabled:false});
    await page.reply(destination, {configured:false});
    assert.equal(alpha.querySelector("[data-discussion-connection]").textContent, "No organization credential is configured.");
    assert.equal(alpha.querySelector('[name="enabled"]').checked, false);
    assert.equal(alpha.querySelector('button[type="submit"]').disabled, false);
  } finally {
    page.dispose();
  }
});

test("a late Discord save does not overwrite a reloaded organization policy or newer token draft", async () => {
  const page = await sandbox(settingsFixture(["alpha","beta"]), "tab=notifications&org=alpha");
  const threading = "/settings/orgs/alpha/discord-threading";
  const destination = "/settings/orgs/alpha/discord-discussion";
  const panel = '[data-discussion-org="alpha"]';
  try {
    page.run(settingsScript);
    await page.reply(threading, {credential:"missing", enabled:false}, "GET");
    await page.reply(destination, {configured:false}, "GET");
    const form = page.query(panel + " .discussion-config");
    form.elements.botToken.value = "synthetic-discarded-draft";
    form.elements.enabled.checked = true;
    form.dispatchEvent(new page.window.Event("submit", {bubbles:true, cancelable:true}));
    assert.equal(form.elements.botToken.value, "");
    await page.hash("tab=notifications&org=beta");
    await page.hash("tab=notifications&org=alpha");
    await page.reply(threading, {credential:"missing", enabled:false}, "GET");
    await page.reply(destination, {configured:false}, "GET");
    form.elements.botToken.value = "synthetic-new-draft";
    await page.reply(threading, {credential:"configured", enabled:true}, "PUT");
    assert.equal(form.elements.enabled.checked, false);
    assert.equal(form.elements.botToken.value, "synthetic-new-draft");
    assert.equal(page.query(panel + " [data-discussion-connection]").textContent, "No organization credential is configured.");
  } finally {
    page.dispose();
  }
});

test("historical recovery requires confirmation and displays only server-reported status", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=notifications&org=alpha");
  const base = "/settings/orgs/alpha/discord-";
  const status = page.query("[data-recovery-status]");
  try {
    let confirmed = false;
    page.window.ArtifactDialogs = {confirm: async ({subject, action}) => {
      assert.equal(subject, "alpha");
      assert.equal(action, "Queue recovery");
      return confirmed;
    }};
    page.run(settingsScript);
    await page.reply(base + "threading", {credential:"configured", enabled:true});
    await page.reply(base + "discussion", {
      configured:true, strategy:"notification_thread", webhookId:"one", destination:"Discord channel 12"
    });
    assert.ok(page.query("[data-discussion-destination]").textContent.includes("First rule · Discord channel 12"));
    page.click(".discussion-recover");
    await tick();
    assert.ok(!page.query(".discussion-recover").disabled);
    confirmed = true;
    page.click(".discussion-recover");
    await tick();
    await page.reply(base + "threading/recovery", {queued:true}, "POST");
    assert.ok(page.query(".discussion-status").textContent.startsWith("Historical recovery queued."));
    assert.ok(!page.query(".discussion-status").textContent.includes("1 artifact"));
    page.click(".discussion-refresh");
    await page.reply(base + "threading", {recovery:{state:"recovering", pending:3}}, "GET");
    assert.equal(status.textContent, "Historical notification recovery is running. 3 pending artifacts.");
    page.click(".discussion-recover");
    await tick();
    await page.reply(base + "threading/recovery", {queued:false}, "POST");
    assert.equal(page.query(".discussion-status").textContent, "No additional artifacts queued for recovery.");
  } finally {
    page.dispose();
  }
});

const listUrl = "/settings/data-sources";
function source(id, org) {
  return {
    id, org, origin:"managed", enabled:false, version:1, artifact_count:0,
    definition:{id, org, kind:"push", operations:{}, subscriptions:{}}
  };
}
const alpha = source("alpha-metrics","alpha"), beta = source("beta-metrics","beta");
const list = (...connections) => ({connections, orgs:["alpha","beta"]});
const detailUrl = row => listUrl + "/" + row.id;
const impactUrl = row => detailUrl(row) + "/impact";

async function connectionsFixture() {
  const page = await sandbox('<main id="settings-content" data-settings-org="alpha">' + connectionsPanel + '</main>');
  page.query("#connections-workspace").hidden = false;
  page.scope = org => {
    const settings = page.query("#settings-content");
    settings.dataset.settingsOrg = org;
    settings.dispatchEvent(new page.window.Event("settings-context-change"));
  };
  page.run(connectionsScript);
  return page;
}

test("late connection registry and detail replies cannot restore a previous organization", async () => {
  const page = await connectionsFixture();
  try {
    page.scope("beta");
    await page.reply(listUrl, list(alpha));
    assert.equal(page.query('[data-connection-id="alpha-metrics"]'), null);
    await page.reply(listUrl, list(alpha,beta));
    page.click('[data-connection-id="beta-metrics"]');
    page.scope("alpha");
    await page.reply(detailUrl(beta), beta);
    assert.equal(page.query("#conn-detail").hidden, true);
    await page.reply(listUrl, list(alpha,beta));
    assert.ok(page.query('[data-connection-id="alpha-metrics"]'));
    assert.equal(page.query('[data-connection-id="beta-metrics"]'), null);
    page.click("#conn-new");
    assert.equal(page.query("#conn-org").value, "alpha");
  } finally {
    page.dispose();
  }
});

test("late impact or save from an older connection selection cannot replace the new editor", async () => {
  const page = await connectionsFixture();
  try {
    await page.reply(listUrl, list(alpha,beta));
    page.click('[data-connection-id="alpha-metrics"]');
    await page.reply(detailUrl(alpha), alpha);
    page.scope("beta");
    await page.reply(listUrl, list(alpha,beta));
    page.click('[data-connection-id="beta-metrics"]');
    await page.reply(detailUrl(beta), beta);
    await page.reply(impactUrl(beta), {artifacts:[], can_delete:false});
    page.scope("alpha");
    await page.reply(listUrl, list(alpha,beta));
    page.click('[data-connection-id="alpha-metrics"]');
    await page.reply(detailUrl(alpha), alpha);
    await page.reply(impactUrl(alpha), {artifacts:[], can_delete:true});
    assert.equal(page.query("#conn-delete").disabled, true);
    await page.reply(impactUrl(alpha), {artifacts:[], can_delete:false});
    assert.equal(page.query("#conn-delete").disabled, true);

    page.query("#conn-form").dispatchEvent(new page.window.Event("submit", {bubbles:true, cancelable:true}));
    page.scope("beta");
    await page.reply(listUrl, list(alpha,beta));
    page.click("#conn-new");
    await page.reply(detailUrl(alpha), {...alpha, version:2}, "PATCH");
    assert.equal(page.query("#conn-title").textContent, "New connection");
    assert.equal(page.query("#conn-org").value, "beta");
    assert.equal(page.query("#conn-status").textContent, "");
  } finally {
    page.dispose();
  }
});
