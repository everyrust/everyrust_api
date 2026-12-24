use axum::{
    extract::{FromRequestParts, Query},
    http::request::Parts,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::Error;

const MOST: u32 = 100;

/// Which page of a list the client wants: `?page=2&per_page=50`.
#[derive(Debug, Clone, Copy, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Page {
    /// The first page is 1.
    #[serde(default = "first")]
    #[param(minimum = 1, default = 1)]
    page: u32,
    #[serde(default = "usual")]
    #[param(minimum = 1, maximum = 100, default = 20)]
    per_page: u32,
}

const fn first() -> u32 {
    1
}

const fn usual() -> u32 {
    20
}

impl Default for Page {
    fn default() -> Self {
        Self::new(first(), usual())
    }
}

impl Page {
    pub const fn new(page: u32, per_page: u32) -> Self {
        Self { page, per_page }
    }

    pub fn number(self) -> u32 {
        self.page.max(1)
    }

    pub fn per_page(self) -> u32 {
        self.per_page.clamp(1, MOST)
    }

    pub fn offset(self) -> u32 {
        (self.number() - 1).saturating_mul(self.per_page())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Page {
    type Rejection = Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Error> {
        Query::try_from_uri(&parts.uri)
            .map(|Query(page)| page)
            .map_err(|e| Error::BadRequest(e.body_text()))
    }
}

/// A page of a list.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Paged<T> {
    pub data: Vec<T>,
    pub page: u32,
    pub per_page: u32,
    /// How many there are on all pages.
    pub total: i64,
}

impl<T> Paged<T> {
    pub fn new(data: Vec<T>, page: Page, total: i64) -> Self {
        Self {
            data,
            page: page.number(),
            per_page: page.per_page(),
            total,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_pages_are_made_usable() {
        assert_eq!(Page::new(0, 0).offset(), 0);
        assert_eq!(Page::new(0, 0).per_page(), 1);
        assert_eq!(Page::new(3, 1000).per_page(), 100);
        assert_eq!(Page::new(3, 1000).offset(), 200);
        assert_eq!(Page::new(u32::MAX, 100).offset(), u32::MAX);
    }
}
