//! Safe seam for the Tizen embedded host. The cdylib in `crates/runefin-tizen` owns the
//! surface pointers, the C ABI and the unsafe `LayerHost` handoff; this module only builds the
//! same app that desktop and web run.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rune::{App, AppSpec};

pub use crate::state::State;
pub use rune::embed::LayerHost;
#[cfg(target_os = "linux")]
pub use rune::embed::set_linux_display_handle;
pub use rune::raw_window_handle;
pub use rune::{Key, KeyEvent, Mods, Waker};

static BIG_SCREEN: AtomicBool = AtomicBool::new(false);
static WINDOW_SCALE: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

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

/// Builds the app for an embedded host. The caller drives `LayerHost::frame` from its own
/// display timer and feeds input through the runtime.
pub fn app(big_screen: bool, scale: f32) -> App<State> {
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
    App::new(spec).tab_visits_controls(true)
}
