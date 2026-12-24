import { test, assert, readText, readParts } from "./harness.js";

/** The library page with its card partial in place. */
async function readGallery() {
  const [page, card] = await Promise.all([readText("templates/gallery.html"), readText("templates/gallery-card.html")]);
  return page.replace('{% include "gallery-card.html" %}', () => card);
}

test("gallery places search, organization and counted status in the shared workspace", async () => {
  const template = await readGallery();
  assert.match(template, /block header_content %}[\s\S]*?<input id="q"/);
  assert.match(template, /block nav_organization %}[\s\S]*?<select id="org-filter" aria-label="Filter by organization">/);
  assert.match(template, /block nav_all_count %}<small data-library-total="all"/);
  assert.match(template, /block nav_status %}[\s\S]*?data-filter-view="favorites"/);
  assert.match(template, /data-library-total="review"/);
  assert.match(template, /{% if viewer_is_admin %}<a[^>]*data-filter-view="hidden"/);
  assert.match(template, /{% include "workspace-folder-nav.html" %}/);
  assert.match(await readText("templates/workspace-folder-nav.html"), /data-library-total="uncollected"/);
  assert.match(template, /<noscript>[\s\S]*?\.workspace-rail \{ display: block; position: static;/);
  assert.match(template, /<section class="collection-tools" aria-label="Artifact library controls">/);
  assert.match(template, /class="folder-views"[^>]+data-gallery-folders/);
  assert.doesNotMatch(template, /library-filter-panel/);
  assert.match(template, /<select id="category-filter" aria-label="Filter by category">/);
  assert.match(template, /<select id="sort" aria-label="Sort artifacts">/);
  assert.match(template, /data-layout="grid"[^>]*aria-label="Grid"/);
  assert.match(template, /data-layout="list"[^>]*aria-label="List"/);
  assert.match(template, /id="count" role="status" aria-live="polite"/);
});

test("gallery actions keep the viewer routes and mount one shared share panel", async () => {
  const [template, script, toolbar, styles] = await Promise.all([
    readGallery(),
    readParts("assets/portal"),
    readText("assets/collection-toolbar.js"),
    readText("assets/collection-toolbar.css"),
  ]);

  assert.match(template, /data-views="{{ card.views }}"/);
  assert.match(template, /href="\/{{ card.id }}\?panel=feedback"/);
  assert.match(template, /href="\/{{ card.id }}\?panel=history"/);
  assert.match(template, /<\/form>\s*{% include "artifact-share-panel.html" %}/);
  assert.match(script, /views: Number\(card.dataset.views\)/);
  assert.match(script, /window.ArtifactSharePanel.mount/);
  assert.match(script, /publicBaseUrl: shareDialog.dataset.publicBaseUrl, fetch: window.fetch/);
  assert.match(toolbar, /getState\(\)/);
  assert.match(toolbar, /c.uncollectedCount/);
  assert.match(toolbar, /setLayout\(button.dataset.layout\)/);
  assert.doesNotMatch(styles, /\.wrap\b/);
});

test("gallery foundation keeps three, two, then one responsive columns and stateful controls", async () => {
  const [css, script] = await Promise.all([
    readText("assets/portal.css"),
    readParts("assets/portal"),
  ]);

  assert.match(css, /\.artifact-grid\{grid-template-columns:repeat\(3,minmax\(0,1fr\)\)/);
  assert.match(css, /@media\(max-width:1120px\)\{[\s\S]*?\.artifact-grid\{grid-template-columns:repeat\(2,minmax\(0,1fr\)\)/);
  assert.match(css, /@media\(max-width:760px\)\{[\s\S]*?\.artifact-grid\{grid-template-columns:1fr;/);
  assert.match(script, /activeView === "hidden"/);
  assert.match(script, /artifact-library-state/);
  assert.match(script, /scrollY: Math\.max\(0, window\.scrollY/);
  assert.match(script, /artifact-library-return/);
  assert.match(script, /window\.addEventListener\("pagehide", function \(\) \{ saveLibraryState\(\); \}\)/);
  assert.match(script, /window\.addEventListener\("pageshow", function \(event\) \{/);
  assert.match(script, /if \(!event\.persisted\) return;/);
  assert.match(script, /restoreScrollPosition\(position\)/);
  assert.match(script, /restoreScrollPosition\(returnScrollY\);\s+reachedScrollY = window\.scrollY;/);
  assert.match(script, /localStorage\.setItem\("artifact-layout"/);
  assert.match(script, /orgFilter\.addEventListener\("change"/);
  assert.match(script, /categoryFilter\.addEventListener\("change"/);
  assert.match(script, /x-artifact-mutation/);
});

test("gallery keeps the approved brand block and organization-colored card stripe", async () => {
  const css = await readText("assets/portal.css");

  assert.match(css, /\.brand-mark::after\{[^}]*inset:4px -5px -5px 4px;[^}]*z-index:-1;[^}]*background:var\(--brass\)[^}]*\}/);
  assert.doesNotMatch(css, /\.brand-mark::after\{[^}]*border-(?:right|bottom):/);
  assert.match(css, /\.card::before\{[^}]*width:4px;[^}]*background:var\(--org-k,var\(--brass\)\)[^}]*\}/);
  assert.doesNotMatch(css, /\.card::before\{[^}]*background:var\(--brass\)[^}]*\}/);
  assert.match(css, /@media\(forced-colors:active\)\{\.card::before,[^}]*background:CanvasText/);
});

test("authenticated pages extend one workspace navigation with a clear current destination", async () => {
  const [gallery, settings, shell, css] = await Promise.all([
    readGallery(),
    readText("templates/settings.html"),
    readText("templates/workspace-shell.html"),
    readText("assets/workspace-shell.css"),
  ]);
  for (const template of [gallery, settings]) {
    assert.match(template, /extends "workspace-shell.html"/);
  }
  assert.equal((shell.match(/<nav aria-label="Primary">/g) || []).length, 1);
  assert.match(shell, /<a [^>]*href="\/starters\?catalog=1" data-ui="nav-starters"/);
  assert.match(shell, /id="workspace-status"/);
  assert.match(shell, /id="workspace-folders"/);
  assert.match(css, /\.workspace-nav-item\[aria-current="page"\][^{]*\{[^}]*background: var\(--workspace-selected\)/);
});

test("visible previews resize at display density and release the extra bitmap offscreen", async () => {
  const script = await readText("assets/portal/01-theme-cards.js");
  const host = document.createElement("div");
  host.innerHTML = '<article class="card"><div class="preview"><img class="pv" alt="" style="width:150px;height:80px"></div></article>';
  const source = document.createElement("canvas");
  source.width = 1440;
  source.height = 768;
  const context = source.getContext("2d");
  context.fillStyle = "red";
  context.fillRect(0, 0, 1440, 384);
  context.fillStyle = "blue";
  context.fillRect(0, 384, 1440, 384);
  const image = host.querySelector("img");
  image.src = source.toDataURL();
  await image.decode();
  document.body.append(host);
  try {
    const reveal = new Function("document", script + "\nreturn revealCardPreview;")(document);
    const until = async (check) => {
      for (let i = 0; i < 60 && !check(); ++i) await new Promise(requestAnimationFrame);
      assert.ok(check());
    };
    const bitmap = () => host.querySelector("canvas.pv-smooth");
    await until(() => bitmap()?.width === Math.round(150 * devicePixelRatio));
    assert.equal(bitmap().getAttribute("aria-hidden"), "true");
    assert.equal(bitmap().getContext("2d").imageSmoothingQuality, "high");
    assert.equal(bitmap().getContext("2d").getImageData(1, 1, 1, 1).data[0], 255);
    image.style.width = "300px";
    await until(() => bitmap()?.width === Math.round(300 * devicePixelRatio));
    assert.equal(bitmap().getContext("2d").getImageData(1, bitmap().height - 1, 1, 1).data[0], 255);
    host.hidden = true;
    await until(() => !bitmap());
    assert.equal(image.src, source.toDataURL());
    host.hidden = false;
    const clone = host.firstChild.cloneNode(true);
    host.append(clone);
    reveal(clone);
    await until(() => host.querySelectorAll("canvas.pv-smooth").length === 2);
  } finally {
    host.remove();
  }
});

test("gallery adds the Studio invitation, Browse scope links and search slot without duplicating navigation", async () => {
  const [template, css] = await Promise.all([
    readGallery(),
    readText("assets/gallery-workspace.css"),
  ]);
  // The invitation sits in the title row so it never shifts the library or its popovers.
  assert.match(template, /<h1 id="page-title"[^>]*>All artifacts<\/h1>\s*{% if !workspace\.discovery_dismissed\(\) %}<div class="studio-discovery library-discovery" data-ui="studio-discovery" role="group" aria-label="Studio layout">/);
  assert.match(template, /data-ui="studio-discovery"[^>]*>\s*<button type="button" data-open-appearance[^>]*aria-describedby="studio-discovery-copy">[\s\S]*?Try Studio<\/button>/);
  assert.match(template, /<button type="button" data-dismiss-studio aria-label="Dismiss Studio suggestion">/);
  assert.match(template, /<a class="studio-return" href="\/" data-ui="studio-return">/);
  assert.match(template, /role="group" aria-label="Browse scope" data-ui="studio-scopes"/);
  for (const view of ["all", "favorites", "review", "uncollected"]) {
    assert.match(template, new RegExp(`data-scope-view="${view}"`));
  }
  assert.match(template, /{% if viewer_is_admin %}<a class="studio-scope"[^>]*data-scope-view="hidden"/);
  assert.match(template, /{% if viewer_is_admin %}<select class="studio-scope studio-scope-org" data-studio-org/);
  // Studio links must not reuse the navigation's selectors, which tests and handlers expect once.
  const scopes = template.slice(template.indexOf('data-ui="studio-scopes"'), template.indexOf('<section class="collection-tools"'));
  assert.doesNotMatch(scopes, /data-filter-view|id="org-filter"/);
  assert.match(template, /<div class="studio-search-slot" id="studio-search-slot"><\/div>/);
  assert.match(template, /data-empty-action="reset" hidden>Clear filters/);
  assert.match(template, /{% if total == 0 %}<a class="empty-action" href="\/starters\?catalog=1" data-empty-action="starters">/);
  assert.match(css, /\.library-main :is\(\.studio-browse-head, \.studio-scopes, \.studio-search-slot\) \{ display: none; \}/);
  assert.match(css, /html\[data-workspace-layout="studio"\] \.library-main \.studio-scopes \{ display: flex; \}/);
});

async function withGallery(run, { layout = "library", path = "/", cards = [], appearance = "studio", studioReturn = null, noReferrer = false } = {}) {
  const frame = document.createElement("iframe");
  frame.src = "/__harness__/blank.html";
  const loaded = new Promise(resolve => frame.addEventListener("load", resolve, { once: true }));
  document.body.append(frame);
  await loaded;
  const script = await readParts("assets/portal");
  const workspace = await readText("assets/workspace-shell.js");
  try {
    const win = frame.contentWindow;
    const doc = win.document;
    doc.documentElement.dataset.workspaceLayout = layout;
    if (noReferrer) Object.defineProperty(doc, "referrer", { configurable: true, value: "" });
    if (studioReturn) win.sessionStorage.setItem("artifact-studio-return", studioReturn);
    doc.body.innerHTML = `<header><div class="workspace-header-content"><label class="search library-search"><input id="q" type="search"></label></div>
      <button id="workspace-nav-toggle" hidden>Menu</button></header>
      <dialog id="workspace-drawer"></dialog>
      <div id="workspace-rail"><nav id="workspace-nav"><a data-ui="nav-artifacts" href="/"><span>All artifacts</span><small></small></a>
        <a data-filter-view="favorites" href="/?view=favorites"><span>Favorites</span><small></small></a>
        <a data-filter-view="review" href="/?view=review"><span>Needs review</span><small></small></a>
        <a data-filter-view="uncollected" href="/?collectionStatus=uncollected"><span>Unfiled</span><small></small></a></nav></div>
      <main><a class="studio-return" href="/" data-ui="studio-return">Studio</a><p id="studio-kicker">alpha</p>
        <h1 id="page-title" tabindex="-1">All artifacts</h1><span id="count"><span></span><span></span></span>
        <a data-scope-view="all" href="/?browse=1">All artifacts</a><a data-scope-view="favorites" href="/?browse=1&view=favorites">Favorites</a>
        <select id="sort"><option value="recent">Last updated</option><option value="views">Most viewed</option><option value="title">Title</option></select>
        <div id="studio-search-slot"></div><p id="studio-start-note" role="status"></p>
        <div id="artifact-grid" data-layout="grid">${cards.map(card => `<article class="card" data-id="${card.id}" data-org="alpha" data-category="" data-hidden="${card.hidden ? 1 : 0}" data-fav="${card.fav ? 1 : 0}" data-vote="0" data-needs-review="0" data-q="${card.id}" data-updated="${card.updated}" data-views="0"><h3 class="card-title">${card.id}</h3></article>`).join("")}</div>
        <div id="empty" hidden><h2 id="empty-title"></h2><p id="empty-copy"></p><button data-empty-action="reset" hidden>Clear filters</button><a data-empty-action="starters" hidden>Use a starter</a></div>
        <div class="toast" id="toast"></div></main>
      <dialog id="vinspector"><h2 id="inspector-title"></h2><div class="inspector-body"></div></dialog>
      <dialog id="account-appearance"><button>Back to work</button></dialog>
      <div class="workspace-identity"><strong> appearance-owner@example.test </strong><small>Member</small></div>`;
    win.history.replaceState(null, "", path);
    const requests = [];
    win.fetch = url => {
      requests.push(String(url));
      return Promise.resolve({ ok: true, json: async () => ({ workspaceLayout: appearance }) });
    };
    const navigated = [];
    win.eval(workspace);
    win.eval(script.replace(/location\.assign\(/g, "window.__assign("));
    win.__assign = url => navigated.push(url);
    await run({ win, doc, requests, navigated });
  } finally {
    frame.remove();
  }
}

async function switchLayout(win, doc, layout, previousLayout) {
  doc.documentElement.dataset.workspaceLayout = layout;
  doc.dispatchEvent(new win.CustomEvent("workspace-layout-change", { detail: { layout, previousLayout } }));
  const dialog = doc.getElementById("account-appearance");
  dialog.showModal();
  dialog.close();
  for (let i = 0; i < 20; ++i) await new Promise(resolve => setTimeout(resolve, 5));
}

const startCards = [
  { id: "older", updated: "2026-12-01T10:00:00Z" },
  { id: "newestHidden", updated: "2026-12-03T10:00:00Z", hidden: true },
  { id: "tieb", updated: "2026-12-02T10:00:00Z" },
  { id: "tiea", updated: "2026-12-02T10:00:00Z" },
];

test("a new Studio start opens the newest visible artifact after the account confirms Studio", async () => {
  await withGallery(async ({ win, doc, requests, navigated }) => {
    await switchLayout(win, doc, "studio", "library");
    assert.deepEqual(navigated, ["/tiea"]);
    assert.ok(requests.includes("/api/me/appearance"));
    assert.equal(doc.getElementById("page-title").textContent, "Browse artifacts");
    assert.equal(doc.querySelector("#studio-search-slot #q") !== null, true);
    assert.equal(doc.querySelector('[data-scope-view="all"]').getAttribute("aria-current"), "page");
    await switchLayout(win, doc, "library", "studio");
    assert.equal(doc.querySelector(".workspace-header-content #q") !== null, true);
    // Changing layout preserves the explicit Browse destination.
    assert.equal(new URL(win.location.href).searchParams.get("browse"), "1");
    assert.equal(doc.getElementById("page-title").textContent, "Browse artifacts");
  }, { cards: startCards });
});

test("explicit destinations, unsaved choices and empty scopes stay on Studio Browse", async () => {
  await withGallery(async ({ win, doc, navigated }) => {
    await switchLayout(win, doc, "studio", "library");
    assert.deepEqual(navigated, []);
    assert.match(win.location.search, /browse=1/);
    assert.match(win.location.search, /view=favorites/);
    assert.equal(doc.getElementById("page-title").textContent, "Favorites");
    assert.equal(doc.querySelector('[data-scope-view="favorites"]').getAttribute("aria-current"), "page");
  }, { path: "/?view=favorites", cards: startCards });

  await withGallery(async ({ win, doc, navigated }) => {
    await switchLayout(win, doc, "studio", "library");
    await new Promise(resolve => setTimeout(resolve, 400));
    assert.deepEqual(navigated, []);
  }, { cards: startCards, appearance: "library" });

  await withGallery(async ({ win, doc, navigated }) => {
    await switchLayout(win, doc, "studio", "library");
    assert.deepEqual(navigated, []);
    assert.equal(doc.activeElement, doc.getElementById("page-title"));
    assert.match(doc.getElementById("studio-start-note").textContent, /Every artifact here is hidden/);
  }, { cards: [{ id: "onlyHidden", updated: "2026-12-01T10:00:00Z", hidden: true }] });

  await withGallery(async ({ doc }) => {
    assert.equal(doc.getElementById("empty").hidden, false);
    assert.equal(doc.getElementById("empty-title").textContent, "No artifacts here yet");
    assert.equal(doc.querySelector('[data-empty-action="starters"]').hidden, false);
    assert.equal(doc.querySelector('[data-empty-action="reset"]').hidden, true);
  }, { layout: "studio", path: "/?browse=1" });
});

test("a filtered empty result offers Clear filters and the Studio return has an accessible name", async () => {
  await withGallery(async ({ win, doc }) => {
    const search = doc.getElementById("q");
    search.value = "nothing matches";
    search.dispatchEvent(new win.Event("input"));
    const reset = doc.querySelector('[data-empty-action="reset"]');
    assert.equal(reset.hidden, false);
    assert.equal(doc.getElementById("empty-title").textContent, "No matching artifacts");
    reset.click();
    assert.equal(search.value, "");
    assert.equal(doc.activeElement, search);
    assert.equal(doc.getElementById("empty").hidden, true);
    assert.equal(doc.querySelector('[data-ui="studio-return"]').getAttribute("aria-label"), "Back to Studio");
  }, { layout: "studio", path: "/?browse=1", cards: startCards });
});

test("Studio Browse returns to its saved artifact when the document has no referrer", async () => {
  await withGallery(async ({ win, doc }) => {
    assert.equal(doc.referrer, "");
    const back = doc.querySelector('[data-ui="studio-return"]');
    assert.equal(back.getAttribute("href"), "/older-artifact");
  }, { layout: "studio", path: "/?browse=1", studioReturn: "/older-artifact", noReferrer: true });
});

test("gallery-card navigation records an explicit viewer return when referrers are disabled", async () => {
  const script = await readText("assets/workspace-shell.js");
  assert.match(script, /if \(event\.defaultPrevented \|\| event\.button !== 0 \|\| event\.metaKey \|\| event\.ctrlKey \|\| event\.shiftKey \|\| event\.altKey\) return;/);
  const record = new Function("location", "sessionStorage", script.slice(script.indexOf("  function rememberViewerTransition"), script.indexOf("  window.ArtifactWorkspace.rememberViewerTransition")) + "\nreturn rememberViewerTransition;");
  const values = [];
  const track = record(new URL("https://example.test/?browse=1"), {setItem: (key, value) => values.push(JSON.parse(value))});
  for (const target of ["https://other.test/artifact", "/settings", "/raw/foo", "/?browse=1"]) track(target);
  assert.equal(values.length, 0);
  track("/article?view=expanded");
  assert.equal(values.length, 1);
  assert.equal(values[0].from, "/");
  assert.equal(values[0].to, "/article");
});

test("grid cards carry the full card hierarchy and the Library offers the starter catalogue", async () => {
  const [template, css] = await Promise.all([
    readGallery(),
    readText("assets/gallery-workspace.css"),
  ]);
  const label = template.slice(template.indexOf('<div class="label">'), template.indexOf("</article>{% endfor %}"));
  // Organization and category with the favorite, then title, description, facts and the footer.
  const order = ['class="card-overline"', 'data-action="favorite"', 'class="card-title"', 'class="desc', 'class="facts"',
    'class="view-badge"', 'class="card-format"', 'class="card-footer"', 'class="card-history"', 'class="card-byline"',
    "<time ", 'class="card-review-slot"', 'class="actions"', 'data-action="share"', 'data-action="more"'];
  let at = -1;
  for (const marker of order) {
    const next = label.indexOf(marker, at + 1);
    assert.ok(next > at, `${marker} follows the previous card part`);
    at = next;
  }
  assert.match(label, /class="card-history" href="\/{{ card.id }}\?panel=history" aria-label="v{{ card.revision }} version history for {{ card.title }}">v{{ card.revision }}<\/a>/);
  assert.match(label, /{% if card.show_admin && card.sentiment_favorites \+ card.sentiment_up \+ card.sentiment_down > 0 %}<div class="sentiment" role="group"/);
  assert.match(label, /{% else if card.vote > 0 %}<span class="your-vote positive">Approved<\/span>{% else if card.vote < 0 %}<span class="your-vote negative">Needs work<\/span>/);
  assert.match(template, /\.library-main \.card \.label button\[data-action\] \{ display: none; \}/);
  assert.match(template, /{% block header_feedback %}[\s\S]*?<a class="library-starter" href="\/starters\?catalog=1" data-ui="use-starter" title="Use a starter">[\s\S]*?<span>Use a starter<\/span><\/a>\s*{% endblock %}/);
  // The grid no longer hides the description and facts that portal.css hid on every grid.
  assert.match(css, /\.library-main \.artifact-grid\[data-layout\] > \.card \.label > \.desc \{\s*display: -webkit-box;/);
  assert.match(css, /\.library-main \.artifact-grid\[data-layout\] > \.card \.label > \.facts \{\s*display: flex;/);
  assert.match(css, /\.workspace-shell \.workspace-account \.workspace-identity > strong \{\s*overflow: hidden;\s*text-overflow: ellipsis;\s*white-space: nowrap;/);
});

test("All artifacts in navigation clears a previous search while keeping sort order", async () => {
  await withGallery(async ({ win, doc }) => {
    const nav = doc.querySelector('[data-ui="nav-artifacts"]');
    assert.equal(doc.querySelectorAll(".card:not([hidden])").length, 1);
    assert.equal(new URL(nav.href).searchParams.has("q"), false);
    nav.click();
    assert.equal(doc.getElementById("q").value, "");
    assert.equal(doc.querySelectorAll(".card:not([hidden])").length, startCards.length);
    assert.equal(new URL(win.location.href).searchParams.get("sort"), "title");
  }, { layout: "studio", path: "/?browse=1&q=older&sort=title", cards: startCards });
});

test("the shortened account email keeps its full value as a tooltip", async () => {
  await withGallery(async ({ doc }) => {
    const identity = doc.querySelector(".workspace-identity > strong");
    assert.equal(identity.title, "appearance-owner@example.test");
    assert.equal(identity.textContent.trim(), "appearance-owner@example.test");
  });
});

test("the artifact grid offers Compact and Large previews and Large keeps two desktop columns", async () => {
  const [toolbar, css] = await Promise.all([
    readText("assets/collection-toolbar.js"),
    readText("assets/gallery-workspace.css"),
  ]);
  assert.match(css, /@media \(min-width: 761px\) \{\s*html\[data-collection-density="large"\] \.library-main \.artifact-grid:not\(\[data-layout="list"\]\) \{ grid-template-columns: repeat\(2, minmax\(0, 1fr\)\); \}/);
  const frame = document.createElement("iframe");
  frame.src = "/__harness__/blank.html";
  const loaded = new Promise(resolve => frame.addEventListener("load", resolve, { once: true }));
  document.body.append(frame);
  await loaded;
  try {
    const win = frame.contentWindow;
    const doc = win.document;
    doc.body.innerHTML = `<input id="q"><select id="sort"><option value="recent">Last updated</option></select>
      <section class="collection-tools"><select id="category-filter"><option value="all">Category</option></select>
        <div class="layout-toggle"><button data-layout="grid">Grid</button><button data-layout="list">List</button></div>
        <button data-reset-filters>Clear</button></section>
      <div id="collection-config" hidden></div><div id="collection-surface"></div>
      <div id="artifact-grid" data-layout="grid"></div>`;
    const state = { view: "all", selected: null, preferences: { previewSize: "compact" }, projectionReady: true };
    const density = [];
    win.ArtifactPortal = { getLibraryState: () => ({ q: "", category: "all", sort: "recent" }), saveLibraryState() {} };
    win.ArtifactCollections = {
      getState: () => state,
      setDensity: value => { density.push(value); state.preferences.previewSize = value; },
      setView() {},
      setLayout() {},
      launchCreate() {},
    };
    win.eval(toolbar);
    const row = doc.getElementById("library-view-size");
    const sync = () => win.CollectionToolbar.sync();
    // The artifact library itself offers the preview size; it no longer waits for Shelf or Ribbons.
    assert.equal(row.hidden, false);
    assert.equal(row.closest("#library-view-menu") !== null, true);
    doc.querySelector('[data-preview-size="large"]').click();
    assert.deepEqual(density, ["large"]);
    sync();
    assert.equal(doc.querySelector('[data-preview-size="large"]').getAttribute("aria-pressed"), "true");
    assert.equal(doc.querySelector('[data-preview-size="compact"]').getAttribute("aria-pressed"), "false");
    // List has no grid previews, so the row stays only while folder previews are shown.
    doc.getElementById("artifact-grid").dataset.layout = "list";
    doc.querySelector('.layout-toggle [data-layout="list"]').click();
    assert.equal(row.hidden, true);
    state.view = "ribbons";
    sync();
    assert.equal(row.hidden, false);
    state.selected = "folder-1";
    sync();
    assert.equal(row.hidden, true);
    doc.getElementById("artifact-grid").dataset.layout = "grid";
    sync();
    assert.equal(row.hidden, false);
  } finally {
    frame.remove();
  }
});

test("gallery inspector ignores replaced requests and rejects non-inspector HTML", async () => {
  await withGallery(async ({ win, doc }) => {
    const dialog = doc.getElementById("vinspector");
    const pending = [];
    win.fetch = (url, init) => new Promise(resolve => pending.push({url, init, resolve}));
    const open = (card, mode) => {
      const link = doc.createElement("a");
      link.href = "/" + card.dataset.id + "?panel=" + mode;
      card.append(link);
      link.click();
    };
    const [first, second] = doc.querySelectorAll(".card");
    open(first, "details");
    assert.equal(dialog.open, true);
    dialog.close();
    open(second, "history");
    assert.equal(pending[0].init.signal.aborted, true);
    assert.equal(pending[1].url, "/second");
    assert.equal(pending[1].init.headers["x-artifact-inspector"], "1");
    assert.equal(pending[1].init.redirect, "error");
    pending[1].resolve(new Response("<p id=unexpected>Sign in</p>"));
    await new Promise(resolve => setTimeout(resolve, 10));
    assert.equal(dialog.querySelector("#unexpected"), null);
    assert.match(dialog.textContent, /Could not load/);
    pending[0].resolve(new Response("<p id=stale>Old card</p>", {headers: {"x-artifact-inspector": "1"}}));
    await new Promise(resolve => setTimeout(resolve, 10));
    assert.equal(dialog.querySelector("#stale"), null);
    assert.equal(dialog.querySelector("h2").textContent, "Version history");
  }, {cards: [{id:"first", updated:"2026-03-01"}, {id:"second", updated:"2026-01-01"}]});
});
