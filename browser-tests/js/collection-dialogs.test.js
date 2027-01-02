import { test, assert, readText } from "./harness.js";

const script = await readText("assets/collections.js");

async function withRail(run) {
  const frame = document.createElement("iframe");
  frame.src = "/__harness__/blank.html";
  const loaded = new Promise(resolve => frame.addEventListener("load", resolve, { once: true }));
  document.body.append(frame);
  await loaded;
  try {
    const win = frame.contentWindow;
    win.document.body.innerHTML = `<a data-ui="nav-artifacts" href="/">All artifacts</a>
      <div id="collection-config" data-viewer-admin="1"></div>
      <div id="workspace-folders"><button id="collection-rail-create" hidden>New folder</button>
        <div id="collection-rail-rows"></div></div>
      <button id="collection-title-edit" hidden>Edit folder</button>
      <section id="collection-surface" hidden><p class="collection-status" role="status"></p></section>
      <button id="after-shelf">After shelf</button>`;
    win.history.replaceState(null, "", "/?org=alpha");
    let org = "alpha";
    let predicate = null;
    const requests = [];
    win.fetch = (url, options) => new Promise(resolve => requests.push({ url, options, resolve }));
    win.ArtifactPortal = {
      getLibraryState: () => ({ org }),
      setArtifactLayout() {},
      saveLibraryState() {},
      setCollectionScope: next => {
        predicate = next;
        win.document.dispatchEvent(new win.CustomEvent("collections:filters-changed"));
      },
    };
    win.eval(script);
    const doc = win.document;
    await run({
      win, requests,
      rows: () => Array.from(doc.querySelectorAll("[data-rail-folder]")),
      create: doc.querySelector("#collection-rail-create"),
      matches: id => !predicate || predicate(id),
      setOrg: next => {
        org = next;
        doc.dispatchEvent(new win.CustomEvent("collections:filters-changed"));
      },
    });
  } finally {
    frame.remove();
  }
}

async function project(request, collections, uncollectedCount = 0, preferences) {
  const body = { collections, uncollectedCount };
  if (preferences !== undefined) body.preferences = preferences;
  request.resolve({ ok: true, json: async () => body });
  await new Promise(resolve => setTimeout(resolve, 0));
}

async function flush() {
  await new Promise(resolve => setTimeout(resolve, 0));
}

// A save starts 180 ms after the last change.
async function waitForSave() {
  await new Promise(resolve => setTimeout(resolve, 220));
}

async function resolveSave(request, preferences) {
  request.resolve({ ok: true, json: async () => ({ preferences }) });
  await flush();
}

async function failSave(request, message) {
  request.resolve({ ok: false, json: async () => ({ message }) });
  await flush();
}

function makePreferences(ids, { collapsed = [], order = ids, view = "ribbons", previewSize = "compact" } = {}) {
  return {
    view,
    previewSize,
    artifactLayout: "grid",
    collectionOrderByOrg: { alpha: order.slice() },
    collapsedCollectionIdsByOrg: { alpha: collapsed.slice() },
  };
}

function folders(ids) {
  return ids.map(id => ({ id, org: "alpha", name: id[0].toUpperCase() + id.slice(1) }));
}

async function loadRibbons({ win, requests }, ids) {
  await project(requests[0], folders(ids), 0, makePreferences(ids));
  win.ArtifactCollections.setView("ribbons");
  await waitForSave();
  const save = requests[1];
  assert.equal(save.url, "/gallery/preferences");
  assert.equal(save.options.method, "PUT");
  assert.deepEqual(JSON.parse(save.options.body), makePreferences(ids));
  await resolveSave(save, makePreferences(ids));
}

function ribbonOrder(doc) {
  return Array.from(doc.querySelectorAll("[data-ribbon-id]"), element => element.dataset.ribbonId);
}

function isCollapsed(doc, id) {
  const ribbon = doc.querySelector(`[data-ribbon-id="${id}"]`);
  assert.ok(ribbon, `ribbon for ${id} should be rendered`);
  return ribbon.classList.contains("is-collapsed");
}

function clickRibbon(doc, id, selector) {
  doc.querySelector(`[data-ribbon-id="${id}"] ${selector}`).click();
}


function addCards(doc, ids) {
  const cards = ids.map(id => `<div class="card" data-id="${id}" data-org="alpha"><span class="card-title">${id}</span><input type="checkbox" data-collection-select="${id}"></div>`);
  doc.body.insertAdjacentHTML("beforeend", `<div id="library-controls"></div><div id="artifact-grid">${cards.join("")}</div>`);
}

function selectArtifact(doc, id) {
  doc.querySelector(`[data-collection-select="${id}"]`).click();
}

function selectionBar(doc) {
  return doc.querySelector("#collection-selection");
}

// #271: a failed folder save must reach the status line when its dialog is closed.

function insertEditorTemplate(doc) {
  doc.body.insertAdjacentHTML("beforeend", `<template id="folder-editor-template"><form class="folder-editor" method="dialog"><h2>New folder</h2><label>Organization<select name="org" required><option value="">Choose an organization…</option></select></label><label>Folder name<input name="name" required></label><label>Description<textarea name="description"></textarea></label><label>Cover artifact<select name="coverArtifactId"><option value="">Automatic</option></select></label><label><input type="radio" name="color" value="#e4d3b4" checked>Sand</label><p class="category-error" role="alert"></p><button type="button" class="collection-delete-folder" hidden>Delete folder</button><button type="button" data-dialog-close>Cancel</button><button type="submit" value="create">Create folder</button></form></template>`);
}

function editorDialog(doc) {
  const dialog = doc.querySelector("dialog.collection-create-dialog");
  assert.ok(dialog && dialog.open, "folder editor should be open");
  return dialog;
}

async function openCreateEditor({ win, requests }) {
  const doc = win.document;
  insertEditorTemplate(doc);
  win.ArtifactWorkspace = { setupFolderEditor: () => () => {} };
  await project(requests[0], []);
  doc.querySelector("#collection-rail-create").click();
  const dialog = editorDialog(doc);
  dialog.querySelector('input[name="name"]').value = "Duplicate";
  dialog.querySelector('button[type="submit"]').click();
  assert.equal(requests[1].options.method, "POST");
  return dialog;
}

async function openEditEditor({ win, requests }, folder) {
  const doc = win.document;
  insertEditorTemplate(doc);
  win.ArtifactWorkspace = { setupFolderEditor: () => () => {} };
  await project(requests[0], [folder]);
  win.ArtifactCollections.setScope(folder.id);
  doc.querySelector("#collection-title-edit").click();
  const dialog = editorDialog(doc);
  assert.equal(dialog.querySelector("h2").textContent, "Edit folder");
  dialog.querySelector('input[name="name"]').value = "Duplicate";
  dialog.querySelector('button[type="submit"]').click();
  assert.equal(requests[1].options.method, "PATCH");
  return dialog;
}

test("a failed folder creation shows the error in the status line when the dialog is closed", async () => {
  await withRail(async context => {
    const { doc } = { doc: context.win.document };
    const dialog = await openCreateEditor(context);
    dialog.querySelector("[data-dialog-close]").click();
    assert.equal(dialog.open, false);
    context.requests[1].resolve({ ok: false, json: async () => ({ message: "A folder with that name already exists" }) });
    await flush();
    const status = doc.querySelector(".collection-status");
    assert.match(status.textContent, /already exists/);
    assert.equal(status.dataset.kind, "error");
  });
});

test("a failed folder creation stays in the dialog while it is open", async () => {
  await withRail(async context => {
    const { doc } = { doc: context.win.document };
    const dialog = await openCreateEditor(context);
    context.requests[1].resolve({ ok: false, json: async () => ({ message: "A folder with that name already exists" }) });
    await flush();
    assert.equal(dialog.open, true);
    assert.match(dialog.querySelector(".category-error").textContent, /already exists/);
    assert.doesNotMatch(doc.querySelector(".collection-status").textContent, /already exists/);
    assert.equal(dialog.querySelector('button[type="submit"]').disabled, false);
  });
});

test("a failed folder edit shows the error in the status line when the dialog is closed", async () => {
  await withRail(async context => {
    const { doc } = { doc: context.win.document };
    const dialog = await openEditEditor(context, { id: "notes", org: "alpha", name: "Notes", editable: true, artifactIds: [] });
    dialog.querySelector("[data-dialog-close]").click();
    assert.equal(dialog.open, false);
    context.requests[1].resolve({ ok: false, json: async () => ({ message: "A folder with that name already exists" }) });
    await flush();
    const status = doc.querySelector(".collection-status");
    assert.match(status.textContent, /already exists/);
    assert.equal(status.dataset.kind, "error");
  });
});

test("a failed folder edit stays in the dialog while it is open", async () => {
  await withRail(async context => {
    const { doc } = { doc: context.win.document };
    const dialog = await openEditEditor(context, { id: "notes", org: "alpha", name: "Notes", editable: true, artifactIds: [] });
    context.requests[1].resolve({ ok: false, json: async () => ({ message: "A folder with that name already exists" }) });
    await flush();
    assert.equal(dialog.open, true);
    assert.match(dialog.querySelector(".category-error").textContent, /already exists/);
    assert.doesNotMatch(doc.querySelector(".collection-status").textContent, /already exists/);
  });
});

async function openDeleteDialog(context, closeBeforeAnswer) {
  const { doc } = { doc: context.win.document };
  const folder = { id: "notes", org: "alpha", name: "Notes", editable: true, artifactIds: [] };
  insertEditorTemplate(doc);
  context.win.ArtifactWorkspace = { setupFolderEditor: () => () => {} };
  await project(context.requests[0], [folder]);
  context.win.ArtifactCollections.setScope(folder.id);
  doc.querySelector("#collection-title-edit").click();
  const editor = editorDialog(doc);
  editor.querySelector(".collection-delete-folder").click();
  const dialog = doc.querySelector("dialog.collection-delete-dialog");
  assert.ok(dialog && dialog.open, "delete dialog should be open");
  dialog.querySelector('button[value="delete"]').click();
  assert.equal(context.requests[1].options.method, "DELETE");
  if (closeBeforeAnswer) dialog.querySelector('.category-actions [data-dialog-close]').click();
  return { doc, editor, dialog };
}

test("a failed folder deletion shows the error in the status line when its dialog is closed", async () => {
  await withRail(async context => {
    const { doc, editor, dialog } = await openDeleteDialog(context, true);
    assert.equal(dialog.open, false);
    context.requests[1].resolve({ ok: false, json: async () => ({ message: "Folder delete unavailable" }) });
    await flush();
    const status = doc.querySelector(".collection-status");
    assert.match(status.textContent, /Folder delete unavailable/);
    assert.equal(status.dataset.kind, "error");
    assert.equal(editor.open, true, "the folder editor underneath stays open");
  });
});

test("a failed folder deletion stays in its dialog while it is open", async () => {
  await withRail(async context => {
    const { doc, dialog } = await openDeleteDialog(context, false);
    context.requests[1].resolve({ ok: false, json: async () => ({ message: "Folder delete unavailable" }) });
    await flush();
    assert.equal(dialog.open, true);
    assert.match(dialog.querySelector(".category-error").textContent, /Folder delete unavailable/);
    assert.doesNotMatch(doc.querySelector(".collection-status").textContent, /Folder delete unavailable/);
    assert.equal(dialog.querySelector('button[value="delete"]').disabled, false);
  });
});

async function openChooseFolders(context) {
  const { doc } = { doc: context.win.document };
  addCards(doc, ["one"]);
  const folders = [
    { id: "notes", org: "alpha", name: "Notes", editable: true, artifactIds: ["one"] },
    { id: "other", org: "alpha", name: "Other", editable: true, artifactIds: [] },
  ];
  await project(context.requests[0], folders);
  selectArtifact(doc, "one");
  selectionBar(doc).querySelector("[data-bulk-collect]").click();
  const dialog = doc.querySelector("dialog.collection-picker-dialog");
  assert.ok(dialog && dialog.open, "Choose folders dialog should be open");
  dialog.querySelector('input[value="notes"]').click();
  dialog.querySelector('input[value="other"]').click();
  dialog.querySelector('button[value="save"]').click();
  assert.equal(context.requests[1].url, "/collections/other/memberships?org=alpha");
  assert.equal(context.requests[1].options.method, "POST");
  assert.equal(context.requests[2].url, "/collections/notes/memberships?org=alpha");
  assert.equal(context.requests[2].options.method, "DELETE");
  return { doc, dialog, folders };
}

async function failChooseFolders(context) {
  context.requests[1].resolve({ ok: true, json: async () => ({}) });
  context.requests[2].resolve({ ok: false, json: async () => ({ message: "Membership write blocked" }) });
  await flush();
  assert.ok(context.requests[3], "a failed Choose folders reloads the folder list");
  await project(context.requests[3], [
    { id: "notes", org: "alpha", name: "Notes", editable: true, artifactIds: ["one"] },
    { id: "other", org: "alpha", name: "Other", editable: true, artifactIds: ["one"] },
  ]);
}

test("a failed Choose folders shows the error in the status line when the dialog is closed", async () => {
  await withRail(async context => {
    const { doc, dialog } = await openChooseFolders(context);
    dialog.close();
    assert.equal(dialog.open, false);
    await failChooseFolders(context);
    const status = doc.querySelector(".collection-status");
    assert.match(status.textContent, /Membership write blocked/);
    assert.equal(status.dataset.kind, "error");
    assert.equal(selectionBar(doc).querySelector("[role=status]").textContent, "1 selected");
  });
});

test("a failed Choose folders stays in the dialog while it is open", async () => {
  await withRail(async context => {
    const { doc, dialog } = await openChooseFolders(context);
    await failChooseFolders(context);
    assert.equal(dialog.open, true);
    assert.match(dialog.querySelector(".category-error").textContent, /Membership write blocked/);
    assert.doesNotMatch(doc.querySelector(".collection-status").textContent, /Membership write blocked/);
  });
});

test("a failed Organize save shows the error in the status line when the dialog is closed", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    doc.body.insertAdjacentHTML("beforeend", `
      <div id="artifact-grid">
        <div class="card" data-id="one" data-org="alpha" data-category="Guide"><img class="pv" src="/thumbnails/one"><span class="card-title">One</span></div>
        <div class="card" data-id="two" data-org="alpha" data-category="Report" hidden><img class="pv" src="/thumbnails/two"><span class="card-title">Same title</span></div>
        <div class="card" data-id="three" data-org="alpha" data-category="Plan"><img class="pv" src="/thumbnails/three"><span class="card-title">Same title</span></div>
      </div>`);
    const folder = { id: "notes", org: "alpha", name: "Notes", editable: true, artifactIds: ["one"] };
    await project(requests[0], [folder]);
    win.ArtifactCollections.setScope("notes");
    doc.querySelector("[data-organize-folder]").click();
    const dialog = doc.querySelector(".folder-members");
    Array.from(dialog.querySelectorAll("input")).forEach(box => box.click());
    dialog.querySelector("button[type=submit]").click();
    assert.equal(requests[1].options.method, "DELETE");
    await project(requests[1], []);
    assert.equal(requests[2].options.method, "POST");
    dialog.close();
    assert.equal(dialog.open, false);
    requests[2].resolve({ ok: false, json: async () => ({ message: "Try again" }) });
    await flush();
    assert.ok(requests[3], "a partly saved Organize reloads the folder list");
    await project(requests[3], [{ ...folder, artifactIds: [] }]);
    const status = doc.querySelector(".collection-status");
    assert.match(status.textContent, /Some changes were saved\. Try again/);
    assert.equal(status.dataset.kind, "error");
  });
});

