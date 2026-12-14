#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{ffi::c_void, mem, ptr, sync::atomic::{AtomicBool, Ordering}, time::Instant};

type Handle = *mut c_void;
type Hresult = i32;
static TOGGLE: AtomicBool = AtomicBool::new(false);
static RESIZE: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct Guid { a: u32, b: u16, c: u16, d: [u8; 8] }
const IID_TEXTURE2D: Guid = Guid { a: 0x6f15aaf2, b: 0xd208, c: 0x4e89, d: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c] };
#[repr(C)]
struct Rational { numerator: u32, denominator: u32 }
#[repr(C)]
struct ModeDesc { width: u32, height: u32, refresh_rate: Rational, format: u32, scanline_ordering: u32, scaling: u32 }
#[repr(C)]
struct SampleDesc { count: u32, quality: u32 }
#[repr(C)]
struct SwapChainDesc { buffer_desc: ModeDesc, sample_desc: SampleDesc, buffer_usage: u32, buffer_count: u32, output_window: Handle, windowed: i32, swap_effect: u32, flags: u32 }
#[repr(C)]
struct WndClass { style: u32, wnd_proc: Option<unsafe extern "system" fn(Handle, u32, usize, isize) -> isize>, cls_extra: i32, wnd_extra: i32, instance: Handle, icon: Handle, cursor: Handle, background: Handle, menu_name: *const u16, class_name: *const u16 }
#[repr(C)]
struct Point { x: i32, y: i32 }
#[repr(C)]
struct Msg { hwnd: Handle, message: u32, wparam: usize, lparam: isize, time: u32, point: Point, private: u32 }
#[repr(C)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: Handle, menu: Handle, instance: Handle, param: Handle) -> Handle;
    fn DefWindowProcW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize;
    fn ShowWindow(hwnd: Handle, command: i32) -> i32;
    fn PeekMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn SetWindowTextW(hwnd: Handle, text: *const u16) -> i32;
    fn MessageBoxW(hwnd: Handle, text: *const u16, caption: *const u16, kind: u32) -> i32;
}
#[link(name = "kernel32")]
extern "system" { fn GetModuleHandleW(name: *const u16) -> Handle; fn GetCurrentProcessId() -> u32; }
#[link(name = "d3d11")]
extern "system" {
    fn D3D11CreateDeviceAndSwapChain(adapter: Handle, driver: u32, software: Handle, flags: u32, levels: *const u32, count: u32, sdk: u32, desc: *const SwapChainDesc, chain: *mut Handle, device: *mut Handle, level: *mut u32, context: *mut Handle) -> Hresult;
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
unsafe extern "system" fn window_proc(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        0x0002 => { PostQuitMessage(0); 0 }
        0x0005 => { RESIZE.store(true, Ordering::Relaxed); 0 }
        0x0100 if wp == 0x7a && (lp & (1 << 30)) == 0 => { TOGGLE.store(true, Ordering::Relaxed); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// COM vtable indices are defined by the Windows SDK interfaces.
unsafe fn method(object: Handle, index: usize) -> *const c_void { *(*(object as *mut *const *const c_void)).add(index) }
unsafe fn release(object: Handle) { if !object.is_null() { let f: unsafe extern "system" fn(Handle) -> u32 = mem::transmute(method(object, 2)); f(object); } }
unsafe fn target(chain: Handle, device: Handle) -> Result<Handle, String> {
    let get_buffer: unsafe extern "system" fn(Handle, u32, *const Guid, *mut Handle) -> Hresult = mem::transmute(method(chain, 9));
    let make_view: unsafe extern "system" fn(Handle, Handle, Handle, *mut Handle) -> Hresult = mem::transmute(method(device, 9));
    let mut buffer = ptr::null_mut();
    let hr = get_buffer(chain, 0, &IID_TEXTURE2D, &mut buffer);
    if hr < 0 { return Err(format!("GetBuffer failed: 0x{:08X}", hr as u32)); }
    let mut view = ptr::null_mut();
    let hr = make_view(device, buffer, ptr::null_mut(), &mut view);
    release(buffer);
    if hr < 0 { return Err(format!("CreateRenderTargetView failed: 0x{:08X}", hr as u32)); }
    Ok(view)
}

unsafe fn run() -> Result<(), String> {
    let instance = GetModuleHandleW(ptr::null());
    let class_name = wide("AuroraD3D11Test");
    let class = WndClass { style: 0, wnd_proc: Some(window_proc), cls_extra: 0, wnd_extra: 0, instance, icon: ptr::null_mut(), cursor: ptr::null_mut(), background: ptr::null_mut(), menu_name: ptr::null(), class_name: class_name.as_ptr() };
    if RegisterClassW(&class) == 0 { return Err("RegisterClassW failed".into()); }
    let title = wide(&format!("Aurora D3D11 test - PID {} - F11: fullscreen", GetCurrentProcessId()));
    let hwnd = CreateWindowExW(0, class_name.as_ptr(), title.as_ptr(), 0x00cf0000, 100, 100, 960, 640, ptr::null_mut(), ptr::null_mut(), instance, ptr::null_mut());
    if hwnd.is_null() { return Err("CreateWindowExW failed".into()); }
    let desc = SwapChainDesc { buffer_desc: ModeDesc { width: 0, height: 0, refresh_rate: Rational { numerator: 0, denominator: 1 }, format: 28, scanline_ordering: 0, scaling: 0 }, sample_desc: SampleDesc { count: 1, quality: 0 }, buffer_usage: 0x20, buffer_count: 2, output_window: hwnd, windowed: 1, swap_effect: 0, flags: 0 };
    let (mut chain, mut device, mut context) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    let hr = D3D11CreateDeviceAndSwapChain(ptr::null_mut(), 1, ptr::null_mut(), 0, ptr::null(), 0, 7, &desc, &mut chain, &mut device, ptr::null_mut(), &mut context);
    if hr < 0 { return Err(format!("D3D11CreateDeviceAndSwapChain failed: 0x{:08X}", hr as u32)); }
    let mut view = target(chain, device)?;
    let present: unsafe extern "system" fn(Handle, u32, u32) -> Hresult = mem::transmute(method(chain, 8));
    let fullscreen: unsafe extern "system" fn(Handle, i32, Handle) -> Hresult = mem::transmute(method(chain, 10));
    let get_fullscreen: unsafe extern "system" fn(Handle, *mut i32, *mut Handle) -> Hresult = mem::transmute(method(chain, 11));
    let resize: unsafe extern "system" fn(Handle, u32, u32, u32, u32, u32) -> Hresult = mem::transmute(method(chain, 13));
    let clear: unsafe extern "system" fn(Handle, Handle, *const f32) = mem::transmute(method(context, 50));
    ShowWindow(hwnd, 1);
    let started = Instant::now();
    let mut exclusive = false;
    let mut resize_count = 0u32;
    let mut error = None;
    'main: loop {
        let mut msg: Msg = mem::zeroed();
        while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, 1) != 0 {
            if msg.message == 0x0012 { break 'main; }
            TranslateMessage(&msg); DispatchMessageW(&msg);
        }
        if TOGGLE.swap(false, Ordering::Relaxed) {
            let hr = fullscreen(chain, (!exclusive) as i32, ptr::null_mut());
            if hr >= 0 {
                let mut state = 0;
                let query_hr = get_fullscreen(chain, &mut state, ptr::null_mut());
                if query_hr < 0 || (state != 0) == exclusive {
                    error = Some(format!("Fullscreen state did not change (query: 0x{:08X})", query_hr as u32)); break;
                }
                exclusive = state != 0; RESIZE.store(true, Ordering::Relaxed);
            }
            else { error = Some(format!("SetFullscreenState failed: 0x{:08X}", hr as u32)); break; }
        }
        if RESIZE.swap(false, Ordering::Relaxed) {
            let mut rect: Rect = mem::zeroed(); GetClientRect(hwnd, &mut rect);
            let (w, h) = ((rect.right - rect.left).max(0) as u32, (rect.bottom - rect.top).max(0) as u32);
            if w != 0 && h != 0 {
                release(view); view = ptr::null_mut();
                let hr = resize(chain, 0, w, h, 0, 0);
                if hr < 0 { error = Some(format!("ResizeBuffers failed: 0x{:08X}", hr as u32)); break; }
                match target(chain, device) { Ok(v) => view = v, Err(e) => { error = Some(e); break; } }
                resize_count += 1;
                let title = wide(&format!("Aurora D3D11 test - PID {} - {} - resizes {} - F11: fullscreen", GetCurrentProcessId(), if exclusive { "exclusive" } else { "windowed" }, resize_count));
                SetWindowTextW(hwnd, title.as_ptr());
            }
        }
        let t = started.elapsed().as_secs_f32();
        let color = [0.18 + 0.15 * t.sin(), 0.22 + 0.15 * (t * 0.7).cos(), 0.45 + 0.15 * (t * 0.4).sin(), 1.0];
        clear(context, view, color.as_ptr());
        let hr = present(chain, 1, 0);
        if hr < 0 { error = Some(format!("Present failed: 0x{:08X}", hr as u32)); break; }
    }
    fullscreen(chain, 0, ptr::null_mut());
    release(view); release(context); release(device); release(chain);
    if let Some(e) = error { Err(e) } else { Ok(()) }
}

fn main() { unsafe { if let Err(e) = run() { MessageBoxW(ptr::null_mut(), wide(&e).as_ptr(), wide("Aurora D3D11 test error").as_ptr(), 0x10); } } }
