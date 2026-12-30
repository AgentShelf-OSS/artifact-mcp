import { test, assert, readText } from "./harness.js";

// The trusted MCP review resource ships verbatim. Keep its policy and self-contained palette
// under the visual contract, alongside the real-frame tests in mcp-review-app.test.js.
test("MCP review app keeps its locked-down policy and shared workspace palette", async () => {
  const review = await readText("assets/mcp-review-app.html");
  const workspace = await readText("assets/workspace-shell.css");

  const policy = review.match(/http-equiv="Content-Security-Policy" content="([^"]+)"/)?.[1];
  assert.equal(policy, "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'");
  assert.doesNotMatch(review, /<iframe|\.innerHTML|<script[^>]+src=|<link\b/i);
  assert.match(review, /event\.source !== window\.parent/);
  assert.match(review, /@media \(forced-colors: active\)/);
  for (const [local, shared] of [["canvas", "bg"], ["surface", "panel"], ["solid", "solid"], ["focus", "focus"], ["accent", "accent"]]) {
    assert.equal(
      review.match(new RegExp(`--${local}: ([^;]+);`))?.[1],
      workspace.match(new RegExp(`--workspace-${shared}: ([^;]+);`))?.[1],
    );
  }
});
