# MCP clients and connection problems

Artifact MCP serves one endpoint, `POST /mcp`, over streamable HTTP. It has no stdio or SSE transport.
A client needs that URL and an API key or an OAuth access token. [MCP API and tools](mcp-api.md)
describes both protocol versions and the negotiation rules.

## Checked clients

Each client was connected to a local server at version 1.35.0 with an API key on 2026-12-30. The protocol is
what the client negotiated without any version setting.

| Client | Protocol | Checked |
|---|---|---|
| Claude Code 2.1.354 | `2026-07-28` | Connect, list tools, publish, list and read an artifact |
| Codex CLI 0.177.3 | `2025-06-18` | Connect, list tools, publish, list and read an artifact |
| Gemini CLI 0.49.0 | `2025-06-18` | Connect only |
| OpenCode 1.19.6 | `2025-06-18` | Connect and list tools |

Not checked: OAuth sign-in from these clients, and any client that is not in the table. A client that
implements either protocol version over streamable HTTP should work. The
[conformance suite](../conformance/README.md) is the reference for the server's behavior in both versions;
the table only records which client uses which one.

A `2025-06-18` client gets the 34 tools of the legacy catalog. Tools and arguments marked "Modern MCP" in the
[tool catalog](mcp-api.md#tool-catalog) need `2026-07-28`.

## Client setup

Keep the key in an environment variable, here `ARTIFACT_MCP_KEY`, and out of files that you commit.

Claude Code, in `.mcp.json`:

```json
{
  "mcpServers": {
    "artifacts": {
      "type": "http",
      "url": "https://artifact.example.com/mcp",
      "headers": { "Authorization": "Bearer ${ARTIFACT_MCP_KEY}" }
    }
  }
}
```

Codex CLI, in `~/.codex/config.toml`:

```toml
[mcp_servers.artifacts]
url = "https://artifact.example.com/mcp"
bearer_token_env_var = "ARTIFACT_MCP_KEY"
```

Gemini CLI, in `~/.gemini/settings.json`. It connects only in a folder that you trust:

```json
{
  "mcpServers": {
    "artifacts": {
      "httpUrl": "https://artifact.example.com/mcp",
      "headers": { "Authorization": "Bearer $ARTIFACT_MCP_KEY" }
    }
  }
}
```

OpenCode, in `opencode.json`:

```json
{
  "mcp": {
    "artifacts": {
      "type": "remote",
      "url": "https://artifact.example.com/mcp",
      "oauth": false,
      "headers": { "Authorization": "Bearer {env:ARTIFACT_MCP_KEY}" }
    }
  }
}
```

## Find out who refused the request

Send one request by hand:

```sh
curl -sS -i https://artifact.example.com/mcp \
  -H "Authorization: Bearer $ARTIFACT_MCP_KEY" -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"ping"}'
```

Every answer to an MCP `POST` that Artifact MCP handles is JSON and has an `X-Request-Id` header that starts
with `mcp_`. Search the server log for that ID. The one exception is the server's own `429`, which is JSON
without that header. If the answer is an HTML page or a redirect to a login page, Cloudflare or another proxy
sent it, and the server log has no entry for it.

| Answer | Meaning | What to do |
|---|---|---|
| `401`, code `-32001` | The key or token is missing, wrong, expired or revoked. | Check the `Authorization` header and the key. |
| `403`, `insufficient_scope` | The OAuth token lacks a scope, which the `WWW-Authenticate` header names. | Connect again with that scope. |
| `400`, code `-32022` | The client asked for a protocol version that the server does not have. `error.data.supported` lists the versions. | Update or configure the client. |
| `400`, code `-32020` | A `2026-07-28` request has headers that are missing or do not match its body. | Report it to the client's authors. Check that a proxy does not remove `Mcp-*` headers. |
| `400`, `invalid JSON` | The body is not JSON. | Fix the client. |
| `200`, code `-32600`, `-32601` or `-32602` | The request structure, the method or the arguments are wrong. | Read `error.message`. |
| `200`, `result.isError: true` | The tool ran and refused, for example because the artifact is unknown. | Read the text in `result.content`. |
| `405` | The request was not a `POST`. The server offers no event stream on `GET /mcp`. | Nothing to do if the client continues with `POST`. |
| `429`, code `-32029` | The server's request limit was reached. | Wait for the seconds in `Retry-After`, or see [ingress controls](ops/ingress-controls.md). |
| `302` or an HTML login page | Cloudflare Access protects `/mcp`. | Add the **Bypass** application from [Deploy behind Cloudflare Access](DEPLOY-CLOUDFLARE.md#bootstrap-order). |
| `403`, Cloudflare error `1010` | Cloudflare's Browser Integrity Check refused the client's `User-Agent`. | See below. |

### Clients that Cloudflare refuses

[Browser Integrity Check](https://developers.cloudflare.com/waf/tools/browser-integrity-check/) is on by
default and refuses some clients that are not browsers. Python's `urllib` with its default `User-Agent` got
[error 1010](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/cloudflare-1xxx-errors/error-1010/)
from a deployment of this server, while `curl` with the same key worked. The refused request never reaches
Artifact MCP, so no server setting can change this.

- In your own script, set a `User-Agent` that names it, for example `my-publisher/1.0`.
- If you cannot change the client, turn the check off for the path `/mcp` only, with a Cloudflare
  configuration rule or a custom rule that skips it. `/mcp` still requires a key or token.
- [Bot Fight Mode](https://developers.cloudflare.com/bots/get-started/bot-fight-mode/) can also challenge
  clients that are not browsers. It covers the whole domain and cannot be limited to a path.
