use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use kame_node::NodeError;

/// An error with the HTTP status it should produce.
#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub message: String,
    pub(crate) silence: Option<Silence>,
}

/// Why another server gave no answer at all, unlike one that refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Silence {
    /// It cannot have seen the request.
    NotConnected,
    /// The connection broke or took too long, so it may have done what was asked.
    NoAnswer,
}

pub type Result<T, E = AppError> = std::result::Result<T, E>;

impl AppError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self { status, message: message.into(), silence: None }
    }
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    pub fn not_found(what: &str, id: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, format!("{what} not found: {id}"))
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }
    pub(crate) fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!(%error, "internal error");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for AppError {}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.status, Json(kame_protocol::ApiError { error: self.message })).into_response()
    }
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        match error.as_database_error() {
            Some(e) if e.is_unique_violation() => Self::conflict("already exists"),
            Some(e) if e.is_foreign_key_violation() => {
                Self::conflict("refers to something that does not exist or is still in use")
            }
            _ => Self::internal(error),
        }
    }
}

impl From<NodeError> for AppError {
    fn from(error: NodeError) -> Self {
        let status = match &error {
            NodeError::PermissionDenied(_)
            | NodeError::OutsideProject(_)
            | NodeError::GitInternals
            | NodeError::ComputerUseDisabled(_) => StatusCode::FORBIDDEN,
            NodeError::NotFound(_) => StatusCode::NOT_FOUND,
            NodeError::Invalid(_) | NodeError::NoGui(_) => StatusCode::BAD_REQUEST,
            NodeError::Conflict(_) => StatusCode::CONFLICT,
            NodeError::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            NodeError::NotText => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            NodeError::Git(_) => StatusCode::UNPROCESSABLE_ENTITY,
            NodeError::Unsupported(_) => StatusCode::NOT_IMPLEMENTED,
            NodeError::ComputerUse(_) => StatusCode::BAD_GATEWAY,
            NodeError::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                StatusCode::FORBIDDEN
            }
            NodeError::Io(_) => return Self::internal(error),
        };
        Self::new(status, error.to_string())
    }
}
