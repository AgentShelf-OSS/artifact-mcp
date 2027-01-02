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

test("rail uses projection counts and stable links for same-name folders", async () => {
  await withRail(async ({ win, requests, rows, create, matches }) => {
    assert.equal(create.hidden, true);
    await project(requests[0], [
      { id: "alpha-folder", org: "alpha", name: "Shared & safe", color: "#cbd7e5", artifactCount: 8, artifactIds: ["one"] },
      { id: "beta-folder", org: "beta", name: "Shared & safe", artifactCount: 0 },
    ], 12);
    assert.equal(create.hidden, false);
    assert.equal(win.ArtifactCollections.getState().uncollectedCount, 12);
    assert.deepEqual(rows().map(link => link.dataset.railFolder), ["alpha-folder", "beta-folder"]);
    assert.deepEqual(rows().map(link => link.querySelector("small").textContent), ["8", "0"]);
    assert.match(rows()[0].textContent, /Shared & safealpha/);
    assert.match(rows()[1].textContent, /Shared & safebeta/);
    assert.equal(rows()[0].style.getPropertyValue("--collection-color"), "#cbd7e5");
    const link = rows()[0];
    win.ArtifactCollections.setScope("alpha-folder");
    assert.equal(rows()[0], link, "navigation keeps the existing focused link");
    assert.equal(link.getAttribute("aria-current"), "page");
    assert.equal(matches("one"), true);
    assert.equal(matches("two"), false);
  });
});

test("organization change removes prior rows before the response and ignores a superseded projection", async () => {
  await withRail(async ({ win, requests, rows, create, setOrg }) => {
    await project(requests[0], [{ id: "old", org: "alpha", name: "Old" }], 7);
    assert.equal(rows().length, 1);
    setOrg("beta");
    assert.equal(rows().length, 0);
    assert.equal(create.hidden, true);
    assert.equal(win.ArtifactCollections.getState().uncollectedCount, 0);
    setOrg("gamma");
    await project(requests[1], [{ id: "stale", org: "beta", name: "Stale" }], 9);
    assert.equal(rows().length, 0);
    assert.equal(win.ArtifactCollections.getState().projectionReady, false);
    assert.match(requests[2].url, /org=gamma/);
    await project(requests[2], [{ id: "fresh", org: "gamma", name: "Fresh" }], 3);
    assert.equal(rows()[0].dataset.railFolder, "fresh");
    assert.equal(win.ArtifactCollections.getState().uncollectedCount, 3);
  });
});

test("hovering another folder between focus and paint leaves keyboard activation on the focused folder", async () => {
  await withRail(async ({ win, requests }) => {
    await project(requests[0], [
      { id: "keyboard", org: "alpha", name: "Keyboard folder" },
      { id: "pointer", org: "alpha", name: "Pointer folder" },
    ]);
    win.ArtifactCollections.setView("reel");
    const doc = win.document;
    const frames = [];
    win.requestAnimationFrame = callback => frames.push(callback);
    const folder = id => doc.querySelector(`[data-collection-peek="${id}"]`);
    const reel = () => doc.querySelector(".collection-reel");
    folder("keyboard").focus();
    assert.equal(reel().getAttribute("aria-label"), "Preview reel for Keyboard folder");
    doc.querySelector('[data-collection-id="pointer"]').dispatchEvent(new win.MouseEvent("mouseenter"));
    assert.equal(reel().getAttribute("aria-label"), "Preview reel for Pointer folder");
    frames.splice(0).forEach(callback => callback());
    assert.equal(doc.activeElement.dataset.collectionPeek, "keyboard");
    doc.activeElement.click();
    assert.equal(doc.activeElement.dataset.collectionPeek, "keyboard");
    assert.equal(reel().getAttribute("aria-label"), "Preview reel for Keyboard folder");
    assert.equal(reel().classList.contains("is-pinned"), true);
    const next = doc.getElementById("after-shelf");
    next.focus();
    frames.splice(0).forEach(callback => callback());
    assert.equal(doc.activeElement, next);
  });
});

test("one selection bar follows the selected artifacts between the grid and Folders", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    doc.body.insertAdjacentHTML("beforeend", `
      <div id="library-controls"></div>
      <section id="folders-page"><header class="folders-page-heading"></header></section>
      <input type="checkbox" data-collection-select="one">`);
    await project(requests[0], []);
    const checkbox = doc.querySelector("[data-collection-select]");
    checkbox.click();
    const bar = doc.querySelector("#library-controls + #collection-selection");
    assert.ok(bar && !bar.hidden);
    doc.documentElement.classList.add("gallery-folders-route");
    win.ArtifactCollections.setView("reel");
    assert.equal(doc.querySelector(".folders-page-heading + #collection-selection"), bar);
    assert.equal(bar.querySelector("[role=status]").textContent, "1 selected");
    bar.querySelector("[data-bulk-clear]").click();
    assert.ok(bar.hidden && !checkbox.checked);
    doc.documentElement.classList.remove("gallery-folders-route");
    win.ArtifactCollections.setView("all");
    assert.equal(doc.querySelector("#library-controls + #collection-selection"), bar);
  });
});

test("Organize lists same-organization cards even outside the current filter and retries only unsaved changes", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    doc.body.insertAdjacentHTML("beforeend", `
      <div id="artifact-grid">
        <div class="card" data-id="one" data-org="alpha" data-category="Guide"><img class="pv" src="/thumbnails/one"><span class="card-title">One</span></div>
        <div class="card" data-id="two" data-org="alpha" data-category="Report" hidden><img class="pv" src="/thumbnails/two"><span class="card-title">Same title</span></div>
        <div class="card" data-id="three" data-org="alpha" data-category="Plan"><img class="pv" src="/thumbnails/three"><span class="card-title">Same title</span></div>
        <div class="card" data-id="other" data-org="beta"><span class="card-title">Other</span></div>
      </div>`);
    const folder = {id: "notes", org: "alpha", name: "Notes", description: "<b>March</b>", editable: true, artifactIds: ["one"]};
    await project(requests[0], [folder, {...folder, id: "locked", editable: false}]);
    win.ArtifactCollections.setScope("locked");
    assert.equal(doc.querySelector("[data-organize-folder]"), null);
    win.ArtifactCollections.setScope("notes");
    assert.equal(doc.querySelector(".folder-description").textContent, "<b>March</b>");
    doc.querySelector("[data-organize-folder]").click();
    const dialog = doc.querySelector(".folder-members");
    const boxes = Array.from(dialog.querySelectorAll("input"));
    assert.deepEqual(boxes.map(box => [box.value, box.checked]), [["one", true], ["two", false], ["three", false]]);
    assert.deepEqual(Array.from(dialog.querySelectorAll(".picker-thumbnail"), image => image.getAttribute("src")), [
      "/thumbnails/one", "/thumbnails/two", "/thumbnails/three",
    ]);
    assert.equal(dialog.querySelector('input[aria-label="Same title · Report"]').parentElement.querySelector(".picker-context").textContent, "Report");
    assert.equal(dialog.querySelector('input[aria-label="Same title · Plan"]').parentElement.querySelector(".picker-context").textContent, "Plan");
    boxes.forEach(box => box.click());
    const save = dialog.querySelector("button[type=submit]");
    save.click();
    assert.equal(requests[1].url, "/collections/notes/memberships?org=alpha");
    assert.equal(requests[1].options.method, "DELETE");
    assert.deepEqual(JSON.parse(requests[1].options.body).artifactIds, ["one"]);
    await project(requests[1], []);
    assert.equal(requests[2].options.method, "POST");
    assert.deepEqual(JSON.parse(requests[2].options.body).artifactIds, ["two", "three"]);
    requests[2].resolve({ok: false, json: async () => ({message: "Try again"})});
    await new Promise(resolve => setTimeout(resolve, 0));
    await project(requests[3], [{...folder, artifactIds: []}]);
    assert.match(dialog.querySelector("[role=alert]").textContent, /Some changes were saved.*Try again/);
    save.click();
    assert.equal(requests[4].options.method, "POST");
    await project(requests[4], []);
    await project(requests[5], [{...folder, artifactIds: ["two", "three"]}]);
    assert.equal(dialog.open, false);
  });
});

function addCards(doc, ids) {
  const cards = ids.map(id => `<div class="card" data-id="${id}" data-org="alpha"><span class="card-title">${id}</span><input type="checkbox" data-collection-select="${id}"></div>`);
  doc.body.insertAdjacentHTML("beforeend", `<div id="library-controls"></div><div id="artifact-grid">${cards.join("")}</div>`);
}

function deleteCard(doc, win, id) {
  // 06-share-delete.js removes every card instance before dispatching.
  doc.querySelectorAll(`.card[data-id="${id}"]`).forEach(card => card.remove());
  doc.dispatchEvent(new win.CustomEvent("artifact:updated", { detail: { id, deleted: true } }));
}

test("deleting one of two selected artifacts leaves one selected and New folder opens the editor", async () => {
  await withRail(async ({ win, requests, create }) => {
    const doc = win.document;
    addCards(doc, ["one", "two"]);
    await project(requests[0], []);
    doc.querySelector('[data-collection-select="one"]').click();
    doc.querySelector('[data-collection-select="two"]').click();
    const bar = doc.querySelector("#collection-selection");
    assert.equal(bar.querySelector("[role=status]").textContent, "2 selected");
    deleteCard(doc, win, "one");
    assert.equal(bar.querySelector("[role=status]").textContent, "1 selected");
    assert.equal(doc.querySelector('[data-collection-select="two"]').checked, true);
    win.ArtifactWorkspace = { setupFolderEditor: () => () => {} };
    doc.body.insertAdjacentHTML("beforeend", `<template id="folder-editor-template"><form class="folder-editor" method="dialog"><h2>New folder</h2><label>Organization<select name="org" required><option value="">Choose an organization…</option></select></label><label>Folder name<input name="name" required></label><label>Description<textarea name="description"></textarea></label><label>Cover artifact<select name="coverArtifactId"><option value="">Automatic</option></select></label><label><input type="radio" name="color" value="#e4d3b4" checked>Sand</label><p class="category-error" role="alert"></p><button type="button" data-dialog-close>Cancel</button><button type="submit" value="create">Create folder</button></form></template>`);
    create.click();
    const dialog = doc.querySelector("dialog.collection-create-dialog");
    assert.ok(dialog && dialog.open);
  });
});

test("deleting the last selected artifact hides the selection bar", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addCards(doc, ["one"]);
    await project(requests[0], []);
    doc.querySelector('[data-collection-select="one"]').click();
    const bar = doc.querySelector("#collection-selection");
    assert.ok(!bar.hidden && bar.querySelector("[role=status]").textContent === "1 selected");
    deleteCard(doc, win, "one");
    assert.equal(bar.hidden, true);
  });
});

test("deleting an unselected artifact leaves the selection unchanged", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addCards(doc, ["one", "two"]);
    await project(requests[0], []);
    doc.querySelector('[data-collection-select="two"]').click();
    const bar = doc.querySelector("#collection-selection");
    assert.equal(bar.querySelector("[role=status]").textContent, "1 selected");
    deleteCard(doc, win, "one");
    assert.equal(bar.querySelector("[role=status]").textContent, "1 selected");
    assert.equal(bar.hidden, false);
    assert.equal(doc.querySelector('[data-collection-select="two"]').checked, true);
  });
});

test("non-delete artifact:updated events leave the selection unchanged", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addCards(doc, ["one", "two"]);
    await project(requests[0], []);
    doc.querySelector('[data-collection-select="one"]').click();
    doc.querySelector('[data-collection-select="two"]').click();
    const bar = doc.querySelector("#collection-selection");
    assert.equal(bar.querySelector("[role=status]").textContent, "2 selected");
    for (const detail of [{ id: "one" }, { id: "one", body: { favorite: true } }, { id: "one", deleted: false }, { ids: ["one"] }]) {
      doc.dispatchEvent(new win.CustomEvent("artifact:updated", { detail }));
    }
    doc.dispatchEvent(new win.CustomEvent("artifact:updated"));
    assert.equal(bar.querySelector("[role=status]").textContent, "2 selected");
    assert.equal(doc.querySelector('[data-collection-select="one"]').checked, true);
    assert.equal(doc.querySelector('[data-collection-select="two"]').checked, true);
  });
});

test("deleting an artifact with more than one card removes it once from the selection", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addCards(doc, ["dup", "dup"]);
    await project(requests[0], []);
    const boxes = Array.from(doc.querySelectorAll('[data-collection-select="dup"]'));
    boxes[0].click();
    assert.deepEqual(boxes.map(box => box.checked), [true, true]);
    const bar = doc.querySelector("#collection-selection");
    assert.equal(bar.querySelector("[role=status]").textContent, "1 selected");
    deleteCard(doc, win, "dup");
    assert.equal(doc.querySelectorAll(".card[data-id=\"dup\"]").length, 0);
    assert.equal(bar.hidden, true);
  });
});

test("a folder answer arriving after a save finishes does not undo a collapse", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    const ids = ["alpha", "beta"];
    await loadRibbons({ win, requests }, ids);
    win.ArtifactCollections.refresh();
    const answer = requests[2];
    clickRibbon(doc, "alpha", "[data-ribbon-collapse]");
    await waitForSave();
    const save = requests[3];
    assert.deepEqual(JSON.parse(save.options.body), makePreferences(ids, { collapsed: ["alpha"] }));
    await resolveSave(save, makePreferences(ids, { collapsed: ["alpha"] }));
    await project(answer, [{ ...folders(["alpha"])[0], artifactCount: 5 }, ...folders(["beta"])], 0, makePreferences(ids));
    assert.equal(isCollapsed(doc, "alpha"), true);
    assert.equal(isCollapsed(doc, "beta"), false);
    assert.deepEqual(win.ArtifactCollections.getState().preferences.collapsedCollectionIdsByOrg, { alpha: ["alpha"] });
    assert.equal(win.ArtifactCollections.getState().collections.find(row => row.id === "alpha").artifactCount, 5);
    clickRibbon(doc, "beta", "[data-ribbon-collapse]");
    await waitForSave();
    assert.deepEqual(JSON.parse(requests[4].options.body).collapsedCollectionIdsByOrg, { alpha: ["alpha", "beta"] });
  });
});

test("projection answers keep changes made before, after, and during a save", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    const ids = ["alpha", "beta"];
    await loadRibbons({ win, requests }, ids);
    // A change made before the request, whose save is still running at the answer.
    clickRibbon(doc, "alpha", "[data-ribbon-collapse]");
    await waitForSave();
    const firstSave = requests[2];
    win.ArtifactCollections.refresh();
    await project(requests[3], [{ ...folders(["alpha"])[0], artifactCount: 9 }, ...folders(["beta"])], 0, makePreferences(ids));
    assert.equal(isCollapsed(doc, "alpha"), true);
    assert.equal(win.ArtifactCollections.getState().collections.find(row => row.id === "alpha").artifactCount, 9);
    await resolveSave(firstSave, makePreferences(ids, { collapsed: ["alpha"] }));
    // A change made after the request, whose save finishes before the answer.
    win.ArtifactCollections.refresh();
    clickRibbon(doc, "beta", "[data-ribbon-collapse]");
    await waitForSave();
    await resolveSave(requests[5], makePreferences(ids, { collapsed: ["alpha", "beta"] }));
    await project(requests[4], folders(ids), 0, makePreferences(ids, { collapsed: ["alpha"] }));
    assert.equal(isCollapsed(doc, "alpha"), true);
    assert.equal(isCollapsed(doc, "beta"), true);
    // A change still inside the delay when the answer arrives.
    win.ArtifactCollections.refresh();
    clickRibbon(doc, "alpha", "[data-ribbon-collapse]");
    await project(requests[6], folders(ids), 0, makePreferences(ids, { collapsed: ["alpha", "beta"] }));
    assert.equal(isCollapsed(doc, "alpha"), false);
    assert.equal(isCollapsed(doc, "beta"), true);
  });
});

test("a reload without a local change still takes the preferences from the server", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    const ids = ["alpha", "beta"];
    await loadRibbons({ win, requests }, ids);
    win.ArtifactCollections.refresh();
    await project(requests[2], folders(ids), 0, makePreferences(ids, { collapsed: ["beta"], order: ["beta", "alpha"], previewSize: "large" }));
    assert.deepEqual(ribbonOrder(doc), ["beta", "alpha"]);
    assert.equal(isCollapsed(doc, "alpha"), false);
    assert.equal(isCollapsed(doc, "beta"), true);
    assert.equal(win.ArtifactCollections.getState().preferences.previewSize, "large");
    assert.equal(doc.documentElement.dataset.collectionDensity, "large");
  });
});

test("a failed second save keeps the first save that the server confirmed", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    const ids = ["alpha", "beta", "gamma"];
    await loadRibbons({ win, requests }, ids);
    clickRibbon(doc, "gamma", "[data-ribbon-collapse]");
    await waitForSave();
    const firstSave = requests[2];
    assert.deepEqual(JSON.parse(firstSave.options.body), makePreferences(ids, { collapsed: ["gamma"] }));
    clickRibbon(doc, "beta", '[data-ribbon-move="down"]');
    assert.deepEqual(ribbonOrder(doc), ["alpha", "gamma", "beta"]);
    await resolveSave(firstSave, makePreferences(ids, { collapsed: ["gamma"] }));
    assert.equal(isCollapsed(doc, "gamma"), true);
    assert.deepEqual(ribbonOrder(doc), ["alpha", "gamma", "beta"]);
    await waitForSave();
    const secondSave = requests[3];
    assert.deepEqual(JSON.parse(secondSave.options.body), makePreferences(ids, { collapsed: ["gamma"], order: ["alpha", "gamma", "beta"] }));
    await failSave(secondSave, "Preference write blocked");
    assert.equal(isCollapsed(doc, "gamma"), true);
    assert.deepEqual(ribbonOrder(doc), ids);
    assert.match(doc.querySelector(".collection-status").textContent, /Preference write blocked/);
    clickRibbon(doc, "alpha", "[data-ribbon-collapse]");
    await waitForSave();
    assert.deepEqual(JSON.parse(requests[4].options.body), makePreferences(ids, { collapsed: ["gamma", "alpha"] }));
  });
});

test("a failed first save does not undo a second save that succeeds", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    const ids = ["alpha", "beta", "gamma"];
    await loadRibbons({ win, requests }, ids);
    clickRibbon(doc, "gamma", "[data-ribbon-collapse]");
    await waitForSave();
    const firstSave = requests[2];
    clickRibbon(doc, "beta", '[data-ribbon-move="down"]');
    await failSave(firstSave, "Preference write blocked");
    assert.equal(isCollapsed(doc, "gamma"), true);
    assert.deepEqual(ribbonOrder(doc), ["alpha", "gamma", "beta"]);
    await waitForSave();
    const secondSave = requests[3];
    assert.deepEqual(JSON.parse(secondSave.options.body), makePreferences(ids, { collapsed: ["gamma"], order: ["alpha", "gamma", "beta"] }));
    await resolveSave(secondSave, makePreferences(ids, { collapsed: ["gamma"], order: ["alpha", "gamma", "beta"] }));
    assert.equal(isCollapsed(doc, "gamma"), true);
    assert.deepEqual(ribbonOrder(doc), ["alpha", "gamma", "beta"]);
  });
});

test("two failed saves roll back both changes", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    const ids = ["alpha", "beta", "gamma"];
    await loadRibbons({ win, requests }, ids);
    clickRibbon(doc, "gamma", "[data-ribbon-collapse]");
    await waitForSave();
    const firstSave = requests[2];
    clickRibbon(doc, "beta", '[data-ribbon-move="down"]');
    await failSave(firstSave, "Preference write blocked");
    await waitForSave();
    await failSave(requests[3], "Preference write blocked");
    assert.equal(isCollapsed(doc, "gamma"), false);
    assert.deepEqual(ribbonOrder(doc), ids);
  });
});

test("a confirmed view survives a later failed density change and keeps its URL", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    const ids = ["alpha", "beta"];
    await loadRibbons({ win, requests }, ids);
    win.ArtifactCollections.setView("sheets");
    await waitForSave();
    const firstSave = requests[2];
    assert.deepEqual(JSON.parse(firstSave.options.body), makePreferences(ids, { view: "sheets" }));
    win.ArtifactCollections.setDensity("large");
    await resolveSave(firstSave, makePreferences(ids, { view: "sheets" }));
    await waitForSave();
    const secondSave = requests[3];
    assert.deepEqual(JSON.parse(secondSave.options.body), makePreferences(ids, { view: "sheets", previewSize: "large" }));
    await failSave(secondSave, "Preference write blocked");
    assert.equal(win.ArtifactCollections.getState().view, "sheets");
    assert.equal(new URL(win.location.href).searchParams.get("libraryView"), "sheets");
    assert.equal(win.ArtifactCollections.getState().preferences.previewSize, "compact");
    assert.equal(doc.documentElement.dataset.collectionDensity, "compact");
    assert.equal(doc.querySelector("#collection-surface").dataset.view, "sheets");
  });
});

test("a newer failed view change returns to the view that the server confirmed", async () => {
  await withRail(async ({ win, requests }) => {
    const ids = ["alpha"];
    const libraryView = () => new URL(win.location.href).searchParams.get("libraryView");
    await loadRibbons({ win, requests }, ids);
    win.ArtifactCollections.setView("sheets");
    await waitForSave();
    win.ArtifactCollections.setView("reel");
    await resolveSave(requests[2], makePreferences(ids, { view: "sheets" }));
    assert.equal(libraryView(), "reel");
    await waitForSave();
    await failSave(requests[3], "Preference write blocked");
    assert.equal(win.ArtifactCollections.getState().view, "sheets");
    assert.equal(libraryView(), "sheets");
  });
});

test("a failed view change keeps a URL without a view when an older save finishes first", async () => {
  await withRail(async ({ win, requests }) => {
    await project(requests[0], folders(["alpha"]), 0, makePreferences(["alpha"]));
    win.ArtifactCollections.setDensity("large");
    await waitForSave();
    win.ArtifactCollections.setView("sheets");
    await resolveSave(requests[1], makePreferences(["alpha"], { previewSize: "large" }));
    await waitForSave();
    await failSave(requests[2], "Preference write blocked");
    assert.equal(win.ArtifactCollections.getState().view, "all");
    assert.equal(new URL(win.location.href).searchParams.has("libraryView"), false);
  });
});

for (const [name, waitFirst] of [["long before", true], ["just before", false]]) {
  test(`a choice made ${name} the first folder answer keeps the stored preferences`, async () => {
    await withRail(async ({ win, requests }) => {
      const ids = ["alpha", "beta"];
      const stored = makePreferences(ids, { collapsed: ["alpha"], order: ["beta", "alpha"] });
      win.ArtifactCollections.setDensity("large");
      if (waitFirst) await waitForSave();
      assert.equal(requests.length, 1);
      await project(requests[0], folders(ids), 0, stored);
      assert.equal(win.document.documentElement.dataset.collectionDensity, "large");
      await waitForSave();
      assert.equal(requests.length, 2);
      assert.deepEqual(JSON.parse(requests[1].options.body), { ...stored, previewSize: "large" });
      await failSave(requests[1], "Preference write blocked");
      assert.deepEqual(JSON.parse(JSON.stringify(win.ArtifactCollections.getState().preferences)), stored);
      assert.equal(win.document.documentElement.dataset.collectionDensity, "compact");
    });
  });
}

test("a failed view change restores the previous view and URL", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    await project(requests[0], folders(["alpha"]), 0, makePreferences(["alpha"]));
    win.ArtifactCollections.setView("ribbons");
    await waitForSave();
    const save = requests[1];
    assert.deepEqual(JSON.parse(save.options.body), makePreferences(["alpha"]));
    await failSave(save, "Preference write blocked");
    assert.equal(win.ArtifactCollections.getState().view, "all");
    assert.equal(new URL(win.location.href).searchParams.has("libraryView"), false);
    assert.match(doc.querySelector(".collection-status").textContent, /Preference write blocked/);
  });
});

function addArchivableCards(doc, specs) {
  const cards = specs.map(spec => `<div class="card" data-id="${spec.id}" data-org="alpha" data-archived="${spec.archived ? "1" : "0"}"><span class="card-title">${spec.id}</span>${spec.manageable === false ? "" : '<div class="card-menu" data-can-manage></div>'}<input type="checkbox" data-collection-select="${spec.id}"></div>`);
  doc.body.insertAdjacentHTML("beforeend", `<div id="library-controls"></div><div id="artifact-grid">${cards.join("")}</div>`);
}

function stubArchive(win) {
  const calls = [];
  let resolveArchive;
  win.ArtifactPortal.setArchived = (ids, action) => {
    calls.push({ ids: [...ids], action });
    return new Promise(resolve => { resolveArchive = resolve; });
  };
  return { calls, resolve: done => resolveArchive(done) };
}

function selectArtifact(doc, id) {
  doc.querySelector(`[data-collection-select="${id}"]`).click();
}

function selectionBar(doc) {
  return doc.querySelector("#collection-selection");
}

test("archiving keeps an artifact selected during the request", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addArchivableCards(doc, [{ id: "one" }, { id: "two" }]);
    await project(requests[0], []);
    selectArtifact(doc, "one");
    const archive = stubArchive(win);
    selectionBar(doc).querySelector("[data-bulk-archive]").click();
    assert.deepEqual(archive.calls, [{ ids: ["one"], action: "archive" }]);
    selectArtifact(doc, "two");
    assert.equal(selectionBar(doc).querySelector("[role=status]").textContent, "2 selected");
    archive.resolve(true);
    await flush();
    assert.equal(selectionBar(doc).querySelector("[role=status]").textContent, "1 selected");
    assert.equal(doc.querySelector('[data-collection-select="one"]').checked, false);
    assert.equal(doc.querySelector('[data-collection-select="two"]').checked, true);
  });
});

test("archiving clears the original selection on success", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addArchivableCards(doc, [{ id: "one" }]);
    await project(requests[0], []);
    selectArtifact(doc, "one");
    const archive = stubArchive(win);
    selectionBar(doc).querySelector("[data-bulk-archive]").click();
    archive.resolve(true);
    await flush();
    assert.equal(selectionBar(doc).hidden, true);
    assert.equal(doc.querySelector('[data-collection-select="one"]').checked, false);
  });
});

test("archiving keeps the selection on failure, including a later selection", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addArchivableCards(doc, [{ id: "one" }, { id: "two" }]);
    await project(requests[0], []);
    selectArtifact(doc, "one");
    const archive = stubArchive(win);
    selectionBar(doc).querySelector("[data-bulk-archive]").click();
    selectArtifact(doc, "two");
    archive.resolve(false);
    await flush();
    assert.equal(selectionBar(doc).querySelector("[role=status]").textContent, "2 selected");
    assert.equal(doc.querySelector('[data-collection-select="one"]').checked, true);
    assert.equal(doc.querySelector('[data-collection-select="two"]').checked, true);
  });
});

test("archiving also clears selected artifacts that it could not send", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addArchivableCards(doc, [{ id: "one" }, { id: "locked", manageable: false }, { id: "old", archived: true }]);
    await project(requests[0], []);
    selectArtifact(doc, "one");
    selectArtifact(doc, "locked");
    selectArtifact(doc, "old");
    const archive = stubArchive(win);
    selectionBar(doc).querySelector("[data-bulk-archive]").click();
    assert.deepEqual(archive.calls.map(call => call.ids), [["one"]]);
    archive.resolve(true);
    await flush();
    assert.equal(selectionBar(doc).hidden, true);
    assert.equal(doc.querySelector("[data-collection-select]:checked"), null);
  });
});

test("archiving keeps a different artifact selected again after Clear selection during the request", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addArchivableCards(doc, [{ id: "one" }, { id: "two" }]);
    await project(requests[0], []);
    selectArtifact(doc, "one");
    const archive = stubArchive(win);
    selectionBar(doc).querySelector("[data-bulk-archive]").click();
    selectionBar(doc).querySelector("[data-bulk-clear]").click();
    assert.equal(selectionBar(doc).hidden, true);
    selectArtifact(doc, "two");
    archive.resolve(true);
    await flush();
    assert.equal(selectionBar(doc).querySelector("[role=status]").textContent, "1 selected");
    assert.equal(doc.querySelector('[data-collection-select="two"]').checked, true);
  });
});

test("an artifact deleted during an archive request does not disturb a later selection", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    addArchivableCards(doc, [{ id: "one" }, { id: "two" }]);
    await project(requests[0], []);
    selectArtifact(doc, "one");
    const archive = stubArchive(win);
    selectionBar(doc).querySelector("[data-bulk-archive]").click();
    deleteCard(doc, win, "one");
    selectArtifact(doc, "two");
    archive.resolve(true);
    await flush();
    assert.equal(selectionBar(doc).querySelector("[role=status]").textContent, "1 selected");
    assert.equal(doc.querySelector('[data-collection-select="two"]').checked, true);
  });
});

test("a failed archive of more than 100 artifacts keeps the whole selection", async () => {
  await withRail(async ({ win, requests }) => {
    const doc = win.document;
    const ids = Array.from({ length: 101 }, (_, index) => `a${index}`);
    addArchivableCards(doc, ids.map(id => ({ id })));
    await project(requests[0], []);
    ids.forEach(id => selectArtifact(doc, id));
    const archive = stubArchive(win);
    selectionBar(doc).querySelector("[data-bulk-archive]").click();
    assert.equal(archive.calls[0].ids.length, 101);
    archive.resolve(false);
    await flush();
    assert.equal(selectionBar(doc).querySelector("[role=status]").textContent, "101 selected");
  });
});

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
    const doc = context.win.document;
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
    const doc = context.win.document;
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
    const doc = context.win.document;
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
    const doc = context.win.document;
    const dialog = await openEditEditor(context, { id: "notes", org: "alpha", name: "Notes", editable: true, artifactIds: [] });
    context.requests[1].resolve({ ok: false, json: async () => ({ message: "A folder with that name already exists" }) });
    await flush();
    assert.equal(dialog.open, true);
    assert.match(dialog.querySelector(".category-error").textContent, /already exists/);
    assert.doesNotMatch(doc.querySelector(".collection-status").textContent, /already exists/);
  });
});

async function openDeleteDialog(context, closeBeforeAnswer) {
  const doc = context.win.document;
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
  const doc = context.win.document;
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
