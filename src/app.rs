//! The screens: main menu, search (YouTube, Twitch), downloads and settings.

use crate::config::{self, Settings, expand_path};
use crate::error::{AppError, Result};
use crate::fzf::{self, FzfOpts, clean_field, start_at};
use crate::media::{Source, Video};
use crate::preview::{self, Kind};
use crate::term::{self, notify, show_error};
use crate::theme::{self, style};
use std::fmt::Write;
use std::path::Path;

const MEDIA_EXTS: &[&str] = &["mp4", "mkv", "webm", "avi", "m4a", "mp3", "opus"];

pub struct App {
    pub settings: Settings,
}

impl App {
    /// Shows the main menu and dispatches to the chosen screen until the user
    /// quits. A screen returning Ok or Back goes back to the menu, Quit leaves
    /// the program, and any other error is shown without ending the session.
    pub fn run(&mut self) -> Result<()> {
        let menu = [
            "Search YouTube",
            "Search Twitch",
            "Search Downloads",
            "Settings",
            "Quit",
        ];
        loop {
            let choice = match fzf::pick("Select mode", &menu, "") {
                Ok(c) => c,
                Err(AppError::Back | AppError::Quit) => return Ok(()),
                Err(e) => return Err(e),
            };
            let result = match choice.as_str() {
                "Search YouTube" => self.search_screen(Source::YouTube),
                "Search Twitch" => self.search_screen(Source::Twitch),
                "Search Downloads" => self.downloads_screen(),
                "Settings" => self.settings_screen(),
                _ => return Ok(()),
            };
            match result {
                Ok(()) | Err(AppError::Back) => {}
                Err(AppError::Quit) => return Ok(()),
                Err(e) => show_error(&e),
            }
        }
    }

    fn search_screen(&mut self, source: Source) -> Result<()> {
        let mut query = String::new();
        let mut videos: Vec<Video> = Vec::new();
        let mut cursor = 0;

        loop {
            if videos.is_empty() {
                let q = fzf::prompt_query(&format!("Search {}", source.name()), &query)?;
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
                "--layout=reverse".into(),
                "--no-info".into(),
                "--prompt=> ".into(),
                format!("--preview={}", preview::command(Kind::Search)),
                "--preview-window=left,50%,wrap,border-right".into(),
                format!("--query={filter}"),
            ];
            args.extend(fzf::resize_bind());
            if cursor > 0 && cursor < videos.len() {
                args.push(start_at(cursor));
            }
            let rows = video_rows(videos);
            let res = fzf::run(FzfOpts {
                env: vec![preview::rows_file(&rows)?],
                input: rows,
                args,
                expect: vec!["tab"],
                print_query: true,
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
        let actions: &[&str] = if v.live {
            &["Watch", "Listen"]
        } else {
            &["Watch", "Download", "Listen"]
        };
        match fzf::pick("Action", actions, "")?.as_str() {
            "Download" => {
                let q = fzf::pick(
                    "Quality",
                    &["1080p", "720p", "480p", "360p", "Audio"],
                    &self.settings.quality,
                )?;
                self.download(v, &q)
            }
            "Listen" => self.listen(v),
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
            let res = fzf::run(FzfOpts {
                env: vec![
                    preview::rows_file(&rows)?,
                    (preview::DIR_ENV.into(), dir.to_string_lossy().into_owned()),
                ],
                input: rows,
                args: [
                    "--delimiter=\t".to_string(),
                    "--with-nth=2".into(),
                    "--layout=reverse".into(),
                    "--no-info".into(),
                    "--prompt=> ".into(),
                    format!("--preview={}", preview::command(Kind::Download)),
                    "--preview-window=left,50%,wrap,border-right".into(),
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

    /// Theme and SponsorBlock. Changes are saved to the config file.
    fn settings_screen(&mut self) -> Result<()> {
        let mut current = String::new();
        loop {
            let sb = if self.settings.sponsorblock { "on" } else { "off" };
            let theme_item = format!("Theme: {}", theme::current().name);
            let sb_item = format!("SponsorBlock: {sb}");
            let q_item = format!("Quality: {}", self.settings.quality);
            let items = [theme_item.as_str(), q_item.as_str(), sb_item.as_str()];
            let choice = fzf::pick("Settings", &items, &current)?;
            if choice.starts_with("Quality") {
                let choices = quality_choices(&self.settings.quality);
                let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
                let q = match fzf::pick("Quality", &choices, &self.settings.quality) {
                    Err(AppError::Back) => continue, // Esc: back to Settings
                    other => other?,
                };
                self.settings.quality = config::validate_quality(&q)?;
                current = format!("Quality: {}", self.settings.quality);
            } else if choice.starts_with("Theme") {
                let name = match fzf::pick("Theme", &theme::names(), theme::current().name) {
                    Err(AppError::Back) => continue, // Esc: back to Settings
                    other => other?,
                };
                if !theme::apply(&name) {
                    return Err(format!("unknown theme {name:?}").into());
                }
                self.settings.theme = name;
                current = format!("Theme: {}", theme::current().name);
            } else {
                self.settings.sponsorblock = !self.settings.sponsorblock;
                let sb = if self.settings.sponsorblock { "on" } else { "off" };
                current = format!("SponsorBlock: {sb}");
            }
            config::save(&self.settings).map_err(|e| format!("setting applied but not saved: {e}"))?;
        }
    }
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

/// Renders videos as tab-separated fzf rows:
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
