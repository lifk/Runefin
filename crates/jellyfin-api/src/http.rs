//! One HTTP request on the transport the target has: ureq's TCP on native, `fetch` (or a
//! synchronous XMLHttpRequest where the page cannot wait) in a browser. The result is a success
//! body or a non-2xx status; callers decide what the status means (most treat any non-2xx as an
//! error, a few read it as an answer).

/// Why a request produced no success body.
pub(crate) enum HttpError {
    /// The server answered with a non-2xx status.
    Status { code: u16 },
    /// No response at all: DNS, TLS, a dead connection, or a browser refusing the request.
    Transport(String),
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Vec<u8>, HttpError> {
    use std::sync::OnceLock;
    use std::time::Duration;

    // One pool for the whole process: a screenful of posters reuses one TLS connection.
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                // A request that outlives a suspend-resume must not wedge a worker forever.
                // Thirty seconds is generous for a LAN server and still bounds a dead socket.
                .timeout_global(Some(Duration::from_secs(30)))
                .timeout_connect(Some(Duration::from_secs(5)))
                .build(),
        )
    });
    let result = match method {
        "GET" => {
            let mut req = agent.get(url);
            for (name, value) in headers {
                req = req.header(*name, *value);
            }
            req.call()
        }
        "DELETE" => {
            let mut req = agent.delete(url);
            for (name, value) in headers {
                req = req.header(*name, *value);
            }
            req.call()
        }
        "POST" => {
            let mut req = agent.post(url);
            for (name, value) in headers {
                req = req.header(*name, *value);
            }
            match body {
                Some(bytes) => req.send(bytes),
                None => req.send_empty(),
            }
        }
        other => return Err(HttpError::Transport(format!("unsupported method {other}"))),
    };
    match result {
        Ok(mut response) => {
            let status = response.status().as_u16();
            let bytes = response
                .body_mut()
                .read_to_vec()
                .map_err(|e| HttpError::Transport(e.to_string()))?;
            if (200..300).contains(&status) {
                Ok(bytes)
            } else {
                Err(HttpError::Status { code: status })
            }
        }
        Err(ureq::Error::StatusCode(code)) => Err(HttpError::Status { code }),
        Err(error) => Err(HttpError::Transport(error.to_string())),
    }
}

/// The app's task waiter, installed at startup so this crate keeps no Rune dependency: the
/// transport asks whether a request can suspend here and, if so, waits on the promise.
#[cfg(target_arch = "wasm32")]
pub fn install_task_wait(
    can_wait: fn() -> bool,
    wait: fn(&js_sys::Promise) -> Option<Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>>,
) {
    let _ = CAN_WAIT.set(can_wait);
    let _ = WAIT.set(wait);
}

#[cfg(target_arch = "wasm32")]
static CAN_WAIT: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();
#[cfg(target_arch = "wasm32")]
static WAIT: std::sync::OnceLock<
    fn(&js_sys::Promise) -> Option<Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>>,
> = std::sync::OnceLock::new();

#[cfg(target_arch = "wasm32")]
fn can_wait() -> bool {
    CAN_WAIT.get().copied().is_some_and(|can_wait| can_wait())
}

#[cfg(target_arch = "wasm32")]
fn wait(promise: &js_sys::Promise) -> Option<Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>> {
    WAIT.get().copied().and_then(|wait| wait(promise))
}

/// The browser's request. Inside Rune's task work (a JSPI fiber) it is `fetch` and the fiber
/// suspends, so neither the page nor the animation loop waits. Outside task work — a call made
/// straight from a handler or a view — it falls back to a synchronous `XMLHttpRequest`, which
/// blocks the page for the round trip, so anything that can block belongs in `task::spawn`.
#[cfg(target_arch = "wasm32")]
pub(crate) fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Vec<u8>, HttpError> {
    if can_wait() {
        fetch(method, url, headers, body)
    } else {
        sync_request(method, url, headers, body)
    }
}

/// The async path: `fetch`, awaited by the task's fiber. The browser owns CORS, so the server
/// must allow this origin.
#[cfg(target_arch = "wasm32")]
fn fetch(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Vec<u8>, HttpError> {
    use wasm_bindgen::{JsCast, JsValue};

    let window =
        web_sys::window().ok_or_else(|| HttpError::Transport("this page has no window".into()))?;
    let values = web_sys::Headers::new()
        .map_err(|_| HttpError::Transport("this browser has no Headers".into()))?;
    for (name, value) in headers {
        if forbidden(name) {
            continue;
        }
        values
            .set(name, value)
            .map_err(|_| HttpError::Transport(format!("cannot set {name}")))?;
    }
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    init.set_headers(values.as_ref());
    // A server that never answers must not pin a task fiber forever: abort the request after
    // thirty seconds, the native client's own cap.
    let controller = web_sys::AbortController::new().ok();
    let timer = controller.as_ref().and_then(|controller| {
        init.set_signal(Some(&controller.signal()));
        let controller = controller.clone();
        let callback = wasm_bindgen::closure::Closure::once(move || controller.abort());
        let id = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                30_000,
            )
            .ok()?;
        Some((id, callback))
    });
    let payload: Option<JsValue> = body.map(|bytes| js_sys::Uint8Array::from(bytes).into());
    init.set_body(payload.as_ref().unwrap_or(&JsValue::NULL));
    let request = web_sys::Request::new_with_str_and_init(url, &init)
        .map_err(|_| HttpError::Transport(format!("cannot open {url}")))?;

    // The abort timer is cleared on every path, including a rejected fetch, so a failed
    // request does not leave a timer to fire against the next one.
    let outcome = (|| -> Result<Vec<u8>, HttpError> {
        let response = settle(window.fetch_with_request(&request), url)?;
        let response: web_sys::Response = response
            .dyn_into()
            .map_err(|_| HttpError::Transport(format!("{url}: not a fetch response")))?;
        let status = response.status() as u16;
        let buffer = response
            .array_buffer()
            .map_err(|_| HttpError::Transport(format!("{url}: cannot read the body")))?;
        let body = settle(buffer, url).map(|value| js_sys::Uint8Array::new(&value).to_vec())?;
        if (200..300).contains(&status) {
            Ok(body)
        } else {
            Err(HttpError::Status { code: status })
        }
    })();
    if let Some((timer, _callback)) = timer {
        window.clear_timeout_with_handle(timer);
    }
    outcome
}

/// Waits for a promise on the task's fiber, which the page keeps drawing through.
#[cfg(target_arch = "wasm32")]
fn settle(promise: js_sys::Promise, url: &str) -> Result<wasm_bindgen::JsValue, HttpError> {
    match wait(&promise) {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(HttpError::Transport(format!(
            "{url}: {error:?} (offline, or CORS refused)"
        ))),
        // The fiber ended between the check and the wait: do it the blocking way.
        None => Err(HttpError::Transport(format!("{url}: could not wait"))),
    }
}

/// Headers the browser sets itself and refuses from script.
#[cfg(target_arch = "wasm32")]
fn forbidden(name: &str) -> bool {
    name.eq_ignore_ascii_case("user-agent")
        || name.eq_ignore_ascii_case("cookie")
        || name.eq_ignore_ascii_case("host")
}

/// The blocking fallback for calls outside task work: a synchronous `XMLHttpRequest`. It stops
/// the page for the round trip. A synchronous request from a document cannot change
/// `responseType`, so `null` bodies and images come back as text through `x-user-defined`.
#[cfg(target_arch = "wasm32")]
fn sync_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Vec<u8>, HttpError> {
    let xhr = web_sys::XmlHttpRequest::new()
        .map_err(|_| HttpError::Transport("this browser has no XMLHttpRequest".into()))?;
    xhr.open_with_async(method, url, false)
        .map_err(|_| HttpError::Transport(format!("cannot open {url}")))?;
    let binary = headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("accept") && value.starts_with("image"));
    if binary {
        xhr.override_mime_type("text/plain; charset=x-user-defined")
            .map_err(|_| HttpError::Transport(format!("cannot map {url} to bytes")))?;
    }
    for (name, value) in headers {
        if forbidden(name) {
            continue;
        }
        xhr.set_request_header(name, value)
            .map_err(|_| HttpError::Transport(format!("cannot set {name}")))?;
    }
    let sent = match body {
        Some(bytes) => xhr.send_with_opt_u8_array(Some(bytes)),
        None => xhr.send(),
    };
    sent.map_err(|_| HttpError::Transport(format!("{url} failed (offline, or CORS refused)")))?;
    let status = xhr.status().unwrap_or(0) as u16;
    if status == 0 {
        return Err(HttpError::Transport(format!(
            "{url}: no response (offline, or CORS refused)"
        )));
    }
    let text = xhr.response_text().ok().flatten().unwrap_or_default();
    let body = if binary {
        text.chars().map(|c| c as u32 as u8).collect()
    } else {
        text.into_bytes()
    };
    if (200..300).contains(&status) {
        Ok(body)
    } else {
        Err(HttpError::Status { code: status })
    }
}
