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
    })
}

fn field_symbol<T: Copy>(library: *mut c_void, name: &str) -> Result<T, String> {
    symbol(library, name)
}

static MAIN_QUEUE: Mutex<Vec<Box<dyn FnOnce() + Send>>> = Mutex::new(Vec::new());
static WINDOW: AtomicUsize = AtomicUsize::new(0);
static SCALE_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static ACTIVE: Mutex<Option<Weak<Shared>>> = Mutex::new(None);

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
    error: Mutex<Option<String>>,
    start: Mutex<StartState>,
    cv: Condvar,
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
            error: Mutex::new(None),
            start: Mutex::new(StartState {
                prepared: false,
                failed: None,
            }),
            cv: Condvar::new(),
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
        self.cv.notify_all();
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
    Stop,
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
                loop {
                    match rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(ControlMessage::Task(task)) => task(),
                        Ok(ControlMessage::Stop) => return,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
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

    fn control_handle(&self) -> Option<usize> {
        self.shared.handle().map(|handle| handle as usize)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        // Wake the worker at once instead of waiting for its 100 ms clock poll; queued controls
        // still run in order before the stop message.
        let sender = self.control_tx.lock().ok().and_then(|mut slot| slot.take());
        if let Some(tx) = sender {
            let _ = tx.send(ControlMessage::Stop);
        }
        if let Ok(mut slot) = self.control_join.lock()
            && let Some(join) = slot.take()
        {
            let _ = join.join();
        }
        let handle = self.shared.handle.swap(0, Ordering::AcqRel) as PlayerH;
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
        if let Ok(mut active) = ACTIVE.lock() {
            let same = active
                .as_ref()
                .is_some_and(|weak| weak.as_ptr() == Arc::as_ptr(&self.shared));
            if same {
                *active = None;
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
        let Some(handle) = self.control_handle() else {
            return;
        };
        let milliseconds = position_ms.clamp(0, i64::from(c_int::MAX)) as c_int;
        self.shared.ended.store(false, Ordering::Release);
        self.enqueue_control(move || {
            let Ok(api) = api() else {
                return;
            };
            let handle = handle as PlayerH;
            // SAFETY: the player handle outlives this task; no seek callback is needed for the next tick.
            unsafe {
                (api.set_play_position)(handle, milliseconds, false, None, null_mut());
            }
        });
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
        let Some(handle) = self.shared.handle() else {
            return (1, 1);
        };
        let Ok(api) = api() else {
            return (1, 1);
        };
        let mut count: c_int = 0;
        let mut current: c_int = 0;
        // SAFETY: handle is a live player handle and both outputs are valid pointers.
        let count_rc =
            unsafe { (api.get_track_count)(handle, PLAYER_STREAM_TYPE_AUDIO, &mut count) };
        // SAFETY: same as above.
        let current_rc =
            unsafe { (api.get_current_track)(handle, PLAYER_STREAM_TYPE_AUDIO, &mut current) };
        if count_rc == 0 && current_rc == 0 && count > 0 {
            (count, current.max(0))
        } else {
            (1, 1)
        }
    }

    fn select_audio(&self, ordinal: i32) {
        let Some(handle) = self.control_handle() else {
            return;
        };
        if ordinal < 0 {
            return;
        }
        self.enqueue_control(move || {
            let Ok(api) = api() else {
                return;
            };
            let handle = handle as PlayerH;
            // SAFETY: the player handle outlives this task.
            unsafe {
                (api.select_track)(handle, PLAYER_STREAM_TYPE_AUDIO, ordinal as c_int);
            }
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
