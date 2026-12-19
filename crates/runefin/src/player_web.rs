//! Playback on the web, where the browser owns the decoder.
//!
//! A Jellyfin stream is an `HtmlVideoElement` through Rune's `web-video` target: the element
//! fetches the URL (the token is in it), decodes with the browser's codecs and draws through the
//! same `NativeSurface` every other frame goes through. The session's OSD, seeking and playback
//! reporting above this module are the native ones, so a browser session behaves like a desktop
//! one: position, pause, seek, rate, volume, `Ended` and failures all come from
//! [`rune::Player`].

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

use rune::NativeSurface;
use rune::PlayerState;

/// The colour facts the OSD's stats sheet shows; a browser decoder reports none of them.
#[derive(Clone, Copy, Debug, Default)]
pub struct ColourFacts {
    pub transfer: &'static str,
    pub matrix: &'static str,
    pub max_luminance: f32,
    pub min_luminance: f32,
    pub max_cll: u16,
    pub max_fall: u16,
}

/// How the source's audio reaches the output (the browser decides on the web).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioOutput {
    #[default]
    Decoded,
    Passthrough,
}

/// A Jellyfin transcode arrives as HLS (`master.m3u8`), which an `HtmlVideoElement` cannot play
/// without a streaming library. The same transcode is available as one progressive MP4; keep the
/// server's parameters, swap the path and the container, and start where the session asked.
#[cfg(target_arch = "wasm32")]
pub(crate) fn browser_url(url: &str, start_ms: i64) -> String {
    let Some((path, query)) = url.split_once('?') else {
        return url.to_string();
    };
    if !path.to_ascii_lowercase().ends_with("/master.m3u8") {
        return url.to_string();
    }
    let Some((prefix, _)) = path.rsplit_once('/') else {
        return url.to_string();
    };
    let mut params: Vec<String> = query
        .split('&')
        .filter(|param| !param.is_empty())
        .filter(|param| {
            let name = param.split('=').next().unwrap_or("").to_ascii_lowercase();
            name != "segmentcontainer"
                && name != "transcodingprotocol"
                && name != "transcodingcontainer"
        })
        .map(str::to_string)
        .collect();
    if !params
        .iter()
        .any(|param| param.to_ascii_lowercase().starts_with("static="))
    {
        params.push("static=false".to_string());
    }
    params.push("container=mp4".to_string());
    params.push("transcodingContainer=mp4".to_string());
    params.push("transcodingProtocol=http".to_string());
    if start_ms > 0
        && !params
            .iter()
            .any(|param| param.to_ascii_lowercase().starts_with("starttimeticks="))
    {
        params.push(format!(
            "StartTimeTicks={}",
            start_ms.saturating_mul(10_000)
        ));
    }
    format!("{prefix}/stream?{}", params.join("&"))
}

pub struct Started {
    pub player: Player,
    pub started_ms: Option<i64>,
}

pub struct Player {
    /// `None` for the OSD previews (`--snap`-style scenes), which have no decoder.
    clip: Option<rune::Player>,
    /// The surface the clip draws into. Previews own an empty one.
    surface: NativeSurface,
    /// A preview's clock, in milliseconds; `None` for a real clip.
    preview_position: Option<i64>,
    /// Preview/demo state; a real clip answers from its element.
    paused: AtomicBool,
    muted: AtomicBool,
    volume: AtomicU64,
    rate: AtomicU64,
    /// A preview's duration and buffering.
    duration: AtomicI64,
    buffering: AtomicU64,
    ended: AtomicBool,
    error: Mutex<Option<String>>,
}

impl Player {
    /// The OSD snapshot's player: no decoder, but a clock at 42 minutes.
    pub fn preview() -> Player {
        Player {
            clip: None,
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
        url: &str,
        _surface: NativeSurface,
        waker: Option<rune::Waker>,
    ) -> Result<Player, String> {
        Self::start_at_with_audio(url, NativeSurface::new(), waker, None, AudioOutput::Decoded)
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
        _audio: AudioOutput,
    ) -> Result<Started, String> {
        // A video element starts muted for the platform's autoplay rules; the app's own volume
        // and mute state are applied next, so open it unmuted at full gain.
        let clip = rune::Player::url(url);
        clip.set_muted(false);
        clip.set_volume(1.0);
        if let Some(waker) = waker {
            clip.set_waker(waker);
        }
        let requested = start_ms.unwrap_or(0).max(0);
        clip.play();

        // Wait for the element to read the media's facts (or refuse the codec), so the caller
        // can retry a direct play through the server's transcoder the way it does natively.
        // Only task work can wait without stopping the page; the synchronous fallback starts the
        // element and lets `error` report a late failure instead of spinning here for six seconds.
        if rune::task::can_wait() {
            let deadline = rune::time::Instant::now() + Duration::from_secs(6);
            while rune::time::Instant::now() < deadline {
                match clip.state() {
                    PlayerState::Failed(message) => return Err(message),
                    PlayerState::Loading => rune::task::sleep(Duration::from_millis(25)),
                    _ => break,
                }
            }
            if let PlayerState::Failed(message) = clip.state() {
                return Err(message);
            }
        }
        // Seek after the element knows its media: a `currentTime` set before metadata is
        // dropped by every browser, and a direct play that resumes would start from zero.
        if requested > 0 {
            clip.seek(requested as f64 / 1000.0);
        }
        let started_ms = (clip.time() * 1000.0).round() as i64;
        let player = Player {
            surface: clip.surface().clone(),
            clip: Some(clip),
            preview_position: None,
            paused: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            volume: AtomicU64::new(1.0f64.to_bits()),
            rate: AtomicU64::new(1.0f64.to_bits()),
            duration: AtomicI64::new(0),
            buffering: AtomicU64::new(100),
            ended: AtomicBool::new(false),
            error: Mutex::new(None),
        };
        Ok(Started {
            player,
            started_ms: Some(started_ms),
        })
    }

    /// Music: an audio-only element. The surface is never drawn.
    pub fn start_audio(url: &str) -> Result<Player, String> {
        let clip = rune::Player::audio(url);
        clip.set_muted(false);
        clip.play();
        Ok(Player {
            surface: NativeSurface::new(),
            clip: Some(clip),
            preview_position: None,
            paused: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            volume: AtomicU64::new(1.0f64.to_bits()),
            rate: AtomicU64::new(1.0f64.to_bits()),
            duration: AtomicI64::new(0),
            buffering: AtomicU64::new(100),
            ended: AtomicBool::new(false),
            error: Mutex::new(None),
        })
    }

    pub fn surface(&self) -> &NativeSurface {
        &self.surface
    }

    pub fn position_ms(&self) -> i64 {
        if let Some(position) = self.preview_position {
            return position;
        }
        self.clip
            .as_ref()
            .map_or(0, |clip| (clip.time() * 1000.0).round().max(0.0) as i64)
    }

    pub fn duration_ms(&self) -> Option<i64> {
        if let Some(clip) = &self.clip {
            // A progressive transcode is still being written: until its header settles the
            // element reports `Infinity` (or a wild value), which must not replace the runtime
            // the server already told the session.
            return clip
                .duration()
                .filter(|seconds| seconds.is_finite() && *seconds > 0.0 && *seconds <= 86_400.0)
                .map(|seconds| (seconds * 1000.0).round() as i64);
        }
        let duration = self.duration.load(Ordering::Relaxed);
        (duration > 0).then_some(duration)
    }

    /// One audio track: the browser decodes the server's chosen stream.
    pub fn audio_tracks(&self) -> (i32, i32) {
        (1, 1)
    }

    pub fn set_rate(&self, rate: f64) {
        if rate.is_finite() && rate > 0.0 {
            self.rate.store(rate.to_bits(), Ordering::Relaxed);
            if let Some(clip) = &self.clip {
                clip.set_rate(rate as f32);
            }
        }
    }

    pub fn select_audio(&self, _ordinal: i32) {}

    pub fn is_muted(&self) -> bool {
        self.clip
            .as_ref()
            .map_or_else(|| self.muted.load(Ordering::Relaxed), rune::Player::muted)
    }

    pub fn toggle_mute(&self) {
        if let Some(clip) = &self.clip {
            clip.set_muted(!clip.muted());
        } else {
            let next = !self.muted.load(Ordering::Relaxed);
            self.muted.store(next, Ordering::Relaxed);
        }
    }

    pub fn set_volume(&self, volume: f64) {
        if volume.is_finite() {
            self.volume
                .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
            if let Some(clip) = &self.clip {
                clip.set_volume(volume as f32);
            }
        }
    }

    pub fn volume(&self) -> f64 {
        self.clip.as_ref().map_or_else(
            || f64::from_bits(self.volume.load(Ordering::Relaxed)),
            |clip| f64::from(clip.volume()),
        )
    }

    pub fn set_downmix(&self, _on: bool) {}

    pub fn set_audio_delay(&self, _ms: i64) {}

    pub fn set_audio_dynamics(&self, _mode: &str) {}

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
        if let Some(clip) = &self.clip {
            if paused {
                clip.pause();
            } else {
                clip.play();
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        self.clip.as_ref().map_or_else(
            || self.paused.load(Ordering::Relaxed),
            |clip| !clip.is_playing(),
        )
    }

    pub fn seek_ms(&self, position_ms: i64) {
        let target = position_ms.max(0);
        self.ended.store(false, Ordering::Relaxed);
        if let Some(clip) = &self.clip {
            clip.seek(target as f64 / 1000.0);
        }
    }

    pub fn seek_and_confirm(&self, position_ms: i64) -> Result<(), String> {
        self.seek_ms(position_ms);
        Ok(())
    }

    pub fn has_ended(&self) -> bool {
        self.clip.as_ref().map_or_else(
            || self.ended.load(Ordering::Relaxed),
            |clip| matches!(clip.state(), PlayerState::Ended),
        )
    }

    pub fn preview_buffering(&mut self, percent: u32) {
        self.buffering.store(percent as u64, Ordering::Relaxed);
    }

    pub fn buffering(&self) -> Option<u32> {
        if let Some(clip) = &self.clip {
            return matches!(clip.state(), PlayerState::Loading).then_some(0);
        }
        let percent = self.buffering.load(Ordering::Relaxed);
        (percent < 100).then_some(percent as u32)
    }

    pub fn error(&self) -> Option<String> {
        if let Some(PlayerState::Failed(message)) = self.clip.as_ref().map(rune::Player::state) {
            return Some(message);
        }
        self.error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    pub fn stop(&self) {
        self.ended.store(true, Ordering::Relaxed);
        if let Some(clip) = &self.clip {
            clip.pause();
        }
    }

    pub fn stop_async(self) {
        self.stop();
    }

    pub fn path_label(&self) -> String {
        "HTML video".to_string()
    }

    pub fn colour_facts(&self) -> Option<ColourFacts> {
        None
    }

    pub fn frames(&self) -> u64 {
        0
    }

    /// The preview clock's position, so `--snap`-style previews can place the OSD.
    pub(crate) fn preview_clock(&self) -> Option<i64> {
        self.preview_position
    }
}
