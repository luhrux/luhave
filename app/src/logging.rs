//! Structured logging: daily-rotated files (7 kept) in the app's log directory, plus
//! stderr in debug builds. Panics are logged before the default hook runs.

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{Builder, Rotation};
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

/// Initialise logging. The returned guard must live until shutdown so buffered lines
/// are flushed.
pub fn init(log_dir: &Path) -> Result<WorkerGuard, String> {
    let appender = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("luhave")
        .filename_suffix("log")
        .max_log_files(7)
        .build(log_dir)
        .map_err(|e| format!("cannot create log file in {}: {e}", log_dir.display()))?;
    let (writer, guard) = tracing_appender::non_blocking(appender);

    let filter = EnvFilter::try_from_env("LUHAVE_LOG").unwrap_or_else(|_| {
        // zbus warns whenever a connection is closed before its listeners are.
        EnvFilter::new("info,zbus=error")
    });
    let file_layer = fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .with_target(true);
    let stderr_layer = cfg!(debug_assertions).then(|| fmt::layer().with_writer(std::io::stderr));

    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .try_init()
        .map_err(|e| format!("logging already initialised: {e}"))?;

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string panic payload>".into());
        tracing::error!(%location, %payload, "panic");
        default_hook(info);
    }));

    Ok(guard)
}
