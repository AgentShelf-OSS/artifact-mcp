// Reuse the complete, authorized route harness without changing the shared native-test target.
include!("native/u19_routes.rs");

use std::{
    net::SocketAddr,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use futures_util::StreamExt;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
    task::JoinHandle,
};

#[tokio::test]
async fn streaming_route_forwards_first_upstream_chunk_before_upstream_finishes() {
    let upstream = first_chunk_then_waiting_upstream().await;
    let token_path = std::env::temp_dir().join(format!(
        "artifact-mcp-speech-streaming-test-{}",
        std::process::id()
    ));
    std::fs::write(&token_path, "test-token\n").expect("write test token");
    // These process-local settings configure the production speech client. This test target has
    // no other speech test, so its OnceLock clients are initialized only by this test.
    unsafe {
        std::env::set_var("TTS_ENABLED", "1");
        std::env::set_var(
            "POCKET_TTS_WORKER_URL",
            format!("http://{}", upstream.address),
        );
        std::env::set_var("POCKET_TTS_WORKER_TOKEN_FILE", &token_path);
    }

    let response = build_router(deps(std::sync::Arc::new(RouteHarness::new(
        viewer("acme", false),
        Some(meta("acme")),
    ))))
    .oneshot(
        Request::builder()
            .method("POST")
            .uri("/abc123def456/speech/stream")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"text":"hello","voice":"pocket_alba"}"#))
            .expect("stream request"),
    )
    .await
    .expect("stream response");
    let mut body = response.into_body().into_data_stream();
    let first = tokio::time::timeout(Duration::from_millis(100), body.next())
        .await
        .expect("the first upstream chunk reaches the route response without buffering")
        .expect("first response chunk")
        .expect("stream response is infallible");

    assert_eq!(first.as_ref(), b"pcm");
    assert!(!upstream.finished.load(Ordering::SeqCst));
    upstream
        .release
        .send(())
        .expect("upstream waits for this test");
    upstream
        .task
        .await
        .expect("controlled upstream task completes");
    std::fs::remove_file(token_path).expect("remove test token");
}

#[tokio::test]
async fn audiobook_files_are_revision_scoped_authorized_and_range_readable() {
    // Isolate AUDIOBOOK_DIR and the lazy speech clients from the other tests.
    if std::env::var_os("AUDIOBOOK_TEST_CHILD").is_none() {
        let root = std::env::temp_dir().join(format!("artifact-audiobook-{}", nanoid::nanoid!(12)));
        let book = root.join("acme/abc123def456/2");
        std::fs::create_dir_all(&book).expect("create audiobook tree");
        std::fs::write(book.join("manifest.json"), br#"{"version":1}"#).expect("write manifest");
        std::fs::write(book.join("0.mp3"), b"0123456789").expect("write chapter audio");
        #[cfg(unix)]
        std::os::unix::fs::symlink("0.mp3", book.join("1.mp3")).expect("test symlink");
        let status = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "audiobook_files_are_revision_scoped_authorized_and_range_readable",
            ])
            .env("AUDIOBOOK_TEST_CHILD", "1")
            .env("AUDIOBOOK_DIR", &root)
            .status()
            .expect("run isolated route test");
        std::fs::remove_dir_all(&root).expect("remove test book");
        assert!(status.success());
        return;
    }
    let app = build_router(deps(std::sync::Arc::new(RouteHarness::new(
        viewer("acme", false),
        Some(meta("acme")),
    ))));
    let voices = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/abc123def456/speech/voices")
                .header("cf-access-authenticated-user-email", "viewer@example.test")
                .body(Body::empty())
                .expect("voices request"),
        )
        .await
        .expect("voices response");
    assert_eq!(voices.status(), StatusCode::OK);
    let voices = to_bytes(voices.into_body(), 1024 * 1024)
        .await
        .expect("voices JSON");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&voices).unwrap()["audiobookRevision"],
        2
    );

    let ranged = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/abc123def456/speech/audiobook/2/0.mp3")
                .header("cf-access-authenticated-user-email", "viewer@example.test")
                .header("range", "bytes=2-5")
                .body(Body::empty())
                .expect("range request"),
        )
        .await
        .expect("range response");
    assert_eq!(ranged.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(ranged.headers()["content-range"], "bytes 2-5/10");
    assert_eq!(ranged.headers()["content-type"], "audio/mpeg");
    assert_eq!(
        to_bytes(ranged.into_body(), 100)
            .await
            .expect("range body")
            .as_ref(),
        b"2345"
    );

    assert_eq!(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/abc123def456/speech/audiobook/2/0.mp3")
                    .header("range", "bytes=10-")
                    .body(Body::empty())
                    .unwrap()
            )
            .await
            .unwrap()
            .status(),
        StatusCode::RANGE_NOT_SATISFIABLE
    );
    let head = app
        .clone()
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri("/abc123def456/speech/audiobook/2/0.mp3")
                .header("cf-access-authenticated-user-email", "viewer@example.test")
                .body(Body::empty())
                .expect("HEAD request"),
        )
        .await
        .expect("HEAD response");
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()["content-length"], "10");
    assert!(
        to_bytes(head.into_body(), 100)
            .await
            .expect("empty HEAD body")
            .is_empty()
    );

    for (path, status) in [
        (
            "/abc123def456/speech/audiobook/2/1.mp3",
            StatusCode::NOT_FOUND,
        ),
        (
            "/abc123def456/speech/audiobook/1/0.mp3",
            StatusCode::NOT_FOUND,
        ),
        (
            "/abc123def456/speech/audiobook/2/500.mp3",
            StatusCode::NOT_FOUND,
        ),
        (
            "/abc123def456/speech/audiobook/2/../manifest.json",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header("cf-access-authenticated-user-email", "viewer@example.test")
                    .body(Body::empty())
                    .expect("invalid audiobook request"),
            )
            .await
            .expect("invalid audiobook response");
        assert_eq!(response.status(), status, "{path}");
    }

    let cross_tenant = build_router(deps(std::sync::Arc::new(RouteHarness::new(
        viewer("other", false),
        Some(meta("acme")),
    ))))
    .oneshot(
        Request::builder()
            .uri("/abc123def456/speech/audiobook/2/0.mp3")
            .header("cf-access-authenticated-user-email", "other@example.test")
            .body(Body::empty())
            .expect("cross-tenant request"),
    )
    .await
    .expect("cross-tenant response");
    assert_eq!(cross_tenant.status(), StatusCode::NOT_FOUND);
}

struct ControlledUpstream {
    address: SocketAddr,
    release: oneshot::Sender<()>,
    finished: std::sync::Arc<AtomicBool>,
    task: JoinHandle<()>,
}

async fn first_chunk_then_waiting_upstream() -> ControlledUpstream {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind controlled upstream");
    let address = listener.local_addr().expect("controlled upstream address");
    let (finish_tx, finish_rx) = oneshot::channel();
    let finished = std::sync::Arc::new(AtomicBool::new(false));
    let server_finished = std::sync::Arc::clone(&finished);
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept streaming request");
        let mut request_start = [0; 1];
        socket
            .read_exact(&mut request_start)
            .await
            .expect("read streaming request");
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/vnd.artifact.pcm\r\nTransfer-Encoding: chunked\r\n\r\n3\r\npcm\r\n",
            )
            .await
            .expect("write first upstream chunk");
        finish_rx.await.expect("test releases controlled upstream");
        socket
            .write_all(b"0\r\n\r\n")
            .await
            .expect("finish controlled upstream response");
        server_finished.store(true, Ordering::SeqCst);
    });
    ControlledUpstream {
        address,
        release: finish_tx,
        finished,
        task,
    }
}
