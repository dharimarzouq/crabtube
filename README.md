# <img src="assets/icon/crabtube.png" width="40" align="top" alt=""> CrabTube

[![CI](https://github.com/dharimarzouq/crabtube/actions/workflows/ci.yml/badge.svg)](https://github.com/dharimarzouq/crabtube/actions/workflows/ci.yml)

Search YouTube and Twitch from your terminal, then watch, listen to or download
what you find. Runs on Windows, Linux and macOS, with no account and no API key.

<p align="center">
  <img src="docs/images/home.png" width="720" alt="CrabTube's home screen: a pixel crab beside the CrabTube logo, a quote from Julius Caesar, and a menu with YouTube, Twitch, History, Downloads, Settings and Quit">
</p>

On Windows, paste this into PowerShell to install it with everything it needs:

```powershell
irm https://raw.githubusercontent.com/dharimarzouq/crabtube/main/install.ps1 | iex
```

For Linux and macOS, see [Install](#install).

## Features

- **YouTube search** with thumbnails drawn right in the terminal
- **Twitch search** for live streams, by game, title or streamer
- **Watch** in mpv, or **listen** without leaving the terminal
- **Download** in the quality you pick, then browse and play what you've saved
- **History** on your computer only: resume a video where you stopped, and see
  what you've watched in search results
- **SponsorBlock** skips sponsor reads and subscribe reminders, both when
  watching and in downloads
- **8 colour themes**, and a different historical quote each time you open it
- Lean: one small program driving [fzf](https://github.com/junegunn/fzf),
  [mpv](https://mpv.io/) and [yt-dlp](https://github.com/yt-dlp/yt-dlp), all
  from the keyboard

## Screenshots

### Search

Thumbnail and details follow the cursor. Type to filter the results; it matches
the whole title, even the part that's cut off.

![Search results in columns for length, title, channel and views, with the selected video's thumbnail and details on the right](docs/images/results.png)

### Watch, download or listen

![A large thumbnail above a menu with Watch, Download and Listen](docs/images/action.png)

### The video player

Videos open in their own window. Point at the seek bar to see the time you'd jump
to. The volume slider, speed and fullscreen are along the bottom.

![A video playing, with its title, a seek bar showing the time under the pointer, audio track, subtitle and volume controls, 10-second skip buttons, speed and fullscreen](docs/images/player.jpg)

Click the subtitle button to pick a language, or the one beside it for audio
tracks.

![A list of subtitles over the video: English, French and Spanish](docs/images/subtitles.jpg)

### History

Pick up where you left off.

![The history: watched videos with how long ago, marked as finished or part-way, with the selected video's thumbnail and how far it got](docs/images/history.png)

### Now Playing

Listen plays just the audio, then carries on through the search results.

![The Now Playing screen: cover art, the next three tracks, a seek bar, a volume bar and the keys](docs/images/playing.png)

### Themes

Slate, Tokyo Night, Catppuccin Mocha, Gruvbox, Nord, Dracula, Rose Pine and
Everforest. Pick one under *Settings*, or with `--theme`. The background is your
terminal's own.

![The home screen in each of the eight themes](docs/images/themes.png)

<sub>The film shown is [Spring](https://studio.blender.org/films/spring/) by
Blender Studio, CC BY 4.0.</sub>

## Requirements

| Tool    | Needed for                                    |
|---------|-----------------------------------------------|
| fzf     | menus and lists (required)                    |
| mpv     | playback                                      |
| yt-dlp  | downloads, and mpv's YouTube streaming        |
| deno    | yt-dlp needs it to get working YouTube links  |
| ffmpeg  | optional: merges video and audio on download  |
| chafa   | optional: slightly sharper thumbnails         |

If a tool is missing, CrabTube says so and shows the command to install it.

Thumbnails are drawn by CrabTube itself, so you don't need anything extra. If
[chafa](https://hpjansson.org/chafa/) is installed it's used instead, for a
little more detail.

Any fzf from 0.44 on works. Version 0.46 or later also redraws previews when
the terminal is resized.

## Install

### Windows

CrabTube runs natively on Windows; you don't need WSL. Paste this into
PowerShell:

```powershell
irm https://raw.githubusercontent.com/dharimarzouq/crabtube/main/install.ps1 | iex
```

It installs [Scoop](https://scoop.sh) if you don't have it, uses it to install
whichever of fzf, yt-dlp, deno, ffmpeg and mpv are missing, then puts `crabtube.exe`
in `%LOCALAPPDATA%\Programs\crabtube` and adds it to your PATH. Nothing needs
administrator rights. With Windows Terminal, it also adds **CrabTube** to the
Start menu, with its own icon, which opens in a window without the title bar and
tabs. Run the same line again to update CrabTube and the tools Scoop installed
that YouTube changes tend to break (yt-dlp, deno and mpv).
[`install.ps1`](install.ps1) is short if you'd like to read it first.

To uninstall, delete `%LOCALAPPDATA%\Programs\crabtube` and the Start menu
entry, remove the folder from your user PATH, and, if you want, run `scoop uninstall fzf yt-dlp deno ffmpeg mpv`.

Prefer to do it by hand? Download `crabtube-windows-x86_64.zip` from the
[latest release](https://github.com/dharimarzouq/crabtube/releases/latest),
then:

```powershell
scoop bucket add extras   # mpv lives here
scoop install fzf yt-dlp deno ffmpeg extras/mpv
```

Use **Windows Terminal**, the default on Windows 11. The old console window
works, but it draws thumbnails poorly.

On Windows the config file lives at `%APPDATA%\crabtube\crabtube.toml` and
downloads go to `%USERPROFILE%\Videos\CrabTube`. Paths in the config may use
`~`, `$VAR` or `%VAR%`.

### Linux and macOS

Install the [tools above](#requirements) with your package manager, then
download the archive for Linux (x86_64) or macOS (Apple Silicon) from the
[latest release](https://github.com/dharimarzouq/crabtube/releases/latest) and
put `crabtube` somewhere on your PATH.

### From source

```bash
cargo install --path .
```

## Usage

```bash
crabtube                      # uses ~/.config/crabtube/crabtube.toml
crabtube -q 1080p -l 50       # one-off overrides
crabtube --fullscreen         # open videos in fullscreen
crabtube --help
```

| Key       | Action                                  |
|-----------|-----------------------------------------|
| ↑ / ↓     | move                                    |
| Enter     | select                                  |
| Tab       | load more results (in the results list) |
| Ctrl+X    | remove from the history (in History)    |
| Esc       | back                                    |
| Ctrl+C    | quit                                    |

Videos open in a window with modern controls: a seek bar that shows the time as
you skip, a volume slider, and menus for audio tracks and subtitles. mpv's own
keys still apply: `q` quits back to the list, space pauses, `f` toggles
fullscreen, and `9` / `0` change the volume.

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

YouTube's links take yt-dlp a few seconds to get, so CrabTube gets them
ahead of time: for the first search result, for a video when you open its
menu, and for the next track while one is playing. `preload` sets how many
results, and 0 turns that part off; more than a few can make YouTube suspect a
bot. If it does, CrabTube stops loading ahead until you restart it.

### If a video won't play

"HTTP error 403" means YouTube refused the stream, usually because yt-dlp or
mpv is out of date or Deno is missing. On Windows, run the install line again.
Elsewhere, update yt-dlp and mpv and install [Deno](https://deno.com).

"Sign in to confirm you're not a bot" means YouTube suspects your connection.
Turn on *IPv4 only* under *Settings*: it may distrust just your IPv6 address. If
that doesn't help and you use a VPN, turn it off. Otherwise wait a while before
trying again, as repeated tries can keep the block going.

## Configuration

Copy [`config/crabtube.toml`](config/crabtube.toml) to
`~/.config/crabtube/crabtube.toml` (`%APPDATA%\crabtube\crabtube.toml` on
Windows), or point `--config` / `CRABTUBE_CONFIG` at
another file. Settings resolve as **flag → config file → default**. Changing the
options under *Settings* writes the config file.

| Key              | Flag                   | Default                 |
|------------------|------------------------|-------------------------|
| `search_limit`   | `-l, --search-limit`   | `30`                    |
| `preload`        | `--preload`            | `1`                     |
| `quality`        | `-q, --quality`        | `720p`                  |
| `downloads_path` | `-d, --downloads-path` | `~/Videos/CrabTube`     |
| `theme`          | `-t, --theme`          | `Slate`                 |
| `fullscreen`     | `--fullscreen[=bool]`  | `false`                 |
| `modern_controls` | `--modern-controls[=bool]` | `true`             |
| `ipv4`           | `--ipv4[=bool]`        | `false`                 |
| `history`        | `--history[=bool]`     | `true`                  |
| `sponsorblock`   | `--sponsorblock[=bool]` | `true`                 |
| `sponsorblock_categories` | `--sponsorblock-categories` | `["sponsor", "selfpromo", "interaction"]` |

### History

CrabTube remembers the last 500 YouTube videos you watched and how far you got.
Opening one again offers *Resume*, and results show `•` for videos you're part-way
through and `✓` for ones you finished. Listening and Twitch streams aren't
recorded.

It's kept in `history.json` next to the config file and never sent anywhere.
Under *Settings → History* you can turn it off or clear it.

### Video controls

The controls in the video window are
[ModernZ](https://github.com/Samillion/ModernZ), in your theme's colours. They
only load in windows CrabTube opens, so your own mpv setup isn't changed. They
need mpv 0.40 or later; older versions use mpv's own controls. If your mpv setup
already replaces its controls, set *Controls* to mpv under *Settings*.

### Twitch

Pick **Twitch**, then type a game, a title or a streamer's name. You get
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

CrabTube is a Rust port of [GopherTube](https://github.com/KrishnaSSH/GopherTube)
by KrishnaSSH. Like the original, it reads YouTube's search page, which is why
it needs no API key.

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
- Its own look, with a Now Playing screen and a queue for listening.
- chafa is optional: thumbnails are drawn in 24-bit colour by a built-in
  renderer, or in 256 colours on terminals without 24-bit support.

## Releasing

Bump `version` in `Cargo.toml` and push to `main`. The Release workflow
notices the new version, builds Windows and Linux binaries and publishes them as
release `v<version>`, which is what the Windows installer downloads. The macOS
binary is added when it's ready. If GitHub can't find a Mac to build it on, use
**Re-run failed jobs** on that run.

If the release already exists the workflow does nothing. You can also start it
by hand (**Actions → Release → Run workflow**) or by pushing a `v*` tag.

## License

GPL-3.0, the same as the original GopherTube, which this is a derivative of.

The bundled [ModernZ](https://github.com/Samillion/ModernZ) controls in
`assets/modernz` are LGPL-2.1.
