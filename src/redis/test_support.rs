//! Helpers for tests that run against a real local `redis-server`.

use std::process::{Child, Command};

/// Starts a throwaway `redis-server` on `port` (needs it on the PATH).
pub fn start_redis(port: u16) -> Result<Child, String> {
    Command::new("redis-server")
        .args([
            "--port",
            &port.to_string(),
            "--save",
            "",
            "--appendonly",
            "no",
        ])
        .stdout(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("could not start redis-server: {error}"))
}
