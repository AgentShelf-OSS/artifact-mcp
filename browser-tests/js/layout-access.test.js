import { assert, readText, runInNewContext, test } from "./harness.js";

const ACCESS_TEMPLATES = [
  "templates/oauth-consent.html",
  "templates/oauth-grants.html",
  "templates/oauth-message.html",
  "templates/not-signed-in.html",
  "templates/access-retry.html"
];
const OAUTH_POLICY = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; font-src 'self'; img-src data:; form-action 'self'; base-uri 'none'";
const WIDTHS = [320, 390, 768, 1024, 1440];

const [templates, gatewayCss, retryCss, oauthCss, themeBoot] = await Promise.all([
  Promise.all(ACCESS_TEMPLATES.map((path) => readText(path))),
  readText("assets/not-signed-in.css"),
  readText("assets/access-retry.css"),
  readText("assets/oauth.css"),
  readText("assets/theme-boot.js")
]);
const template = (name) => templates[ACCESS_TEMPLATES.indexOf(`templates/${name}`)];

test("layout-access templates inline every style and script the page policy allows", () => {
  for (const [index, source] of templates.entries()) {
    const path = ACCESS_TEMPLATES[index];
    assert.ok(!/<link[^>]+stylesheet/i.test(source), `${path} links a stylesheet`);
    assert.ok(!/\ssrc=/i.test(source), `${path} loads a resource`);
    assert.ok(!/<img\b/i.test(source), `${path} loads an image`);
    assert.ok(source.includes("<script>{{ theme_boot }}</script>"), `${path} theme boot`);
    assert.ok(/<style>\{\{ css \}\}/.test(source), `${path} inline styles`);
    assert.ok(source.includes('class="brand"') && source.includes('class="mark"'), `${path} brand`);
  }
  for (const name of ["oauth-consent.html", "oauth-grants.html", "oauth-message.html"]) {
    assert.ok(template(name).includes('<meta name="referrer" content="no-referrer">'), name);
    assert.ok(template(name).includes('{% if look.account %} data-workspace-layout="{{ look.layout }}"'), name);
  }
});

test("layout-access consent posts to this origin and lets Deny skip organization validation", () => {
  const consent = template("oauth-consent.html");
  assert.match(consent, /<form class="oauth-form" method="post" action="\/oauth\/authorize">/);
  assert.match(consent, /<input type="hidden" name="ticket" value="\{\{ ticket \}\}">/);
  assert.match(consent, /<select id="oauth-org" name="org" required aria-describedby="oauth-org-note">/);
  assert.match(consent, /<label class="oauth-label" for="oauth-org">Organization<\/label>/);
  assert.match(consent, /name="decision" value="approve">Allow access/);
  assert.match(consent, /name="decision" value="deny" formnovalidate>Deny/);
  assert.equal((consent.match(/<form\b/g) || []).length, 1);
});

test("layout-access revoke confirms inside the viewer's own same-origin form", () => {
  const grants = template("oauth-grants.html");
  const revoke = grants.slice(grants.indexOf('<button class="btn" type="button" data-open-revoke'), grants.indexOf("</dialog>"));
  assert.ok(revoke.includes('Revoke<span class="sr-only"> {{ grant.client_name }}</span>'));
  assert.ok(revoke.includes('<dialog class="artifact-confirm-dialog" id="revoke-{{ grant.grant_id }}"'));
  assert.match(revoke, /<form method="post" action="\/settings\/oauth\/grants\/\{\{ grant.grant_id \}\}\/revoke"><input type="hidden" name="token" value="\{\{ grant.revoke_token \}\}">/);
  assert.ok(revoke.includes('data-close-revoke>Cancel</button>'));
  assert.ok(revoke.includes('type="submit">Disconnect</button>'));
  assert.match(grants, /role="status" data-ui="oauth-revoked"/);
  assert.match(grants, /<a class="btn" href="\/cdn-cgi\/access\/logout">Sign out<\/a>/);
  assert.match(grants, /<span class="access-identity" title="\{\{ email \}\}">/);
});

test("layout-access sign-in and handoff share one gateway stylesheet with theme contracts", () => {
  const body = (css) => css.slice(css.indexOf("*/") + 2);
  assert.equal(body(retryCss), body(gatewayCss));
  for (const css of [gatewayCss, retryCss]) {
    assert.ok(css.includes(':root[data-theme="dark"]'));
    assert.ok(css.includes("min-height:100dvh"));
    assert.ok(css.includes("@media(forced-colors:active)"));
    assert.ok(css.includes(':root[data-workspace-layout="studio"]'));
    assert.ok(css.includes('url("data:image/svg+xml,'));
  }
  const retry = template("access-retry.html");
  assert.match(retry, /<meta http-equiv="refresh" content="0;url=\{\{ target \}\}">/);
  assert.match(retry, /<a class="go" href="\{\{ target \}\}">/);
});

test("layout-access pages resolve the account theme, then the saved or system theme", () => {
  const boot = (dataset, legacy, systemDark) => {
    const root = { dataset: { ...dataset } };
    runInNewContext(themeBoot, {
      document: { documentElement: root },
      localStorage: { getItem: () => legacy },
      matchMedia: () => ({ matches: systemDark })
    });
    return root.dataset.theme;
  };
  const account = (layout, library = "", studio = "") => ({
    workspaceLayout: layout, theme: "", libraryTheme: library, studioTheme: studio
  });
  assert.equal(boot(account("studio"), "light", false), "dark");
  assert.equal(boot(account("studio", "dark", "light"), null, true), "light");
  assert.equal(boot(account("library"), "dark", false), "dark");
  assert.equal(boot(account("library"), null, true), "dark");
  assert.equal(boot(account("library", "light"), "dark", true), "light");
  assert.equal(boot({}, "dark", false), "dark");
  assert.equal(boot({}, null, true), undefined);
});

function consentMarkup() {
  const long = "a-very-long-member-address-for-wrapping@subdomain.organization.example.test";
  return `<main class="door oauth" aria-labelledby="t"><div class="door-art" aria-hidden="true"></div><div class="door-copy">
    <div class="brand"><span class="mark" aria-hidden="true">A</span><span><strong>Artifact MCP</strong><small>artifacts.example.test:3480</small></span></div>
    <p class="kicker">Connection request</p><h1 id="t">Allow Extraordinarily-Long-Unverified-Client-Name-Without-Spaces to use your artifacts?</h1>
    <p class="oauth-identity">Signed in as <strong>${long}</strong>. After you answer, you return to <code class="oauth-origin">http://127.0.0.1:47123</code>.</p>
    <form class="oauth-form"><div class="oauth-field"><label class="oauth-label" for="o">Organization</label><select id="o" required><option value="" disabled selected>Select an organization…</option><option>All organizations (limited to artifacts:read, artifacts:publish)</option></select></div>
    <section class="oauth-field"><h2>The app will be able to</h2><ul class="oauth-scopes"><li>Change visibility and create, list or revoke share links<code>artifacts:visibility</code></li></ul></section>
    <div class="actions"><button class="go" type="submit">Allow access</button><button class="btn" type="submit" formnovalidate>Deny</button></div></form></div></main>`;
}

function grantsMarkup() {
  return `<header class="access-bar"><a class="brand" href="/"><span class="mark">A</span><span><strong>Artifact MCP</strong></span></a>
    <nav class="access-account"><span class="access-identity" title="x"><strong>a-very-long-member-address@subdomain.organization.example.test</strong><small>Member</small></span><a class="go" href="/">Back to work</a><a class="btn" href="/">Sign out</a></nav></header>
    <main class="access-main oauth"><h1>Connected apps</h1><nav class="personal-tabs"><a href="/">Appearance</a><a href="/" aria-current="page">Connected apps</a></nav><ul class="access-grants"><li class="access-grant"><div class="access-grant-head"><h2>Trail Reader</h2><button type="button" class="btn" data-open-revoke="revoke-1">Revoke</button></div>
    <dl class="access-kv"><dt>Returns to</dt><dd><code>http://127.0.0.1:47123/an/unusually/long/redirect/path/segment</code></dd></dl></li></ul></main>`;
}

async function inFrame({ markup, bodyClass = "", layout, theme, width }, run) {
  const attributes = layout ? ` data-workspace-layout="${layout}" data-theme="${theme}"` : "";
  const html = `<!doctype html><html lang="en"${attributes}><head><meta charset="utf-8">
    <meta http-equiv="Content-Security-Policy" content="${OAUTH_POLICY}">
    <script>window.violations = []; addEventListener('securitypolicyviolation', event => violations.push(event.effectiveDirective + ' ' + event.blockedURI));</script>
    <style>${gatewayCss}${oauthCss}</style></head><body class="${bodyClass}">${markup}</body></html>`;
  const url = URL.createObjectURL(new Blob([html], { type: "text/html" }));
  const frame = document.createElement("iframe");
  frame.title = "layout-access";
  frame.width = String(width);
  frame.height = "800";
  try {
    const loaded = new Promise((resolve) => frame.addEventListener("load", resolve, { once: true }));
    frame.src = url;
    document.body.append(frame);
    await loaded;
    await run(frame.contentDocument, frame.contentWindow);
  } finally {
    frame.remove();
    URL.revokeObjectURL(url);
  }
}

test("layout-access gateway and Connected apps fit 320 to 1440 pixels in both layouts and themes", async () => {
  const looks = [[null, null], ["library", "light"], ["library", "dark"], ["studio", "light"], ["studio", "dark"]];
  const backgrounds = new Map();
  for (const [layout, theme] of looks) {
    for (const width of WIDTHS) {
      for (const page of [{ markup: consentMarkup() }, { markup: grantsMarkup(), bodyClass: "access-page" }]) {
        await inFrame({ ...page, layout, theme, width }, (doc, win) => {
          const label = `${layout || "anonymous"} ${theme || ""} ${width} ${page.bodyClass || "door"}`;
          const root = doc.documentElement;
          assert.ok(root.scrollWidth <= root.clientWidth + 1, `${label}: ${root.scrollWidth} > ${root.clientWidth}`);
          const blocked = Array.from(win.violations).filter((entry) => !entry.startsWith("font-src"));
          assert.deepEqual(blocked, [], `${label} violated the page policy`);
          if (page.bodyClass) {
            const bar = doc.querySelector(".access-bar").getBoundingClientRect();
            assert.ok(bar.width <= root.clientWidth + 1, label);
            for (const action of doc.querySelectorAll(".access-bar a")) {
              const box = action.getBoundingClientRect();
              assert.ok(box.right <= root.clientWidth + 1 && box.width > 0, `${label}: ${action.textContent} is off screen`);
            }
            return;
          }
          const door = win.getComputedStyle(doc.querySelector(".door"));
          const columns = door.gridTemplateColumns.split(" ").length;
          assert.equal(columns, width <= 700 ? 1 : 2, `${label} columns`);
          assert.equal(door.borderTopWidth, layout === "studio" ? "0px" : "1px", `${label} card border`);
          const art = win.getComputedStyle(doc.querySelector(".door-art"));
          assert.ok(art.backgroundImage.startsWith('url("data:image/svg+xml'), label);
          const allow = doc.querySelector(".go").getBoundingClientRect();
          assert.ok(allow.height >= 44, `${label}: Allow is ${allow.height}px tall`);
          if (width === 1440) backgrounds.set(`${layout} ${theme}`, win.getComputedStyle(doc.body).backgroundColor);
        });
      }
    }
  }
  assert.notEqual(backgrounds.get("library light"), backgrounds.get("library dark"));
  assert.notEqual(backgrounds.get("library dark"), backgrounds.get("studio dark"));
  assert.equal(backgrounds.get("library light"), "rgb(245, 244, 238)");
});
