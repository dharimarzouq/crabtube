//! The screens: main menu, search (YouTube, Twitch), downloads and settings.

use crate::config::{self, Settings, expand_path};
use crate::error::{AppError, Result};
use crate::fzf::{self, FzfOpts, Item, Menu, clean_field, start_at};
use crate::history::{self, History};
use crate::links::Pool;
use crate::media::{Source, Video, agent, cache_thumbnails};
use crate::preview::{self, Kind};
use crate::term::{self, notify, show_error};
use crate::theme::{self, style};
use crate::ui::{self, pad};
use std::fmt::Write;
use std::path::Path;

/// How many of the latest videos to have thumbnails for.
const HISTORY_THUMBS: usize = 60;
const MEDIA_EXTS: &[&str] = &["mp4", "mkv", "webm", "avi", "m4a", "mp3", "opus"];

pub struct App {
    pub settings: Settings,
    pub links: Pool,
    pub history: History,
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
            let summary = format!("{} · {}", self.settings.quality, theme::current().name);
            let watched = match self.history.len() {
                0 => "nothing yet".to_string(),
                1 => "1 video".to_string(),
                n => format!("{n} videos"),
            };
            let mut menu = vec![
                Item::detailed("youtube", "YouTube", "search videos", ""),
                Item::detailed("twitch", "Twitch", "search live streams", ""),
                Item::detailed("downloads", "Downloads", "saved for offline", &downloads),
                Item::detailed("settings", "Settings", "quality, theme, SponsorBlock", &summary),
                Item::detailed("quit", "Quit", "", ""),
            ];
            if self.settings.history {
                let about = "pick up where you left off";
                menu.insert(2, Item::detailed("history", "History", about, &watched));
            }
            let shown = Menu {
                banner: ui::logo(fzf::CARD_TEXT.min(term::size().0.saturating_sub(6))),
                back: "quit",
                items: &menu,
                current: &current,
                ..Default::default()
            }
            .show();
            current = match shown {
                Ok(c) => c,
                Err(AppError::Back | AppError::Quit) => return Ok(()),
                Err(e) => return Err(e),
            };
            let result = match current.as_str() {
                "youtube" => self.search_screen(Source::YouTube),
                "twitch" => self.search_screen(Source::Twitch),
                "history" => self.history_screen(),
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
                        // The likely pick: have it ready to play.
                        self.links.clear();
                        for v in videos.iter().filter(|v| !v.live).take(self.settings.preload) {
                            self.fetch_links(v);
                        }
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

            match self.video_actions(&videos, idx, vec![source.name().into(), clean_field(&query)]) {
                Ok(()) | Err(AppError::Back) => {}
                Err(AppError::Quit) => return Err(AppError::Quit),
                Err(e) => {
                    self.links.failed(&e.to_string());
                    show_error(&e);
                }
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
            let view = ListView::new(term::size());
            let columns = view.video_columns();
            let mut args = list_args(Kind::Search, &view);
            args.push(format!("--query={filter}"));
            if cursor > 0 && cursor < videos.len() {
                args.push(start_at(cursor));
            }
            let res = fzf::run(FzfOpts {
                crumbs: vec![source.name().into(), clean_field(query)],
                captions: columns.captions("views"),
                hints: vec![("enter", "select"), ("tab", "load more"), ("esc", "new search")],
                env: preview::rows_file(&self.video_rows(videos))?,
                input: self.list_rows(videos, &columns),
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

    /// Asks what to do with videos[idx] and does it.
    fn video_actions(&self, videos: &[Video], idx: usize, crumbs: Vec<String>) -> Result<()> {
        let v = &videos[idx];
        // Get a head start while the menu is up.
        let links = self.fetch_links(v);
        std::thread::spawn(crate::player::has_track_menus);
        let quality = self.settings.quality.as_str();
        let resume = self
            .seen(v)
            .and_then(|e| Some((e.resume()?, history::clock(e.position))));
        let mut actions = match &resume {
            Some((_, at)) => vec![
                Item::detailed("resume", "Resume", &format!("from {at}"), quality),
                Item::detailed("watch", "Start over", "from the beginning", ""),
            ],
            None => vec![Item::detailed("watch", "Watch", "opens in mpv", quality)],
        };
        if !v.live {
            actions.push(Item::detailed(
                "download",
                "Download",
                "keep it for offline",
                "pick quality",
            ));
        }
        actions.push(Item::detailed("listen", "Listen", "audio only, stays here", ""));

        let mut menu = Menu {
            crumbs,
            back: "back",
            items: &actions,
            ..Default::default()
        };
        // Prompt, blank, list, padding, border, and a row to spare above.
        let free = term::size()
            .1
            .saturating_sub(actions.len() + 5 + preview::POSTER_TEXT_ROWS);
        let art = free.min(fzf::CARD_TEXT * 9 / 32);
        if art >= 5 {
            menu.preview = Some((
                preview::poster_command(idx),
                art + preview::POSTER_TEXT_ROWS,
                preview::rows_file(&self.video_rows(videos))?,
            ));
        } else {
            menu.banner = style::bold(&pad(&clean_field(&v.title), fzf::CARD_TEXT));
        }
        match menu.show()?.as_str() {
            "download" => {
                drop(links); // yt-dlp fetches its own
                let q = fzf::pick(
                    vec!["Download".into(), "quality".into()],
                    &["1080p", "720p", "480p", "360p", "Audio"],
                    &self.settings.quality,
                )?;
                self.download(v, &q)
            }
            "listen" => self.listen(videos, idx, links),
            "resume" => self.watch(v, links, resume.map(|(start, _)| start)),
            _ => self.watch(v, links, None),
        }
    }

    fn video_rows(&self, videos: &[Video]) -> String {
        video_rows(videos, |v| self.seen(v))
    }

    fn list_rows(&self, videos: &[Video], columns: &Columns) -> String {
        list_rows(videos, columns, |v| self.seen(v))
    }

    /// v's place in the history, if it is kept.
    fn seen(&self, v: &Video) -> Option<history::Entry> {
        self.settings.history.then(|| self.history.get(v)).flatten()
    }

    /// The videos watched, latest first.
    fn history_screen(&mut self) -> Result<()> {
        let mut cursor = 0;
        loop {
            let entries = self.history.all();
            if entries.is_empty() {
                notify(&style::muted("Nothing watched yet."));
                return Ok(());
            }
            let mut videos: Vec<Video> = entries.iter().map(history::Entry::video).collect();
            // The ones on screen first; older ones are fetched when they get there.
            let shown = videos.len().min(HISTORY_THUMBS);
            cache_thumbnails(&agent(), &mut videos[..shown], &|_| {});
            let view = ListView::new(term::size());
            let columns = view.video_columns();
            // The list says when it was watched where results have their views.
            let listed: Vec<Video> = videos
                .iter()
                .zip(&entries)
                .map(|(v, e)| Video {
                    views: e.ago(),
                    ..v.clone()
                })
                .collect();
            let mut args = list_args(Kind::Search, &view);
            if cursor > 0 {
                args.push(start_at(cursor.min(videos.len() - 1)));
            }
            let res = fzf::run(FzfOpts {
                crumbs: vec!["History".into()],
                captions: columns.captions("ago"),
                hints: vec![("enter", "select"), ("ctrl-x", "remove"), ("esc", "back")],
                env: preview::rows_file(&self.video_rows(&videos))?,
                input: self.list_rows(&listed, &columns),
                args,
                expect: vec!["ctrl-x"],
                ..Default::default()
            })?;
            let Some(i) = res.items.first().and_then(|row| row_index(row, videos.len())) else {
                continue;
            };
            if res.key == "ctrl-x" {
                self.history.remove(&videos[i].id)?;
                cursor = i;
                continue;
            }
            cursor = 0; // it moves to the top once watched
            match self.video_actions(&videos, i, vec!["History".into()]) {
                Ok(()) => {}
                Err(AppError::Back) => cursor = i,
                Err(AppError::Quit) => return Err(AppError::Quit),
                Err(e) => {
                    self.links.failed(&e.to_string());
                    show_error(&e);
                }
            }
        }
    }

    /// Turns the history on or off, or empties it.
    fn history_settings(&mut self, crumbs: Vec<String>) -> Result<()> {
        let on = self.settings.history;
        let count = format!("{} remembered", self.history.len());
        let items = [
            Item::choice("On", "remember videos on this computer", on),
            Item::choice("Off", "remember nothing new", !on),
            Item::new(
                "Clear",
                format!("   {}  {}", style::text(&pad("Clear", 18)), style::muted(&count)),
            ),
        ];
        let picked = Menu {
            crumbs: crumbs.clone(),
            back: "back",
            items: &items,
            current: if on { "On" } else { "Off" },
            ..Default::default()
        }
        .show()?;
        match picked.as_str() {
            "Clear" => {
                let sure = [
                    Item::new("no", style::text("Keep it")),
                    Item::new("yes", style::danger("Clear it for good")),
                ];
                let answer = Menu {
                    crumbs: crumbs.into_iter().chain(["clear".into()]).collect(),
                    back: "back",
                    items: &sure,
                    ..Default::default()
                }
                .show()?;
                if answer == "yes" {
                    self.history.clear()?;
                }
            }
            p => self.settings.history = p == "On",
        }
        Ok(())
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
            let view = ListView::new(term::size());
            let name_width = view.text.saturating_sub(4 + 9 + 4).max(10);
            let list = files
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let name = preview::display_name(f);
                    let kind = pad(&preview::file_type(f), 4);
                    let size = format!("{:>9}", preview::file_size(&dir.join(f)));
                    format!(
                        "{i}\t{}  {}  {}{}\n",
                        style::text(&pad(&name, name_width)),
                        style::bar(&kind),
                        style::muted(&size),
                        overflow(&name, name_width)
                    )
                })
                .collect();
            let mut env = preview::rows_file(&rows)?;
            env.push((preview::DIR_ENV.into(), dir.to_string_lossy().into_owned()));
            let res = fzf::run(FzfOpts {
                crumbs: vec!["Downloads".into()],
                captions: captions(
                    &format!("{}  type       size", pad("title", name_width)),
                    view.text,
                ),
                hints: vec![("enter", "play"), ("esc", "back")],
                env,
                input: list,
                args: list_args(Kind::Download, &view),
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
            let on = |b: bool| if b { "on" } else { "off" };
            let sb = on(self.settings.sponsorblock);
            let fullscreen = on(self.settings.fullscreen);
            let controls = if self.settings.modern_controls {
                "modern"
            } else {
                "mpv"
            };
            let crumbs = |page: &str| vec!["Settings".to_string(), page.to_string()];
            let items = [
                Item::detailed("theme", "Theme", "colours everywhere", theme::current().name),
                Item::detailed("quality", "Quality", "for watching", &self.settings.quality),
                Item::detailed("fullscreen", "Fullscreen", "open videos fullscreen", fullscreen),
                Item::detailed("controls", "Controls", "buttons in the video player", controls),
                Item::detailed(
                    "history",
                    "History",
                    "what you watched",
                    on(self.settings.history),
                ),
                Item::detailed(
                    "ipv4",
                    "IPv4 only",
                    "if YouTube takes you for a bot",
                    on(self.settings.ipv4),
                ),
                Item::detailed("sponsorblock", "SponsorBlock", "skip sponsored parts", sb),
            ];
            current = Menu {
                crumbs: vec!["Settings".into()],
                back: "back",
                items: &items,
                current: &current,
                ..Default::default()
            }
            .show()?;
            match current.as_str() {
                "quality" => {
                    let choices = quality_choices(&self.settings.quality);
                    let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
                    let q = match fzf::pick(crumbs("quality"), &choices, &self.settings.quality) {
                        Err(AppError::Back) => continue, // Esc: back to Settings
                        other => other?,
                    };
                    self.settings.quality = config::validate_quality(&q)?;
                }
                "theme" => {
                    let now = theme::current().name;
                    let items: Vec<Item> = theme::THEMES
                        .iter()
                        .map(|t| Item::choice(t.name, &t.swatch(), t.name == now))
                        .collect();
                    let name = match (Menu {
                        crumbs: crumbs("theme"),
                        back: "back",
                        items: &items,
                        current: now,
                        ..Default::default()
                    })
                    .show()
                    {
                        Err(AppError::Back) => continue, // Esc: back to Settings
                        other => other?,
                    };
                    if !theme::apply(&name) {
                        return Err(format!("unknown theme {name:?}").into());
                    }
                    self.settings.theme = name;
                }
                "fullscreen" => self.settings.fullscreen = !self.settings.fullscreen,
                "controls" => self.settings.modern_controls = !self.settings.modern_controls,
                "history" => match self.history_settings(crumbs("history")) {
                    Ok(()) => {}
                    Err(AppError::Back) => continue, // Esc: back to Settings
                    Err(e) => return Err(e),
                },
                "ipv4" => {
                    self.settings.ipv4 = !self.settings.ipv4;
                    self.links.reset();
                }
                _ => self.settings.sponsorblock = !self.settings.sponsorblock,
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

/// What every list with a preview asks of fzf.
fn list_args(kind: Kind, view: &ListView) -> Vec<String> {
    let mut args = vec![
        "--delimiter=\t".to_string(),
        "--with-nth=2".into(),
        "--info=inline-right".into(),
        "--no-hscroll".into(),
        "--ellipsis=".into(),
        format!("--preview={}", preview::command(kind, view.indent)),
        view.preview_window.clone(),
    ];
    args.extend(fzf::resize_bind());
    args
}

/// How a list and its preview share the terminal.
struct ListView {
    /// Columns for a row's text.
    text: usize,
    preview_window: String,
    /// Columns between the list and a preview beside it.
    indent: usize,
}

impl ListView {
    /// The preview goes beside the list, or above it in a narrow terminal.
    fn new((cols, _): (usize, usize)) -> Self {
        // Less the margins, then the pointer, marker and a column fzf keeps free.
        let inner = cols.saturating_sub(4);
        if cols < 100 {
            return ListView {
                text: inner.saturating_sub(3),
                preview_window: "--preview-window=up,50%,border-none".into(),
                indent: 2,
            };
        }
        let preview = cols * 37 / 100;
        // Older versions add 4 columns to a borderless preview.
        let asked = if fzf::at_least(0, 57) {
            preview
        } else {
            preview - 4
        };
        ListView {
            text: inner.saturating_sub(preview + 3),
            preview_window: format!("--preview-window=right,{asked},border-none"),
            indent: 3,
        }
    }

    fn video_columns(&self) -> Columns {
        // Length and its gap always show; views and channel only with room.
        let title = self.text.saturating_sub(8 + 2);
        let views = if title >= 45 { 5 } else { 0 };
        let channel = if title >= 55 { 16 } else { 0 };
        let gaps = [views, channel].iter().filter(|&&w| w > 0).count() * 2;
        Columns {
            title: title.saturating_sub(views + channel + gaps).max(10),
            channel,
            views,
            total: self.text,
        }
    }
}

/// Column widths of the results list; 0 leaves a column out.
struct Columns {
    title: usize,
    channel: usize,
    views: usize,
    total: usize,
}

impl Columns {
    fn captions(&self, views: &str) -> String {
        let mut row = format!("{:>8}  {}", "length", pad("title", self.title));
        if self.channel > 0 {
            let _ = write!(row, "  {}", pad("channel", self.channel));
        }
        if self.views > 0 {
            let _ = write!(row, "  {:>w$}", views, w = self.views);
        }
        captions(&row, self.total)
    }
}

/// Column captions over a rule.
fn captions(row: &str, width: usize) -> String {
    format!("{}\n{}", style::muted(row), style::border(&"─".repeat(width)))
}

/// The full text again, far off the right edge, when a column cut it short:
/// it can't be seen, but typing still finds it.
fn overflow(s: &str, width: usize) -> String {
    if pad(s, width).starts_with(s) {
        String::new()
    } else {
        format!("{}{s}", " ".repeat(300))
    }
}

/// The rows fzf lists: the index, then aligned columns. Videos in the history
/// are marked.
fn list_rows(videos: &[Video], c: &Columns, seen: impl Fn(&Video) -> Option<history::Entry>) -> String {
    let mut b = String::new();
    for (i, v) in videos.iter().enumerate() {
        let title = clean_field(if v.title.is_empty() { &v.url } else { &v.title });
        let author = clean_field(&v.author);
        let time = if v.live {
            style::danger("  ● LIVE")
        } else {
            let length = clean_field(&v.duration);
            let mark = match seen(v) {
                Some(e) if e.resume().is_some() => style::warning("•"),
                Some(e) if e.finished => style::accent("✓"),
                _ => " ".into(),
            };
            if length.len() > 7 {
                style::muted(&length)
            } else {
                format!("{mark}{}", style::muted(&format!("{length:>7}")))
            }
        };
        let _ = write!(b, "{i}\t{time}  {}", style::text(&pad(&title, c.title)));
        if c.channel > 0 {
            let _ = write!(b, "  {}", style::muted(&pad(&author, c.channel)));
        }
        if c.views > 0 {
            let _ = write!(b, "  {}", style::muted(&format!("{:>5}", short_count(&v.views))));
        }
        let _ = writeln!(b, "{}{}", overflow(&title, c.title), overflow(&author, c.channel));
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
/// 1 idx, 2 title, 3 thumbnail, 4 duration, 5 channel, 6 views, 7 published,
/// 8 how much was watched.
fn video_rows(videos: &[Video], seen: impl Fn(&Video) -> Option<history::Entry>) -> String {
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
            "{i}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            clean_field(title),
            clean_field(&thumb),
            clean_field(&v.duration),
            clean_field(&v.author),
            clean_field(&v.views),
            clean_field(&v.published),
            seen(v).map(|e| e.state()).unwrap_or_default()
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
    fn list_fits_its_columns() {
        let v = [Video {
            title: "A title that is much too long to fit in any of these lists, by far".into(),
            author: "Channel".into(),
            views: "1,500 views".into(),
            ..Default::default()
        }];
        for (cols, channel, views) in [
            (200, true, true),
            (120, true, true),
            (70, false, true),
            (40, false, false),
        ] {
            let view = ListView::new((cols, 40));
            let c = view.video_columns();
            assert_eq!((c.channel > 0, c.views > 0), (channel, views), "{cols}");
            let used = 8
                + 2
                + c.title
                + [c.channel, c.views]
                    .iter()
                    .filter(|w| **w > 0)
                    .map(|w| w + 2)
                    .sum::<usize>();
            assert!(used <= view.text, "{cols}: {used} > {}", view.text);
            let row = list_rows(&v, &c, |_| None);
            assert_eq!(row_index(&row, 1), Some(0));
            for (position, mark) in [(300.0, "•"), (600.0, "✓")] {
                let marked = list_rows(&v, &c, |_| {
                    Some(history::Entry {
                        position,
                        length: 600.0,
                        finished: position == 600.0,
                        ..Default::default()
                    })
                });
                // It takes a blank's place, so nothing moves.
                assert!(marked.contains(mark));
                assert_eq!(
                    marked.chars().filter(|c| *c == ' ').count() + 1,
                    row.chars().filter(|c| *c == ' ').count()
                );
            }
            assert!(row.contains("by far"), "the whole title stays searchable");
        }
    }

    #[test]
    fn rows_round_trip_index() {
        let v = vec![Video {
            title: "a\tb".into(),
            url: "u".into(),
            ..Default::default()
        }];
        let rows = video_rows(&v, |_| None);
        assert_eq!(rows, "0\ta b\t\t\t\t\t\t\n");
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
