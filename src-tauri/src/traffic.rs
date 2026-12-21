//! Process-wide traffic counters for the session.
//!
//! Every relay that carries user payload (HTTP proxy, SOCKS5, TUN engine)
//! adds its byte counts here, so the home screen can show one consistent
//! number regardless of the connection mode. Counters only ever grow within
//! a process run; the UI derives bandwidth from the deltas it polls.

use std::sync::atomic::{AtomicU64, Ordering};

/// Bytes sent towards the destination (client → upstream).
static SENT: AtomicU64 = AtomicU64::new(0);
/// Bytes received from the destination (upstream → client).
static RECV: AtomicU64 = AtomicU64::new(0);

pub fn add_sent(bytes: u64) {
    SENT.fetch_add(bytes, Ordering::Relaxed);
}

pub fn add_recv(bytes: u64) {
    RECV.fetch_add(bytes, Ordering::Relaxed);
}

/// (sent, received) totals since process start.
pub fn snapshot() -> (u64, u64) {
    (
        SENT.load(Ordering::Relaxed),
        RECV.load(Ordering::Relaxed),
    )
}
