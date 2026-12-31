//! Errors answered as `{"error": "..."}`.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use todo_client::ErrorBody;

/// An error response: status and message.
#[derive(Debug)]
pub(super) struct ApiError(StatusCode, String);

impl ApiError {
    /// 400: the request can't be used as is.
    pub(super) fn bad_request(message: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }

    /// 401: no token, or the wrong one.
    pub(super) fn unauthorized() -> Self {
        Self(
            StatusCode::UNAUTHORIZED,
            "missing or wrong bearer token".to_owned(),
        )
    }

    /// 404: no todo with this id.
    pub(super) fn not_found(id: &str) -> Self {
        Self(StatusCode::NOT_FOUND, format!("no todo with id `{id}`"))
    }

    /// The message, without the status.
    pub(super) fn message(&self) -> &str {
        &self.1
    }
}

impl From<todo_store::Error> for ApiError {
    fn from(error: todo_store::Error) -> Self {
        use todo_store::Error as Store;
        match error {
            Store::NotFound(id) => Self::not_found(&id.0),
            Store::DuplicateId(_) => Self(StatusCode::CONFLICT, error.to_string()),
            Store::BadTopic(_) | Store::BadTag(_) => Self::bad_request(error.to_string()),
            Store::NoTopic(_) => Self(StatusCode::NOT_FOUND, error.to_string()),
            Store::Db(_) | Store::Io { .. } => {
                tracing::error!("{error}");
                Self(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "could not read or write the database".to_owned(),
                )
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(ErrorBody { error: self.1 })).into_response()
    }
}
