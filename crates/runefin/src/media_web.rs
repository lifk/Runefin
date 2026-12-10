//! The Media mode's ready marker is a host-supervisor contract; the browser has no host.

use std::path::PathBuf;

pub fn ready_path() -> Option<PathBuf> {
    None
}

pub fn report_ready() {}
