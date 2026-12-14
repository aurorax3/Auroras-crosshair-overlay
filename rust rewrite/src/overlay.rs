//! Native layered overlay. No polling or continuous redraw is needed while idle.
use crate::config::{self, Settings};
use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
    sync::atomic::{AtomicBool, Ordering},
};

type Handle = isize;
type Hwnd = Handle;
const INVALID_HANDLE: Handle = -1;
static REDRAW: AtomicBool = AtomicBool::new(true);

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}
#[repr(C)]
struct Rect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}
use crate::controller::{GdiStartup, Msg, WndClass};

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    image_size: u32,
    xppm: i32,
    yppm: i32,
    colors: u32,
    important: u32,
}
#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}
#[repr(C)]
struct Blend {
    operation: u8,
    flags: u8,
    alpha: u8,
    format: u8,
}

#[repr(C)]
struct BitmapData {
    width: u32,
    height: u32,
    stride: i32,
    format: i32,
    pixels: *mut c_void,
    reserved: usize,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(wc: *const WndClass) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: Handle,
        instance: Handle,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn PostQuitMessage(code: i32);
    fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn UpdateLayeredWindow(
        hwnd: Hwnd,
        dest: Handle,
        pos: *const Point,
        size: *const Size,
        src: Handle,
        src_pos: *const Point,
        key: u32,
        blend: *const Blend,
        flags: u32,
    ) -> i32;
    fn MsgWaitForMultipleObjectsEx(
        count: u32,
        handles: *const Handle,
        timeout: u32,
        mask: u32,
        flags: u32,
    ) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> Handle;
    fn FindNextChangeNotification(handle: Handle) -> i32;
    fn FindCloseChangeNotification(handle: Handle) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(dc: Handle) -> Handle;
    fn DeleteDC(dc: Handle) -> i32;
    fn CreateDIBSection(
        dc: Handle,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: Handle,
        offset: u32,
    ) -> Handle;
    fn SelectObject(dc: Handle, obj: Handle) -> Handle;
    fn DeleteObject(obj: Handle) -> i32;
}
#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const GdiStartup, output: *mut c_void) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipLoadImageFromFile(path: *const u16, image: *mut *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
    fn GdipBitmapLockBits(
        bitmap: *mut c_void,
        rect: *const Rect,
        flags: u32,
        format: i32,
        data: *mut BitmapData,
    ) -> i32;
    fn GdipBitmapUnlockBits(bitmap: *mut c_void, data: *mut BitmapData) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
}
fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
unsafe extern "system" fn window_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        0x0010 => {
            DestroyWindow(hwnd);
            0
        } // WM_CLOSE
        0x0002 => {
            PostQuitMessage(0);
            0
        }
        0x007e | 0x02e0 | 0x001a | 0x031e => {
            REDRAW.store(true, Ordering::Relaxed);
            0
        }
        0x0218 => {
            REDRAW.store(true, Ordering::Relaxed);
            1
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
struct Image {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
}
impl Image {
    fn fallback() -> Self {
        let mut p = vec![0; 40 * 40];
        for y in 0..40 {
            for x in 0..40 {
                if ((19..=21).contains(&x) && (10..30).contains(&y))
                    || ((19..=21).contains(&y) && (10..30).contains(&x))
                {
                    p[y * 40 + x] = 0xffff00ff;
                }
            }
        }
        Self {
            width: 40,
            height: 40,
            pixels: p,
        }
    }
    fn load(path: &Path) -> Option<Self> {
        unsafe {
            let mut raw = ptr::null_mut();
            if GdipLoadImageFromFile(wide(path.as_os_str()).as_ptr(), &mut raw) != 0
                || raw.is_null()
            {
                return None;
            }
            let mut width = 0;
            let mut height = 0;
            let ok = GdipGetImageWidth(raw, &mut width) == 0
                && GdipGetImageHeight(raw, &mut height) == 0
                && width > 0
                && height > 0
                && width <= 32768
                && height <= 32768
                && (width as u64) * (height as u64) <= 16 * 1024 * 1024;
            let mut result = None;
            if ok {
                let rect = Rect {
                    x: 0,
                    y: 0,
                    width: width as i32,
                    height: height as i32,
                };
                let mut data: BitmapData = zeroed();
                // PixelFormat32bppPARGB yields the premultiplied BGRA required by ULW.
                if GdipBitmapLockBits(raw, &rect, 1, 0x000e200b, &mut data) == 0 {
                    let mut pixels = vec![0u32; (width as usize) * (height as usize)];
                    if !data.pixels.is_null()
                        && data.stride.unsigned_abs() as usize >= width as usize * 4
                    {
                        for y in 0..height as usize {
                            let source = (data.pixels as *const u8)
                                .offset((y as isize) * (data.stride as isize));
                            ptr::copy_nonoverlapping(
                                source,
                                pixels.as_mut_ptr().add(y * width as usize) as *mut u8,
                                width as usize * 4,
                            );
                        }
                        result = Some(Self {
                            width,
                            height,
                            pixels,
                        });
                    }
                    GdipBitmapUnlockBits(raw, &mut data);
                }
            }
            GdipDisposeImage(raw);
            result
        }
    }
}
fn sample(image: &Image, x: f64, y: f64) -> u32 {
    let x = x.clamp(0.0, (image.width - 1) as f64);
    let y = y.clamp(0.0, (image.height - 1) as f64);
    let x0 = x as u32;
    let y0 = y as u32;
    let x1 = (x0 + 1).min(image.width - 1);
    let y1 = (y0 + 1).min(image.height - 1);
    let fx = x - x0 as f64;
    let fy = y - y0 as f64;
    let get = |x: u32, y: u32| image.pixels[(y * image.width + x) as usize];
    let values = [get(x0, y0), get(x1, y0), get(x0, y1), get(x1, y1)];
    let weights = [
        (1.0 - fx) * (1.0 - fy),
        fx * (1.0 - fy),
        (1.0 - fx) * fy,
        fx * fy,
    ];
    let mut pixel = 0;
    for shift in [0, 8, 16, 24] {
        let mut v = 0.0;
        for i in 0..4 {
            v += ((values[i] >> shift) & 255) as f64 * weights[i];
        }
        pixel |= (v.round() as u32) << shift;
    }
    pixel
}
unsafe fn draw(hwnd: Hwnd, image: &Image, scale: f32) -> Result<(), String> {
    let mw = GetSystemMetrics(0);
    let mh = GetSystemMetrics(1);
    if mw <= 0 || mh <= 0 {
        return Err("Could not determine primary monitor size".into());
    }
    let sw = ((image.width as f64 * scale as f64).floor() as i32).max(1);
    let sh = ((image.height as f64 * scale as f64).floor() as i32).max(1);
    let width = sw.min(mw);
    let height = sh.min(mh);
    if (width as u64) * (height as u64) > 64 * 1024 * 1024 {
        return Err("Crosshair surface is too large".into());
    }
    let left = (mw / 2 - sw / 2).max(0);
    let top = (mh / 2 - sh / 2).max(0);
    let offset_x = left - (mw / 2 - sw / 2);
    let offset_y = top - (mh / 2 - sh / 2);
    let dc = CreateCompatibleDC(0);
    if dc == 0 {
        return Err("Could not create drawing context".into());
    }
    let info = BitmapInfo {
        header: BitmapInfoHeader {
            size: size_of::<BitmapInfoHeader>() as u32,
            width,
            height: -height,
            planes: 1,
            bit_count: 32,
            compression: 0,
            image_size: 0,
            xppm: 0,
            yppm: 0,
            colors: 0,
            important: 0,
        },
        colors: [0],
    };
    let mut bits = ptr::null_mut();
    let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, 0, 0);
    if bitmap == 0 || bits.is_null() {
        DeleteDC(dc);
        return Err("Could not create drawing surface".into());
    }
    let old = SelectObject(dc, bitmap);
    let output =
        std::slice::from_raw_parts_mut(bits as *mut u32, (width as usize) * (height as usize));
    for y in 0..height {
        for x in 0..width {
            let sx = ((x + offset_x) as f64 + 0.5) * image.width as f64 / sw as f64 - 0.5;
            let sy = ((y + offset_y) as f64 + 0.5) * image.height as f64 / sh as f64 - 0.5;
            output[(y * width + x) as usize] = sample(image, sx, sy);
        }
    }
    let pos = Point { x: left, y: top };
    let size = Size {
        cx: width,
        cy: height,
    };
    let origin = Point { x: 0, y: 0 };
    let blend = Blend {
        operation: 0,
        flags: 0,
        alpha: 255,
        format: 1,
    };
    let ok = UpdateLayeredWindow(hwnd, 0, &pos, &size, dc, &origin, 0, &blend, 2);
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    if ok == 0 {
        Err("Could not update layered overlay window".into())
    } else {
        Ok(())
    }
}

pub fn run() -> Result<(), String> {
    unsafe {
        let input = GdiStartup {
            version: 1,
            callback: ptr::null_mut(),
            suppress_thread: 0,
            suppress_codecs: 0,
        };
        let mut token = 0;
        if GdiplusStartup(&mut token, &input, ptr::null_mut()) != 0 {
            return Err("GDI+ initialization failed".into());
        }
        let result = run_inner();
        GdiplusShutdown(token);
        result
    }
}
unsafe fn run_inner() -> Result<(), String> {
    SetProcessDPIAware();
    let instance = GetModuleHandleW(ptr::null());
    let class = w("AuroraRustOverlayWindow");
    let wc = WndClass {
        style: 0,
        proc: Some(window_proc),
        cls_extra: 0,
        wnd_extra: 0,
        instance,
        icon: 0,
        cursor: 0,
        background: 0,
        menu: ptr::null(),
        class: class.as_ptr(),
    };
    if RegisterClassW(&wc) == 0 {
        return Err("Could not register overlay window".into());
    }
    let title = w("Aurora Rust Crosshair Overlay");
    // TOPMOST | TRANSPARENT | LAYERED | TOOLWINDOW | NOACTIVATE
    let hwnd = CreateWindowExW(
        0x00000008 | 0x00000020 | 0x00080000 | 0x00000080 | 0x08000000,
        class.as_ptr(),
        title.as_ptr(),
        0x80000000,
        0,
        0,
        1,
        1,
        0,
        0,
        instance,
        ptr::null_mut(),
    );
    if hwnd == 0 {
        return Err("Could not create overlay window".into());
    }
    let path = config::config_path();
    let directory = path.parent().ok_or("Invalid config path")?;
    let _ = std::fs::create_dir_all(directory);
    let resource = config::resource_root();
    let mut watch =
        FindFirstChangeNotificationW(wide(directory.as_os_str()).as_ptr(), 0, 0x1 | 0x8 | 0x10);
    let parent = directory.parent();
    let mut parent_watch = parent
        .map(|p| FindFirstChangeNotificationW(wide(p.as_os_str()).as_ptr(), 0, 0x2))
        .unwrap_or(INVALID_HANDLE);
    let mut settings = config::read_settings(&path, &Settings::default());
    let initial = Image::load(&resource.join(&settings.crosshair));
    let mut image_failed = initial.is_none();
    let mut image = initial.unwrap_or_else(Image::fallback);
    draw(hwnd, &image, settings.scale)?;
    ShowWindow(hwnd, 4);
    let mut message: Msg = zeroed();
    let mut pending: Option<std::time::Instant> = None;
    loop {
        while PeekMessageW(&mut message, 0, 0, 0, 1) != 0 {
            if message.message == 0x0012 {
                if watch != INVALID_HANDLE {
                    FindCloseChangeNotification(watch);
                }
                if parent_watch != INVALID_HANDLE {
                    FindCloseChangeNotification(parent_watch);
                }
                return Ok(());
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if REDRAW.swap(false, Ordering::Relaxed) {
            let _ = draw(hwnd, &image, settings.scale);
        }
        if pending.is_some_and(|when| std::time::Instant::now() >= when) {
            let new = config::read_settings(&path, &settings);
            if new.crosshair != settings.crosshair || image_failed {
                if let Some(next) = Image::load(&resource.join(&new.crosshair)) {
                    image = next;
                    image_failed = false;
                    REDRAW.store(true, Ordering::Relaxed);
                } else {
                    image_failed = true;
                }
            }
            if new.scale != settings.scale {
                REDRAW.store(true, Ordering::Relaxed);
            }
            settings = new;
            pending = None;
            continue; // Present any changed image before blocking for another event.
        }
        let mut handles = [0; 2];
        let mut count = 0usize;
        let mut directory_index = None;
        let mut parent_index = None;
        if watch != INVALID_HANDLE {
            directory_index = Some(count);
            handles[count] = watch;
            count += 1;
        }
        if parent_watch != INVALID_HANDLE {
            parent_index = Some(count);
            handles[count] = parent_watch;
            count += 1;
        }
        let timeout = if let Some(when) = pending {
            when.saturating_duration_since(std::time::Instant::now())
                .as_millis()
                .min(u32::MAX as u128 - 1) as u32
                + 1
        } else if watch == INVALID_HANDLE || (parent.is_some() && parent_watch == INVALID_HANDLE) {
            1000
        } else {
            u32::MAX
        };
        let result =
            MsgWaitForMultipleObjectsEx(count as u32, handles.as_ptr(), timeout, 0x04ff, 0x0004);
        let mut changed = false;
        if directory_index == Some(result as usize) {
            if FindNextChangeNotification(watch) == 0 {
                FindCloseChangeNotification(watch);
                watch = INVALID_HANDLE;
            }
            changed = true;
        } else if parent_index == Some(result as usize) {
            if FindNextChangeNotification(parent_watch) == 0 {
                FindCloseChangeNotification(parent_watch);
                parent_watch = INVALID_HANDLE;
            }
            if watch != INVALID_HANDLE {
                FindCloseChangeNotification(watch);
            }
            watch = FindFirstChangeNotificationW(
                wide(directory.as_os_str()).as_ptr(),
                0,
                0x1 | 0x8 | 0x10,
            );
            changed = true;
        } else if result == 0x102 && pending.is_none() {
            // Degraded fallback is used only while a notification handle is missing.
            if watch == INVALID_HANDLE {
                watch = FindFirstChangeNotificationW(
                    wide(directory.as_os_str()).as_ptr(),
                    0,
                    0x1 | 0x8 | 0x10,
                );
            }
            if parent_watch == INVALID_HANDLE {
                if let Some(p) = parent {
                    parent_watch =
                        FindFirstChangeNotificationW(wide(p.as_os_str()).as_ptr(), 0, 0x2);
                }
            }
            changed = true;
        } else if result == 0xffffffff {
            if watch != INVALID_HANDLE {
                FindCloseChangeNotification(watch);
            }
            if parent_watch != INVALID_HANDLE {
                FindCloseChangeNotification(parent_watch);
            }
            return Err("Overlay event wait failed".into());
        }
        if changed {
            pending = Some(std::time::Instant::now() + std::time::Duration::from_millis(50));
        }
    }
}
