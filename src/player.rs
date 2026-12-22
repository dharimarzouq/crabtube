//! Playback through mpv and downloads through yt-dlp.

use crate::app::App;
use crate::audioui::{self, AudioUi, EXIT_NEXT, EXIT_STOP, Track};
use crate::config::{expand_path, validate_quality};
use crate::error::Result;
use crate::fzf::clean_field;
use crate::links::{Choice, Ready, Shared};
use crate::media::{Source, Video};
use crate::relay;
use crate::sponsorblock;
use crate::term::{self, require_tools};
use crate::theme::style;
use crate::{controls, preview, ui};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Maps a quality such as "720p" (or "Audio") to a yt-dlp/mpv format selector.
pub fn quality_format(q: &str) -> String {
    if q == "Audio" {
        return "bestaudio".into();
    }
    if validate_quality(q).is_ok() {
        let h = q.trim_end_matches('p');
        return format!("bestvideo[height<={h}]+bestaudio/best[height<={h}]");
    }
    "best".into()
}

/// Has mpv tell yt-dlp to use IPv4.
const FORCE_IPV4: &str = "--ytdl-raw-options-append=force-ipv4";

/// What Listen plays from YouTube.
const LISTEN_FORMAT: &str = "bestaudio[ext=m4a]/bestaudio";

/// Converts a video title into a filesystem-safe filename.
pub fn sanitize_filename(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The mpv to run. On Windows mpv.exe is a GUI program that ignores the
/// terminal's keys; mpv.com, installed beside it, is the wrapper that connects
/// it to the terminal. A bare "mpv" would start mpv.exe.
fn mpv_program() -> &'static str {
    if cfg!(windows) && term::on_path("mpv.com") {
        "mpv.com"
    } else {
        "mpv"
    }
}

/// How audio playback ended.
#[derive(PartialEq)]
enum Ended {
    Finished,
    Next,
    Stopped,
}

/// Shows a playback screen and runs mpv, which opens its own window, until it
/// is closed. mpv's own keys (q, space, arrows) work in the terminal too.
fn play_video(track: &Track, args: Vec<String>, links: Option<Shared>) -> Result<()> {
    require_tools(&["mpv"])?;
    let _screen = term::enter_screen();
    let (cols, rows) = term::size();
    let width = cols.saturating_sub(4).min(70);
    let left = " ".repeat(cols.saturating_sub(width) / 2);

    let mut lines = vec![ui::crumbs(&["crabtube", "watching"]), String::new()];
    lines.extend(
        ui::wrap(&track.title, width, 2)
            .iter()
            .map(|t| style::gradient(t)),
    );
    let about = [&track.channel, &track.duration, &track.details];
    let about: Vec<&str> = about
        .iter()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    lines.push(style::muted(&ui::pad(&about.join(" · "), width)));
    lines.push(String::new());
    lines.push(ui::hints(&[("space", "pause"), ("←→", "seek"), ("q", "close")]));
    print!("{}", "\n".repeat(rows.saturating_sub(lines.len()) / 2));
    for l in lines {
        println!("{left}{l}");
    }
    let ready = links.as_ref().and_then(|l| l.borrow_mut().ready(Choice::Watch));
    run_mpv(&args, ready, false).map(|_| ())
}

/// Shows the Now Playing screen and plays the audio in the terminal.
fn play_audio(
    track: &Track,
    up_next: &[Track],
    mut args: Vec<String>,
    links: Option<Shared>,
) -> Result<Ended> {
    require_tools(&["mpv"])?;
    let _screen = term::enter_screen();
    let ui = AudioUi::show(track, up_next);
    if let Some(ui) = &ui {
        args.insert(0, ui.mpv_arg());
        // Its messages ("Volume: 95%") would push the screen around.
        args.insert(0, "--osd-level=0".into());
    }
    let ready = links.as_ref().and_then(|l| l.borrow_mut().ready(Choice::Listen));
    Ok(match run_mpv(&args, ready, ui.is_some())? {
        Some(0) => Ended::Finished,
        Some(EXIT_NEXT) => Ended::Next,
        _ => Ended::Stopped,
    })
}

/// Runs mpv attached to the terminal and returns its exit code.
/// `status_line` shows mpv's status line, which draws the Now Playing screen.
fn run_mpv(args: &[String], links: Option<Ready>, status_line: bool) -> Result<Option<i32>> {
    // mpv prints its explanation to a terminal we cannot rely on seeing, so
    // ask for a log file and read the error lines back if playback fails.
    let log = std::env::temp_dir().join(format!("crabtube-mpv-{}.log", std::process::id()));
    // "error" alone hides the status line, and older mpv versions only draw
    // it when stderr is a terminal.
    let (levels, stderr) = if status_line {
        ("--msg-level=all=error,statusline=status", Stdio::inherit())
    } else {
        ("--msg-level=all=error", Stdio::piped())
    };
    let Ready { args: extra, env } = links.unwrap_or_default();
    let out = Command::new(mpv_program())
        .envs(env)
        .args(extra)
        .arg(levels)
        .arg(format!("--log-file={}", log.display()))
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(stderr)
        .output()
        .map_err(|e| format!("mpv: {e}"))?;
    let logged = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    match out.status.code() {
        // Finished, quit by the user, or ended by a signal.
        code @ (Some(0 | 4 | EXIT_STOP | EXIT_NEXT) | None) => Ok(code),
        _ => {
            let ipv4 = args.iter().any(|a| a.starts_with(FORCE_IPV4));
            let reasons = error_lines(&logged, &String::from_utf8_lossy(&out.stderr));
            Err(format!(
                "mpv: {}{}{}",
                out.status,
                tail(&reasons, 6),
                hint(&reasons, term::on_path("deno"), ipv4)
            )
            .into())
        }
    }
}

/// What the playback screens show for a search result.
fn track(v: &Video) -> Track {
    let details = [v.views.as_str(), v.published.as_str()];
    Track {
        title: clean_field(&v.title),
        channel: clean_field(&v.author),
        duration: v.duration.clone(),
        details: details
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        cover: v.thumbnail_path.clone(),
        live: v.live,
    }
}

/// The error and fatal lines from mpv's log ("[ 1.2][e][ytdl_hook] ..."),
/// falling back to whatever it wrote on stderr. URLs are cut short.
fn error_lines(log: &str, stderr: &str) -> String {
    let mut lines: Vec<String> = log
        .lines()
        .filter_map(|l| {
            let rest = l.split_once("][e][").or_else(|| l.split_once("][f]["))?.1;
            Some(rest.replacen(']', ":", 1))
        })
        .collect();
    if lines.is_empty() {
        lines = stderr.lines().map(str::to_string).collect();
    }
    lines
        .iter()
        .map(|l| match l.char_indices().nth(160) {
            Some((i, _)) => format!("{}...", &l[..i]),
            None => l.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A plain-language next step for the failures people actually hit.
/// `have_deno`: whether yt-dlp's default JavaScript runtime is installed.
/// Without it YouTube's links often don't work. `ipv4`: whether IPv4 only is on.
fn hint(reasons: &str, have_deno: bool, ipv4: bool) -> String {
    let r = reasons.to_lowercase();
    let bot = r.contains("not a bot") || r.contains("sign in to confirm");
    let msg = if bot && !ipv4 {
        "YouTube suspects this connection is a bot. Turn on \"IPv4 only\" under Settings and try again: it often only distrusts the newer IPv6 address."
    } else if bot {
        "YouTube suspects this connection is a bot. If you use a VPN, turn it off. Otherwise wait a while before trying again: repeated tries can keep the block going. CrabTube won't load videos ahead of time until you restart it."
    } else if r.contains("javascript runtime") || r.contains("js-runtimes") {
        "yt-dlp needs a JavaScript runtime for YouTube: install one (scoop install deno)."
    } else if r.contains("http error 403") && !have_deno {
        "YouTube refused the stream. yt-dlp needs Deno to get working links: install it (scoop install deno, or see deno.com) and retry."
    } else if r.contains("http error 403") {
        "The site refused the stream. This is usually an outdated yt-dlp or mpv: update both (scoop update; scoop update yt-dlp mpv) and retry."
    } else if r.contains("youtube-dl failed") || r.contains("yt-dlp") || r.contains("unable to extract") {
        "yt-dlp could not read this video. Update it (scoop update yt-dlp / pip install -U yt-dlp)."
    } else if r.contains("failed to recognize file format") || r.contains("no video or audio streams") {
        "mpv could not get a stream. Check yt-dlp works: yt-dlp -F <url>"
    } else {
        return String::new();
    };
    format!("\n\n  {msg}")
}

/// The last n non-empty lines of s, indented under an error.
fn tail(s: &str, n: usize) -> String {
    let keep: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let keep = &keep[keep.len().saturating_sub(n)..];
    if keep.is_empty() {
        String::new()
    } else {
        format!("\n  {}", keep.join("\n  "))
    }
}

/// Whether the installed mpv has the track menus the modern controls open
/// (0.40 and later).
pub fn has_track_menus() -> bool {
    static NEW: OnceLock<bool> = OnceLock::new();
    *NEW.get_or_init(|| {
        let out = Command::new(mpv_program()).arg("--version").output();
        out.is_ok_and(|o| mpv_version(&String::from_utf8_lossy(&o.stdout)) >= Some((0, 40)))
    })
}

/// Parses "mpv v0.42.0 Copyright ..." into (0, 42).
fn mpv_version(s: &str) -> Option<(u32, u32)> {
    let version = s.split_whitespace().nth(1)?.trim_start_matches('v');
    let mut parts = version.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

impl App {
    /// v's links, for whichever of Watch and Listen is chosen. Starts getting
    /// them if that hasn't happened yet.
    pub fn fetch_links(&self, v: &Video) -> Option<Shared> {
        self.links.get(
            v,
            &quality_format(&self.settings.quality),
            LISTEN_FORMAT,
            self.ipv4(v),
        )
    }

    fn ipv4(&self, v: &Video) -> bool {
        self.settings.ipv4 && v.source == Source::YouTube
    }

    /// Has mpv get v's links and then the video itself over IPv4, if asked to.
    fn network_args(&self, v: &Video) -> Vec<String> {
        let mut args = Vec::new();
        if self.ipv4(v) {
            args.push(format!("{FORCE_IPV4}="));
            args.extend(relay::url().map(|u| format!("--http-proxy={u}")));
        }
        args
    }

    /// How the video window looks.
    fn window_args(&self) -> Vec<String> {
        controls::mpv_args(self.settings.modern_controls && has_track_menus())
    }

    /// `start`: seconds in, to resume.
    pub fn watch(&self, v: &Video, links: Option<Shared>, start: Option<f64>) -> Result<()> {
        let mut args = self.window_args();
        if self.settings.fullscreen {
            args.push("--fs".to_string());
        }
        let mut format = quality_format(&self.settings.quality);
        if format == "bestaudio" {
            args.push("--no-video".into());
            if v.source != Source::YouTube {
                // Streams often have no audio-only rendition: take the smallest.
                format = "bestaudio/worst".into();
            }
        }
        args.push(format!("--ytdl-format={format}"));
        args.extend(self.network_args(v));
        let _skipper = self.sponsorblock(v, &mut args);
        args.extend(start.map(|s| format!("--start={s:.1}")));
        let follower = self.settings.history.then(|| self.history.follow(v)).flatten();
        args.extend(follower.as_ref().map(|f| f.mpv_arg.clone()));
        args.push(v.url.clone());
        let result = play_video(&track(v), args, links);
        drop(follower); // writes the history
        self.history.reload();
        result
    }

    /// Starts the SponsorBlock lookup when it is on, adding mpv's script
    /// argument. Keep the result alive until mpv exits.
    fn sponsorblock(&self, v: &Video, args: &mut Vec<String>) -> Option<sponsorblock::Skipper> {
        // SponsorBlock only knows YouTube videos.
        if !self.settings.sponsorblock || v.source != Source::YouTube {
            return None;
        }
        let skipper = sponsorblock::start(&v.id, &self.settings.sponsorblock_categories)?;
        args.push(skipper.mpv_arg.clone());
        Some(skipper)
    }

    /// Plays videos[idx] as audio, then the results after it, until stopped.
    pub fn listen(&self, videos: &[Video], idx: usize, mut links: Option<Shared>) -> Result<()> {
        let now = &videos[idx];
        let mut queue = vec![now];
        if !now.live {
            queue.extend(videos[idx + 1..].iter().filter(|v| !v.live));
        }
        let tracks: Vec<Track> = queue.iter().map(|v| track(v)).collect();
        for (i, v) in queue.iter().enumerate() {
            let format = if v.source == Source::YouTube {
                LISTEN_FORMAT
            } else {
                "bestaudio/worst"
            };
            let mut args = vec!["--no-video".to_string(), format!("--ytdl-format={format}")];
            args.extend(self.network_args(v));
            let _skipper = self.sponsorblock(v, &mut args);
            args.push(v.url.clone());
            let now = std::mem::replace(&mut links, queue.get(i + 1).and_then(|v| self.fetch_links(v)));
            if play_audio(&tracks[i], &tracks[i + 1..], args, now)? == Ended::Stopped {
                break;
            }
        }
        Ok(())
    }

    pub fn play_file(&self, path: &Path) -> Result<()> {
        let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        let track = Track {
            title: preview::display_name(&name),
            channel: "Downloads".into(),
            details: format!("{} · {}", preview::file_type(&name), preview::file_size(path)),
            cover: Some(preview::thumbnail_for(path)).filter(|p| p.is_file()),
            ..Default::default()
        };
        let file = path.to_string_lossy().into_owned();
        if audioui::is_audio_file(path) {
            return play_audio(&track, &[], vec!["--no-video".into(), file], None).map(|_| ());
        }
        let mut args = self.window_args();
        if self.settings.fullscreen {
            args.push("--fs".to_string());
        }
        args.push(file);
        play_video(&track, args, None)
    }

    /// Saves v with yt-dlp, progress printed on the normal screen.
    pub fn download(&self, v: &Video, quality: &str) -> Result<()> {
        if v.live {
            return Err("live streams can't be downloaded".into());
        }
        require_tools(&["yt-dlp"])?;
        let dir = expand_path(&self.settings.downloads_path);
        std::fs::create_dir_all(&dir)?;
        let format = quality_format(quality);
        let out = dir.join(format!("{}.%(ext)s", sanitize_filename(&v.title)));

        let mut args: Vec<String> = Vec::new();
        if self.ipv4(v) {
            args.push("--force-ipv4".into());
        }
        if format == "bestaudio" {
            args.push("-x".into());
        }
        args.extend(["-f", &format, "-o", &out.to_string_lossy()].map(String::from));
        args.extend(
            [
                "--write-info-json",
                "--write-thumbnail",
                "--convert-thumbnails",
                "jpg",
            ]
            .map(String::from),
        );
        // yt-dlp cuts SponsorBlock segments out with ffmpeg, copying the
        // streams rather than re-encoding, so it stays fast (cuts land on
        // the nearest keyframe).
        let have_ffmpeg = require_tools(&["ffmpeg"]).is_ok();
        if self.settings.sponsorblock && have_ffmpeg && !self.settings.sponsorblock_categories.is_empty() {
            args.push("--sponsorblock-remove".into());
            args.push(self.settings.sponsorblock_categories.join(","));
        }
        if format != "bestaudio" {
            args.extend(["--merge-output-format", "mp4"].map(String::from));
            if !have_ffmpeg {
                println!(
                    "  {}",
                    style::warning("ffmpeg not found: video and audio may not be merged properly.")
                );
            }
        }
        println!(
            "\n  {}",
            style::accent(&format!("Downloading {:?} as {quality}...", v.title))
        );

        let status = Command::new("yt-dlp")
            .args(&args)
            .arg(&v.url)
            .status()
            .map_err(|e| format!("download failed: {e}"))?;
        if !status.success() {
            return Err(format!("download failed: {status}").into());
        }
        term::pause(&format!(
            "{} {}",
            style::success("Download complete!"),
            style::muted(&format!("Saved to: {}", dir.display()))
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_lines_come_from_log() {
        let log = "[  0.1][v][cplayer] hi\n[  3.3][e][ytdl_hook] ERROR: Sign in to confirm you're not a bot\n[  3.3][f][cplayer] Exiting\n";
        let r = error_lines(log, "ignored");
        assert_eq!(
            r,
            "ytdl_hook: ERROR: Sign in to confirm you're not a bot\ncplayer: Exiting"
        );
        assert!(hint(&r, true, false).contains("Turn on \"IPv4 only\""));
        assert!(hint(&r, true, true).contains("VPN"));
        assert_eq!(error_lines("", "from stderr"), "from stderr");
        assert!(hint("something else", false, false).is_empty());
        let refused = "curl: HTTP error 403\ntimeline: failed to load segment";
        assert!(hint(refused, false, false).contains("install deno"));
        assert!(hint(refused, true, false).contains("scoop update yt-dlp mpv"));
    }

    #[test]
    fn mpv_versions() {
        assert_eq!(mpv_version("mpv v0.42.0 Copyright"), Some((0, 42)));
        assert_eq!(mpv_version("mpv 0.37.0 Copyright"), Some((0, 37)));
        assert_eq!(mpv_version("mpv v0.41.0-123-gabcdef"), Some((0, 41)));
        assert_eq!(mpv_version("mpv git-abc"), None);
    }

    #[test]
    fn formats() {
        assert_eq!(quality_format("Audio"), "bestaudio");
        assert_eq!(
            quality_format("720p"),
            "bestvideo[height<=720]+bestaudio/best[height<=720]"
        );
        assert_eq!(quality_format("weird"), "best");
    }

    #[test]
    fn sanitizes() {
        assert_eq!(sanitize_filename("Hi: there/ü-1_2"), "Hi__there__-1_2");
    }

    #[test]
    fn tails() {
        assert_eq!(tail("a\n\nb\nc\n", 2), "\n  b\n  c");
        assert_eq!(tail("", 2), "");
    }
}
