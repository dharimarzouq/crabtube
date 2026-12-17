//! CrabTube: a simple terminal YouTube client. A Rust port of GopherTube.

mod app;
mod config;
mod error;
mod fzf;
mod player;
mod preview;
mod scrape;
mod term;
mod theme;

use clap::Parser;
use config::{Settings, expand_env};
use std::path::PathBuf;

/// A simple terminal based YouTube interface.
#[derive(Parser)]
#[command(name = "crabtube", version, author)]
struct Cli {
    /// Config file [default: $HOME/.config/crabtube/crabtube.toml]
    #[arg(short, long, env = "CRABTUBE_CONFIG", value_name = "FILE")]
    config: Option<PathBuf>,

    /// Where downloads are saved [default: $HOME/Videos/CrabTube]
    #[arg(short, long, value_name = "DIR")]
    downloads_path: Option<String>,

    /// Number of search results to fetch [default: 30]
    #[arg(short = 'l', long, value_name = "N")]
    search_limit: Option<usize>,

    /// Video quality: <height>p (e.g. 1080p, 720p) or Audio [default: 720p]
    #[arg(short, long, value_parser = config::validate_quality)]
    quality: Option<String>,

    /// Color theme [default: Slate]
    #[arg(short, long, value_parser = clap::builder::PossibleValuesParser::new(theme::names()))]
    theme: Option<String>,

    /// Start mpv in fullscreen (--fullscreen=false for a window) [default: true]
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
    fullscreen: Option<bool>,
}

fn resolve(cli: Cli) -> Result<Settings, String> {
    let config_path = cli
        .config
        .unwrap_or_else(|| PathBuf::from(expand_env(config::DEFAULT_CONFIG_PATH)));
    let file = config::load(&config_path)?;
    let quality = match cli.quality.or(file.quality) {
        Some(q) => config::validate_quality(&q).map_err(|e| format!("{}: {e}", config_path.display()))?,
        None => config::DEFAULT_QUALITY.to_string(),
    };
    Ok(Settings {
        search_limit: cli
            .search_limit
            .or(file.search_limit)
            .unwrap_or(config::DEFAULT_SEARCH_LIMIT)
            .max(1),
        quality,
        downloads_path: cli
            .downloads_path
            .or(file.downloads_path)
            .unwrap_or_else(|| expand_env(config::DEFAULT_DOWNLOADS_PATH)),
        theme: cli
            .theme
            .or(file.theme)
            .unwrap_or_else(|| config::DEFAULT_THEME.to_string()),
        fullscreen: cli.fullscreen.or(file.fullscreen).unwrap_or(true),
        config_path,
    })
}

fn run() -> Result<(), String> {
    let mut settings = resolve(Cli::parse())?;
    term::require_tools(&["fzf", "chafa"]).map_err(|e| format!("{e} (both are required)"))?;
    if !theme::apply(&settings.theme) {
        settings.theme = theme::current().name.to_string();
    }
    term::guard_terminal();
    app::App { settings }.run().map_err(|e| e.to_string())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
