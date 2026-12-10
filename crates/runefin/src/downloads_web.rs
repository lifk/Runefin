//! Browser downloads: the bytes live in the origin's private file system (OPFS), the manifest
//! in `localStorage`. A page has no folder to pick, so the root is implicit.
//!
//! Every function here waits on a browser promise through [`rune::task::wait`], so it must run
//! in task work (a `rune::task::spawn` job or a `Latest` request). The download itself reads the
//! response body as a stream, so progress lands while the file is being written and a pause or
//! cancel stops at the next chunk.

use std::sync::atomic::{AtomicBool, Ordering};

use rune::task;
use wasm_bindgen::{JsCast, JsValue};

/// The OPFS directory every download lives in.
const DIR: &str = "runefin-downloads";

/// What one download attempt ended as.
pub enum Outcome {
    Finished(u64),
    Paused(u64),
    Cancelled,
    Failed(String),
}

fn message(error: JsValue) -> String {
    error
        .dyn_ref::<js_sys::Error>()
        .map(|error| String::from(error.message()))
        .or_else(|| error.as_string())
        .unwrap_or_else(|| "browser storage refused the write".to_string())
}

fn wait<T: JsCast>(promise: js_sys::Promise, what: &str) -> Result<T, String> {
    match task::wait(&promise) {
        Some(Ok(value)) => value
            .dyn_into::<T>()
            .map_err(|_| format!("{what}: unexpected answer")),
        Some(Err(error)) => Err(format!("{what}: {}", message(error))),
        None => Err(format!("{what}: the page cannot wait here")),
    }
}

fn directory() -> Result<web_sys::FileSystemDirectoryHandle, String> {
    let window = web_sys::window().ok_or("this page has no window")?;
    let root: web_sys::FileSystemDirectoryHandle = wait(
        window.navigator().storage().get_directory(),
        "opening browser storage",
    )?;
    let options = web_sys::FileSystemGetDirectoryOptions::new();
    options.set_create(true);
    wait(
        root.get_directory_handle_with_options(DIR, &options),
        "opening the downloads folder",
    )
}

fn file(name: &str) -> Result<web_sys::FileSystemFileHandle, String> {
    let options = web_sys::FileSystemGetFileOptions::new();
    options.set_create(false);
    wait(
        directory()?.get_file_handle_with_options(name, &options),
        "opening the download",
    )
}

/// The finished file's size, once it exists.
pub fn size(name: &str) -> Result<u64, String> {
    let file: web_sys::File = wait(file(name)?.get_file(), "reading the download")?;
    Ok(file.size() as u64)
}

/// Delete a download's bytes. A missing file is not an error.
pub fn remove(name: &str) {
    let Ok(dir) = directory() else {
        return;
    };
    // `removeEntry` is a promise; the file is gone only once it settles.
    let _ = wait::<wasm_bindgen::JsValue>(dir.remove_entry(name), "removing the download");
}

/// The blob URL for a `file://` pseudo path from the download store (`…/name`).
pub fn blob_url_path(path: &str) -> Option<String> {
    let name = path.strip_prefix("file://").unwrap_or(path);
    let name = name.rsplit('/').next().unwrap_or(name);
    blob_url(name)
}

/// A `blob:` URL a media element can play. The URL stays alive for the page's lifetime; a few
/// downloads played in one visit are not worth the bookkeeping of revoking them mid-session.
pub fn blob_url(name: &str) -> Option<String> {
    let file: web_sys::File = wait(file(name).ok()?.get_file(), "reading the download").ok()?;
    web_sys::Url::create_object_url_with_blob(&file).ok()
}

/// Pull `url` into OPFS under `name`, streaming the body. `progress` is called with the bytes
/// written and the total when the server sent one.
pub fn download(
    name: &str,
    url: &str,
    paused: &AtomicBool,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Outcome {
    if cancelled.load(Ordering::Relaxed) {
        return Outcome::Cancelled;
    }
    let Some(window) = web_sys::window() else {
        return Outcome::Failed("this page has no window".to_string());
    };
    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    let headers = web_sys::Headers::new().ok();
    if let Some(headers) = &headers {
        let _ = headers.set("Accept", "*/*");
        init.set_headers(headers.as_ref());
    }
    let request = match web_sys::Request::new_with_str_and_init(url, &init) {
        Ok(request) => request,
        Err(error) => return Outcome::Failed(message(error)),
    };
    let response: web_sys::Response = match wait(
        window.fetch_with_request(&request),
        "requesting the download",
    ) {
        Ok(response) => response,
        Err(error) => return Outcome::Failed(error),
    };
    if !response.ok() {
        return Outcome::Failed(format!("the server answered {}", response.status()));
    }
    let total = response
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|value| value.parse::<u64>().ok());
    let Some(body) = response.body() else {
        return Outcome::Failed("the server sent no body".to_string());
    };
    let reader: web_sys::ReadableStreamDefaultReader = match body.get_reader().dyn_into() {
        Ok(reader) => reader,
        Err(_) => return Outcome::Failed("cannot read the response".to_string()),
    };
    let handle: web_sys::FileSystemFileHandle = match directory().and_then(|dir| {
        let options = web_sys::FileSystemGetFileOptions::new();
        options.set_create(true);
        wait::<web_sys::FileSystemFileHandle>(
            dir.get_file_handle_with_options(name, &options),
            "creating the download",
        )
    }) {
        Ok(handle) => handle,
        Err(error) => return Outcome::Failed(error),
    };
    let writable: web_sys::FileSystemWritableFileStream =
        match wait::<web_sys::FileSystemWritableFileStream>(
            handle.create_writable(),
            "opening the download for writing",
        ) {
            Ok(writable) => writable,
            Err(error) => return Outcome::Failed(error),
        };
    let mut done = 0u64;
    let mut last = 0u64;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            // Dropping the stream discards the uncommitted temporary file.
            return Outcome::Cancelled;
        }
        if paused.load(Ordering::Relaxed) {
            let stream: &web_sys::WritableStream = writable.unchecked_ref();
            let _ = wait::<JsValue>(
                web_sys::WritableStream::close(stream),
                "closing the download",
            );
            return Outcome::Paused(done);
        }
        let chunk: js_sys::Object = match wait(reader.read(), "reading the download") {
            Ok(chunk) => chunk,
            Err(error) => return Outcome::Failed(error),
        };
        let done_flag = js_sys::Reflect::get(&chunk, &JsValue::from_str("done"))
            .ok()
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        if done_flag {
            break;
        }
        let value = match js_sys::Reflect::get(&chunk, &JsValue::from_str("value")) {
            Ok(value) => value,
            Err(_) => return Outcome::Failed("the response chunk is missing".to_string()),
        };
        let bytes = js_sys::Uint8Array::new(&value).to_vec();
        let writing = match writable.write_with_u8_array(&bytes) {
            Ok(promise) => promise,
            Err(error) => return Outcome::Failed(message(error)),
        };
        if let Err(error) = wait::<JsValue>(writing, "writing the download") {
            return Outcome::Failed(error);
        }
        done += bytes.len() as u64;
        if done - last >= 512 * 1024 {
            last = done;
            progress(done, total);
        }
    }
    let stream: &web_sys::WritableStream = writable.unchecked_ref();
    if let Err(error) = wait::<JsValue>(
        web_sys::WritableStream::close(stream),
        "finishing the download",
    ) {
        return Outcome::Failed(error);
    }
    progress(done, total);
    Outcome::Finished(done)
}
