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
    queryAll: selector => [...documentInFrame.querySelectorAll(selector)],
    run(script) { window.eval(script); },
    dispose() { frame.remove(); },
    async reply(url, body, method) {
      const index = pending.findIndex(request => request.url === url && (!method || (request.options?.method || 'GET') === method));
      assert.ok(index >= 0, "Expected pending request for " + url);
      pending.splice(index, 1)[0].resolve({ok:true, status:200, json:async () => body});
      await tick();
    },
    async fail(url, body, method) {
      const index = pending.findIndex(request => request.url === url && (!method || (request.options?.method || 'GET') === method));
      assert.ok(index >= 0, "Expected pending request for " + url);
      pending.splice(index, 1)[0].resolve({ok:false, status:400, json:async () => body});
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
function orgDetail(org) {
  const kinds = ["domain", "email", "category"];
  return `<article data-org-detail="${org}">
      <span data-org-display-label>${org}</span>
      <span class="org-profile-mark" data-auto-color="#123456" style="--profile-color:#123456"></span>
      <span data-org-key-count>0</span><span data-org-webhook-count>0</span>
      <button class="org-label-edit" type="button"></button>
      <dialog class="org-label-dialog" id="org-label-dialog-${org}">
        <form class="org-label-form"><input name="label" value="${org}"><p role="status"></p><button type="submit"></button></form>
      </dialog>
      ${kinds.map(kind => `<div class="org-disclosure"><div class="chips" data-values-summary></div></div>
      <dialog class="org-values-dialog" id="org-${kind}-dialog-${org}"><p class="detail-kicker">${org}</p>
        <div class="chips" data-kind="${kind}"><form class="chip-add" data-kind="${kind}"><input><button type="submit"></button></form></div>
        <p role="status"></p></dialog>`).join("")}
      <section class="org-settings-forms"><p class="inline-status"></p></section>
      <section class="profile-color">
        <button class="org-preset" type="button" data-org-color="#112233"></button>
        <button class="org-preset" type="button" data-org-color="#445566"></button>
        <form class="org-color"><input type="color" class="oc-swatch" value="#356b9f"><input class="oc-hex" value=""><button type="submit"></button></form>
        <p class="profile-color-status"></p>
      </section>
    </article>`;
}

function settingsFixture(orgs) {
  return `<main id="settings-content">
    <h1 id="settings-heading"></h1><aside id="settings-directory-slot"></aside>
    <strong id="active-key-total"></strong><strong id="webhook-total">0</strong><strong id="revoked-key-total"></strong><small id="key-result-count"></small>
    <button data-settings-org-picker id="picker"><span data-settings-org-name></span></button>
    <dialog id="settings-org-dialog"><header class="settings-dialog-header"></header><div id="settings-org-directory"><input id="org-search"><button id="new-org-trigger"></button>
      <div id="org-list">${orgs.map(org => `<button data-org-select="${org}" data-org-label="${org}"><span class="directory-mark"></span><span class="directory-name"><strong>${org}</strong></span><span data-directory-key-count></span><b></b></button>`).join("")}
        <p id="org-no-match" hidden></p>
      </div></div>
    </dialog>
    ${tabs.map(tab => `<button data-admin-tab="${tab}" id="settings-tab-${tab}">${tab}</button>
      <section id="${tab}-workspace" data-workspace="${tab}"></section>`).join("")}
    <div id="org-details">${orgs.map(org => orgDetail(org)).join("")}
      <dialog id="org-create-dialog"><section id="new-org-detail" hidden>
        <button id="org-new-close" type="button"></button>
        <form id="org-new"><input id="o-name"><button id="org-new-cancel" type="button"></button></form>
      </section></dialog><section id="no-org-detail" hidden></section>
    </div>
    <input id="key-search"><select id="key-status-filter"><option value="all">All</option></select>
    <input type="checkbox" id="key-all-organizations">
    <table><tbody id="keys">${orgs.map(org => `<tr data-id="${org}-key" data-org="${org}" data-owner="" data-created="2026-01-02" data-status="active" data-search="${org}-key ${org} author"><td><strong class="key-label">${org} key</strong><span class="key-role">author</span></td><td class="key-owner"><span class="key-owner-value"><span class="dim">Not assigned</span></span></td><td class="status"></td><td><button class="key-edit" type="button">Manage</button><button class="revoke" type="button">Revoke</button></td></tr>`).join("")}
        <tr id="key-empty"></tr>
    </tbody></table>
    <button id="open-key-issue"></button>
    <dialog id="key-issue-dialog"><section id="key-issue" hidden>
      <form id="key-form"><input id="name"><select id="org"><option value=""></option>${orgs.map(org => `<option>${org}</option>`).join("")}</select><input id="label"><select id="role"><option value="author">Author</option><option value="reader">Reader</option><option value="collaborator">Collaborator</option></select><button id="gen" type="submit"></button></form>
      <p id="err" role="alert"></p>
      <div id="reveal"><span id="secret"></span><span id="usage"></span><p id="copy-guidance"></p></div>
      <button id="key-issue-close" type="button"></button>
    </section></dialog>
    <div id="key-owner-records">${orgs.map(org => `<article class="owner-record" data-key-owner-id="${org}-key" data-key-org="${org}"><div><strong>${org}-key</strong></div><form class="owner-form"><input value=""><button type="submit"></button></form><p class="owner-current"></p><button class="backfill-preview" type="button"></button><div class="backfill-result" hidden><strong class="backfill-count"></strong><button class="backfill-confirm" type="button" hidden></button><button class="backfill-cancel" type="button"></button></div><p class="inline-status"></p></article>`).join("")}</div><div id="no-notification-detail"></div>
    <button id="open-webhook-add" type="button"></button>
    <div id="notification-panels">${orgs.map(org => `
      <section data-notification-org="${org}">
        <p class="webhook-empty">No delivery destinations configured.</p>
        <dialog class="webhook-add-dialog" id="webhook-add-dialog-${org}">
          <form class="webhook-add" id="webhook-add-${org}" hidden><input name="label"><input name="url"><input type="checkbox" value="published" checked><input type="checkbox" value="updated" checked><button type="submit"></button></form>
        </dialog>
        <p class="inline-status webhook-status" role="status"></p>
      </section>`).join("")}${orgs.map(org => `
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

function closeDialog(dialog) {
  const closed = new Promise(resolve => dialog.addEventListener("close", resolve, {once:true}));
  dialog.close();
  return closed;
}
function submitForm(page, selector) {
  page.query(selector).dispatchEvent(new page.window.Event("submit", {bubbles:true, cancelable:true}));
}
function detail(page, org) { return page.query(`[data-org-detail="${org}"]`); }
function chipCount(page, org, kind) {
  return page.queryAll(`[data-org-detail="${org}"] .chips[data-kind="${kind}"] .chip`).length;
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

// Slow-save tests: a save stays editable, and its answer must not discard
// text typed while the request was in flight.

test("a slow chip-add save keeps the next value typed in the meantime", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  const cases = [
    ["domain", "/settings/orgs/alpha/domains", {domain: "first.example"}, "first.example", "second.example"],
    ["email", "/settings/orgs/alpha/emails", {email: "first@example.com"}, "first@example.com", "second@example.com"],
    ["category", "/settings/orgs/alpha/categories", {name: "First"}, "First", "Second"]
  ];
  try {
    page.run(settingsScript);
    for (const [kind, url, body, first, next] of cases) {
      const form = detail(page, "alpha").querySelector(`.chip-add[data-kind="${kind}"]`);
      const input = form.querySelector("input");
      input.value = first;
      submitForm(page, `.chips[data-kind="${kind}"] .chip-add`);
      input.value = next;
      await page.reply(url, body, "POST");
      assert.equal(input.value, next, kind + " keeps typed text");
      assert.equal(chipCount(page, "alpha", kind), 1, kind + " chip added");
      assert.equal(form.closest("dialog").querySelector("[role='status']").textContent, "Saved.");
    }
  } finally { page.dispose(); }
});

test("an untouched chip-add field is cleared and takes the server-normalized value", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const form = detail(page, "alpha").querySelector('.chip-add[data-kind="domain"]');
    const input = form.querySelector("input");
    input.value = "  EXAMPLE.COM ";
    submitForm(page, '.chips[data-kind="domain"] .chip-add');
    await page.reply("/settings/orgs/alpha/domains", {domain: "example.com"}, "POST");
    assert.equal(input.value, "");
    assert.equal(chipCount(page, "alpha", "domain"), 1);
    assert.equal(detail(page, "alpha").querySelector('.chip[data-kind="domain"] .chip-value').textContent, "example.com");
  } finally { page.dispose(); }
});

test("a failed chip-add save keeps the text and shows the error", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const form = detail(page, "alpha").querySelector('.chip-add[data-kind="category"]');
    const input = form.querySelector("input");
    input.value = "Keep me";
    submitForm(page, '.chips[data-kind="category"] .chip-add');
    await page.fail("/settings/orgs/alpha/categories", {error: "Nope."}, "POST");
    assert.equal(input.value, "Keep me");
    assert.equal(form.closest("dialog").querySelector("[role='status']").textContent, "Nope.");
    assert.equal(chipCount(page, "alpha", "category"), 0);
  } finally { page.dispose(); }
});

test("a slow organization label save keeps text typed after closing and reopening", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const card = detail(page, "alpha");
    page.click('[data-org-detail="alpha"] .org-label-edit');
    const dialog = card.querySelector(".org-label-dialog");
    assert.equal(dialog.open, true);
    const input = dialog.querySelector('input[name="label"]');
    input.value = "Alpha New";
    submitForm(page, ".org-label-form");
    dialog.close();
    page.click('[data-org-detail="alpha"] .org-label-edit');
    assert.equal(dialog.open, true);
    input.value = "Second label";
    await page.reply("/settings/orgs/alpha", {name: "alpha", label: "Alpha New"}, "PATCH");
    assert.equal(input.value, "Second label");
    assert.equal(dialog.open, true);
    assert.equal(card.querySelector("[data-org-display-label]").textContent, "Alpha New");
  } finally { page.dispose(); }
});

test("a slow organization label save keeps text typed while the dialog stays open", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const card = detail(page, "alpha");
    page.click('[data-org-detail="alpha"] .org-label-edit');
    const dialog = card.querySelector(".org-label-dialog");
    const input = dialog.querySelector('input[name="label"]');
    input.value = "Alpha New";
    submitForm(page, ".org-label-form");
    input.value = "Changed again";
    await page.reply("/settings/orgs/alpha", {name: "alpha", label: "alpha new"}, "PATCH");
    assert.equal(input.value, "Changed again");
    assert.equal(dialog.open, true);
    assert.equal(input.defaultValue, "alpha new");
    assert.equal(dialog.querySelector('[role="status"]').textContent, "Organization details saved.");
  } finally { page.dispose(); }
});

test("an untouched organization label takes the normalized server value and closes", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const card = detail(page, "alpha");
    page.click('[data-org-detail="alpha"] .org-label-edit');
    const dialog = card.querySelector(".org-label-dialog");
    const input = dialog.querySelector('input[name="label"]');
    input.value = "  Alpha New  ";
    submitForm(page, ".org-label-form");
    await page.reply("/settings/orgs/alpha", {name: "alpha", label: "alpha new"}, "PATCH");
    assert.equal(input.value, "alpha new");
    assert.equal(dialog.open, false);
  } finally { page.dispose(); }
});

test("a slow key editor save keeps a relabeled label but updates untouched fields", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    const editor = page.query(".key-edit-dialog");
    assert.ok(editor);
    const form = editor.querySelector(".key-edit-form");
    form.elements.label.value = "First";
    form.elements.role.value = "reader";
    submitForm(page, ".key-edit-form");
    form.elements.label.value = "Second";
    await page.reply("/settings/keys/alpha-key", {label: "First", role: "reader", ownerEmail: "owner@example.com"}, "PATCH");
    assert.equal(form.elements.label.value, "Second");
    assert.equal(form.elements.role.value, "reader");
    assert.equal(form.elements.ownerEmail.value, "owner@example.com");
    assert.equal(page.query('#keys tr[data-id="alpha-key"] .key-label').textContent, "First");
  } finally { page.dispose(); }
});

test("an untouched key editor takes server values and a failed save keeps its text", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    const form = page.query(".key-edit-form");
    form.elements.label.value = "  Trimmed  ";
    submitForm(page, ".key-edit-form");
    await page.reply("/settings/keys/alpha-key", {label: "Trimmed", role: "author", ownerEmail: ""}, "PATCH");
    assert.equal(form.elements.label.value, "Trimmed");
    form.elements.label.value = "Keep me";
    submitForm(page, ".key-edit-form");
    await page.fail("/settings/keys/alpha-key", {error: "Nope."}, "PATCH");
    assert.equal(form.elements.label.value, "Keep me");
    assert.equal(form.querySelector(".key-edit-status").textContent, "Nope.");
  } finally { page.dispose(); }
});

test("a slow key editor save in a reopened editor keeps its typed label", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    const first = page.query(".key-edit-form");
    first.elements.label.value = "First";
    submitForm(page, ".key-edit-form");
    page.click(".key-edit-cancel");
    assert.equal(page.query(".key-edit-dialog"), null);
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    const second = page.query(".key-edit-form");
    second.elements.label.value = "Reopened label";
    await page.reply("/settings/keys/alpha-key", {label: "First", role: "author", ownerEmail: ""}, "PATCH");
    assert.equal(second.elements.label.value, "Reopened label");
    assert.equal(page.query('#keys tr[data-id="alpha-key"] .key-label').textContent, "First");
  } finally { page.dispose(); }
});

test("a slow owner-form save keeps a new owner and updates the untouched editor field", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    const editor = page.query(".key-edit-dialog");
    const card = editor.querySelector(".owner-record");
    const input = card.querySelector(".owner-form input");
    input.value = "first@example.com";
    submitForm(page, ".key-edit-dialog .owner-form");
    input.value = "second@example.com";
    await page.reply("/settings/keys/alpha-key/owner", {ownerEmail: "first@example.com"}, "POST");
    assert.equal(input.value, "second@example.com");
    assert.equal(editor.querySelector('.key-edit-form input[name="ownerEmail"]').value, "first@example.com");
    assert.equal(page.query('#keys tr[data-id="alpha-key"]').dataset.owner, "first@example.com");
  } finally { page.dispose(); }
});

test("a slow color save keeps a color typed in the meantime", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const card = detail(page, "alpha");
    const hex = card.querySelector(".oc-hex");
    const picker = card.querySelector(".oc-swatch");
    hex.value = "#112233";
    submitForm(page, ".org-color");
    page.change('[data-org-detail="alpha"] .oc-hex', "#445566");
    await page.reply("/settings/orgs/alpha/color", {color: "#112233"}, "POST");
    assert.equal(hex.value, "#445566");
    assert.equal(picker.value, "#445566");
    assert.equal(card.querySelector('[data-org-color="#112233"]').getAttribute("aria-pressed"), "true");
  } finally { page.dispose(); }
});

test("an untouched preset color takes the server value and a failed save keeps the hex", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const card = detail(page, "alpha");
    page.click('[data-org-detail="alpha"] [data-org-color="#112233"]');
    await page.reply("/settings/orgs/alpha/color", {color: "#112233"}, "POST");
    assert.equal(card.querySelector(".oc-hex").value, "#112233");
    card.querySelector(".oc-hex").value = "Keep me";
    submitForm(page, ".org-color");
    await page.fail("/settings/orgs/alpha/color", {error: "Nope."}, "POST");
    assert.equal(card.querySelector(".oc-hex").value, "Keep me");
  } finally { page.dispose(); }
});

test("a preset replaces a color that was typed and saved before", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const card = detail(page, "alpha");
    page.change('[data-org-detail="alpha"] .oc-hex', "#445566");
    submitForm(page, ".org-color");
    await page.reply("/settings/orgs/alpha/color", {color: "#445566"}, "POST");
    page.click('[data-org-detail="alpha"] [data-org-color="#112233"]');
    await page.reply("/settings/orgs/alpha/color", {color: "#112233"}, "POST");
    assert.equal(card.querySelector(".oc-hex").value, "#112233");
    assert.equal(card.querySelector(".oc-swatch").value, "#112233");
  } finally { page.dispose(); }
});

test("a slow key editor save does not report in the editor of another key", async () => {
  const page = await sandbox(settingsFixture(["alpha", "beta"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.change("#key-all-organizations", "on", "change");
    page.query("#key-all-organizations").checked = true;
    page.change("#key-search", "");
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    page.query(".key-edit-form").elements.label.value = "First";
    submitForm(page, ".key-edit-form");
    page.click('#keys tr[data-id="beta-key"] .key-edit');
    await page.reply("/settings/keys/alpha-key", {label: "First", role: "author", ownerEmail: ""}, "PATCH");
    assert.equal(page.query(".key-edit-status").textContent, "");
    assert.equal(page.query(".key-edit-form").elements.label.value, "beta key");
  } finally { page.dispose(); }
});

test("an owner saved in the key editor replaces one saved in the owner form", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    const editor = page.query(".key-edit-dialog");
    const owner = editor.querySelector(".owner-form input");
    owner.value = "first@example.com";
    submitForm(page, ".key-edit-dialog .owner-form");
    await page.reply("/settings/keys/alpha-key/owner", {ownerEmail: "first@example.com"}, "POST");
    editor.querySelector(".key-edit-form").elements.ownerEmail.value = "second@example.com";
    submitForm(page, ".key-edit-form");
    await page.reply("/settings/keys/alpha-key", {label: "alpha key", role: "author", ownerEmail: "second@example.com"}, "PATCH");
    assert.equal(owner.value, "second@example.com");
  } finally { page.dispose(); }
});

test("a slow webhook-add save leaves a reopened form alone before anything is typed", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=notifications&org=alpha");
  try {
    page.run(settingsScript);
    page.click("#open-webhook-add");
    const dialog = page.query("#webhook-add-dialog-alpha");
    const form = dialog.querySelector(".webhook-add");
    form.elements.url.value = "https://example.test/first";
    submitForm(page, ".webhook-add");
    await closeDialog(dialog);
    page.click("#open-webhook-add");
    assert.equal(form.elements.url.value, "");
    await page.reply("/settings/orgs/alpha/webhooks", {id: "wh1", label: "", url: "https://example.test/first", events: ["published"], paused: false}, "POST");
    assert.equal(dialog.open, true);
    assert.equal(form.hidden, false);
  } finally { page.dispose(); }
});

test("a slow webhook-add save keeps a second webhook typed after reopening", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=notifications&org=alpha");
  try {
    page.run(settingsScript);
    page.click("#open-webhook-add");
    const dialog = page.query("#webhook-add-dialog-alpha");
    const form = dialog.querySelector(".webhook-add");
    assert.equal(dialog.open, true);
    form.elements.url.value = "https://example.test/first";
    form.elements.label.value = "First";
    submitForm(page, ".webhook-add");
    await closeDialog(dialog);
    page.click("#open-webhook-add");
    assert.equal(dialog.open, true);
    form.elements.url.value = "https://example.test/second";
    form.elements.label.value = "Second";
    await page.reply("/settings/orgs/alpha/webhooks", {id: "wh1", label: "First", url: "https://example.test/first", events: ["published", "updated"], paused: false}, "POST");
    assert.equal(dialog.open, true);
    assert.equal(form.elements.url.value, "https://example.test/second");
    assert.equal(form.elements.label.value, "Second");
    assert.ok(page.query('[data-notification-org="alpha"] .webhook'));
    assert.equal(page.query("#webhook-total").textContent, "1");
  } finally { page.dispose(); }
});

test("an untouched webhook-add form is cleared and closed and a failed save keeps it", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=notifications&org=alpha");
  try {
    page.run(settingsScript);
    page.click("#open-webhook-add");
    const dialog = page.query("#webhook-add-dialog-alpha");
    const form = dialog.querySelector(".webhook-add");
    form.elements.url.value = "https://example.test/first";
    submitForm(page, ".webhook-add");
    await page.reply("/settings/orgs/alpha/webhooks", {id: "wh1", label: "", url: "https://example.test/first", events: ["published"], paused: false}, "POST");
    assert.equal(form.elements.url.value, "");
    assert.equal(dialog.open, false);
    page.click("#open-webhook-add");
    form.elements.url.value = "https://example.test/keep";
    submitForm(page, ".webhook-add");
    await page.fail("/settings/orgs/alpha/webhooks", {error: "Nope."}, "POST");
    assert.equal(form.elements.url.value, "https://example.test/keep");
    assert.equal(dialog.open, true);
  } finally { page.dispose(); }
});

test("a slow new-key save keeps a new name typed in the meantime", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click("#open-key-issue");
    page.query("#name").value = "first-key";
    page.query("#org").value = "alpha";
    page.query("#label").value = "First";
    submitForm(page, "#key-form");
    page.query("#name").value = "second-key";
    await page.reply("/settings/keys", {clientId: "first-key", org: "alpha", label: "First", role: "author", ownerEmail: "", secret: "synthetic-secret", created_at: "2026-01-02T00:00:00Z"}, "POST");
    assert.equal(page.query("#name").value, "second-key");
    assert.equal(page.query("#secret").textContent, "synthetic-secret");
    assert.ok(page.query('#keys tr[data-id="first-key"]'));
  } finally { page.dispose(); }
});

test("closing a new-key dialog before the answer hides the secret and keeps the form", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click("#open-key-issue");
    page.query("#name").value = "first-key";
    page.query("#org").value = "alpha";
    submitForm(page, "#key-form");
    page.click("#key-issue-close");
    await page.reply("/settings/keys", {clientId: "first-key", org: "alpha", label: "", role: "author", ownerEmail: "", secret: "synthetic-secret", created_at: "2026-01-02T00:00:00Z"}, "POST");
    assert.equal(page.query("#secret").textContent, "");
    assert.equal(page.query("#name").value, "first-key");
  } finally { page.dispose(); }
});

async function loadDiscord(page) {
  await page.reply("/settings/orgs/alpha/discord-threading", {credential: "missing", enabled: false}, "GET");
  await page.reply("/settings/orgs/alpha/discord-discussion", {configured: false}, "GET");
}

test("a slow Discord credential save keeps a toggled policy and a new token draft", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=notifications&org=alpha");
  const panel = '[data-discussion-org="alpha"]';
  try {
    page.run(settingsScript);
    await loadDiscord(page);
    const form = page.query(panel + " .discussion-config");
    form.elements.botToken.value = "new-token";
    form.elements.enabled.checked = true;
    submitForm(page, panel + " .discussion-config");
    assert.equal(form.elements.botToken.value, "");
    form.elements.enabled.checked = false;
    form.elements.botToken.value = "second-draft";
    await page.reply("/settings/orgs/alpha/discord-threading", {credential: "configured", enabled: true}, "PUT");
    assert.equal(form.elements.enabled.checked, false);
    assert.equal(form.elements.botToken.value, "second-draft");
    assert.equal(page.query(panel + " [data-discussion-connection]").textContent, "Organization credential configured.");
  } finally { page.dispose(); }
});

test("a slow Discord destination save keeps a label and selection changed in the meantime", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=notifications&org=alpha");
  const panel = '[data-discussion-org="alpha"]';
  try {
    page.run(settingsScript);
    await loadDiscord(page);
    const form = page.query(panel + " .discussion-destination-config");
    form.elements.webhookId.value = "one";
    form.elements.label.value = "First label";
    submitForm(page, panel + " .discussion-destination-config");
    form.elements.webhookId.value = "";
    form.elements.label.value = "Second label";
    await page.reply("/settings/orgs/alpha/discord-discussion", {configured: true, strategy: "notification_thread", webhookId: "one", label: "First label", destination: "Discord channel 12"}, "PUT");
    assert.equal(form.elements.label.value, "Second label");
    assert.equal(form.elements.webhookId.value, "");
  } finally { page.dispose(); }
});

test("an untouched Discord destination takes the server values", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=notifications&org=alpha");
  const panel = '[data-discussion-org="alpha"]';
  try {
    page.run(settingsScript);
    await loadDiscord(page);
    const form = page.query(panel + " .discussion-destination-config");
    form.elements.webhookId.value = "one";
    form.elements.label.value = "First label";
    submitForm(page, panel + " .discussion-destination-config");
    await page.reply("/settings/orgs/alpha/discord-discussion", {configured: true, strategy: "notification_thread", webhookId: "one", label: "Saved label", destination: "Discord channel 12"}, "PUT");
    assert.equal(form.elements.label.value, "Saved label");
    assert.equal(form.elements.webhookId.value, "one");
  } finally { page.dispose(); }
});

test("switching tabs still resets an open key editor", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    assert.ok(page.query(".key-edit-dialog"));
    await page.hash("tab=organizations&org=alpha");
    assert.equal(page.query(".key-edit-dialog"), null);
  } finally { page.dispose(); }
});

// #269: re-adding an existing category shows one chip, compared by the
// server-returned (normalized) value.

test("adding the same category twice shows one chip and removing it removes it", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const form = detail(page, "alpha").querySelector('.chip-add[data-kind="category"]');
    const input = form.querySelector("input");
    input.value = "Reports";
    submitForm(page, '.chips[data-kind="category"] .chip-add');
    await page.reply("/settings/orgs/alpha/categories", {name: "Reports"}, "POST");
    assert.equal(chipCount(page, "alpha", "category"), 1);
    input.value = "  Reports  ";
    submitForm(page, '.chips[data-kind="category"] .chip-add');
    await page.reply("/settings/orgs/alpha/categories", {name: "Reports"}, "POST");
    assert.equal(chipCount(page, "alpha", "category"), 1);
    assert.equal(input.value, "");
    assert.equal(form.closest("dialog").querySelector("[role='status']").textContent, "Saved.");
    page.click('[data-org-detail="alpha"] .chips[data-kind="category"] .chip-x');
    await page.reply("/settings/orgs/alpha/categories", {removed: true}, "DELETE");
    assert.equal(chipCount(page, "alpha", "category"), 0);
  } finally { page.dispose(); }
});

test("adding a duplicate category with quotes compares the server-returned value", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  const name = `O'Brien "Reports"`;
  try {
    page.run(settingsScript);
    const form = detail(page, "alpha").querySelector('.chip-add[data-kind="category"]');
    const input = form.querySelector("input");
    input.value = name;
    submitForm(page, '.chips[data-kind="category"] .chip-add');
    await page.reply("/settings/orgs/alpha/categories", {name}, "POST");
    assert.equal(chipCount(page, "alpha", "category"), 1);
    input.value = name;
    submitForm(page, '.chips[data-kind="category"] .chip-add');
    await page.reply("/settings/orgs/alpha/categories", {name}, "POST");
    assert.equal(chipCount(page, "alpha", "category"), 1);
    assert.equal(detail(page, "alpha").querySelector('.chips[data-kind="category"] .chip-value').textContent, name);
  } finally { page.dispose(); }
});

test("adding a category the server normalizes to an existing one shows one chip", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=organizations&org=alpha");
  try {
    page.run(settingsScript);
    const form = detail(page, "alpha").querySelector('.chip-add[data-kind="category"]');
    const input = form.querySelector("input");
    input.value = "  design   docs  ";
    submitForm(page, '.chips[data-kind="category"] .chip-add');
    await page.reply("/settings/orgs/alpha/categories", {name: "design docs"}, "POST");
    assert.equal(chipCount(page, "alpha", "category"), 1);
    input.value = "design docs";
    submitForm(page, '.chips[data-kind="category"] .chip-add');
    await page.reply("/settings/orgs/alpha/categories", {name: "design docs"}, "POST");
    assert.equal(chipCount(page, "alpha", "category"), 1);
    assert.equal(input.value, "");
  } finally { page.dispose(); }
});

test("an untouched reopened key editor takes the saved label", async () => {
  const page = await sandbox(settingsFixture(["alpha"]), "tab=keys&org=alpha");
  try {
    page.run(settingsScript);
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    const first = page.query(".key-edit-form");
    first.elements.label.value = "First";
    submitForm(page, ".key-edit-form");
    page.click(".key-edit-cancel");
    page.click('#keys tr[data-id="alpha-key"] .key-edit');
    const second = page.query(".key-edit-form");
    await page.reply("/settings/keys/alpha-key", {label: "First", role: "author", ownerEmail: ""}, "PATCH");
    assert.equal(second.elements.label.value, "First");
  } finally { page.dispose(); }
});
