// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! Recorded Listen playback and its transition back to live speech.

use std::time::Duration;

use browser_tests::reader::{Audio, ReaderCtx};
use browser_tests::{Error, Page, WaitState, expect};
use serde_json::{Value, json};

use crate::common::{errors, ordered};

const INIT: &str = r#"(() => {
  if (window.top !== window) return;
  window.__audiobookMessages = [];
  addEventListener('message', event => {
    if (event.data?.requestId === 'audiobook-fingerprint') window.__audiobookMessages.push(event.data);
  });
})()"#;

async fn word_highlight(page: &Page, expected: &str) -> Result<(), Error> {
    let frame = page.frame_locator("#vframe");
    let result = frame
        .wait_for_function_with_timeout(
            "(word) => { const h = CSS.highlights.get('artifact-reader-word'); return h && [...h].map(r => r.toString()).join('') === word; }",
            json!(expected),
            Duration::from_secs(5),
        )
        .await;
    if let Err(error) = result {
        let state = page.evaluate("(() => { const a = document.querySelector('#vreader-audio'); return [a.currentTime, a.paused, a.src, document.querySelector('#vreader-mini-status').textContent]; })()").await?;
        return Err(Error::Assertion(format!(
            "Expected the word {expected:?}: {error}; playback {state}"
        )));
    }
    Ok(())
}

pub async fn run(t: ReaderCtx) -> Result<String, Error> {
    let fixture = t.fixture(Audio::seconds(0.5).latency(20)).await?;
    let book = json!({"chapters": [{"part": "Part One", "title": "Chapter 1", "blocks": [
        {"t": "p", "s": "First recorded line."},
        {"t": "p", "s": "Second recorded line."},
    ]}]});
    let html = format!(
        r#"<!doctype html><html lang="en"><body>
<script id="book" type="application/json">{book}</script>
<article id="article"><header class="ch-head" data-artifact-reader-summary="Chapter One. Part One."><div class="part">Part One</div><h1>Chapter 1</h1><div class="meta">2 paragraphs</div></header>
<p data-p="0">First recorded line.</p><p data-p="1">Second recorded line.</p></article>
</body></html>"#
    );
    let published = fixture.publish("Recorded reader fixture", &html).await?;

    let page = t
        .page_with(Some((1200, 800)), &fixture.viewer_headers())
        .await?;
    page.add_init_script(INIT).await?;
    page.goto(&published.url).await?;
    let frame = page.frame_locator("#vframe");
    frame
        .locator("article p[data-p=\"0\"]")
        .wait_for(WaitState::Visible)
        .await?;
    page.call(
        "() => document.querySelector('#vframe').contentWindow.postMessage({type:'reader:extract', requestId:'audiobook-fingerprint', mode:'page'}, '*')",
        &[],
    )
    .await?;
    page.wait_for_function_with_timeout(
        "() => window.__audiobookMessages.length === 1",
        &[],
        Duration::from_secs(5),
    )
    .await?;
    let extraction = page.evaluate("window.__audiobookMessages[0]").await?;
    let fingerprint = extraction["fingerprint"].as_str().ok_or_else(|| {
        Error::Assertion(format!(
            "reader extraction had no fingerprint: {extraction}"
        ))
    })?;
    assert_eq!(extraction["chapter"]["index"], json!(0));
    let blocks = extraction["blocks"].as_array().ok_or_else(|| {
        Error::Assertion(format!("reader extraction had no blocks: {extraction}"))
    })?;
    assert!(
        blocks
            .iter()
            .any(|block| block["text"] == json!("First recorded line."))
            && blocks
                .iter()
                .any(|block| block["text"] == json!("Second recorded line.")),
        "chapter extraction should include both fixture paragraphs: {blocks:?}"
    );
    let cues: Vec<Value> = blocks
        .iter()
        .enumerate()
        .map(|(ordinal, block)| {
            let text = block["text"].as_str().unwrap_or("");
            let word = text.split_whitespace().next().unwrap_or("");
            let word_len = word.encode_utf16().count();
            json!({
                "ordinal": ordinal,
                "chunk": 0,
                "startMs": ordinal * 1500,
                "words": [[100, 0, word_len]],
            })
        })
        .collect();
    fixture.prepare_audiobook(
        &published.id,
        1,
        &json!({
            "version": 1,
            "chapters": [{"fingerprint": fingerprint, "durationMs": 5000, "cues": cues}],
        }),
        &[Some(include_bytes!("fixtures/audiobook.mp3"))],
    )?;

    // Discovery runs during idle time. A reload can deliver the extraction
    // page's late voices response after its network resources were discarded.
    page.close().await;
    let page = t
        .page_with(Some((1200, 800)), &fixture.viewer_headers())
        .await?;
    let frame = page.frame_locator("#vframe");
    let voices_response = page.wait_for_response(move |response| {
        response
            .url
            .ends_with(&format!("/{}/speech/voices", published.id))
    });
    page.goto(&published.url).await?;
    let voices_response = voices_response.await?;
    assert!(
        voices_response.ok(),
        "speech voices route returned {}",
        voices_response.status
    );
    let voices: Value = serde_json::from_str(&page.response_text(&voices_response).await?)
        .map_err(|error| Error::Protocol(format!("speech voices response: {error}")))?;
    assert_eq!(voices["audiobookRevision"], json!(1));
    crate::common::open_reader(&page).await?;
    let narration = page.locator("#vreader-narration");
    narration.wait_for(WaitState::Visible).await?;
    assert_eq!(narration.input_value().await?, "recorded");

    let manifest_response = page
        .wait_for_response(|response| response.url.ends_with("/speech/audiobook/1/manifest.json"));
    let audio_response =
        page.wait_for_response(|response| response.url.ends_with("/speech/audiobook/1/0.mp3"));
    page.locator("#vreader-play").click().await?;
    let manifest_response = manifest_response.await?;
    assert!(
        manifest_response.ok(),
        "recorded manifest returned {}",
        manifest_response.status
    );
    let audio_response = audio_response.await?;
    assert!(
        audio_response.ok(),
        "recorded MP3 returned {}",
        audio_response.status
    );
    page.wait_for_function_with_timeout(
        "() => /Playing/.test(document.querySelector('#vreader-status')?.textContent || '')",
        &[],
        Duration::from_secs(5),
    )
    .await?;
    // The synthetic spoken heading differs from the displayed heading.
    // The bridge highlights the whole header until a mapped paragraph starts.
    frame
        .locator(".ch-head[data-artifact-reader-active]")
        .wait_for(WaitState::Visible)
        .await?;
    page.locator("#vreader-next-block").click().await?;
    word_highlight(&page, "First").await?;
    page.locator("#vreader-next-block").click().await?;
    word_highlight(&page, "Second").await?;
    page.locator("#vreader-play").click().await?;
    page.wait_for_function_with_timeout(
        "() => document.querySelector('#vreader-audio')?.paused && /Paused/.test(document.querySelector('#vreader-status')?.textContent || '')",
        &[],
        Duration::from_secs(3),
    )
    .await?;
    page.locator("#vreader-play").click().await?;
    page.wait_for_function_with_timeout(
        "() => !document.querySelector('#vreader-audio')?.paused",
        &[],
        Duration::from_secs(3),
    )
    .await?;
    page.evaluate("document.querySelector('#vreader-audio').currentTime = 3.1")
        .await?;
    page.wait_for_function_with_timeout(
        "() => !document.querySelector('#vreader-audio').seeking && document.querySelector('#vreader-audio').currentTime >= 3",
        &[],
        Duration::from_secs(3),
    )
    .await?;

    page.locator("#vreader-play").click().await?;
    page.wait_for_function_with_timeout(
        "() => document.querySelector('#vreader-audio')?.paused",
        &[],
        Duration::from_secs(3),
    )
    .await?;
    assert!(
        !fixture
            .worker()
            .requests()
            .iter()
            .any(|r| r.path.starts_with("/speech")),
        "recorded playback contacted the speech worker"
    );
    narration.select_option(&["live"]).await?;
    let speech_response = page.wait_for_response(|response| {
        response.url.contains("/speech") && !response.url.contains("/audiobook/")
    });
    let speech_request = page.wait_for_request(|request| {
        request.method == "POST"
            && request.url.contains("/speech")
            && !request.url.contains("/audiobook/")
    });
    page.locator("#vreader-play").click().await?;
    let speech_request = speech_request.await?;
    assert!(speech_request.post_data_json().is_some());
    assert_eq!(
        speech_request.post_data_json().unwrap()["text"],
        json!("Second recorded line.")
    );
    assert!(speech_response.await?.ok());
    assert!(
        fixture
            .worker()
            .requests()
            .iter()
            .any(|request| request.path.starts_with("/speech")),
        "switching to live narration did not reach the speech worker"
    );
    let page_errors = errors(&page);
    assert_eq!(
        page_errors,
        Vec::<String>::new(),
        "{}",
        page_errors.join("; ")
    );
    Ok(ordered(&[
        ("audiobookRevision", voices["audiobookRevision"].clone()),
        ("recordedDefault", json!(true)),
        ("wordHighlights", json!(true)),
        ("nextPauseResumeSeek", json!(true)),
        (
            "liveSpeechRequest",
            json!(speech_request.post_data_json().is_some()),
        ),
        ("errors", json!(page_errors)),
    ]))
}

const MP3: &[u8] = include_bytes!("fixtures/audiobook.mp3");
const BOOK: &str = r#"<!doctype html><html lang="en"><meta name="viewport" content="width=device-width,initial-scale=1">
<style>@media (max-width: 500px) { #t-contents { display: none; } }</style>
<script id="book" type="application/json">{"chapters":[
  {"part":"Part One","title":"Chapter 1","blocks":[{"t":"p","s":"First passage."},{"t":"p","s":"Second passage."},{"t":"p","s":"Third passage."}]},
  {"part":"Part Two","title":"Chapter 2","blocks":[{"t":"p","s":"Fourth passage."},{"t":"p","s":"Fifth passage."},{"t":"p","s":"Sixth passage."}]}
]}</script>
<button id="t-contents">Contents</button>
<button id="t-menu" aria-pressed="false">Menu</button>
<div id="tabs" hidden><button data-tab="contents">Contents</button></div>
<div class="toc" hidden><button data-go="0">Chapter 1</button><button data-go="1">Chapter 2</button></div>
<main id="cover"><h1>Recorded reader fixture</h1><button data-go="0">Start reading</button></main>
<div id="page"></div>
<script>
const chapters = JSON.parse(document.querySelector('#book').textContent).chapters;
const menu = document.querySelector('#t-menu'), toc = document.querySelector('.toc'), tabs = document.querySelector('#tabs');
menu.onclick = () => { menu.setAttribute('aria-pressed', 'true'); tabs.hidden = false; document.body.dataset.usedMenu = 'yes'; };
document.querySelector('#t-contents').onclick = document.querySelector('[data-tab="contents"]').onclick = () => { toc.hidden = false; };
document.addEventListener('click', event => {
  const go = event.target.closest('[data-go]');
  if (!go) return;
  const i = Number(go.dataset.go), chapter = chapters[i];
  document.querySelector('#cover').hidden = toc.hidden = tabs.hidden = true;
  menu.setAttribute('aria-pressed', 'false');
  document.querySelector('#page').innerHTML = '<article id="article"><header class="ch-head"><div class="part">' + chapter.part + '</div><h1>' + chapter.title + '</h1></header>' + chapter.blocks.map((b, n) => '<p data-p="' + n + '">' + b.s + '</p>').join('') + (i === 0 ? '<nav class="ch-nav"><button class="next" data-go="1">Next chapter</button></nav>' : '') + '</article>';
});
</script></html>"#;

async fn condition(page: &Page, script: &str) -> Result<(), Error> {
    page.wait_for_function_with_timeout(script, &[], Duration::from_secs(6))
        .await?;
    Ok(())
}

async fn manifest(
    t: &ReaderCtx,
    fixture: &browser_tests::reader::ReaderFixture,
    published: &browser_tests::reader::Published,
) -> Result<Value, Error> {
    let page = t
        .page_with(Some((320, 800)), &fixture.viewer_headers())
        .await?;
    page.add_init_script(INIT).await?;
    page.goto(&published.url).await?;
    let mut chapters = Vec::new();
    for chapter in 0..2 {
        page.call(
            "(index) => document.querySelector('#vframe').contentWindow.postMessage({type:'reader:jump', requestId:'audiobook-fingerprint', mode:'page', chapterIndex:index}, '*')",
            &[json!(chapter)],
        ).await?;
        page.wait_for_function_with_timeout(
            "(index) => window.__audiobookMessages.length > index",
            &[json!(chapter)],
            Duration::from_secs(5),
        )
        .await?;
        let extraction = page
            .evaluate(&format!("window.__audiobookMessages[{chapter}]"))
            .await?;
        assert_eq!(
            extraction["chapter"]["index"],
            json!(chapter),
            "{extraction}"
        );
        let blocks = extraction["blocks"]
            .as_array()
            .expect("extracted chapter blocks");
        assert_eq!(blocks.len(), 4, "{blocks:?}");
        let cues: Vec<_> = blocks.iter().enumerate().map(|(ordinal, block)| {
            let first = block["text"].as_str().unwrap().split_whitespace().next().unwrap();
            json!({"ordinal":ordinal,"chunk":0,"startMs":ordinal * 1000,"words":[[100,0,first.encode_utf16().count()]]})
        }).collect();
        chapters
            .push(json!({"fingerprint":extraction["fingerprint"],"durationMs":5000,"cues":cues}));
    }
    page.close().await;
    Ok(json!({"version":1,"chapters":chapters}))
}

async fn compact(page: &Page, width: u32) -> Result<(), Error> {
    let selector = if width <= 1100 {
        page.locator("#vmore-toggle").press("Enter").await?;
        "[data-reader-menu=compact]"
    } else {
        "#vreader-toggle"
    };
    let opener = page.locator(selector);
    opener.wait_for(WaitState::Visible).await?;
    opener.press("Enter").await?;
    page.locator("#vreader-mini-play")
        .wait_for(WaitState::Visible)
        .await?;
    condition(
        page,
        "() => !document.querySelector('#vreader-mini-play').disabled",
    )
    .await
}

fn playback_requests(page: &Page, suffix: &str) -> usize {
    page.requests()
        .iter()
        .filter(|r| r.url.ends_with(suffix))
        .count()
}

fn assert_no_speech(page: &Page) {
    assert!(
        !page
            .requests()
            .iter()
            .any(|r| r.method == "POST" && r.url.contains("/speech")),
        "recorded playback sent a live speech POST"
    );
}

async fn capture(page: &Page, name: &str) -> Result<(), Error> {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("combined-listen-evidence");
    let png = page.screenshot().await?;
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(name), png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", dir.display())))
}

pub async fn chapter_clock(t: ReaderCtx) -> Result<String, Error> {
    let fixture = t.recorded_fixture().await?;
    let published = fixture.publish("Recorded-only book", BOOK).await?;
    let manifest = manifest(&t, &fixture, &published).await?;
    fixture.prepare_audiobook(&published.id, 1, &manifest, &[Some(MP3), Some(MP3)])?;
    let anonymous = browser_tests::http::Client::new(fixture.base(), &[]);
    let denied = anonymous
        .get(&format!("/{}/speech/audiobook/1/0.mp3", published.id))
        .await?;
    assert!(
        matches!(denied.status, 401 | 403 | 404),
        "anonymous audio returned {}",
        denied.status
    );
    let page = t
        .page_with(Some((320, 800)), &fixture.viewer_headers())
        .await?;
    page.goto(&published.url).await?;
    let frame = page.frame_locator("#vframe");
    frame.locator("#cover").wait_for(WaitState::Visible).await?;
    compact(&page, 320).await?;
    page.locator("#vreader-expand").press("Enter").await?;
    assert!(page.locator("#vreader-narration").is_hidden().await?);
    for mode in ["selection", "view", "section", "detail"] {
        assert_eq!(
            page.locator(&format!("#vreader-mode option[value={mode}]"))
                .evaluate("(o) => o.disabled", Value::Null)
                .await?,
            json!(true)
        );
    }
    page.locator("#vreader-minimize").press("Escape").await?;
    page.locator("#vreader-mini-play").press("Enter").await?;
    frame
        .locator("article h1")
        .wait_for(WaitState::Visible)
        .await?;
    condition(
        &page,
        "() => !document.querySelector('#vreader-audio').paused",
    )
    .await?;
    capture(&page, "compact-recorded-phone.png").await?;
    condition(
        &page,
        "() => document.querySelector('#vreader-audio').getAttribute('src')?.endsWith('/1.mp3')",
    )
    .await?;
    word_highlight(&page, "Fourth").await?;
    assert!(playback_requests(&page, "/speech/audiobook/1/1.mp3") > 0);
    assert_eq!(
        frame.locator("article h1").text_content().await?.as_deref(),
        Some("Chapter 2")
    );

    // Full Listen steps by chapter. Block controls stay available within a chapter.
    page.locator("#vreader-expand").press("Enter").await?;
    page.locator("#vreader-prev").click().await?;
    word_highlight(&page, "First").await?;
    page.locator("#vreader-next").click().await?;
    word_highlight(&page, "Fourth").await?;
    // Observe the same event turn. A fast frame reply can otherwise hide the
    // gap where switching views discarded the first compact chapter click.
    page.evaluate(
        r#"document.querySelector('#vreader-panel').addEventListener('keydown', () => {
        window.chapterReadyOnReturn = !document.querySelector('#vreader-outline').disabled &&
            !document.querySelector('#vreader-mini-chapters').inert;
    }, {once: true})"#,
    )
    .await?;
    page.locator("#vreader-minimize").press("Escape").await?;
    assert_eq!(
        page.evaluate("window.chapterReadyOnReturn").await?,
        json!(true)
    );
    page.locator("#vreader-sections summary")
        .press("Enter")
        .await?;
    page.locator("#vreader-mini-chapters button[value='chapter:0']")
        .press("Enter")
        .await?;
    word_highlight(&page, "First").await?;
    assert_eq!(
        frame
            .locator("body")
            .evaluate("(body) => body.dataset.usedMenu", Value::Null)
            .await?,
        json!("yes")
    );
    assert_eq!(
        frame.locator("article h1").text_content().await?.as_deref(),
        Some("Chapter 1")
    );
    page.locator("#vreader-mini-play").press("Enter").await?;

    let seek = page.locator("#vreader-seek");
    assert_eq!(
        seek.get_attribute("aria-label").await?.as_deref(),
        Some("Position in chapter")
    );
    seek.press("Home").await?;
    for _ in 0..7 {
        seek.press("PageUp").await?;
    }
    condition(&page, "() => { const a = document.querySelector('#vreader-audio'); return a.paused && !a.seeking && a.currentTime > 3.2 && a.currentTime < 4; }").await?;
    word_highlight(&page, "Third").await?;
    for _ in 0..4 {
        seek.press("PageDown").await?;
    }
    word_highlight(&page, "First").await?;
    page.locator("#vreader-mini-replay").press("Enter").await?;
    condition(&page, "() => { const a = document.querySelector('#vreader-audio'); return !a.paused && a.currentTime >= 1.09 && a.currentTime < 1.4; }").await?;
    page.locator("#vreader-mini-play").press("Enter").await?;
    page.locator("#vreader-mini-rewind").press("Enter").await?;
    condition(
        &page,
        "() => document.querySelector('#vreader-audio').currentTime < .15",
    )
    .await?;
    page.locator("#vreader-mini-forward").press("Enter").await?;
    condition(
        &page,
        "() => document.querySelector('#vreader-audio').currentTime >= 4.9",
    )
    .await?;

    frame.locator("p[data-p='1']").click().await?;
    page.locator("#vreader-mini-target-read").click().await?;
    word_highlight(&page, "Second").await?;
    page.locator("#vreader-mini-play").press("Enter").await?;
    seek.press("Home").await?;
    page.locator("#vreader-mini-rewind").press("Enter").await?;
    condition(&page, "() => { const seek = document.querySelector('#vreader-seek'); const a = document.querySelector('#vreader-audio'); return +seek.min === 2 && +seek.value === 2 && a.currentTime === 2 && !a.seeking; }").await?;
    seek.press("PageUp").await?;
    seek.press("PageUp").await?;
    let checkpoint = page.evaluate("JSON.parse(Object.entries(localStorage).find(([key]) => key.startsWith('artifact-reader-place:'))[1]).current").await?;
    assert_eq!(checkpoint["chapterIndex"], json!(0));
    assert_eq!(checkpoint["ordinal"], json!(2));
    assert_eq!(checkpoint["recordingRevision"], json!(1));
    assert_eq!(
        page.locator("#vreader-saved-at")
            .text_content()
            .await?
            .as_deref(),
        Some("Saved at 0:02")
    );
    let offset = checkpoint["offset"].as_f64().expect("saved cue offset");
    assert!((0.5..0.7).contains(&offset), "{checkpoint}");
    assert_no_speech(&page);

    page.goto(&published.url).await?;
    compact(&page, 320).await?;
    page.locator("#vreader-mini-resume").click().await?;
    frame
        .locator("article h1")
        .wait_for(WaitState::Visible)
        .await?;
    assert_eq!(
        frame.locator("article h1").text_content().await?.as_deref(),
        Some("Chapter 1")
    );
    condition(&page, "() => { const a = document.querySelector('#vreader-audio'); return a.currentTime >= 2.5 && a.currentTime < 3 && document.querySelector('#vreader-seek').min === '2'; }").await?;
    word_highlight(&page, "Second").await?;

    page.locator("#vreader-expand").press("Enter").await?;
    page.locator("#vreader-sleep")
        .select_option(&["chapter"])
        .await?;
    let next_before_sleep = playback_requests(&page, "/speech/audiobook/1/1.mp3");
    condition(
        &page,
        "() => document.querySelector('#vreader-status').textContent.includes('Sleep timer ended')",
    )
    .await?;
    assert_eq!(
        playback_requests(&page, "/speech/audiobook/1/1.mp3"),
        next_before_sleep
    );
    assert_no_speech(&page);
    assert_eq!(fixture.worker().request_count(), 0);
    Ok("Recorded-only cover, mobile chapter jump, chapter clock, replay, From here, sleep and resume".into())
}

pub async fn failures(t: ReaderCtx) -> Result<String, Error> {
    let fixture = t.recorded_fixture().await?;
    let published = fixture.publish_keyed("recorded-failures", BOOK).await?;
    let good = manifest(&t, &fixture, &published).await?;
    let mut wrong = good.clone();
    wrong["chapters"][0]["fingerprint"] = json!("wrong-fingerprint");
    fixture.prepare_audiobook(&published.id, 1, &wrong, &[Some(MP3)])?;

    let page = t
        .page_with(Some((1200, 800)), &fixture.viewer_headers())
        .await?;
    page.goto(&published.url).await?;
    compact(&page, 1200).await?;
    page.locator("#vreader-mini-play").press("Enter").await?;
    let retry = "() => document.querySelector('#vreader-mini-status').textContent.includes('Press Play to retry')";
    condition(&page, retry).await?;
    assert_eq!(playback_requests(&page, "/manifest.json"), 1);
    assert_eq!(
        playback_requests(&page, ".mp3"),
        0,
        "invalid fingerprint requested audio"
    );

    fixture.prepare_audiobook(&published.id, 1, &good, &[])?;
    page.locator("#vreader-mini-play").press("Enter").await?;
    word_highlight(&page, "First").await?;
    for paused in [true, false] {
        if paused {
            page.locator("#vreader-mini-play").press("Enter").await?;
        }
        let time = page
            .evaluate("document.querySelector('#vreader-audio').currentTime")
            .await?
            .as_f64()
            .unwrap();
        page.evaluate("document.querySelector('#vreader-audio').dispatchEvent(new Event('error'))")
            .await?;
        condition(&page, retry).await?;
        condition(&page, "() => document.querySelector('#vreader-audio').paused && document.querySelector('#vreader-mini-play').getAttribute('aria-label') === 'Start reading'").await?;
        page.locator("#vreader-mini-play").press("Enter").await?;
        page.wait_for_function_with_timeout(
            "(offset) => { const a = document.querySelector('#vreader-audio'); return !a.paused && a.currentTime >= offset - .1 && a.currentTime <= offset + .5; }",
            &[json!(time)],
            Duration::from_secs(5),
        ).await?;
    }
    assert_no_speech(&page);
    page.close().await;

    let updated = fixture
        .publish_keyed(
            "recorded-failures",
            &BOOK.replace("Recorded reader fixture", "Second edition"),
        )
        .await?;
    assert_eq!(updated.id, published.id);
    let client = fixture.viewer_client();
    let voices_path = format!("/{}/speech/voices", published.id);
    let voices = client.get(&voices_path).await?.json();
    assert!(voices["audiobookRevision"].is_null(), "{voices}");
    let stale = client
        .get(&format!("/{}/speech/audiobook/1/0.mp3", published.id))
        .await?;
    assert_eq!(stale.status, 404);

    fixture.prepare_audiobook(&published.id, 2, &good, &[])?;
    let page = t
        .page_with(Some((1200, 800)), &fixture.viewer_headers())
        .await?;
    let historical = format!("{}?revision=1", published.url);
    let discovered = page.wait_for_response(|r| r.url.ends_with("/speech/voices"));
    page.goto(&historical).await?;
    assert!(discovered.await?.ok());
    condition(&page, "() => document.querySelector('.vreader').hidden").await?;
    assert!(page.locator("#vreader-toggle").is_hidden().await?);
    assert!(
        page.locator("[data-reader-menu=compact]")
            .is_hidden()
            .await?
    );
    assert_eq!(playback_requests(&page, "/manifest.json"), 0);
    page.goto(&published.url).await?;
    compact(&page, 1200).await?;
    let missing = page.wait_for_response(|r| r.url.ends_with("/speech/audiobook/2/0.mp3"));
    page.locator("#vreader-mini-play").press("Enter").await?;
    assert_eq!(missing.await?.status, 404);
    condition(&page, retry).await?;
    assert_no_speech(&page);
    assert_eq!(fixture.worker().request_count(), 0);
    Ok("Wrong fingerprint, playing and paused retry, stale revision, historical view and missing track".into())
}

pub async fn view_continuity_and_fallback(t: ReaderCtx) -> Result<String, Error> {
    let fixture = t.fixture(Audio::seconds(1.0).latency(20)).await?;
    let published = fixture.publish("Recorded and live book", BOOK).await?;
    let good = manifest(&t, &fixture, &published).await?;
    fixture.prepare_audiobook(&published.id, 1, &good, &[Some(MP3), Some(MP3)])?;
    let page = t
        .page_with(Some((1440, 900)), &fixture.viewer_headers())
        .await?;
    page.goto(&published.url).await?;
    compact(&page, 1440).await?;
    page.locator("#vreader-expand").press("Enter").await?;
    page.locator("#vreader-rate")
        .select_option(&["0.75"])
        .await?;
    page.locator("#vreader-minimize").press("Enter").await?;
    page.locator("#vreader-mini-play").press("Enter").await?;
    condition(
        &page,
        "() => !document.querySelector('#vreader-audio').paused",
    )
    .await?;
    page.evaluate("window.mountedAudio = document.querySelector('#vreader-audio'); window.mountedFrame = document.querySelector('#vframe'); window.originalSrc = mountedAudio.src").await?;
    capture(&page, "compact-recorded-desktop.png").await?;
    page.locator("#vexpand").press("Enter").await?;
    condition(
        &page,
        "() => document.documentElement.dataset.viewerView === 'expanded'",
    )
    .await?;
    page.locator("#vreader-expand").press("Enter").await?;
    condition(
        &page,
        "() => !document.querySelector('#vreader-panel').hidden",
    )
    .await?;
    expect(&page.locator(".vbar")).to_be_hidden().await?;
    page.locator("#vreader-minimize").click().await?;
    page.locator("#vexpand").press("Enter").await?;
    condition(
        &page,
        "() => document.documentElement.dataset.viewerView === 'expanded'",
    )
    .await?;
    page.locator("#vpresent").press("Enter").await?;
    condition(
        &page,
        "() => document.documentElement.dataset.viewerView === 'present'",
    )
    .await?;
    page.locator("#vpresent-exit").click().await?;
    condition(&page, "() => document.documentElement.dataset.viewerView === 'expanded' && !document.querySelector('#vreader-mini').hidden").await?;
    page.locator("#vcollapse").press("Enter").await?;
    condition(
        &page,
        "() => document.documentElement.dataset.viewerView === 'review'",
    )
    .await?;

    page.locator(".viewer-studio-appearance")
        .press("Enter")
        .await?;
    page.locator("#workspace-account-dialog [data-open-personal]")
        .press("Enter")
        .await?;
    page.locator("[name=workspace-color][value=light]")
        .check()
        .await?;
    page.locator("#account-appearance [data-personal-back]")
        .press("Enter")
        .await?;
    condition(&page, "() => document.documentElement.dataset.workspaceLayout === 'studio' && document.documentElement.dataset.theme === 'light'").await?;
    assert_eq!(page.evaluate("document.querySelectorAll('.vreader audio').length === 1 && document.querySelector('#vreader-audio') === mountedAudio && document.querySelector('#vframe') === mountedFrame && mountedAudio.src === originalSrc && !mountedAudio.paused").await?, json!(true));
    assert_eq!(playback_requests(&page, "/manifest.json"), 1);
    assert_no_speech(&page);

    page.locator("#vreader-mini-play").press("Enter").await?;
    let seek = page.locator("#vreader-seek");
    seek.press("Home").await?;
    for _ in 0..5 {
        seek.press("PageUp").await?;
    }
    word_highlight(&page, "Second").await?;
    let fallback = page.evaluate(r#"(() => {
        const audio = document.querySelector('#vreader-audio');
        const state = () => [audio.paused, audio.currentTime, document.querySelector('#vreader-mini-status').textContent];
        const before = state();
        audio.dispatchEvent(new Event('error'));
        return [before, state()];
    })()"#).await?;
    assert_eq!(
        fallback[0][0],
        json!(true),
        "before media error: {fallback}"
    );
    assert_eq!(fallback[1][0], json!(true), "after media error: {fallback}");
    condition(&page, "() => document.querySelector('#vreader-mini-status').textContent.includes('Press Play to restart this passage with live voices')").await.map_err(|error| Error::Assertion(format!("{error}, fallback: {fallback}")))?;
    assert_no_speech(&page);
    page.locator("#vreader-expand").press("Enter").await?;
    let narration = page.locator("#vreader-narration");
    assert_eq!(narration.input_value().await?, "live");
    condition(
        &page,
        r#"() => {
        const bounds = selector => document.querySelector(selector).getBoundingClientRect();
        const preview = bounds('#vframe'), action = bounds('#vreader-continue');
        return preview.width > 0 && action.width > 0 && preview.right <= action.left
            && bounds('.vreader-playback').bottom <= preview.top
            && document.querySelectorAll('#vreader-chapters button').length === 2;
    }"#,
    )
    .await?;
    capture(&page, "live-settings-desktop.png").await?;
    page.set_viewport(320, 800, 1.0).await?;
    capture(&page, "live-settings-phone.png").await?;
    narration.select_option(&["recorded"]).await?;
    condition(
        &page,
        "() => document.querySelector('#vreader-audio').paused",
    )
    .await?;
    page.locator("#vreader-play").press("Enter").await?;
    condition(
        &page,
        "() => !document.querySelector('#vreader-audio').paused",
    )
    .await?;
    word_highlight(&page, "Second").await?;
    let live = page
        .wait_for_request(|request| request.method == "POST" && request.url.contains("/speech"));
    page.evaluate("document.querySelector('#vreader-audio').dispatchEvent(new Event('error'))")
        .await?;
    assert_eq!(
        live.await?.post_data_json().unwrap()["text"],
        json!("Second passage.")
    );
    page.locator("#vreader-stop").press("Enter").await?;
    narration.select_option(&["recorded"]).await?;
    page.locator("#vreader-mode")
        .select_option(&["selection"])
        .await?;
    assert!(narration.is_hidden().await?);
    condition(&page, "() => document.querySelector('#vreader-narration-status').textContent === 'This scope uses live voices.'").await?;
    assert!(page.locator("#vreader-voice").is_visible().await?);
    page.locator("#vreader-voice")
        .select_option(&["qwen_ryan"])
        .await?;
    let live_settings = r#"['voice','style','rate','pauses','sleep','preview'].map(name => {
      const node = document.querySelector('#vreader-' + name);
      return [Boolean(node.getClientRects().length), Array.from(node.options || [], option => option.value)];
    })"#;
    let scoped_settings = page.evaluate(live_settings).await?;
    let normal = fixture
        .publish(
            "Live reader comparison",
            "<p>Ordinary live reader text.</p>",
        )
        .await?;
    let normal_page = t
        .page_with(Some((320, 800)), &fixture.viewer_headers())
        .await?;
    normal_page.goto(&normal.url).await?;
    compact(&normal_page, 320).await?;
    normal_page
        .locator("#vreader-expand")
        .press("Enter")
        .await?;
    normal_page
        .locator("#vreader-mode")
        .select_option(&["selection"])
        .await?;
    normal_page
        .locator("#vreader-voice")
        .select_option(&["qwen_ryan"])
        .await?;
    assert_eq!(scoped_settings, normal_page.evaluate(live_settings).await?);

    Ok("One mounted reader during actual playback, paused fallback, manual switch and playing fallback".into())
}
