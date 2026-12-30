//! Argument parsing and exit codes for the operator subcommands.
//!
//! Exit codes: 0 success, 1 failure, 2 usage error, 128 + signal number when a signal stopped a
//! backup (its staging directory is removed first).

use std::{
    ffi::{OsStr, OsString},
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
};

use super::{
    backup::{
        self, BackupError, BackupObserver, BackupOptions, Cancel, DEFAULT_KEEP, VerifyOptions,
    },
    review_report::{self, ReviewReportError},
    web_push_keys::VapidKeyPair,
};
use crate::config::OsRandom;

/// The server binary's usage line.
pub const USAGE: &str = "usage: artifact-mcp [healthcheck | check-action-grants FILE \
     | backup [DATA_DIR] [DEST_ROOT] [KEEP] \
     | verify-backup [--database-required] [--preview-manifest-required] DIR \
     | web-push-keys | review-report [--days N] [DATA_DIR]]";

const BACKUP_HELP: &str = "\
usage: artifact-mcp backup [DATA_DIR] [DEST_ROOT] [KEEP]

Write a consistent, verified backup of DATA_DIR to DEST_ROOT/backup-<UTC stamp>-<suffix>,
then keep only the newest KEEP backups.

  DATA_DIR   default: $ARTIFACT_MCP_DATA_DIR, else ./data
  DEST_ROOT  default: $ARTIFACT_MCP_BACKUP_DIR, else ./backups
  KEEP       positive integer, default 14";

const VERIFY_HELP: &str = "\
usage: artifact-mcp verify-backup [--database-required] [--preview-manifest-required] DIR

Check a backup directory against its database snapshot without changing it.

  --database-required          fail when DIR has no artifacts.db
  --preview-manifest-required  fail when DIR has no preview-sha256.json";

const WEB_PUSH_HELP: &str = "\
usage: artifact-mcp web-push-keys

Print a new VAPID key pair for Web Push reminders. Put the WEB_PUSH_VAPID_PRIVATE_KEY line in
the server environment; the server derives the public key.";

const REVIEW_REPORT_HELP: &str = "\
usage: artifact-mcp review-report [--days N] [DATA_DIR]

Print one JSON document of aggregate review metrics for the last N days. The database is
opened read-only and never migrated, so this is safe while the server is running. The
report contains aggregates only: no emails, names, titles, comments, or IDs.

  --days N   whole number from 1 to 3650, default 30
  DATA_DIR   default: $ARTIFACT_MCP_DATA_DIR, else ./data";

/// Run an operator subcommand, or return `None` when `args` names none.
pub async fn dispatch(args: &[OsString]) -> Option<ExitCode> {
    let (command, rest) = args.split_first()?;
    match command.to_str()? {
        "backup" => Some(backup_command(rest).await),
        "verify-backup" => Some(verify_command(rest)),
        "web-push-keys" => Some(web_push_keys_command(rest)),
        "review-report" => Some(review_report_command(rest)),
        _ => None,
    }
}

fn is_help(args: &[OsString]) -> bool {
    matches!(args, [flag] if flag == "-h" || flag == "--help")
}

fn usage_error(help: &str) -> ExitCode {
    eprintln!("{help}");
    ExitCode::from(2)
}

/// `${N:-${VAR:-default}}`: an empty argument or variable counts as unset.
fn positional(args: &[OsString], index: usize, variable: &str, default: &str) -> OsString {
    args.get(index)
        .filter(|value| !value.is_empty())
        .cloned()
        .or_else(|| std::env::var_os(variable).filter(|value| !value.is_empty()))
        .unwrap_or_else(|| OsString::from(default))
}

async fn backup_command(args: &[OsString]) -> ExitCode {
    if is_help(args) {
        println!("{BACKUP_HELP}");
        return ExitCode::SUCCESS;
    }
    if args.len() > 3 {
        return usage_error(BACKUP_HELP);
    }
    let keep = match args.get(2).filter(|value| !value.is_empty()) {
        None => Ok(DEFAULT_KEEP),
        Some(raw) => raw
            .to_str()
            .ok_or(BackupError::InvalidKeep)
            .and_then(backup::parse_keep),
    };
    let keep = match keep {
        Ok(keep) => keep,
        Err(error) => return failure(&error),
    };
    let options = BackupOptions {
        data_dir: PathBuf::from(positional(args, 0, "ARTIFACT_MCP_DATA_DIR", "./data")),
        dest_root: PathBuf::from(positional(args, 1, "ARTIFACT_MCP_BACKUP_DIR", "./backups")),
        keep,
    };

    let cancel = Arc::new(Cancel::default());
    let worker_cancel = Arc::clone(&cancel);
    let work = move || {
        let mut observer = observer(&worker_cancel);
        let report = backup::run_backup(&options, &worker_cancel, observer.as_mut())?;
        println!("{report}");
        for name in backup::prune_backups(&options.dest_root, options.keep, &worker_cancel)? {
            println!("backup: pruned {name}");
        }
        Ok(())
    };
    match run_until_signal(work, &cancel).await {
        Outcome::Finished(Ok(())) => ExitCode::SUCCESS,
        Outcome::Finished(Err(error)) => failure(&error),
        Outcome::Signalled { signal, settled } => {
            if settled {
                eprintln!("backup: stopped by signal {signal}; no incomplete staging left");
            } else {
                eprintln!(
                    "backup: stopped by a second signal; an .incomplete-* directory may remain"
                );
            }
            ExitCode::from(128_u8.saturating_add(signal))
        }
    }
}

fn failure(error: &BackupError) -> ExitCode {
    eprintln!("backup: {error}");
    ExitCode::FAILURE
}

enum Outcome {
    Finished(Result<(), BackupError>),
    /// `settled`: the worker stopped (and cleaned up) before the process exits.
    Signalled {
        signal: u8,
        settled: bool,
    },
}

/// Run `work` on a blocking thread. On SIGINT, SIGTERM, or SIGHUP, cancel it and wait until it
/// has removed its staging directory; a second signal stops waiting. The handlers are installed
/// before the work starts, so no signal can skip the cleanup.
async fn run_until_signal<F>(work: F, cancel: &Cancel) -> Outcome
where
    F: FnOnce() -> Result<(), BackupError> + Send + 'static,
{
    use tokio::signal::unix::{SignalKind, signal};

    let mut terminate = signal(SignalKind::terminate()).ok();
    let mut interrupt = signal(SignalKind::interrupt()).ok();
    let mut hangup = signal(SignalKind::hangup()).ok();
    let mut worker = tokio::task::spawn_blocking(work);
    let received = tokio::select! {
        joined = &mut worker => return Outcome::Finished(joined_result(joined)),
        () = next(&mut terminate) => 15,
        () = next(&mut interrupt) => 2,
        () = next(&mut hangup) => 1,
    };
    cancel.cancel();
    tokio::select! {
        joined = &mut worker => match joined_result(joined) {
            // The run completed before it saw the cancellation.
            Ok(()) => Outcome::Finished(Ok(())),
            Err(_) => Outcome::Signalled { signal: received, settled: true },
        },
        () = next(&mut terminate) => Outcome::Signalled { signal: received, settled: false },
        () = next(&mut interrupt) => Outcome::Signalled { signal: received, settled: false },
        () = next(&mut hangup) => Outcome::Signalled { signal: received, settled: false },
    }
}

fn joined_result(
    joined: Result<Result<(), BackupError>, tokio::task::JoinError>,
) -> Result<(), BackupError> {
    joined.unwrap_or_else(|error| {
        Err(BackupError::Io {
            action: "backup worker failed".to_owned(),
            source: std::io::Error::other(error.to_string()),
        })
    })
}

async fn next(signal: &mut Option<tokio::signal::unix::Signal>) {
    match signal {
        Some(signal) => {
            let _ = signal.recv().await;
        }
        None => std::future::pending().await,
    }
}

#[cfg(not(debug_assertions))]
fn observer(_cancel: &Arc<Cancel>) -> Box<dyn BackupObserver + Send> {
    Box::new(backup::WarningsToStderr)
}

/// Debug builds only: `ARTIFACT_MCP_BACKUP_TEST_PAUSE=<file>` makes the run create `<file>` at
/// the checkpoint named by `ARTIFACT_MCP_BACKUP_TEST_PHASE` (`before-snapshot` or
/// `after-snapshot`, the default) and wait until the file is removed or the run is cancelled.
/// The signal-cleanup test uses it; release builds ignore both variables.
#[cfg(debug_assertions)]
fn observer(cancel: &Arc<Cancel>) -> Box<dyn BackupObserver + Send> {
    let Some(file) = std::env::var_os("ARTIFACT_MCP_BACKUP_TEST_PAUSE") else {
        return Box::new(backup::WarningsToStderr);
    };
    let phase = std::env::var("ARTIFACT_MCP_BACKUP_TEST_PHASE")
        .unwrap_or_else(|_| "after-snapshot".to_owned());
    Box::new(TestPause {
        file: PathBuf::from(file),
        phase,
        cancel: Arc::clone(cancel),
    })
}

#[cfg(debug_assertions)]
struct TestPause {
    file: PathBuf,
    phase: String,
    cancel: Arc<Cancel>,
}

#[cfg(debug_assertions)]
impl BackupObserver for TestPause {
    fn reached(&mut self, point: backup::Checkpoint<'_>) -> Result<(), BackupError> {
        let matches = matches!(
            (self.phase.as_str(), point),
            ("before-snapshot", backup::Checkpoint::BeforeSnapshot)
                | ("after-snapshot", backup::Checkpoint::AfterSnapshot { .. })
        );
        if !matches {
            return Ok(());
        }
        std::fs::write(&self.file, b"").map_err(|source| BackupError::Io {
            action: "cannot create the test pause file".to_owned(),
            source,
        })?;
        while self.file.exists() {
            self.cancel.check()?;
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Ok(())
    }
}

fn verify_command(args: &[OsString]) -> ExitCode {
    if is_help(args) {
        println!("{VERIFY_HELP}");
        return ExitCode::SUCCESS;
    }
    let mut options = VerifyOptions::default();
    let mut directory: Option<&OsStr> = None;
    for arg in args {
        match arg.to_str() {
            Some("--database-required") => options.database_required = true,
            Some("--preview-manifest-required") => options.preview_manifest_required = true,
            Some(flag) if flag.starts_with('-') && flag.len() > 1 => {
                return usage_error(VERIFY_HELP);
            }
            _ if directory.is_none() => directory = Some(arg),
            _ => return usage_error(VERIFY_HELP),
        }
    }
    let Some(directory) = directory else {
        return usage_error(VERIFY_HELP);
    };
    let directory = PathBuf::from(directory);
    match backup::verify_backup(&directory, options) {
        Ok(summary) => {
            println!("verify-backup: {} ok ({summary})", directory.display());
            ExitCode::SUCCESS
        }
        Err(error) => failure(&error),
    }
}

fn web_push_keys_command(args: &[OsString]) -> ExitCode {
    if is_help(args) {
        println!("{WEB_PUSH_HELP}");
        return ExitCode::SUCCESS;
    }
    if !args.is_empty() {
        return usage_error(WEB_PUSH_HELP);
    }
    match VapidKeyPair::generate(&OsRandom) {
        Ok(pair) => {
            print!("{}", pair.render());
            ExitCode::SUCCESS
        }
        Err(_) => {
            eprintln!("web-push-keys: the operating system random source failed");
            ExitCode::FAILURE
        }
    }
}

/// Parsed `review-report` arguments: `--days` may appear before or after
/// the single optional `DATA_DIR` positional.
struct ReviewReportRequest {
    days: u32,
    data_dir: Option<PathBuf>,
}

fn parse_review_report_args(args: &[OsString]) -> Result<ReviewReportRequest, ()> {
    let mut days = review_report::DEFAULT_DAYS;
    let mut data_dir = None;
    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(());
        };
        if arg == "--days" {
            let Some(raw) = args.get(index + 1) else {
                return Err(());
            };
            days = raw
                .to_str()
                .ok_or(())
                .and_then(|raw| review_report::parse_days(raw).map_err(|_| ()))?;
            index += 2;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(());
        } else if data_dir.is_none() {
            data_dir = Some(PathBuf::from(arg));
            index += 1;
        } else {
            return Err(());
        }
    }
    Ok(ReviewReportRequest { days, data_dir })
}

fn review_report_command(args: &[OsString]) -> ExitCode {
    if is_help(args) {
        println!("{REVIEW_REPORT_HELP}");
        return ExitCode::SUCCESS;
    }
    let Ok(request) = parse_review_report_args(args) else {
        return usage_error(REVIEW_REPORT_HELP);
    };
    let data_dir = request.data_dir.unwrap_or_else(|| {
        PathBuf::from(
            std::env::var_os("ARTIFACT_MCP_DATA_DIR")
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| OsString::from("./data")),
        )
    });
    let now_unix_millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    match review_report::generate_report(&data_dir, request.days, now_unix_millis) {
        Ok(report) => match serde_json::to_string_pretty(&report) {
            Ok(document) => {
                println!("{document}");
                ExitCode::SUCCESS
            }
            Err(error) => review_report_failure(&ReviewReportError::Io {
                action: "serialize the review report",
                source: std::io::Error::other(error.to_string()),
            }),
        },
        Err(error) => review_report_failure(&error),
    }
}

fn review_report_failure(error: &ReviewReportError) -> ExitCode {
    eprintln!("review-report: {error}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn review_report_defaults_to_30_days_and_no_data_dir() {
        let request = parse_review_report_args(&os(&[])).unwrap();
        assert_eq!(request.days, 30);
        assert_eq!(request.data_dir, None);
    }

    #[test]
    fn review_report_accepts_days_and_data_dir_in_either_order() {
        let request = parse_review_report_args(&os(&["--days", "7", "./data"])).unwrap();
        assert_eq!(request.days, 7);
        assert_eq!(request.data_dir, Some(PathBuf::from("./data")));
        let request = parse_review_report_args(&os(&["./data", "--days", "3650"])).unwrap();
        assert_eq!(request.days, 3650);
        assert_eq!(request.data_dir, Some(PathBuf::from("./data")));
    }

    #[test]
    fn review_report_rejects_unknown_and_malformed_arguments() {
        for args in [
            &["--days"][..],
            &["--days=30"][..],
            &["--days", "0"][..],
            &["--days", "3651"][..],
            &["--days", "soon"][..],
            &["--bogus"][..],
            &["./data", "./other"][..],
        ] {
            assert!(
                parse_review_report_args(&os(args)).is_err(),
                "{args:?} must be a usage error"
            );
        }
    }
}
