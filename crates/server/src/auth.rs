//! Passwords, random codes, input validation and rate limits.

use std::{
    collections::HashMap,
    hash::Hash,
    sync::{LazyLock, Mutex},
    time::Instant,
};

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use juicebox_proto::{ApiError, ErrorCode};
use rand::Rng;
use tokio::sync::Semaphore;

/// Each hash uses about 19 MB on purpose. Two at a time keeps a small VPS from running out.
static HASHING: Semaphore = Semaphore::const_new(2);

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, ApiError> {
    let _permit = HASHING.acquire().await.expect("never closed");
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ApiError::new(ErrorCode::Internal, "Something went wrong."))
}

pub async fn hash_password(password: String) -> Result<String, ApiError> {
    blocking(move || hash(&password)).await
}

pub fn hash(password: &str) -> String {
    Argon2::default().hash_password(password.as_bytes()).expect("default parameters are valid").to_string()
}

/// Checks a password. `None` for the hash takes just as long, so response times don't reveal which
/// usernames exist.
pub async fn verify_password(password: String, hash: Option<String>) -> Result<bool, ApiError> {
    static DUMMY: LazyLock<String> = LazyLock::new(|| self::hash("no such user"));
    blocking(move || {
        let known = hash.is_some();
        let hash = hash.unwrap_or_else(|| DUMMY.clone());
        Argon2::default().verify_password(password.as_bytes(), hash.as_str()).is_ok() && known
    })
    .await
}

/// Letters and digits that can't be mistaken for each other when read aloud or typed.
const ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// `len` random characters, 5 bits each.
pub fn random_code(len: usize) -> String {
    let mut rng = rand::rng();
    (0..len).map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char).collect()
}

fn invalid<T>(msg: &str) -> Result<T, ApiError> {
    Err(ApiError::new(ErrorCode::BadRequest, msg))
}

/// Single-line text such as names: trimmed, no control or invisible formatting characters.
pub fn clean_line(text: &str, max: usize, what: &str) -> Result<String, ApiError> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return invalid(&format!("{what} can't be empty."));
    }
    if text.chars().count() > max {
        return invalid(&format!("{what} can be at most {max} characters."));
    }
    Ok(text.to_owned())
}

pub fn clean_username(text: &str) -> Result<String, ApiError> {
    let text = text.trim().to_lowercase();
    let valid =
        text.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'));
    if !(2..=20).contains(&text.len()) || !valid {
        return invalid("Usernames are 2 to 20 characters: letters, numbers, dots, dashes and underscores.");
    }
    Ok(text)
}

/// Turns a name from elsewhere into one that is valid here.
pub fn username_from(text: &str) -> String {
    let name: String = text
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
        .take(20)
        .collect();
    if name.len() < 2 { format!("member{name}") } else { name }
}

pub fn name_from(text: &str) -> String {
    let short: String = text.chars().take(32).collect();
    clean_line(&short, 32, "Your name").unwrap_or_else(|_| "Member".into())
}

pub fn check_password(password: &str) -> Result<(), ApiError> {
    match password.chars().count() {
        0..8 => invalid("Use a password with at least 8 characters."),
        8..=200 => Ok(()),
        _ => invalid("That password is too long."),
    }
}

/// Token bucket per key: `burst` right away, then `per_second` on average.
pub struct Limiter<K> {
    burst: f64,
    per_second: f64,
    buckets: Mutex<HashMap<K, (f64, Instant)>>,
}

impl<K: Hash + Eq> Limiter<K> {
    pub fn new(burst: u32, per_second: f64) -> Self {
        Self { burst: burst.into(), per_second, buckets: Mutex::default() }
    }

    pub fn check(&self, key: K) -> Result<(), ApiError> {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: K, now: Instant) -> Result<(), ApiError> {
        let mut buckets = self.buckets.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let refill = |tokens: f64, at: Instant| {
            (tokens + now.saturating_duration_since(at).as_secs_f64() * self.per_second).min(self.burst)
        };
        // Full buckets carry no information, so drop them before the map can grow.
        if buckets.len() > 1000 {
            buckets.retain(|_, (tokens, at)| refill(*tokens, *at) < self.burst);
        }
        let bucket = buckets.entry(key).or_insert((self.burst, now));
        *bucket = (refill(bucket.0, bucket.1), now);
        if bucket.0 < 1.0 {
            return Err(ApiError::new(
                ErrorCode::RateLimited,
                "That's a bit fast. Wait a moment and try again.",
            ));
        }
        bucket.0 -= 1.0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn passwords_verify() {
        let hash = hash_password("correct horse".into()).await.unwrap();
        assert!(verify_password("correct horse".into(), Some(hash.clone())).await.unwrap());
        assert!(!verify_password("wrong horse".into(), Some(hash)).await.unwrap());
        assert!(!verify_password("no such user".into(), None).await.unwrap());
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_line("  Sam\u{202e}\n ", 32, "Name").unwrap(), "Sam");
        assert!(clean_line("\u{200b}", 32, "Name").is_err());
        assert_eq!(clean_username(" Sam_1 ").unwrap(), "sam_1");
        for bad in ["a", "has space", "ünïcode", "way-too-long-username-here"] {
            assert!(clean_username(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn foreign_names_become_valid_ones() {
        for (from, to) in [
            ("Sam_1", "sam_1"),
            ("ünï", "membern"),
            ("", "member"),
            ("x".repeat(32).as_str(), &"x".repeat(20)),
        ] {
            let name = username_from(from);
            assert_eq!(name, to);
            assert_eq!(clean_username(&name).unwrap(), name);
        }
        assert_eq!(name_from("  Zoë 🍊 "), "Zoë 🍊");
        assert_eq!(name_from("\u{200b}"), "Member");
        assert_eq!(name_from(&"y".repeat(99)).len(), 32);
    }

    #[test]
    fn limiter_refills() {
        let limiter = Limiter::new(2, 1.0);
        let start = Instant::now();
        assert!(limiter.check_at("a", start).is_ok());
        assert!(limiter.check_at("a", start).is_ok());
        assert!(limiter.check_at("a", start).is_err());
        assert!(limiter.check_at("b", start).is_ok());
        assert!(limiter.check_at("a", start + Duration::from_secs(1)).is_ok());
    }

    #[test]
    fn codes_are_unique_enough() {
        let codes: std::collections::HashSet<_> = (0..1000).map(|_| random_code(12)).collect();
        assert_eq!(codes.len(), 1000);
    }
}
