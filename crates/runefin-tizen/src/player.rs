//! AVPlay playback backend for the Tizen host.
//!
//! The app's `player_tizen` module talks to this through the safe `TizenPlayer` trait.
//! `libcapi-media-player` is loaded at run time with `dlopen` so a TV without it still runs
//! the UI and reports a clear player error instead of failing to load the library. The display
//! calls run on the UI thread (queued from the app's network worker); position and callbacks
//! are asynchronous, with callbacks waking Rune's frame loop.

use std::ffi::{CString, c_char, c_int, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use runefin::tizen::{TizenPlayer, TizenPlayerBackend, Waker};

const RTLD_LAZY: c_int = 1;
const PLAYER_DISPLAY_TYPE_OVERLAY: c_int = 0;
const PLAYER_DISPLAY_MODE_DST_ROI: c_int = 5;
const PLAYER_STREAM_TYPE_AUDIO: c_int = 1;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

type PlayerH = *mut c_void;
type PreparedCb = Option<unsafe extern "C" fn(*mut c_void)>;
type SeekCb = Option<unsafe extern "C" fn(*mut c_void)>;
type CompletedCb = Option<unsafe extern "C" fn(*mut c_void)>;
type ErrorCb = Option<unsafe extern "C" fn(c_int, *mut c_void)>;
type BufferingCb = Option<unsafe extern "C" fn(c_int, *mut c_void)>;

struct Api {
    create: unsafe extern "C" fn(*mut PlayerH) -> c_int,
    destroy: unsafe extern "C" fn(PlayerH) -> c_int,
    set_uri: unsafe extern "C" fn(PlayerH, *const c_char) -> c_int,
    set_display: unsafe extern "C" fn(PlayerH, c_int, *mut c_void) -> c_int,
    set_display_mode: unsafe extern "C" fn(PlayerH, c_int) -> c_int,
    set_display_roi_area: unsafe extern "C" fn(PlayerH, c_int, c_int, c_int, c_int) -> c_int,
    set_display_visible: unsafe extern "C" fn(PlayerH, bool) -> c_int,
    set_audio_only: unsafe extern "C" fn(PlayerH, bool) -> c_int,
    prepare_async: unsafe extern "C" fn(PlayerH, PreparedCb, *mut c_void) -> c_int,
    start: unsafe extern "C" fn(PlayerH) -> c_int,
    pause: unsafe extern "C" fn(PlayerH) -> c_int,
    stop: unsafe extern "C" fn(PlayerH) -> c_int,
    unprepare: unsafe extern "C" fn(PlayerH) -> c_int,
    get_play_position: unsafe extern "C" fn(PlayerH, *mut c_int) -> c_int,
    get_duration: unsafe extern "C" fn(PlayerH, *mut c_int) -> c_int,
    set_play_position: unsafe extern "C" fn(PlayerH, c_int, bool, SeekCb, *mut c_void) -> c_int,
    set_playback_rate: unsafe extern "C" fn(PlayerH, f32) -> c_int,
    set_volume: unsafe extern "C" fn(PlayerH, f32, f32) -> c_int,
    set_mute: unsafe extern "C" fn(PlayerH, bool) -> c_int,
    get_track_count: unsafe extern "C" fn(PlayerH, c_int, *mut c_int) -> c_int,
    get_current_track: unsafe extern "C" fn(PlayerH, c_int, *mut c_int) -> c_int,
    select_track: unsafe extern "C" fn(PlayerH, c_int, c_int) -> c_int,
    set_completed_cb: unsafe extern "C" fn(PlayerH, CompletedCb, *mut c_void) -> c_int,
    set_error_cb: unsafe extern "C" fn(PlayerH, ErrorCb, *mut c_void) -> c_int,
    set_buffering_cb: unsafe extern "C" fn(PlayerH, BufferingCb, *mut c_void) -> c_int,
    set_streaming_buffering_time: Option<unsafe extern "C" fn(PlayerH, c_int, c_int) -> c_int>,
}

// The C library owns the player's synchronization; every field is a plain function pointer.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

fn api() -> Result<&'static Api, String> {
    API.get_or_init(load_api)
        .as_ref()
        .map_err(|error| error.clone())
}

fn symbol<T: Copy>(library: *mut c_void, name: &str) -> Result<T, String> {
    let Ok(name_c) = CString::new(name) else {
        return Err("invalid AVPlay symbol name".into());
    };
    // SAFETY: the library handle came from dlopen and stays alive for the process.
    let pointer = unsafe { dlsym(library, name_c.as_ptr()) };
    if pointer.is_null() {
        return Err(format!("AVPlay library has no {name}"));
    }
    // SAFETY: all AVPlay entry points are plain C function pointers of the same size.
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&pointer) })
}

fn load_api() -> Result<Api, String> {
    let names = ["libcapi-media-player.so.0", "libcapi-media-player.so"];
    let mut library = null_mut();
    for name in names {
        let Ok(path) = CString::new(name) else {
            continue;
        };
        // SAFETY: path is a valid NUL-terminated library name; RTLD_LAZY defers symbol binding.
        library = unsafe { dlopen(path.as_ptr(), RTLD_LAZY) };
        if !library.is_null() {
            break;
        }
    }
    if library.is_null() {
        return Err("AVPlay player library is unavailable on this TV.".into());
    }
    Ok(Api {
        create: field_symbol(library, "player_create")?,
        destroy: field_symbol(library, "player_destroy")?,
        set_uri: field_symbol(library, "player_set_uri")?,
        set_display: field_symbol(library, "player_set_display")?,
        set_display_mode: field_symbol(library, "player_set_display_mode")?,
        set_display_roi_area: field_symbol(library, "player_set_display_roi_area")?,
        set_display_visible: field_symbol(library, "player_set_display_visible")?,
        set_audio_only: field_symbol(library, "player_set_audio_only")?,
        prepare_async: field_symbol(library, "player_prepare_async")?,
        start: field_symbol(library, "player_start")?,
        pause: field_symbol(library, "player_pause")?,
        stop: field_symbol(library, "player_stop")?,
        unprepare: field_symbol(library, "player_unprepare")?,
        get_play_position: field_symbol(library, "player_get_play_position")?,
        get_duration: field_symbol(library, "player_get_duration")?,
        set_play_position: field_symbol(library, "player_set_play_position")?,
        set_playback_rate: field_symbol(library, "player_set_playback_rate")?,
        set_volume: field_symbol(library, "player_set_volume")?,
        set_mute: field_symbol(library, "player_set_mute")?,
        get_track_count: field_symbol(library, "player_get_track_count")?,
        get_current_track: field_symbol(library, "player_get_current_track")?,
        select_track: field_symbol(library, "player_select_track")?,
        set_completed_cb: field_symbol(library, "player_set_completed_cb")?,
        set_error_cb: field_symbol(library, "player_set_error_cb")?,
        set_buffering_cb: field_symbol(library, "player_set_buffering_cb")?,
        set_streaming_buffering_time: symbol(library, "player_set_streaming_buffering_time").ok(),
    })
}

fn field_symbol<T: Copy>(library: *mut c_void, name: &str) -> Result<T, String> {
    symbol(library, name)
}

static MAIN_QUEUE: Mutex<Vec<Box<dyn FnOnce() + Send>>> = Mutex::new(Vec::new());
static WINDOW: AtomicUsize = AtomicUsize::new(0);
static SCALE_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static ACTIVE: Mutex<Option<Weak<Shared>>> = Mutex::new(None);
/// Serializes async AVPlay teardown against the next `player_create`, since Tizen's hardware
/// media pipeline only allows one active decoder instance at a time.
static TEARDOWN_LOCK: Mutex<()> = Mutex::new(());

pub fn init() {
    runefin::tizen::install_player_backend(Box::new(AvBackend));
}

pub fn set_window(window: *mut c_void) {
    WINDOW.store(window as usize, Ordering::Release);
}

pub fn clear_window() {
    WINDOW.store(0, Ordering::Release);
}

pub fn set_scale(scale: f32) {
    if scale.is_finite() && scale > 0.0 {
        SCALE_BITS.store(scale.to_bits(), Ordering::Release);
    }
}

pub fn is_active() -> bool {
    ACTIVE
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().and_then(Weak::upgrade))
        .is_some()
}

fn on_main(task: Box<dyn FnOnce() + Send>) {
    let mut queue = MAIN_QUEUE.lock().unwrap_or_else(|error| error.into_inner());
    queue.push(task);
}

pub fn drain_main() {
    loop {
        let tasks = {
            let mut queue = MAIN_QUEUE.lock().unwrap_or_else(|error| error.into_inner());
            std::mem::take(&mut *queue)
        };
        if tasks.is_empty() {
            return;
        }
        for task in tasks {
            task();
        }
    }
}

struct StartState {
    prepared: bool,
    failed: Option<String>,
}

struct Shared {
    waker: Option<Waker>,
    handle: AtomicUsize,
    paused: AtomicBool,
    ended: AtomicBool,
    buffering: AtomicU64,
    volume: AtomicU64,
    muted: AtomicBool,
    position_ms: AtomicI64,
    duration_ms: AtomicI64,
    audio_track_count: std::sync::atomic::AtomicI32,
    audio_track_current: std::sync::atomic::AtomicI32,
    error: Mutex<Option<String>>,
    start: Mutex<StartState>,
    cv: Condvar,
    /// AVPlay delivers seek completion asynchronously. Only one seek may be in flight at a
    /// time; the worker waits on this before issuing the next one.
    seek_done: Mutex<bool>,
    seek_cv: Condvar,
    closing: AtomicBool,
    rect: Mutex<Option<[c_int; 4]>>,
    visible: AtomicBool,
}

impl Shared {
    fn new(waker: Option<Waker>) -> Self {
        Self {
            waker,
            handle: AtomicUsize::new(0),
            paused: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            buffering: AtomicU64::new(100),
            volume: AtomicU64::new(1.0f64.to_bits()),
            muted: AtomicBool::new(false),
            position_ms: AtomicI64::new(0),
            duration_ms: AtomicI64::new(0),
            audio_track_count: std::sync::atomic::AtomicI32::new(1),
            audio_track_current: std::sync::atomic::AtomicI32::new(0),
            error: Mutex::new(None),
            start: Mutex::new(StartState {
                prepared: false,
                failed: None,
            }),
            cv: Condvar::new(),
            seek_done: Mutex::new(true),
            seek_cv: Condvar::new(),
            closing: AtomicBool::new(false),
            rect: Mutex::new(None),
            visible: AtomicBool::new(false),
        }
    }

    fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker();
        }
    }

    fn handle(&self) -> Option<PlayerH> {
        let value = self.handle.load(Ordering::Acquire) as PlayerH;
        (!value.is_null()).then_some(value)
    }

    fn set_error(&self, message: String) {
        if let Ok(mut error) = self.error.lock()
            && error.is_none()
        {
            *error = Some(message.clone());
        }
        if let Ok(mut start) = self.start.lock()
            && start.failed.is_none()
        {
            start.failed = Some(message);
        }
        if let Ok(mut done) = self.seek_done.lock() {
            *done = true;
        }
        self.cv.notify_all();
        self.seek_cv.notify_all();
        self.wake();
    }
}

unsafe extern "C" fn on_prepared(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: data is the Arc::as_ptr of the Shared kept alive by Playback until destroy.
    let shared = unsafe { &*(data as *const Shared) };
    if let Ok(mut start) = shared.start.lock() {
        start.prepared = true;
    }
    shared.cv.notify_all();
    shared.wake();
}

unsafe extern "C" fn on_completed(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: data is the Shared pointer registered with the player callbacks.
    let shared = unsafe { &*(data as *const Shared) };
    shared.ended.store(true, Ordering::Release);
    shared.buffering.store(100, Ordering::Release);
    shared.wake();
}

unsafe extern "C" fn on_error(code: c_int, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: data is the Shared pointer registered with the player callbacks.
    let shared = unsafe { &*(data as *const Shared) };
    shared.set_error(format!("AVPlay error {code}"));
}

unsafe extern "C" fn on_seek_completed(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: data is the Shared pointer kept alive by Playback until destroy.
    let shared = unsafe { &*(data as *const Shared) };
    if let Ok(mut done) = shared.seek_done.lock() {
        *done = true;
    }
    shared.seek_cv.notify_all();
    shared.wake();
}

unsafe extern "C" fn on_buffering(percent: c_int, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: data is the Shared pointer registered with the player callbacks.
    let shared = unsafe { &*(data as *const Shared) };
    let percent = percent.clamp(0, 100) as u64;
    shared.buffering.store(percent, Ordering::Release);
    shared.wake();
}

fn cleanup_player(api: &Api, handle: PlayerH, shared: &Arc<Shared>) {
    if handle.is_null() {
        return;
    }
    shared.handle.store(0, Ordering::Release);
    // SAFETY: the handle is live and callbacks are unset before teardown.
    unsafe {
        (api.set_completed_cb)(handle, None, null_mut());
        (api.set_error_cb)(handle, None, null_mut());
        (api.set_buffering_cb)(handle, None, null_mut());
        (api.stop)(handle);
        (api.unprepare)(handle);
        (api.destroy)(handle);
    }
}

type ControlTask = Box<dyn FnOnce() + Send>;

enum ControlMessage {
    Task(ControlTask),
    Seek(c_int),
    Stop,
}

/// Brief coalescing window for a seek burst: each newer target extends the window, so a
/// continuous scrub/step burst waits for the user to settle and sends only the final target
/// once instead of blocking the AVPlay worker on every intermediate position. A non-seek
/// control in front of later seeks is kept in order (returned to `deferred`), so pause/play or
/// teardown never overtake an earlier seek.
fn wait_for_newer_seek(
    mut target: c_int,
    rx: &std::sync::mpsc::Receiver<ControlMessage>,
    deferred: &mut std::collections::VecDeque<ControlMessage>,
    window: Duration,
) -> (c_int, usize) {
    let mut dropped = 0;
    let mut deadline = Instant::now() + window;
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(deadline.saturating_duration_since(now)) {
            Ok(ControlMessage::Seek(newer)) => {
                target = newer;
                dropped += 1;
                deadline = Instant::now() + window;
            }
            Ok(other) => {
                deferred.push_back(other);
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    (target, dropped)
}

struct SeekOutcome {
    call_ms: f64,
    wait_ms: f64,
    completed: bool,
    rc: c_int,
    pause_ms: f64,
    resume_ms: f64,
}

/// Serialize one AVPlay seek. The API is asynchronous: the next seek, pause or start before
/// the completion callback returns PLAYER_ERROR_SEEK_FAILED (-26476511) or
/// PLAYER_ERROR_INVALID_OPERATION. Wait for completion (bounded, and interruptible by
/// teardown) so the worker can safely coalesce any newer targets while a seek is in flight.
fn issue_seek(shared: &Arc<Shared>, milliseconds: c_int) -> SeekOutcome {
    let mut outcome = SeekOutcome {
        call_ms: 0.0,
        wait_ms: 0.0,
        completed: false,
        rc: 0,
        pause_ms: 0.0,
        resume_ms: 0.0,
    };
    if shared.closing.load(Ordering::Acquire) {
        return outcome;
    }
    let Some(handle) = shared.handle() else {
        return outcome;
    };
    let Ok(api) = api() else {
        return outcome;
    };
    // Pausing before a seek cuts AVPlay's completion time roughly in half on the S90C; the
    // pause/start order also matches the API's "no controls during a seek" contract.
    let resume_after = !shared.paused.load(Ordering::Acquire);
    let pause_started = Instant::now();
    let did_pause = if resume_after {
        // SAFETY: handle is live and no seek is in flight on this serialized worker.
        unsafe { (api.pause)(handle) == 0 }
    } else {
        false
    };
    outcome.pause_ms = pause_started.elapsed().as_secs_f64() * 1000.0;
    if let Ok(mut done) = shared.seek_done.lock() {
        *done = false;
    }
    let data = Arc::as_ptr(shared) as *mut c_void;
    let call_started = Instant::now();
    // SAFETY: handle is live; shared stays alive until Playback drops after this worker joins.
    let rc = unsafe {
        (api.set_play_position)(handle, milliseconds, false, Some(on_seek_completed), data)
    };
    outcome.rc = rc;
    outcome.call_ms = call_started.elapsed().as_secs_f64() * 1000.0;
    let resume = |outcome: &mut SeekOutcome| {
        if did_pause && !shared.paused.load(Ordering::Acquire) {
            let started = Instant::now();
            // SAFETY: the previous seek completed (or never started), so start is valid.
            unsafe {
                (api.start)(handle);
            }
            outcome.resume_ms = started.elapsed().as_secs_f64() * 1000.0;
        }
    };
    if rc != 0 {
        if let Ok(mut done) = shared.seek_done.lock() {
            *done = true;
        }
        shared.seek_cv.notify_all();
        resume(&mut outcome);
        return outcome;
    }
    let wait_started = Instant::now();
    // HLS remux/transcode seeks can take >3 s while the server builds the target segment; wait
    // long enough for completion, and ALWAYS resume if we paused for the seek so a slow seek can
    // never leave playback frozen paused.
    let deadline = wait_started + Duration::from_secs(8);
    if let Ok(mut done) = shared.seek_done.lock() {
        while !*done && !shared.closing.load(Ordering::Acquire) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let wait = deadline.saturating_duration_since(now);
            let (guard, result) = shared
                .seek_cv
                .wait_timeout(done, wait)
                .unwrap_or_else(|error| error.into_inner());
            done = guard;
            if result.timed_out() {
                break;
            }
        }
        outcome.completed = *done;
    }
    outcome.wait_ms = wait_started.elapsed().as_secs_f64() * 1000.0;
    if !shared.closing.load(Ordering::Acquire) {
        resume(&mut outcome);
    }
    outcome
}

/// Queries AVPlay's clock on the player worker thread and publishes a cached value for the UI.
fn refresh_clock(shared: &Shared) {
    let Some(handle) = shared.handle() else {
        return;
    };
    let Ok(api) = api() else {
        return;
    };
    let mut position: c_int = 0;
    // SAFETY: the handle is kept alive while Playback owns the shared slot.
    let position_rc = unsafe { (api.get_play_position)(handle, &mut position) };
    if position_rc == 0 && position >= 0 {
        shared
            .position_ms
            .store(i64::from(position), Ordering::Release);
    }
    let mut duration: c_int = 0;
    // SAFETY: same live player handle.
    let duration_rc = unsafe { (api.get_duration)(handle, &mut duration) };
    if duration_rc == 0 && duration > 0 {
        shared
            .duration_ms
            .store(i64::from(duration), Ordering::Release);
    }
}

struct Playback {
    shared: Arc<Shared>,
    /// Blocking AVPlay controls run on one ordered worker thread so pause/seek never hold the
    /// UI frame handler. The queue is FIFO, so quick play/pause toggles reach AVPlay in order.
    control_tx: std::sync::Mutex<Option<std::sync::mpsc::Sender<ControlMessage>>>,
    control_join: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Playback {
    fn new(shared: Arc<Shared>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<ControlMessage>();
        let worker_shared = Arc::clone(&shared);
        let join = std::thread::Builder::new()
            .name("avplay-controls".into())
            .spawn(move || {
                let mut deferred: std::collections::VecDeque<ControlMessage> =
                    std::collections::VecDeque::new();
                loop {
                    let message = if let Some(message) = deferred.pop_front() {
                        message
                    } else {
                        match rx.recv_timeout(Duration::from_millis(100)) {
                            Ok(message) => message,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                refresh_clock(&worker_shared);
                                continue;
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    };
                    match message {
                        ControlMessage::Task(task) => task(),
                        ControlMessage::Seek(target) => {
                            let (target, dropped) = wait_for_newer_seek(
                                target,
                                &rx,
                                &mut deferred,
                                Duration::from_millis(70),
                            );
                            let outcome = issue_seek(&worker_shared, target);
                            if crate::profile_enabled() {
                                crate::profile_line(&format!(
                                    "avplay seek target_ms={target} coalesced={dropped} call_ms={:.2} wait_ms={:.2} completed={} rc={} pause_ms={:.2} resume_ms={:.2}",
                                    outcome.call_ms,
                                    outcome.wait_ms,
                                    outcome.completed,
                                    outcome.rc,
                                    outcome.pause_ms,
                                    outcome.resume_ms
                                ));
                            }
                        }
                        ControlMessage::Stop => return,
                    }
                    refresh_clock(&worker_shared);
                }
            })
            .ok();
        Self {
            shared,
            control_tx: std::sync::Mutex::new(Some(tx)),
            control_join: std::sync::Mutex::new(join),
        }
    }

    fn enqueue_control(&self, task: impl FnOnce() + Send + 'static) {
        let Ok(slot) = self.control_tx.lock() else {
            return;
        };
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send(ControlMessage::Task(Box::new(task)));
        }
    }

    fn enqueue_seek(&self, milliseconds: c_int) {
        let Ok(slot) = self.control_tx.lock() else {
            return;
        };
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send(ControlMessage::Seek(milliseconds));
        }
    }

    fn control_handle(&self) -> Option<usize> {
        self.shared.handle().map(|handle| handle as usize)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        // Wake the worker at once instead of waiting for its 100 ms clock poll or an in-flight
        // seek; queued controls still run in order before the stop message.
        self.shared.closing.store(true, Ordering::Release);
        self.shared.seek_cv.notify_all();
        if let Ok(mut active) = ACTIVE.lock() {
            let same = active
                .as_ref()
                .is_some_and(|weak| weak.as_ptr() == Arc::as_ptr(&self.shared));
            if same {
                *active = None;
            }
        }
        let sender = self.control_tx.lock().ok().and_then(|mut slot| slot.take());
        if let Some(tx) = sender {
            let _ = tx.send(ControlMessage::Stop);
        }
        let join = self
            .control_join
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let handle_raw = self.shared.handle.swap(0, Ordering::AcqRel);
        // Keep `Shared` alive until callbacks are cleared and `player_destroy` finishes so an
        // in-flight AVPlay callback can never observe a freed `Shared`.
        let shared_keepalive = Arc::clone(&self.shared);
        let teardown = move || {
            let _guard = TEARDOWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(join) = join {
                let _ = join.join();
            }
            let handle = handle_raw as PlayerH;
            if !handle.is_null()
                && let Ok(api) = api()
            {
                // SAFETY: handle was created by player_create and belongs to this Playback.
                unsafe {
                    (api.set_completed_cb)(handle, None, null_mut());
                    (api.set_error_cb)(handle, None, null_mut());
                    (api.set_buffering_cb)(handle, None, null_mut());
                    (api.stop)(handle);
                    (api.unprepare)(handle);
                    (api.destroy)(handle);
                }
            }
            drop(shared_keepalive);
        };
        // Offload AVPlay stop/unprepare/destroy off the UI thread so pressing Back returns to
        // Home/Detail immediately instead of stalling for 300–1000 ms on HLS/codec teardown.
        if std::thread::Builder::new()
            .name("avplay-teardown".into())
            .spawn(teardown)
            .is_err()
        {
            // Fallback if thread creation ever fails: keep the handle clean synchronously.
            let _guard = TEARDOWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let handle = handle_raw as PlayerH;
            if !handle.is_null()
                && let Ok(api) = api()
            {
                unsafe {
                    (api.set_completed_cb)(handle, None, null_mut());
                    (api.set_error_cb)(handle, None, null_mut());
                    (api.set_buffering_cb)(handle, None, null_mut());
                    (api.stop)(handle);
                    (api.unprepare)(handle);
                    (api.destroy)(handle);
                }
            }
        }
    }
}

impl TizenPlayer for Playback {
    fn position_ms(&self) -> i64 {
        self.shared.position_ms.load(Ordering::Acquire)
    }

    fn duration_ms(&self) -> Option<i64> {
        let duration = self.shared.duration_ms.load(Ordering::Acquire);
        (duration > 0).then_some(duration)
    }

    fn set_paused(&self, paused: bool) {
        let Some(handle) = self.control_handle() else {
            return;
        };
        self.shared.paused.store(paused, Ordering::Release);
        self.enqueue_control(move || {
            let Ok(api) = api() else {
                return;
            };
            let handle = handle as PlayerH;
            // SAFETY: the player handle outlives this task; Drop joins the queue before destroy.
            unsafe {
                if paused {
                    (api.pause)(handle);
                } else {
                    (api.start)(handle);
                }
            }
        });
    }

    fn is_paused(&self) -> bool {
        self.shared.paused.load(Ordering::Acquire)
    }

    fn seek_ms(&self, position_ms: i64) {
        if self.shared.handle().is_none() {
            return;
        }
        let milliseconds = position_ms.clamp(0, i64::from(c_int::MAX)) as c_int;
        self.shared.ended.store(false, Ordering::Release);
        self.enqueue_seek(milliseconds);
    }

    fn set_rate(&self, rate: f64) {
        let Some(handle) = self.control_handle() else {
            return;
        };
        self.enqueue_control(move || {
            let Ok(api) = api() else {
                return;
            };
            let handle = handle as PlayerH;
            // SAFETY: the player handle outlives this task.
            unsafe {
                (api.set_playback_rate)(handle, rate as f32);
            }
        });
    }

    fn set_volume(&self, volume: f64) {
        let volume = volume.clamp(0.0, 1.0);
        self.shared
            .volume
            .store(volume.to_bits(), Ordering::Release);
        let Some(handle) = self.control_handle() else {
            return;
        };
        self.enqueue_control(move || {
            let Ok(api) = api() else {
                return;
            };
            let handle = handle as PlayerH;
            let volume = volume as f32;
            // SAFETY: the player handle outlives this task.
            unsafe {
                (api.set_volume)(handle, volume, volume);
            }
        });
    }

    fn volume(&self) -> f64 {
        f64::from_bits(self.shared.volume.load(Ordering::Acquire))
    }

    fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Release);
        let Some(handle) = self.control_handle() else {
            return;
        };
        self.enqueue_control(move || {
            let Ok(api) = api() else {
                return;
            };
            let handle = handle as PlayerH;
            // SAFETY: the player handle outlives this task.
            unsafe {
                (api.set_mute)(handle, muted);
            }
        });
    }

    fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Acquire)
    }

    fn audio_tracks(&self) -> (i32, i32) {
        // Lock-free cached values: `view()` calls this on every OSD / settings frame on the UI
        // thread, so it must never block on AVPlay's media pipeline lock.
        let count = self.shared.audio_track_count.load(Ordering::Acquire).max(1);
        let current = self
            .shared
            .audio_track_current
            .load(Ordering::Acquire)
            .max(0);
        (count, current)
    }

    fn select_audio(&self, ordinal: i32) {
        let Some(handle) = self.control_handle() else {
            return;
        };
        if ordinal < 0 {
            return;
        }
        self.shared
            .audio_track_current
            .store(ordinal, Ordering::Release);
        let shared = Arc::clone(&self.shared);
        self.enqueue_control(move || {
            let Ok(api) = api() else {
                return;
            };
            let handle = handle as PlayerH;
            // SAFETY: the player handle outlives this task.
            unsafe {
                (api.select_track)(handle, PLAYER_STREAM_TYPE_AUDIO, ordinal as c_int);
            }
            refresh_audio_tracks(&shared);
            shared.wake();
        });
    }

    fn buffering(&self) -> Option<u32> {
        let percent = self.shared.buffering.load(Ordering::Acquire) as u32;
        (percent < 100).then_some(percent)
    }

    fn error(&self) -> Option<String> {
        self.shared.error.lock().ok().and_then(|slot| slot.clone())
    }

    fn has_ended(&self) -> bool {
        self.shared.ended.load(Ordering::Acquire)
    }

    fn stop(&self) {
        let Some(handle) = self.shared.handle() else {
            return;
        };
        if let Ok(api) = api() {
            // SAFETY: handle is a live player handle.
            unsafe {
                (api.set_display_visible)(handle, false);
                (api.stop)(handle);
            }
        }
        self.shared.ended.store(true, Ordering::Release);
        self.shared.paused.store(true, Ordering::Release);
        self.shared.visible.store(false, Ordering::Release);
    }
}

fn physical_rect(rect: [f32; 4], scale: f32) -> [c_int; 4] {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    [
        (rect[0] * scale).round().max(0.0) as c_int,
        (rect[1] * scale).round().max(0.0) as c_int,
        (rect[2] * scale).round().max(1.0) as c_int,
        (rect[3] * scale).round().max(1.0) as c_int,
    ]
}

fn update_display_for(shared: &Arc<Shared>, rect: Option<[f32; 4]>) {
    let Some(handle) = shared.handle() else {
        return;
    };
    let Ok(api) = api() else {
        return;
    };
    let scale = f32::from_bits(SCALE_BITS.load(Ordering::Acquire));
    let wanted = rect.map(|value| physical_rect(value, scale));
    let mut last = shared
        .rect
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if *last == wanted {
        return;
    }
    match wanted {
        Some([x, y, width, height]) => {
            // SAFETY: handle is a live player handle.
            unsafe {
                let _ = (api.set_display_roi_area)(handle, x, y, width, height);
                let _ = (api.set_display_mode)(handle, PLAYER_DISPLAY_MODE_DST_ROI);
                let _ = (api.set_display_visible)(handle, true);
            }
            shared.visible.store(true, Ordering::Release);
        }
        None => {
            // SAFETY: handle is a live player handle.
            unsafe {
                let _ = (api.set_display_visible)(handle, false);
            }
            shared.visible.store(false, Ordering::Release);
        }
    }
    *last = wanted;
}

fn refresh_audio_tracks(shared: &Shared) {
    let Some(handle) = shared.handle() else {
        return;
    };
    let Ok(api) = api() else {
        return;
    };
    let mut count: c_int = 0;
    let mut current: c_int = 0;
    // SAFETY: handle is a live player handle and both outputs are valid pointers.
    let count_rc = unsafe { (api.get_track_count)(handle, PLAYER_STREAM_TYPE_AUDIO, &mut count) };
    // SAFETY: same as above.
    let current_rc =
        unsafe { (api.get_current_track)(handle, PLAYER_STREAM_TYPE_AUDIO, &mut current) };
    if count_rc == 0 && count > 0 {
        shared.audio_track_count.store(count, Ordering::Release);
    }
    if current_rc == 0 && current >= 0 {
        shared.audio_track_current.store(current, Ordering::Release);
    }
}

pub fn update_display(rect: Option<[f32; 4]>) {
    let shared = ACTIVE
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().and_then(Weak::upgrade));
    if let Some(shared) = shared {
        update_display_for(&shared, rect);
    }
}

pub fn hide_display() {
    update_display(None);
}

struct AvBackend;

fn create_and_prepare(
    api: &Api,
    shared: &Arc<Shared>,
    url: &str,
    window: usize,
    audio_only: bool,
) -> Result<usize, String> {
    // Wait for any in-flight async teardown of a previous Playback to release the hardware
    // decoder before creating a new AVPlay handle.
    let _teardown_done = TEARDOWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    drop(_teardown_done);
    let mut handle: PlayerH = null_mut();
    // SAFETY: handle is a valid out pointer.
    let rc = unsafe { (api.create)(&mut handle) };
    if rc != 0 || handle.is_null() {
        return Err(format!("AVPlay player_create failed ({rc})"));
    }
    shared.handle.store(handle as usize, Ordering::Release);
    let data = Arc::as_ptr(shared) as *mut c_void;
    // SAFETY: callbacks receive data while Playback keeps the Arc alive.
    unsafe {
        (api.set_completed_cb)(handle, Some(on_completed), data);
        (api.set_error_cb)(handle, Some(on_error), data);
        (api.set_buffering_cb)(handle, Some(on_buffering), data);
    }
    if audio_only {
        // SAFETY: handle is in the idle state.
        let rc = unsafe { (api.set_audio_only)(handle, true) };
        if rc != 0 {
            cleanup_player(api, handle, shared);
            return Err(format!("AVPlay audio-only setup failed ({rc})"));
        }
    } else {
        if window == 0 {
            cleanup_player(api, handle, shared);
            return Err("The TV window is not ready for AVPlay.".into());
        }
        // SAFETY: player_set_display runs on the UI thread and the window pointer is live.
        let rc = unsafe {
            (api.set_display)(handle, PLAYER_DISPLAY_TYPE_OVERLAY, window as *mut c_void)
        };
        if rc != 0 {
            cleanup_player(api, handle, shared);
            return Err(format!("AVPlay set_display failed ({rc})"));
        }
        // SAFETY: handle is a live player handle.
        unsafe {
            let _ = (api.set_display_mode)(handle, PLAYER_DISPLAY_MODE_DST_ROI);
            let _ = (api.set_display_visible)(handle, false);
        }
    }
    let Ok(uri) = CString::new(url) else {
        cleanup_player(api, handle, shared);
        return Err("The playback URL contains a NUL byte.".into());
    };
    // SAFETY: handle is idle and uri is a valid NUL-terminated string for this call.
    let rc = unsafe { (api.set_uri)(handle, uri.as_ptr()) };
    if rc != 0 {
        cleanup_player(api, handle, shared);
        return Err(format!("AVPlay set_uri failed ({rc})"));
    }
    // Lower Tizen's default 4-5 s HTTP prebuffer to 1.0 s prebuffer / 1.5 s rebuffer so LAN
    // Jellyfin playback starts and resumes from seeks quickly instead of sitting in Buffering.
    if !audio_only && let Some(set_buf) = api.set_streaming_buffering_time {
        // SAFETY: handle is in PLAYER_STATE_IDLE as required by player_set_streaming_buffering_time.
        unsafe {
            let _ = set_buf(handle, 1000, 1500);
        }
    }
    // SAFETY: handle is idle and the callback data is kept alive by the Playback.
    let rc = unsafe { (api.prepare_async)(handle, Some(on_prepared), data) };
    if rc != 0 {
        cleanup_player(api, handle, shared);
        return Err(format!("AVPlay prepare_async failed ({rc})"));
    }
    Ok(handle as usize)
}

fn wait_until_prepared(shared: &Arc<Shared>, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let mut state = shared
        .start
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    loop {
        if let Some(error) = state.failed.clone() {
            return Err(error);
        }
        if state.prepared {
            return Ok(());
        }
        let now = Instant::now();
        if now >= deadline {
            return Err("AVPlay prepare timed out.".into());
        }
        let wait = deadline.saturating_duration_since(now);
        let (guard, result) = shared
            .cv
            .wait_timeout(state, wait)
            .unwrap_or_else(|error| error.into_inner());
        state = guard;
        if result.timed_out() && !state.prepared && state.failed.is_none() {
            return Err("AVPlay prepare timed out.".into());
        }
    }
}

impl TizenPlayerBackend for AvBackend {
    fn start(
        &self,
        url: &str,
        start_ms: Option<i64>,
        _passthrough: bool,
        waker: Option<Waker>,
    ) -> Result<(Box<dyn TizenPlayer>, Option<i64>), String> {
        let api = api()?;
        let window = WINDOW.load(Ordering::Acquire);
        if window == 0 {
            return Err("The TV window is not ready for AVPlay.".into());
        }
        let shared = Arc::new(Shared::new(waker));
        let (sender, receiver) = std::sync::mpsc::sync_channel::<Result<usize, String>>(1);
        let create_shared = Arc::clone(&shared);
        let url = url.to_string();
        on_main(Box::new(move || {
            let result = create_and_prepare(api, &create_shared, &url, window, false);
            let _ = sender.send(result);
        }));
        let handle = receiver
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "AVPlay start timed out waiting for the UI thread.".to_string())??;
        let handle = handle as PlayerH;
        let playback = Playback::new(Arc::clone(&shared));
        wait_until_prepared(&shared, Duration::from_secs(8))?;
        if let Ok(mut active) = ACTIVE.lock() {
            *active = Some(Arc::downgrade(&shared));
        }
        let mut started_ms = None;
        if let Some(target) = start_ms.filter(|ms| *ms > 0) {
            let target = target.min(i64::from(c_int::MAX)) as c_int;
            // SAFETY: handle is a live prepared player.
            let rc = unsafe { (api.set_play_position)(handle, target, false, None, null_mut()) };
            if rc == 0 {
                started_ms = Some(i64::from(target));
            }
        }
        // SAFETY: handle is prepared and ready to start.
        let rc = unsafe { (api.start)(handle) };
        if rc != 0 {
            return Err(format!("AVPlay start failed ({rc})"));
        }
        if let Some(started) = started_ms {
            shared.position_ms.store(started, Ordering::Release);
        }
        refresh_clock(&shared);
        refresh_audio_tracks(&shared);
        let rect = runefin::tizen::video_rect();
        update_display_for(&shared, rect);
        Ok((Box::new(playback), started_ms))
    }

    fn start_audio(&self, url: &str) -> Result<Box<dyn TizenPlayer>, String> {
        let api = api()?;
        let shared = Arc::new(Shared::new(None));
        let (sender, receiver) = std::sync::mpsc::sync_channel::<Result<usize, String>>(1);
        let create_shared = Arc::clone(&shared);
        let url = url.to_string();
        on_main(Box::new(move || {
            let result = create_and_prepare(api, &create_shared, &url, 0, true);
            let _ = sender.send(result);
        }));
        let handle = receiver
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "AVPlay start timed out waiting for the UI thread.".to_string())??;
        let handle = handle as PlayerH;
        let playback = Playback::new(Arc::clone(&shared));
        wait_until_prepared(&shared, Duration::from_secs(8))?;
        // SAFETY: handle is prepared and ready to start.
        let rc = unsafe { (api.start)(handle) };
        if rc != 0 {
            return Err(format!("AVPlay start failed ({rc})"));
        }
        refresh_clock(&shared);
        Ok(Box::new(playback))
    }
}

#[cfg(test)]
mod tests {
    use super::{ControlMessage, wait_for_newer_seek};
    use std::collections::VecDeque;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn consecutive_seeks_coalesce_to_the_latest_and_keep_controls_ordered() {
        let (tx, rx) = mpsc::channel();
        tx.send(ControlMessage::Seek(200)).expect("seek b");
        tx.send(ControlMessage::Task(Box::new(|| {})))
            .expect("pause/play");
        tx.send(ControlMessage::Seek(300)).expect("seek c");
        let mut deferred = VecDeque::new();
        assert_eq!(
            wait_for_newer_seek(100, &rx, &mut deferred, Duration::from_millis(70)),
            (200, 1)
        );
        assert!(matches!(
            deferred.pop_front(),
            Some(ControlMessage::Task(_))
        ));
        assert!(matches!(rx.try_recv(), Ok(ControlMessage::Seek(300))));
    }
}
