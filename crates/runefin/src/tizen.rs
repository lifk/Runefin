//! Safe seam for the Tizen embedded host. The cdylib in `crates/runefin-tizen` owns the
//! surface pointers, the C ABI and the unsafe `LayerHost` handoff; this module only builds the
//! same app that desktop and web run.

use std::sync::atomic::{AtomicBool, Ordering};

use rune::{App, AppSpec};

pub use crate::state::State;
pub use rune::embed::LayerHost;
#[cfg(target_os = "linux")]
pub use rune::embed::set_linux_display_handle;
pub use rune::raw_window_handle;
pub use rune::{Key, KeyEvent, Mods, Waker};

static BIG_SCREEN: AtomicBool = AtomicBool::new(false);

fn init_tizen() -> State {
    let mut state = crate::init();
    if BIG_SCREEN.load(Ordering::Relaxed) {
        state.big_screen = true;
        state.fullscreen = true;
        state.pending_fullscreen = Some(true);
    }
    state
}

/// Builds the app for an embedded host. The caller drives `LayerHost::frame` from its own
/// display timer and feeds input through the runtime.
pub fn app(big_screen: bool) -> App<State> {
    BIG_SCREEN.store(big_screen, Ordering::Relaxed);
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
