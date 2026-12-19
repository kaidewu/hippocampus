use tracing::Level;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt;

pub fn log_filter(own: Level) -> Targets {
    Targets::new()
        .with_default(Level::WARN)
        .with_target("hippocampus", own)
}

pub fn init_logging() {
    let subscriber = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::INFO));
    let _ = tracing::subscriber::set_global_default(subscriber);
}
