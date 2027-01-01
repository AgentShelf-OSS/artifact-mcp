// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! What an artifact in the viewer shell can and cannot reach.
//!
//! ADR-0003 (amended 2026-11-22) states the limits. This journey keeps these tested in a
//! real browser: the artifact CSP stops the connection APIs and form submission, and the shell's
//! `frame-src 'self'` stops the artifact frame from navigating to another origin. WebRTC is a known open channel and
//! is not asserted here, because it needs a non-loopback route that a test host may not have.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use browser_tests::e2e::{Case, Ctx};
use browser_tests::{Error, e2e_case, expect};

const SPEC: &str = "19-egress";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "an artifact in the shell cannot connect out or navigate its frame to another origin",
            shell_artifact_egress
        ),
        e2e_case!(
            SPEC,
            "an artifact form runs its script but cannot submit",
            artifact_form_submission
        ),
    ]
}

/// A second origin on loopback. It answers every request, so a request that the browser did
/// send would succeed, and it counts the connections it accepts. It runs on its own thread with
/// blocking sockets and lives until the test process exits.
fn other_origin() -> Result<(u16, Arc<AtomicUsize>), Error> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| Error::Assertion(format!("bind the second origin: {error}")))?;
    let port = listener
        .local_addr()
        .map_err(|error| Error::Assertion(format!("second origin address: {error}")))?
        .port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&accepted);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            counter.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                // The reply does not depend on the request, and a failed read or write only
                // ends this connection.
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut request = [0_u8; 1024];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\n\
                      Content-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
            });
        }
    });
    Ok((port, accepted))
}

fn artifact_html(port: u16) -> String {
    format!(
        r#"<!doctype html><title>egress</title><output id="result">running</output><button id="leave">leave</button><script>
const http = "http://127.0.0.1:{port}";
const out = {{}};
async function attempt(name, run) {{
  try {{ await run(); out[name] = "sent"; }} catch (_) {{ out[name] = "blocked"; }}
}}
(async () => {{
  await attempt("fetch", () => fetch(http + "/fetch", {{ mode: "no-cors" }}));
  await attempt("xhr", () => new Promise((ok, fail) => {{
    const request = new XMLHttpRequest();
    request.open("GET", http + "/xhr"); request.onload = ok; request.onerror = fail; request.send();
  }}));
  await attempt("websocket", () => new Promise((ok, fail) => {{
    const socket = new WebSocket("ws://127.0.0.1:{port}/ws"); socket.onopen = ok; socket.onerror = fail;
  }}));
  await attempt("eventsource", () => new Promise((ok, fail) => {{
    const source = new EventSource(http + "/events"); source.onopen = ok; source.onerror = fail;
  }}));
  try {{ navigator.sendBeacon(http + "/beacon", "x"); }} catch (_) {{}}
  document.getElementById("result").textContent = JSON.stringify(out);
}})();
document.getElementById("leave").onclick = () => {{ location.href = http + "/navigated"; }};
</script>"#
    )
}

/// A second origin whose counter is proven to work: it stands at 1 when this returns.
async fn reachable_origin() -> Result<(u16, Arc<AtomicUsize>), Error> {
    let (port, accepted) = other_origin()?;
    // Control: the second origin is reachable and the counter sees a connection.
    drop(TcpStream::connect(("127.0.0.1", port)).map_err(|error| {
        Error::Assertion(format!("the second origin is not reachable: {error}"))
    })?);
    for _ in 0..100 {
        if accepted.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 1, "control connection");
    Ok((port, accepted))
}

async fn shell_artifact_egress(t: Ctx) -> Result<(), Error> {
    let (port, accepted) = reachable_origin().await?;
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Egress {}", t.org),
            &artifact_html(port),
            None,
        )
        .await?;
    let id = artifact["id"].as_str().unwrap_or("").to_owned();

    let page = t.page().await?;
    page.goto(&format!("{}/{id}", t.base_url())).await?;
    let frame = page.frame_locator("#vframe");
    let result = frame.locator("#result");
    expect(&result)
        .to_have_text(
            r#"{"fetch":"blocked","xhr":"blocked","websocket":"blocked","eventsource":"blocked"}"#,
        )
        .await?;
    // The artifact then tries to navigate its own frame to the second origin. The blocked
    // navigation replaces the document, so it starts only after the result has been read. Give
    // the browser time to send that request if it is going to.
    frame.locator("#leave").click().await?;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        1,
        "the artifact reached the second origin: a connection API or a frame navigation got out"
    );
    page.close().await;
    Ok(())
}

fn form_html(port: u16) -> String {
    format!(
        r#"<!doctype html><title>forms</title><output id="handled"></output><output id="blocked"></output>
<form id="scripted" action="http://127.0.0.1:{port}/scripted"><button>script</button></form>
<form id="tab" action="http://127.0.0.1:{port}/tab" target="_blank"><input name="q" value="tab"><button>tab</button></form>
<form id="post" action="http://127.0.0.1:{port}/post" method="post"><input name="q" value="post"><button>post</button></form>
<script>
document.getElementById("scripted").onsubmit = event => {{
  event.preventDefault(); document.getElementById("handled").textContent = "handled";
}};
document.addEventListener("securitypolicyviolation", event => {{
  document.getElementById("blocked").textContent += event.effectiveDirective + " ";
}});
</script>"#
    )
}

/// The viewer shell stops a form that navigates its own frame, but not one that opens a tab, and
/// it does not surround a standalone `/raw` page. Only the artifact's own policy covers them all.
async fn artifact_form_submission(t: Ctx) -> Result<(), Error> {
    let (port, accepted) = reachable_origin().await?;
    let key = t.publisher_key().await?;
    let title = format!("PW Forms {}", t.org);
    let artifact = t.publish(&key, &title, &form_html(port), None).await?;
    let id = artifact["id"].as_str().unwrap_or("").to_owned();

    let page = t.page().await?;
    page.goto(&format!("{}/{id}", t.base_url())).await?;
    let frame = page.frame_locator("#vframe");
    frame.locator("#scripted button").click().await?;
    expect(&frame.locator("#handled"))
        .to_have_text("handled")
        .await?;
    frame.locator("#tab button").click().await?;
    expect(&frame.locator("#blocked"))
        .to_have_text("form-action")
        .await?;

    page.goto(&format!("{}/raw/{id}", t.base_url())).await?;
    page.locator("#post button").click().await?;
    expect(&page.locator("#blocked"))
        .to_have_text("form-action")
        .await?;
    // The browser reports a blocked form before any request, so a request that got out needs only
    // a moment to arrive.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        1,
        "a form sent its fields to the second origin"
    );
    page.close().await;
    Ok(())
}
