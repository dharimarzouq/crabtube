use std::fmt;

/// Every screen returns `Ok`, one of the two navigation outcomes, or a real
/// error to show the user.
#[derive(Debug)]
pub enum AppError {
    /// Esc: go up one level.
    Back,
    /// Ctrl+C: leave the program.
    Quit,
    /// Anything else, shown without ending the session.
    Msg(String),
}

pub type Result<T> = std::result::Result<T, AppError>;

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Back => f.write_str("back"),
            AppError::Quit => f.write_str("quit"),
            AppError::Msg(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for AppError {}

impl From<String> for AppError {
    fn from(s: String) -> Self {
        AppError::Msg(s)
    }
}

impl From<&str> for AppError {
    fn from(s: &str) -> Self {
        AppError::Msg(s.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Msg(e.to_string())
    }
}

impl From<ureq::Error> for AppError {
    fn from(e: ureq::Error) -> Self {
        AppError::Msg(e.to_string())
    }
}
