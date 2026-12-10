//! The browser entrypoint. The application itself is `runefin`'s library; this crate only gives
//! the page a wasm start function and the canvas Rune's web target draws into.

/// Starts the app as the page's wasm start function. Rune's task work runs on JSPI fibers, so a
/// request the app makes suspends its own task on the network instead of blocking the page; on a
/// browser without `WebAssembly.promising` the work runs plainly and requests fall back to
/// synchronous XHR.
#[cfg(all(target_arch = "wasm32", feature = "jspi"))]
#[wasm_bindgen::prelude::wasm_bindgen(jspi)]
pub fn start() {
    rune::task::start_runners();
    runefin::run_web();
}

/// The same entry without JSPI, for a page that cannot wait on a promise. Keeping the name
/// means one page works for both builds; the page picks `start` only where it can.
#[cfg(all(target_arch = "wasm32", not(feature = "jspi")))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn start() {
    runefin::run_web();
}

/// The entry for a browser without JSPI: no task fibers, so a request blocks the page for its
/// round trip. The app is the same; only the transport is slower.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn start_plain() {
    runefin::run_web();
}
