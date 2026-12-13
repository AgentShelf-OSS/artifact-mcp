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
    win.fetch = url => new Promise(resolve => requests.push({ url, resolve }));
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

async function project(request, collections, uncollectedCount = 0) {
  request.resolve({ ok: true, json: async () => ({ collections, uncollectedCount }) });
  await new Promise(resolve => setTimeout(resolve, 0));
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
