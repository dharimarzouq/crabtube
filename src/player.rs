//! Playback through mpv and downloads through yt-dlp.

use crate::app::App;
use crate::audioui::{self, AudioUi};
use crate::config::{expand_path, validate_quality};
use crate::error::Result;
use crate::media::{Source, Video};
use crate::sponsorblock;
use crate::term::{self, require_tools};
use crate::theme::style;
use std::path::Path;
use std::process::{Command, Stdio};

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

/// What the playback screen shows.
#[derive(Default)]
pub struct NowPlaying<'a> {
    pub label: &'a str,
    pub title: &'a str,
    pub channel: &'a str,
    pub duration: &'a str,
    pub published: &'a str,
    /// Show the key help (audio playback with the seek and volume bars).
    pub controls: bool,
}

impl<'a> NowPlaying<'a> {
    fn for_video(label: &'a str, v: &'a Video) -> Self {
        NowPlaying {
            label,
            title: &v.title,
            channel: &v.author,
            duration: &v.duration,
            published: &v.published,
            controls: false,
        }
    }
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

/// Shows the playback screen and runs mpv attached to the terminal, so mpv's
/// own keys (q, space, arrows) work. Returns once mpv exits.
pub fn play_mpv(np: NowPlaying, args: &[String]) -> Result<()> {
    require_tools(&["mpv"])?;
    let _screen = term::enter_screen();

    print!("\n\n");
    println!(
        "   {}{}",
        style::accent(&format!("{}: ", np.label)),
        style::bold(np.title)
    );
    for (k, v) in [
        ("Channel:   ", np.channel),
        ("Duration:  ", np.duration),
        ("Published: ", np.published),
    ] {
        if !v.is_empty() {
            println!("   {}{}", style::muted(k), style::text(v));
        }
    }
    if np.controls {
        println!("   {}", style::muted(audioui::CONTROLS));
    }
    println!();

    // mpv prints its explanation to a terminal we cannot rely on seeing, so
    // ask for a log file and read the error lines back if playback fails.
    let log = std::env::temp_dir().join(format!("crabtube-mpv-{}.log", std::process::id()));
    // The seek and volume bars are mpv's status line: "error" alone hides it,
    // and older mpv versions only draw it when stderr is a terminal.
    let (levels, stderr) = if np.controls {
        ("--msg-level=all=error,statusline=status", Stdio::inherit())
    } else {
        ("--msg-level=all=error", Stdio::piped())
    };
    let out = Command::new(mpv_program())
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
        Some(0) | Some(4) | None => Ok(()), // finished, quit by user, or signal
        _ => {
            let reasons = error_lines(&logged, &String::from_utf8_lossy(&out.stderr));
            Err(format!("mpv: {}{}{}", out.status, tail(&reasons, 6), hint(&reasons)).into())
        }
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
fn hint(reasons: &str) -> String {
    let r = reasons.to_lowercase();
    let msg = if r.contains("not a bot") || r.contains("sign in to confirm") {
        "YouTube is asking this connection to prove it is not a bot. Update yt-dlp (scoop update yt-dlp) and retry, or try again later."
    } else if r.contains("javascript runtime") || r.contains("js-runtimes") {
        "yt-dlp needs a JavaScript runtime for YouTube: install one (scoop install deno)."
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

impl App {
    pub fn watch(&self, v: &Video) -> Result<()> {
        let mut args = Vec::new();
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
        let _skipper = self.sponsorblock(v, &mut args);
        args.push(v.url.clone());
        play_mpv(NowPlaying::for_video("Playing", v), &args)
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

    pub fn listen(&self, v: &Video) -> Result<()> {
        let format = if v.source == Source::YouTube {
            "bestaudio[ext=m4a]/bestaudio"
        } else {
            "bestaudio/worst"
        };
        let mut args = ["--no-video".to_string(), format!("--ytdl-format={format}")].to_vec();
        let _skipper = self.sponsorblock(v, &mut args);
        let ui = AudioUi::new();
        args.extend(ui.as_ref().map(AudioUi::mpv_arg));
        args.push(v.url.clone());
        let mut np = NowPlaying::for_video("Playing audio", v);
        np.controls = ui.is_some();
        play_mpv(np, &args)
    }

    pub fn play_file(&self, path: &Path) -> Result<()> {
        let mut args = Vec::new();
        if self.settings.fullscreen {
            args.push("--fs".to_string());
        }
        let ui = if audioui::is_audio_file(path) {
            AudioUi::new()
        } else {
            None
        };
        args.extend(ui.as_ref().map(AudioUi::mpv_arg));
        args.push(path.to_string_lossy().into_owned());
        let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        play_mpv(
            NowPlaying {
                label: "Playing",
                title: &name,
                controls: ui.is_some(),
                ..Default::default()
            },
            &args,
        )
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
        assert!(hint(&r).contains("not a bot"));
        assert_eq!(error_lines("", "from stderr"), "from stderr");
        assert!(hint("something else").is_empty());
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
