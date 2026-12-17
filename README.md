# CrabTube

[![CI](https://github.com/dharimarzouq/crabtube/actions/workflows/ci.yml/badge.svg)](https://github.com/dharimarzouq/crabtube/actions/workflows/ci.yml)

A simple terminal YouTube client for Linux, macOS and Windows: search, watch,
listen to and download videos. It's a Rust port of
[GopherTube](https://github.com/KrishnaSSH/GopherTube) by KrishnaSSH.

It scrapes YouTube's search page for results, so you don't need an API key.
The UI is built on [fzf](https://github.com/junegunn/fzf), with thumbnail
previews drawn right in the terminal. Playback goes through
[mpv](https://mpv.io/) and downloads through [yt-dlp](https://github.com/yt-dlp/yt-dlp).

## Features

- YouTube search with thumbnail previews (no API key)
- Watch with mpv, or listen to the audio only
- Download with quality selection (yt-dlp)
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

Every push to `main` also builds Linux and Windows binaries. They're on the
**Actions** tab, under each run's *Artifacts*.

### Windows

CrabTube runs natively on Windows; you don't need WSL. Install the tools with
[Scoop](https://scoop.sh):

```powershell
scoop bucket add extras   # mpv lives here
scoop install fzf yt-dlp ffmpeg extras/mpv
```

Then put `crabtube.exe` anywhere on your `PATH`, or run it from where it is.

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

## Configuration

Copy [`config/crabtube.toml`](config/crabtube.toml) to
`~/.config/crabtube/crabtube.toml` (`%APPDATA%\crabtube\crabtube.toml` on
Windows), or point `--config` / `CRABTUBE_CONFIG` at
another file. Settings resolve as **flag → config file → default**. Picking a
theme under *Settings* writes the config file.

| Key              | Flag                   | Default                 |
|------------------|------------------------|-------------------------|
| `search_limit`   | `-l, --search-limit`   | `30`                    |
| `quality`        | `-q, --quality`        | `720p`                  |
| `downloads_path` | `-d, --downloads-path` | `~/Videos/CrabTube`     |
| `theme`          | `-t, --theme`          | `Slate`                 |
| `fullscreen`     | `--fullscreen[=bool]`  | `true`                  |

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
- chafa is optional: thumbnails are drawn in 24-bit colour by a built-in
  renderer, or in 256 colours on terminals without 24-bit support.

## License

GPL-3.0, the same as the original GopherTube, which this is a derivative of.
