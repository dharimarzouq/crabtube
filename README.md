# CrabTube

[![CI](https://github.com/dharimarzouq/crabtube/actions/workflows/ci.yml/badge.svg)](https://github.com/dharimarzouq/crabtube/actions/workflows/ci.yml)

A simple terminal client for Linux, macOS and Windows: search YouTube and
Twitch, then watch, listen to or download what you find. It's a Rust port of
[GopherTube](https://github.com/KrishnaSSH/GopherTube) by KrishnaSSH.

It scrapes YouTube's search page for results, so you don't need an API key.
The UI is built on [fzf](https://github.com/junegunn/fzf), with thumbnail
previews drawn right in the terminal. Playback goes through
[mpv](https://mpv.io/) and downloads through [yt-dlp](https://github.com/yt-dlp/yt-dlp).

## Features

- YouTube search with thumbnail previews (no API key)
- Twitch search: find live streams by game, title or streamer name (no login)
- Watch with mpv, or listen in the terminal on a Now Playing screen with cover
  art, seek and volume bars, and the next results queued up
- Download with quality selection (yt-dlp)
- Skips sponsor reads and subscribe reminders with
  [SponsorBlock](https://sponsor.ajay.app), both when watching and in downloads
- Downloads menu: browse and play what you've saved
- 8 colour themes, TOML config, keyboard driven

## Requirements

| Tool    | Needed for                                    |
|---------|-----------------------------------------------|
| fzf     | menus and lists (required)                    |
| mpv     | playback                                      |
| yt-dlp  | downloads, and mpv's YouTube streaming        |
| ffmpeg  | optional: merges video and audio on download  |
| chafa   | optional: slightly sharper thumbnails         |

If a tool is missing, CrabTube says so and shows the command to install it.

Thumbnails are drawn by CrabTube itself, so you don't need anything extra. If
[chafa](https://hpjansson.org/chafa/) is installed it's used instead, for a
little more detail.

Any fzf from 0.44 on works. Version 0.46 or later also redraws previews when
the terminal is resized.

## Build and install

```bash
cargo install --path .
# or
cargo build --release   # binary at target/release/crabtube
```

Ready-made binaries for Windows, Linux and macOS (Apple Silicon) are on the
[Releases](https://github.com/dharimarzouq/crabtube/releases) page.

### Windows

CrabTube runs natively on Windows; you don't need WSL. Paste this into
PowerShell:

```powershell
irm https://raw.githubusercontent.com/dharimarzouq/crabtube/main/install.ps1 | iex
```

It installs [Scoop](https://scoop.sh) if you don't have it, uses it to install
whichever of fzf, yt-dlp, ffmpeg and mpv are missing, then puts `crabtube.exe`
in `%LOCALAPPDATA%\Programs\crabtube` and adds it to your PATH. Nothing needs
administrator rights. Run the same line again to update CrabTube.
[`install.ps1`](install.ps1) is short if you'd like to read it first.

To uninstall, delete `%LOCALAPPDATA%\Programs\crabtube`, remove it from your
user PATH, and, if you want, run `scoop uninstall fzf yt-dlp ffmpeg mpv`.

Prefer to do it by hand? Download `crabtube-windows-x86_64.zip` from the
[latest release](https://github.com/dharimarzouq/crabtube/releases/latest),
then:

```powershell
scoop bucket add extras   # mpv lives here
scoop install fzf yt-dlp ffmpeg extras/mpv
```

Use **Windows Terminal**, the default on Windows 11. The old console window
works, but it draws thumbnails poorly.

On Windows the config file lives at `%APPDATA%\crabtube\crabtube.toml` and
downloads go to `%USERPROFILE%\Videos\CrabTube`. Paths in the config may use
`~`, `$VAR` or `%VAR%`.

## Usage

```bash
crabtube                      # uses ~/.config/crabtube/crabtube.toml
crabtube -q 1080p -l 50       # one-off overrides
crabtube --fullscreen=false   # windowed mpv
crabtube --help
```

| Key       | Action                                  |
|-----------|-----------------------------------------|
| ↑ / ↓     | move                                    |
| Enter     | select                                  |
| Tab       | load more results (in the results list) |
| Esc       | back                                    |
| Ctrl+C    | quit                                    |

Inside mpv, mpv's own keys apply (`q` quits back to the list, space pauses).

While listening, keys go to the terminal:

| Key       | Action                          |
|-----------|---------------------------------|
| Space     | pause                           |
| ← / →     | seek 5 seconds                  |
| ↑ / ↓     | seek 1 minute                   |
| `+` / `-` | volume                          |
| `m`       | mute                            |
| `n`       | next (search results only)      |
| `q`       | stop                            |

When a track ends, the next search result plays. Live streams are left out of
the queue.

## Configuration

Copy [`config/crabtube.toml`](config/crabtube.toml) to
`~/.config/crabtube/crabtube.toml` (`%APPDATA%\crabtube\crabtube.toml` on
Windows), or point `--config` / `CRABTUBE_CONFIG` at
another file. Settings resolve as **flag → config file → default**. Changing the
theme or SponsorBlock under *Settings* writes the config file.

| Key              | Flag                   | Default                 |
|------------------|------------------------|-------------------------|
| `search_limit`   | `-l, --search-limit`   | `30`                    |
| `quality`        | `-q, --quality`        | `720p`                  |
| `downloads_path` | `-d, --downloads-path` | `~/Videos/CrabTube`     |
| `theme`          | `-t, --theme`          | `Slate`                 |
| `fullscreen`     | `--fullscreen[=bool]`  | `true`                  |
| `sponsorblock`   | `--sponsorblock[=bool]` | `true`                 |
| `sponsorblock_categories` | `--sponsorblock-categories` | `["sponsor", "selfpromo", "interaction"]` |

### Twitch

Pick **Search Twitch**, then type a game, a title or a streamer's name. You get
the live streams that match, with viewer counts and a preview of each stream.
A channel whose name matches what you typed is listed first. You can watch a
stream, or listen to just its audio. Past broadcasts and offline channels
aren't shown, and live streams can't be downloaded.

This uses the same web API twitch.tv's own pages use, with no login and no API
key. It isn't an official, documented interface, so Twitch can change it at any
time. If Twitch asks for a bot check, CrabTube says so and you can try again
later. SponsorBlock only applies to YouTube.

### SponsorBlock

While a video plays, CrabTube looks up its segments in
[SponsorBlock](https://sponsor.ajay.app)'s community database and mpv skips
them, showing "Skipped sponsor" on screen. The lookup runs alongside mpv
starting up, so it doesn't delay playback, and if SponsorBlock is slow or down
the video just plays normally. Each segment is skipped once, so seeking back
into one plays it.

Only the first four characters of a hash of the video ID are sent, so
SponsorBlock can't tell which video you're watching.

Downloads have the same segments cut out by yt-dlp. This needs ffmpeg. The
cuts copy the streams rather than re-encoding, so they're fast, but they land
on the nearest keyframe, which can be a second or so off.

Turn it on or off under *Settings* or with `--sponsorblock=false`. To pick
categories, set `sponsorblock_categories` to any of: `sponsor`, `selfpromo`,
`interaction` (subscribe reminders), `intro`, `outro`, `preview`, `hook`,
`music_offtopic` (non-music parts of music videos) and `filler`.

## Differences from GopherTube

- The search page JSON is parsed as one streamed value rather than cut out with
  a regex, so a stray `};` inside the data can't break it.
- Results keep page order. Go's map iteration could shuffle some of them.
- Fallback thumbnails are built from the video ID (`i.ytimg.com/vi/<id>/…`).
- `quality = "Audio"` is accepted in the config, as its comment promised.
- Theme names are checked on the command line, and invalid values get a clear
  error.
- Works with older fzf versions, such as Debian/Ubuntu's 0.44.
- Runs natively on Windows. Previews are drawn by CrabTube itself instead of
  `sh` scripts, and the terminal is driven through the OS APIs instead of
  `stty`.
- Thumbnails download on a fixed pool of 8 threads instead of one per video.
- Twitch live-stream search, next to YouTube's.
- chafa is optional: thumbnails are drawn in 24-bit colour by a built-in
  renderer, or in 256 colours on terminals without 24-bit support.

## Releasing

Bump `version` in `Cargo.toml` and push to `main`. The Release workflow
notices the new version, builds Windows, Linux and macOS binaries and publishes
them as release `v<version>`, which is what the Windows installer downloads.
If that release already exists it does nothing. You can also start it by hand
(**Actions → Release → Run workflow**) or by pushing a `v*` tag.

## License

GPL-3.0, the same as the original GopherTube, which this is a derivative of.
