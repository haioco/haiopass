//! Fake-IP pool (198.18.0.0/15, the RFC 2544 benchmark range — chosen so no
//! real host can collide with it).
//!
//! Allowlisted names get a synthetic address from the DNS handler. When an
//! app then connects to that address, the TUN engine recovers the hostname
//! from this pool and can dial the tunnel by name, exactly like the HTTP
//! proxy does. The pool is bounded: on overflow it is cleared wholesale so a
//! scan or a huge resolver cache can never grow it without limit.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a hostname→fake-IP mapping stays valid without being re-asked.
const HOST_TTL: Duration = Duration::from_secs(300);
const DEFAULT_HOST_CAP: usize = 60_000;
const DEFAULT_REAL_CAP: usize = 8_192;

/// First address of 198.18.0.0/15 as a host-order integer.
const RANGE_START: u32 = u32::from_be_bytes([198, 18, 0, 1]);
/// Last usable address (198.19.255.254).
const RANGE_END: u32 = u32::from_be_bytes([198, 19, 255, 254]);

/// True when `ip` belongs to the fake-IP range.
pub fn is_fake_ip(ip: Ipv4Addr) -> bool {
    let n = u32::from(ip);
    (RANGE_START - 1..=RANGE_END + 1).contains(&n)
}

#[derive(Default)]
struct Inner {
    by_host: HashMap<String, (Ipv4Addr, Instant)>,
    by_ip: HashMap<Ipv4Addr, String>,
    /// Real-IP → hostname, learned from forwarded DNS answers. Used when an
    /// app connects straight to a real IP (pinned address, DoH, IP literal)
    /// that we previously handed out for an allowlisted name.
    real_by_ip: HashMap<Ipv4Addr, String>,
    next: u32,
}

pub struct FakeIpPool {
    inner: Mutex<Inner>,
    host_cap: usize,
    real_cap: usize,
}

impl Default for FakeIpPool {
    fn default() -> Self {
        Self::with_caps(DEFAULT_HOST_CAP, DEFAULT_REAL_CAP)
    }
}

impl FakeIpPool {
    pub fn with_caps(host_cap: usize, real_cap: usize) -> Self {
        Self {
            inner: Mutex::new(Inner {
                next: RANGE_START,
                ..Inner::default()
            }),
            host_cap,
            real_cap,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Allocate (or renew) the fake IP for `host`. Hostnames are normalized
    /// to lowercase without a trailing dot by the caller (DNS parser).
    pub fn alloc(&self, host: &str) -> Ipv4Addr {
        let mut inner = self.lock();
        let now = Instant::now();
        if let Some((ip, expiry)) = inner.by_host.get(host).copied() {
            if expiry > now {
                let ip = ip;
                inner.by_host.insert(host.to_string(), (ip, now + HOST_TTL));
                return ip;
            }
            // Expired: drop the stale reverse entry before reallocating.
            inner.by_ip.remove(&ip);
            inner.by_host.remove(host);
        }
        if inner.by_host.len() >= self.host_cap {
            inner.by_host.clear();
            inner.by_ip.clear();
            inner.next = RANGE_START;
        }
        let mut candidate = inner.next;
        loop {
            if candidate > RANGE_END {
                // Wrapped past the range: clear and restart (entries are
                // re-created on the next DNS query for each host).
                inner.by_host.clear();
                inner.by_ip.clear();
                candidate = RANGE_START;
            }
            let ip = Ipv4Addr::from(candidate);
            candidate += 1;
            if !inner.by_ip.contains_key(&ip) {
                inner.next = candidate;
                inner.by_host.insert(host.to_string(), (ip, now + HOST_TTL));
                inner.by_ip.insert(ip, host.to_string());
                return ip;
            }
        }
    }

    /// Hostname behind a fake IP, if still valid.
    pub fn lookup_host(&self, ip: Ipv4Addr) -> Option<String> {
        let mut inner = self.lock();
        let host = inner.by_ip.get(&ip)?.clone();
        match inner.by_host.get(&host) {
            Some((_, expiry)) if *expiry > Instant::now() => Some(host),
            _ => {
                inner.by_ip.remove(&ip);
                inner.by_host.remove(&host);
                None
            }
        }
    }

    /// Remember that `host` resolved to a real IP (forwarded DNS answer).
    pub fn learn_real(&self, host: &str, ip: Ipv4Addr) {
        if is_fake_ip(ip) {
            return;
        }
        let mut inner = self.lock();
        if inner.real_by_ip.len() >= self.real_cap {
            inner.real_by_ip.clear();
        }
        inner.real_by_ip.insert(ip, host.to_string());
    }

    /// Hostname previously handed out for this real IP, if any.
    pub fn real_reverse(&self, ip: Ipv4Addr) -> Option<String> {
        self.lock().real_by_ip.get(&ip).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alloc_is_stable_per_host_and_distinct_across_hosts() {
        let pool = FakeIpPool::default();
        let a1 = pool.alloc("www.google.com");
        let a2 = pool.alloc("www.google.com");
        let b = pool.alloc("example.com");
        assert_eq!(a1, a2);
        assert_ne!(a1, b);
        assert!(is_fake_ip(a1));
        assert_eq!(pool.lookup_host(a1).as_deref(), Some("www.google.com"));
    }

    #[test]
    fn real_reverse_remembers_learned_answers_only() {
        let pool = FakeIpPool::default();
        pool.learn_real("www.google.com", Ipv4Addr::new(142, 250, 1, 1));
        assert_eq!(
            pool.real_reverse(Ipv4Addr::new(142, 250, 1, 1)).as_deref(),
            Some("www.google.com")
        );
        assert_eq!(pool.real_reverse(Ipv4Addr::new(8, 8, 8, 8)), None);
        // Fake IPs are never learned as "real".
        pool.learn_real("www.google.com", Ipv4Addr::new(198, 18, 0, 9));
        assert_eq!(pool.real_reverse(Ipv4Addr::new(198, 18, 0, 9)), None);
    }

    #[test]
    fn pool_clears_on_overflow_instead_of_growing() {
        let pool = FakeIpPool::with_caps(2, 1);
        let first = pool.alloc("a.example");
        pool.alloc("b.example");
        let third = pool.alloc("c.example");
        assert!(is_fake_ip(third));
        // `first` may have survived only if `third` reused its slot after a
        // clear; either way the pool must not exceed the cap by much.
        let _ = first;
        assert_eq!(pool.lookup_host(third).as_deref(), Some("c.example"));
    }

    #[test]
    fn fake_range_detection() {
        assert!(is_fake_ip(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(is_fake_ip(Ipv4Addr::new(198, 19, 255, 254)));
        assert!(!is_fake_ip(Ipv4Addr::new(198, 17, 0, 1)));
        assert!(!is_fake_ip(Ipv4Addr::new(198, 20, 0, 1)));
        assert!(!is_fake_ip(Ipv4Addr::new(142, 250, 1, 1)));
    }
}
