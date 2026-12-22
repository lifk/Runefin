//! Tizen native entrypoint. The .NET shell gets the Evas window's Wayland `wl_display` and
//! `wl_surface` from the C surface probe, then drives this library through the C ABI in
//! `include/runefin_tizen.h`. Rune's `LayerHost` owns the renderer and frame loop; the
//! shell owns the window, the Ecore animator, AVPlay and the Tizen lifecycle.

#![warn(unsafe_op_in_unsafe_fn)]

mod player;

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use runefin::tizen::{
    Key, KeyEvent, LayerHost, Mods, State, Waker,
    raw_window_handle::{
        RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
    },
    set_linux_display_handle,
};

/// Physical pixels and display scale of the Evas window. The logical viewport is
/// `width / scale` by `height / scale`, and a non-zero `big_screen` selects the 10-foot layout.
#[repr(C)]
pub struct RunefinTizenConfig {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub big_screen: c_int,
}

struct Host {
    host: LayerHost<State>,
    display: NonNull<c_void>,
    window: NonNull<c_void>,
    size: (u32, u32),
    scale: f32,
    dirty: bool,
    animating: bool,
    frame_deadline: Option<Instant>,
    wake_deadline: Option<Instant>,
    player_deadline: Option<Instant>,
}

/// Rune workers call the runtime waker from their own threads; the main-thread frame tick
/// drains this flag and renders the result.
static FRAME_WAKE: AtomicBool = AtomicBool::new(false);

/// How long an idle app waits between cheap wake checks. Input and worker wakes still set
/// dirty/wake state, so this only bounds how late a background completion is noticed.
const IDLE_POLL_MS: c_int = 50;

fn frame_delay(host: &Host, now: Instant) -> c_int {
    let wake = FRAME_WAKE.load(Ordering::Acquire);
    // EGL swap on the TV returns before the compositor has released the previous buffer, so a
    // zero-delay animation or worker-wake loop blocks inside the next frame's present/swap for
    // 100+ ms. Always respect `frame_deadline` between presented frames.
    if !wake && !host.dirty && !host.animating && host.wake_deadline.is_none() {
        return IDLE_POLL_MS;
    }
    let scheduled = if wake || host.dirty {
        now
    } else {
        host.wake_deadline.unwrap_or(now)
    };
    let mut deadline = host.frame_deadline.map_or(scheduled, |p| scheduled.max(p));
    // Continuation animation frames (without new input) pace to 2 vsyncs (30 Hz) so Mali-G51
    // finishes rasterizing before the next present instead of hitting 120-150 ms eglSwapBuffers
    // queue stalls. New input (`host.dirty`) still fires on the very next vsync (16.67 ms).
    if host.animating
        && !host.dirty
        && !wake
        && let Some(prev) = host.frame_deadline
    {
        deadline = deadline.max(prev + Duration::from_micros(16_667));
    }
    if deadline <= now {
        return 0;
    }
    let millis = deadline.duration_since(now).as_micros().div_ceil(1000);
    millis.clamp(1, IDLE_POLL_MS as u128) as c_int
}

fn profile_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("RUNEFIN_TIZEN_PROFILE").is_some())
}

fn profile_line(line: &str) {
    if let Some(path) = std::env::var_os("RUNEFIN_TIZEN_PROFILE_FILE")
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        use std::io::Write as _;
        let _ = writeln!(file, "{line}");
        return;
    }
    eprintln!("{line}");
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    static LAST_ERROR: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_error(message: impl Into<String>) {
    let text = message.into();
    eprintln!("runefin-tizen: {text}");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/home/owner/.cache/runefin-native-errors.log")
    {
        use std::io::Write as _;
        let _ = writeln!(file, "{text}");
    }
    LAST_ERROR.with(|slot| {
        let mut bytes = slot.borrow_mut();
        bytes.clear();
        bytes.extend(text.bytes().filter(|byte| *byte != 0));
        bytes.push(0);
    });
}

fn clear_error() {
    LAST_ERROR.with(|slot| slot.borrow_mut().clear());
}

fn viewport(size: (u32, u32), scale: f32) -> (f32, f32) {
    (
        size.0 as f32 / scale.max(1.0),
        size.1 as f32 / scale.max(1.0),
    )
}

fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOST.with(|cell| {
        let mut slot = cell.try_borrow_mut().ok()?;
        slot.as_mut().map(f)
    })
}

fn stop_current() {
    player::hide_display();
    let previous = HOST.with(|cell| cell.borrow_mut().take());
    if let Some(mut previous) = previous {
        previous.host.runtime_mut().state.shutdown();
        previous.host.detach_surface();
        drop(previous);
    }
    player::clear_window();
    // The shell owns the Evas display connection; clear Rune's registration before it can go
    // away so no cached GLES instance outlives the pointer.
    set_linux_display_handle(None);
}

/// Starts the embedded app on the Wayland surface behind the ElmSharp window. Returns 0 when
/// the GPU and the first surface are ready, non-zero on failure; `runefin_tizen_last_error`
/// then names the failure.
///
/// # Safety
/// `display` and `window` must be live Wayland display/surface pointers on the calling (UI)
/// thread and must outlive the host until `runefin_tizen_stop`. `config` must point to a valid
/// config for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn runefin_tizen_start(
    display: *mut c_void,
    window: *mut c_void,
    config: *const RunefinTizenConfig,
) -> c_int {
    clear_error();
    if config.is_null() {
        set_error("config pointer is null");
        return -1;
    }
    // SAFETY: the caller passes a valid config pointer for this call.
    let config = unsafe { &*config };
    if config.width == 0 || config.height == 0 {
        set_error("window size is zero");
        return -2;
    }
    let Some(display) = NonNull::new(display) else {
        set_error("wl_display pointer is null");
        return -3;
    };
    let Some(window) = NonNull::new(window) else {
        set_error("wl_surface pointer is null");
        return -4;
    };
    let scale = if config.scale.is_finite() && config.scale > 0.0 {
        config.scale
    } else {
        1.0
    };
    // Tizen TVs expose GLES/EGL on Wayland, not Vulkan. Rune reads this when it creates its GPU
    // instance below; .NET's managed Environment.SetEnvironmentVariable does not reach the native
    // environment, so set it here on the host side.
    // SAFETY: called from the UI thread before Rune starts any GPU workers, and Rune is the only
    // reader of RUNE_GPU_BACKEND in this process.
    unsafe { std::env::set_var("RUNE_GPU_BACKEND", "gl") };
    // GLES has no sRGB texture-view alias; use Rune's single-tap GL image path.
    unsafe { std::env::set_var("RUNE_GL_SRGB_IMAGE_FAST", "1") };
    // Whole-pixel scroll snapping keeps PaintKeep scroll-shift reuse on Tizen's fixed DPI.
    if std::env::var_os("RUNE_SCROLL_PIXEL_SNAP").is_none() {
        unsafe { std::env::set_var("RUNE_SCROLL_PIXEL_SNAP", "1") };
    }
    unsafe { std::env::set_var("RUNE_GL_HOT_PIPELINES", "1") };
    // Optional TV-side profiling: create /home/owner/.cache/runefin-native-profile on the
    // device to enable the backend/host frame counters and a removable shader-program cache.
    if std::path::Path::new("/home/owner/.cache/runefin-native-profile").exists() {
        unsafe { std::env::set_var("RUNE_GLES_PROFILE", "1") };
        unsafe { std::env::set_var("RUNE_GLES_PROFILE_FILE", "/tmp/runefin-gles-profile.log") };
        unsafe {
            std::env::set_var(
                "RUNE_GLES_CACHE_DIR",
                "/home/owner/.cache/runefin-gles-profile-cache",
            )
        };
        unsafe { std::env::set_var("RUNEFIN_TIZEN_PROFILE", "1") };
        unsafe {
            std::env::set_var(
                "RUNEFIN_TIZEN_PROFILE_FILE",
                "/tmp/runefin-tizen-profile.log",
            )
        };
    }
    // GLES damage planning costs more than the full-frame fill it saves on the S90C; redraw
    // whole dirty frames on Tizen (the host still skips idle ticks entirely).
    if std::env::var_os("RUNE_WHOLE_FRAMES").is_none() {
        unsafe { std::env::set_var("RUNE_WHOLE_FRAMES", "1") };
    }
    // Bound synchronous lazy text shaping inside a Tizen paint so a newly revealed paragraph
    // cannot blow a whole 60 Hz frame; Rune's background text fill continues on follow-up frames.
    if std::env::var_os("RUNE_PAINT_TEXT_FILL_BUDGET_US").is_none() {
        unsafe {
            std::env::set_var("RUNE_PAINT_TEXT_FILL_BUDGET_US", "1500");
        }
    }
    if std::env::var_os("RUNE_TEXT_PREFETCH_VIEWPORTS").is_none() {
        unsafe {
            std::env::set_var("RUNE_TEXT_PREFETCH_VIEWPORTS", "8.0");
        }
    }
    if profile_enabled() {
        profile_line("runefin-tizen start profile-enabled");
    }
    stop_current();
    let raw_display = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display));
    let raw_window = RawWindowHandle::Wayland(WaylandWindowHandle::new(window));
    // Rune's Linux GLES/EGL instance needs the live Wayland display connection, not just the raw
    // handle passed to surface creation; the shell keeps it alive until the stop call.
    set_linux_display_handle(Some(raw_display));
    player::init();
    player::set_scale(scale);
    let viewport = viewport((config.width, config.height), scale);
    let wake: Waker = Arc::new(|| {
        FRAME_WAKE.store(true, Ordering::Release);
    });
    // Prefer a transparent surface so the AVPlay video plane can show through the in-app
    // video hole. Some GLES configs do not advertise alpha compositing; fall back to opaque
    // instead of failing the whole app.
    let app = runefin::tizen::app(config.big_screen != 0, scale, true);
    let wake_clone = Arc::clone(&wake);
    // SAFETY: the pointers come from the shell's live Evas window and outlive the host; this
    // function runs on the UI thread as required by LayerHost.
    let host = match unsafe {
        LayerHost::from_window_handle_app(raw_display, raw_window, app, viewport, scale, true, wake)
    } {
        Ok(host) => Ok(host),
        Err(first) => {
            let app = runefin::tizen::app(config.big_screen != 0, scale, false);
            // SAFETY: same live handles, still on the UI thread.
            unsafe {
                LayerHost::from_window_handle_app(
                    raw_display,
                    raw_window,
                    app,
                    viewport,
                    scale,
                    true,
                    wake_clone,
                )
            }
            .map_err(|second| format!("{first}; opaque fallback: {second}"))
        }
    };
    match host {
        Ok(mut host) => {
            // The S90C's GLES path spends ~90 ms on one backdrop blur on the movie detail
            // screen. Rune's Reduce Transparency switch removes backdrop blur passes at paint
            // time; the theme supplies opaque-enough fills for those panels on Tizen.
            // Smooth 1-pass TV motion (scroll glides, gliding focus ring, offset transitions)
            // stays on by default unless the user explicitly enables Reduce Motion in Settings.
            host.runtime_mut().set_system_reduced_transparency(true);
            HOST.with(|cell| {
                *cell.borrow_mut() = Some(Host {
                    host,
                    display,
                    window,
                    size: (config.width, config.height),
                    scale,
                    dirty: true,
                    animating: true,
                    frame_deadline: None,
                    wake_deadline: None,
                    player_deadline: None,
                });
            });
            0
        }
        Err(message) => {
            set_linux_display_handle(None);
            set_error(format!("surface setup failed: {message}"));
            -5
        }
    }
}

/// Advances the runtime and presents only when the app needs a frame. Returns the delay in
/// milliseconds until the next call: 0 while animating or for an immediate wake request, a
/// timer deadline for the rest, and at most `IDLE_POLL_MS` while idle so worker wakes are
/// noticed without spinning the main loop or redrawing a static screen.
#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_frame() -> c_int {
    player::drain_main();
    let wake = FRAME_WAKE.swap(false, Ordering::AcqRel);
    let player_active = player::is_active();
    let delay = with_host(|host| {
        let now = Instant::now();
        let due = host.wake_deadline.is_some_and(|deadline| deadline <= now);
        let mut run = host.dirty || wake || host.animating || due;
        if player_active {
            let deadline = *host
                .player_deadline
                .get_or_insert(now + Duration::from_millis(100));
            if !run && now >= deadline {
                // Poll playback state (subtitles, OSD hide timer, 1 Hz clock, progress reports)
                // without presenting a frame unless something visible actually changed. Calling
                // `host.frame()` unconditionally while AVPlay is active stalls the UI thread in
                // `eglSwapBuffers` (~105 ms) ten times a second even on a static OSD.
                host.player_deadline = Some(now + Duration::from_millis(100));
                if host.host.runtime_mut().state.poll() {
                    host.host.runtime_mut().invalidate();
                    run = true;
                }
            }
        } else {
            host.player_deadline = None;
        }
        if run {
            let effective_deadline = if host.animating && !host.dirty && !wake {
                host.frame_deadline
                    .map(|p| p + Duration::from_micros(16_667))
            } else {
                host.frame_deadline
            };
            if let Some(deadline) = effective_deadline
                && now < deadline
            {
                if wake {
                    FRAME_WAKE.store(true, Ordering::Release);
                }
                return frame_delay(host, now);
            }
            host.dirty = false;
            let started = Instant::now();
            let frame = host.host.frame();
            let wall = started.elapsed();
            let stages = if profile_enabled() {
                runefin::tizen::take_stage_profile()
            } else {
                Vec::new()
            };
            host.animating = frame.animating;
            let after = Instant::now();
            if frame.drew {
                // EGL swap on Tizen's Wayland compositor returns before the previous buffer is
                // released; presenting again in <1 vsync after swap triggers 120-155 ms
                // eglSwapBuffers stalls on the UI thread. Always wait 1 vsync after swap.
                host.frame_deadline = Some(after + Duration::from_micros(16_667));
            }
            host.wake_deadline = frame.wake_after_secs.map(|seconds| {
                if seconds.is_finite() && seconds > 0.0 {
                    after + Duration::from_secs_f64(seconds)
                } else {
                    after
                }
            });
            if player_active {
                host.player_deadline = Some(Instant::now() + Duration::from_millis(100));
            }
            let delay = frame_delay(host, Instant::now());
            if profile_enabled() {
                let stage_text = stages
                    .iter()
                    .map(|(name, ms)| format!("{name}={ms:.2}"))
                    .collect::<Vec<_>>()
                    .join(",");
                profile_line(&format!(
                    "runefin-tizen profile frame wall_ms={:.2} cpu_ms={:.2} runtime_ms={:.2} prepare_ms={:.2} render_ms={:.2} submit_ms={:.2} drew={} animating={} wake={} player={} delay_ms={} stages=[{}]",
                    wall.as_secs_f64() * 1000.0,
                    frame.cpu_us as f64 / 1000.0,
                    frame.runtime_us as f64 / 1000.0,
                    frame.prepare_us as f64 / 1000.0,
                    frame.render_us as f64 / 1000.0,
                    frame.submit_us as f64 / 1000.0,
                    frame.drew,
                    frame.animating,
                    frame.wake_after_secs.is_some(),
                    player_active,
                    delay,
                    stage_text,
                ));
            }
            return delay;
        }
        frame_delay(host, Instant::now())
    })
    .unwrap_or(IDLE_POLL_MS);
    player::update_display(runefin::tizen::video_rect());
    delay
}

#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_resize(width: c_int, height: c_int, scale: f32) {
    if width <= 0 || height <= 0 {
        return;
    }
    let size = (width as u32, height as u32);
    let scale = if scale.is_finite() && scale > 0.0 {
        scale.max(1.0)
    } else {
        1.0
    };
    player::set_scale(scale);
    with_host(|host| {
        host.size = size;
        host.scale = scale;
        host.dirty = true;
        host.host.resize(viewport(size, scale), scale);
        runefin::tizen::set_window_scale(&mut host.host.runtime_mut().state, scale);
    });
}

/// Feeds a key event. `code` is one of the `RUNEFIN_TIZEN_KEY_*` constants, `pressed` and
/// `repeat` are zero/non-zero flags; the shell sends the matching release on key up.
#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_key(code: c_int, pressed: c_int, repeat: c_int) {
    let Some(key) = key_for_code(code) else {
        return;
    };
    let event = KeyEvent {
        key,
        mods: Mods::default(),
    };
    with_host(|host| {
        let runtime = host.host.runtime_mut();
        let changed = if pressed != 0 {
            if repeat != 0 {
                runtime.repeat_key(event);
            } else {
                runtime.key(event);
            }
            true
        } else {
            // A release with no pressed visual or key-up listener changes nothing on screen.
            runtime.key_up(event)
        };
        if changed {
            host.dirty = true;
        }
    });
}

/// Pointer input in physical pixels. `action` is 0 move, 1 down, 2 up (see the header).
#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_pointer(x: c_int, y: c_int, action: c_int) {
    with_host(|host| {
        host.dirty = true;
        let scale = host.scale.max(1.0);
        let x = x as f32 / scale;
        let y = y as f32 / scale;
        let runtime = host.host.runtime_mut();
        match action {
            0 => runtime.pointer_move(x, y),
            1 => runtime.pointer_down(x, y),
            2 => runtime.pointer_up(x, y),
            _ => {}
        }
    });
}

/// Gives the player the ElmSharp window handle whose Evas display AVPlay renders over.
#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_set_player_window(window: *mut c_void) {
    player::set_window(window);
}

/// Legacy placeholder retained for the header's ABI; the in-app layout reports its own rect.
#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_video_rect(
    _x: c_int,
    _y: c_int,
    _width: c_int,
    _height: c_int,
    _visible: c_int,
) {
}

#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_pause() {
    with_host(|host| {
        // Pause active AVPlay playback and report progress before Tizen suspends the main loop
        // (e.g., when switching TV inputs or pressing the Samsung Home button).
        let state = &mut host.host.runtime_mut().state;
        if state.in_app.as_ref().is_some_and(|session| !session.paused) {
            state.toggle_in_app_pause();
        }
        player::drain_main();
        player::hide_display();
        host.host.detach_surface();
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_resume() {
    let result = with_host(|host| {
        host.dirty = true;
        if host.host.has_surface() {
            return Ok(());
        }
        let raw_display = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(host.display));
        let raw_window = RawWindowHandle::Wayland(WaylandWindowHandle::new(host.window));
        // SAFETY: the display/window pointers remain live for the lifetime of the host, and
        // resume is called from the UI thread.
        unsafe {
            host.host.attach_window_handle(
                raw_display,
                raw_window,
                viewport(host.size, host.scale),
                host.scale,
            )
        }
    });
    if let Some(Err(message)) = result {
        set_error(format!("resume failed: {message}"));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_stop() {
    stop_current();
}

#[unsafe(no_mangle)]
pub extern "C" fn runefin_tizen_last_error() -> *const c_char {
    LAST_ERROR.with(|slot| {
        let bytes = slot.borrow();
        if bytes.is_empty() {
            std::ptr::null()
        } else {
            bytes.as_ptr().cast()
        }
    })
}

fn key_for_code(code: c_int) -> Option<Key> {
    Some(match code {
        1 => Key::Up,
        2 => Key::Down,
        3 => Key::Left,
        4 => Key::Right,
        5 => Key::Enter,
        6 => Key::Escape,
        7 => Key::Text(" ".to_string()),
        8 => Key::Left,
        9 => Key::Right,
        10 => Key::ContextMenu,
        11 => Key::Text("i".to_string()),
        12 => Key::Escape,
        13 => Key::PageUp,
        14 => Key::PageDown,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tv_remote_codes_map_to_rune_keys() {
        assert_eq!(key_for_code(1), Some(Key::Up));
        assert_eq!(key_for_code(5), Some(Key::Enter));
        assert_eq!(key_for_code(6), Some(Key::Escape));
        assert_eq!(key_for_code(7), Some(Key::Text(" ".to_string())));
        assert_eq!(key_for_code(13), Some(Key::PageUp));
        assert_eq!(key_for_code(99), None);
    }

    #[test]
    fn start_rejects_null_arguments_with_an_error() {
        // SAFETY: null pointers are rejected before any native surface is touched.
        let code = unsafe {
            runefin_tizen_start(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
        };
        assert_ne!(code, 0);
        let error = runefin_tizen_last_error();
        assert!(!error.is_null());
        // SAFETY: last_error returns a NUL-terminated pointer or null (checked above).
        let message = unsafe { std::ffi::CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        assert!(message.contains("config"), "{message}");

        let config = RunefinTizenConfig {
            width: 1920,
            height: 1080,
            scale: 1.5,
            big_screen: 1,
        };
        // SAFETY: the config is valid; null surface pointers fail before LayerHost starts.
        let code = unsafe {
            runefin_tizen_start(
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &config as *const _,
            )
        };
        assert_ne!(code, 0);
    }

    #[test]
    fn calls_before_start_are_noops() {
        let _ = runefin_tizen_frame();
        runefin_tizen_resize(1920, 1080, 1.5);
        runefin_tizen_key(5, 1, 0);
        runefin_tizen_pointer(100, 100, 0);
        runefin_tizen_pause();
        runefin_tizen_resume();
        runefin_tizen_stop();
    }
}
