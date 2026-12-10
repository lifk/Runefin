//! Audio analysis on the web: the browser decodes for playback, not for the app's own scans.
//! The types keep the subtitle-sync and loudness paths compiling and failing honestly.

use std::sync::atomic::{AtomicBool, AtomicU64};

/// The native probe's sample rate; analysis code divides by it.
pub const RATE: u32 = 48_000;

pub struct Window {
    pub samples: Vec<i16>,
    /// Where the first sample sits in the item, in milliseconds.
    pub start_ms: i64,
}

pub fn sample(
    _url: &str,
    _start_ms: i64,
    _seconds: u32,
    _track: Option<i32>,
    _progress: &AtomicU64,
    _cancelled: &AtomicBool,
) -> Result<Window, String> {
    Err("Audio analysis needs the native decoder.".to_string())
}
