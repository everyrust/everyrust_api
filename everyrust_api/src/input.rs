use axum::{
    Json,
    extract::{FromRequest, FromRequestParts, Path, Request},
    http::request::Parts,
};
use serde::de::DeserializeOwned;
use uuid::Uuid;
use validator::{Validate, ValidationErrors, ValidationErrorsKind};

use crate::{Error, FieldError};

/// The JSON body of a request, after its `#[validate(…)]` rules were checked.
///
/// If the JSON can't be read or a field is not valid, the handler doesn't run.
#[derive(Debug, Clone, Copy)]
pub struct Input<T>(pub T);

impl<T, S> FromRequest<S> for Input<T>
where
    T: DeserializeOwned + Validate,
    S: Send + Sync,
{
    type Rejection = Error;

    async fn from_request(request: Request, state: &S) -> Result<Self, Error> {
        let Json(value) = Json::<T>::from_request(request, state)
            .await
            .map_err(|e| Error::Status(e.status(), e.body_text()))?;
        value.validate()?;
        Ok(Self(value))
    }
}

/// The `{id}` in a path. Something that can't be an id is not found.
#[derive(Debug, Clone, Copy)]
pub struct Id(pub Uuid);

impl<S: Send + Sync> FromRequestParts<S> for Id {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Error> {
        Path::from_request_parts(parts, state)
            .await
            .map(|Path(id)| Self(id))
            .map_err(|_| Error::NotFound)
    }
}

impl From<ValidationErrors> for Error {
    fn from(errors: ValidationErrors) -> Self {
        let mut all = Vec::new();
        flatten("", &errors, &mut all);
        all.sort_by(|a, b| a.field.cmp(&b.field));
        Self::Invalid(all)
    }
}

fn flatten(start: &str, errors: &ValidationErrors, all: &mut Vec<FieldError>) {
    for (field, kind) in errors.errors() {
        let field = if start.is_empty() {
            field.to_string()
        } else {
            format!("{start}.{field}")
        };
        match kind {
            ValidationErrorsKind::Field(errors) => {
                all.extend(errors.iter().map(|e| {
                    FieldError {
                        field: field.clone(),
                        code: e.code.to_string(),
                        message: e
                            .message
                            .as_ref()
                            .map_or_else(|| message(e), ToString::to_string),
                    }
                }));
            }
            ValidationErrorsKind::Struct(errors) => flatten(&field, errors, all),
            ValidationErrorsKind::List(items) => {
                for (i, errors) in items {
                    flatten(&format!("{field}[{i}]"), errors, all);
                }
            }
        }
    }
}

fn message(error: &validator::ValidationError) -> String {
    let limit = |name: &str| error.params.get(name).map(ToString::to_string);
    match (error.code.as_ref(), limit("min"), limit("max")) {
        ("length", Some(min), None) if min == "1" => "can't be empty".to_owned(),
        ("length", Some(min), Some(max)) => format!("needs {min} to {max} characters"),
        ("length", Some(min), None) => format!("needs at least {min} characters"),
        ("length", None, Some(max)) => format!("can have at most {max} characters"),
        ("range", Some(min), Some(max)) => format!("has to be from {min} to {max}"),
        ("range", Some(min), None) => format!("has to be at least {min}"),
        ("range", None, Some(max)) => format!("can be at most {max}"),
        ("email", ..) => "is not an email address".to_owned(),
        ("url", ..) => "is not a URL".to_owned(),
        _ => "is not valid".to_owned(),
    }
}
