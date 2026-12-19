//! Playback on Tizen: the app's session talks to the host's AVPlay backend through the safe
//! `crate::tizen::TizenPlayer` seam. The preview constructors keep the headless OSD snapshots
//! and the shared session code working without a TV player.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use rune::NativeSurface;

use crate::tizen::TizenPlayer;

/// The colour facts the OSD's stats sheet shows; AVPlay will report these in a later slice.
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
    backend: Option<Box<dyn TizenPlayer>>,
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
            backend: None,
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

    fn from_backend(backend: Box<dyn TizenPlayer>) -> Player {
        Player {
            surface: NativeSurface::new(),
            backend: Some(backend),
            preview_position: None,
            paused: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            volume: AtomicU64::new(1.0f64.to_bits()),
            rate: AtomicU64::new(1.0f64.to_bits()),
            duration: AtomicI64::new(0),
            buffering: AtomicU64::new(100),
            ended: AtomicBool::new(false),
            error: Mutex::new(None),
        }
    }

    fn backend_error() -> String {
        "AVPlay playback is not wired on Tizen yet.".to_string()
    }

    pub fn start(
        url: &str,
        surface: NativeSurface,
        waker: Option<rune::Waker>,
    ) -> Result<Player, String> {
        Self::start_at_with_audio(url, surface, waker, None, AudioOutput::Decoded)
            .map(|started| started.player)
    }

    pub fn start_with_audio(
        url: &str,
        surface: NativeSurface,
        waker: Option<rune::Waker>,
        audio: AudioOutput,
    ) -> Result<Player, String> {
        Self::start_at_with_audio(url, surface, waker, None, audio).map(|started| started.player)
    }

    pub fn start_at(
        url: &str,
        surface: NativeSurface,
        waker: Option<rune::Waker>,
        start_ms: Option<i64>,
    ) -> Result<Started, String> {
        Self::start_at_with_audio(url, surface, waker, start_ms, AudioOutput::Decoded)
    }

    pub fn start_at_with_audio(
        url: &str,
        _surface: NativeSurface,
        waker: Option<rune::Waker>,
        start_ms: Option<i64>,
        audio: AudioOutput,
    ) -> Result<Started, String> {
        let backend = crate::tizen::player_backend().ok_or_else(Self::backend_error)?;
        let (player, started_ms) =
            backend.start(url, start_ms, audio == AudioOutput::Passthrough, waker)?;
        Ok(Started {
            player: Player::from_backend(player),
            started_ms,
        })
    }

    pub fn start_audio(url: &str) -> Result<Player, String> {
        let backend = crate::tizen::player_backend().ok_or_else(Self::backend_error)?;
        let player = backend.start_audio(url)?;
        Ok(Player::from_backend(player))
    }

    pub fn surface(&self) -> &NativeSurface {
        &self.surface
    }

    pub fn position_ms(&self) -> i64 {
        if let Some(backend) = &self.backend {
            return backend.position_ms().max(0);
        }
        self.preview_position.unwrap_or(0)
    }

    pub fn duration_ms(&self) -> Option<i64> {
        if let Some(backend) = &self.backend {
            return backend.duration_ms();
        }
        let duration = self.duration.load(Ordering::Relaxed);
        (duration > 0).then_some(duration)
    }

    pub fn audio_tracks(&self) -> (i32, i32) {
        self.backend
            .as_ref()
            .map_or((1, 1), |backend| backend.audio_tracks())
    }

    pub fn set_rate(&self, rate: f64) {
        if !rate.is_finite() || rate <= 0.0 {
            return;
        }
        self.rate.store(rate.to_bits(), Ordering::Relaxed);
        if let Some(backend) = &self.backend {
            backend.set_rate(rate);
        }
    }

    pub fn select_audio(&self, ordinal: i32) {
        if let Some(backend) = &self.backend {
            backend.select_audio(ordinal);
        }
    }

    pub fn is_muted(&self) -> bool {
        self.backend.as_ref().map_or_else(
            || self.muted.load(Ordering::Relaxed),
            |backend| backend.is_muted(),
        )
    }

    pub fn toggle_mute(&self) {
        if let Some(backend) = &self.backend {
            backend.set_muted(!backend.is_muted());
            return;
        }
        let next = !self.muted.load(Ordering::Relaxed);
        self.muted.store(next, Ordering::Relaxed);
    }

    pub fn set_volume(&self, volume: f64) {
        if !volume.is_finite() {
            return;
        }
        let volume = volume.clamp(0.0, 1.0);
        self.volume.store(volume.to_bits(), Ordering::Relaxed);
        if let Some(backend) = &self.backend {
            backend.set_volume(volume);
        }
    }

    pub fn volume(&self) -> f64 {
        self.backend.as_ref().map_or_else(
            || f64::from_bits(self.volume.load(Ordering::Relaxed)),
            |b| b.volume(),
        )
    }

    pub fn set_downmix(&self, _on: bool) {}

    pub fn set_audio_delay(&self, _ms: i64) {}

    pub fn set_audio_dynamics(&self, _mode: &str) {}

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
        if let Some(backend) = &self.backend {
            backend.set_paused(paused);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.backend.as_ref().map_or_else(
            || self.paused.load(Ordering::Relaxed),
            |backend| backend.is_paused(),
        )
    }

    pub fn seek_ms(&self, position_ms: i64) {
        self.ended.store(false, Ordering::Relaxed);
        if let Some(backend) = &self.backend {
            backend.seek_ms(position_ms.max(0));
        }
    }

    pub fn seek_and_confirm(&self, position_ms: i64) -> Result<(), String> {
        self.seek_ms(position_ms);
        Ok(())
    }

    pub fn has_ended(&self) -> bool {
        self.backend.as_ref().map_or_else(
            || self.ended.load(Ordering::Relaxed),
            |backend| backend.has_ended(),
        )
    }

    pub fn preview_buffering(&mut self, percent: u32) {
        self.buffering.store(percent as u64, Ordering::Relaxed);
    }

    pub fn buffering(&self) -> Option<u32> {
        if let Some(backend) = &self.backend {
            return backend.buffering();
        }
        let percent = self.buffering.load(Ordering::Relaxed);
        (percent < 100).then_some(percent as u32)
    }

    pub fn error(&self) -> Option<String> {
        if let Some(backend) = &self.backend {
            return backend.error();
        }
        self.error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    pub fn stop(&self) {
        self.ended.store(true, Ordering::Relaxed);
        self.paused.store(true, Ordering::Relaxed);
        if let Some(backend) = &self.backend {
            backend.stop();
        }
    }

    pub fn stop_async(self) {
        self.stop();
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
