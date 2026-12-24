import { test, assert, readText } from "./harness.js";

const REVIEW_META = "com.agentshelf.artifact-mcp/review";
const AUDIT_META = "com.agentshelf.artifact-mcp/audit";
const artifact = {
  id: "review-calendar",
  title: "Launch calendar",
  description: "Track the milestones, approvals and dependencies for the next release.",
  org: "Platform",
  category: "Planning",
  publisher: "Release operations",
  revision: 3,
  url: "https://artifacts.test/a/review-calendar",
  thumbnailResourceUri: "artifact://review-calendar/thumbnail",
  canFeedback: true,
  canManage: false,
  isBundle: true,
};
const nextArtifact = {
  ...artifact,
  id: "second-result",
  title: "Operations handoff",
  thumbnailResourceUri: "artifact://second-result/thumbnail",
  publisher: "very-long-test-identity-without-spaces-for-the-compact-result@organization.example.test",
  canFeedback: false,
};
const structured = (value) => ({ structuredContent: value });

function thumbnail() {
  const canvas = document.createElement("canvas");
  canvas.width = 640;
  canvas.height = 360;
  const ctx = canvas.getContext("2d");
  ctx.fillStyle = "#f7f4eb";
  ctx.fillRect(0, 0, 640, 360);
  ctx.fillStyle = "#173f40";
  ctx.fillRect(0, 0, 640, 12);
  ctx.font = "36px Georgia";
  ctx.fillText("Launch calendar", 36, 77);
  ctx.font = "16px system-ui";
  ctx.fillText("RELEASE PLAN  /  Q3", 36, 112);
  ["Design review", "Feature freeze", "Release readiness"].forEach((name, index) => {
    const y = 157 + index * 61;
    ctx.fillStyle = "#e5eade";
    ctx.fillRect(36, y, 568, 45);
    ctx.fillStyle = "#173f40";
    ctx.fillText(name, 52, y + 29);
    ctx.fillRect(408 + 33 * index, y + 16, 116 - 13 * index, 14);
  });
  return { contents: [{ mimeType: "image/png", blob: canvas.toDataURL().split(",")[1] }] };
}

async function until(predicate, description) {
  const end = performance.now() + 3000;
  do {
    const value = predicate();
    if (value) return value;
    await new Promise((resolve) => requestAnimationFrame(resolve));
  } while (performance.now() < end);
  throw new Error(`Timed out waiting for ${description}`);
}

async function withHost(options, run) {
  const html = await readText("assets/mcp-review-app.html");
  const frame = document.createElement("iframe");
  frame.title = "Test chat host";
  // The opaque case runs the unmodified resource with the production isolation boundary.
  // The inspectable cases also allow same-origin access for DOM assertions from this fixture.
  frame.sandbox = options.opaque ? "allow-scripts" : "allow-scripts allow-same-origin";
  frame.style.cssText = "display:block;width:768px;height:980px;border:0";
  const messages = [];
  const tools = [];
  const links = [];
  const png = thumbnail();
  const send = (method, params) => frame.contentWindow.postMessage({ jsonrpc: "2.0", method, params }, "*");
  const result = (params) => send("ui/notifications/tool-result", params);
  const receive = async (event) => {
    if (event.source !== frame.contentWindow) return;
    const msg = event.data;
    messages.push({ ...msg, origin: event.origin });
    if (msg.id === undefined) return;
    const reply = { jsonrpc: "2.0", id: msg.id };
    switch (msg.method) {
      case "ui/initialize":
        if (options.initError) reply.error = { code: -32000, message: "Unavailable" };
        else reply.result = {
          hostCapabilities: options.resources === false ? {} : { serverResources: {}, serverTools: {} },
          hostContext: { theme: options.theme || "light" },
        };
        break;
      case "resources/read":
        reply.result = options.read ? await options.read(msg.params.uri, png) : png;
        break;
      case "ui/open-link":
        links.push(msg.params.url);
        if (options.refuseLinks) reply.error = { code: -32000, message: "Host declined" };
        else reply.result = {};
        break;
      case "tools/call":
        tools.push(msg.params);
        reply.result = await options.tool(msg.params.name, msg.params.arguments);
        break;
      default:
        throw new Error(`Unexpected app request ${msg.method}`);
    }
    frame.contentWindow?.postMessage(reply, "*");
  };

  window.addEventListener("message", receive);
  frame.srcdoc = html;
  document.body.append(frame);
  const find = (id) => frame.contentDocument.getElementById(id);
  const title = (expected) => until(() => find("artifact-title").textContent === expected, expected);
  const click = (id) => find(id).click();
  const escape = () => frame.contentDocument.activeElement.dispatchEvent(
    new frame.contentWindow.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })
  );
  try {
    const readyMethod = options.initError ? "ui/initialize" : "ui/notifications/initialized";
    await until(() => messages.some((msg) => msg.method === readyMethod), readyMethod);
    await run({ frame, messages, result, send, find, title, click, escape, tools, links });
  } finally {
    window.removeEventListener("message", receive);
    frame.remove();
  }
}

test("opaque host negotiates initialize, receives resize and loads the resource URI", async () => {
  await withHost({ opaque: true }, async ({ frame, messages, result }) => {
    assert.equal(frame.contentDocument, null);
    const init = messages.find((msg) => msg.method === "ui/initialize");
    assert.equal(init.origin, "null");
    assert.equal(init.params.protocolVersion, "2026-01-26");
    result({ _meta: { [REVIEW_META]: { artifacts: [artifact] } } });
    const read = await until(() => messages.find((msg) => msg.method === "resources/read"), "thumbnail request");
    assert.deepEqual(read.params, { uri: artifact.thumbnailResourceUri });
    await until(() => messages.some((msg) => msg.method === "ui/notifications/size-changed"
      && msg.params.width === 768 && msg.params.height > 100), "host resize notification");
  });
});

test("reader pages results, opens a historical bundle revision, handles refusal and can leave feedback", async () => {
  await withHost({
    refuseLinks: true,
    tool(name) {
      if (name === "list_revisions") return structured({ current: 3, revisions: [
        { revision: 3, title: artifact.title }, { revision: 2, title: "Earlier calendar" },
      ] });
      if (name === "submit_feedback") return structured({ submitted: true, revision: 3 });
      throw new Error(`Unexpected tool ${name}`);
    },
  }, async ({ frame, find, title, result, send, click, escape, messages, tools, links }) => {
    result(structured({ artifacts: [artifact, nextArtifact] }));
    await title(artifact.title);
    await until(() => find("preview-fallback").hidden, "thumbnail decoded");
    assert.equal(find("preview").querySelector("img").alt, "Thumbnail of Launch calendar");
    assert.equal(find("position").textContent, "1 / 2");
    assert.equal(find("previous").disabled, false);
    click("previous");
    await title(nextArtifact.title);
    assert.equal(find("position").textContent, "2 / 2");
    click("next");
    await title(artifact.title);
    assert.equal(find("position").textContent, "1 / 2");
    for (const id of ["share-action", "visibility-action", "delete-action"]) assert.equal(find(id).hidden, true);

    // A sibling sends valid-looking RPC. Only the parent can provide results or theme updates.
    const sibling = document.createElement("iframe");
    sibling.srcdoc = `<script>const target = Array.from(parent.document.querySelectorAll('iframe'))
      .find(frame => frame.title === 'Test chat host').contentWindow;
      target.postMessage({jsonrpc:'2.0',method:'ui/notifications/tool-result',params:{isError:true}}, '*');
      target.postMessage({jsonrpc:'2.0',method:'ui/notifications/host-context-changed',params:{theme:'light'}}, '*');
      parent.postMessage('sibling-sent', '*');</script>`;
    const siblingSent = (event) => event.source === sibling.contentWindow && event.data === "sibling-sent";
    let sent = false;
    const trackSibling = (event) => { if (siblingSent(event)) sent = true; };
    window.addEventListener("message", trackSibling);
    try {
      send("ui/notifications/host-context-changed", { theme: "dark" });
      await until(() => frame.contentDocument.documentElement.dataset.theme === "dark", "host context");
      document.body.append(sibling);
      await until(() => sent, "sibling message");
      assert.equal(find("artifact-title").textContent, artifact.title);
      assert.equal(frame.contentDocument.documentElement.dataset.theme, "dark");
    } finally {
      window.removeEventListener("message", trackSibling);
      sibling.remove();
    }

    click("open");
    await until(() => find("link-help").open, "link refusal fallback");
    assert.deepEqual(links, [artifact.url]);
    assert.match(find("notice").textContent, /did not allow this link/);
    click("revisions-action");
    const revision = await until(() => find("revision-list").querySelector('[aria-label="Open v2"]'), "historical revision");
    revision.click();
    await until(() => find("notice").textContent.includes("this revision"), "revision refusal");
    assert.equal(links.at(-1), "https://artifacts.test/raw/review-calendar/rev/2/");
    revision.focus();
    escape();
    assert.equal(find("revisions-panel").hidden, true);
    assert.equal(frame.contentDocument.activeElement, find("revisions-action"));

    click("feedback-action");
    assert.equal(frame.contentDocument.activeElement, find("feedback-body"));
    find("feedback-body").value = "  Confirm the freeze date.  ";
    find("feedback-body").dispatchEvent(new frame.contentWindow.Event("input", { bubbles: true }));
    find("next").focus();
    click("next");
    await title(nextArtifact.title);
    assert.equal(find("feedback-action").hidden, true);
    assert.equal(find("next").disabled, false);
    assert.equal(frame.contentDocument.activeElement, find("next"));
    click("previous");
    await title(artifact.title);
    click("feedback-action");
    assert.match(find("feedback-body").value, /Confirm the freeze/);
    click("feedback-submit");
    await until(() => find("notice").textContent, "feedback status");
    assert.equal(find("notice").textContent, "Feedback submitted for v3.");
    assert.equal(find("feedback-panel").hidden, true);
    assert.deepEqual(tools, [
      { name: "list_revisions", arguments: { id: artifact.id } },
      { name: "submit_feedback", arguments: { id: artifact.id, body: "Confirm the freeze date." } },
    ]);
    assert.match(find("notice").textContent, /Feedback submitted for v3/);
    assert.equal(frame.contentDocument.activeElement, find("feedback-action"));

    const geometry = (id) => find(id).getBoundingClientRect();
    for (const width of [320, 390, 768, 1024, 1440]) {
      const mark = messages.length;
      frame.style.width = `${width}px`;
      const size = await until(() => messages.slice(mark).find((msg) =>
        msg.method === "ui/notifications/size-changed" && msg.params.width === width), `resize ${width}px`);
      assert.ok(size.params.height > geometry("open").bottom);
      assert.equal(frame.contentDocument.documentElement.scrollWidth, width);
      assert.equal(geometry("preview-card").right <= geometry("artifact-title").left, width >= 768);
      assert.ok(geometry("open").right <= width);
    }

    result(structured({ artifacts: [] }));
    await title("No artifacts to review");
    for (const id of ["preview-card", "artifact-controls", "pager"]) assert.equal(find(id).hidden, true);
    result({ isError: true });
    await title("Artifacts could not be loaded");
    assert.match(find("description").textContent, /retry/);
    result(structured(artifact));
    await title(artifact.title);
  });
});

test("manager confirms visibility, share and audited deletion independently of feedback", async () => {
  const manager = { ...artifact, canManage: true, canFeedback: false };
  let validDeletion = false;
  await withHost({
    theme: "dark",
    resources: false,
    tool(name, args) {
      switch (name) {
        case "set_visibility": return structured({ id: args.id, hidden: args.hidden });
        case "create_share": return structured({ id: args.id, url: "https://artifacts.test/s/fixture" });
        case "delete_artifact": return {
          ...structured({ deleted: true }),
          _meta: { [AUDIT_META]: { outcome: validDeletion ? "deleted" : "rejected", artifactId: args.id } },
        };
        default: throw new Error(`Unexpected tool ${name}`);
      }
    },
  }, async ({ frame, find, result, send, title, click, escape, messages, tools, links }) => {
    result({ _meta: { [REVIEW_META]: { artifacts: [manager] } } });
    await title(artifact.title);
    const root = frame.contentDocument.documentElement;
    assert.equal(frame.contentWindow.getComputedStyle(root).colorScheme, "dark");
    send("ui/notifications/host-context-changed", { theme: "light" });
    await until(() => frame.contentWindow.getComputedStyle(root).colorScheme === "light", "host light palette");
    assert.equal(find("feedback-action").hidden, true);
    assert.equal(find("preview-fallback").textContent, "Preview unavailable");
    assert.equal(messages.some((msg) => msg.method === "resources/read"), false);

    click("visibility-action");
    assert.match(find("confirm-title").textContent, /Hide this artifact/);
    assert.equal(frame.contentDocument.activeElement, find("delete-cancel"));
    escape();
    assert.equal(frame.contentDocument.activeElement, find("visibility-action"));
    assert.equal(tools.length, 0);
    click("visibility-action");
    click("delete-confirm");
    await until(() => find("visibility").textContent === "Hidden", "hidden state");
    click("visibility-action");
    click("delete-confirm");
    await until(() => find("visibility").textContent === "Listed", "listed state");

    click("share-action");
    assert.match(find("confirm-copy").textContent, /24 hours/);
    click("delete-confirm");
    await until(() => find("share-action").textContent === "Open share link", "share ready");
    click("share-action");
    await until(() => links.length === 1, "share link opened via host");
    assert.deepEqual(links, ["https://artifacts.test/s/fixture"]);

    click("delete-action");
    click("delete-cancel");
    assert.equal(frame.contentDocument.activeElement, find("delete-action"));
    assert.equal(tools.length, 3);
    click("delete-action");
    click("delete-confirm");
    await until(() => find("notice").textContent.includes("did not confirm"), "missing audit outcome");
    assert.equal(find("artifact-title").textContent, artifact.title);
    validDeletion = true;
    click("delete-confirm");
    await title("No artifacts to review");
    assert.match(find("notice").textContent, /was deleted and recorded/);
    assert.deepEqual(tools, [
      { name: "set_visibility", arguments: { id: artifact.id, hidden: true } },
      { name: "set_visibility", arguments: { id: artifact.id, hidden: false } },
      { name: "create_share", arguments: { id: artifact.id, expires: "24h" } },
      { name: "delete_artifact", arguments: { id: artifact.id } },
      { name: "delete_artifact", arguments: { id: artifact.id } },
    ]);
  });
});

test("late thumbnail responses cannot replace the selected result preview", async () => {
  let respond;
  await withHost({
    read(uri, png) {
      if (uri === artifact.thumbnailResourceUri) return new Promise((resolve) => { respond = () => resolve(png); });
      return { contents: [] };
    },
  }, async ({ frame, messages, find, result, title, click }) => {
    result(structured({ artifacts: [artifact, nextArtifact] }));
    await title(artifact.title);
    await until(() => respond, "first read pending");
    click("next");
    await title(nextArtifact.title);
    await until(() => find("preview-fallback").textContent === "Preview unavailable", "fallback after missing thumbnail");
    respond();
    // Have the same host send another message after the reply so the result is deterministic.
    await until(() => messages.filter((msg) => msg.method === "resources/read").length === 2, "both reads");
    await new Promise((resolve) => frame.contentWindow.requestAnimationFrame(() => frame.contentWindow.requestAnimationFrame(resolve)));
    assert.equal(find("preview").querySelector("img"), null);
  });
});

test("initialization errors show a standalone retry instruction", async () => {
  await withHost({ initError: true }, async ({ find, title }) => {
    await title("Could not connect to the chat host");
    assert.match(find("description").textContent, /chat to retry/);
    assert.equal(find("artifact-controls").hidden, true);
  });
});
