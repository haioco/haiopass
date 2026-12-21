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
/// Counters reported by the privileged TUN helper. In TUN mode the engine
/// runs in a separate (root) process whose atomics this process cannot see,
/// so the helper sends its totals over the control socket.
static REMOTE_SENT: AtomicU64 = AtomicU64::new(0);
static REMOTE_RECV: AtomicU64 = AtomicU64::new(0);

pub fn add_sent(bytes: u64) {
    SENT.fetch_add(bytes, Ordering::Relaxed);
}

pub fn add_recv(bytes: u64) {
    RECV.fetch_add(bytes, Ordering::Relaxed);
}

/// Replace the helper-process totals last reported over the socket.
pub fn set_remote(sent: u64, recv: u64) {
    REMOTE_SENT.store(sent, Ordering::Relaxed);
    REMOTE_RECV.store(recv, Ordering::Relaxed);
}

/// (sent, received) totals since process start, including the helper's
/// counters when a TUN helper is connected.
pub fn snapshot() -> (u64, u64) {
    (
        SENT.load(Ordering::Relaxed) + REMOTE_SENT.load(Ordering::Relaxed),
        RECV.load(Ordering::Relaxed) + REMOTE_RECV.load(Ordering::Relaxed),
    )
}
