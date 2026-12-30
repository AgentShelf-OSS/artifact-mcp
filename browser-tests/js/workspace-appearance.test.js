import { assert, readText, runInNewContext, test } from "./harness.js";

const [appearanceScript, themeBoot, navigationScript, settingsScript] = await Promise.all([
  readText("assets/workspace-appearance.js"),
  readText("assets/theme-boot.js"),
  readText("assets/workspace-shell.js"),
  readText("assets/settings.js")
]);

function appearanceHarness(initial = {}, legacy = null) {
  const root = { dataset: {
    workspaceLayout: "library", themeChosen: "", ...initial
  } };
  const requests = [];
  const events = [];
  const localStorage = { getItem: () => legacy };
  const eventTarget = () => new EventTarget();
  const node = (value) => Object.assign(eventTarget(), { value, hidden: false });
  const colors = [node("light"), node("dark")];
  const status = [node()];
  const retry = [node()];
  const personal = Object.assign(eventTarget(), {
    hidden: true,
    querySelector: () => Object.assign(node(), { focus() {} }),
    querySelectorAll: () => colors
  });
  const dialog = Object.assign(eventTarget(), {
    querySelectorAll: () => colors
  });
  const document = Object.assign(eventTarget(), {
    documentElement: root,
    querySelector: (selector) => selector.includes("personal-settings") ? personal :
      selector.includes("account-appearance") ? dialog :
      null,
    getElementById: () => null,
    querySelectorAll(selector) {
      if (selector.includes("status")) return status;
      if (selector.includes("retry")) return retry;
      return [];
    },
    dispatchEvent(event) { events.push({ ...event.detail }); }
  });
  const matchMedia = () => Object.assign(eventTarget(), { matches: true });
  runInNewContext(appearanceScript, {
    URL, URLSearchParams, location: new URL("https://artifact.test/"),
    document, matchMedia, localStorage, CustomEvent,
    window: { scrollTo() {} },
    fetch(url, options) {
      return new Promise(resolve => requests.push({
        url, options, patch: JSON.parse(options.body), resolve
      }));
    }
  });

  const choose = (choice) => choice.dispatchEvent(new Event("change"));
  const settle = () => new Promise(resolve => setTimeout(resolve, 0));
  async function reply(index, body) {
    requests[index].resolve(body
      ? { ok: true, json: async () => body }
      : { ok: false });
    await settle();
  }
  return { colors, root, requests, status, retry, choose, reply, events };
}

test("workspace-appearance boots every page with the saved or default theme", () => {
  for (const [saved, legacy, systemDark, expected] of [
    ["", "bogus", true, "dark"],
    ["", "light", true, "light"],
    ["dark", "light", false, "dark"],
    ["light", "dark", true, "light"]
  ]) for (const layout of ["library", "studio"]) {
    const dataset = { workspaceLayout: layout, theme: saved };
    runInNewContext(themeBoot, {
      document: { documentElement: { dataset } },
      localStorage: { getItem: () => legacy },
      matchMedia: () => ({ matches: systemDark })
    });
    assert.equal(dataset.theme, expected);
    assert.equal(dataset.themeChosen, saved, "an automatic theme is not mistaken for a choice");
  }
});

test("Personal settings preserves the viewer, dismisses a reopened account and yields to gallery navigation", () => {
  const doc = document.implementation.createHTMLDocument();
  doc.documentElement.dataset.workspaceLayout = "studio";
  doc.body.innerHTML = `
    <div class="workspace-content"><iframe id="vframe"></iframe></div>
    <section data-ui="personal-settings" hidden>
      <button data-personal-back></button>
      <a data-ui="connected-apps"></a>
    </section>
    <dialog id="workspace-account-dialog"><button data-open-personal></button></dialog>`;
  const workspace = { scrollTo() {} };
  const visits = [];
  runInNewContext(appearanceScript, {
    URL, URLSearchParams, document: doc, window: workspace, CustomEvent,
    matchMedia: () => new EventTarget(), location: Object.assign(new URL("https://artifact.test/abc?panel=reader#here"), { assign: url => visits.push(url) })
  });
  const personal = doc.querySelector("section");
  const account = doc.querySelector("dialog");
  const main = doc.querySelector(".workspace-content");
  const back = doc.querySelector("[data-personal-back]");
  const closed = [];
  personal.addEventListener("close", event => closed.push(event.detail.preserveNavigation));
  workspace.ArtifactWorkspace.openPersonal();
  assert.ok(main.hidden);
  const apps = new URL(personal.querySelector("a").getAttribute("href"), "https://artifact.test");
  assert.equal(apps.searchParams.get("return_to"), "/abc?panel=reader#here");
  assert.equal(apps.searchParams.get("appearance_to"), "/abc?panel=reader&personal=1#here");
  account.open = true;
  account.querySelector("button").click();
  assert.ok(!account.open && !personal.hidden);
  back.click();
  assert.ok(personal.hidden && !main.hidden);
  assert.deepEqual(visits, []);
  doc.getElementById("vframe").remove();
  workspace.ArtifactWorkspace.openPersonal();
  workspace.ArtifactWorkspace.closePersonal({ preserveNavigation: true });
  workspace.ArtifactWorkspace.closePersonal();
  assert.ok(personal.hidden && !main.hidden);
  assert.deepEqual(closed, [false, true]);
});

test("wide Library settings shares the viewer rail and releases it on layout change or close", async () => {
  const frame = document.createElement("iframe");
  frame.width = "911";
  document.body.append(frame);
  try {
    const doc = frame.contentDocument;
    doc.documentElement.dataset.workspaceLayout = "library";
    const style = doc.createElement("style");
    style.textContent = ":root { --workspace-rail-width: 212px; }" +
      await readText("assets/viewer-reader.css") + await readText("assets/workspace-appearance.css");
    doc.head.append(style);
    doc.body.className = "artifact-workspace";
    doc.body.innerHTML = '<div class="artifact-workspace-main"><div class="viewer-nav-popover" popover></div></div>' +
      '<section class="workspace-appearance"></section>';
    const rail = doc.querySelector("[popover]"), personal = doc.querySelector("section");
    assert.equal(rail.getBoundingClientRect().right,212);
    assert.equal(personal.getBoundingClientRect().left,212);
    frame.width = "910";
    assert.equal(rail.getBoundingClientRect().width,0);
    assert.equal(personal.getBoundingClientRect().left,0);
    frame.width = "1440";
    doc.documentElement.dataset.workspaceLayout = "studio";
    assert.equal(rail.getBoundingClientRect().width,0);
    doc.documentElement.dataset.workspaceLayout = "library";
    personal.hidden = true;
    assert.equal(rail.getBoundingClientRect().width,0);
  } finally {
    frame.remove();
  }
});

test("workspace-appearance serializes rapid theme changes and keeps both stored themes the same", async () => {
  const h = appearanceHarness({ themeChosen: "light" });
  assert.equal(h.root.dataset.theme, "light");
  h.choose(h.colors[1]);
  h.choose(h.colors[0]);
  assert.equal(h.requests.length, 1);
  assert.equal(h.root.dataset.theme, "light");
  assert.deepEqual(h.requests[0].patch, { libraryTheme: "dark", studioTheme: "dark" });
  assert.equal(h.requests[0].url, "/api/me/appearance");
  assert.equal(h.requests[0].options.headers["x-artifact-mutation"], "1");
  await h.reply(0, { workspaceLayout: "studio", libraryTheme: "dark", studioTheme: "dark" });
  assert.equal(h.root.dataset.workspaceLayout, "library", "a saved layout from an older version does not change the page");
  assert.deepEqual(h.requests[1].patch, { libraryTheme: "light", studioTheme: "light" });
  await h.reply(1, { workspaceLayout: "studio", libraryTheme: "light", studioTheme: "light" });
  assert.equal(h.status[0].textContent, "Appearance saved.");
});

test("workspace-appearance reports a save failure, restores the saved theme and retries it", async () => {
  const h = appearanceHarness({ themeChosen: "light" });
  h.choose(h.colors[1]);
  await h.reply(0, null);
  assert.equal(h.root.dataset.theme, "light");
  assert.equal(h.colors[0].checked, true);
  assert.equal(h.status[0].textContent, "Appearance could not be saved.");
  assert.equal(h.retry[0].hidden, false);
  h.retry[0].dispatchEvent(new Event("click"));
  assert.deepEqual(h.requests[1].patch, { libraryTheme: "dark", studioTheme: "dark" });
  await h.reply(1, { workspaceLayout: "library", libraryTheme: "dark", studioTheme: "dark" });
  assert.equal(h.root.dataset.theme, "dark");
  assert.equal(h.retry[0].hidden, true);
});

test("an artifact page keeps the navigation in its drawer and a list keeps it in the rail", () => {
  for (const layout of ["library", "studio"]) {
    const root = { dataset: { workspaceLayout: layout } };
    const rail = { append(nav) { nav.parentNode = this; } };
    const drawer = { ...rail, addEventListener() {} };
    const nav = { parentNode: rail, querySelector: () => null, contains: () => false };
    const trigger = { hidden: true, setAttribute() {}, addEventListener() {} };
    const elements = {
      "workspace-nav-toggle": trigger, "workspace-drawer": drawer, "workspace-nav": nav, "workspace-rail": rail
    };
    const document = Object.assign(new EventTarget(), {
      documentElement: root, getElementById: (id) => elements[id], querySelector: () => null
    });
    runInNewContext(navigationScript, {
      document, window: {},
      matchMedia: () => Object.assign(new EventTarget(), { matches: false })
    });
    assert.equal(nav.parentNode, layout === "studio" ? drawer : rail);
    assert.equal(trigger.hidden, layout !== "studio");
  }
});

test("Administration return URL follows the active viewer surface and clears stale panels", () => {
  const declaration = navigationScript.match(/  function workspaceReturnUrl\(href, panel\) \{[\s\S]*?\n  \}/);
  assert.ok(declaration, "workspace return URL helper is present");
  const workspaceReturnUrl = runInNewContext(`${declaration[0]}\nworkspaceReturnUrl`, {
    URL, location: { href: "https://artifact.test/settings" }
  });
  for (const [panel, expected] of [
    ["devices", "/artifact?panel=devices"],
    ["reader", "/artifact?panel=reader"],
    ["listen", "/artifact?panel=listen"],
    ["feedback", "/artifact?panel=feedback&feedback=note"],
    ["details", "/artifact?panel=details"],
    ["history", "/artifact?panel=history"],
    [undefined, "/artifact"]
  ]) {
    assert.equal(
      workspaceReturnUrl("https://artifact.test/artifact?panel=devices&feedback=note&return=%2Felsewhere#old", panel),
      expected
    );
  }
});

test("Administration carries the current filtered workspace in an explicit return URL", () => {
  const declaration = navigationScript.match(/  function workspaceAdminReturnUrl\(href, panel, isViewer\) \{[\s\S]*?\n  \}/);
  const viewerDeclaration = navigationScript.match(/  function workspaceReturnUrl\(href, panel\) \{[\s\S]*?\n  \}/);
  assert.ok(declaration && viewerDeclaration, "the explicit administration return helper is present");
  const workspaceAdminReturnUrl = runInNewContext(
    `${viewerDeclaration[0]}\n${declaration[0]}\nworkspaceAdminReturnUrl`,
    { URL, location: { href: "https://artifact.test/settings" } }
  );
  assert.equal(
    workspaceAdminReturnUrl("https://artifact.test/?browse=1&q=small&org=Studio&view=favorites", undefined, false),
    "/?browse=1&q=small&org=Studio&view=favorites"
  );
  assert.equal(
    workspaceAdminReturnUrl("https://artifact.test/older?panel=reader", "reader", true),
    "/older?panel=reader"
  );
});

test("Administration accepts only same-origin work destinations for Back to work", () => {
  const declaration = settingsScript.match(/  function safeWorkspaceReturn\(value, origin\) \{[\s\S]*?\n  \}/);
  assert.ok(declaration, "safe workspace return helper is present");
  const safeWorkspaceReturn = runInNewContext(`${declaration[0]}\nsafeWorkspaceReturn`, { URL });
  assert.equal(
    safeWorkspaceReturn("/artifact?panel=devices", "https://artifact.test"),
    "/artifact?panel=devices"
  );
  for (const path of ["/starters?catalog=1&q=notes", "/starters/decision-brief?starter=decision-brief"]) {
    assert.equal(safeWorkspaceReturn(path, "https://artifact.test"), path);
  }
  for (const path of ["/starters", "/starters/decision-brief/preview/", "https://evil.test/starters?catalog=1"]) {
    assert.equal(safeWorkspaceReturn(path, "https://artifact.test"), null);
  }
  assert.equal(safeWorkspaceReturn("https://evil.test/artifact", "https://artifact.test"), null);
  assert.equal(safeWorkspaceReturn("/settings?return=%2Fartifact", "https://artifact.test"), null);
  assert.equal(safeWorkspaceReturn("//evil.test/path", "https://artifact.test"), null);
});

test("Listen and Devices keep reload on the visible panel without adding history", async () => {
  const doc = document.implementation.createHTMLDocument();
  doc.body.innerHTML = `
    <button id="workspace-nav-toggle"></button><dialog id="workspace-drawer"></dialog>
    <div id="workspace-rail"><nav id="workspace-nav"></nav></div><div id="vframe"></div>
    <section id="vreader-panel"></section><section id="vreader-mini" hidden></section>
    <section id="viewer-devices" hidden></section>
    <aside id="vinspector" class="open"><button data-inspector-tab="history" aria-selected="true"></button></aside>`;
  const location = new URL("https://artifact.test/abc?version=3&panel=reader#section");
  const state = { key: 9 };
  const history = { state, replaceState(saved, title, url) {
    assert.equal(saved, state);
    location.href = url;
  } };
  const workspace = {};
  runInNewContext(navigationScript, {
    window: workspace, document: doc, URL, location, history, MutationObserver,
    matchMedia: () => Object.assign(new EventTarget(), { matches: false })
  });
  const devices = doc.getElementById("viewer-devices");
  const mini = doc.getElementById("vreader-mini");
  devices.hidden = false;
  await Promise.resolve();
  assert.equal(location.searchParams.get("panel"), "devices");
  devices.hidden = true;
  await Promise.resolve();
  assert.equal(location.searchParams.get("panel"), "reader");
  doc.getElementById("vreader-panel").hidden = true;
  mini.hidden = false;
  await Promise.resolve();
  assert.equal(location.searchParams.get("panel"), "listen");
  const inspector = doc.getElementById("vinspector");
  inspector.querySelector("button").dataset.inspectorTab = "share";
  workspace.ArtifactWorkspace.syncViewerLocation();
  assert.equal(location.searchParams.get("panel"), "listen");
  inspector.classList.remove("open");
  workspace.ArtifactWorkspace.syncViewerLocation();
  assert.equal(location.searchParams.get("panel"), "listen");
  mini.hidden = true;
  await Promise.resolve();
  assert.equal(location.href, "https://artifact.test/abc?version=3#section");
});

test("delayed account dismissal preserves focus already moved to search", () => {
  const doc = document.implementation.createHTMLDocument();
  doc.body.innerHTML = `
    <button data-open-account></button><input id="q">
    <section data-ui="personal-settings" hidden></section>
    <dialog id="workspace-account-dialog"></dialog>`;
  const opener = doc.querySelector("button");
  const search = doc.querySelector("#q");
  let focused = search;
  Object.defineProperty(doc, "activeElement", { get: () => focused });
  opener.getClientRects = () => [{}];
  opener.focus = () => { focused = opener; };
  runInNewContext(appearanceScript, {
    URL, URLSearchParams, location: new URL("https://artifact.test/"),
    document: doc, window: {}, CustomEvent, matchMedia: () => new EventTarget()
  });
  doc.querySelector("dialog").dispatchEvent(new Event("close"));
  assert.equal(focused, search);
  focused = doc.body;
  doc.querySelector("dialog").dispatchEvent(new Event("close"));
  assert.equal(focused, opener);
});
