import { test, assert, readText } from "./harness.js";

// The viewer folder dialog in assets/shell/19-viewer-library.js, driven through
// its real DOM with deferred reviewJson answers. The navigation and collections
// answers are resolved first so the create button is enabled; the covers answer
// is then held back to exercise what happens while it is in flight.

const flush = async () => { for (let i = 0; i < 10; i++) await new Promise(resolve => setTimeout(resolve, 0)); };

async function withViewerLibrary(run) {
  const frame = document.createElement("iframe");
  frame.src = "/__harness__/blank.html";
  const loaded = new Promise(resolve => frame.addEventListener("load", resolve, { once: true }));
  document.body.append(frame);
  await loaded;
  try {
    const win = frame.contentWindow;
    const doc = win.document;
    doc.body.innerHTML = `
      <button id="viewer-nav-toggle">Navigation</button>
      <div id="workspace-nav">
        <select id="org-filter" aria-label="Filter by organization" disabled>
          <option value="all">All organizations</option>
        </select>
        <div class="viewer-library">
          <a href="/?browse=1&amp;view=all" data-filter-view="all"><span>All artifacts</span><small data-library-total="all"></small></a>
          <a href="/?browse=1&amp;view=favorites" data-filter-view="favorites"><span>Favorites</span><small data-library-total="favorites"></small></a>
          <a href="/?browse=1&amp;view=review" data-filter-view="review"><span>Needs review</span><small data-library-total="review"></small></a>
          <a href="/?browse=1&amp;view=archived" data-filter-view="archived"><span>Archive</span><small data-library-total="archived"></small></a>
          <div id="workspace-folders">
            <button id="collection-rail-create" hidden>New folder</button>
            <div id="collection-rail-rows"></div>
            <a href="/?collectionStatus=uncollected" data-filter-view="uncollected"><span>Unfiled</span><small data-library-total="uncollected"></small></a>
          </div>
        </div>
      </div>
      <dialog id="viewer-new-folder">
        <form class="folder-editor" method="dialog">
          <label>Organization<select name="org" required><option value="">Choose an organization…</option></select></label>
          <small data-folder-scope hidden></small>
          <label>Folder name<input name="name" required autocomplete="off"></label>
          <label>Description<textarea name="description"></textarea></label>
          <label>Cover artifact<select name="coverArtifactId"><option value="">Automatic</option></select></label>
          <fieldset><legend>Folder color</legend>
            <label><input type="radio" name="color" value="#e4d3b4" checked>Sand</label>
            <input type="color" name="customColor" value="#e4d3b4">
          </fieldset>
          <div class="folder-preview" data-folder-live-preview>
            <div class="collection-preview-face"><img hidden alt=""><strong></strong><span></span></div>
          </div>
          <p class="category-error" role="alert"></p>
          <button type="button" data-dialog-close>Cancel</button>
          <button type="submit" value="create">Create folder</button>
        </form>
      </dialog>`;
    const pending = [];
    const posts = [];
    win.reviewJson = (url, init) => new Promise((resolve, reject) => {
      pending.push({ url, init, resolve, reject });
      if (init?.method === "POST") posts.push({ url, init });
    });
    win.reviewVisible = node => Boolean(node && node.isConnected);
    win.reviewOrg = "acme";
    win.viewerNavigationToggle = doc.getElementById("viewer-nav-toggle");
    let observerCallback = null;
    win.IntersectionObserver = class {
      constructor(callback) { observerCallback = callback; }
      observe() {}
    };
    win.ArtifactWorkspace = { setupFolderEditor: () => () => {} };

    const take = url => {
      const index = pending.findIndex(request => request.url === url);
      assert.notEqual(index, -1, `expected a pending request for ${url}; saw ${pending.map(r => r.url).join(", ")}`);
      return pending.splice(index, 1)[0];
    };
    const resolveUrl = async (url, body) => { take(url).resolve(body); await flush(); };
    const coversRequests = () => pending.filter(request => request.url.startsWith("/api/library?view=covers"));
    const dialog = doc.getElementById("viewer-new-folder");
    const form = dialog.querySelector("form");
    const fields = form.elements;
    const create = doc.getElementById("collection-rail-create");

    win.eval(await readText("assets/shell/19-viewer-library.js"));
    observerCallback([{ isIntersecting: true }]);
    await resolveUrl("/api/library?view=navigation", {
      orgs: [
        { org: "acme", all: 2, favorites: 0, review: 0, hidden: 0, archived: 0 },
        { org: "beta", all: 2, favorites: 0, review: 0, hidden: 0, archived: 0 },
      ],
    });
    await resolveUrl("/collections?org=acme&include=projection", { collections: [], uncollectedCount: 0 });
    assert.equal(create.hidden, false, "navigation load enables the create button");

    await run({
      win, doc, pending, posts, take, resolveUrl, coversRequests, dialog, form, fields, create,
      coverOptions: () => Array.from(fields.coverArtifactId.options, option => ({ value: option.value, label: option.text })),
      open: () => { create.click(); },
      submit: async () => { form.querySelector("[type=submit]").click(); await flush(); },
    });
  } finally {
    frame.remove();
  }
}

function coversBody(acmeCount = 250, betaCount = 2) {
  const acme = Array.from({ length: acmeCount }, (_, i) => {
    const id = `cover-${String(i + 1).padStart(3, "0")}`;
    return { id, title: `Cover ${id}` };
  }).reverse();
  const beta = Array.from({ length: betaCount }, (_, i) => {
    const id = `beta-${i + 1}`;
    return { id, title: `Beta ${id}` };
  });
  return { orgs: [{ org: "acme", artifacts: acme }, { org: "beta", artifacts: beta }] };
}

test("cover picker offers artifacts beyond the first 200 and submits the chosen cover", async () => {
  await withViewerLibrary(async ({ dialog, fields, coversRequests, open, submit, posts, resolveUrl }) => {
    open();
    assert.equal(coversRequests().length, 1);
    assert.equal(coversRequests()[0].url, "/api/library?view=covers");
    // The picker stays empty and disabled until the answer arrives.
    assert.deepEqual(fields.coverArtifactId.options.length, 1);
    assert.equal(fields.coverArtifactId.disabled, true);
    fields.name.value = "Beyond 200";
    await resolveUrl("/api/library?view=covers", coversBody());
    assert.equal(fields.name.value, "Beyond 200", "typing before the answer does not lose the name");
    const options = Array.from(fields.coverArtifactId.options);
    assert.equal(options.length, 251);
    assert.equal(options.at(-1).value, "cover-001", "the oldest artifact, beyond the 200th, is offered");
    assert.equal(fields.coverArtifactId.disabled, false);
    fields.coverArtifactId.value = "cover-001";
    await submit();
    await resolveUrl("/collections", {});
    assert.equal(dialog.open, false, "a successful create closes the dialog");
    assert.equal(posts.length, 1);
    assert.deepEqual(JSON.parse(posts[0].init.body), {
      org: "acme", name: "Beyond 200", description: "", color: "#e4d3b4",
      coverArtifactId: "cover-001", artifactIds: ["cover-001"],
    });
  });
});

test("changing the organization in the dialog changes the covers", async () => {
  await withViewerLibrary(async ({ win, fields, open, resolveUrl }) => {
    open();
    await resolveUrl("/api/library?view=covers", coversBody(2, 2));
    assert.deepEqual(
      Array.from(fields.coverArtifactId.options, option => option.value),
      ["", "cover-002", "cover-001"],
    );
    fields.coverArtifactId.value = "cover-001";
    fields.org.value = "beta";
    fields.org.dispatchEvent(new win.Event("change"));
    assert.deepEqual(
      Array.from(fields.coverArtifactId.options, option => option.value),
      ["", "beta-1", "beta-2"],
    );
    assert.equal(fields.coverArtifactId.value, "", "a cover from another organization is not kept");
  });
});

test("an organization chosen and a name typed before covers arrive survive the answer", async () => {
  await withViewerLibrary(async ({ win, fields, open, resolveUrl }) => {
    open();
    fields.name.value = "Chosen early";
    fields.org.value = "beta";
    fields.org.dispatchEvent(new win.Event("change"));
    assert.equal(fields.coverArtifactId.disabled, true);
    await resolveUrl("/api/library?view=covers", coversBody(2, 2));
    assert.equal(fields.name.value, "Chosen early");
    assert.deepEqual(
      Array.from(fields.coverArtifactId.options, option => option.value),
      ["", "beta-1", "beta-2"],
    );
  });
});

test("a failed cover request leaves the dialog usable with Automatic", async () => {
  await withViewerLibrary(async ({ dialog, fields, open, submit, posts, take, resolveUrl }) => {
    open();
    take("/api/library?view=covers").reject(new Error("Request failed."));
    await flush();
    assert.match(dialog.querySelector("[role=alert]").textContent, /Cover choices unavailable/);
    assert.equal(fields.coverArtifactId.disabled, true);
    assert.deepEqual(Array.from(fields.coverArtifactId.options, option => option.value), [""]);
    fields.name.value = "No cover";
    await submit();
    await resolveUrl("/collections", {});
    assert.equal(dialog.open, false);
    assert.deepEqual(JSON.parse(posts[0].init.body), {
      org: "acme", name: "No cover", description: "", color: "#e4d3b4", artifactIds: [],
    });
  });
});

test("a late cover answer from a closed dialog does not fill a reopened dialog", async () => {
  await withViewerLibrary(async ({ dialog, fields, open, resolveUrl, take, coversRequests }) => {
    open();
    assert.equal(coversRequests().length, 1);
    dialog.close();
    await flush();
    open();
    assert.equal(coversRequests().length, 2);
    take("/api/library?view=covers").resolve(coversBody(1, 0));
    await flush();
    assert.deepEqual(Array.from(fields.coverArtifactId.options, option => option.value), [""],
      "the stale answer is ignored");
    await resolveUrl("/api/library?view=covers", coversBody(1, 1));
    assert.deepEqual(Array.from(fields.coverArtifactId.options, option => option.value),
      ["", "cover-001"]);
  });
});
