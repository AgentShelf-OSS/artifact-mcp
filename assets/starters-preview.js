(function () {
  "use strict";

  const stage = document.getElementById("starter-stage");
  const fixtures = JSON.parse(stage.dataset.fixtures);
  const inspector = document.getElementById("starter-inspector");
  const activity = document.getElementById("starter-activity");
  const status = document.getElementById("starter-stage-status");
  const dialog = document.getElementById("starter-csv-confirm");
  const back = document.querySelector("[data-back-to-starters]");
  const catalog = new URL(back.href);
  const params = new URLSearchParams(location.search);
  for (const key of ["q", "kind", "uses", "starter"]) {
    if (params.has(key)) catalog.searchParams.set(key, params.get(key));
  }
  back.href = catalog.href;
  const objectUrls = new Map();
  let frame;
  let runtime;
  let pending;

  function log(text) {
    const row = document.createElement("li");
    row.textContent = text;
    activity.prepend(row);
    if (activity.childElementCount > 32) activity.lastElementChild.remove();
  }

  function cancelExport() {
    pending = undefined;
    if (dialog.open) dialog.close();
  }

  function revoke(url) {
    clearTimeout(objectUrls.get(url));
    objectUrls.delete(url);
    URL.revokeObjectURL(url);
  }

  function discard() {
    cancelExport();
    frame?.remove();
    frame = undefined;
    runtime = undefined;
    activity.replaceChildren();
    for (const url of objectUrls.keys()) revoke(url);
  }

  function mount() {
    discard();
    const next = document.createElement("iframe");
    next.className = "vframe";
    next.id = "starter-frame";
    next.title = stage.dataset.frameTitle;
    next.referrerPolicy = "no-referrer";
    next.setAttribute("sandbox", "allow-scripts");
    next.src = stage.dataset.frameSrc;
    frame = next;
    runtime = StarterPreviewRuntime.create(fixtures, {
      reminders: stage.dataset.reminders === "true",
      post: message => {
        if (frame === next) next.contentWindow?.postMessage(message, "*");
      },
      log,
    });
    let loaded = false;
    next.addEventListener("load", () => {
      if (frame !== next) return;
      if (loaded) mount();
      else loaded = true;
    });
    stage.append(next);
    log("Opened an isolated sample");
  }

  function requestExport(data) {
    if (stage.dataset.csv !== "true" || pending || document.querySelector("dialog[open]")) return;
    const csv = StarterPreviewRuntime.encodeCsv(data);
    if (!csv) return;
    pending = { csv, frame, opener: document.activeElement };
    document.getElementById("starter-csv-detail").textContent =
      `Save ${csv.filename} with ${csv.rowCount} ${csv.rowCount === 1 ? "data row" : "data rows"} plus the header.`;
    dialog.showModal();
  }

  window.addEventListener("message", event => {
    if (!frame || event.source !== frame.contentWindow || event.origin !== "null") return;
    if (event.data?.type === "download:csv") requestExport(event.data);
    else runtime.handle(event.data);
  });

  document.getElementById("starter-csv-cancel").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    if (dialog.open) return;
    const opener = pending?.opener;
    pending = undefined;
    if (opener?.isConnected) opener.focus();
  });
  document.getElementById("starter-csv-download").addEventListener("click", event => {
    if (!event.isTrusted || !dialog.open || !pending || pending.frame !== frame) return;
    const { csv, opener } = pending;
    cancelExport();
    const url = URL.createObjectURL(new Blob([csv.content], { type: "text/csv;charset=utf-8" }));
    const link = document.createElement("a");
    link.href = url;
    link.download = csv.filename;
    document.body.append(link);
    link.click();
    link.remove();
    objectUrls.set(url, setTimeout(() => revoke(url), 1000));
    if (opener?.isConnected) opener.focus();
    log(`Exported ${csv.rowCount} sample rows`);
  });

  const inspect = document.getElementById("starter-inspect");
  inspect.addEventListener("click", () => {
    inspector.hidden = !inspector.hidden;
    inspect.setAttribute("aria-expanded", String(!inspector.hidden));
  });
  document.getElementById("starter-reset").addEventListener("click", () => {
    mount();
    status.textContent = "Sample reset.";
  });
  document.getElementById("starter-teammate")?.addEventListener("click", () => {
    const edited = runtime.simulate();
    // Starters re-read shared state on this hint, so the edit appears at once.
    if (edited) frame?.contentWindow?.postMessage({ type: "starter:stale" }, "*");
    status.textContent = edited
      ? "A teammate edited a record. The sample shows the change as it would arrive."
      : "This sample has no matching record to edit.";
  });
  window.addEventListener("pagehide", () => {
    discard();
    status.textContent = "";
  });
  window.addEventListener("pageshow", event => {
    if (event.persisted) mount();
  });
  mount();
})();
