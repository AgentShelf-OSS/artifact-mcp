// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! `reader-place-sync` (ADR-0022): the saved Listen place follows the signed-in viewer to a
//! second browser, keeps the new speeds, and "Finished" clears progress while retaining manual bookmarks. Adapted from
//! `playwright/tests/reader-place-sync.cjs`.

use std::{path::Path, time::Duration};

use browser_tests::reader::{Audio, ReaderCtx, ReaderFixture};
use browser_tests::{Error, Page, expect};
use serde_json::{Value, json};

use crate::common::{checkpoint, errors, num, ordered, preferences_script, same, wait};

fn sentence(word: &str) -> String {
    format!(
        "{word} paragraph begins here. It keeps going with a second sentence. A third sentence closes it."
    )
}

/// The paused place keeps the new speed, the second paragraph, an offset and a `savedAt`.
fn check_saved(saved: &Value) {
    assert_eq!(
        saved["current"]["rate"],
        json!("2.5"),
        "new speed not kept in the checkpoint"
    );
    assert!(same(&saved["current"]["ordinal"], &json!(1)));
    assert!(num(&saved["current"]["offset"]) > 0.0, "no offset saved");
    assert!(
        saved["savedAt"].as_f64().is_some_and(f64::is_finite),
        "checkpoint has no savedAt"
    );
}

/// The server copy of the place (`GET /<id>/state/listen-place?scope=viewer`), or `null`.
async fn server_place(fixture: &ReaderFixture, id: &str) -> Result<Value, Error> {
    let response = fixture
        .viewer_client()
        .get(&format!("/{id}/state/listen-place?scope=viewer"))
        .await?;
    if response.status == 404 {
        return Ok(Value::Null);
    }
    assert_eq!(response.status, 200, "state read failed");
    Ok(response.json()["value"].clone())
}

/// Read the server copy up to 12 times, 750 ms apart, until `check` holds.
async fn poll_place(
    fixture: &ReaderFixture,
    id: &str,
    check: impl Fn(&Value) -> bool,
    label: &str,
) -> Result<Value, Error> {
    let mut last = Value::Null;
    for _ in 0..12 {
        let value = server_place(fixture, id).await?;
        if check(&value) {
            return Ok(value);
        }
        last = value;
        wait(750).await;
    }
    Err(Error::Assertion(format!(
        "{label} (last server value: {last})"
    )))
}

async fn new_browser(t: &ReaderCtx, fixture: &ReaderFixture, rate: &str) -> Result<Page, Error> {
    let page = t
        .page_with(Some((1200, 800)), &fixture.viewer_headers())
        .await?;
    page.add_init_script(&preferences_script("pocket_alba", rate))
        .await?;
    Ok(page)
}

async fn playing(page: &Page) -> Result<(), Error> {
    page.wait_for_function_with_timeout(
        "() => document.querySelector('.vreader').dataset.streamState === 'playing'",
        &[],
        Duration::from_secs(10),
    )
    .await?;
    Ok(())
}

async fn check_playback_across_views(page: &Page) -> Result<(), Error> {
    page.evaluate(
        "window.readerNodes = ['.vreader', '#vreader-audio', '#vframe'].map(selector => document.querySelector(selector)); window.readerFrameLoads = 0; readerNodes[2].addEventListener('load', () => readerFrameLoads++);",
    ).await?;
    page.locator("#vreader-minimize").click().await?;
    page.locator(".vsettings").click().await?;
    page.locator("#account-appearance input[value=studio]")
        .press("Space")
        .await?;
    expect(&page.locator("html"))
        .to_have_attribute("data-workspace-layout", "studio")
        .await?;
    page.locator("#account-appearance [data-personal-back]")
        .click()
        .await?;
    page.locator("#vexpand").click().await?;
    expect(&page.locator("#vreader-mini"))
        .to_be_visible()
        .await?;
    page.locator("#vpresent").click().await?;
    expect(&page.locator("#vreader-mini"))
        .to_be_hidden()
        .await?;
    page.locator("#vpresent-exit").press("Escape").await?;
    expect(&page.locator("#vreader-mini"))
        .to_be_visible()
        .await?;
    assert_eq!(page.evaluate(
        "readerFrameLoads === 0 && ['.vreader', '#vreader-audio', '#vframe'].every((selector, i) => readerNodes[i] === document.querySelector(selector))",
    ).await?, json!(true), "layout or view switch recreated the reader or frame");
    playing(page).await?;
    expect(&page.locator("#vreader-mini-play"))
        .to_have_attribute("aria-label", "Pause reading")
        .await?;
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence");
    let png = page.screenshot().await?;
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join("artifact-reader-devices-active-playback.png"), png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", dir.display())))?;
    page.locator("#vreader-mini-play").click().await?;
    expect(&page.locator("#vreader-seek"))
        .to_be_visible()
        .await?;
    page.locator("#vreader-seek").press("Home").await?;
    page.locator("#vreader-seek").press("ArrowRight").await?;
    let current = checkpoint(page).await?;
    let offset = num(&current["current"]["offset"]);
    assert!(
        (0.05..=0.15).contains(&offset),
        "seek did not save the media offset: {current}"
    );
    page.locator("#vreader-expand").click().await?;
    page.locator("#vreader-play").click().await?;
    playing(page).await
}

pub async fn run(t: ReaderCtx) -> Result<String, Error> {
    let fixture = t.fixture(Audio::seconds(20.0).latency(30)).await?;
    let html = format!(
        "<main><p id=a>{}</p><p id=b>{}</p><p id=c>{}</p></main>",
        sentence("Alpha"),
        sentence("Bravo"),
        sentence("Charlie")
    );
    let published = fixture.publish("place sync QA", &html).await?;
    let id = published.id.clone();
    fixture.assert_speech_routes(&id).await?;

    // First browser: a new speed, the second paragraph, then pause.
    let first = new_browser(&t, &fixture, "2.5").await?;
    first.goto(&published.url).await?;
    crate::common::open_reader(&first).await?;
    expect(&first.locator("#vreader-continue"))
        .to_have_text("Start listening")
        .await?;
    expect(&first.locator("#vreader-saved-at"))
        .to_be_hidden()
        .await?;
    let rates = first
        .locator("#vreader-rate")
        .evaluate(
            "select => [...select.querySelectorAll('option')].map(option => option.value)",
            Value::Null,
        )
        .await?;
    for rate in [
        "0.75", "0.8", "0.9", "1", "1.1", "1.25", "1.5", "1.75", "2", "2.5", "3",
    ] {
        assert!(
            rates
                .as_array()
                .is_some_and(|rates| rates.contains(&json!(rate))),
            "rate {rate} missing"
        );
    }
    assert_eq!(
        first.locator("#vreader-rate").input_value().await?,
        "2.5",
        "saved preference rate not applied"
    );
    first.locator("#vreader-play").click().await?;
    playing(&first).await?;
    check_playback_across_views(&first).await?;
    first.locator("#vreader-next").click().await?;
    playing(&first).await?;
    wait(1500).await;
    first.locator("#vreader-play").click().await?;
    first
        .wait_for_function_with_timeout(
            "() => { const k = Object.keys(localStorage).find(k => k.startsWith('artifact-reader-place:')); return k && JSON.parse(localStorage.getItem(k)).current.ordinal === 1; }",
            &[],
            Duration::from_secs(5),
        )
        .await?;
    let paused = checkpoint(&first).await?;
    check_saved(&paused);
    // Pause saves the current position. A recent upload can defer its flush for up to
    // two seconds. The paused timer must not stamp the same position again.
    let mut last = Value::Null;
    let mut matched = None;
    for _ in 0..12 {
        let value = server_place(&fixture, &id).await?;
        let local = checkpoint(&first).await?;
        let server_saved_at = &value["pages"][""]["savedAt"];
        if let Some(saved) = [&paused, &local]
            .into_iter()
            .find(|saved| same(server_saved_at, &saved["savedAt"]))
        {
            matched = Some((value.clone(), saved.clone()));
            break;
        }
        last = value;
        wait(750).await;
    }
    let Some((uploaded, saved)) = matched else {
        return Err(Error::Assertion(format!(
            "paused place never reached the server (paused place: {paused}; last server value: {last})"
        )));
    };
    check_saved(&saved);
    let saved_at = saved["savedAt"].clone();
    assert!(
        same(
            &uploaded["pages"][""]["place"]["current"],
            &saved["current"]
        ),
        "{} != {}",
        uploaded["pages"][""]["place"]["current"],
        saved["current"]
    );
    // A manual bookmark stays fixed while automatic playback progress continues to move.
    let save = first.locator("#vreader-save");
    expect(&save).to_have_text("Save place").await?;
    save.click().await?;
    expect(&first.locator("#vreader-saved-at"))
        .to_be_visible()
        .await?;
    expect(&save).to_have_text("Clear saved place").await?;
    let pinned = checkpoint(&first).await?;
    let bookmark = pinned["bookmark"].clone();
    assert!(!bookmark.is_null(), "manual bookmark was not stored");
    first.locator("#vreader-play").click().await?;
    playing(&first).await?;
    wait(1500).await;
    first.locator("#vreader-play").click().await?;
    let progressed = checkpoint(&first).await?;
    assert!(
        num(&progressed["current"]["offset"]) > num(&bookmark["offset"]),
        "automatic progress did not move beyond the pinned bookmark: {progressed}"
    );
    assert_eq!(
        progressed["bookmark"], bookmark,
        "playback changed the manual bookmark"
    );

    expect(&save).to_have_text("Save place").await?;
    // Resume explicitly uses the pinned place, even though automatic progress is newer.
    first.locator("#vreader-resume").click().await?;
    playing(&first).await?;
    first.locator("#vreader-play").click().await?;
    let resumed = checkpoint(&first).await?;
    assert!(
        (num(&resumed["current"]["offset"]) - num(&bookmark["offset"])).abs() < 0.65,
        "Resume missed the bookmark: {resumed}"
    );
    expect(&save).to_have_text("Clear saved place").await?;
    save.click().await?;
    expect(&save).to_have_text("Save place").await?;
    assert!(
        !checkpoint(&first).await?["current"].is_null(),
        "clearing a bookmark removed automatic progress"
    );
    save.click().await?;
    expect(&save).to_have_text("Clear saved place").await?;
    poll_place(
        &fixture,
        &id,
        |value| value["pages"][""]["place"]["bookmark"].is_object(),
        "manual save did not reach server",
    )
    .await?;
    assert_eq!(errors(&first), Vec::<String>::new());
    first.close().await;

    // Second browser: empty localStorage, another default speed. Play continues the first
    // browser's place.
    let second = new_browser(&t, &fixture, "1").await?;
    // Closing the first browser can flush a later settled checkpoint. Verify the
    // exact place the second browser received, including the final media offset.
    let response = second.wait_for_response(|r| {
        r.request.method == "GET" && r.url.ends_with("/state/listen-place?scope=viewer")
    });
    second.goto(&published.url).await?;
    crate::common::open_reader(&second).await?;
    let response = response.await?;
    assert_eq!(response.status, 200, "second browser state read failed");
    let body: Value = serde_json::from_str(&second.response_text(&response).await?)
        .map_err(|error| Error::Protocol(format!("listen-place response: {error}")))?;
    let received = &body["value"]["pages"][""];
    assert!(
        num(&received["savedAt"]) >= num(&saved_at),
        "stale place: {received}"
    );
    expect(&second.locator("#vreader-resume"))
        .timeout(Duration::from_secs(8))
        .to_be_visible()
        .await?;
    // Play continues from the synced place, so the page says so before anything is loaded.
    expect(&second.locator("#vreader-continue"))
        .to_have_text("Resume listening")
        .await?;
    expect(&second.locator("#vreader-continue-title"))
        .to_have_text("Continue listening")
        .await?;
    expect(&second.locator("#vreader-saved-at"))
        .to_be_visible()
        .await?;
    let cached = checkpoint(&second).await?;
    check_saved(&cached);
    assert!(
        same(&cached["savedAt"], &received["savedAt"])
            && same(&cached["current"], &received["place"]["current"]),
        "server place {received} not cached locally: {cached}"
    );
    assert!(
        num(&cached["current"]["offset"]) >= num(&saved["current"]["offset"]) - 0.05,
        "progress lost between browsers: {saved} -> {cached}"
    );
    fixture.worker().reset();
    second.locator("#vreader-play").click().await?;
    playing(&second).await?;
    let requests = fixture.worker().requests();
    let first_text = requests
        .first()
        .and_then(|request| request.body["text"].as_str())
        .unwrap_or("")
        .to_owned();
    assert!(
        first_text.starts_with("Bravo"),
        "Play did not continue from the synced place: {first_text:?}"
    );
    assert_eq!(
        second.locator("#vreader-rate").input_value().await?,
        "2.5",
        "synced speed not restored"
    );
    let restored = checkpoint(&second).await?;
    assert!(same(&restored["current"]["ordinal"], &json!(1)));
    let (restored_offset, saved_offset) = (
        num(&restored["current"]["offset"]),
        num(&cached["current"]["offset"]),
    );
    assert!(
        restored_offset >= saved_offset - 0.05,
        "restored offset {restored_offset} < {saved_offset}"
    );

    // Finishing clears automatic progress but retains the independent manual bookmark.
    fixture.worker().set_duration(0.3);
    second.locator("#vreader-next").click().await?;
    second
        .wait_for_function_with_timeout(
            "() => document.querySelector('#vreader-status').textContent === 'Finished'",
            &[],
            Duration::from_secs(10),
        )
        .await?;
    let after_finish = checkpoint(&second).await?;
    assert!(
        after_finish["current"].is_null(),
        "automatic checkpoint kept after Finished: {after_finish}"
    );
    assert!(
        after_finish["bookmark"].is_object(),
        "manual bookmark was lost after Finished: {after_finish}"
    );
    poll_place(
        &fixture,
        &id,
        |value| {
            value["pages"][""]["place"]["current"].is_null()
                && value["pages"][""]["place"]["bookmark"].is_object()
        },
        "server automatic checkpoint or manual bookmark is incorrect after Finished",
    )
    .await?;
    assert_eq!(errors(&second), Vec::<String>::new());
    Ok(ordered(&[
        ("mountedPlaybackAcrossViewsAndKeyboardSeek", json!(true)),
        ("crossDeviceResume", json!(true)),
        ("newRatesInCheckpoint", json!(true)),
        ("manualBookmarkSurvivesAutoProgressAndFinish", json!(true)),
    ]))
}
