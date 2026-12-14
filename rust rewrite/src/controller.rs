//! Native Windows controller for the Rust overlay.
//!
//! The gallery paints only visible thumbnails and loads them lazily, so a large
//! asset collection does not create hundreds of native controls or idle timers.
use crate::config::{self, Config};
use crate::ingame::{self, Target};
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::fs;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub(crate) type Handle = isize;
pub(crate) type Proc = Option<unsafe extern "system" fn(Handle, u32, usize, isize) -> isize>;

#[repr(C)]
pub(crate) struct Point {
    pub(crate) x: i32,
    pub(crate) y: i32,
}
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
pub(crate) struct Msg {
    pub(crate) hwnd: Handle,
    pub(crate) message: u32,
    pub(crate) wparam: usize,
    pub(crate) lparam: isize,
    pub(crate) time: u32,
    pub(crate) point: Point,
    pub(crate) private: u32,
}
#[repr(C)]
pub(crate) struct WndClass {
    pub(crate) style: u32,
    pub(crate) proc: Proc,
    pub(crate) cls_extra: i32,
    pub(crate) wnd_extra: i32,
    pub(crate) instance: Handle,
    pub(crate) icon: Handle,
    pub(crate) cursor: Handle,
    pub(crate) background: Handle,
    pub(crate) menu: *const u16,
    pub(crate) class: *const u16,
}
#[repr(C)]
struct CreateStruct {
    param: *mut c_void,
    instance: Handle,
    menu: Handle,
    parent: Handle,
    cy: i32,
    cx: i32,
    y: i32,
    x: i32,
    style: i32,
    name: *const u16,
    class: *const u16,
    exstyle: u32,
}
#[repr(C)]
struct Paint {
    dc: Handle,
    erase: i32,
    rect: Rect,
    restore: i32,
    inc_update: i32,
    reserved: [u8; 32],
}
#[repr(C)]
pub(crate) struct GdiStartup {
    pub(crate) version: u32,
    pub(crate) callback: *mut c_void,
    pub(crate) suppress_thread: i32,
    pub(crate) suppress_codecs: i32,
}
#[repr(C)]
struct InitControls {
    size: u32,
    classes: u32,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *mut c_void,
    ) -> Handle;
    fn DefWindowProcW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn ShowWindow(hwnd: Handle, cmd: i32) -> i32;
    fn UpdateWindow(hwnd: Handle) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn PostMessageW(hwnd: Handle, msg: u32, w: usize, l: isize) -> i32;
    fn FindWindowW(class: *const u16, title: *const u16) -> Handle;
    fn GetParent(hwnd: Handle) -> Handle;
    fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: Handle, index: i32, value: isize) -> isize;
    fn SendMessageW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn SetWindowTextW(hwnd: Handle, text: *const u16) -> i32;
    fn InvalidateRect(hwnd: Handle, rect: *const Rect, erase: i32) -> i32;
    fn BeginPaint(hwnd: Handle, paint: *mut Paint) -> Handle;
    fn EndPaint(hwnd: Handle, paint: *const Paint) -> i32;
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
    fn SetTimer(hwnd: Handle, id: usize, ms: u32, callback: *mut c_void) -> usize;
    fn KillTimer(hwnd: Handle, id: usize) -> i32;
    fn LoadCursorW(instance: Handle, cursor: *const u16) -> Handle;
    fn MessageBoxW(hwnd: Handle, text: *const u16, title: *const u16, flags: u32) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn SetBkColor(dc: Handle, color: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn GetStockObject(index: i32) -> Handle;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}
#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControlsEx(init: *const InitControls) -> i32;
}
#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const GdiStartup, output: *mut c_void) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipLoadImageFromFile(path: *const u16, image: *mut *mut c_void) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
    fn GdipCreateFromHDC(dc: Handle, graphics: *mut *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipSetInterpolationMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipDrawImageRectI(
        graphics: *mut c_void,
        image: *mut c_void,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> i32;
}

const WM_CREATE: u32 = 1;
const WM_DESTROY: u32 = 2;
const WM_PAINT: u32 = 15;
const WM_CLOSE: u32 = 16;
const WM_COMMAND: u32 = 0x111;
const WM_TIMER: u32 = 0x113;
const WM_HSCROLL: u32 = 0x114;
const WM_MOUSEWHEEL: u32 = 0x20a;
const WM_LBUTTONDOWN: u32 = 0x201;
const WM_CTLCOLORSTATIC: u32 = 0x138;
const GWLP_USERDATA: i32 = -21;
const WS_CHILD: u32 = 0x40000000;
const WS_VISIBLE: u32 = 0x10000000;
const CELL_W: i32 = 94;
const CELL_H: i32 = 100;
const COLUMNS: i32 = 10;
const OVERLAY_CLASS: &str = "AuroraRustOverlayWindow";

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

struct State {
    config: Config,
    config_path: PathBuf,
    root: PathBuf,
    categories: Vec<(String, Vec<PathBuf>)>,
    current: usize,
    offset: i32,
    images: HashMap<PathBuf, *mut c_void>,
    status: Handle,
    scale_label: Handle,
    slider: Handle,
    category: Handle,
    gallery: Handle,
    target_combo: Handle,
    targets: Vec<Target>,
    uncertain_targets: Vec<Target>,
    ingame_status: Handle,
    monitored_target: Option<(Target, String)>,
    dark: Handle,
    dirty: bool,
    pending: Option<(bool, Instant)>,
}
impl State {
    fn clear_images(&mut self) {
        for image in self.images.drain().map(|(_, image)| image) {
            if !image.is_null() {
                unsafe {
                    GdipDisposeImage(image);
                }
            }
        }
    }
    fn save(&mut self) -> bool {
        if !self.dirty {
            return true;
        }
        match self.config.save(&self.config_path) {
            Ok(()) => {
                self.dirty = false;
                true
            }
            Err(e) => {
                self.status(&format!("Could not save settings: {e}"));
                false
            }
        }
    }
    fn status(&self, text: &str) {
        unsafe {
            SetWindowTextW(self.status, wide(text).as_ptr());
        }
    }
    fn refresh_status(&self) {
        let overlay = unsafe { FindWindowW(wide(OVERLAY_CLASS).as_ptr(), null()) };
        self.status(if overlay != 0 {
            "Overlay: Running"
        } else {
            "Overlay: Not running"
        });
    }
    fn selected_path(&self) -> String {
        self.config.crosshair.replace('\\', "/")
    }
}

fn collect_pngs(root: &Path, directory: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // Never follow directory symlinks when discovering resources.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_pngs(root, &path, out);
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            if let Ok(relative) = path.strip_prefix(root) {
                out.push(relative.to_path_buf());
            }
        }
    }
}
fn scan(root: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let mut all = Vec::new();
    collect_pngs(root, root, &mut all);
    all.sort();
    let mut map: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for path in all {
        let category = if path.components().count() > 1 {
            path.components()
                .next()
                .unwrap()
                .as_os_str()
                .to_string_lossy()
                .into_owned()
        } else {
            "ROOT".to_string()
        };
        map.entry(category).or_default().push(path);
    }
    map.into_iter().collect()
}

unsafe fn state(hwnd: Handle) -> &'static mut State {
    &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State)
}
unsafe fn control(
    parent: Handle,
    class: &str,
    text: &str,
    style: u32,
    id: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Handle {
    let handle = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        w,
        h,
        parent,
        id,
        GetModuleHandleW(null()),
        null_mut(),
    );
    SendMessageW(handle, 0x30, GetStockObject(16) as usize, 1); // WM_SETFONT / fixed font
    handle
}
unsafe fn set_scale_text(s: &State) {
    SetWindowTextW(
        s.scale_label,
        wide(&format!("Scale: {}%", (s.config.scale * 100.0) as i32)).as_ptr(),
    );
}
unsafe fn refresh_targets(s: &mut State) {
    s.targets = ingame::targets();
    SendMessageW(s.target_combo, 0x14b, 0, 0); // CB_RESETCONTENT
    for target in &s.targets {
        SendMessageW(
            s.target_combo,
            0x143,
            0,
            wide(&target.label).as_ptr() as isize,
        );
    }
    if !s.targets.is_empty() {
        SendMessageW(s.target_combo, 0x14e, 0, 0);
    }
}
unsafe fn overlay_start(hwnd: Handle, s: &mut State) {
    if s.pending.is_some() {
        return;
    }
    if FindWindowW(wide(OVERLAY_CLASS).as_ptr(), null()) != 0 {
        s.refresh_status();
        return;
    }
    // Always publish initial settings before launching a fresh overlay.
    s.dirty = true;
    if !s.save() {
        return;
    }
    match std::env::current_exe().and_then(|exe| Command::new(exe).arg("--overlay").spawn()) {
        Ok(_) => {
            s.status("Overlay: Starting");
            s.pending = Some((true, Instant::now()));
            SetTimer(hwnd, 2, 100, null_mut());
        }
        Err(e) => s.status(&format!("Could not start overlay: {e}")),
    }
}

unsafe extern "system" fn window_proc(hwnd: Handle, message: u32, w: usize, l: isize) -> isize {
    if message == WM_CREATE {
        let create = &*(l as *const CreateStruct);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.param as isize);
        let s = state(hwnd);
        control(
            hwnd,
            "STATIC",
            "AURORA // CROSSHAIR                                      CONTROLLER",
            0,
            0,
            18,
            16,
            950,
            25,
        );
        control(hwnd, "STATIC", "[ 01 / OVERLAY ]", 0, 0, 18, 52, 300, 20);
        s.status = control(
            hwnd,
            "STATIC",
            "Overlay: Not running",
            0,
            0,
            28,
            76,
            920,
            22,
        );
        control(hwnd, "STATIC", "[ 02 / SCALE ]", 0, 0, 18, 110, 300, 20);
        control(hwnd, "STATIC", "50%", 0, 0, 28, 143, 45, 20);
        s.slider = control(hwnd, "msctls_trackbar32", "", 1, 10, 78, 135, 785, 32);
        SendMessageW(s.slider, 0x406, 1, 50 | (300 << 16)); // TBM_SETRANGE
        SendMessageW(s.slider, 0x405, 1, (s.config.scale * 100.0) as isize); // TBM_SETPOS
        control(hwnd, "STATIC", "300%", 0, 0, 875, 143, 60, 20);
        s.scale_label = control(hwnd, "STATIC", "", 0, 0, 28, 174, 250, 20);
        set_scale_text(s);
        control(
            hwnd,
            "STATIC",
            "[ 03 / CROSSHAIRS ]",
            0,
            0,
            18,
            208,
            300,
            20,
        );
        s.category = control(
            hwnd,
            "COMBOBOX",
            "",
            0x0003 | 0x00200000,
            11,
            18,
            234,
            260,
            400,
        );
        for (category, _) in &s.categories {
            SendMessageW(
                s.category,
                0x143,
                0,
                wide(&category.to_uppercase()).as_ptr() as isize,
            );
        }
        SendMessageW(s.category, 0x14e, s.current, 0); // CB_SETCURSEL
        s.gallery = control(hwnd, "AuroraRustGallery", "", 0, 12, 18, 270, 950, 300);
        control(
            hwnd,
            "BUTTON",
            "[ START OVERLAY ]",
            0x00010000,
            20,
            18,
            590,
            180,
            35,
        );
        control(
            hwnd,
            "STATIC",
            "[ 04 / IN-GAME DIRECT3D 11 ]  Select a game window, then attach (64-bit only)",
            0,
            0,
            18,
            645,
            940,
            20,
        );
        s.target_combo = control(
            hwnd,
            "COMBOBOX",
            "",
            0x0003 | 0x00200000,
            23,
            18,
            672,
            510,
            300,
        );
        control(
            hwnd,
            "BUTTON",
            "[ REFRESH ]",
            0x00010000,
            24,
            538,
            670,
            125,
            28,
        );
        control(
            hwnd,
            "BUTTON",
            "[ ATTACH / SHOW ]",
            0x00010000,
            25,
            670,
            670,
            140,
            28,
        );
        control(
            hwnd, "BUTTON", "[ HIDE ]", 0x00010000, 26, 818, 670, 140, 28,
        );
        s.ingame_status = control(
            hwnd,
            "STATIC",
            "In-game: Not attached",
            0,
            0,
            18,
            708,
            940,
            20,
        );
        refresh_targets(s);
        control(
            hwnd,
            "BUTTON",
            "[ STOP OVERLAY ]",
            0x00010000,
            21,
            210,
            590,
            180,
            35,
        );
        control(
            hwnd,
            "BUTTON",
            "[ REFRESH STATUS ]",
            0x00010000,
            22,
            402,
            590,
            190,
            35,
        );
        if s.categories.is_empty() {
            s.status(&format!("No crosshairs found in {}", s.root.display()));
        } else {
            s.refresh_status();
        }
        return 0;
    }
    if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 {
        return DefWindowProcW(hwnd, message, w, l);
    }
    let s = state(hwnd);
    match message {
        WM_CTLCOLORSTATIC => {
            SetTextColor(w as Handle, 0xeeeeee);
            SetBkColor(w as Handle, 0x111111);
            return s.dark;
        }
        WM_HSCROLL if l == s.slider => {
            let value = SendMessageW(s.slider, 0x400, 0, 0) as f32 / 100.0;
            s.config.scale = value;
            s.dirty = true;
            set_scale_text(s);
            SetTimer(hwnd, 1, 50, null_mut());
            return 0;
        }
        WM_TIMER if w == 1 => {
            KillTimer(hwnd, 1);
            s.save();
            return 0;
        }
        WM_TIMER if w == 2 => {
            let running = FindWindowW(wide(OVERLAY_CLASS).as_ptr(), null()) != 0;
            if let Some((starting, since)) = s.pending {
                if running == starting || since.elapsed() >= Duration::from_secs(3) {
                    KillTimer(hwnd, 2);
                    s.pending = None;
                    if starting && !running {
                        s.status("Overlay exited or did not start");
                    } else if !starting && running {
                        s.status("Overlay did not stop");
                    } else {
                        s.refresh_status();
                    }
                }
            } else {
                KillTimer(hwnd, 2);
            }
            return 0;
        }
        WM_TIMER if w == 3 => {
            if let Some((target, generation)) = &s.monitored_target {
                if !ingame::still_running(target) {
                    SetWindowTextW(
                        s.ingame_status,
                        wide("Selected game window or process has closed.").as_ptr(),
                    );
                    s.monitored_target = None;
                    KillTimer(hwnd, 3);
                    return 0;
                }
                if let Some(status) = ingame::status(target.pid, generation) {
                    let text = match status.as_str() {
                        "rendering" => format!(
                            "In-game PID {}: Draw command queued; verify in game",
                            target.pid
                        ),
                        "stopped" => format!(
                            "In-game PID {}: Hidden (DLL remains loaded until game exits)",
                            target.pid
                        ),
                        _ => format!("In-game PID {}: {}", target.pid, status),
                    };
                    SetWindowTextW(s.ingame_status, wide(&text).as_ptr());
                }
            }
            return 0;
        }
        WM_COMMAND => {
            let id = w & 0xffff;
            let notification = (w >> 16) & 0xffff;
            match id {
                11 if notification == 1 => {
                    let index = SendMessageW(s.category, 0x147, 0, 0);
                    if index >= 0 && (index as usize) < s.categories.len() {
                        s.current = index as usize;
                        s.offset = 0;
                        s.clear_images();
                        InvalidateRect(s.gallery, null(), 1);
                    }
                }
                20 => overlay_start(hwnd, s),
                21 => {
                    if s.pending.is_some() {
                        return 0;
                    }
                    let overlay = FindWindowW(wide(OVERLAY_CLASS).as_ptr(), null());
                    if overlay != 0 {
                        PostMessageW(overlay, WM_CLOSE, 0, 0);
                        s.status("Overlay: Stopping");
                        s.pending = Some((false, Instant::now()));
                        SetTimer(hwnd, 2, 100, null_mut());
                    } else {
                        s.refresh_status();
                    }
                }
                22 => s.refresh_status(),
                24 => refresh_targets(s),
                25 => {
                    let selected = SendMessageW(s.target_combo, 0x147, 0, 0);
                    let Some(target) = usize::try_from(selected)
                        .ok()
                        .and_then(|i| s.targets.get(i))
                        .cloned()
                    else {
                        s.status("Select a running game window first.");
                        return 0;
                    };
                    KillTimer(hwnd, 3);
                    s.monitored_target = None;
                    if s.uncertain_targets
                        .iter()
                        .any(|previous| previous.same_process(&target))
                    {
                        SetWindowTextW(
                            s.ingame_status,
                            wide("Load result unknown; restart the game before trying again.")
                                .as_ptr(),
                        );
                        return 0;
                    }
                    s.dirty = true;
                    if !s.save() {
                        return 0;
                    }
                    let dll = std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(|p| p.join("aurora_ingame.dll")));
                    let Some(dll) = dll else {
                        s.status("Cannot locate the application directory.");
                        return 0;
                    };
                    SetWindowTextW(s.ingame_status, wide("Loading in-game overlay...").as_ptr());
                    UpdateWindow(hwnd);
                    match ingame::attach(&target, &dll, &s.config_path, &s.root) {
                        Ok((already_loaded, generation)) => {
                            let text = if already_loaded {
                                "Show requested; waiting for a frame."
                            } else {
                                "DLL loaded; waiting for rendering confirmation."
                            };
                            SetWindowTextW(s.ingame_status, wide(text).as_ptr());
                            s.monitored_target = Some((target, generation));
                            SetTimer(hwnd, 3, 1000, null_mut());
                        }
                        Err(error) => {
                            if error.contains("result is unknown") {
                                s.uncertain_targets.push(target.clone());
                            }
                            SetWindowTextW(s.ingame_status, wide(&error).as_ptr());
                        }
                    }
                }
                26 => {
                    let selected = SendMessageW(s.target_combo, 0x147, 0, 0);
                    let Some(target) = usize::try_from(selected)
                        .ok()
                        .and_then(|i| s.targets.get(i))
                        .cloned()
                    else {
                        SetWindowTextW(
                            s.ingame_status,
                            wide("Select a running game window first.").as_ptr(),
                        );
                        return 0;
                    };
                    KillTimer(hwnd, 3);
                    s.monitored_target = None;
                    match ingame::set_active(&target, &s.config_path, &s.root, false) {
                        Ok(generation) => {
                            SetWindowTextW(
                                s.ingame_status,
                                wide("Hide requested; waiting for the next game frame.").as_ptr(),
                            );
                            s.monitored_target = Some((target, generation));
                            SetTimer(hwnd, 3, 1000, null_mut());
                        }
                        Err(error) => {
                            SetWindowTextW(s.ingame_status, wide(&error).as_ptr());
                        }
                    }
                }
                _ => {}
            }
            return 0;
        }
        WM_CLOSE => {
            KillTimer(hwnd, 1);
            if !s.save() {
                if MessageBoxW(
                    hwnd,
                    wide("Settings could not be saved. Close anyway?").as_ptr(),
                    wide("Settings not saved").as_ptr(),
                    0x24,
                ) != 6
                {
                    return 0;
                }
            }
            DestroyWindow(hwnd);
            return 0;
        }
        WM_DESTROY => {
            s.clear_images();
            DeleteObject(s.dark);
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, w, l)
}

unsafe extern "system" fn gallery_proc(hwnd: Handle, message: u32, w: usize, l: isize) -> isize {
    let parent = GetParent(hwnd);
    if parent == 0 || GetWindowLongPtrW(parent, GWLP_USERDATA) == 0 {
        return DefWindowProcW(hwnd, message, w, l);
    }
    let s = state(parent);
    match message {
        WM_MOUSEWHEEL => {
            let delta = ((w >> 16) as u16 as i16) as i32;
            let count = s
                .categories
                .get(s.current)
                .map_or(0, |(_, files)| files.len() as i32);
            let rows = (count + COLUMNS - 1) / COLUMNS;
            s.offset = (s.offset - delta.signum() * 2).clamp(0, (rows - 3).max(0));
            InvalidateRect(hwnd, null(), 1);
            return 0;
        }
        WM_LBUTTONDOWN => {
            let x = (l as u16 as i16) as i32;
            let y = ((l >> 16) as u16 as i16) as i32;
            let index = ((y / CELL_H + s.offset) * COLUMNS + x / CELL_W) as usize;
            if x >= 0 && y >= 0 && x / CELL_W < COLUMNS {
                if let Some(path) = s
                    .categories
                    .get(s.current)
                    .and_then(|(_, files)| files.get(index))
                {
                    s.config.crosshair = path.to_string_lossy().replace('\\', "/");
                    s.dirty = true;
                    s.save();
                    InvalidateRect(hwnd, null(), 1);
                }
            }
            return 0;
        }
        WM_PAINT => {
            let mut paint: Paint = zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut client: Rect = zeroed();
            GetClientRect(hwnd, &mut client);
            FillRect(dc, &client, s.dark);
            let mut graphics = null_mut();
            GdipCreateFromHDC(dc, &mut graphics);
            if !graphics.is_null() {
                GdipSetInterpolationMode(graphics, 7);
            }
            let files = s
                .categories
                .get(s.current)
                .map(|(_, files)| files.clone())
                .unwrap_or_default();
            let selected = s.selected_path();
            for (index, relative) in files
                .iter()
                .enumerate()
                .skip((s.offset * COLUMNS) as usize)
                .take((COLUMNS * 3) as usize)
            {
                let visible = index as i32 - s.offset * COLUMNS;
                let x = (visible % COLUMNS) * CELL_W;
                let y = (visible / COLUMNS) * CELL_H;
                let is_selected = relative.to_string_lossy().replace('\\', "/") == selected;
                let brush = CreateSolidBrush(if is_selected { 0xffffff } else { 0xe0e0e0 });
                let card = Rect {
                    left: x + 3,
                    top: y + 3,
                    right: x + CELL_W - 3,
                    bottom: y + CELL_H - 3,
                };
                FillRect(dc, &card, brush);
                DeleteObject(brush);
                let image = *s.images.entry(relative.clone()).or_insert_with(|| {
                    let mut image = null_mut();
                    if GdipLoadImageFromFile(wide_path(&s.root.join(relative)).as_ptr(), &mut image)
                        != 0
                    {
                        null_mut()
                    } else {
                        image
                    }
                });
                if !image.is_null() && !graphics.is_null() {
                    let (mut iw, mut ih) = (0, 0);
                    if GdipGetImageWidth(image, &mut iw) == 0
                        && GdipGetImageHeight(image, &mut ih) == 0
                        && iw > 0
                        && ih > 0
                    {
                        let factor = (64.0f32 / iw as f32).min(64.0 / ih as f32).min(1.0);
                        let (dw, dh) = (
                            (iw as f32 * factor).max(1.0) as i32,
                            (ih as f32 * factor).max(1.0) as i32,
                        );
                        GdipDrawImageRectI(
                            graphics,
                            image,
                            x + (CELL_W - dw) / 2,
                            y + 7 + (64 - dh) / 2,
                            dw,
                            dh,
                        );
                    }
                }
                SetTextColor(dc, 0x111111);
                SetBkMode(dc, 1);
                let name = relative.file_stem().unwrap_or_default().to_string_lossy();
                let text = wide(&name);
                let mut label = Rect {
                    left: x + 5,
                    top: y + 73,
                    right: x + CELL_W - 5,
                    bottom: y + CELL_H - 4,
                };
                DrawTextW(dc, text.as_ptr(), -1, &mut label, 0x0001 | 0x0004 | 0x8000);
            }
            if !graphics.is_null() {
                GdipDeleteGraphics(graphics);
            }
            EndPaint(hwnd, &paint);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, w, l)
}

pub fn run() -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let mut gdiplus = 0;
        let startup = GdiStartup {
            version: 1,
            callback: null_mut(),
            suppress_thread: 0,
            suppress_codecs: 0,
        };
        if GdiplusStartup(&mut gdiplus, &startup, null_mut()) != 0 {
            return Err("Could not initialize image previews".into());
        }
        InitCommonControlsEx(&InitControls {
            size: size_of::<InitControls>() as u32,
            classes: 4,
        });
        let dark = CreateSolidBrush(0x111111);
        let main_class = wide("AuroraRustController");
        let gallery_class = wide("AuroraRustGallery");
        let class = |name: *const u16, proc: Proc| WndClass {
            style: 0,
            proc,
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: 0,
            cursor: LoadCursorW(0, 32512 as *const u16),
            background: dark,
            menu: null(),
            class: name,
        };
        if RegisterClassW(&class(main_class.as_ptr(), Some(window_proc))) == 0
            || RegisterClassW(&class(gallery_class.as_ptr(), Some(gallery_proc))) == 0
        {
            DeleteObject(dark);
            GdiplusShutdown(gdiplus);
            return Err("Could not register controller window".into());
        }
        let config_path = config::config_path();
        let settings = Config::load(&config_path).unwrap_or_default();
        let root = config::resource_root();
        let categories = scan(&root);
        let category = settings
            .crosshair
            .replace('\\', "/")
            .split('/')
            .next()
            .unwrap_or("")
            .to_owned();
        let current = categories
            .iter()
            .position(|(name, _)| name == &category)
            .or_else(|| categories.iter().position(|(name, _)| name == "dots"))
            .unwrap_or(0);
        let mut s = Box::new(State {
            config: settings,
            config_path,
            root,
            categories,
            current,
            offset: 0,
            images: HashMap::new(),
            status: 0,
            scale_label: 0,
            slider: 0,
            category: 0,
            gallery: 0,
            target_combo: 0,
            targets: Vec::new(),
            uncertain_targets: Vec::new(),
            ingame_status: 0,
            monitored_target: None,
            dark,
            dirty: false,
            pending: None,
        });
        let hwnd = CreateWindowExW(
            0,
            main_class.as_ptr(),
            wide("Aurora Crosshair Controller").as_ptr(),
            0x00ca0000,
            i32::MIN,
            i32::MIN,
            1000,
            815,
            0,
            0,
            instance,
            (&mut *s as *mut State).cast(),
        );
        if hwnd == 0 {
            DeleteObject(dark);
            GdiplusShutdown(gdiplus);
            return Err("Could not create controller window".into());
        }
        ShowWindow(hwnd, 5);
        UpdateWindow(hwnd);
        let mut message: Msg = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result <= 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        GdiplusShutdown(gdiplus);
    }
    Ok(())
}
