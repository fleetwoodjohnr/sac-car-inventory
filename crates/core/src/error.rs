use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

/// Error returned by every operation. Sent to the browser as `{ kind, message, field }`.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{message}")]
    Validation { message: String, field: Option<String> },
    #[error("{0}")]
    NotFound(String),
    /// Someone else changed the record, or the operation conflicts with existing data.
    #[error("{0}")]
    Conflict(String),
    #[error("Sign in to continue.")]
    Unauthorized,
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    TooMany(String),
    /// A remote service failed. `offline` distinguishes "no network" from a bad answer.
    #[error("{message}")]
    Provider { message: String, offline: bool },
    #[error("Database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("File error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Data error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Other(String),
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn invalid(field: &str, message: impl Into<String>) -> Self {
        AppError::Validation { message: message.into(), field: Some(field.to_string()) }
    }
    pub fn msg(message: impl Into<String>) -> Self {
        AppError::Validation { message: message.into(), field: None }
    }
    pub fn not_found(what: &str) -> Self {
        AppError::NotFound(format!("{what} was not found. It may have been deleted."))
    }
    pub fn forbidden() -> Self {
        AppError::Forbidden("Your account isn't allowed to do that. Ask an administrator.".into())
    }
    pub fn offline(message: impl Into<String>) -> Self {
        AppError::Provider { message: message.into(), offline: true }
    }
    pub fn provider(message: impl Into<String>) -> Self {
        AppError::Provider { message: message.into(), offline: false }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            AppError::Validation { .. } => "validation",
            AppError::NotFound(_) => "not_found",
            AppError::Conflict(_) => "conflict",
            AppError::Unauthorized => "unauthorized",
            AppError::Forbidden(_) => "forbidden",
            AppError::TooMany(_) => "too_many",
            AppError::Provider { offline: true, .. } => "offline",
            AppError::Provider { .. } => "provider",
            AppError::Db(_) => "database",
            AppError::Io(_) => "io",
            AppError::Json(_) => "data",
            AppError::Other(_) => "other",
        }
    }
    fn status(&self) -> StatusCode {
        match self {
            AppError::Validation { .. } | AppError::Json(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::Conflict(_) => StatusCode::CONFLICT,
            AppError::Unauthorized => StatusCode::UNAUTHORIZED,
            AppError::Forbidden(_) => StatusCode::FORBIDDEN,
            AppError::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
            AppError::Provider { .. } => StatusCode::BAD_GATEWAY,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
    /// A unique-index violation on the vehicle duplicate guards, said plainly.
    pub fn from_vehicle(e: rusqlite::Error) -> Self {
        let t = e.to_string();
        if t.contains("UNIQUE constraint failed") {
            if t.contains("vehicles.vin") {
                return AppError::Conflict("A vehicle with this VIN is already in inventory.".into());
            }
            if t.contains("vehicles.stock_number") {
                return AppError::Conflict("That stock number is already used by another vehicle.".into());
            }
        }
        AppError::Db(e)
    }
}

impl Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("AppError", 3)?;
        st.serialize_field("kind", self.kind())?;
        let message = match self {
            // Internal details go to the log, not the screen.
            AppError::Db(e) => {
                tracing::error!("database error: {e}");
                "Something went wrong saving or reading your data. Nothing was changed.".to_string()
            }
            AppError::Io(e) => {
                tracing::error!("file error: {e}");
                "A file couldn't be read or written. Check free disk space.".to_string()
            }
            _ => self.to_string(),
        };
        st.serialize_field("message", &message)?;
        let field = match self {
            AppError::Validation { field, .. } => field.clone(),
            _ => None,
        };
        st.serialize_field("field", &field)?;
        st.end()
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.status(), axum::Json(&self)).into_response()
    }
}
