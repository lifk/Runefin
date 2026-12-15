//! Playback on Tizen: Phase 1 embeds the UI first. The AVPlay backend lands in Phase 2; the
//! preview state keeps the OSD snapshots and the shared session code compiling until then.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use rune::NativeSurface;

/// The colour facts the OSD's stats sheet shows; AVPlay will report these in Phase 2.
#[derive(Clone, Copy, Debug, Default)]
pub struct ColourFacts {
    pub transfer: &'static str,
    pub matrix: &'static str,
    pub max_luminance: f32,
    pub min_luminance: f32,
    pub max_cll: u16,
    pub max_fall: u16,
}

/// How the source's audio reaches the output (AVPlay chooses on Tizen).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioOutput {
    #[default]
    Decoded,
    Passthrough,
}

pub struct Started {
    pub player: Player,
    pub started_ms: Option<i64>,
}

pub struct Player {
    surface: NativeSurface,
    preview_position: Option<i64>,
    paused: AtomicBool,
    muted: AtomicBool,
    volume: AtomicU64,
    rate: AtomicU64,
    duration: AtomicI64,
    buffering: AtomicU64,
    ended: AtomicBool,
    error: Mutex<Option<String>>,
}

impl Player {
    /// The OSD snapshot's player: no decoder, but a clock at 42 minutes.
    pub fn preview() -> Player {
        Player {
            surface: NativeSurface::new(),
            preview_position: Some(42 * 60_000),
            paused: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            volume: AtomicU64::new(1.0f64.to_bits()),
            rate: AtomicU64::new(1.0f64.to_bits()),
            duration: AtomicI64::new(42 * 60_000 + 20_000),
            buffering: AtomicU64::new(100),
            ended: AtomicBool::new(false),
            error: Mutex::new(None),
        }
    }

    #[cfg(any(test, debug_assertions))]
    pub fn preview_at(position_ms: i64) -> Player {
        let mut player = Self::preview();
        player.preview_position = Some(position_ms);
        player
    }

    pub fn start(
        _url: &str,
        _surface: NativeSurface,
        _waker: Option<rune::Waker>,
    ) -> Result<Player, String> {
        Err("AVPlay playback is not wired on Tizen yet.".to_string())
    }

    pub fn start_with_audio(
        _url: &str,
        _surface: NativeSurface,
        _waker: Option<rune::Waker>,
        _audio: AudioOutput,
    ) -> Result<Player, String> {
        Err("AVPlay playback is not wired on Tizen yet.".to_string())
    }

    pub fn start_at(
        _url: &str,
        _surface: NativeSurface,
        _waker: Option<rune::Waker>,
        _start_ms: Option<i64>,
    ) -> Result<Started, String> {
        Err("AVPlay playback is not wired on Tizen yet.".to_string())
    }

    pub fn start_at_with_audio(
        _url: &str,
        _surface: NativeSurface,
        _waker: Option<rune::Waker>,
        _start_ms: Option<i64>,
        _audio: AudioOutput,
    ) -> Result<Started, String> {
        Err("AVPlay playback is not wired on Tizen yet.".to_string())
    }

    pub fn start_audio(_url: &str) -> Result<Player, String> {
        Err("AVPlay audio playback is not wired on Tizen yet.".to_string())
    }

    pub fn surface(&self) -> &NativeSurface {
        &self.surface
    }

    pub fn position_ms(&self) -> i64 {
        self.preview_position.unwrap_or(0)
    }

    pub fn duration_ms(&self) -> Option<i64> {
        let duration = self.duration.load(Ordering::Relaxed);
        (duration > 0).then_some(duration)
    }

    pub fn audio_tracks(&self) -> (i32, i32) {
        (1, 1)
    }

    pub fn set_rate(&self, rate: f64) {
        if rate.is_finite() && rate > 0.0 {
            self.rate.store(rate.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn select_audio(&self, _ordinal: i32) {}

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn toggle_mute(&self) {
        let next = !self.muted.load(Ordering::Relaxed);
        self.muted.store(next, Ordering::Relaxed);
    }

    pub fn set_volume(&self, volume: f64) {
        if volume.is_finite() {
            self.volume
                .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    pub fn volume(&self) -> f64 {
        f64::from_bits(self.volume.load(Ordering::Relaxed))
    }

    pub fn set_downmix(&self, _on: bool) {}

    pub fn set_audio_delay(&self, _ms: i64) {}

    pub fn set_audio_dynamics(&self, _mode: &str) {}

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn seek_ms(&self, _position_ms: i64) {
        self.ended.store(false, Ordering::Relaxed);
    }

    pub fn seek_and_confirm(&self, position_ms: i64) -> Result<(), String> {
        self.seek_ms(position_ms);
        Ok(())
    }

    pub fn has_ended(&self) -> bool {
        self.ended.load(Ordering::Relaxed)
    }

    pub fn preview_buffering(&mut self, percent: u32) {
        self.buffering.store(percent as u64, Ordering::Relaxed);
    }

    pub fn buffering(&self) -> Option<u32> {
        let percent = self.buffering.load(Ordering::Relaxed);
        (percent < 100).then_some(percent as u32)
    }

    pub fn error(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    pub fn stop(&self) {
        self.ended.store(true, Ordering::Relaxed);
        self.paused.store(true, Ordering::Relaxed);
    }

    pub fn path_label(&self) -> String {
        "AVPlay".to_string()
    }

    pub fn colour_facts(&self) -> Option<ColourFacts> {
        None
    }

    pub fn frames(&self) -> u64 {
        0
    }

    /// The preview clock's position, so previews can place the OSD.
    pub(crate) fn preview_clock(&self) -> Option<i64> {
        self.preview_position
    }
}
