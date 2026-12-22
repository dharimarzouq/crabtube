//! The screens: main menu, search (YouTube, Twitch), downloads and settings.

use crate::config::{self, Settings, expand_path};
use crate::error::{AppError, Result};
use crate::fzf::{self, FzfOpts, Item, choice, clean_field, pad, start_at};
use crate::media::{Source, Video};
use crate::preview::{self, Kind};
use crate::term::{self, notify, show_error};
use crate::theme::{self, style};
use std::fmt::Write;
use std::path::Path;

const MEDIA_EXTS: &[&str] = &["mp4", "mkv", "webm", "avi", "m4a", "mp3", "opus"];

/// Previews sit beside the list, or above it when the terminal is narrow.
const PREVIEW_WINDOW: &str = "--preview-window=left,45%,wrap,border-right,<34(up,50%,wrap,border-bottom)";

pub struct App {
    pub settings: Settings,
}

impl App {
    /// Shows the main menu and dispatches to the chosen screen until the user
    /// quits. A screen returning Ok or Back goes back to the menu, Quit leaves
    /// the program, and any other error is shown without ending the session.
    pub fn run(&mut self) -> Result<()> {
        let mut current = String::new();
        loop {
            let downloads = match downloaded_files(&expand_path(&self.settings.downloads_path)).len() {
                0 => "nothing saved yet".to_string(),
                1 => "1 file".to_string(),
                n => format!("{n} files"),
            };
            let menu = [
                Item::detailed("youtube", &style::danger("▸"), "YouTube", "search videos"),
                Item::detailed("twitch", &style::secondary("●"), "Twitch", "search live streams"),
                Item::detailed("downloads", &style::success("↓"), "Downloads", &downloads),
                Item::detailed("settings", &style::warning("≡"), "Settings", &self.summary()),
                Item::detailed("quit", &style::muted("×"), "Quit", ""),
            ];
            current = match fzf::menu("", logo(), "quit", &menu, &current) {
                Ok(c) => c,
                Err(AppError::Back | AppError::Quit) => return Ok(()),
                Err(e) => return Err(e),
            };
            let result = match current.as_str() {
                "youtube" => self.search_screen(Source::YouTube),
                "twitch" => self.search_screen(Source::Twitch),
                "downloads" => self.downloads_screen(),
                "settings" => self.settings_screen(),
                _ => return Ok(()),
            };
            match result {
                Ok(()) | Err(AppError::Back) => {}
                Err(AppError::Quit) => return Ok(()),
                Err(e) => show_error(&e),
            }
        }
    }

    /// The settings in a few words, for the main menu.
    fn summary(&self) -> String {
        format!("{} · {}", self.settings.quality, theme::current().name)
    }

    fn search_screen(&mut self, source: Source) -> Result<()> {
        let mut query = String::new();
        let mut videos: Vec<Video> = Vec::new();
        let mut cursor = 0;

        loop {
            if videos.is_empty() {
                let q = fzf::prompt_query(source.name(), &query)?;
                if q.is_empty() {
                    continue;
                }
                query = q;
                match search_videos(source, &query, self.settings.search_limit) {
                    Ok(found) if !found.is_empty() => {
                        videos = found;
                        cursor = 0;
                    }
                    Ok(_) => {
                        show_error(&"no results found".into());
                        continue;
                    }
                    Err(e) => {
                        show_error(&e);
                        continue;
                    }
                }
            }

            let idx = match self.pick_video(source, &query, &mut videos, cursor) {
                Ok(i) => i,
                Err(AppError::Back) => {
                    videos.clear(); // back to the query prompt, prefilled
                    continue;
                }
                Err(e) => return Err(e),
            };
            cursor = idx;

            match self.video_actions(&videos[idx]) {
                Ok(()) | Err(AppError::Back) => {}
                Err(AppError::Quit) => return Err(AppError::Quit),
                Err(e) => show_error(&e),
            }
        }
    }

    /// Lists videos with a thumbnail preview. Tab loads more results, which
    /// extends `videos` in place. Returns the chosen index.
    fn pick_video(
        &self,
        source: Source,
        query: &str,
        videos: &mut Vec<Video>,
        mut cursor: usize,
    ) -> Result<usize> {
        let mut filter = String::new();
        loop {
            let mut args = vec![
                "--delimiter=\t".to_string(),
                "--with-nth=2".into(),
                "--info=inline-right".into(),
                "--prompt=Filter ❯ ".into(),
                format!("--preview={}", preview::command(Kind::Search)),
                PREVIEW_WINDOW.into(),
                format!("--query={filter}"),
            ];
            args.extend(fzf::resize_bind());
            if cursor > 0 && cursor < videos.len() {
                args.push(start_at(cursor));
            }
            // The list pane, less the frame, padding and pointer.
            let width = (term::size().0 * 55 / 100).saturating_sub(8);
            let res = fzf::run(FzfOpts {
                title: format!("{} › {}", source.name(), clean_field(query)),
                hints: vec![("enter", "select"), ("tab", "load more"), ("esc", "new search")],
                env: preview::rows_file(&video_rows(videos))?,
                input: list_rows(videos, width),
                args,
                expect: vec!["tab"],
                print_query: true,
                ..Default::default()
            })?;
            filter = res.query;

            let picked = match res.items.first() {
                Some(row) => match row_index(row, videos.len()) {
                    Some(i) => i,
                    None => continue,
                },
                None if res.key == "tab" => cursor,
                None => continue, // Enter with nothing matching
            };
            if res.key != "tab" {
                return Ok(picked);
            }

            match search_videos(source, query, videos.len() + self.settings.search_limit) {
                Err(e) => notify(&style::danger(&format!("Could not load more: {e}"))),
                Ok(more) if more.len() <= videos.len() => notify(&style::muted("No more results.")),
                Ok(more) => {
                    *videos = more;
                    cursor = picked;
                }
            }
        }
    }

    /// Asks what to do with v and does it.
    fn video_actions(&self, v: &Video) -> Result<()> {
        let mut actions = vec![Item::detailed(
            "watch",
            &style::accent("▸"),
            "Watch",
            &format!("in mpv, {}", self.settings.quality),
        )];
        if !v.live {
            actions.push(Item::detailed(
                "download",
                &style::success("↓"),
                "Download",
                "pick a quality",
            ));
        }
        actions.push(Item::detailed(
            "listen",
            &style::secondary("♪"),
            "Listen",
            "audio only, in the terminal",
        ));
        let header = format!(
            "{}\n{}",
            style::bold(&clean_field(&v.title)),
            style::muted(&clean_field(&v.author))
        );
        match fzf::menu(v.source.name(), header, "back", &actions, "")?.as_str() {
            "download" => {
                let q = fzf::pick(
                    "Download quality",
                    &["1080p", "720p", "480p", "360p", "Audio"],
                    &self.settings.quality,
                )?;
                self.download(v, &q)
            }
            "listen" => self.listen(v),
            _ => self.watch(v),
        }
    }

    fn downloads_screen(&mut self) -> Result<()> {
        let dir = expand_path(&self.settings.downloads_path);
        loop {
            let files = downloaded_files(&dir);
            if files.is_empty() {
                notify(&style::muted("No downloaded videos found."));
                return Ok(());
            }
            let rows: String = files
                .iter()
                .enumerate()
                .map(|(i, f)| format!("{i}\t{f}\n"))
                .collect();
            let list = files
                .iter()
                .enumerate()
                .map(|(i, f)| format!("{i}\t{}\n", style::text(&preview::display_name(f))))
                .collect();
            let mut env = preview::rows_file(&rows)?;
            env.push((preview::DIR_ENV.into(), dir.to_string_lossy().into_owned()));
            let res = fzf::run(FzfOpts {
                title: "Downloads".into(),
                hints: vec![("enter", "play"), ("esc", "back")],
                env,
                input: list,
                args: [
                    "--delimiter=\t".to_string(),
                    "--with-nth=2".into(),
                    "--info=inline-right".into(),
                    "--prompt=Filter ❯ ".into(),
                    format!("--preview={}", preview::command(Kind::Download)),
                    PREVIEW_WINDOW.into(),
                ]
                .into_iter()
                .chain(fzf::resize_bind())
                .collect(),
                ..Default::default()
            })?;
            let Some(i) = res.items.first().and_then(|row| row_index(row, files.len())) else {
                continue;
            };
            match self.play_file(&dir.join(&files[i])) {
                Ok(()) => {}
                Err(AppError::Quit) => return Err(AppError::Quit),
                Err(e) => show_error(&e),
            }
        }
    }

    /// Theme, quality and SponsorBlock. Changes are saved to the config file.
    fn settings_screen(&mut self) -> Result<()> {
        let mut current = String::new();
        loop {
            let sb = if self.settings.sponsorblock { "on" } else { "off" };
            let items = [
                Item::detailed(
                    "theme",
                    &theme::current().swatch(),
                    "Theme",
                    theme::current().name,
                ),
                Item::detailed("quality", "         ", "Quality", &self.settings.quality),
                Item::detailed("sponsorblock", "         ", "SponsorBlock", sb),
            ];
            current = fzf::menu("Settings", String::new(), "back", &items, &current)?;
            match current.as_str() {
                "quality" => {
                    let choices = quality_choices(&self.settings.quality);
                    let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
                    let q = match fzf::pick("Settings › Quality", &choices, &self.settings.quality) {
                        Err(AppError::Back) => continue, // Esc: back to Settings
                        other => other?,
                    };
                    self.settings.quality = config::validate_quality(&q)?;
                }
                "theme" => {
                    let now = theme::current().name;
                    let items: Vec<Item> = theme::THEMES
                        .iter()
                        .map(|t| Item::new(t.name, choice(t.name, &t.swatch(), t.name == now)))
                        .collect();
                    let name = match fzf::menu("Settings › Theme", String::new(), "back", &items, now) {
                        Err(AppError::Back) => continue, // Esc: back to Settings
                        other => other?,
                    };
                    if !theme::apply(&name) {
                        return Err(format!("unknown theme {name:?}").into());
                    }
                    self.settings.theme = name;
                }
                _ => self.settings.sponsorblock = !self.settings.sponsorblock,
            }
            config::save(&self.settings).map_err(|e| format!("setting applied but not saved: {e}"))?;
        }
    }
}

/// The name in two rows of block letters.
fn logo() -> String {
    let row = |crab: &str, tube: &str| format!("{} {}", style::accent(crab), style::secondary(tube));
    [
        row("█▀▀ █▀█ ▄▀█ █▄▄", "▀█▀ █ █ █▄▄ █▀▀"),
        row("█▄▄ █▀▄ █▀█ █▄█", " █  █▄█ █▄█ ██▄"),
    ]
    .join("\n")
}

/// The qualities offered in Settings, plus a custom one set in the config
/// file or with -q (900p, say) so it can still be seen and kept.
fn quality_choices(current: &str) -> Vec<String> {
    let mut v: Vec<String> = ["2160p", "1440p", "1080p", "720p", "480p", "360p", "Audio"]
        .map(String::from)
        .to_vec();
    if !v.iter().any(|q| q == current) {
        v.insert(0, current.to_string());
    }
    v
}

/// Runs a search on its own full-screen progress view.
fn search_videos(source: Source, query: &str, limit: usize) -> Result<Vec<Video>> {
    let _screen = term::enter_screen();
    let _quiet = term::quiet_input();
    source.search(query, limit, &|cur, total| {
        term::print_progress("Searching", cur, total)
    })
}

/// The rows fzf lists: the index, then aligned columns. Details come first so
/// the title can run on: fzf cuts it to fit, yet still matches all of it.
/// Narrow lists drop the views, then the channel (the preview has both).
fn list_rows(videos: &[Video], width: usize) -> String {
    let mut b = String::new();
    for (i, v) in videos.iter().enumerate() {
        let title = if v.title.is_empty() { &v.url } else { &v.title };
        let time = format!("{:>8}", clean_field(&v.duration));
        let time = if v.live {
            style::danger(&time)
        } else {
            style::muted(&time)
        };
        let _ = write!(b, "{i}\t{time}  ");
        if width >= 80 {
            let _ = write!(b, "{}  ", style::muted(&format!("{:>5}", short_count(&v.views))));
        }
        if width >= 60 {
            let _ = write!(b, "{}  ", style::bar(&pad(&clean_field(&v.author), 16)));
        }
        let _ = writeln!(b, "{}", style::text(&clean_field(title)));
    }
    b
}

/// "1,234,567 views" -> "1.2M".
fn short_count(views: &str) -> String {
    let first = views.split_whitespace().next().unwrap_or_default();
    let Ok(n) = first.replace(',', "").parse::<u64>() else {
        // Already short ("1.2M"), or words ("No views").
        return if first.starts_with(|c: char| c.is_ascii_digit()) {
            first.to_string()
        } else {
            String::new()
        };
    };
    let (div, unit) = match n {
        0..1_000 => return n.to_string(),
        1_000..1_000_000 => (1_000, "K"),
        1_000_000..1_000_000_000 => (1_000_000, "M"),
        _ => (1_000_000_000, "B"),
    };
    let (whole, tenth) = (n / div, n % div * 10 / div);
    if whole < 10 && tenth > 0 {
        format!("{whole}.{tenth}{unit}")
    } else {
        format!("{whole}{unit}")
    }
}

/// Renders videos as the tab-separated rows the preview reads:
/// 1 idx, 2 title, 3 thumbnail, 4 duration, 5 channel, 6 views, 7 published.
fn video_rows(videos: &[Video]) -> String {
    let mut b = String::new();
    for (i, v) in videos.iter().enumerate() {
        let title = if v.title.is_empty() { &v.url } else { &v.title };
        let thumb = v
            .thumbnail_path
            .as_ref()
            .map(|p| p.to_string_lossy())
            .unwrap_or_default();
        let _ = writeln!(
            b,
            "{i}\t{}\t{}\t{}\t{}\t{}\t{}",
            clean_field(title),
            clean_field(&thumb),
            clean_field(&v.duration),
            clean_field(&v.author),
            clean_field(&v.views),
            clean_field(&v.published)
        );
    }
    b
}

/// Parses the leading index column of a selected row.
fn row_index(row: &str, n: usize) -> Option<usize> {
    let field = row.split('\t').next()?;
    field.parse().ok().filter(|&i| i < n)
}

/// Lists playable files in dir, sorted by name.
fn downloaded_files(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| {
            Path::new(name)
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| MEDIA_EXTS.contains(&x.to_ascii_lowercase().as_str()))
        })
        .collect();
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_choices_keep_a_custom_value() {
        assert_eq!(quality_choices("720p").len(), 7);
        assert_eq!(quality_choices("900p")[0], "900p");
        assert!(quality_choices("Audio").iter().filter(|q| *q == "Audio").count() == 1);
    }

    #[test]
    fn shortens_counts() {
        for (long, short) in [
            ("1,234,567 views", "1.2M"),
            ("999 views", "999"),
            ("45,300 viewers", "45K"),
            ("2,000 views", "2K"),
            ("3,100,000,000 views", "3.1B"),
            ("1.2M views", "1.2M"),
            ("No views", ""),
            ("", ""),
        ] {
            assert_eq!(short_count(long), short, "{long}");
        }
    }

    #[test]
    fn list_drops_columns_when_narrow() {
        let v = [Video {
            title: "Title".into(),
            author: "Channel".into(),
            views: "1,500 views".into(),
            ..Default::default()
        }];
        let has = |w: usize, s: &str| list_rows(&v, w).contains(s);
        assert!(has(100, "1.5K") && has(100, "Channel"));
        assert!(!has(70, "1.5K") && has(70, "Channel"));
        assert!(!has(40, "Channel") && has(40, "Title"));
        assert_eq!(row_index(&list_rows(&v, 100), 1), Some(0));
    }

    #[test]
    fn rows_round_trip_index() {
        let v = vec![Video {
            title: "a\tb".into(),
            url: "u".into(),
            ..Default::default()
        }];
        let rows = video_rows(&v);
        assert_eq!(rows, "0\ta b\t\t\t\t\t\n");
        assert_eq!(row_index(rows.trim_end(), 1), Some(0));
        assert_eq!(row_index(rows.trim_end(), 0), None);
        assert_eq!(row_index("x\ty", 5), None);
    }

    #[test]
    fn lists_only_media() {
        let dir = std::env::temp_dir().join(format!("crabtube-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["b.MP4", "a.mkv", "a.jpg", "a.info.json"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        assert_eq!(downloaded_files(&dir), vec!["a.mkv", "b.MP4"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
