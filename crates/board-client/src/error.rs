//! Errors as the board says them: `{ error: { code, message, hint? } }` with an HTTP status.

use serde::Deserialize;

#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
#[error("{code}: {message}")]
pub struct BoardError {
    /// HTTP status; 0 for a failure on this side (no network, bad config).
    pub status: u16,
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
}

pub type Result<T> = std::result::Result<T, BoardError>;

impl BoardError {
    pub fn new(status: u16, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self { status, code: code.into(), message: message.into(), hint: None }
    }
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub fn local(code: &str, message: impl Into<String>) -> Self {
        Self::new(0, code, message)
    }
    /// Whether trying the same request again later can succeed.
    pub fn is_transient(&self) -> bool {
        self.status == 0 || self.status == 429 || matches!(self.status, 502..=504)
    }
    /// A conflict the user should see as "someone got there first", not as a failure of the app.
    pub fn is_conflict(&self) -> bool {
        self.status == 409
    }
    /// Parses a board's JSON error body, falling back to the status line.
    pub fn from_body(status: u16, body: &str) -> Self {
        #[derive(Deserialize)]
        struct Envelope {
            error: Inner,
        }
        #[derive(Deserialize)]
        struct Inner {
            #[serde(default)]
            code: String,
            #[serde(default)]
            message: String,
            #[serde(default)]
            hint: Option<String>,
        }
        match serde_json::from_str::<Envelope>(body) {
            Ok(e) => Self {
                status,
                code: if e.error.code.is_empty() { "remote_error".into() } else { e.error.code },
                message: e.error.message,
                hint: e.error.hint,
            },
            Err(_) => Self::new(status, "remote_error", format!("the board answered {status}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_board_error() {
        let e = BoardError::from_body(404, r#"{ "error": { "code": "message_not_found", "message": "message not found: #9999" } }"#);
        assert_eq!(e.code, "message_not_found");
        assert_eq!(e.status, 404);
        let e = BoardError::from_body(502, "<html>bad gateway</html>");
        assert_eq!(e.code, "remote_error");
        assert!(e.is_transient());
    }
}
