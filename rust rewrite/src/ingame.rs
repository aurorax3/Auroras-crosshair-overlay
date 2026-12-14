//! Opt-in attachment to a single, user-selected 64-bit game process.
use std::ffi::c_void;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::path::PathBuf;
use std::ptr::null_mut;

type Handle = isize;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct FileTime {
    low: u32,
    high: u32,
}

#[repr(C)]
struct ModuleEntry {
    size: u32,
    module_id: u32,
    process_id: u32,
    global_usage: u32,
    process_usage: u32,
    base: *mut u8,
    base_size: u32,
    module: Handle,
    name: [u16; 256],
    path: [u16; 260],
}
#[repr(C)]
struct ModuleInfo {
    base: *mut c_void,
    size: u32,
    entry: *mut c_void,
}
#[repr(C)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}

#[derive(Clone)]
pub struct Target {
    pub pid: u32,
    pub label: String,
    hwnd: Handle,
    created: FileTime,
}
impl Target {
    pub fn same_process(&self, other: &Self) -> bool {
        self.pid == other.pid && self.created == other.created
    }
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(
        callback: Option<unsafe extern "system" fn(Handle, isize) -> i32>,
        data: isize,
    ) -> i32;
    fn IsWindowVisible(hwnd: Handle) -> i32;
    fn GetWindowTextLengthW(hwnd: Handle) -> i32;
    fn GetWindowTextW(hwnd: Handle, text: *mut u16, len: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: Handle, pid: *mut u32) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetProcessTimes(
        process: Handle,
        created: *mut FileTime,
        exited: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> i32;
    fn IsWow64Process2(process: Handle, process_machine: *mut u16, native_machine: *mut u16)
        -> i32;
    fn VirtualAllocEx(
        process: Handle,
        address: *mut c_void,
        size: usize,
        kind: u32,
        protect: u32,
    ) -> *mut c_void;
    fn VirtualFreeEx(process: Handle, address: *mut c_void, size: usize, kind: u32) -> i32;
    fn WriteProcessMemory(
        process: Handle,
        address: *mut c_void,
        data: *const c_void,
        size: usize,
        written: *mut usize,
    ) -> i32;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut Handle) -> i32;
    fn GetModuleFileNameW(module: Handle, path: *mut u16, size: u32) -> u32;
    fn GetCurrentProcess() -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
    fn CreateRemoteThread(
        process: Handle,
        attributes: *mut c_void,
        stack: usize,
        start: Option<unsafe extern "system" fn(*mut c_void) -> u32>,
        param: *mut c_void,
        flags: u32,
        id: *mut u32,
    ) -> Handle;
    fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    fn GetExitCodeThread(thread: Handle, code: *mut u32) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Module32FirstW(snapshot: Handle, entry: *mut ModuleEntry) -> i32;
    fn Module32NextW(snapshot: Handle, entry: *mut ModuleEntry) -> i32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
}
#[link(name = "psapi")]
extern "system" {
    fn GetModuleInformation(
        process: Handle,
        module: Handle,
        info: *mut ModuleInfo,
        size: u32,
    ) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: Handle, path: *mut *mut u16)
        -> i32;
}
#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(ptr: *mut c_void);
}

struct OwnedHandle(Handle);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

unsafe fn creation_time(process: Handle) -> Option<FileTime> {
    let mut created = FileTime { low: 0, high: 0 };
    let (mut exited, mut kernel, mut user) = (created, created, created);
    (GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) != 0)
        .then_some(created)
}

pub fn targets() -> Vec<Target> {
    unsafe extern "system" fn visit(hwnd: Handle, data: isize) -> i32 {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == std::process::id() {
            return 1;
        }
        let process = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if process == 0 {
            return 1;
        }
        let process = OwnedHandle(process);
        let Some(created) = creation_time(process.0) else {
            return 1;
        };
        let mut text = vec![0u16; (len as usize).min(1024) + 1];
        let copied = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
        if copied <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&text[..copied as usize]);
        let list = &mut *(data as *mut Vec<Target>);
        if !list.iter().any(|t| t.pid == pid) {
            list.push(Target {
                pid,
                label: format!("{title}  [PID {pid}]"),
                hwnd,
                created,
            });
        }
        1
    }
    let mut list: Vec<Target> = Vec::new();
    unsafe {
        EnumWindows(Some(visit), &mut list as *mut _ as isize);
    }
    list.sort_by_key(|t| t.label.to_lowercase());
    list
}

fn control_dir() -> Result<PathBuf, String> {
    // FOLDERID_LocalAppData, identical to the DLL's known-folder lookup.
    let id = Guid {
        a: 0xf1b32785,
        b: 0x6fba,
        c: 0x4fcf,
        d: [0x9d, 0x55, 0x7b, 0x8e, 0x7f, 0x15, 0x70, 0x91],
    };
    unsafe {
        let mut ptr = null_mut();
        if SHGetKnownFolderPath(&id, 0, 0, &mut ptr) < 0 || ptr.is_null() {
            return Err("Cannot find local application data.".into());
        }
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        use std::os::windows::ffi::OsStringExt;
        let path = PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(
            ptr, len,
        )))
        .join("AuroraCrosshair");
        CoTaskMemFree(ptr.cast());
        Ok(path)
    }
}

pub fn status(pid: u32, generation: &str) -> Option<String> {
    let text =
        std::fs::read_to_string(control_dir().ok()?.join(format!("ingame-{pid}.status"))).ok()?;
    let (actual, status) = text.trim().split_once('\n')?;
    (actual.trim_end_matches('\r') == generation).then(|| status.trim().to_owned())
}

pub fn still_running(target: &Target) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(target.hwnd, &mut pid);
        if pid != target.pid {
            return false;
        }
        let process = OpenProcess(0x1000, 0, pid);
        if process == 0 {
            return false;
        }
        let process = OwnedHandle(process);
        creation_time(process.0) == Some(target.created)
    }
}

pub fn set_active(
    target: &Target,
    config: &Path,
    resources: &Path,
    active: bool,
) -> Result<String, String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(target.hwnd, &mut pid);
        if pid != target.pid {
            return Err("Selected game has closed. Refresh the list.".into());
        }
        let process = OpenProcess(0x1000, 0, pid);
        if process == 0 {
            return Err("Cannot verify the selected process.".into());
        }
        let process = OwnedHandle(process);
        if creation_time(process.0) != Some(target.created) {
            return Err("Selected game has changed. Refresh the list.".into());
        }
    }
    let config =
        std::fs::canonicalize(config).map_err(|e| format!("Cannot resolve settings path: {e}"))?;
    let resources = std::fs::canonicalize(resources)
        .map_err(|e| format!("Cannot resolve resource directory: {e}"))?;
    let config = config.to_str().ok_or("Settings path is not valid UTF-8.")?;
    let resources = resources
        .to_str()
        .ok_or("Resource path is not valid UTF-8.")?;
    if config.contains(['\n', '\r']) || resources.contains(['\n', '\r']) {
        return Err("Settings and resource paths cannot contain line breaks.".into());
    }
    let dir = control_dir()?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Cannot create in-game control directory: {e}"))?;
    let destination = dir.join(format!("ingame-{}.txt", target.pid));
    let tmp = dir.join(format!(".ingame-{}-{}.tmp", target.pid, std::process::id()));
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let generation = format!(
        "{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        write!(
            file,
            "config={config}\nresources={resources}\nactive={}\ngeneration={generation}\n",
            u8::from(active)
        )
        .map_err(|e| e.to_string())?;
        drop(file);
        let from: Vec<u16> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 1) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
        .map(|()| generation)
        .map_err(|e| format!("Cannot publish in-game settings: {e}"))
}

unsafe fn already_loaded(pid: u32, dll: &Path) -> Result<bool, String> {
    let snapshot = CreateToolhelp32Snapshot(0x00000008 | 0x00000010, pid);
    if snapshot == -1 {
        return Err(format!(
            "Cannot inspect target modules: {}",
            std::io::Error::last_os_error()
        ));
    }
    let snapshot = OwnedHandle(snapshot);
    let mut entry: ModuleEntry = std::mem::zeroed();
    entry.size = std::mem::size_of::<ModuleEntry>() as u32;
    let mut ok = Module32FirstW(snapshot.0, &mut entry);
    if ok == 0 {
        return Err(format!(
            "Cannot inspect target modules: {}",
            std::io::Error::last_os_error()
        ));
    }
    while ok != 0 {
        let name_len = entry
            .name
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.name.len());
        let name = String::from_utf16_lossy(&entry.name[..name_len]);
        if name.eq_ignore_ascii_case("aurora_ingame.dll") {
            let len = entry
                .path
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.path.len());
            let existing = PathBuf::from(String::from_utf16_lossy(&entry.path[..len]));
            let existing = std::fs::canonicalize(existing)
                .map_err(|e| format!("Cannot verify loaded DLL: {e}"))?;
            if existing != dll {
                return Err(
                    "A different Aurora in-game DLL is already loaded. Restart the game.".into(),
                );
            }
            return Ok(true);
        }
        ok = Module32NextW(snapshot.0, &mut entry);
    }
    Ok(false)
}

/// Resolve the forwarded export in its owning image, then translate the
/// checked RVA using the target's mapping of that same system image.
unsafe fn remote_loader(pid: u32) -> Result<*const c_void, String> {
    let kernel: Vec<u16> = "kernel32.dll".encode_utf16().chain(Some(0)).collect();
    let load = GetProcAddress(
        GetModuleHandleW(kernel.as_ptr()),
        b"LoadLibraryW\0".as_ptr(),
    );
    if load.is_null() {
        return Err("Cannot locate LoadLibraryW.".into());
    }
    let mut owner = 0;
    if GetModuleHandleExW(0x00000006, load.cast(), &mut owner) == 0 || owner == 0 {
        return Err("Cannot determine the module containing LoadLibraryW.".into());
    }
    let mut info: ModuleInfo = std::mem::zeroed();
    if GetModuleInformation(
        GetCurrentProcess(),
        owner,
        &mut info,
        std::mem::size_of::<ModuleInfo>() as u32,
    ) == 0
    {
        return Err("Cannot inspect the local system module.".into());
    }
    let offset = (load as usize)
        .checked_sub(info.base as usize)
        .ok_or("Invalid local LoadLibraryW address.")?;
    if offset >= info.size as usize {
        return Err("LoadLibraryW is outside its owning module.".into());
    }
    let mut path = vec![0u16; 32768];
    let len = GetModuleFileNameW(owner, path.as_mut_ptr(), path.len() as u32) as usize;
    if len == 0 || len >= path.len() {
        return Err("Cannot identify the local system module.".into());
    }
    use std::os::windows::ffi::OsStringExt;
    let local_path = PathBuf::from(std::ffi::OsString::from_wide(&path[..len]));
    let local_path = std::fs::canonicalize(&local_path)
        .map_err(|e| format!("Cannot verify local system module: {e}"))?;
    let name = local_path
        .file_name()
        .ok_or("System module has no filename.")?;
    let snapshot = CreateToolhelp32Snapshot(0x00000008 | 0x00000010, pid);
    if snapshot == -1 {
        return Err(format!(
            "Cannot inspect target modules: {}",
            std::io::Error::last_os_error()
        ));
    }
    let snapshot = OwnedHandle(snapshot);
    let mut module: ModuleEntry = std::mem::zeroed();
    module.size = std::mem::size_of::<ModuleEntry>() as u32;
    let mut ok = Module32FirstW(snapshot.0, &mut module);
    while ok != 0 {
        let name_len = module
            .name
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(module.name.len());
        let remote_name = std::ffi::OsString::from_wide(&module.name[..name_len]);
        if remote_name
            .to_string_lossy()
            .eq_ignore_ascii_case(&name.to_string_lossy())
        {
            let len = module
                .path
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(module.path.len());
            if len == module.path.len() {
                return Err("Target system module path was truncated.".into());
            }
            let remote_path = PathBuf::from(std::ffi::OsString::from_wide(&module.path[..len]));
            let remote_path = std::fs::canonicalize(remote_path)
                .map_err(|e| format!("Cannot verify target system module: {e}"))?;
            if !remote_path
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&local_path.as_os_str().to_string_lossy())
            {
                return Err("Target system module differs from the controller's module.".into());
            }
            if offset >= module.base_size as usize || info.size != module.base_size {
                return Err("Target system module has a different image size.".into());
            }
            let address = (module.base as usize)
                .checked_add(offset)
                .ok_or("Invalid target LoadLibraryW address.")?;
            return Ok(address as *const c_void);
        }
        ok = Module32NextW(snapshot.0, &mut module);
    }
    Err("Cannot find the system loader module in the target process.".into())
}

/// LoadLibrary returning successfully only establishes that the library loaded;
/// it does not establish that the graphics hook has initialized or drawn.
pub fn attach(
    target: &Target,
    dll: &Path,
    config: &Path,
    resources: &Path,
) -> Result<(bool, String), String> {
    if !cfg!(target_arch = "x86_64") {
        return Err("The controller and in-game DLL must be 64-bit.".into());
    }
    let dll = std::fs::canonicalize(dll)
        .map_err(|e| format!("Cannot find in-game DLL at {}: {e}", dll.display()))?;
    let wide: Vec<u16> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(target.hwnd, &mut pid);
        if pid != target.pid {
            return Err("The selected window has closed or changed. Refresh the list.".into());
        }
        // CREATE_THREAD | QUERY_INFORMATION | VM_OPERATION | VM_WRITE | VM_READ
        let process = OpenProcess(0x002a | 0x0400 | 0x0010, 0, pid);
        if process == 0 {
            return Err(format!(
                "Cannot open the selected process: {}",
                std::io::Error::last_os_error()
            ));
        }
        let process = OwnedHandle(process);
        if creation_time(process.0) != Some(target.created) {
            return Err("The selected process has exited or changed. Refresh the list.".into());
        }
        let (mut machine, mut native) = (0u16, 0u16);
        if IsWow64Process2(process.0, &mut machine, &mut native) == 0 {
            return Err(format!(
                "Cannot determine target architecture: {}",
                std::io::Error::last_os_error()
            ));
        }
        if machine != 0 || native != 0x8664 {
            return Err("Only 64-bit x86 Direct3D 11 processes are supported.".into());
        }
        let loaded = already_loaded(pid, &dll)?;
        if !loaded {
            let _ = std::fs::remove_file(control_dir()?.join(format!("ingame-{pid}.status")));
        }
        let generation = set_active(target, config, resources, true)?;
        if loaded {
            return Ok((true, generation));
        }
        let size = wide.len() * 2;
        let remote = VirtualAllocEx(process.0, null_mut(), size, 0x3000, 0x04);
        if remote.is_null() {
            return Err(format!(
                "Cannot allocate target memory: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut written = 0;
        if WriteProcessMemory(process.0, remote, wide.as_ptr().cast(), size, &mut written) == 0
            || written != size
        {
            let error = std::io::Error::last_os_error();
            VirtualFreeEx(process.0, remote, 0, 0x8000);
            return Err(format!("Cannot write the DLL path: {error}"));
        }
        let load = match remote_loader(pid) {
            Ok(load) => load,
            Err(error) => {
                VirtualFreeEx(process.0, remote, 0, 0x8000);
                return Err(error);
            }
        };
        let thread = CreateRemoteThread(
            process.0,
            null_mut(),
            0,
            Some(std::mem::transmute(load)),
            remote,
            0,
            null_mut(),
        );
        if thread == 0 {
            let error = std::io::Error::last_os_error();
            VirtualFreeEx(process.0, remote, 0, 0x8000);
            return Err(format!("Cannot load into the selected process: {error}"));
        }
        let thread = OwnedHandle(thread);
        let wait = WaitForSingleObject(thread.0, 5000);
        if wait != 0 {
            // The remote thread may still use this allocation; do not free it.
            return Err("The load did not finish within five seconds; its result is unknown. Restart the game before retrying.".into());
        }
        let mut result = 0;
        let got_result = GetExitCodeThread(thread.0, &mut result);
        VirtualFreeEx(process.0, remote, 0, 0x8000);
        match already_loaded(pid, &dll) {
            Ok(true) => Ok((false, generation)),
            Ok(false) if got_result != 0 && result == 0 => {
                Err("Windows could not load the in-game DLL in the selected process.".into())
            }
            _ => Err("The DLL load result is unknown. Restart the game before retrying.".into()),
        }
    }
}
