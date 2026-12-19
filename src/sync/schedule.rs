use std::time::{Duration, Instant};

use crate::schemas::SyncErrorKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncTiming {
    pub debounce: Duration,
    pub max_delay: Duration,
    pub pull_every: Duration,
    pub backoff_base: Duration,
    pub backoff_cap: Duration,
    pub poll: Duration,
}

impl Default for SyncTiming {
    fn default() -> Self {
        Self {
            debounce: Duration::from_secs(2),
            max_delay: Duration::from_secs(30),
            pull_every: Duration::from_secs(60),
            backoff_base: Duration::from_secs(5),
            backoff_cap: Duration::from_secs(300),
            poll: Duration::from_millis(500),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Due {
    pub push: bool,
    pub pull: bool,
}

pub fn backoff(failures: u32, base: Duration, cap: Duration) -> Duration {
    let doublings = failures.saturating_sub(1).min(30);
    base.saturating_mul(1 << doublings).min(cap)
}

#[derive(Debug)]
pub struct Schedule {
    timing: SyncTiming,
    dirty_since: Option<Instant>,
    push_at: Option<Instant>,
    pull_at: Instant,
    failures: u32,
    retry_at: Option<Instant>,
    halted: bool,
}

impl Schedule {
    pub fn new(timing: SyncTiming, now: Instant) -> Self {
        Self {
            timing,
            dirty_since: None,
            push_at: None,
            pull_at: now,
            failures: 0,
            retry_at: None,
            halted: false,
        }
    }

    pub fn on_write(&mut self, now: Instant) {
        let since = *self.dirty_since.get_or_insert(now);
        self.push_at = Some((now + self.timing.debounce).min(since + self.timing.max_delay));
    }

    pub fn due(&self, now: Instant) -> Option<Due> {
        if self.halted || self.retry_at.is_some_and(|t| t > now) {
            return None;
        }
        let due = Due {
            push: self.push_at.is_some_and(|t| t <= now),
            pull: self.pull_at <= now,
        };
        (due.push || due.pull).then_some(due)
    }

    pub fn on_success(&mut self, now: Instant, pushed: bool) {
        self.failures = 0;
        self.retry_at = None;
        if pushed {
            self.push_at = None;
            self.dirty_since = None;
        }
        self.pull_at = now + self.timing.pull_every;
    }

    pub fn on_failure(&mut self, now: Instant, kind: SyncErrorKind) {
        self.failures = self.failures.saturating_add(1);
        let wait = backoff(
            self.failures,
            self.timing.backoff_base,
            self.timing.backoff_cap,
        );
        self.retry_at = Some(now + wait);
        if kind == SyncErrorKind::Unauthorized {
            self.halted = true;
        }
    }

    pub fn on_forced(&mut self) {
        self.halted = false;
        self.retry_at = None;
    }

    pub fn halted(&self) -> bool {
        self.halted
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        if self.halted {
            return None;
        }
        let next = self.push_at.map_or(self.pull_at, |p| p.min(self.pull_at));
        Some(self.retry_at.map_or(next, |r| next.max(r)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn timing() -> SyncTiming {
        SyncTiming::default()
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn pull_on_start() {
        let t0 = Instant::now();
        let s = Schedule::new(timing(), t0);
        assert_eq!(
            s.due(t0),
            Some(Due {
                push: false,
                pull: true
            })
        );
    }

    #[test]
    fn debounce_extends() {
        let t0 = Instant::now();
        let mut s = Schedule::new(timing(), t0);
        s.on_success(t0, false);
        s.on_write(t0);
        s.on_write(t0 + secs(1));
        assert_eq!(s.due(t0 + secs(2)), None);
        assert_eq!(
            s.due(t0 + secs(3)),
            Some(Due {
                push: true,
                pull: false
            })
        );
    }

    #[test]
    fn max_delay_caps_debounce() {
        let t0 = Instant::now();
        let mut s = Schedule::new(timing(), t0);
        s.on_success(t0, false);
        for i in 0..40 {
            s.on_write(t0 + secs(i));
        }
        assert_eq!(s.push_at, Some(t0 + secs(30)));
        assert!(s.due(t0 + secs(30)).is_some_and(|d| d.push));
    }

    #[test]
    fn backoff_doubles_and_caps_at_5_min() {
        let got: Vec<u64> = (1..=8)
            .map(|f| backoff(f, secs(5), secs(300)).as_secs())
            .collect();
        assert_eq!(got, [5, 10, 20, 40, 80, 160, 300, 300]);
        assert_eq!(backoff(u32::MAX, secs(5), secs(300)), secs(300));
    }

    #[test]
    fn unauthorized_halts() {
        let t0 = Instant::now();
        let mut s = Schedule::new(timing(), t0);
        s.on_failure(t0, SyncErrorKind::Unauthorized);
        assert!(s.halted());
        assert_eq!(s.due(t0 + secs(1000)), None);
        assert_eq!(s.next_deadline(), None);
        let mut s = Schedule::new(timing(), t0);
        s.on_failure(t0, SyncErrorKind::Unreachable);
        assert!(!s.halted());
    }

    #[test]
    fn forced_clears_halt_and_backoff() {
        let t0 = Instant::now();
        let mut s = Schedule::new(timing(), t0);
        s.on_failure(t0, SyncErrorKind::Unauthorized);
        s.on_forced();
        assert!(!s.halted());
        assert!(s.due(t0 + MS).is_some());
    }

    #[test]
    fn writes_do_not_preempt_backoff() {
        let t0 = Instant::now();
        let mut s = Schedule::new(timing(), t0);
        s.on_success(t0, false);
        s.on_failure(t0, SyncErrorKind::Unreachable);
        s.on_write(t0);
        assert_eq!(s.due(t0 + secs(4)), None);
        assert_eq!(
            s.due(t0 + secs(5)),
            Some(Due {
                push: true,
                pull: false
            })
        );
        assert_eq!(s.next_deadline(), Some(t0 + secs(5)));
    }
}
