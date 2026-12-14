//! Opt-in Direct3D 11 renderer. Loaded only into a process selected by the user.
#![cfg(windows)]

#[allow(dead_code)]
#[path = "../../src/config.rs"]
mod config;

use hudhook::hooks::dx11::ImguiDx11Hooks;
use hudhook::imgui::{self, Context, TextureId, Ui};
use hudhook::{ImguiRenderLoop, MessageFilter, RenderContext};
use image::ImageDecoder;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}
const LOCAL_APP_DATA: Guid = Guid {
    data1: 0xf1b32785,
    data2: 0x6fba,
    data3: 0x4fcf,
    data4: [0x9d, 0x55, 0x7b, 0x8e, 0x7f, 0x15, 0x70, 0x91],
};
#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: isize, path: *mut *mut u16) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(ptr: *mut c_void);
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut isize) -> i32;
}

fn local_app_data() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        let mut raw = ptr::null_mut();
        if SHGetKnownFolderPath(&LOCAL_APP_DATA, 0, 0, &mut raw) < 0 || raw.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let path = PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(
            raw, len,
        )));
        CoTaskMemFree(raw.cast());
        Some(path)
    }
}

#[derive(Clone, PartialEq)]
struct Control {
    config: PathBuf,
    resources: PathBuf,
    active: bool,
    generation: String,
}

fn read_control(path: &Path) -> Option<Control> {
    let text = std::fs::read_to_string(path).ok()?;
    if text.len() > 65536 {
        return None;
    }
    let (mut config, mut resources, mut active, mut generation) = (None, None, None, None);
    for line in text.lines() {
        let (key, value) = line.split_once('=')?;
        match key {
            "config" if config.is_none() => config = Some(PathBuf::from(value)),
            "resources" if resources.is_none() => resources = Some(PathBuf::from(value)),
            "active" if active.is_none() => {
                active = match value {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => return None,
                }
            }
            "generation"
                if generation.is_none()
                    && !value.is_empty()
                    && value.len() <= 128
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') =>
            {
                generation = Some(value.to_owned())
            }
            _ => return None,
        }
    }
    let c = Control {
        config: config?,
        resources: resources?,
        active: active?,
        generation: generation?,
    };
    if c.config.is_absolute() && c.resources.is_absolute() {
        Some(c)
    } else {
        None
    }
}

fn load_image(path: &Path) -> Option<image::RgbaImage> {
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16 * 1024 * 1024 {
        return None;
    }
    image::DynamicImage::from_decoder(decoder)
        .ok()
        .map(|i| i.into_rgba8())
}

struct Snapshot {
    control: Option<Control>,
    settings: config::Settings,
    path: Option<PathBuf>,
    image: Option<Arc<image::RgbaImage>>,
}
struct Shared {
    latest: Mutex<Option<Snapshot>>,
    status: Mutex<String>,
}

fn shared_worker() -> Option<Arc<Shared>> {
    static WORKER: OnceLock<Option<Arc<Shared>>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            // The worker intentionally lives until process exit. Pin our module
            // before starting it so no thread can execute unloaded DLL code.
            let mut module = 0isize;
            if unsafe {
                GetModuleHandleExW(
                    0x1 | 0x4,
                    shared_worker as *const () as *const u16,
                    &mut module,
                )
            } == 0
            {
                return None;
            }
            let dir = local_app_data()?.join("AuroraCrosshair");
            let name = format!("ingame-{}", std::process::id());
            let control_path = dir.join(format!("{name}.txt"));
            let status_path = dir.join(format!("{name}.status"));
            let shared = Arc::new(Shared {
                latest: Mutex::new(None),
                status: Mutex::new(String::new()),
            });
            let worker = Arc::clone(&shared);
            if std::thread::Builder::new()
                .name("aurora-ingame-settings".into())
                .spawn(move || {
                    let mut settings = config::Settings::default();
                    let mut cached_path: Option<PathBuf> = None;
                    let mut cached_image: Option<Arc<image::RgbaImage>> = None;
                    let mut last_status = String::new();
                    loop {
                        let control = read_control(&control_path);
                        let mut path = None;
                        let mut image = None;
                        if let Some(c) = control.as_ref().filter(|c| c.active) {
                            settings = config::read_settings(&c.config, &settings);
                            let selected = c.resources.join(&settings.crosshair);
                            if cached_path.as_ref() != Some(&selected) || cached_image.is_none() {
                                cached_image = load_image(&selected).map(Arc::new);
                                cached_path = Some(selected.clone());
                            }
                            path = Some(selected);
                            image = cached_image.clone();
                        }
                        if let Ok(mut slot) = worker.latest.lock() {
                            *slot = Some(Snapshot {
                                control,
                                settings: settings.clone(),
                                path,
                                image,
                            });
                        }
                        if let Ok(status) = worker.status.lock() {
                            if !status.is_empty()
                                && *status != last_status
                                && std::fs::write(&status_path, status.as_bytes()).is_ok()
                            {
                                last_status.clone_from(&status);
                            }
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                })
                .is_err()
            {
                return None;
            }
            Some(shared)
        })
        .clone()
}

struct Crosshair {
    worker: Option<Arc<Shared>>,
    settings: config::Settings,
    image_path: Option<PathBuf>,
    image: Option<Arc<image::RgbaImage>>,
    texture: Option<TextureId>,
    textures: Vec<((u32, u32), TextureId)>,
    active: bool,
    generation: String,
    desired_status: String,
    status_message: &'static str,
    status_generation: String,
    status_dirty: bool,
}

impl Crosshair {
    fn new() -> Self {
        Self {
            worker: None,
            settings: config::Settings::default(),
            image_path: None,
            image: None,
            texture: None,
            textures: Vec::new(),
            active: false,
            generation: String::new(),
            desired_status: String::new(),
            status_message: "",
            status_generation: String::new(),
            status_dirty: false,
        }
    }

    fn status(&mut self, message: &'static str) {
        if self.status_message != message || self.status_generation != self.generation {
            self.desired_status = format!("{}\n{}", self.generation, message);
            self.status_message = message;
            self.status_generation.clone_from(&self.generation);
            self.status_dirty = true;
        }
        self.flush_status();
    }

    fn flush_status(&mut self) {
        if !self.status_dirty {
            return;
        }
        if let Some(worker) = &self.worker {
            if let Ok(mut status) = worker.status.try_lock() {
                if *status != self.desired_status {
                    status.clone_from(&self.desired_status);
                }
                self.status_dirty = false;
            }
        }
    }

    fn update(&mut self, renderer: &mut dyn RenderContext) {
        let snapshot = self
            .worker
            .as_ref()
            .and_then(|w| w.latest.try_lock().ok().and_then(|mut slot| slot.take()));
        let Some(snapshot) = snapshot else { return };
        let Some(control) = snapshot.control else {
            self.active = false;
            self.status("control unavailable");
            return;
        };
        self.generation = control.generation;
        self.active = control.active;
        if !self.active {
            self.status("stopped");
            return;
        }
        self.settings = snapshot.settings;
        let Some(path) = snapshot.path else {
            self.active = false;
            return;
        };
        if self.image_path.as_ref() != Some(&path) || self.texture.is_none() {
            let decoded = snapshot.image;
            if let Some(image) = decoded {
                // hudhook requires equal dimensions for replacement, and cannot
                // delete textures independently. Reuse by size with a bounded cache.
                let dimensions = (image.width(), image.height());
                let texture = match self.textures.iter().find(|(size, _)| *size == dimensions) {
                    Some((_, id)) => renderer
                        .replace_texture(*id, image.as_raw(), image.width(), image.height())
                        .ok()
                        .map(|_| *id),
                    None if self.textures.len() < 64
                        && self
                            .textures
                            .iter()
                            .map(|((w, h), _)| u64::from(*w) * u64::from(*h))
                            .sum::<u64>()
                            + u64::from(image.width()) * u64::from(image.height())
                            <= 64 * 1024 * 1024 =>
                    {
                        let id = renderer
                            .load_texture(image.as_raw(), image.width(), image.height())
                            .ok();
                        if let Some(id) = id {
                            self.textures.push((dimensions, id));
                        }
                        id
                    }
                    None => None,
                };
                if let Some(texture) = texture {
                    self.texture = Some(texture);
                    self.image = Some(image);
                    self.image_path = Some(path);
                } else {
                    self.active = false;
                    self.status("texture upload failed");
                    return;
                }
            } else {
                self.active = false;
                self.status("image load failed");
                return;
            }
        }
    }
}

impl ImguiRenderLoop for Crosshair {
    fn initialize<'a>(&'a mut self, _ctx: &mut Context, _renderer: &'a mut dyn RenderContext) {
        // A recreated device invalidates all previous texture IDs.
        self.texture = None;
        self.textures.clear();
        self.worker = shared_worker();
    }

    fn before_render<'a>(&'a mut self, _ctx: &mut Context, renderer: &'a mut dyn RenderContext) {
        self.update(renderer);
        self.flush_status();
    }

    fn render(&mut self, ui: &mut Ui) {
        if !self.active {
            return;
        }
        if let (Some(id), Some(image)) = (self.texture, &self.image) {
            let screen = ui.io().display_size;
            let size = [
                image.width() as f32 * self.settings.scale,
                image.height() as f32 * self.settings.scale,
            ];
            let min = [(screen[0] - size[0]) * 0.5, (screen[1] - size[1]) * 0.5];
            let max = [min[0] + size[0], min[1] + size[1]];
            ui.get_foreground_draw_list()
                .add_image(id, min, max)
                .build();
            self.status("rendering");
        }
    }

    fn message_filter(&self, _io: &imgui::Io) -> MessageFilter {
        MessageFilter::empty()
    }
}

hudhook::hudhook!(ImguiDx11Hooks, Crosshair::new());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_requires_complete_absolute_paths_and_valid_generation() {
        let path =
            std::env::temp_dir().join(format!("aurora-control-test-{}.txt", std::process::id()));
        std::fs::write(
            &path,
            "config=C:\\test\\settings.txt\nresources=C:\\assets\nactive=1\ngeneration=abc-123\n",
        )
        .unwrap();
        let control = read_control(&path).unwrap();
        assert!(control.active);
        assert_eq!(control.generation, "abc-123");
        for invalid in [
            "config=relative\nresources=C:\\assets\nactive=1\ngeneration=a\n",
            "config=C:\\settings\nresources=C:\\assets\nactive=1\ngeneration=a\ngeneration=b\n",
            "config=C:\\settings\nresources=C:\\assets\nactive=1\ngeneration=bad value\n",
            "config=C:\\settings\nresources=C:\\assets\nactive=2\ngeneration=a\n",
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert!(read_control(&path).is_none());
        }
        std::fs::remove_file(path).unwrap();
    }
}
