//! The gamepad on the web: the browser's Gamepad API is polled by the page, not a udev thread.

use rune::AppHandle;

use crate::state::State;

pub fn start(_handle: AppHandle<State>) {}
