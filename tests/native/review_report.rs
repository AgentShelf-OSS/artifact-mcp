//! `artifact-mcp review-report` end-to-end: exit codes, stdout/stderr split,
//! and that the JSON carries aggregates only.

use artifact_mcp::persistence::migrations::{self, MigrationContext};
use rusqlite::Connection;
use std::{
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

fn temp_data_dir() -> PathBuf {
    let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "artifact-mcp-review-report-{}-{sequence}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).expect("create temp data directory");
    path
}

fn run(args: &[&str], data_dir_env: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_artifact-mcp"));
    command.arg("review-report").args(args);
    command.env_clear();
    command.env("PATH", "/usr/bin:/bin");
    if let Some(data_dir) = data_dir_env {
        command.env("ARTIFACT_MCP_DATA_DIR", data_dir);
    }
    command.output().expect("run review-report")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8")
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8")
}

fn migrated_data_dir() -> PathBuf {
    let data_dir = temp_data_dir();
    let mut conn = Connection::open(data_dir.join("artifacts.db")).expect("open database");
    conn.execute_batch("PRAGMA foreign_keys=ON")
        .expect("foreign keys");
    migrations::apply(&mut conn, &MigrationContext::empty()).expect("migrate");
    conn.execute(
        "INSERT INTO artifacts (id, client_id, org, title, created_at, updated_at) \
         VALUES ('secret-artifact-id', 'publisher', 'alpha', 'SECRET-TITLE', \
                 datetime('now', '-2 days'), datetime('now'))",
        [],
    )
    .expect("insert artifact");
    conn.execute(
        "INSERT INTO feedback (id, artifact_id, org, viewer_email, body, artifact_revision, \
         anchor_x, anchor_y, created_at, resolved_at, resolved_by) \
         VALUES ('secret-thread-id', 'secret-artifact-id', 'alpha', 'person@example.com', \
                 'SECRET-BODY', 1, 0.5, 0.5, datetime('now', '-1 day'), datetime('now'), 'someone')",
        [],
    )
    .expect("insert feedback");
    drop(conn);
    data_dir
}

#[test]
fn help_exits_zero_and_prints_usage_to_stdout() {
    let output = run(&["--help"], None);
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("usage: artifact-mcp review-report [--days N] [DATA_DIR]"));
    assert!(stderr(&output).is_empty());
}

#[test]
fn malformed_arguments_are_usage_errors_with_empty_stdout() {
    for args in [
        &["--days"][..],
        &["--days=30"][..],
        &["--days", "0"][..],
        &["--days", "3651"][..],
        &["--days", "soon"][..],
        &["--bogus"][..],
        &["./data", "./other"][..],
    ] {
        let output = run(args, None);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(stdout(&output).is_empty(), "{args:?}");
        assert!(
            stderr(&output).contains("usage: artifact-mcp review-report"),
            "{args:?}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn missing_database_is_an_error_and_creates_nothing() {
    let data_dir = temp_data_dir();
    let output = run(&[data_dir.to_str().expect("utf-8 path")], None);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).is_empty());
    assert!(stderr(&output).contains("review-report:"));
    assert!(stderr(&output).contains("not found"));
    assert!(!data_dir.join("artifacts.db").exists());
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn successful_report_is_one_json_document_with_aggregates_only() {
    let data_dir = migrated_data_dir();
    let output = run(
        &["--days", "30", data_dir.to_str().expect("utf-8 path")],
        None,
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stderr(&output).is_empty());
    let document = stdout(&output);
    let value: serde_json::Value = serde_json::from_str(&document).expect("one JSON document");
    assert_eq!(value["window_days"], 30);
    assert!(value["generated_at"].is_string());
    assert!(value["window_start"].is_string());
    assert_eq!(value["total"]["artifacts"]["published"], 1);
    assert_eq!(value["total"]["threads"]["opened"], 1);
    assert_eq!(value["total"]["threads"]["resolved"], 1);
    assert_eq!(
        value["total"]["artifacts"]["time_to_first_thread_hours"]["median"],
        24.0
    );
    // No private or identifying data leaks into the report.
    for secret in [
        "secret-artifact-id",
        "secret-thread-id",
        "SECRET-TITLE",
        "SECRET-BODY",
        "person@example.com",
        "someone",
    ] {
        assert!(
            !document.contains(secret),
            "{secret} leaked into the report"
        );
    }
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn data_dir_defaults_to_the_environment_variable() {
    let data_dir = migrated_data_dir();
    let output = run(
        &["--days", "30"],
        Some(data_dir.to_str().expect("utf-8 path")),
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("JSON document");
    assert_eq!(value["total"]["artifacts"]["published"], 1);
    let _ = std::fs::remove_dir_all(&data_dir);
}
