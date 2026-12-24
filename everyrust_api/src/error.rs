use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why a request failed. A handler returns it with `?`, and the client gets a [`Problem`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// 400
    #[error("{0}")]
    BadRequest(String),
    /// 401
    #[error("sign in first")]
    Unauthorized,
    /// 403
    #[error("you are not allowed to do this")]
    Forbidden,
    /// 404
    #[error("not found")]
    NotFound,
    /// 409
    #[error("{0}")]
    Conflict(String),
    /// 422
    #[error("some fields are not valid")]
    Invalid(Vec<FieldError>),
    /// 429, with the seconds to wait
    #[error("too many requests")]
    TooManyRequests(u64),
    /// Any other status
    #[error("{1}")]
    Status(StatusCode, String),
    /// 500. The client doesn't see the reason. It is in the log.
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

/// What is wrong with a field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FieldError {
    /// Such as `title`, or `lines[0].amount`.
    pub field: String,
    /// A code for programs, such as `length`.
    pub code: String,
    /// A text for people.
    pub message: String,
}

/// The JSON of every error, as in RFC 9457.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Problem {
    pub status: u16,
    pub title: String,
    pub detail: String,
    /// Only if fields are not valid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<FieldError>,
}

impl Error {
    /// A field that is wrong for a reason that only the app knows.
    pub fn field(field: &str, code: &str, message: &str) -> Self {
        Self::Invalid(vec![FieldError {
            field: field.to_owned(),
            code: code.to_owned(),
            message: message.to_owned(),
        }])
    }

    pub const fn status(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::TooManyRequests(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::Status(status, _) => *status,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        use sqlx::error::ErrorKind;

        match &error {
            sqlx::Error::RowNotFound => return Self::NotFound,
            // The database is too busy. The client can try again.
            sqlx::Error::PoolTimedOut => {
                tracing::error!("no free connection to the database");
                return Self::Status(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "try again in a moment".to_owned(),
                );
            }
            sqlx::Error::Database(e) => match e.kind() {
                ErrorKind::UniqueViolation => {
                    return Self::Conflict("this exists already".to_owned());
                }
                ErrorKind::ForeignKeyViolation => {
                    return Self::Conflict(
                        "this refers to something that doesn't exist, or something still refers to it"
                            .to_owned(),
                    );
                }
                _ => {}
            },
            _ => {}
        }
        Self::Internal(error.into())
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = self.status();
        let detail = if let Self::Internal(error) = &self {
            tracing::error!(error = format!("{error:#}"), "a request failed");
            "something went wrong on our side".to_owned()
        } else {
            self.to_string()
        };
        let retry_after = match self {
            Self::TooManyRequests(seconds) => Some(seconds),
            _ => None,
        };
        let problem = Problem {
            status: status.as_u16(),
            title: status.canonical_reason().unwrap_or("Error").to_owned(),
            detail,
            errors: match self {
                Self::Invalid(errors) => errors,
                _ => Vec::new(),
            },
        };
        let mut response = (status, Json(problem)).into_response();
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        if status == StatusCode::UNAUTHORIZED {
            headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(seconds) = retry_after {
            headers.insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }
}
