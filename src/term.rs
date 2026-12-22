//! Terminal state that must be put back no matter how we exit. Anything that
//! changes it registers here so the signal handler can undo it.

use crate::error::AppError;
use crate::theme::style;
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static IN_SCREEN: AtomicBool = AtomicBool::new(false);

fn out(s: &str) {
    let mut o = io::stdout().lock();
    let _ = o.write_all(s.as_bytes());
    let _ = o.flush();
}

/// Restores the normal screen when dropped.
pub struct ScreenGuard;

impl Drop for ScreenGuard {
    fn drop(&mut self) {
        leave_screen();
    }
}

/// Switches to the alternate screen (like fzf does) with a hidden cursor.
pub fn enter_screen() -> ScreenGuard {
    out("\x1b[?1049h\x1b[2J\x1b[H\x1b[?25l");
    IN_SCREEN.store(true, Ordering::SeqCst);
    ScreenGuard
}

pub fn leave_screen() {
    if IN_SCREEN.swap(false, Ordering::SeqCst) {
        out("\x1b[?25h\x1b[?1049l");
    }
}

/// Undoes [`quiet_input`] when dropped.
pub struct QuietGuard(bool);

impl Drop for QuietGuard {
    fn drop(&mut self) {
        if self.0 {
            tty::discard_input();
            tty::restore();
        }
    }
}

/// Stops typed keys from echoing onto a screen we are drawing and, on
/// restore, discards whatever was typed meanwhile so it cannot leak into the
/// next menu. Ctrl+C still works. A no-op when stdin is not a terminal.
pub fn quiet_input() -> QuietGuard {
    QuietGuard(tty::quiet())
}

/// Prepares the console for escape sequences. Only Windows' older console
/// needs this; elsewhere it does nothing.
pub fn init_console() {
    tty::enable_vt();
}

/// Makes sure Ctrl+C, SIGTERM, hangups (and closing the console window on
/// Windows) leave the terminal usable instead of stuck on the alternate
/// screen with no cursor or echo.
pub fn guard_terminal() {
    let _ = ctrlc::set_handler(|| {
        tty::restore();
        leave_screen();
        out("\x1b[?25h");
        crate::preview::cleanup();
        crate::links::cleanup();
        crate::history::finish();
        std::process::exit(130);
    });
}

#[cfg(unix)]
mod tty {
    use std::sync::Mutex;

    static SAVED: Mutex<Option<libc::termios>> = Mutex::new(None);
    const FD: i32 = libc::STDIN_FILENO;

    pub fn quiet() -> bool {
        // SAFETY: plain termios calls on stdin with a zeroed, then filled, struct.
        unsafe {
            if libc::isatty(FD) == 0 {
                return false;
            }
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(FD, &mut t) != 0 {
                return false;
            }
            *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
            let mut q = t;
            q.c_lflag &= !(libc::ECHO | libc::ICANON); // ISIG stays on
            q.c_cc[libc::VMIN] = 0;
            q.c_cc[libc::VTIME] = 0;
            libc::tcsetattr(FD, libc::TCSANOW, &q) == 0
        }
    }

    pub fn discard_input() {
        // SAFETY: drops the terminal's pending input; harmless on a non-tty.
        unsafe { libc::tcflush(FD, libc::TCIFLUSH) };
    }

    pub fn restore() {
        let saved = SAVED.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(t) = saved {
            // SAFETY: restores attributes previously read from the same fd.
            unsafe { libc::tcsetattr(FD, libc::TCSANOW, &t) };
        }
    }

    pub fn enable_vt() {}

    pub fn size() -> Option<(usize, usize)> {
        // SAFETY: fills a zeroed struct; the result is checked before use.
        unsafe {
            let mut w: libc::winsize = std::mem::zeroed();
            (libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut w) == 0)
                .then_some((w.ws_col as usize, w.ws_row as usize))
        }
    }
}

#[cfg(windows)]
mod tty {
    use std::sync::Mutex;
    use windows_sys::Win32::System::Console::{
        CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        FlushConsoleInputBuffer, GetConsoleMode, GetConsoleScreenBufferInfo, GetStdHandle, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetConsoleMode,
    };

    static SAVED: Mutex<Option<u32>> = Mutex::new(None);

    pub fn quiet() -> bool {
        // SAFETY: console mode calls on this process's own stdin handle.
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0;
            if GetConsoleMode(h, &mut mode) == 0 {
                return false;
            }
            *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(mode);
            // ENABLE_PROCESSED_INPUT stays on, so Ctrl+C still interrupts.
            SetConsoleMode(h, mode & !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT)) != 0
        }
    }

    pub fn discard_input() {
        // SAFETY: drops pending console input events.
        unsafe { FlushConsoleInputBuffer(GetStdHandle(STD_INPUT_HANDLE)) };
    }

    pub fn restore() {
        let saved = SAVED.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mode) = saved {
            // SAFETY: restores the mode previously read from the same handle.
            unsafe { SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), mode) };
        }
    }

    pub fn enable_vt() {
        // SAFETY: adds VT processing to stdout's console mode, if it is a console.
        unsafe {
            let h = GetStdHandle(STD_OUTPUT_HANDLE);
            let mut mode = 0;
            if GetConsoleMode(h, &mut mode) != 0 {
                SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }

    pub fn size() -> Option<(usize, usize)> {
        // SAFETY: fills a zeroed struct; the result is checked before use.
        unsafe {
            let mut i: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
            if GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut i) == 0 {
                return None;
            }
            let w = i.srWindow;
            Some((
                (w.Right - w.Left + 1).max(0) as usize,
                (w.Bottom - w.Top + 1).max(0) as usize,
            ))
        }
    }
}

/// The terminal's (columns, rows), or a classic 80x24 if it won't say.
pub fn size() -> (usize, usize) {
    tty::size().filter(|&(c, r)| c > 0 && r > 0).unwrap_or((80, 24))
}

/// Draws a progress bar in the middle of the screen.
pub fn print_progress(label: &str, current: usize, total: usize) {
    if total == 0 {
        return;
    }
    const WIDTH: usize = 30;
    let filled = (current * WIDTH / total).min(WIDTH);
    let bar = style::bar(&"━".repeat(filled)) + &style::border(&"━".repeat(WIDTH - filled));
    let (cols, rows) = size();
    let (row, col) = ((rows / 2).max(1), (cols.saturating_sub(WIDTH + 5) / 2).max(1));
    out(&format!(
        "\x1b[{row};{col}H\x1b[2K{}\x1b[{};{col}H\x1b[2K{bar} {}",
        style::bold(label),
        row + 1,
        style::muted(&format!("{:3}%", (current * 100 / total).min(100)))
    ));
}

/// Shows msg and waits for Enter.
pub fn pause(msg: &str) {
    out(&format!(
        "  {msg}\n  {}\n",
        style::muted("Press Enter to return...")
    ));
    let mut line = String::new();
    let _ = io::stdin().lock().read_line(&mut line);
}

/// Shows msg briefly without waiting for input.
pub fn notify(msg: &str) {
    out(&format!("  {msg}\n"));
    std::thread::sleep(Duration::from_millis(900));
}

/// Reports an error to the user without ending the program.
pub fn show_error(err: &AppError) {
    pause(&style::danger(&format!("Error: {err}")));
}

/// Fails with a readable message, including how to install them, if any of
/// the programs is not on PATH.
pub fn require_tools(names: &[&str]) -> Result<(), String> {
    let missing: Vec<&str> = names.iter().copied().filter(|n| !on_path(n)).collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} not found on PATH.\n  {}",
            missing.join(", "),
            install_hint(&missing)
        ))
    }
}

/// The install command for the missing tools on this OS.
fn install_hint(missing: &[&str]) -> String {
    if cfg!(windows) {
        // mpv is in Scoop's "extras" bucket; the rest are in the main one.
        let pkgs: Vec<String> = missing
            .iter()
            .map(|&t| {
                if t == "mpv" {
                    "extras/mpv".into()
                } else {
                    t.to_string()
                }
            })
            .collect();
        let extras = if missing.contains(&"mpv") {
            "scoop bucket add extras; "
        } else {
            ""
        };
        format!(
            "Install with Scoop (https://scoop.sh): {extras}scoop install {}",
            pkgs.join(" ")
        )
    } else if cfg!(target_os = "macos") {
        format!("Install with Homebrew: brew install {}", missing.join(" "))
    } else {
        format!(
            "Install with your package manager, e.g.: sudo apt install {}",
            missing.join(" ")
        )
    }
}

/// Whether `name` is an executable found on PATH.
pub fn on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| is_executable(&dir.join(name)))
}

#[cfg(unix)]
fn is_executable(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Windows finds `mpv` as mpv.exe (or .cmd, ...) through PATHEXT.
#[cfg(windows)]
fn is_executable(p: &std::path::Path) -> bool {
    let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    p.is_file()
        || exts
            .split(';')
            .filter_map(|e| e.strip_prefix('.'))
            .any(|e| p.with_extension(e).is_file())
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_tools_on_path() {
        let shell = if cfg!(windows) { "cmd" } else { "sh" };
        assert!(super::require_tools(&[shell]).is_ok());
        assert!(super::require_tools(&["definitely-not-a-real-tool-xyz"]).is_err());
    }

    #[test]
    fn hints_name_the_tools() {
        let h = super::install_hint(&["fzf", "mpv"]);
        assert!(h.contains("fzf"));
        if cfg!(windows) {
            assert!(h.contains("scoop bucket add extras; scoop install fzf extras/mpv"));
        }
    }
}
