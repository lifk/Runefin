//! The native entrypoint: everything lives in the library so the web build can share it.

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    runefin::run_native();
}
