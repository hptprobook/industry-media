use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

pub const LOG_FILE_PREFIX: &str = "industry-media";

/// Structured logging: JSON lines to a daily-rotated file in the app log dir,
/// plus human-readable stderr in debug builds. `RUST_LOG` overrides `default_level`.
///
/// Returns the guard that must be kept alive to flush the file writer.
pub fn init(logs_dir: &Path, default_level: &str) -> Option<WorkerGuard> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(format!(
            "{default_level},industry_media_desktop_lib={default_level},sqlx=warn,tao=warn,wry=warn,hyper=warn,hyper_util=warn,reqwest=warn,rustls=warn,h2=warn"
        ))
    });

    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix("jsonl")
        .max_log_files(14)
        .build(logs_dir);

    let (file_layer, guard) = match appender {
        Ok(appender) => {
            let (writer, guard) = tracing_appender::non_blocking(appender);
            let layer = fmt::layer()
                .json()
                .with_current_span(true)
                .with_target(true)
                .with_writer(writer);
            (Some(layer), Some(guard))
        }
        Err(e) => {
            eprintln!("cannot open log file in {}: {e}", logs_dir.display());
            (None, None)
        }
    };

    let stderr_layer = cfg!(debug_assertions).then(|| fmt::layer().with_writer(std::io::stderr));

    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .try_init();

    guard
}
