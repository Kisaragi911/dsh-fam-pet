// Preserve the original greeting. Updated DSH clients reply with a tiny,
// strictly typed status packet. The first packet after a pause is a baseline.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::serve;
#[cfg(target_os = "macos")]
pub mod macos;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Snapshot {
    title: Option<String>,
    today: Option<f64>,
    balance: Option<f64>,
    currency: Option<String>,
    signed_out: Option<bool>,
    stale: Option<bool>,
    period: Option<String>,
    percent: Option<u8>,
    running: bool,
    tokens: u64,
    ok: u64,
    fail: u64,
    errors: u64,
    compact: u64,
    end: u64,
    interrupted: bool,
}

#[derive(Default, Clone)]
pub struct Feed(Arc<Mutex<Option<(Instant, Snapshot)>>>);

impl Feed {
    pub fn latest(&self) -> Option<Snapshot> {
        // Background DSH windows poll every five seconds.
        self.0
            .lock()
            .ok()?
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(12))
            .map(|(_, s)| s.clone())
    }
}
