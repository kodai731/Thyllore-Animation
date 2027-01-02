use std::time::Instant;

/// What a request waiting for the generation server has seen of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerWait {
    /// When the server last answered that it is not ready, or last failed to answer.
    pub last_status_check: Option<Instant>,
    /// Since when no status check has reached the server.
    pub unreachable_since: Option<Instant>,
}
