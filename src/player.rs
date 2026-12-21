//! Playback through mpv and downloads through yt-dlp.

use crate::app::App;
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
}

impl<'a> NowPlaying<'a> {
    fn for_video(label: &'a str, v: &'a Video) -> Self {
        NowPlaying {
            label,
            title: &v.title,
            channel: &v.author,
            duration: &v.duration,
            published: &v.published,
        }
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
    println!();

    let out = Command::new("mpv")
        .arg("--msg-level=all=error")
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("mpv: {e}"))?;
    match out.status.code() {
        Some(0) | Some(4) | None => Ok(()), // finished, quit by user, or signal
        _ => Err(format!(
            "mpv: {}{}",
            out.status,
            tail(&String::from_utf8_lossy(&out.stderr), 6)
        )
        .into()),
    }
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
        args.push(v.url.clone());
        play_mpv(NowPlaying::for_video("Playing audio", v), &args)
    }

    pub fn play_file(&self, path: &Path) -> Result<()> {
        let mut args = Vec::new();
        if self.settings.fullscreen {
            args.push("--fs".to_string());
        }
        args.push(path.to_string_lossy().into_owned());
        let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        play_mpv(
            NowPlaying {
                label: "Playing",
                title: &name,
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
