//! Application error types separating user-facing messages from log details.

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("storage error ({context}): {detail}")]
    Storage { context: String, detail: String },

    #[error("network error: {0}")]
    Network(String),

    #[error("background task failed: {0}")]
    Background(String),

    #[error("operation cancelled")]
    Cancelled,

    #[error("{0}")]
    Validation(String),

    #[error("{0}")]
    Other(String),
}

impl Error {
    /// Plain-language message safe to show in the UI without technical details.
    /// Full technical details remain in `Display` for the log file.
    pub fn user_message(&self) -> String {
        match self {
            Error::Config(_) => "The settings could not be read. Open the log for details.".into(),
            Error::Storage { .. } => {
                "Could not read or save data. Open the log for details.".into()
            }
            Error::Network(_) => {
                "Could not reach the server. Check your connection, then try again.".into()
            }
            Error::Background(_) | Error::Other(_) => {
                "Something went wrong. Open the log for details.".into()
            }
            Error::Cancelled => "The operation was cancelled.".into(),
            Error::Validation(msg) => msg.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn user_messages_hide_details() {
        let cases = [
            (
                Error::Config("/Users/alice/secret/settings.toml: parse error at line 3".into()),
                "secret/settings.toml",
            ),
            (
                Error::Storage {
                    context: "notes".into(),
                    detail: "ENOSPC: /var/folders/xyz/notes.json".into(),
                },
                "ENOSPC",
            ),
            (
                Error::Network("tls handshake failed: 127.0.0.1:443".into()),
                "127.0.0.1",
            ),
            (
                Error::Background("panicked at src/worker.rs:42".into()),
                "worker.rs",
            ),
            (
                Error::Other("sqlx::Error(PoolTimedOut)".into()),
                "PoolTimedOut",
            ),
        ];

        for (err, technical_detail) in cases {
            let log_text = err.to_string();
            let ui_text = err.user_message();
            assert!(
                log_text.contains(technical_detail),
                "log text should keep details: {log_text}"
            );
            assert!(
                !ui_text.contains(technical_detail),
                "user message leaked technical detail `{technical_detail}`: {ui_text}"
            );
            assert!(
                !ui_text.trim().is_empty(),
                "user message should not be empty"
            );
        }
    }
}
