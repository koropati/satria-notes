use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::ExitCode;
use std::time::Duration;

use notes_server::config::Config;
use notes_server::presentation::router;
use notes_server::{BoxError, seed_admin, wire};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::EnvFilter;

/// `notes-server healthcheck`: used by the container HEALTHCHECK so the runtime image needs no curl.
fn healthcheck() -> ExitCode {
    let port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let probe = || -> std::io::Result<bool> {
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        s.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
        let mut buf = [0u8; 12];
        s.read_exact(&mut buf)?;
        Ok(buf.ends_with(b"200"))
    };
    if probe().unwrap_or(false) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Postgres may still be starting (compose/quadlet): retry for about a minute.
async fn connect_db(url: &str) -> Result<PgPool, sqlx::Error> {
    let mut attempt = 0;
    loop {
        match PgPoolOptions::new()
            .max_connections(16)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await
        {
            Ok(pool) => return Ok(pool),
            Err(e) if attempt < 20 => {
                attempt += 1;
                tracing::warn!(attempt, error = %e, "database not reachable yet, retrying");
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}

/// `serve` (default) runs the API; `seed-admin` only creates the admin account and exits.
async fn run(seed_only: bool) -> Result<(), BoxError> {
    let config = Config::from_env()?;
    let db = connect_db(&config.database_url).await?;
    sqlx::migrate!("./migrations").run(&db).await?;
    let state = wire(&config, db, "notes:", None).await?;
    seed_admin(&config, &state).await?;
    if seed_only {
        return Ok(());
    }
    // Remove files left behind by deleted entries/users, at startup and every 6 hours.
    let media = state.media.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(6 * 3600));
        loop {
            every.tick().await;
            match media.gc().await {
                Ok(r) => tracing::info!(blobs = r.blobs, "media gc"),
                Err(e) => tracing::warn!(error = %e, "media gc failed"),
            }
        }
    });

    // Reminder notifications: claim due reminders every 30 s (safe with several instances).
    let reminders = state.reminders.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(30));
        loop {
            every.tick().await;
            match reminders.tick().await {
                Ok(0) => {}
                Ok(n) => tracing::info!(fired = n, "reminders fired"),
                Err(e) => tracing::warn!(error = %e, "reminder tick failed"),
            }
        }
    });

    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "listening");
    axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    match command.as_deref() {
        None | Some("serve" | "seed-admin") => {}
        Some("healthcheck") => return healthcheck(),
        Some(other) => {
            eprintln!("unknown command {other:?}; use serve | seed-admin | healthcheck");
            return ExitCode::FAILURE;
        }
    }
    let dotenv = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    // A missing .env is normal (containers); a malformed one silently drops every later line.
    if let Err(e) = dotenv
        && !e.not_found()
    {
        tracing::warn!(error = %e, ".env could not be parsed; later variables were not loaded");
    }
    match run(command.as_deref() == Some("seed-admin")).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "fatal");
            ExitCode::FAILURE
        }
    }
}
