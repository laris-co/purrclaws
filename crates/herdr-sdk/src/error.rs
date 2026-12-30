use std::path::PathBuf;
use std::time::Duration;

pub type Result<T> = std::result::Result<T, Error>;

/// Why herdr did not do it. The texts are for people, and say what to type where that helps.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// nobody listens at the session's socket
    #[error("herdr session \"{session}\" is not running (start it: {})", start_command(.session))]
    NotRunning { session: String, socket: PathBuf },
    /// connected, but no answer in time
    #[error("herdr session \"{session}\" did not answer {method} within {} ms", .after.as_millis())]
    Timeout { session: String, method: String, after: Duration },
    /// the agent waits at a question of its own: herdr does not type a message into that
    #[error("{0}")]
    Blocked(String),
    /// there is no such pane, tab, workspace or agent (`code` says which: `pane_not_found`, ...)
    #[error("{message}")]
    NotFound { code: String, message: String },
    /// herdr said no for another reason
    #[error("herdr refused {method}: {message} ({code})")]
    Refused { method: String, code: String, message: String },
    /// herdr speaks another version of the protocol, and this call does not exist there or answers something else
    #[error(
        "herdr {version} speaks protocol {protocol}, this program was written for {}: {method} does not work ({detail})",
        crate::PROTOCOL
    )]
    Protocol { version: String, protocol: u32, method: String, detail: String },
    /// an answer that is not what the protocol says
    #[error("herdr answered {method} with something else: {detail}")]
    Answer { method: String, detail: String },
    /// herdr closed the connection without an answer (it is stopping)
    #[error("herdr session \"{session}\" closed the connection")]
    Closed { session: String },
    /// events were lost because they were read too slowly: read the state again ([`crate::Herdr::snapshot`]), then subscribe again
    #[error("herdr dropped events that were not read in time: read its state again and subscribe again")]
    EventsLost,
    /// herdr takes a request of at most 1 MiB
    #[error("{0} bytes are too much for one request to herdr (at most 1 MiB)")]
    TooLong(usize),
    #[error("\"{0}\" is no name for a herdr session: letters, digits, dot, dash and underscore, at most 64")]
    Name(String),
    /// the herdr program could not start a session's server
    #[error("herdr session \"{session}\" did not start: {detail}")]
    Start { session: String, detail: String },
    #[error("herdr's socket: {0}")]
    Io(#[from] std::io::Error),
}

fn start_command(session: &str) -> String {
    if session == crate::DEFAULT { "herdr".into() } else { format!("herdr --session {session}") }
}

impl Error {
    /// No herdr at that socket (any more).
    pub fn is_not_running(&self) -> bool {
        matches!(self, Self::NotRunning { .. } | Self::Closed { .. })
    }

    /// herdr's own error, by its code.
    pub(crate) fn from_herdr(method: &str, code: String, message: String) -> Self {
        match code.as_str() {
            "agent_blocked" => Self::Blocked(message),
            "events_lost" => Self::EventsLost,
            c if c.ends_with("_not_found") => Self::NotFound { code, message },
            _ => Self::Refused { method: method.into(), code, message },
        }
    }
}
