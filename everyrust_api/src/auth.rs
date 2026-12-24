//! Passwords and tokens. The app decides what to do with them, in `src/auth.rs`.

use std::sync::LazyLock;

use anyhow::{Context, anyhow};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::http::{HeaderMap, header};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::Result;

/// A hash takes 19 MB of memory and a whole core on purpose. Many at once would take all of
/// both, so the others wait.
static HASHES: LazyLock<Semaphore> = LazyLock::new(|| {
    Semaphore::new(std::thread::available_parallelism().map_or(2, std::num::NonZero::get))
});

async fn hashing<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    let _permit = HASHES.acquire().await.context("the app stops")?;
    Ok(tokio::task::spawn_blocking(work)
        .await
        .context("could not hash a password")?)
}

/// Makes what the database keeps instead of a password, with Argon2id.
pub async fn hash_password(password: String) -> Result<String> {
    let hash = hashing(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
    })
    .await?;
    Ok(hash.map_err(|e| anyhow!("could not hash a password: {e}"))?)
}

/// Whether the password is right.
///
/// If there is no such user, call it with `None`. It then takes as long as with a wrong
/// password, so nobody can find out who has an account.
pub async fn verify_password(password: String, hash: Option<String>) -> Result<bool> {
    static NOBODY: LazyLock<String> = LazyLock::new(|| {
        Argon2::default()
            .hash_password(b"nobody")
            .map(|hash| hash.to_string())
            .unwrap_or_default()
    });
    hashing(move || {
        let known = hash.is_some();
        let hash = hash.unwrap_or_else(|| NOBODY.clone());
        let right = PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        });
        known && right
    })
    .await
}

/// A new secret that nobody can guess: the token for the client, and the digest for the
/// database. Whoever reads the database can't use the digest to sign in.
pub fn new_token() -> Result<(String, Vec<u8>)> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random numbers: {e}"))?;
    let token = BASE64_URL_SAFE_NO_PAD.encode(bytes);
    let digest = digest(&token);
    Ok((token, digest))
}

/// The digest to look for in the database.
pub fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// The token in `Authorization: Bearer …`.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|token| !token.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_right_password_works() {
        let hash = hash_password("correct horse".to_owned()).await.unwrap();
        assert!(hash.starts_with("$argon2id$"));
        let check = |password: &str, hash| verify_password(password.to_owned(), hash);
        assert!(check("correct horse", Some(hash.clone())).await.unwrap());
        assert!(!check("wrong horse", Some(hash)).await.unwrap());
        assert!(!check("nobody", None).await.unwrap());
        assert!(!check("x", Some("not a hash".to_owned())).await.unwrap());
    }

    #[test]
    fn tokens_are_different_and_have_a_digest() {
        let (a, digest_a) = new_token().unwrap();
        let (b, _) = new_token().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
        assert_eq!(digest(&a), digest_a);
    }

    #[test]
    fn reads_the_header() {
        let read = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::AUTHORIZATION, value.parse().unwrap());
            bearer(&headers).map(ToOwned::to_owned)
        };
        assert_eq!(read("Bearer abc").as_deref(), Some("abc"));
        assert_eq!(read("bearer abc").as_deref(), Some("abc"));
        assert_eq!(read("Basic abc"), None);
        assert_eq!(read("Bearer "), None);
    }
}
