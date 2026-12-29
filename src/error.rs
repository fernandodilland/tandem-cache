use std::fmt;

/// Why a change could not be sent to the server.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// There is no connection to the server at the moment.
    Disconnected,
    /// The server rejected the command or did not reply in time.
    Server(redis::RedisError),
    /// The value could not be converted to JSON.
    Serialize(serde_json::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disconnected => f.write_str("not connected to the server"),
            Self::Server(error) => write!(f, "the server failed: {error}"),
            Self::Serialize(error) => write!(f, "the value cannot be stored: {error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Disconnected => None,
            Self::Server(error) => Some(error),
            Self::Serialize(error) => Some(error),
        }
    }
}

impl From<redis::RedisError> for Error {
    fn from(error: redis::RedisError) -> Self {
        Self::Server(error)
    }
}
