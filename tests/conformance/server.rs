// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//
// Rust production-server driver: start the real server binary against a caller-owned DATA_DIR
// and PORT, wait for its own `listener ready` log line and then /health, and stop it cleanly
// (SIGTERM, then SIGKILL after 3 s).

use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::http::{self, Request};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const STARTUP_INTERVAL: Duration = Duration::from_millis(100);
const HEALTH_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_GRACE: Duration = Duration::from_secs(3);

pub struct Server {
    child: Option<Child>,
    port: u16,
    logs: Arc<Mutex<Vec<u8>>>,
    pumps: Vec<JoinHandle<()>>,
}

fn describe_exit(status: ExitStatus) -> String {
    let code = status
        .code()
        .map_or_else(|| "null".to_owned(), |code| code.to_string());
    let signal = status
        .signal()
        .map_or_else(|| "null".to_owned(), |signal| format!("signal {signal}"));
    format!("code={code} signal={signal}")
}

fn pump(mut source: impl Read + Send + 'static, logs: Arc<Mutex<Vec<u8>>>) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0_u8; 8192];
        while let Ok(read) = source.read(&mut buffer) {
            if read == 0 {
                break;
            }
            logs.lock()
                .expect("server log buffer")
                .extend_from_slice(&buffer[..read]);
        }
    })
}

/// Wait until this child has bound its listener and /health answers 200.
///
/// The port was picked by binding then releasing it, so another process may
/// take it while this child is still bootstrapping. A 200 from /health alone
/// can therefore be the thief's answer, not this child's, and trusting it
/// leaves the case running against a server that is about to stop. The
/// child's own `listener ready` log line is the explicit signal that this
/// child owns the port; /health is only probed once it has appeared.
pub fn wait_for_startup(
    port: u16,
    mut logs: impl FnMut() -> String,
    mut exited: impl FnMut() -> Option<String>,
) -> Result<(), String> {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    let mut listener_ready = false;
    let mut last_error = String::from("no attempt completed");
    while Instant::now() < deadline {
        if let Some(exit) = exited() {
            return Err(if listener_ready {
                format!("Rust server exited after listener ready: {exit}")
            } else {
                format!("Rust server exited before listener ready: {exit}")
            });
        }
        if !listener_ready && logs().contains("listener ready") {
            listener_ready = true;
        }
        if listener_ready {
            let request = Request {
                method: "GET",
                path: "/health",
                headers: &[],
                body: None,
            };
            match http::send(port, &request, HEALTH_REQUEST_TIMEOUT) {
                Ok(response) if response.status == 200 => return Ok(()),
                Ok(response) => last_error = format!("/health returned {}", response.status),
                Err(error) => last_error = error,
            }
        }
        thread::sleep(STARTUP_INTERVAL);
    }
    Err(format!(
        "Server did not become healthy at http://127.0.0.1:{port} \
         (listener ready seen: {listener_ready}): {last_error}"
    ))
}

impl Server {
    /// Start the binary with only PATH and HOME inherited, plus `env`, DATA_DIR and PORT.
    /// A spawn failure, an early exit, or a missed health deadline returns the server output.
    pub fn start(
        binary: &Path,
        cwd: &Path,
        data_dir: &Path,
        port: u16,
        env: &[(String, String)],
    ) -> Result<Self, String> {
        let mut command = Command::new(binary);
        command.current_dir(cwd).env_clear();
        for inherited in ["PATH", "HOME"] {
            if let Some(value) = std::env::var_os(inherited) {
                command.env(inherited, value);
            }
        }
        for (name, value) in env {
            command.env(name, value);
        }
        command
            .env("DATA_DIR", data_dir)
            .env("PORT", port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| format!("could not start {}: {error}", binary.display()))?;
        let logs = Arc::new(Mutex::new(Vec::new()));
        let mut pumps = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            pumps.push(pump(stdout, Arc::clone(&logs)));
        }
        if let Some(stderr) = child.stderr.take() {
            pumps.push(pump(stderr, Arc::clone(&logs)));
        }
        let mut server = Self {
            child: Some(child),
            port,
            logs,
            pumps,
        };
        let startup = {
            let logs = Arc::clone(&server.logs);
            let child = server.child.as_mut().expect("child just started");
            wait_for_startup(
                port,
                || String::from_utf8_lossy(&logs.lock().expect("server log buffer")).into_owned(),
                || child.try_wait().ok().flatten().map(describe_exit),
            )
        };
        if let Err(error) = startup {
            server.stop();
            let output = server.logs();
            let output = output.trim();
            return Err(if output.is_empty() {
                error
            } else {
                format!("{error}\nRust server output:\n{output}")
            });
        }
        Ok(server)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn logs(&self) -> String {
        String::from_utf8_lossy(&self.logs.lock().expect("server log buffer")).into_owned()
    }

    /// Stop cleanly. Idempotent.
    pub fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if child.try_wait().ok().flatten().is_none() {
            let terminated = Command::new("kill")
                .arg("-TERM")
                .arg(child.id().to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            let deadline = Instant::now() + STOP_GRACE;
            loop {
                if child.try_wait().ok().flatten().is_some() {
                    break;
                }
                if !terminated || Instant::now() >= deadline {
                    let _ = child.kill();
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            let _ = child.wait();
        }
        for pump in self.pumps.drain(..) {
            let _ = pump.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}
