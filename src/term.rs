//! Terminal state that must be put back no matter how we exit. Anything that
//! changes it registers here so the signal handler can undo it.

use crate::error::AppError;
use crate::theme::style;
use std::io::{self, BufRead, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static IN_SCREEN: AtomicBool = AtomicBool::new(false);
static STTY_SAVED: Mutex<Option<String>> = Mutex::new(None);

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

fn stty(args: &[&str]) -> Option<String> {
    let o = Command::new("stty")
        .args(args)
        .stdin(Stdio::inherit())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Undoes [`quiet_input`] when dropped.
pub struct QuietGuard(bool);

impl Drop for QuietGuard {
    fn drop(&mut self) {
        if self.0 {
            // Reads return 0 at once in this mode, so this drains what was
            // typed meanwhile and stops.
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            restore_tty();
        }
    }
}

/// Stops typed keys from echoing onto a screen we are drawing and, on
/// restore, discards whatever was typed meanwhile so it cannot leak into the
/// next menu. A no-op when stdin is not a terminal.
pub fn quiet_input() -> QuietGuard {
    let Some(saved) = stty(&["-g"]) else {
        return QuietGuard(false);
    };
    *STTY_SAVED.lock().unwrap() = Some(saved);
    // Keep signal generation on (Ctrl+C still works); reads must not block.
    if stty(&["-echo", "-icanon", "min", "0", "time", "0"]).is_none() {
        return QuietGuard(false);
    }
    QuietGuard(true)
}

fn restore_tty() {
    let saved = STTY_SAVED.lock().map(|mut g| g.take()).unwrap_or(None);
    if let Some(s) = saved {
        stty(&[&s]);
    }
}

/// Makes sure Ctrl+C, SIGTERM and hangups leave the terminal usable instead
/// of stuck on the alternate screen with no cursor or echo.
pub fn guard_terminal() {
    let _ = ctrlc::set_handler(|| {
        restore_tty();
        leave_screen();
        out("\x1b[?25h");
        std::process::exit(130);
    });
}

pub fn print_progress(label: &str, current: usize, total: usize) {
    if total == 0 {
        return;
    }
    const WIDTH: usize = 30;
    let filled = (current * WIDTH / total).min(WIDTH);
    let bar = style::bar(&"█".repeat(filled)) + &style::muted(&"░".repeat(WIDTH - filled));
    out(&format!(
        "\x1b[3;4H\x1b[2K{}  {}  {:3}%",
        style::muted(label),
        bar,
        (current * 100 / total).min(100)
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

/// Fails with a readable message if any of the programs is not on PATH.
pub fn require_tools(names: &[&str]) -> Result<(), String> {
    let missing: Vec<&str> = names.iter().copied().filter(|n| !on_path(n)).collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("{} not found on PATH", missing.join(", ")))
    }
}

fn on_path(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        std::fs::metadata(dir.join(name))
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    })
}
