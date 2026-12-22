//! CrabTube: a simple terminal YouTube client. A Rust port of GopherTube.

mod app;
mod audioui;
mod config;
mod controls;
mod error;
mod fzf;
mod history;
mod links;
mod media;
mod player;
mod preview;
mod quotes;
mod relay;
mod scrape;
mod sponsorblock;
mod term;
mod theme;
mod thumb;
mod twitch;
mod ui;

use clap::Parser;
use config::Settings;
use std::path::PathBuf;

/// A simple terminal based YouTube interface.
#[derive(Parser)]
#[command(name = "crabtube", version, author)]
struct Cli {
    /// Config file [default: ~/.config/crabtube/crabtube.toml, %APPDATA%\crabtube\crabtube.toml on Windows]
    #[arg(short, long, env = "CRABTUBE_CONFIG", value_name = "FILE")]
    config: Option<PathBuf>,

    /// Where downloads are saved [default: ~/Videos/CrabTube]
    #[arg(short, long, value_name = "DIR")]
    downloads_path: Option<String>,

    /// Number of search results to fetch [default: 30]
    #[arg(short = 'l', long, value_name = "N")]
    search_limit: Option<usize>,

    /// YouTube results to have ready to play, 0 for none [default: 1]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(0..=8))]
    preload: Option<u8>,

    /// Video quality: <height>p (e.g. 1080p, 720p) or Audio [default: 720p]
    #[arg(short, long, value_parser = config::validate_quality)]
    quality: Option<String>,

    /// Color theme [default: Slate]
    #[arg(short, long, value_parser = clap::builder::PossibleValuesParser::new(theme::names()))]
    theme: Option<String>,

    /// Start videos in fullscreen [default: false]
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
    fullscreen: Option<bool>,

    /// Modern video controls (--modern-controls=false for mpv's own) [default: true]
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
    modern_controls: Option<bool>,

    /// Reach YouTube over IPv4 only, for when it takes you for a bot [default: false]
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
    ipv4: Option<bool>,

    /// Remember what you watch, and resume it, on this computer only [default: true]
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
    history: Option<bool>,

    /// Skip sponsor segments with SponsorBlock (--sponsorblock=false to turn off) [default: true]
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
    sponsorblock: Option<bool>,

    /// SponsorBlock categories to skip, comma-separated [default: sponsor,selfpromo,interaction]
    #[arg(long, value_name = "LIST", value_delimiter = ',', value_parser = sponsorblock::validate_category)]
    sponsorblock_categories: Option<Vec<String>>,
}

fn resolve(cli: Cli) -> Result<Settings, String> {
    let config_path = cli.config.unwrap_or_else(config::default_config_path);
    let file = config::load(&config_path)?;
    let quality = match cli.quality.or(file.quality) {
        Some(q) => config::validate_quality(&q).map_err(|e| format!("{}: {e}", config_path.display()))?,
        None => config::DEFAULT_QUALITY.to_string(),
    };
    let sponsorblock_categories = match cli.sponsorblock_categories.or(file.sponsorblock_categories) {
        Some(cats) => cats
            .iter()
            .map(|c| sponsorblock::validate_category(c))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{}: {e}", config_path.display()))?,
        None => sponsorblock::DEFAULT_CATEGORIES
            .iter()
            .map(|c| c.to_string())
            .collect(),
    };
    Ok(Settings {
        search_limit: cli
            .search_limit
            .or(file.search_limit)
            .unwrap_or(config::DEFAULT_SEARCH_LIMIT)
            .max(1),
        preload: cli
            .preload
            .map(usize::from)
            .or(file.preload)
            .unwrap_or(config::DEFAULT_PRELOAD)
            .min(links::KEPT),
        quality,
        downloads_path: cli
            .downloads_path
            .or(file.downloads_path)
            .unwrap_or_else(config::default_downloads_path),
        theme: cli
            .theme
            .or(file.theme)
            .unwrap_or_else(|| config::DEFAULT_THEME.to_string()),
        fullscreen: cli.fullscreen.or(file.fullscreen).unwrap_or(false),
        modern_controls: cli.modern_controls.or(file.modern_controls).unwrap_or(true),
        ipv4: cli.ipv4.or(file.ipv4).unwrap_or(false),
        history: cli.history.or(file.history).unwrap_or(true),
        sponsorblock: cli.sponsorblock.or(file.sponsorblock).unwrap_or(true),
        sponsorblock_categories,
        config_path,
    })
}

fn run() -> Result<(), String> {
    term::init_console();
    let mut settings = resolve(Cli::parse())?;
    term::require_tools(&["fzf"])?;
    if !theme::apply(&settings.theme) {
        settings.theme = theme::current().name.to_string();
    }
    term::guard_terminal();
    let history = history::History::beside(&settings.config_path);
    let result = app::App {
        settings,
        links: Default::default(),
        history,
    }
    .run()
    .map_err(|e| e.to_string());
    preview::cleanup();
    links::cleanup();
    result
}

fn main() {
    // fzf calls back into this binary to draw previews.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(preview::ARG) {
        std::process::exit(preview::run(&args[2..]));
    }
    // mpv asks it for a video's links.
    if links::asked() {
        std::process::exit(links::answer(&args[1..]));
    }
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
