//! Logs the Redis pool's connection lifecycle: a connection that errors, stops answering, or
//! reconnects. A command that stalls on a bad connection shows up in request logs only as a
//! timeout; these lines say which connection broke, when, and when it came back.

use fred::interfaces::{ClientLike, EventInterface};

const TAG: &str = "redis_connection";

/// Start one listener per pooled client for the life of the process.
pub fn log_connection_events(pool: &redis_interface::RedisConnectionPool) {
    for client in pool.pool.clients() {
        let client_id = client.id().to_string();

        let id = client_id.clone();
        client.on_error(move |error| {
            crate::logger::error!(
                tag = TAG,
                action = "error",
                redis_client = %id,
                "Redis connection error: {error:?}"
            );
            Ok(())
        });

        let id = client_id.clone();
        client.on_unresponsive(move |server| {
            crate::logger::warn!(
                tag = TAG,
                action = "unresponsive",
                redis_client = %id,
                redis_server = %server,
                "Redis connection stopped answering; reconnecting"
            );
            Ok(())
        });

        let id = client_id;
        client.on_reconnect(move |server| {
            crate::logger::info!(
                tag = TAG,
                action = "reconnected",
                redis_client = %id,
                redis_server = %server,
                "Redis connection re-established"
            );
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fred::interfaces::KeysInterface;
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    fn start_redis(port: u16) -> Result<Child, String> {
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

    fn signal(child: &Child, signal: &str) -> Result<(), String> {
        Command::new("kill")
            .args([signal, &child.id().to_string()])
            .status()
            .map_err(|error| error.to_string())
            .map(|_| ())
    }

    /// Poll a GET until it answers or `within` runs out.
    async fn answers_within(
        pool: &redis_interface::RedisConnectionPool,
        within: Duration,
    ) -> Option<Duration> {
        let started = Instant::now();
        while started.elapsed() < within {
            let get = pool.pool.get::<Option<String>, _>("connection_events_test");
            if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_millis(500), get).await {
                return Some(started.elapsed());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        None
    }

    /// A pool on the shipped settings heals, without a restart, from a server that goes silent
    /// and from one that is replaced. Needs `redis-server` on the PATH.
    #[tokio::test]
    #[ignore = "starts and stops a local redis-server"]
    #[allow(clippy::panic_in_result_fn)]
    async fn pool_recovers_from_a_silent_and_a_replaced_server() -> Result<(), String> {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        let port = 6391;
        let mut server = start_redis(port)?;
        tokio::time::sleep(Duration::from_millis(500)).await;

        let settings = redis_interface::RedisSettings {
            host: "127.0.0.1".to_string(),
            port,
            pool_size: 2,
            reconnect_max_attempts: 0,
            reconnect_delay: 500,
            unresponsive_timeout: 2,
            unresponsive_check_interval: 1,
            ..Default::default()
        };
        let pool = redis_interface::RedisConnectionPool::new_without_event_emitter(&settings)
            .await
            .map_err(|error| error.to_string())?;
        log_connection_events(&pool);
        answers_within(&pool, Duration::from_secs(1))
            .await
            .ok_or("no answer from a healthy server")?;

        // Silent: the server stops answering but keeps its sockets open.
        signal(&server, "-STOP")?;
        let while_silent = answers_within(&pool, Duration::from_secs(4)).await;
        signal(&server, "-CONT")?;
        assert!(while_silent.is_none(), "a stopped server answered");
        let healed = answers_within(&pool, Duration::from_secs(5)).await;
        assert!(healed.is_some(), "no answer after the server resumed");

        // Replaced: the server goes away for longer than a few quick retries, then returns.
        server.kill().map_err(|error| error.to_string())?;
        let _ = server.wait();
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut server = start_redis(port)?;
        let healed = answers_within(&pool, Duration::from_secs(5)).await;
        let _ = server.kill();
        assert!(healed.is_some(), "no answer after the server came back");
        Ok(())
    }
}
