import { test, assert, readText } from "./harness.js";
import "/assets/dialogs.js";
import "/assets/artifact-share-panel.js";

const markup = await readText("templates/artifact-share-panel.html");
const base = "https://published.example.test/prefix";
const grant = {
  token: "fixture-public",
  created_at: "2026-12-01 12:30:00",
  expires_at: "2099-12-15T20:15:00.000Z",
};
const grantUrl = base + "/s/" + grant.token;
const reply = (body, status = 200) => ({ ok: status < 400, status, json: async () => body });
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

async function panel(fetch, run) {
  const host = document.createElement("div");
  host.innerHTML = markup;
  document.body.append(host);
  const root = host.querySelector("[data-artifact-share-panel]");
  const controller = window.ArtifactSharePanel.mount(root, { publicBaseUrl: base + "/", fetch });
  try {
    await run(controller, selector => root.querySelector(selector));
  } finally {
    controller.close();
    host.remove();
  }
}

test("uses the configured base and stored timestamps and exposes a manual copy fallback", async () => {
  await panel(async (path, { method }) => {
    assert.equal(path, "/guide/shares");
    assert.equal(method, undefined);
    return reply({ shares: [grant, { ...grant, token: "never", expires_at: null }] });
  }, async (controller, query) => {
    await controller.open("guide", true);
    const internal = query("[data-share-internal]");
    assert.equal(internal.value, base + "/guide");
    const row = query("[data-share-token=fixture-public]");
    assert.equal(row.querySelector("input").value, grantUrl);
    assert.equal(row.querySelector("a").href, grantUrl);
    assert.equal(row.querySelector("p time").dateTime, "2026-12-01T12:30:00.000Z");
    assert.equal(row.querySelector("strong time").dateTime, grant.expires_at);
    assert.equal(query("[data-share-token=never] strong").textContent, "No expiration");

    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async () => { throw new Error("Clipboard unavailable"); } },
    });
    try {
      query("[data-share-copy]").click();
      await tick();
      assert.equal(document.activeElement, internal);
      assert.equal(internal.selectionStart, 0);
      assert.equal(internal.selectionEnd, internal.value.length);
      assert.match(query("[data-share-status]").textContent, /Link selected/);
      row.querySelector(".artifact-share-url button").click();
      await tick();
      const manual = row.querySelector("input");
      assert.equal(manual.hidden, false);
      assert.equal(document.activeElement, manual);
      assert.equal(manual.selectionEnd, grantUrl.length);
    } finally {
      delete navigator.clipboard;
    }
  });
});

test("creates through the singular route and preserves all five expiry choices", async () => {
  const writes = [];
  await panel(async (path, init) => {
    if (!init.method) {
      assert.equal(path, "/guide/shares");
      return reply({ shares: writes.length ? [grant] : [] });
    }
    assert.equal(path, "/guide/share");
    assert.equal(init.method, "POST");
    writes.push(JSON.parse(init.body).expires);
    return reply({ ...grant, url: "https://wrong.example.test/s/fixture-public" });
  }, async (controller, query) => {
    await controller.open("guide", true);
    const select = query("select");
    const custom = query('input[type="date"]');
    const submit = query('button[type="submit"]');
    for (const choice of ["1h", "24h", "7d", "date", "never"]) {
      select.value = choice;
      select.dispatchEvent(new Event("change"));
      assert.equal(custom.closest("label").hidden, choice !== "date");
      custom.value = "2099-12-04";
      submit.click();
      await tick();
      assert.equal(query("[data-share-status]").textContent, "Public link created.");
      assert.equal(query("[data-share-list] input").value, grantUrl);
    }
    const [hour, day, week, customDate, never] = writes;
    assert.ok(Math.abs(Date.parse(hour) - Date.now() - 3_600_000) < 5000);
    assert.ok(Math.abs(Date.parse(week) - Date.now() - 7 * 86_400_000) < 5000);
    assert.deepEqual([day, customDate, never], ["24h", "2099-12-04", "never"]);
  });
});

test("keeps a failed revocation visible and restores focus after a retry", async () => {
  let deletes = 0;
  await panel(async (path, { method }) => {
    if (method === "DELETE") {
      assert.equal(path, "/guide/shares/fixture-public");
      deletes++;
      return deletes === 1 ? reply({ error: "Try again" }, 503) : reply({});
    }
    return reply({ shares: [grant] });
  }, async (controller, query) => {
    await controller.open("guide", true);
    const revoke = query(".artifact-share-revoke");
    for (let attempt = 0; attempt < 2; attempt++) {
      revoke.click();
      const dialog = document.querySelector(".artifact-confirm-dialog");
      assert.match(dialog.textContent, /Expires/);
      assert.equal(dialog.querySelector(".artifact-confirm-subject").textContent, grantUrl);
      assert.equal(document.activeElement, dialog.querySelector("[data-confirm-cancel]"));
      const closed = new Promise(resolve => dialog.addEventListener("close", resolve, { once: true }));
      dialog.querySelector(".artifact-confirm-primary").click();
      await closed;
      await tick();
      assert.equal(deletes, attempt + 1);
      if (!attempt) {
        assert.equal(query(".artifact-share-revoke"), revoke);
        assert.equal(document.activeElement, revoke);
        assert.equal(query("[data-share-status]").textContent, "Try again");
      }
    }
    assert.equal(query(".artifact-share-revoke"), null);
    assert.equal(document.activeElement, query('button[type="submit"]'));
  });
});

test("drops delayed lists and creation results after a gallery dialog changes artifacts", async () => {
  let finishList;
  let finishCreate;
  const paths = [];
  await panel((path, { method }) => {
    paths.push(path);
    if (path === "/slow/shares") return new Promise(resolve => { finishList = resolve; });
    if (method === "POST") return new Promise(resolve => { finishCreate = resolve; });
    return Promise.resolve(reply({ shares: [] }));
  }, async (controller, query) => {
    const slow = controller.open("slow", true);
    await controller.open("first", true);
    finishList(reply({ shares: [grant] }));
    await slow;
    assert.equal(query("[data-share-list]").childElementCount, 0);

    query('button[type="submit"]').click();
    controller.close();
    await controller.open("second", true);
    finishCreate(reply(grant));
    await tick();
    assert.equal(query("[data-share-internal]").value, base + "/second");
    assert.equal(query("[data-share-list]").childElementCount, 0);
    assert.equal(query("[data-share-status]").textContent, "");
    assert.deepEqual(paths, ["/slow/shares", "/first/shares", "/first/share", "/second/shares"]);
  });
});

test("shows only the internal link to a member who cannot manage the artifact", async () => {
  const paths = [];
  await panel(async path => {
    paths.push(path);
    return reply({ shares: [grant] });
  }, async (controller, query) => {
    const publicLinks = query("[data-share-public]");
    assert.equal(publicLinks.hidden, true);
    await controller.open("guide", true);
    assert.equal(publicLinks.hidden, false);
    assert.equal(query("[data-share-list]").childElementCount, 1);

    // The gallery reuses one panel, so nothing of the previous artifact may remain.
    controller.close();
    await controller.open("other", false);
    assert.equal(query("[data-share-internal]").value, base + "/other");
    assert.equal(publicLinks.hidden, true);
    assert.equal(query("[data-share-list]").childElementCount, 0);
    assert.equal(query('button[type="submit"]').disabled, true);
    assert.deepEqual(paths, ["/guide/shares"]);

    // The copy result must stay visible while the public links are hidden.
    assert.equal(publicLinks.contains(query("[data-share-status]")), false);
  });
});
