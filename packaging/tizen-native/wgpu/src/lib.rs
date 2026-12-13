use std::ffi::{c_char, CString};
use std::ptr::NonNull;
use std::sync::Mutex;

use raw_window_handle::{DisplayHandle, HasDisplayHandle, HandleError, RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle};

#[derive(Debug, Clone, Copy)]
struct WlDisplay(NonNull<std::ffi::c_void>);

// The wl_display is used on the main thread only; wgpu needs a Send + Sync display handle for
// its GLES/Wayland instance. The wrapper promises what the host already guarantees.
unsafe impl Send for WlDisplay {}
unsafe impl Sync for WlDisplay {}

impl HasDisplayHandle for WlDisplay {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(unsafe { DisplayHandle::borrow_raw(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(self.0))) })
    }
}

struct Probe {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

static PROBE: Mutex<Option<Probe>> = Mutex::new(None);
static LAST_ERROR: Mutex<Option<CString>> = Mutex::new(None);

fn fail(message: String) -> i32 {
    eprintln!("wgpu probe: {message}");
    *LAST_ERROR.lock().unwrap() = CString::new(message).ok();
    -1
}

fn init(display: *mut std::ffi::c_void, surface: *mut std::ffi::c_void, width: u32, height: u32) -> Result<(), String> {
    let display = NonNull::new(display).ok_or("null wl_display")?;
    let window = NonNull::new(surface).ok_or("null wl_surface")?;
    let mut descriptor = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(WlDisplay(display)));
    descriptor.backends = wgpu::Backends::GL;
    let instance = wgpu::Instance::new(descriptor);
    let surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display))),
            raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(window)),
        })
    }
    .map_err(|e| format!("create_surface: {e}"))?;
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(&surface),
        ..Default::default()
    }))
    .map_err(|e| format!("adapter: {e}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        .map_err(|e| format!("device: {e}"))?;
    let caps = surface.get_capabilities(&adapter);
    let format = caps.formats.first().copied().ok_or("no surface format")?;
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width,
        height,
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Opaque),
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
    };
    surface.configure(&device, &config);
    *PROBE.lock().unwrap() = Some(Probe { surface, device, queue });
    Ok(())
}

fn render() -> Result<(), String> {
    let probe = PROBE.lock().unwrap();
    let probe = probe.as_ref().ok_or("not initialized")?;
    let frame = match probe.surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
        other => return Err(format!("frame: {other:?}")),
    };
    let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = probe.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.05, g: 0.25, b: 0.55, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
    probe.queue.submit(Some(encoder.finish()));
    probe.queue.present(frame);
    Ok(())
}

#[no_mangle]
pub extern "C" fn runefin_tizen_start(display: *mut std::ffi::c_void, surface: *mut std::ffi::c_void, width: u32, height: u32) -> i32 {
    match init(display, surface, width, height) {
        Ok(()) => 0,
        Err(e) => fail(format!("init: {e}")),
    }
}

#[no_mangle]
pub extern "C" fn runefin_tizen_frame() -> i32 {
    match render() {
        Ok(()) => 0,
        Err(e) => fail(format!("frame: {e}")),
    }
}

#[no_mangle]
pub extern "C" fn runefin_tizen_error() -> *const c_char {
    let error = LAST_ERROR.lock().unwrap();
    error.as_ref().map_or(std::ptr::null(), |text| text.as_ptr())
}
