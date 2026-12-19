use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::domain::{SessionToken, well_formed_session};

pub const SESSION_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MAX_SESSIONS: usize = 16;

#[derive(Default)]
pub struct SessionService {
    live: Mutex<HashMap<[u8; 32], Instant>>,
}

impl SessionService {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<[u8; 32], Instant>> {
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn create(&self, now: Instant) -> Result<SessionToken, getrandom::Error> {
        let token = SessionToken::generate()?;
        let mut live = self.lock();
        if live.len() >= MAX_SESSIONS {
            live.retain(|_, born| now.saturating_duration_since(*born) < SESSION_TTL);
        }
        while live.len() >= MAX_SESSIONS {
            let Some(oldest) = live.iter().min_by_key(|(_, born)| **born).map(|(k, _)| *k) else {
                break;
            };
            live.remove(&oldest);
        }
        live.insert(token.digest(), now);
        Ok(token)
    }

    pub fn remaining(&self, token: &str, now: Instant) -> Option<Duration> {
        if !well_formed_session(token) {
            return None;
        }
        let key = SessionToken::digest_of(token);
        let mut live = self.lock();
        let born = *live.get(&key)?;
        match SESSION_TTL.checked_sub(now.saturating_duration_since(born)) {
            Some(left) if !left.is_zero() => Some(left),
            _ => {
                live.remove(&key);
                None
            }
        }
    }

    pub fn revoke(&self, token: &str) {
        self.lock().remove(&SessionToken::digest_of(token));
    }

    pub fn revoke_others(&self, keep: &str) -> usize {
        let keep = SessionToken::digest_of(keep);
        let mut live = self.lock();
        let before = live.len();
        live.retain(|k, _| *k == keep);
        before - live.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);

    #[test]
    fn create_then_remaining() {
        let svc = SessionService::new();
        let t0 = Instant::now();
        let t = svc.create(t0).unwrap();
        assert_eq!(svc.remaining(t.expose(), t0), Some(SESSION_TTL));
        assert_eq!(
            svc.remaining(t.expose(), t0 + 10 * SEC),
            Some(SESSION_TTL - 10 * SEC)
        );
    }

    #[test]
    fn expires_at_ttl() {
        let svc = SessionService::new();
        let t0 = Instant::now();
        let t = svc.create(t0).unwrap();
        assert_eq!(svc.remaining(t.expose(), t0 + SESSION_TTL - SEC), Some(SEC));
        assert_eq!(svc.remaining(t.expose(), t0 + SESSION_TTL), None);
        assert_eq!(svc.remaining(t.expose(), t0), None);
    }

    #[test]
    fn revoke_kills() {
        let svc = SessionService::new();
        let t0 = Instant::now();
        let t = svc.create(t0).unwrap();
        let other = svc.create(t0).unwrap();
        svc.revoke(t.expose());
        assert_eq!(svc.remaining(t.expose(), t0), None);
        assert!(svc.remaining(other.expose(), t0).is_some());
        svc.revoke("garbage");
    }

    #[test]
    fn revoke_others_keeps_one() {
        let svc = SessionService::new();
        let t0 = Instant::now();
        let keep = svc.create(t0).unwrap();
        let a = svc.create(t0).unwrap();
        let b = svc.create(t0).unwrap();
        assert_eq!(svc.revoke_others(keep.expose()), 2);
        assert!(svc.remaining(keep.expose(), t0).is_some());
        assert_eq!(svc.remaining(a.expose(), t0), None);
        assert_eq!(svc.remaining(b.expose(), t0), None);
        let stranger = SessionToken::generate().unwrap();
        assert_eq!(svc.revoke_others(stranger.expose()), 1);
        assert_eq!(svc.remaining(keep.expose(), t0), None);
    }

    #[test]
    fn unknown_and_malformed_none() {
        let svc = SessionService::new();
        let t0 = Instant::now();
        let stranger = SessionToken::generate().unwrap();
        assert_eq!(svc.remaining(stranger.expose(), t0), None);
        assert_eq!(svc.remaining("", t0), None);
        assert_eq!(svc.remaining("hps_zz", t0), None);
    }

    #[test]
    fn cap_evicts_expired_then_oldest() {
        let svc = SessionService::new();
        let t0 = Instant::now();
        let tokens: Vec<_> = (0..MAX_SESSIONS as u32)
            .map(|i| svc.create(t0 + i * SEC).unwrap())
            .collect();
        let newest = svc.create(t0 + 20 * SEC).unwrap();
        assert_eq!(svc.remaining(tokens[0].expose(), t0 + 20 * SEC), None);
        assert!(svc.remaining(tokens[1].expose(), t0 + 20 * SEC).is_some());
        assert!(svc.remaining(newest.expose(), t0 + 20 * SEC).is_some());
        assert_eq!(svc.lock().len(), MAX_SESSIONS);

        let later = t0 + SESSION_TTL + 30 * SEC;
        let fresh = svc.create(later).unwrap();
        assert!(svc.remaining(fresh.expose(), later).is_some());
        assert_eq!(svc.lock().len(), 1);
    }

    #[test]
    fn poisoned_mutex_recovers() {
        let svc = std::sync::Arc::new(SessionService::new());
        let t0 = Instant::now();
        let t = svc.create(t0).unwrap();
        let s2 = std::sync::Arc::clone(&svc);
        let _ = std::thread::spawn(move || {
            let _guard = s2.live.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(svc.live.is_poisoned());
        assert!(svc.remaining(t.expose(), t0).is_some());
        assert!(svc.create(t0).is_ok());
    }
}
