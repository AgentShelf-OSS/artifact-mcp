import { test, assert, readText, readParts } from "./harness.js";

test("gallery places search, organization and counted status in the shared workspace", async () => {
  const template = await readText("templates/gallery.html");
  assert.match(template, /block header_content %}[\s\S]*?<input id="q"/);
  assert.match(template, /block nav_organization %}[\s\S]*?<select id="org-filter" aria-label="Filter by organization">/);
  assert.match(template, /block nav_all_count %}<small data-library-total="all"/);
  assert.match(template, /block nav_status %}[\s\S]*?data-filter-view="favorites"/);
  assert.match(template, /data-library-total="review"/);
  assert.match(template, /{% if viewer_is_admin %}<a[^>]*data-filter-view="hidden"/);
  assert.match(template, /data-library-total="uncollected"/);
  assert.match(template, /<noscript>[\s\S]*?\.workspace-rail \{ display: block; position: static;/);
  assert.match(template, /<section class="collection-tools" aria-label="Artifact library controls">/);
  assert.match(template, /id="library-filters-toggle"[^>]*aria-controls="library-filter-panel"/);
  assert.match(template, /<select id="category-filter" aria-label="Filter by category">/);
  assert.match(template, /<select id="sort" aria-label="Sort artifacts">/);
  assert.match(template, /data-layout="grid"[^>]*aria-label="Grid"/);
  assert.match(template, /data-layout="list"[^>]*aria-label="List"/);
  assert.match(template, /id="count" role="status" aria-live="polite"/);
});

test("gallery actions keep the viewer routes and mount one shared share panel", async () => {
  const [template, script, toolbar, styles] = await Promise.all([
    readText("templates/gallery.html"),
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
  assert.match(script, /requestAnimationFrame\(function \(\) \{ window\.scrollTo\(0, returnScrollY\); \}\)/);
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
    readText("templates/gallery.html"),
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
