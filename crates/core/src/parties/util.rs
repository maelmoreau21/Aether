use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const MAX_CHAT_LENGTH: usize = 500;
pub(super) const MAX_PARTY_NAME: usize = 120;
/// Largest message a member's socket may send, and how many are handled per second
/// (every one is broadcast to the room, most are written to the database).
pub(super) const MAX_SOCKET_MESSAGE_BYTES: usize = 16 * 1024;
pub(super) const MAX_EVENTS_PER_SECOND: u32 = 40;
pub(super) const MAX_STORED_MESSAGES: usize = 100;
pub(super) const BROADCAST_CAPACITY: usize = 128;
pub(super) const DEFAULT_INVITE_EXPIRY_SECONDS: i64 = 86400; // 24 hours
/// Bounds of a client-chosen invite lifetime (also keeps `now + lifetime` from overflowing).
pub(super) const MIN_INVITE_EXPIRY_SECONDS: i64 = 60;
pub(super) const MAX_INVITE_EXPIRY_SECONDS: i64 = 7 * 86400;

/// How long the room waits for a member who is loading before going on without them, and for
/// everyone to load the next title before starting it.
pub(super) const LOADING_PATIENCE: std::time::Duration = std::time::Duration::from_secs(20);
/// How long a host may be disconnected (reload, network change) before someone else takes over.
pub(super) const HOST_ABSENCE: std::time::Duration = std::time::Duration::from_secs(45);
/// Countdown before the next title starts by itself.
pub(super) const AUTO_START_COUNTDOWN_S: u32 = 3;
/// No title is longer than a week: keeps a client from storing an absurd position.
const MAX_POSITION_S: f64 = 7.0 * 86_400.0;

/// A position sent by a client, made usable.
pub(super) fn valid_position(position: f64) -> f64 {
    if position.is_finite() {
        position.clamp(0.0, MAX_POSITION_S)
    } else {
        0.0
    }
}

/// A session name as shown to its members: trimmed, printable, bounded.
pub(super) fn party_name(raw: &str) -> Option<String> {
    let name: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PARTY_NAME)
        .collect();
    (!name.is_empty()).then_some(name)
}

#[inline]
pub(super) fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[inline]
pub(super) fn current_epoch_s() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
