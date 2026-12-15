//! Private folders: what is inside them stays out of the results (names,
//! content and previews) until unlocked with Windows Hello or a PIN. The
//! lock comes back 5 minutes after unlocking, or when Scovo is closed.
//! The PIN is stored only as a salted, slow hash.

use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

const OPEN_FOR: Duration = Duration::from_secs(300);
const ROUNDS: u32 = 200_000;

static UNLOCKED: Mutex<Option<Instant>> = Mutex::new(None);

pub fn unlocked() -> bool {
    UNLOCKED.lock().is_some_and(|t| t.elapsed() < OPEN_FOR)
}

pub fn unlock() {
    *UNLOCKED.lock() = Some(Instant::now());
}

pub fn lock() {
    *UNLOCKED.lock() = None;
}

/// True if `path` is one of `folders` or inside one (any letter case).
pub fn is_private(path: &str, folders: &[String]) -> bool {
    let p = path.to_lowercase().replace('/', "\\");
    folders.iter().any(|f| {
        let f = f.trim_end_matches(['\\', '/']).to_lowercase().replace('/', "\\");
        !f.is_empty() && (p == f || (p.starts_with(&f) && p.as_bytes().get(f.len()) == Some(&b'\\')))
    })
}

fn derive(pin: &str, salt: &str) -> String {
    let mut h: [u8; 32] = Sha256::digest(format!("{salt}:{pin}").as_bytes()).into();
    for _ in 0..ROUNDS {
        let mut d = Sha256::new();
        d.update(h);
        d.update(salt.as_bytes());
        h = d.finalize().into();
    }
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// "salt$hash" for the settings file.
pub fn hash_pin(pin: &str) -> String {
    let seed = format!("{:?}{}", Instant::now(), std::process::id());
    let salt: String = Sha256::digest(format!("{seed}{}", crate::recent::now_secs()).as_bytes())[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("{salt}${}", derive(pin, &salt))
}

pub fn check_pin(pin: &str, stored: &str) -> bool {
    let Some((salt, hash)) = stored.split_once('$') else { return false };
    // Same time whatever matches, so the time taken says nothing.
    let got = derive(pin, salt);
    got.len() == hash.len() && got.bytes().zip(hash.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_and_pin() {
        let f = vec!["C:\\Users\\Io\\Privato".to_string()];
        assert!(is_private("c:\\users\\io\\privato\\diario.txt", &f));
        assert!(is_private("C:\\Users\\Io\\Privato", &f));
        assert!(!is_private("C:\\Users\\Io\\Privato2\\x.txt", &f));
        assert!(!is_private("C:\\Users\\Io\\Documenti", &f));
        let h = hash_pin("2468");
        assert!(check_pin("2468", &h));
        assert!(!check_pin("1357", &h));
        assert_ne!(hash_pin("2468"), h, "new salt each time");
        assert!(!unlocked());
        unlock();
        assert!(unlocked());
        lock();
        assert!(!unlocked());
    }
}
