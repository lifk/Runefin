//! Local playback checkpoints: a tiny JSON map, not a catalogue. It exists so a crash or a
//! restart does not lose the last few minutes; the server remains the source of truth.
//!
//! Reads happen once at startup (before the first frame). Writes happen on a worker thread, so
//! the UI never waits for the disk.

use std::collections::HashMap;
use std::path::PathBuf;

const MAX_ENTRIES: usize = 500;

pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("runefin").join("positions.json"))
}

pub fn load() -> HashMap<String, i64> {
    #[cfg(target_arch = "wasm32")]
    {
        return web_storage()
            .and_then(|storage| storage.get_item(WEB_KEY).ok().flatten())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
    }
    #[cfg(not(target_arch = "wasm32"))]
    path().map_or_else(HashMap::new, load_from)
}

/// The browser has no cache directory; the map lives in `localStorage`.
#[cfg(target_arch = "wasm32")]
const WEB_KEY: &str = "runefin.positions";

#[cfg(target_arch = "wasm32")]
fn web_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn load_from(path: PathBuf) -> HashMap<String, i64> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Persist a snapshot on a worker thread. A failure is silent: a checkpoint is a convenience,
/// not a reason to interrupt playback.
pub fn save(map: HashMap<String, i64>) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(move || {
        if let Some(path) = path() {
            save_to(map, path);
        }
    });
    // A page has no threads; a localStorage write is quick and the key is the whole store.
    #[cfg(target_arch = "wasm32")]
    if let Some(text) = encode(map)
        && let Some(storage) = web_storage()
    {
        let _ = storage.set_item(WEB_KEY, &text);
    }
}

/// The newest `MAX_ENTRIES` positive checkpoints, as JSON.
fn encode(map: HashMap<String, i64>) -> Option<String> {
    let mut entries: Vec<(String, i64)> = map.into_iter().filter(|(_, ms)| *ms > 0).collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    entries.truncate(MAX_ENTRIES);
    let map: HashMap<String, i64> = entries.into_iter().collect();
    serde_json::to_string(&map).ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn save_to(map: HashMap<String, i64>, path: PathBuf) {
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let Some(text) = encode(map) else {
        return;
    };
    let text = text.into_bytes();
    let temporary = path.with_extension("json.part");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(temporary, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checkpoint_survives_a_restart() {
        let directory =
            std::env::temp_dir().join(format!("runefin-checkpoint-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("the temp directory");
        let path = directory.join("positions.json");
        let mut map = HashMap::new();
        map.insert("quiet-floor-s2e4".to_string(), 1_234_000);
        map.insert("metropolis".to_string(), 42_000);
        save_to(map.clone(), path.clone());
        assert_eq!(load_from(path), map);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn zero_positions_are_not_written() {
        let directory =
            std::env::temp_dir().join(format!("runefin-checkpoint-zero-{}", std::process::id()));
        let path = directory.join("positions.json");
        let mut map = HashMap::new();
        map.insert("finished".to_string(), 0);
        save_to(map, path.clone());
        assert!(load_from(path).is_empty());
        let _ = std::fs::remove_dir_all(directory);
    }
}
