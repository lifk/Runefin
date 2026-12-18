//! Safe seam for the Tizen embedded host. The cdylib in `crates/runefin-tizen` owns the
//! surface pointers, the C ABI and the unsafe `LayerHost` handoff; this module only builds the
//! same app that desktop and web run.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant as ProfileInstant;

use rune::{App, AppSpec};

pub use crate::state::State;
pub use rune::embed::LayerHost;
#[cfg(target_os = "linux")]
pub use rune::embed::set_linux_display_handle;
pub use rune::raw_window_handle;
pub use rune::{Key, KeyEvent, Mods, Waker};

static BIG_SCREEN: AtomicBool = AtomicBool::new(false);
static WINDOW_SCALE: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static VIDEO_RECT: Mutex<Option<[f32; 4]>> = Mutex::new(None);
static PLAYER_BACKEND: OnceLock<Box<dyn TizenPlayerBackend>> = OnceLock::new();

/// A media player controlled by the app's in-app session. Implemented by the Tizen host over
/// AVPlay so `runefin` stays free of unsafe FFI.
pub trait TizenPlayer: Send + Sync {
    fn position_ms(&self) -> i64;
    fn duration_ms(&self) -> Option<i64>;
    fn set_paused(&self, paused: bool);
    fn is_paused(&self) -> bool;
    fn seek_ms(&self, position_ms: i64);
    fn set_rate(&self, rate: f64);
    fn set_volume(&self, volume: f64);
    fn volume(&self) -> f64;
    fn set_muted(&self, muted: bool);
    fn is_muted(&self) -> bool;
    fn audio_tracks(&self) -> (i32, i32);
    fn select_audio(&self, ordinal: i32);
    fn buffering(&self) -> Option<u32>;
    fn error(&self) -> Option<String>;
    fn has_ended(&self) -> bool;
    fn stop(&self);
}

/// The platform player factory. `start` returns the player plus the position its first frame
/// actually shows, or `None` when the stream begins at zero.
pub trait TizenPlayerBackend: Send + Sync {
    fn start(
        &self,
        url: &str,
        start_ms: Option<i64>,
        passthrough: bool,
        waker: Option<Waker>,
    ) -> Result<(Box<dyn TizenPlayer>, Option<i64>), String>;
    fn start_audio(&self, url: &str) -> Result<Box<dyn TizenPlayer>, String>;
}

/// Installs the host player once at startup. A second call is ignored.
pub fn install_player_backend(backend: Box<dyn TizenPlayerBackend>) {
    let _ = PLAYER_BACKEND.set(backend);
}

pub fn player_backend() -> Option<&'static dyn TizenPlayerBackend> {
    PLAYER_BACKEND.get().map(|backend| backend.as_ref())
}

/// The on-screen video rectangle in logical points, reported by the current in-app view so
/// the host can position AVPlay behind the transparent hole.
pub fn set_video_rect(rect: Option<[f32; 4]>) {
    if let Ok(mut slot) = VIDEO_RECT.lock() {
        *slot = rect.filter(|r| r[2] > 0.0 && r[3] > 0.0 && r.iter().all(|v| v.is_finite()));
    }
}

pub fn video_rect() -> Option<[f32; 4]> {
    VIDEO_RECT.lock().ok().and_then(|slot| *slot)
}

pub fn report_video_rect(_s: &mut State, rect: [f32; 4], _tx: &mut rune::Tx) {
    set_video_rect(Some(rect));
}

fn init_tizen() -> State {
    let mut state = crate::init();
    if BIG_SCREEN.load(Ordering::Relaxed) {
        state.big_screen = true;
        state.fullscreen = true;
        state.pending_fullscreen = Some(true);
    }
    let scale = f32::from_bits(WINDOW_SCALE.load(Ordering::Relaxed));
    state.set_image_scale(scale);
    state
}

/// Updates the app's art scale to the host window's physical/logical factor. The embedded
/// host does not deliver Rune's native `on_window_geometry` hook, so the Tizen ABI calls
/// this when the surface is created or resized.
pub fn set_window_scale(state: &mut State, scale: f32) -> bool {
    state.set_image_scale(scale)
}

thread_local! {
    static PROFILE_STACK: RefCell<Vec<(rune::FrameStage, ProfileInstant)>> =
        const { RefCell::new(Vec::new()) };
    static PROFILE_DONE: RefCell<Vec<(String, f64)>> = const { RefCell::new(Vec::new()) };
}

fn profile_stage(event: &rune::FrameStageEvent) {
    let now = ProfileInstant::now();
    match event.boundary() {
        rune::StageBoundary::Begin => {
            PROFILE_STACK.with(|stack| stack.borrow_mut().push((event.stage(), now)));
        }
        rune::StageBoundary::End => {
            PROFILE_STACK.with(|stack| {
                let mut stack = stack.borrow_mut();
                if let Some(pos) = stack.iter().rposition(|(stage, _)| *stage == event.stage()) {
                    let (stage, started) = stack.remove(pos);
                    let ms = now.duration_since(started).as_secs_f64() * 1000.0;
                    PROFILE_DONE.with(|done| done.borrow_mut().push((format!("{stage:?}"), ms)));
                }
            });
        }
    }
}

/// Per-stage wall times for the frame just stepped when `RUNEFIN_TIZEN_PROFILE` is set.
pub fn take_stage_profile() -> Vec<(String, f64)> {
    PROFILE_DONE.with(|done| std::mem::take(&mut *done.borrow_mut()))
}

/// Builds the app for an embedded host. The caller drives `LayerHost::frame` from its own
/// display timer and feeds input through the runtime. `transparent` asks for an alpha
/// swapchain so the AVPlay plane can show through the video hole.
pub fn app(big_screen: bool, scale: f32, transparent: bool) -> App<State> {
    BIG_SCREEN.store(big_screen, Ordering::Relaxed);
    WINDOW_SCALE.store(scale.to_bits(), Ordering::Relaxed);
    if big_screen {
        rune::set_design_height(Some(720.0));
        crate::theme::set_big_screen(true);
    }
    let spec = AppSpec {
        setup: Some(crate::setup),
        poll: Some(crate::poll),
        on_key: Some(crate::on_key),
        ..AppSpec::new("Runefin", (1280.0, 720.0), init_tizen, crate::view)
    };
    let app = App::new(spec)
        .tab_visits_controls(true)
        .transparent(transparent);
    if std::env::var_os("RUNEFIN_TIZEN_PROFILE").is_some() {
        app.on_frame_stage(profile_stage)
    } else {
        app
    }
}
