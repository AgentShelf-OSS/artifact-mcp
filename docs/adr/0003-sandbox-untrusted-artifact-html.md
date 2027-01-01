# ADR-0003: Sandbox raw artifacts and restrict network egress

- **Status:** Accepted
- **Date:** 2026-07-09
- **Amended:** 2026-07-22 (PBI-040); 2026-11-22 (egress limits stated, shell frame policy);
  2026-12-31 (`form-action 'none'`)

## Context

Published artifact code is agent-supplied, active, and untrusted. The viewer shell embeds it in a
sandboxed iframe without `allow-same-origin`, but users can also open `/raw/:id` directly. An iframe
attribute does not constrain a raw document opened as a top-level page. The existing response CSP
sandboxed raw documents but had no fetch directives, so scripts could make unrestricted `fetch`,
XHR, WebSocket, EventSource, or beacon requests.

PBI-040 measured all 62 production artifacts on 2026-07-22 before changing that contract. The only
external resource loads were:

- `cdn.jsdelivr.net`: scripts in 6 artifacts;
- `fonts.googleapis.com`: stylesheets in 2 artifacts; and
- `fonts.gstatic.com`: a font in 1 artifact.

There were no live outbound data calls. Text matches for `fetch()` and WebSocket were prose or code
samples inside documentation artifacts (one document contains 223 `<code>` elements), not executing
JavaScript. There were no XMLHttpRequest, `sendBeacon`, EventSource, or dynamic `import()` calls.
Other external hosts such as `docs.lusha.com`, `github.com`, and `fathom.video` appeared only in
`<a href>` navigation; `w3.org` and `schema.org` appeared as namespaces or microdata. CSP fetch
directives do not govern ordinary link navigation.

Artifacts rely on inline `<style>` and `<script>`. Self-contained resources can use `data:` or
`blob:` URLs, while multi-file bundles can load relative resources from the response origin. A bare
`default-src 'none'` would therefore break valid artifacts even though it would close network
egress.

## Decision

Every raw artifact response uses this exact enforcing policy:

```text
sandbox allow-scripts allow-popups allow-forms allow-modals; default-src 'none'; connect-src 'none'; script-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src 'self' data: blob: https://fonts.gstatic.com; img-src 'self' data: blob:; media-src 'self' data: blob:; worker-src 'self' blob:
```

Since 2026-12-31 the policy also ends with `form-action 'none'`; see the last amendment.

The policy is identical for HTML main documents, SVG, XML, CSS, images, other bundle files,
downloads, history representations, and public shares. Applying it in the shared raw-response helper
matches the previous sandbox coverage exactly. The sandbox capabilities are unchanged and
`allow-same-origin` remains absent, so an artifact document keeps an opaque origin.

`default-src 'none'` denies every unlisted fetch class. `connect-src 'none'` is stated explicitly so
the no-data-channel decision survives any later change to the default. It is safe for the current
corpus because the complete 62-artifact measurement found zero executing connect requests.

Inline script and style remain enabled because they are required by the artifacts. `'self'` is
allowed only for the resource classes used by relative multi-file bundle assets; the CSP self-origin
is the response URL's origin, so that source remains usable even though the sandbox gives executing
code an opaque origin. Non-network `data:` and `blob:` sources preserve self-contained images,
fonts, media, and workers. External presentation dependencies are allowlisted by directive and
scheme: jsDelivr can serve scripts, Google Fonts can serve stylesheets, and gstatic can serve fonts.
No external host is allowed by a broader directive than its measured use.

This allowlist is preferred to blocking all three hosts. Blocking would make the policy smaller,
but would degrade the 9 artifacts that use those resources. The accepted tradeoff is that those
three third-party hosts remain reachable for their narrow presentation classes; same-origin bundle
assets remain loadable; all other external fetch destinations and all connection APIs are denied.

The policy is enforced immediately with `Content-Security-Policy`, not
`Content-Security-Policy-Report-Only`. There is no CSP report collector, so Report-Only would produce
no actionable telemetry by itself. The completed inventory, the absence of live connect calls, and
the compatibility allowlist make the remaining breakage risk low enough to enforce now.

`Cross-Origin-Embedder-Policy: require-corp` is deliberately not added. Cross-origin isolation would
grant untrusted artifact code access to `SharedArrayBuffer` and higher-resolution timers, which are
Spectre primitives. That is a researched non-goal, not missing hardening.

A separate registrable domain for `/raw` is not a substitute for this policy. The current sandbox
without `allow-same-origin` gives each artifact an opaque origin, and egress restriction remains an
independent control.

## Consequences

- Executing artifact code cannot use fetch/XHR/WebSocket/EventSource/beacon or any unlisted resource
  type or network host.
- Existing inline behavior, relative bundle assets, self-contained data/blob resources, and the
  three measured presentation dependencies continue to work.
- Ordinary link navigation and the existing sandbox capabilities are unchanged; this decision
  restricts resource fetching and connection APIs rather than redefining navigation behavior.
- Every response path carries one byte-identical Node/Rust CSP value, frozen by native, parity, and
  conformance coverage.
- CSP and opaque-origin sandboxing reduce risk but do not make artifact code trustworthy.

## Amendment 2026-11-22: what the policy does not stop

The title and the first consequence above say more than the policy delivers. A review on
2026-11-22 tested the exact `DOCUMENT_SANDBOX` value in Chrome 157 with local listeners.

| Channel | Result |
| --- | --- |
| `fetch`, XHR, WebSocket, EventSource, `sendBeacon` | Blocked by `connect-src 'none'`. |
| WebRTC (`RTCPeerConnection` with a `stun:` or `turn:` server) | **Not blocked.** STUN binding requests reached the listener from a top-level `/raw` document and from the shell's sandboxed iframe. Adding the CSP `webrtc 'block'` directive changed nothing in that browser. The page chooses the server address and port, and a TURN username or a DNS label can carry data. |
| The frame navigating itself to another origin | Not blocked by this policy or by the iframe `sandbox` attribute. Blocked in the viewer shell since this amendment (see below). Still possible for a top-level `/raw` document. |
| Popups (`allow-popups`) | Not blocked. |
| Form submission (`allow-forms`, no `form-action`) | Not blocked at the time. Blocked since the amendment of 2026-12-31 (see below). |
| Requests to `cdn.jsdelivr.net`, `fonts.googleapis.com`, `fonts.gstatic.com` | Allowed by design; the request URL can carry data. |

So artifact code **can** send data out. No response header closes the WebRTC channel today. The
rule that follows is about what reaches the artifact, not about the sandbox: everything a shell
broker returns to an artifact (viewer state, live-data results, the viewer handle and display name,
a position after consent) must be treated as visible to that artifact's publisher. ADR-0026 does
not change this.

### Shell frame policy

The viewer shell response now carries `Content-Security-Policy: frame-src 'self'`. The embedding
document's `frame-src` applies to every navigation of its frames, whoever starts it. Tested in the
same browser: with the header, a navigation of the artifact frame to another origin sent no
request; navigation between bundle pages still worked.

This matters because the shell brokers identify their peer by window, not by document. Before the
header, an artifact could navigate its frame to a page on another origin. That page had no CSP at
all, kept the artifact's broker access, and inherited any consent the viewer had remembered.

### Consent is bound to a version

"Always allow" for location, background location and notifications was remembered per artifact id.
It is now remembered for one body digest. A later revision is different code, possibly from a
different publisher key, and asks again.

## Amendment 2026-12-31: forms cannot submit

`DOCUMENT_SANDBOX` now ends with `form-action 'none'`, as decided in ADR-0026 (owner decision 4b).
`allow-forms` stays, because without it the browser does not run a form's `submit` handler.

- A form that the artifact's own script handles works as before.
- A form cannot send its fields anywhere: not to another site, not in a new tab, and not to another
  page of the same bundle. Use script or a link for these.

This closes one channel. Links and popups can still carry data in a URL, and the other channels in
the table above are unchanged.
