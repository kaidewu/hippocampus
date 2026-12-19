use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid hlc {0:?}, expected 13 digits '.' 5 digits")]
pub struct HlcError(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hlc {
    pub ms: u64,
    pub counter: u16,
}

impl Hlc {
    pub const ZERO: Hlc = Hlc { ms: 0, counter: 0 };

    pub fn encode(&self) -> String {
        format!("{:013}.{:05}", self.ms, self.counter)
    }

    pub fn parse(s: &str) -> Result<Hlc, HlcError> {
        let bad = || HlcError(s.to_owned());
        let (ms, counter) = s.split_once('.').ok_or_else(bad)?;
        let digits = |p: &str, n: usize| p.len() == n && p.bytes().all(|b| b.is_ascii_digit());
        if !digits(ms, 13) || !digits(counter, 5) {
            return Err(bad());
        }
        Ok(Hlc {
            ms: ms.parse().map_err(|_| bad())?,
            counter: counter.parse().map_err(|_| bad())?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    pub hlc: Hlc,
    pub device_id: String,
}

pub struct HlcClock {
    last: Mutex<Hlc>,
}

impl HlcClock {
    pub fn new(last: Option<Hlc>) -> Self {
        Self {
            last: Mutex::new(last.unwrap_or(Hlc::ZERO)),
        }
    }

    pub fn tick(&self) -> Hlc {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.tick_at(wall)
    }

    pub fn observe(&self, remote: Hlc) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        *last = (*last).max(remote);
    }

    pub fn tick_at(&self, wall_ms: u64) -> Hlc {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        *last = if wall_ms > last.ms {
            Hlc {
                ms: wall_ms,
                counter: 0,
            }
        } else if last.counter < u16::MAX {
            Hlc {
                ms: last.ms,
                counter: last.counter + 1,
            }
        } else {
            Hlc {
                ms: last.ms + 1,
                counter: 0,
            }
        };
        *last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_encodes_and_parses() {
        assert_eq!(Hlc::ZERO.encode(), "0000000000000.00000");
        assert_eq!(Hlc::parse("0000000000000.00000"), Ok(Hlc::ZERO));
    }

    fn hlc(ms: u64, counter: u16) -> Hlc {
        Hlc { ms, counter }
    }

    #[test]
    fn encode_and_round_trip() {
        assert_eq!(hlc(1, 2).encode(), "0000000000001.00002");
        for h in [hlc(0, 0), hlc(1_765_123_456_789, 65535), hlc(1, 2)] {
            assert_eq!(Hlc::parse(&h.encode()).unwrap(), h);
        }
    }

    #[test]
    fn parse_rejects_bad_input() {
        for s in [
            "",
            "1.2",
            "000000000001.00002",
            "0000000000001.0002",
            "0000000000001.65536",
            "0000000000001-00002",
            "000000000000a.00002",
            "0000000000001.0000a",
            "0000000000001.00002.1",
            "+000000000001.00002",
        ] {
            assert!(Hlc::parse(s).is_err(), "{s}");
        }
        assert!(Hlc::parse("0000000000001.65535").is_ok());
    }

    #[test]
    fn encoded_order_equals_ord() {
        let mut x: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let mut gen_hlc = || {
            hlc(
                next() % 4 * 1_000_000_000_000 + next() % 3,
                (next() % 4) as u16,
            )
        };
        for _ in 0..200 {
            let (a, b) = (gen_hlc(), gen_hlc());
            assert_eq!(a.encode().cmp(&b.encode()), a.cmp(&b), "{a:?} {b:?}");
        }
    }

    #[test]
    fn tick_is_monotonic_across_regression() {
        let clock = HlcClock::new(None);
        let got: Vec<_> = [100, 100, 90, 101].map(|w| clock.tick_at(w)).to_vec();
        assert_eq!(got, [hlc(100, 0), hlc(100, 1), hlc(100, 2), hlc(101, 0)]);
    }

    #[test]
    fn counter_overflow_advances_ms() {
        let clock = HlcClock::new(Some(hlc(500, u16::MAX)));
        assert_eq!(clock.tick_at(500), hlc(501, 0));
    }

    #[test]
    fn new_resumes_from_last() {
        let clock = HlcClock::new(Some(hlc(500, 3)));
        assert_eq!(clock.tick_at(100), hlc(500, 4));
        assert!(clock.tick() > hlc(500, 4));
    }

    #[test]
    fn observe_advances_past_remote() {
        let clock = HlcClock::new(None);
        clock.observe(hlc(500, 7));
        assert!(clock.tick_at(100) > hlc(500, 7));
        clock.observe(hlc(10, 0));
        assert!(clock.tick_at(100) > hlc(500, 8));
    }

    #[test]
    fn stamp_orders_by_hlc_then_device() {
        let stamp = |ms, d: &str| Stamp {
            hlc: hlc(ms, 0),
            device_id: d.to_owned(),
        };
        assert!(stamp(2, "a") > stamp(1, "z"));
        assert!(stamp(1, "b") > stamp(1, "a"));
        assert_eq!(stamp(1, "a"), stamp(1, "a"));
    }
}
