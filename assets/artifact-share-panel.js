(function () {
  "use strict";

  const timestampFormat = new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    timeZoneName: "short",
  });

  function timestamp(prefix, value) {
    const text = document.createElement("span");
    text.append(prefix + " ");
    const iso = String(value).replace(" ", "T");
    const date = new Date(/[zZ]|[+-]\d{2}:?\d{2}$/.test(iso) ? iso : iso + "Z");
    if (Number.isNaN(date.getTime())) {
      text.append(String(value));
    } else {
      const time = document.createElement("time");
      time.dateTime = date.toISOString();
      time.textContent = timestampFormat.format(date);
      text.append(time);
    }
    return text;
  }

  function expiryLabel(value) {
    return value ? timestamp("Expires", value) : document.createTextNode("No expiration");
  }

  function expiryValue(choice, date) {
    if (choice === "1h" || choice === "7d") {
      const hours = choice === "1h" ? 1 : 7 * 24;
      return new Date(Date.now() + hours * 60 * 60 * 1000).toISOString();
    }
    if (choice === "date") {
      if (!date || Date.parse(date) <= Date.now()) throw new Error("Choose a future date.");
      return date;
    }
    return choice;
  }

  // Include artifact-share-panel.html and pass the page's mutation-aware Fetch function.
  // Open with an authorized artifact ID when the panel is shown; close when it is dismissed.
  // Only the owner or an administrator may see or change public links; the server refuses others.
  function mount(root, { publicBaseUrl, fetch: request }) {
    const base = publicBaseUrl.replace(/\/+$/, "");
    const internal = root.querySelector("[data-share-internal]");
    const publicLinks = root.querySelector("[data-share-public]");
    const list = root.querySelector("[data-share-list]");
    const listState = root.querySelector("[data-share-list-state]");
    const form = root.querySelector("[data-share-form]");
    const expiry = form.elements.namedItem("expiry");
    const date = form.elements.namedItem("date");
    const dateField = root.querySelector("[data-share-date]");
    const create = form.querySelector('button[type="submit"]');
    const status = root.querySelector("[data-share-status]");
    const pendingWrites = new Map();
    let active = null;

    function announce(message, error = false) {
      status.textContent = message;
      status.toggleAttribute("data-error", error);
    }

    function setBusy(view, busy) {
      view.busy = busy;
      if (view === active) create.setAttribute("aria-disabled", String(busy));
    }

    async function requestJson(path, options, errorMessage) {
      const headers = { accept: "application/json", ...options.headers };
      const response = await request(path, { ...options, headers });
      const body = response.status === 204 ? null : await response.json().catch(() => null);
      if (!response.ok) throw new Error(body?.error || errorMessage);
      return body;
    }

    function write(view, path, options, errorMessage) {
      const result = requestJson(path, options, errorMessage);
      pendingWrites.set(view.path, result);
      function clear() {
        if (pendingWrites.get(view.path) === result) pendingWrites.delete(view.path);
      }
      result.then(clear, clear);
      return result;
    }

    function grantUrl(token) {
      return base + "/s/" + encodeURIComponent(token);
    }

    function grantRow(view, grant) {
      const row = document.createElement("li");
      row.className = "artifact-share-link";
      row.dataset.shareToken = grant.token;
      const url = grantUrl(grant.token);

      const created = document.createElement("p");
      created.append(grant.created_at ? timestamp("Created", grant.created_at) : "Creation time unavailable");
      const dates = document.createElement("div");
      dates.className = "artifact-share-dates";
      const actions = document.createElement("div");
      actions.className = "artifact-share-actions";
      const expiry = document.createElement("strong");
      expiry.append(expiryLabel(grant.expires_at));
      dates.append(created, expiry);
      const open = document.createElement("a");
      open.className = "artifact-share-open";
      open.href = url;
      open.target = "_blank";
      open.rel = "noopener";
      open.textContent = url;
      open.setAttribute("aria-label", "Open public link " + url);
      const revoke = document.createElement("button");
      revoke.type = "button";
      revoke.className = "artifact-share-revoke";
      revoke.textContent = "Revoke";
      revoke.setAttribute("aria-label", "Revoke public link " + url);
      revoke.addEventListener("click", () => revokeGrant(view, grant, row, revoke, url));
      actions.append(dates, revoke);

      const link = document.createElement("div");
      link.className = "artifact-share-url";
      const input = document.createElement("input");
      input.type = "text";
      input.readOnly = true;
      input.value = url;
      input.hidden = true;
      input.className = "artifact-share-manual-url";
      input.setAttribute("aria-label", "Public link " + url);
      const copy = document.createElement("button");
      copy.type = "button";
      copy.textContent = "Copy";
      copy.setAttribute("aria-label", "Copy public link " + url);
      copy.addEventListener("click", () => copyLink(view, input));
      link.append(open, copy, input);
      row.append(actions, link);
      return row;
    }

    function paintEmpty() {
      listState.textContent = list.childElementCount ? "" : "No active public links.";
    }

    async function load(view) {
      const body = await requestJson(view.path + "/shares", {}, "Could not load public links.");
      if (view !== active) return;
      if (!Array.isArray(body?.shares)) throw new Error("Could not load public links.");
      const rows = body.shares.map(grant => grantRow(view, grant));
      list.replaceChildren(...rows);
      paintEmpty();
    }

    async function open(artifactId, canManage) {
      const view = { path: "/" + encodeURIComponent(artifactId), busy: false };
      active = view;
      setBusy(view, true);
      publicLinks.hidden = !canManage;
      create.disabled = !canManage;
      form.reset();
      dateField.hidden = true;
      internal.value = base + view.path;
      list.replaceChildren();
      listState.textContent = canManage ? "Loading public links…" : "";
      announce("");
      if (!canManage) return;
      try {
        const pending = pendingWrites.get(view.path);
        if (pending) await pending.catch(() => {});
        if (view === active) await load(view);
      } catch (error) {
        if (view === active) listState.textContent = error.message || "Could not load public links.";
      } finally {
        setBusy(view, false);
      }
    }

    function close() {
      active = null;
      create.disabled = true;
      internal.value = "";
      list.replaceChildren();
      listState.textContent = "";
      announce("");
    }

    async function copyLink(view, input) {
      if (!view || view !== active) return;
      try {
        await navigator.clipboard.writeText(input.value);
        if (view === active) announce("Link copied.");
      } catch {
        if (view !== active || !input.isConnected) return;
        input.hidden = false;
        input.focus();
        input.select();
        announce("Link selected. Copy it using your device’s copy command.");
      }
    }

    async function createGrant(event) {
      event.preventDefault();
      const view = active;
      if (!view || view.busy) return;
      setBusy(view, true);
      announce("");
      try {
        const expires = expiryValue(expiry.value, date.value);
        const grant = await write(view, view.path + "/share", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ expires }),
        }, "Could not create public link.");
        if (view !== active) return;
        if (!grant?.token) throw new Error("Could not read the new public link. Open Share again to refresh.");
        try {
          await load(view);
          if (view === active) announce("Public link created.");
        } catch {
          if (view !== active) return;
          list.prepend(grantRow(view, grant));
          paintEmpty();
          announce("Public link created. Could not refresh public links.", true);
        }
      } catch (error) {
        if (view === active) announce(error.message || "Could not create public link.", true);
      } finally {
        setBusy(view, false);
      }
    }

    async function revokeGrant(view, grant, row, revoke, url) {
      if (view !== active || view.busy) return;
      setBusy(view, true);
      let nextFocus;
      try {
        revoke.focus();
        const confirmed = await window.ArtifactDialogs.confirm({
          title: "Revoke public link?",
          subject: url,
          message: expiryLabel(grant.expires_at).textContent + ". Anyone using this link will lose access through it.",
          action: "Revoke link",
          danger: true,
        });
        if (!confirmed || view !== active) return;
        revoke.setAttribute("aria-disabled", "true");
        announce("");
        await write(view, view.path + "/shares/" + encodeURIComponent(grant.token),
          { method: "DELETE" }, "Could not revoke public link.");
        if (view !== active) return;
        if (document.activeElement === revoke) {
          const neighbor = row.nextElementSibling || row.previousElementSibling;
          nextFocus = neighbor?.querySelector(".artifact-share-revoke") || create;
        }
        row.remove();
        paintEmpty();
        announce("Public link revoked.");
      } catch (error) {
        if (view === active) announce(error.message || "Could not revoke public link.", true);
      } finally {
        revoke.removeAttribute("aria-disabled");
        setBusy(view, false);
        if (nextFocus) nextFocus.focus();
      }
    }

    root.querySelector("[data-share-copy]").addEventListener("click", () => copyLink(active, internal));
    expiry.addEventListener("change", () => {
      dateField.hidden = expiry.value !== "date";
      if (!dateField.hidden) date.focus();
    });
    form.addEventListener("submit", createGrant);
    return { open, close };
  }

  window.ArtifactSharePanel = { mount };
})();
