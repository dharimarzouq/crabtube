# CrabTube

A simple terminal YouTube client for searching, watching, listening to and
downloading videos. It's a Rust port of
[GopherTube](https://github.com/KrishnaSSH/GopherTube) by KrishnaSSH.

It scrapes YouTube's search page for results, so you don't need an API key.
The UI is built on [fzf](https://github.com/junegunn/fzf), with thumbnail
previews drawn by [chafa](https://hpjansson.org/chafa/). Playback goes through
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
| chafa   | thumbnail previews (required)                 |
| mpv     | playback                                      |
| yt-dlp  | downloads, and mpv's YouTube streaming        |
| ffmpeg  | optional: merges video and audio on download  |

Any fzf from 0.44 on works. Version 0.46 or later also redraws previews when
the terminal is resized.

## Build and install

```bash
cargo install --path .
# or
cargo build --release   # binary at target/release/crabtube
```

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
`~/.config/crabtube/crabtube.toml`, or point `--config` / `CRABTUBE_CONFIG` at
another file. Settings resolve as **flag → config file → default**. Picking a
theme under *Settings* writes the config file.

| Key              | Flag                   | Default                 |
|------------------|------------------------|-------------------------|
| `search_limit`   | `-l, --search-limit`   | `30`                    |
| `quality`        | `-q, --quality`        | `720p`                  |
| `downloads_path` | `-d, --downloads-path` | `$HOME/Videos/CrabTube` |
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
- Thumbnails download on a fixed pool of 8 threads instead of one per video.

## License

GPL-3.0, the same as the original GopherTube, which this is a derivative of.
