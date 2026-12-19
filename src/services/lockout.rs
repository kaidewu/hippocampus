use std::future::Future;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const THRESHOLD: u32 = 5;
const BASE: Duration = Duration::from_secs(30);
const CAP: Duration = Duration::from_secs(900);

#[derive(Default)]
struct State {
    failures: u32,
    until: Option<Instant>,
}

#[derive(Default)]
pub struct Lockout {
    state: Mutex<State>,
}

impl Lockout {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn check(&self, now: Instant) -> Result<(), Duration> {
        match self.lock().until {
            Some(until) if until > now => Err(until - now),
            _ => Ok(()),
        }
    }

    pub fn record_failure(&self, now: Instant) {
        let mut s = self.lock();
        s.failures = s.failures.saturating_add(1);
        if s.failures >= THRESHOLD {
            let doublings = (s.failures - THRESHOLD).min(16);
            s.until = Some(now + (BASE * 2u32.pow(doublings)).min(CAP));
        }
    }

    pub fn record_success(&self) {
        *self.lock() = State::default();
    }

    /// Runs `verify` only when not locked. `Ok(Ok(true))` resets, `Ok(Ok(false))` counts a failure.
    pub async fn run<F, Fut, E>(&self, now: Instant, verify: F) -> Result<Result<bool, E>, Duration>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<bool, E>>,
    {
        self.check(now)?;
        let outcome = verify().await;
        match outcome {
            Ok(true) => self.record_success(),
            Ok(false) => self.record_failure(now),
            Err(_) => {}
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn four_failures_open_fifth_locks_thirty() {
        let l = Lockout::new();
        let t0 = Instant::now();
        for _ in 0..4 {
            l.record_failure(t0);
            assert!(l.check(t0).is_ok());
        }
        l.record_failure(t0);
        assert_eq!(l.check(t0), Err(secs(30)));
        assert!(l.check(t0 + secs(30)).is_ok());
    }

    #[test]
    fn success_resets_counter() {
        let l = Lockout::new();
        let t0 = Instant::now();
        for _ in 0..4 {
            l.record_failure(t0);
        }
        l.record_success();
        l.record_failure(t0);
        assert!(l.check(t0).is_ok());
    }

    #[test]
    fn lock_grows_and_caps() {
        let l = Lockout::new();
        let mut now = Instant::now();
        for _ in 0..5 {
            l.record_failure(now);
        }
        for expected in [30, 60, 120, 240, 480, 900, 900, 900] {
            assert_eq!(l.check(now), Err(secs(expected)));
            now += secs(expected);
            assert!(l.check(now).is_ok());
            l.record_failure(now);
        }
    }

    #[tokio::test]
    async fn locked_check_never_calls_verifier() {
        let l = Lockout::new();
        let t0 = Instant::now();
        let calls = AtomicU32::new(0);
        let verify = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, ()>(false)
        };
        for _ in 0..5 {
            assert!(matches!(l.run(t0, verify).await, Ok(Ok(false))));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 5);
        assert_eq!(l.run(t0, verify).await.unwrap_err(), secs(30));
        assert_eq!(calls.load(Ordering::SeqCst), 5);
        assert!(matches!(l.run(t0 + secs(31), verify).await, Ok(Ok(false))));
        assert_eq!(calls.load(Ordering::SeqCst), 6);
    }

    #[tokio::test]
    async fn verifier_error_does_not_count() {
        let l = Lockout::new();
        let t0 = Instant::now();
        for _ in 0..10 {
            assert!(matches!(
                l.run(t0, || async { Err::<bool, _>(()) }).await,
                Ok(Err(()))
            ));
        }
        assert!(l.check(t0).is_ok());
    }
}
