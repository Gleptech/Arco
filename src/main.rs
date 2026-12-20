#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ffi::c_void,
    mem, ptr,
};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::Gdi::{
        BeginPaint, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC,
        DeleteObject, EndPaint, EnumDisplayMonitors, FillRect, InvalidateRect, RoundRect,
        SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, PAINTSTRUCT,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, ShowWindow,
        TranslateMessage, UpdateLayeredWindow, MSG, SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSW,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    },
};

use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
const APP_VERSION: &str = concat!("Arco ", env!("CARGO_PKG_VERSION"));
const ANIMATION_TIMER: usize = 42;
const ANIMATION_FRAME_MS: u32 = 16;
const SPLIT_SWEEP_SECONDS: f32 = 0.54;
const RADIUS_TRANSITION_SECONDS: f32 = 0.30;
const AMBIENT_TIMER: usize = 43;
const DISPLAY_REFRESH_TIMER: usize = 48;
const SETTINGS_BACKGROUND: u32 = 0x202020;
const CORNER_RADIUS: i32 = 25;
const AMBIENT_MIN_RADIUS: f32 = CORNER_RADIUS as f32;
const TRAY_MSG: u32 = WM_APP + 1;
const SHOW_SETTINGS_MSG: u32 = WM_APP + 2;
const ZORDER_MSG: u32 = WM_APP + 3;
const ZORDER_TIMER: usize = 50;

// Out-of-context WinEvent callbacks run on the installing UI thread.
// Raw user32 declarations keep the existing windows-sys feature set intact.
type EventHook = *mut c_void;
type EventCallback = unsafe extern "system" fn(EventHook, u32, HWND, i32, i32, u32, u32);
#[link(name = "user32")]
extern "system" {
    #[link_name = "SetWinEventHook"]
    fn arco_set_event_hook(
        min: u32,
        max: u32,
        module: *mut c_void,
        callback: Option<EventCallback>,
        process: u32,
        thread: u32,
        flags: u32,
    ) -> EventHook;
    #[link_name = "UnhookWinEvent"]
    fn arco_unhook_event(hook: EventHook) -> i32;
}
thread_local! {
    static ZORDER_PENDING: Cell<bool> = const { Cell::new(false) };
}

unsafe fn raise_overlay(hwnd: HWND) {
    // No activation, geometry change, or bitmap regeneration.
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
    );
}
unsafe fn restore_overlay_order() {
    OVERLAYS.with(|overlays| {
        for (window, _) in overlays.borrow().iter() {
            if IsWindowVisible(*window) != 0 {
                raise_overlay(*window);
            }
        }
    });
}
unsafe fn queue_overlay_order() {
    let settings = SETTINGS.with(Cell::get);
    if settings.is_null() {
        return;
    }
    if !ZORDER_PENDING.with(|p| p.replace(true)) && PostMessageW(settings, ZORDER_MSG, 0, 0) == 0 {
        ZORDER_PENDING.with(|p| p.set(false));
    }
}
unsafe extern "system" fn overlay_event(
    _: EventHook,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if hwnd.is_null() || object != 0 || child != 0 {
        return;
    }
    // Foreground and minimize events, plus foreground window movement/maximize.
    if event == 0x0003
        || event == 0x0016
        || event == 0x0017
        || (event == 0x800B && hwnd == GetForegroundWindow())
    {
        queue_overlay_order();
    } else if event == 0x8002 || event == 0x800B {
        // Taskbar show/move, including secondary-monitor taskbars.
        let mut name = [0u16; 64];
        let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
        if len > 0 {
            let name = String::from_utf16_lossy(&name[..len as usize]);
            if name == "Shell_TrayWnd" || name == "Shell_SecondaryTrayWnd" {
                queue_overlay_order();
            }
        }
    }
}
struct OverlayEventHooks(Vec<EventHook>);
impl OverlayEventHooks {
    unsafe fn install() -> Self {
        let mut hooks = Vec::new();
        for event in [0x0003, 0x0016, 0x0017, 0x8002, 0x800B] {
            // WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS.
            let hook =
                arco_set_event_hook(event, event, ptr::null_mut(), Some(overlay_event), 0, 0, 2);
            if !hook.is_null() {
                hooks.push(hook);
            } else {
                eprintln!(
                    "Overlay event hook {event:#x} failed: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
        Self(hooks)
    }
}
impl Drop for OverlayEventHooks {
    fn drop(&mut self) {
        for hook in self.0.drain(..) {
            unsafe {
                arco_unhook_event(hook);
            }
        }
    }
}

// Keep the named mutex handle alive until all windows have been destroyed.
struct InstanceGuard(windows_sys::Win32::Foundation::HANDLE);
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

unsafe fn single_instance() -> Option<InstanceGuard> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name = wide(r"Local\Arco.SingleInstance");
    let handle = CreateMutexW(ptr::null(), 0, name.as_ptr());
    let error = GetLastError();
    if handle.is_null() {
        MessageBoxW(
            ptr::null_mut(),
            wide("Could not initialize single-instance protection.").as_ptr(),
            wide("Arco").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
        return None;
    }
    let guard = InstanceGuard(handle);
    if error == ERROR_ALREADY_EXISTS {
        if !std::env::args().any(|arg| arg == "--hidden") {
            let class = wide("ArcoSettings");
            // Allow the first instance time to finish creating its settings window.
            for _ in 0..100 {
                let hwnd = FindWindowW(class.as_ptr(), ptr::null());
                if !hwnd.is_null() {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    if pid != 0 {
                        AllowSetForegroundWindow(pid);
                    }
                    PostMessageW(hwnd, SHOW_SETTINGS_MSG, 0, 0);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        return None;
    }
    Some(guard)
}
thread_local! {

    static GUIDE_FADE: Cell<(f32,f32,std::time::Instant)> = Cell::new((0.,0.,std::time::Instant::now()));

    static AMBIENT_ENABLED: Cell<bool> = const { Cell::new(true) };
    static MIC_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static CAMERA_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static NETWORK_STATE: Cell<Option<bool>> = const { Cell::new(None) };
    static NETWORK_RECOVERY: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    static AC_POWER: Cell<bool> = const { Cell::new(false) };
    static BATTERY_CHARGING: Cell<bool> = const { Cell::new(false) };
    static BATTERY_LEVEL: Cell<u8> = const { Cell::new(255) };
    static TEST_FLAGS: Cell<u8> = const { Cell::new(0) };
    static AMBIENT: Cell<u8> = const { Cell::new(0) };
    static SIGNAL_EPOCH: Cell<[Option<std::time::Instant>;4]> = const { Cell::new([None;4]) };
    static AMBIENT_LEVEL: Cell<[f32;4]> = const { Cell::new([0.0;4]) };
    static AMBIENT_ANIM: Cell<Option<(std::time::Instant,[f32;4])>> = const { Cell::new(None) };
    static RADIUS: Cell<i32> = const { Cell::new(CORNER_RADIUS) };
    static ENABLED: Cell<bool> = const { Cell::new(true) };
    static TRAY: Cell<bool> = const { Cell::new(false) };
    static SETTINGS: Cell<HWND> = const { Cell::new(ptr::null_mut()) };

    static SLIDER_RADIUS: Cell<f32> = const { Cell::new(CORNER_RADIUS as f32) };
    static SLIDER_ANIMATION: Cell<Option<(std::time::Instant,f32,f32)>> = const { Cell::new(None) };
    static DISPLAY_RADIUS: Cell<f32> = const { Cell::new(0.0) };
    static ANIMATION: Cell<Option<(std::time::Instant, f32, f32)>> = const { Cell::new(None) };
    static CORNER_BURST: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    static DRAG: Cell<bool> = const { Cell::new(false) };
}
#[derive(Clone, Copy)]
struct DisplayProfile {
    radius: i32,
    enabled: bool,
    ambient: bool,
}

impl DisplayProfile {
    fn current() -> Self {
        Self {
            radius: RADIUS.with(Cell::get),
            enabled: ENABLED.with(Cell::get),
            ambient: AMBIENT_ENABLED.with(Cell::get),
        }
    }

    fn radius(self) -> f32 {
        if self.enabled {
            self.radius as f32
        } else {
            0.0
        }
    }

    fn apply(self) {
        RADIUS.with(|radius| radius.set(self.radius));
        ENABLED.with(|enabled| enabled.set(self.enabled));
        AMBIENT_ENABLED.with(|ambient| ambient.set(self.ambient));
    }
}

thread_local! {
    static MIRROR_PROFILE: Cell<DisplayProfile> = const { Cell::new(DisplayProfile {
        radius: CORNER_RADIUS, enabled: true, ambient: true,
    }) };
    static PER_DISPLAY: Cell<bool> = const { Cell::new(false) };
    static PROFILES: RefCell<BTreeMap<String, DisplayProfile>> = const { RefCell::new(BTreeMap::new()) };
    static EDIT_DISPLAY: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn save_active_profile() {
    let current = DisplayProfile::current();
    if PER_DISPLAY.with(Cell::get) {
        EDIT_DISPLAY.with(|selected| {
            if let Some(id) = selected.borrow().as_ref() {
                PROFILES.with(|profiles| profiles.borrow_mut().insert(id.clone(), current));
            }
        });
    } else {
        MIRROR_PROFILE.with(|mirror| mirror.set(current));
    }
}

fn stored_profile(id: &str) -> DisplayProfile {
    PROFILES
        .with(|profiles| profiles.borrow().get(id).copied())
        .unwrap_or_else(|| MIRROR_PROFILE.with(Cell::get))
}

fn config_path() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Arco")
            .join("settings.txt"),
    )
}
fn load_settings() {
    if let Some(path) = config_path() {
        let legacy = path
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("RoundScreen").join("settings.txt"));
        let text = std::fs::read_to_string(&path).or_else(|err| {
            if err.kind() != std::io::ErrorKind::NotFound {
                return Err(err);
            }
            let old = legacy.ok_or(err)?;
            let text = std::fs::read_to_string(old)?;
            if let Err(e) = std::fs::create_dir_all(path.parent().unwrap())
                .and_then(|_| std::fs::write(&path, &text))
            {
                eprintln!("Settings migration: {e}");
            }
            Ok(text)
        });
        if let Ok(text) = text {
            let mut lines = text.lines();
            if let Some(r) = lines.next().and_then(|v| v.parse::<i32>().ok()) {
                RADIUS.with(|v| v.set(r.clamp(0, 35)));
            }
            if let Some(v) = lines.next() {
                ENABLED.with(|e| e.set(v != "false"));
            }
            if let Some(v) = lines.next() {
                AMBIENT_ENABLED.with(|e| e.set(v != "false"));
            }
            MIRROR_PROFILE.with(|profile| profile.set(DisplayProfile::current()));
            PER_DISPLAY.with(|mode| mode.set(lines.next() == Some("per-display")));
            PROFILES.with(|profiles| {
                let mut profiles = profiles.borrow_mut();
                for line in lines {
                    let mut fields = line.split('\t');
                    if let (Some(id), Some(radius), Some(enabled), Some(ambient)) =
                        (fields.next(), fields.next(), fields.next(), fields.next())
                    {
                        if let Ok(radius) = radius.parse::<i32>() {
                            profiles.insert(
                                id.to_owned(),
                                DisplayProfile {
                                    radius: radius.clamp(0, 35),
                                    enabled: enabled == "true",
                                    ambient: ambient == "true",
                                },
                            );
                        }
                    }
                }
            });
        }
    }
}
fn save_settings() {
    save_active_profile();
    if let Some(path) = config_path() {
        let mirror = MIRROR_PROFILE.with(Cell::get);
        let mode = if PER_DISPLAY.with(Cell::get) {
            "per-display"
        } else {
            "mirror"
        };
        let mut contents = format!(
            "{}\n{}\n{}\n{}\n",
            mirror.radius, mirror.enabled, mirror.ambient, mode
        );
        PROFILES.with(|profiles| {
            use std::fmt::Write;
            for (id, profile) in profiles.borrow().iter() {
                let _ = writeln!(
                    contents,
                    "{id}\t{}\t{}\t{}",
                    profile.radius, profile.enabled, profile.ambient
                );
            }
        });
        let result = std::fs::create_dir_all(path.parent().unwrap())
            .and_then(|_| std::fs::write(path, contents));
        if let Err(e) = result {
            eprintln!("Settings: {e}");
        }
    }
}
fn startup_command(enable: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("reg.exe");
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    if enable {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        cmd.args([
            "add",
            key,
            "/v",
            "Arco",
            "/t",
            "REG_SZ",
            "/d",
            &format!("\"{}\" --hidden", exe.display()),
            "/f",
        ]);
    } else {
        cmd.args(["delete", key, "/v", "Arco", "/f"]);
    }
    let output = cmd
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}
// Win32 MAKEINTRESOURCEW(1): an integer resource identifier, never dereferenced.
#[allow(clippy::manual_dangling_ptr)]
unsafe fn app_icon() -> HICON {
    let icon = LoadIconW(GetModuleHandleW(ptr::null()), 1usize as *const u16);
    if icon.is_null() {
        LoadIconW(ptr::null_mut(), IDI_APPLICATION)
    } else {
        icon
    }
}
unsafe fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = mem::zeroed();
    data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = TRAY_MSG;
    data.hIcon = app_icon();
    let tip = wide("Arco");
    data.szTip[..tip.len()].copy_from_slice(&tip);
    data
}
unsafe fn show_settings(hwnd: HWND) {
    ShowWindow(hwnd, SW_RESTORE);
    SetForegroundWindow(hwnd);
}
fn target_radius() -> f32 {
    if ENABLED.with(Cell::get) {
        RADIUS.with(Cell::get) as f32
    } else {
        0.0
    }
}
fn is_active_display(monitor: &MonitorRect) -> bool {
    !PER_DISPLAY.with(Cell::get)
        || EDIT_DISPLAY.with(|id| id.borrow().as_deref() == Some(monitor.id.as_str()))
}

fn render_profile(monitor: &MonitorRect) -> (f32, bool) {
    if is_active_display(monitor) {
        (
            DISPLAY_RADIUS.with(Cell::get),
            DisplayProfile::current().ambient,
        )
    } else {
        let profile = stored_profile(&monitor.id);
        (profile.radius(), profile.ambient)
    }
}

unsafe fn repaint_displays(active_only: bool, ambient_only: bool) {
    OVERLAYS.with(|overlays| {
        for (window, monitor) in overlays.borrow().iter() {
            if active_only && !is_active_display(monitor) {
                continue;
            }
            let (radius, ambient) = render_profile(monitor);
            if ambient_only && !(ambient && radius >= AMBIENT_MIN_RADIUS) {
                continue;
            }
            match paint_overlay(*window, monitor, radius, ambient) {
                Ok(()) if !ambient_only => {
                    let visible = IsWindowVisible(*window) != 0;
                    if radius > 0.0 && !visible {
                        ShowWindow(*window, SW_SHOWNOACTIVATE);
                        raise_overlay(*window);
                    } else if radius <= 0.0 && visible {
                        ShowWindow(*window, SW_HIDE);
                    }
                }
                Ok(()) => {}
                Err(error) => eprintln!("{error}"),
            }
        }
    });
}

unsafe fn render_radius(radius: f32) {
    DISPLAY_RADIUS.with(|value| value.set(radius));
    repaint_displays(true, false);
    refresh_ui();
}
unsafe fn finish_animation(hwnd: HWND, radius: f32) {
    KillTimer(hwnd, ANIMATION_TIMER);
    CORNER_BURST.with(|burst| burst.set(None));
    SLIDER_RADIUS.with(|v| v.set(RADIUS.with(Cell::get) as f32));
    SLIDER_ANIMATION.with(|v| v.set(None));
    ANIMATION.with(|a| a.set(None));
    render_radius(radius);
    refresh_ui();
}
unsafe fn animate_to_target() {
    stop_glide(SETTINGS.with(Cell::get));
    let from = SLIDER_RADIUS.with(Cell::get);
    let to = RADIUS.with(Cell::get) as f32;
    SLIDER_ANIMATION.with(|v| v.set(Some((std::time::Instant::now(), from, to))));
    let hwnd = SETTINGS.with(Cell::get);
    let from = DISPLAY_RADIUS.with(Cell::get);
    let to = target_radius();
    if (from == to && SLIDER_RADIUS.with(Cell::get) == RADIUS.with(Cell::get) as f32)
        || SetTimer(hwnd, ANIMATION_TIMER, ANIMATION_FRAME_MS, None) == 0
    {
        finish_animation(hwnd, to);
    } else {
        ANIMATION.with(|a| a.set(Some((std::time::Instant::now(), from, to))));
        refresh_ui();
    }
}
fn corner_sweep_progress() -> Option<f32> {
    let start = CORNER_BURST.with(Cell::get)?;
    let progress = start.elapsed().as_secs_f32() / SPLIT_SWEEP_SECONDS;
    (progress < 1.0).then_some(progress)
}

unsafe fn animation_tick(hwnd: HWND) {
    if let Some((start, from, to)) = SLIDER_ANIMATION.with(Cell::get) {
        let progress = (start.elapsed().as_secs_f32() / RADIUS_TRANSITION_SECONDS).min(1.0);
        SLIDER_RADIUS
            .with(|radius| radius.set(from + (to - from) * (1.0 - (1.0 - progress).powi(3))));
        if progress >= 1.0 {
            SLIDER_ANIMATION.with(|animation| animation.set(None));
        }
    }
    if let Some((start, from, to)) = ANIMATION.with(Cell::get) {
        let progress = (start.elapsed().as_secs_f32() / RADIUS_TRANSITION_SECONDS).min(1.0);
        if progress >= 1.0 && corner_sweep_progress().is_none() {
            finish_animation(hwnd, to);
        } else {
            render_radius(from + (to - from) * (1.0 - (1.0 - progress).powi(3)));
        }
    }
}

#[repr(C)]
struct ArcoPowerStatus {
    ac: u8,
    flags: u8,
    percent: u8,
    saver: u8,
    life: u32,
    full: u32,
}
#[link(name = "kernel32")]
extern "system" {
    fn GetSystemPowerStatus(status: *mut ArcoPowerStatus) -> i32;
}
const POWER_TIMER: usize = 45;
const CAMERA_TIMER: usize = 46;
const NETWORK_TIMER: usize = 47;
#[repr(C)]
struct NetworkGuid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const NetworkGuid,
        outer: *mut c_void,
        context: u32,
        iid: *const NetworkGuid,
        out: *mut *mut c_void,
    ) -> i32;
}
#[link(name = "wininet")]
extern "system" {
    fn InternetGetConnectedState(flags: *mut u32, reserved: u32) -> i32;
}
unsafe fn internet_connected() -> Option<bool> {
    // Local network connectivity is sufficient for the connection cue.
    // Do not wait for Windows internet reachability validation.
    network_list_connected().or_else(|| {
        let mut link_flags = 0u32;
        Some(InternetGetConnectedState(&mut link_flags, 0) != 0)
    })
}
unsafe fn network_list_connected() -> Option<bool> {
    let init = CoInitializeEx(ptr::null_mut(), 2);
    if init < 0 && init != 0x80010106u32 as i32 {
        return None;
    }
    let clsid = NetworkGuid {
        a: 0xdcb00c01,
        b: 0x570f,
        c: 0x4a9b,
        d: [0x8d, 0x69, 0x19, 0x9f, 0xdb, 0xa5, 0x72, 0x3b],
    };
    let iid = NetworkGuid {
        a: 0xdcb00000,
        b: 0x570f,
        c: 0x4a9b,
        d: [0x8d, 0x69, 0x19, 0x9f, 0xdb, 0xa5, 0x72, 0x3b],
    };
    let mut obj: *mut c_void = ptr::null_mut();
    let result =
        if CoCreateInstance(&clsid, ptr::null_mut(), 23, &iid, &mut obj) >= 0 && !obj.is_null() {
            let vt = *(obj as *mut *const *const c_void);
            // INetworkListManager derives from IDispatch (seven base slots).
            let get: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
                mem::transmute(*vt.add(13));
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = mem::transmute(*vt.add(2));
            let mut flags = 0u32;
            let hr = get(obj, &mut flags);
            release(obj);
            if hr >= 0 {
                Some(flags & 0x770 != 0)
            } else {
                None
            }
        } else {
            None
        };
    if init >= 0 {
        CoUninitialize();
    }
    result
}
unsafe fn poll_network(hwnd: HWND) {
    if let Some(online) = internet_connected() {
        let previous = NETWORK_STATE.with(|v| v.replace(Some(online)));
        if previous == Some(false) && online {
            NETWORK_RECOVERY.with(|v| v.set(Some(std::time::Instant::now())));
            SIGNAL_EPOCH.with(|v| {
                let mut e = v.get();
                e[3] = Some(std::time::Instant::now());
                v.set(e);
            });
        } else if !online {
            NETWORK_RECOVERY.with(|v| v.set(None));
        }
    }
    NETWORK_RECOVERY.with(|v| {
        if v.get()
            .map(|t| t.elapsed().as_secs_f32() >= 2.8)
            .unwrap_or(false)
        {
            v.set(None);
        }
    });
    update_signals(hwnd);
}
// Core Audio COM interfaces, using their documented vtable order.
struct AudioCom(*mut c_void);
impl Drop for AudioCom {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                mem::transmute(self.slot(2));
            release(self.0);
        }
    }
}
impl AudioCom {
    unsafe fn slot(&self, index: usize) -> *const c_void {
        *(*(self.0 as *mut *const *const c_void)).add(index)
    }
    unsafe fn from_result(hr: i32, p: *mut c_void) -> Option<Self> {
        if hr >= 0 && !p.is_null() {
            Some(Self(p))
        } else {
            None
        }
    }
}
unsafe fn capture_sessions() -> Option<bool> {
    let clsid = NetworkGuid {
        a: 0xbcde0395,
        b: 0xe52f,
        c: 0x467c,
        d: [0x8e, 0x3d, 0xc4, 0x57, 0x92, 0x91, 0x69, 0x2e],
    };
    let iid = NetworkGuid {
        a: 0xa95664d2,
        b: 0x9614,
        c: 0x4f35,
        d: [0xa7, 0x46, 0xde, 0x8d, 0xb6, 0x36, 0x17, 0xe6],
    };
    let manager_iid = NetworkGuid {
        a: 0x77aa99a0,
        b: 0x1bd6,
        c: 0x484f,
        d: [0x8b, 0xc7, 0x2c, 0x65, 0x4c, 0x9a, 0x9b, 0x6f],
    };
    let mut p = ptr::null_mut();
    let enumerator = AudioCom::from_result(
        CoCreateInstance(&clsid, ptr::null_mut(), 23, &iid, &mut p),
        p,
    )?;
    let enumerate: unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32 =
        mem::transmute(enumerator.slot(3));
    p = ptr::null_mut();
    let devices = AudioCom::from_result(enumerate(enumerator.0, 1, 1, &mut p), p)?;
    let count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        mem::transmute(devices.slot(3));
    let item: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        mem::transmute(devices.slot(4));
    let mut n = 0;
    if count(devices.0, &mut n) < 0 {
        return None;
    }
    let mut complete = true;
    for i in 0..n {
        p = ptr::null_mut();
        let Some(device) = AudioCom::from_result(item(devices.0, i, &mut p), p) else {
            complete = false;
            continue;
        };
        let activate: unsafe extern "system" fn(
            *mut c_void,
            *const NetworkGuid,
            u32,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32 = mem::transmute(device.slot(3));
        p = ptr::null_mut();
        let Some(manager) = AudioCom::from_result(
            activate(device.0, &manager_iid, 23, ptr::null_mut(), &mut p),
            p,
        ) else {
            complete = false;
            continue;
        };
        let sessions: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            mem::transmute(manager.slot(5));
        p = ptr::null_mut();
        let Some(list) = AudioCom::from_result(sessions(manager.0, &mut p), p) else {
            complete = false;
            continue;
        };
        let count: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
            mem::transmute(list.slot(3));
        let item: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> i32 =
            mem::transmute(list.slot(4));
        let mut total = 0;
        if count(list.0, &mut total) < 0 {
            complete = false;
            continue;
        }
        for j in 0..total {
            p = ptr::null_mut();
            let Some(session) = AudioCom::from_result(item(list.0, j, &mut p), p) else {
                complete = false;
                continue;
            };
            let state: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                mem::transmute(session.slot(3));
            let mut value = 0;
            let hr = state(session.0, &mut value);
            if hr >= 0 && value == 1 {
                return Some(true);
            }
            if hr < 0 {
                complete = false;
            }
        }
    }
    if complete {
        Some(false)
    } else {
        None
    }
}
unsafe fn native_microphone_active() -> Option<bool> {
    let init = CoInitializeEx(ptr::null_mut(), 2);
    if init < 0 && init != 0x80010106u32 as i32 {
        return None;
    }
    let result = capture_sessions();
    if init >= 0 {
        CoUninitialize();
    }
    result
}
// Media Foundation activity monitor: no capture source is opened.
#[link(name = "mfplat")]
extern "system" {
    fn MFStartup(version: u32, flags: u32) -> i32;
    fn MFShutdown() -> i32;
}
#[link(name = "mfsensorgroup")]
extern "system" {
    fn MFCreateSensorActivityMonitor(callback: *mut c_void, monitor: *mut *mut c_void) -> i32;
}
static CAMERA_STREAMING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[repr(C)]
struct CameraCallback {
    vt: *const CameraCallbackVtable,
    refs: std::sync::atomic::AtomicU32,
}
#[repr(C)]
struct CameraCallbackVtable {
    query:
        unsafe extern "system" fn(*mut CameraCallback, *const NetworkGuid, *mut *mut c_void) -> i32,
    add: unsafe extern "system" fn(*mut CameraCallback) -> u32,
    release: unsafe extern "system" fn(*mut CameraCallback) -> u32,
    report: unsafe extern "system" fn(*mut CameraCallback, *mut c_void) -> i32,
}
unsafe extern "system" fn camera_query(
    this: *mut CameraCallback,
    iid: *const NetworkGuid,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() || iid.is_null() {
        return 0x80004003u32 as i32;
    }
    *out = ptr::null_mut();
    let g = &*iid;
    let unknown = g.a == 0 && g.b == 0 && g.c == 0 && g.d == [0xc0, 0, 0, 0, 0, 0, 0, 0x46];
    let callback = g.a == 0xde5072ee
        && g.b == 0xdbe3
        && g.c == 0x46dc
        && g.d == [0x8a, 0x87, 0xb6, 0xf6, 0x31, 0x19, 0x47, 0x51];
    if unknown || callback {
        *out = this.cast();
        camera_add(this);
        0
    } else {
        0x80004002u32 as i32
    }
}
unsafe extern "system" fn camera_add(this: *mut CameraCallback) -> u32 {
    (*this)
        .refs
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        + 1
}
unsafe extern "system" fn camera_release(this: *mut CameraCallback) -> u32 {
    let n = (*this)
        .refs
        .fetch_sub(1, std::sync::atomic::Ordering::AcqRel)
        - 1;
    if n == 0 {
        drop(Box::from_raw(this));
    }
    n
}
unsafe extern "system" fn camera_report(_this: *mut CameraCallback, report: *mut c_void) -> i32 {
    if report.is_null() {
        return 0;
    }
    let report = mem::ManuallyDrop::new(AudioCom(report));
    let count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        mem::transmute(report.slot(3));
    let item: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        mem::transmute(report.slot(4));
    let mut n = 0;
    if count(report.0, &mut n) < 0 {
        return 0;
    }
    let mut complete = true;
    for i in 0..n {
        let mut p = ptr::null_mut();
        let Some(sensor) = AudioCom::from_result(item(report.0, i, &mut p), p) else {
            complete = false;
            continue;
        };
        let count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
            mem::transmute(sensor.slot(5));
        let item: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            mem::transmute(sensor.slot(6));
        let mut total = 0;
        if count(sensor.0, &mut total) < 0 {
            complete = false;
            continue;
        }
        for j in 0..total {
            p = ptr::null_mut();
            let Some(process) = AudioCom::from_result(item(sensor.0, j, &mut p), p) else {
                complete = false;
                continue;
            };
            let state: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                mem::transmute(process.slot(4));
            let mut active = 0;
            if state(process.0, &mut active) < 0 {
                complete = false;
                continue;
            }
            if active != 0 {
                CAMERA_STREAMING.store(true, std::sync::atomic::Ordering::Release);
                return 0;
            }
        }
    }
    if complete {
        CAMERA_STREAMING.store(false, std::sync::atomic::Ordering::Release);
    }
    0
}
static CAMERA_VTABLE: CameraCallbackVtable = CameraCallbackVtable {
    query: camera_query,
    add: camera_add,
    release: camera_release,
    report: camera_report,
};
thread_local! {static CAMERA_MONITOR:RefCell<Option<(AudioCom,bool)>>=const { RefCell::new(None) };}
unsafe fn start_camera_monitor() {
    let init = CoInitializeEx(ptr::null_mut(), 0);
    if init < 0 && init != 0x80010106u32 as i32 {
        return;
    }
    if MFStartup(0x00020070, 1) < 0 {
        if init >= 0 {
            CoUninitialize();
        }
        return;
    }
    let cb = Box::into_raw(Box::new(CameraCallback {
        vt: &CAMERA_VTABLE,
        refs: std::sync::atomic::AtomicU32::new(1),
    }));
    let mut p = ptr::null_mut();
    let hr = MFCreateSensorActivityMonitor(cb.cast(), &mut p);
    camera_release(cb);
    if let Some(monitor) = AudioCom::from_result(hr, p) {
        let start: unsafe extern "system" fn(*mut c_void) -> i32 = mem::transmute(monitor.slot(3));
        if start(monitor.0) >= 0 {
            CAMERA_MONITOR.with(|v| *v.borrow_mut() = Some((monitor, init >= 0)));
            return;
        }
    }
    MFShutdown();
    if init >= 0 {
        CoUninitialize();
    }
}
unsafe fn stop_camera_monitor() {
    if let Some((monitor, uninit)) = CAMERA_MONITOR.with(|v| v.borrow_mut().take()) {
        let stop: unsafe extern "system" fn(*mut c_void) -> i32 = mem::transmute(monitor.slot(4));
        stop(monitor.0);
        drop(monitor);
        MFShutdown();
        if uninit {
            CoUninitialize();
        }
    }
}
unsafe fn poll_camera(hwnd: HWND) {
    CAMERA_ACTIVE.with(|v| v.set(CAMERA_STREAMING.load(std::sync::atomic::Ordering::Acquire)));
    if let Some(active) = native_microphone_active() {
        MIC_ACTIVE.with(|v| v.set(active));
    }
    update_signals(hwnd);
}
unsafe fn update_signals(hwnd: HWND) {
    let next = TEST_FLAGS.with(Cell::get)
        | (if AC_POWER.with(Cell::get) || BATTERY_LEVEL.with(Cell::get) <= 20 {
            4
        } else {
            0
        })
        | (if CAMERA_ACTIVE.with(Cell::get) { 2 } else { 0 })
        | (if MIC_ACTIVE.with(Cell::get) { 1 } else { 0 })
        | (if NETWORK_STATE.with(Cell::get) == Some(false)
            || NETWORK_RECOVERY.with(Cell::get).is_some()
        {
            8
        } else {
            0
        });
    let old = AMBIENT.with(|v| v.replace(next));
    if old == next {
        return;
    }
    SIGNAL_EPOCH.with(|v| {
        let mut e = v.get();
        for (i, epoch) in e.iter_mut().enumerate() {
            if next & !old & (1u8 << i) != 0 {
                *epoch = Some(std::time::Instant::now());
            }
        }
        v.set(e);
    });
    AMBIENT_ANIM.with(|v| {
        v.set(Some((
            std::time::Instant::now(),
            AMBIENT_LEVEL.with(Cell::get),
        )))
    });
    if SetTimer(hwnd, AMBIENT_TIMER, 16, None) == 0 {
        AMBIENT_ANIM.with(|v| {
            v.set(Some((
                std::time::Instant::now() - std::time::Duration::from_millis(220),
                AMBIENT_LEVEL.with(Cell::get),
            )))
        });
        ambient_tick(hwnd);
    }
}
unsafe fn poll_battery(hwnd: HWND) {
    let mut p: ArcoPowerStatus = mem::zeroed();
    let ok = GetSystemPowerStatus(&mut p) != 0;
    let valid = ok && p.flags != 255 && p.flags & 128 == 0 && p.percent <= 100;
    let ac = ok && p.ac == 1;
    let charging = ac && valid && p.flags & 8 != 0 && p.percent < 100;
    let level = if valid && p.ac <= 1 { p.percent } else { 255 };
    let changed = AC_POWER.with(|v| v.replace(ac)) != ac;
    let changed_charging = BATTERY_CHARGING.with(|v| v.replace(charging)) != charging;
    let changed_level = BATTERY_LEVEL.with(|v| v.replace(level)) != level;
    update_signals(hwnd);
    if ac && (changed || changed_charging || (changed_level && level == 100)) {
        SIGNAL_EPOCH.with(|v| {
            let mut epochs = v.get();
            epochs[2] = Some(std::time::Instant::now());
            v.set(epochs);
        });
    }
    if changed || changed_charging || changed_level {
        ambient_tick(hwnd);
    }
}
fn power_dot_gain(t: f32, fully_charged: bool) -> f32 {
    let phase = t % if fully_charged { 30.0 } else { 10.0 };
    if phase >= 2.0 {
        0.0
    } else {
        (phase * std::f32::consts::PI / 2.0).sin().powi(2)
    }
}
fn signal_levels() -> [f32; 4] {
    let base = AMBIENT_LEVEL.with(Cell::get);
    let epochs = SIGNAL_EPOCH.with(Cell::get);
    std::array::from_fn(|i| {
        let t = epochs[i].map(|v| v.elapsed().as_secs_f32()).unwrap_or(0.0);
        let gain = match i {
            0 => 0.725 + 0.275 * (t * std::f32::consts::TAU / 3.0).cos(),
            2 => {
                if AC_POWER.with(Cell::get) && TEST_FLAGS.with(Cell::get) & 4 == 0 {
                    power_dot_gain(t, BATTERY_LEVEL.with(Cell::get) == 100)
                } else {
                    let level = BATTERY_LEVEL.with(Cell::get);
                    if level <= 5 {
                        0.55 + 0.45 * (t * std::f32::consts::TAU / 0.6).cos()
                    } else if level > 10 && level <= 20 {
                        0.725 + 0.275 * (t * std::f32::consts::TAU / 3.0).cos()
                    } else {
                        let p = t % 3.0;
                        if (0.35..0.50).contains(&p) || (0.70..0.85).contains(&p) {
                            0.15
                        } else {
                            1.0
                        }
                    }
                }
            }
            3 if NETWORK_STATE.with(Cell::get) == Some(false) => {
                0.725 + 0.275 * (t * std::f32::consts::TAU / 3.0).cos()
            }
            3 if NETWORK_RECOVERY.with(Cell::get).is_some() => 1.0,
            3 if t < 1.2 => 0.65 + 0.35 * (t * std::f32::consts::TAU / 0.6).cos(),
            _ => 1.0,
        };
        base[i] * gain
    })
}
unsafe fn ambient_tick(hwnd: HWND) {
    let flags = AMBIENT.with(Cell::get);
    if let Some((start, from)) = AMBIENT_ANIM.with(Cell::get) {
        let t = (start.elapsed().as_secs_f32() / 0.220).min(1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        AMBIENT_LEVEL.with(|v| {
            v.set(std::array::from_fn(|i| {
                let target = if flags & (1u8 << i) != 0 { 1.0 } else { 0.0 };
                from[i] + (target - from[i]) * eased
            }))
        });
        if t >= 1.0 {
            AMBIENT_ANIM.with(|v| v.set(None));
        }
    }
    repaint_displays(false, true);
    let event_pulsing = flags & 8 != 0
        && (NETWORK_STATE.with(Cell::get) == Some(false)
            || NETWORK_RECOVERY.with(Cell::get).is_some()
            || SIGNAL_EPOCH.with(Cell::get)[3]
                .map(|v| v.elapsed().as_secs_f32() < 1.2)
                .unwrap_or(false));
    if AMBIENT_ANIM.with(Cell::get).is_none() {
        if flags & 1 == 0 && flags & 4 == 0 && !event_pulsing {
            KillTimer(hwnd, AMBIENT_TIMER);
        } else {
            SetTimer(hwnd, AMBIENT_TIMER, 50, None);
        }
    }
}
unsafe fn toggle_overlay() {
    let enabled = !ENABLED.with(Cell::get);
    ENABLED.with(|value| value.set(enabled));
    CORNER_BURST.with(|burst| burst.set(enabled.then(std::time::Instant::now)));
    if !enabled {
        AMBIENT_ENABLED.with(|v| v.set(false));
    } else {
        RADIUS.with(|v| v.set(CORNER_RADIUS));
        AMBIENT_ENABLED.with(|v| v.set(true));
    }
    animate_to_target();
    save_settings();
}
unsafe fn restore_default() {
    ENABLED.with(|v| v.set(true));
    AMBIENT_ENABLED.with(|v| v.set(true));
    RADIUS.with(|v| v.set(CORNER_RADIUS));
    animate_to_target();
    save_settings();
}

unsafe fn tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    AppendMenuW(menu, MF_STRING, 201, wide("Settings").as_ptr());
    AppendMenuW(
        menu,
        MF_STRING,
        202,
        wide(if ENABLED.with(Cell::get) {
            "Disable corners"
        } else {
            "Enable corners"
        })
        .as_ptr(),
    );
    AppendMenuW(menu, MF_STRING, 203, wide("Start with Windows").as_ptr());
    AppendMenuW(
        menu,
        MF_STRING,
        204,
        wide("Disable Windows startup").as_ptr(),
    );
    for (i, name) in [
        "Test microphone (amber)",
        "Test camera (green)",
        "Test battery (red)",
        "Test event (blue)",
    ]
    .iter()
    .enumerate()
    {
        let checked = TEST_FLAGS.with(Cell::get) & (1u8 << i) != 0;
        AppendMenuW(
            menu,
            MF_STRING | if checked { MF_CHECKED } else { 0 },
            210 + i,
            wide(name).as_ptr(),
        );
    }
    AppendMenuW(menu, MF_STRING, 214, wide("Clear ambient tests").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    AppendMenuW(menu, MF_STRING, 102, wide("Exit Arco").as_ptr());
    let mut point: POINT = mem::zeroed();
    GetCursorPos(&mut point);
    SetForegroundWindow(hwnd);
    let choice = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        0,
        hwnd,
        ptr::null(),
    );
    DestroyMenu(menu);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    if choice != 0 {
        PostMessageW(hwnd, WM_COMMAND, choice as WPARAM, 0);
    }
}

thread_local! {
    static OVERLAYS: RefCell<Vec<(HWND, MonitorRect)>> = const { RefCell::new(Vec::new()) };
}
const SUPERSAMPLE: i32 = 4;
const CLASS_NAME: &str = "ArcoOverlayWindow";

#[derive(Clone, PartialEq, Eq)]
struct MonitorRect {
    id: String,
    label: String,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _dc: HDC,
    rect: *mut RECT,
    data: LPARAM,
) -> i32 {
    if rect.is_null() || data == 0 {
        return 1;
    }
    let monitors = &mut *(data as *mut Vec<MonitorRect>);
    let r = *rect;
    let mut info: MONITORINFOEXW = mem::zeroed();
    info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(monitor, &mut info.monitorInfo) == 0 {
        return 1;
    }
    let label = String::from_utf16_lossy(&info.szDevice)
        .trim_end_matches('\0')
        .to_owned();
    let mut device: DISPLAY_DEVICEW = mem::zeroed();
    device.cb = mem::size_of::<DISPLAY_DEVICEW>() as u32;
    let id = if EnumDisplayDevicesW(
        info.szDevice.as_ptr(),
        0,
        &mut device,
        EDD_GET_DEVICE_INTERFACE_NAME,
    ) != 0
    {
        let path = String::from_utf16_lossy(&device.DeviceID);
        let path = path.trim_end_matches('\0');
        if path.is_empty() {
            label.clone()
        } else {
            path.to_owned()
        }
    } else {
        label.clone()
    };
    let display_number = label.trim_start_matches(r"\\.\DISPLAY");
    monitors.push(MonitorRect {
        id,
        label: format!("Display {display_number}"),
        left: r.left,
        top: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    });
    1
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn is_inside_rounded_rect(x: f32, y: f32, width: i32, height: i32, radius: f32) -> bool {
    let w = width as f32;
    let h = height as f32;
    let r = radius.min(w / 2.0).min(h / 2.0);

    let cx = if x < r {
        r
    } else if x > w - r {
        w - r
    } else {
        x
    };
    let cy = if y < r {
        r
    } else if y > h - r {
        h - r
    } else {
        y
    };

    let dx = x - cx;
    let dy = y - cy;

    // Pixels along the straight edges are inside; only the four corner
    // quadrants need the circle test.
    (x >= r || y >= r || dx * dx + dy * dy <= r * r)
        && (x <= w - r || y >= r || dx * dx + dy * dy <= r * r)
        && (x >= r || y <= h - r || dx * dx + dy * dy <= r * r)
        && (x <= w - r || y <= h - r || dx * dx + dy * dy <= r * r)
}

fn make_corner_mask(pixels: &mut [u8], width: i32, height: i32, radius: f32) {
    pixels.fill(0);
    let samples = SUPERSAMPLE * SUPERSAMPLE;

    let r = radius.ceil() as i32;
    let r = r.min(width / 2).min(height / 2);
    for y in 0..r {
        for x in 0..r {
            let mut outside = 0;
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let px = x as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32;
                    if !is_inside_rounded_rect(px, py, width, height, radius) {
                        outside += 1;
                    }
                }
            }

            let alpha = ((outside * 255 + samples / 2) / samples) as u8;
            // All four quadrants are symmetric; sample once and mirror alpha.
            for yy in [y, height - 1 - y] {
                for xx in [x, width - 1 - x] {
                    let index = (yy as usize * width as usize + xx as usize) * 4;
                    pixels[index + 3] = alpha;
                }
            }
        }
    }
}

// Two feathered highlights separate at the apex and follow the adjoining edges.
fn paint_split_sweep(pixels: &mut [u8], width: i32, height: i32, radius: f32, progress: f32) {
    let radius = radius.min(width as f32 / 2.0).min(height as f32 / 2.0);
    let travel = 1.0 - (1.0 - progress).powi(2);
    let fade = smooth_glow(progress / 0.09) * (1.0 - smooth_glow((progress - 0.24) / 0.76));
    let arc_half_length = radius * std::f32::consts::FRAC_PI_4;
    let extent = (radius + 206.0).ceil() as i32;
    let edge_band = (radius + 12.0).ceil() as i32;
    let front = travel * (arc_half_length + 148.0);
    let x_end = extent.min(width / 2);
    let y_end = extent.min(height / 2);

    for y in 0..y_end {
        let row_end = if y >= edge_band {
            edge_band.min(x_end)
        } else {
            x_end
        };
        for x in 0..row_end {
            let u = x as f32 + 0.5;
            let v = y as f32 + 0.5;
            let dx = radius - u;
            let dy = radius - v;
            let (depth, along) = if dx > 0.0 && dy > 0.0 {
                (
                    radius - dx.hypot(dy),
                    (dy.atan2(dx) - std::f32::consts::FRAC_PI_4).abs() * radius,
                )
            } else {
                (u.min(v), arc_half_length + (u.max(v) - radius).max(0.0))
            };
            if !(0.0..12.0).contains(&depth) {
                continue;
            }
            let delta = along - front;
            let wave_width = if delta < 0.0 { 35.65 } else { 16.56 };
            let wave = (-(delta / wave_width).powi(2)).exp();
            let (color, alpha) = connectivity_glow(depth - 0.65, wave, fade);
            if alpha == 0 {
                continue;
            }

            let color = color.map(|value| (value + 255 * 3) / 4);
            for (px, py) in [
                (x, y),
                (width - 1 - x, y),
                (x, height - 1 - y),
                (width - 1 - x, height - 1 - y),
            ] {
                let index = (py as usize * width as usize + px as usize) * 4;
                let pixel = &mut pixels[index..index + 4];
                let contribution = alpha * (255 - u32::from(pixel[3])) / 255;
                for (channel, value) in pixel.iter_mut().zip(color) {
                    *channel += (value * contribution / 255) as u8;
                }
                pixel[3] += contribution as u8;
            }
        }
    }
}

unsafe fn create_overlay(class_name: *const u16, monitor: MonitorRect) -> Result<(), String> {
    if monitor.width <= 0 || monitor.height <= 0 {
        return Ok(());
    }

    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class_name,
        wide("Arco").as_ptr(),
        WS_POPUP,
        monitor.left,
        monitor.top,
        monitor.width,
        monitor.height,
        ptr::null_mut(),
        ptr::null_mut(),
        GetModuleHandleW(ptr::null()),
        ptr::null(),
    );

    if hwnd.is_null() {
        return Err(format!(
            "CreateWindowExW failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    let (radius, ambient) = render_profile(&monitor);
    if let Err(e) = paint_overlay(hwnd, &monitor, radius, ambient) {
        DestroyWindow(hwnd);
        return Err(e);
    }
    OVERLAYS.with(|v| v.borrow_mut().push((hwnd, monitor)));
    if radius > 0.0 {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        raise_overlay(hwnd);
    }
    Ok(())
}

fn display_caption() -> String {
    if !PER_DISPLAY.with(Cell::get) {
        return "Displays: Mirror  ▾".to_owned();
    }
    OVERLAYS.with(|overlays| {
        overlays
            .borrow()
            .iter()
            .find(|(_, monitor)| is_active_display(monitor))
            .map(|(_, monitor)| format!("Displays: Per display · {}  ▾", monitor.label))
            .unwrap_or_else(|| "Displays: Per display  ▾".to_owned())
    })
}

unsafe fn select_profile(id: Option<String>) {
    stop_glide(SETTINGS.with(Cell::get));
    let profile = id
        .as_deref()
        .map(stored_profile)
        .unwrap_or_else(|| MIRROR_PROFILE.with(Cell::get));
    EDIT_DISPLAY.with(|selected| *selected.borrow_mut() = id);
    profile.apply();
    KillTimer(SETTINGS.with(Cell::get), ANIMATION_TIMER);
    SLIDER_ANIMATION.with(|animation| animation.set(None));
    ANIMATION.with(|animation| animation.set(None));
    CORNER_BURST.with(|burst| burst.set(None));
    DISPLAY_RADIUS.with(|radius| radius.set(profile.radius()));
    SLIDER_RADIUS.with(|radius| radius.set(profile.radius as f32));
}

unsafe fn refresh_displays() {
    let mut monitors = Vec::<MonitorRect>::new();
    if EnumDisplayMonitors(
        ptr::null_mut(),
        ptr::null(),
        Some(collect_monitor),
        &mut monitors as *mut _ as LPARAM,
    ) == 0
    {
        return;
    }
    monitors.sort_by(|a, b| a.label.cmp(&b.label));

    if PER_DISPLAY.with(Cell::get) && !monitors.iter().any(is_active_display) {
        if EDIT_DISPLAY.with(|selected| selected.borrow().is_some()) {
            save_active_profile();
        }
        select_profile(monitors.first().map(|monitor| monitor.id.clone()));
    }

    let class = wide(CLASS_NAME);
    let mut previous = OVERLAYS.with(|overlays| std::mem::take(&mut *overlays.borrow_mut()));
    for monitor in monitors {
        if let Some(index) = previous.iter().position(|(_, old)| *old == monitor) {
            let overlay = previous.remove(index);
            OVERLAYS.with(|overlays| overlays.borrow_mut().push(overlay));
        } else if let Err(error) = create_overlay(class.as_ptr(), monitor) {
            eprintln!("{error}");
        }
    }
    for (window, _) in previous {
        DestroyWindow(window);
    }
    repaint_displays(false, false);
}

unsafe fn display_menu(hwnd: HWND) {
    let options = OVERLAYS.with(|overlays| {
        overlays
            .borrow()
            .iter()
            .map(|(_, monitor)| monitor.clone())
            .collect::<Vec<_>>()
    });
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let per_display = PER_DISPLAY.with(Cell::get);
    AppendMenuW(
        menu,
        MF_STRING | if !per_display { MF_CHECKED } else { 0 },
        1,
        wide("Mirror all displays").as_ptr(),
    );
    AppendMenuW(
        menu,
        MF_STRING | if per_display { MF_CHECKED } else { 0 },
        2,
        wide("Per display").as_ptr(),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    for (index, monitor) in options.iter().enumerate() {
        let checked = per_display && is_active_display(monitor);
        let label = wide(&format!(
            "{}  ({} × {})",
            monitor.label, monitor.width, monitor.height
        ));
        AppendMenuW(
            menu,
            MF_STRING | if checked { MF_CHECKED } else { 0 },
            3 + index,
            label.as_ptr(),
        );
    }
    let mut position: POINT = mem::zeroed();
    GetCursorPos(&mut position);
    let choice = TrackPopupMenu(
        menu,
        TPM_RETURNCMD,
        position.x,
        position.y,
        0,
        hwnd,
        ptr::null(),
    );
    DestroyMenu(menu);
    if choice == 0 || (choice == 1 && !per_display) || (choice == 2 && per_display) {
        return;
    }

    save_active_profile();
    let selected = match choice {
        1 => None,
        2 => options.first(),
        _ => options.get(choice as usize - 3),
    }
    .map(|monitor| monitor.id.clone());
    PER_DISPLAY.with(|mode| mode.set(choice != 1));
    select_profile(selected);
    repaint_displays(false, false);
    refresh_ui();
    save_settings();
}

unsafe fn paint_overlay(
    hwnd: HWND,
    monitor: &MonitorRect,
    radius: f32,
    ambient: bool,
) -> Result<(), String> {
    let screen_dc = CreateCompatibleDC(ptr::null_mut());
    if screen_dc.is_null() {
        return Err(format!(
            "CreateCompatibleDC failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    let mut bitmap_info: BITMAPINFO = mem::zeroed();
    bitmap_info.bmiHeader = BITMAPINFOHEADER {
        biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: monitor.width,
        biHeight: -monitor.height, // top-down DIB
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: (monitor.width as u32) * (monitor.height as u32) * 4,
        ..mem::zeroed()
    };

    let mut bits: *mut c_void = ptr::null_mut();
    let bitmap: HBITMAP = CreateDIBSection(
        screen_dc,
        &bitmap_info,
        DIB_RGB_COLORS,
        &mut bits,
        ptr::null_mut(),
        0,
    );

    if bitmap.is_null() || bits.is_null() {
        let error = std::io::Error::last_os_error();
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(screen_dc);
        return Err(format!("CreateDIBSection failed: {error}"));
    }

    let old_object: HGDIOBJ = SelectObject(screen_dc, bitmap);
    if old_object.is_null() || old_object as isize == -1 {
        let error = std::io::Error::last_os_error();
        DeleteObject(bitmap);
        DeleteDC(screen_dc);
        return Err(format!("SelectObject failed: {error}"));
    }
    let pixels = std::slice::from_raw_parts_mut(
        bits as *mut u8,
        monitor.width as usize * monitor.height as usize * 4,
    );
    make_corner_mask(pixels, monitor.width, monitor.height, radius);
    if ambient && radius >= AMBIENT_MIN_RADIUS {
        paint_corner_aura(pixels, monitor.width, monitor.height, radius);
        paint_ambient(
            pixels,
            monitor.width,
            monitor.height,
            radius,
            signal_levels(),
        );
    }
    if is_active_display(monitor) {
        if let Some(progress) = corner_sweep_progress() {
            paint_split_sweep(pixels, monitor.width, monitor.height, radius, progress);
        }
    }

    let destination = POINT {
        x: monitor.left,
        y: monitor.top,
    };
    let source = POINT { x: 0, y: 0 };
    let size = SIZE {
        cx: monitor.width,
        cy: monitor.height,
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    let ok = UpdateLayeredWindow(
        hwnd,
        ptr::null_mut(),
        &destination,
        &size,
        screen_dc,
        &source,
        0,
        &blend,
        ULW_ALPHA,
    );

    let update_error = if ok == 0 {
        Some(std::io::Error::last_os_error())
    } else {
        None
    };

    // The layered window retains its composed appearance after the source
    // bitmap/DC are released.
    SelectObject(screen_dc, old_object);
    DeleteObject(bitmap);
    DeleteDC(screen_dc);

    if let Some(error) = update_error {
        return Err(format!("UpdateLayeredWindow failed: {error}"));
    }

    Ok(())
}

// Adaptive indicators: fixed dot, inset arc, then fade to hidden.
fn ambient_center(radius: f32) -> f32 {
    radius * (1.0 - std::f32::consts::FRAC_1_SQRT_2) / 2.0
}
fn guide_target() -> bool {
    ENABLED.with(Cell::get)
        && AMBIENT_ENABLED.with(Cell::get)
        && RADIUS.with(Cell::get) as f32 >= AMBIENT_MIN_RADIUS
}
fn guide_opacity() -> f32 {
    GUIDE_FADE.with(|v| {
        let (from, to, start) = v.get();
        let t = (start.elapsed().as_secs_f32() / 0.3).min(1.);
        let e = t * t * (3. - 2. * t);
        from + (to - from) * e
    })
}
unsafe fn sync_guide() {
    let to = if guide_target() { 1. } else { 0. };
    if GUIDE_FADE.with(|v| v.get().1) != to {
        let from = guide_opacity();
        GUIDE_FADE.with(|v| v.set((from, to, std::time::Instant::now())));
        SetTimer(SETTINGS.with(Cell::get), 44, 16, None);
    }
}
fn mix_color(a: u32, b: u32, t: f32) -> u32 {
    let mut out = 0;
    for shift in [0, 8, 16] {
        out |= ((((a >> shift) & 255) as f32 * (1. - t) + ((b >> shift) & 255) as f32 * t).round()
            as u32)
            << shift;
    }
    out
}
// One-shot recovery illumination, confined to the bottom-right 240px.
fn smooth_glow(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

fn connectivity_glow(depth: f32, flow: f32, envelope: f32) -> ([u32; 3], u32) {
    let depth = depth.abs();
    let halo = (-0.5 * (depth / 3.85).powi(2)).exp() * (1.0 - smooth_glow((depth - 8.0) / 4.0));
    let core = (-0.5 * (depth / 1.15).powi(2)).exp();
    let alpha = (255.0 * envelope * flow * (0.65 * halo + 0.32 * core)).round() as u32;
    let tint = core * 0.85;
    let blue = ((141.0 + 76.0 * flow) * (1.0 - tint) + 246.0 * tint).round() as u32;
    let green = ((120.0 + 85.0 * flow) * (1.0 - tint) + 244.0 * tint).round() as u32;
    let red = ((98.0 + 85.0 * flow) * (1.0 - tint) + 241.0 * tint).round() as u32;
    ([blue, green, red], alpha)
}

fn paint_corner_aura(pixels: &mut [u8], w: i32, h: i32, radius: f32) {
    let Some(start) = NETWORK_RECOVERY.with(Cell::get) else {
        return;
    };
    let t = start.elapsed().as_secs_f32();
    if t >= 2.8 {
        return;
    }
    let envelope = smooth_glow(t / 0.10) * (1.0 - smooth_glow((t - 1.5) / 1.1));
    let half = (w + h) as f32;
    let r = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let band = (r + 12.0).ceil() as i32;
    // Visit only perimeter strips, without overlapping their corners.
    for y in 0..h {
        let side = band.min(w / 2);
        let full = y < band || y >= h - band;
        let count = if full { w } else { side * 2 };
        for k in 0..count {
            let x = if full || k < side {
                k
            } else {
                w - side + k - side
            };
            let u = (x as f32 + 0.5).min(w as f32 - x as f32 - 0.5);
            let v = (y as f32 + 0.5).min(h as f32 - y as f32 - 0.5);
            let depth = if u < r && v < r {
                r - ((r - u).powi(2) + (r - v).powi(2)).sqrt()
            } else {
                u.min(v)
            };
            if depth < 0.0 || depth >= 12.0 {
                continue;
            }
            let xx = x as f32 + 0.5;
            let yy = y as f32 + 0.5;
            // Distance from bottom-right along either half of the perimeter.
            // The two fronts converge at the top-left corner.
            let along = (w as f32 - xx) + (h as f32 - yy);
            let position = along / half;
            let delta = (position - t / 1.25) / 0.22;
            let wave = (-delta * delta).exp();
            let (color, alpha) = connectivity_glow(depth, wave, envelope);
            if alpha == 0 {
                continue;
            }
            let index = (y as usize * w as usize + x as usize) * 4;
            let old = pixels[index + 3] as u32;
            let a = alpha * (255 - old) / 255;
            for (channel, value) in pixels[index..index + 3].iter_mut().zip(color) {
                *channel = (value * a / 255) as u8;
            }
            pixels[index + 3] = (old + a) as u8;
        }
    }
}
fn paint_ambient(pixels: &mut [u8], w: i32, h: i32, radius: f32, levels: [f32; 4]) {
    let r = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let center = ambient_center(r);
    if r < AMBIENT_MIN_RADIUS {
        return;
    }
    let space = 1.0;
    let extent = (center + 3.0).ceil() as i32;
    let colors = [
        (255u32, 173u32, 66u32),
        (66, 217, 138),
        if AC_POWER.with(Cell::get) && TEST_FLAGS.with(Cell::get) & 4 == 0 {
            (181, 138, 255)
        } else {
            (255, 82, 82)
        },
        (82, 142, 255),
    ];
    for (i, &(red, green, blue)) in colors.iter().enumerate() {
        let level = levels[i] * space;
        if level <= 0.0 {
            continue;
        }
        let dot = 3.0 * (0.7 + 0.3 * level);
        // Energy Tick: a fixed-size core with a smooth, brief color accent.
        let (red, green, blue) =
            if i == 2 && AC_POWER.with(Cell::get) && TEST_FLAGS.with(Cell::get) & 4 == 0 {
                let phase = SIGNAL_EPOCH.with(Cell::get)[2]
                    .map(|t| t.elapsed().as_secs_f32() % 4.0)
                    .unwrap_or(0.0);
                let accent = if phase < 0.7 {
                    (phase / 0.7 * std::f32::consts::PI).sin().powi(2)
                } else {
                    0.0
                };
                (
                    181 + (32.0 * accent).round() as u32,
                    138 + (48.0 * accent).round() as u32,
                    255,
                )
            } else {
                (red, green, blue)
            };
        let extent = extent.min(r.ceil() as i32).min(w / 2).min(h / 2);
        for y in 0..extent {
            for x in 0..extent {
                let px = if i % 2 == 0 { x } else { w - 1 - x };
                let py = if i < 2 { y } else { h - 1 - y };
                let index = (py as usize * w as usize + px as usize) * 4;
                let mask = pixels[index + 3] as u32;
                if mask == 0 {
                    continue;
                }
                let mut covered = 0u32;

                for sy in 0..8 {
                    for sx in 0..8 {
                        let dx = x as f32 + (sx as f32 + 0.5) / 8.0 - center;
                        let dy = y as f32 + (sy as f32 + 0.5) / 8.0 - center;
                        if dx * dx + dy * dy <= dot * dot {
                            covered += 1;
                        }
                    }
                }
                let a = ((covered as f32 * 255.0 * level / 64.0).round() as u32).min(mask);
                pixels[index] = (blue * a / 255) as u8;
                pixels[index + 1] = (green * a / 255) as u8;
                pixels[index + 2] = (red * a / 255) as u8;
            }
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

const GLIDE_TIMER: usize = 49;
fn magnetic(raw: f32) -> f32 {
    let anchor = (raw / 5.0).round() * 5.0;
    let pull = (1.0 - (raw - anchor).abs() / 1.65).max(0.0);
    raw + (anchor - raw) * pull * pull * 0.95
}
unsafe fn commit_radius(next: i32) {
    let next = next.clamp(0, 35);
    let previous = RADIUS.with(|v| v.replace(next));
    ENABLED.with(|v| v.set(next > 0));
    if next < CORNER_RADIUS {
        AMBIENT_ENABLED.with(|v| v.set(false));
    } else if previous < CORNER_RADIUS {
        AMBIENT_ENABLED.with(|v| v.set(true));
    }
    if DISPLAY_RADIUS.with(Cell::get) != target_radius() {
        render_radius(target_radius());
    }
}
unsafe fn stop_glide(hwnd: HWND) {
    KillTimer(hwnd, GLIDE_TIMER);
    GLIDE_LAST.with(|v| v.set(None));
    GLIDE_COMMIT.with(|v| v.set(None));
}
unsafe fn apply_radius(radius: i32) {
    let hwnd = SETTINGS.with(Cell::get);
    stop_glide(hwnd);
    commit_radius(radius);
    KillTimer(hwnd, ANIMATION_TIMER);
    ANIMATION.with(|v| v.set(None));
    SLIDER_ANIMATION.with(|v| v.set(None));
    CORNER_BURST.with(|v| v.set(None));
    SLIDER_RADIUS.with(|v| v.set(RADIUS.with(Cell::get) as f32));
    refresh_ui();
}
unsafe fn glide_tick(hwnd: HWND) {
    let now = std::time::Instant::now();
    let dt = GLIDE_LAST
        .with(|v| v.replace(Some(now)))
        .map(|t| now.duration_since(t).as_secs_f32())
        .unwrap_or(0.016)
        .min(0.05);
    let target = GLIDE_TARGET.with(Cell::get);
    let old = SLIDER_RADIUS.with(Cell::get);
    let mut next = old + (target - old) * (1.0 - (-dt / 0.032).exp());
    let settled = (target - next).abs() < 0.025;
    if settled {
        next = target;
    }
    SLIDER_RADIUS.with(|v| v.set(next));
    let dragging = DRAG.with(Cell::get);
    let due = GLIDE_COMMIT
        .with(Cell::get)
        .map(|t| now.duration_since(t).as_millis() >= 33)
        .unwrap_or(true);
    if due || (!dragging && settled) {
        commit_radius(next.round() as i32);
        GLIDE_COMMIT.with(|v| v.set(Some(now)));
    }
    if next != old {
        refresh_ui();
    }
    if !dragging && settled {
        stop_glide(hwnd);
        save_settings();
        refresh_ui();
    }
}
unsafe fn release_glide(hwnd: HWND) {
    let raw = GLIDE_TARGET.with(Cell::get);
    let anchor = (raw / 5.0).round() * 5.0;
    GLIDE_TARGET.with(|v| {
        v.set(if (raw - anchor).abs() < 1.25 {
            anchor
        } else {
            raw.round()
        })
    });
    if SetTimer(hwnd, GLIDE_TIMER, 16, None) == 0 {
        apply_radius(GLIDE_TARGET.with(Cell::get) as i32);
        save_settings();
    }
}

thread_local! {
 static GLIDE_TARGET: Cell<f32> = const { Cell::new(25.0) };
 static GLIDE_LAST: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
 static GLIDE_COMMIT: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
 static HOVER: Cell<i32> = const { Cell::new(0) };
 static PRESSED: Cell<i32> = const { Cell::new(0) };
}
#[repr(C)]
struct MouseTrack {
    size: u32,
    flags: u32,
    hwnd: HWND,
    hover: u32,
}
#[link(name = "user32")]
extern "system" {
    fn TrackMouseEvent(t: *mut MouseTrack) -> i32;
}
const SETTINGS_WIDTH: i32 = 900;
const SETTINGS_HEIGHT: i32 = 490;
const PREVIEW_X: i32 = 44;
const PREVIEW_Y: i32 = 132;
const PREVIEW_BEZEL_RADIUS: f32 = 6.0;
const PREVIEW_BEZEL: u32 = 0x090b0e;
const PANEL_X: i32 = 484;
const SLIDER_WIDTH: i32 = 372;
const SLIDER_END: i32 = PANEL_X + SLIDER_WIDTH;
const TRACK_Y: i32 = 244;

fn slider_position(radius: f32) -> f32 {
    PANEL_X as f32 + radius * SLIDER_WIDTH as f32 / 35.0
}

fn hit(x: i32, y: i32) -> i32 {
    let inside = |a, b, c, d| x >= a && x < c && y >= b && y < d;
    if inside(468, 76, 872, 146) {
        3
    } else if inside(40, 90, 428, 120) {
        13
    } else if inside(468, 310, 872, 374) {
        12
    } else if inside(484, 390, 640, 424) {
        4
    } else if inside(PANEL_X - 8, TRACK_Y - 14, SLIDER_END + 8, TRACK_Y + 19) {
        6
    } else {
        0
    }
}
unsafe fn activate(id: i32) {
    match id {
        13 => display_menu(SETTINGS.with(Cell::get)),
        3 => toggle_overlay(),
        4 => restore_default(),
        12 => {
            AMBIENT_ENABLED.with(|v| v.set(!v.get()));
            if AMBIENT_ENABLED.with(Cell::get) {
                if RADIUS.with(Cell::get) < CORNER_RADIUS {
                    RADIUS.with(|v| v.set(CORNER_RADIUS));
                }
                ENABLED.with(|v| v.set(true));
                animate_to_target();
                save_settings();
            }
            repaint_displays(true, false);
            save_settings();
        }
        _ => {}
    }
    refresh_ui();
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => {
            if SetTimer(hwnd, DISPLAY_REFRESH_TIMER, 200, None) == 0 {
                refresh_displays();
            }
            0
        }
        WM_TIMER if wp == DISPLAY_REFRESH_TIMER => {
            KillTimer(hwnd, DISPLAY_REFRESH_TIMER);
            refresh_displays();
            refresh_ui();
            0
        }
        ZORDER_MSG => {
            restore_overlay_order();
            // One delayed correction lets the shell finish its own stacking changes.
            if SetTimer(hwnd, ZORDER_TIMER, 100, None) == 0 {
                ZORDER_PENDING.with(|p| p.set(false));
            }
            0
        }
        WM_TIMER if wp == ZORDER_TIMER => {
            KillTimer(hwnd, ZORDER_TIMER);
            ZORDER_PENDING.with(|p| p.set(false));
            restore_overlay_order();
            0
        }
        SHOW_SETTINGS_MSG => {
            show_settings(hwnd);
            0
        }
        WM_TIMER if wp == GLIDE_TIMER => {
            glide_tick(hwnd);
            0
        }
        WM_TIMER if wp == ANIMATION_TIMER => {
            animation_tick(hwnd);
            0
        }
        WM_TIMER if wp == NETWORK_TIMER => {
            poll_network(hwnd);
            0
        }
        WM_TIMER if wp == CAMERA_TIMER => {
            poll_camera(hwnd);
            0
        }
        WM_TIMER if wp == POWER_TIMER => {
            poll_battery(hwnd);
            0
        }
        WM_POWERBROADCAST => {
            poll_battery(hwnd);
            1
        }
        WM_TIMER if wp == AMBIENT_TIMER => {
            ambient_tick(hwnd);
            0
        }
        WM_TIMER if wp == 44 => {
            InvalidateRect(hwnd, ptr::null(), 0);
            if GUIDE_FADE.with(|v| v.get().2.elapsed().as_secs_f32() >= 0.3) {
                KillTimer(hwnd, 44);
            }
            0
        }
        WM_DPICHANGED => {
            let suggested = lp as *const RECT;
            if !suggested.is_null() {
                let r = *suggested;
                let dpi = (wp & 0xffff) as u32;
                let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
                let b = settings_bounds(dpi, style);
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    r.left,
                    r.top,
                    b.right - b.left,
                    b.bottom - b.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_preview(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(hwnd, lp);
            let id = hit(x, y);
            HOVER.with(|v| v.set(id));
            if id == 6 {
                stop_glide(hwnd);
                KillTimer(hwnd, ANIMATION_TIMER);
                ANIMATION.with(|v| v.set(None));
                SLIDER_ANIMATION.with(|v| v.set(None));
                CORNER_BURST.with(|v| v.set(None));
                DRAG.with(|v| v.set(true));
                SetCapture(hwnd);
                slider_at(x);
            } else if id != 0 {
                PRESSED.with(|v| v.set(id));
                SetCapture(hwnd);
                refresh_ui();
            }
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_xy(hwnd, lp);
            let id = hit(x, y);
            if HOVER.with(|v| v.replace(id)) != id {
                refresh_ui();
            }
            let mut t = MouseTrack {
                size: mem::size_of::<MouseTrack>() as u32,
                flags: 2,
                hwnd,
                hover: 0,
            };
            TrackMouseEvent(&mut t);
            SetCursor(LoadCursorW(
                ptr::null_mut(),
                if id != 0 { IDC_HAND } else { IDC_ARROW },
            ));
            if DRAG.with(Cell::get) {
                slider_at(x);
            }
            0
        }
        0x02A3 => {
            HOVER.with(|v| v.set(0));
            refresh_ui();
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_xy(hwnd, lp);
            let id = hit(x, y);
            let p = PRESSED.with(|v| v.replace(0));
            if DRAG.with(|d| d.replace(false)) {
                slider_at(x);
                release_glide(hwnd);
                ReleaseCapture();
            } else if p != 0 {
                ReleaseCapture();
                if p == id {
                    activate(p);
                }
            }
            refresh_ui();
            0
        }
        WM_CAPTURECHANGED => {
            PRESSED.with(|v| v.set(0));
            if DRAG.with(|d| d.replace(false)) {
                release_glide(hwnd);
            }
            refresh_ui();
            0
        }
        WM_KEYDOWN => {
            let r = RADIUS.with(Cell::get);
            match wp {
                0x25 | 0x28 => {
                    apply_radius(r - 1);
                    save_settings();
                }
                0x27 | 0x26 => {
                    apply_radius(r + 1);
                    save_settings();
                }
                0x20 => toggle_overlay(),
                0x24 => {
                    apply_radius(0);
                    save_settings();
                }
                0x23 => {
                    apply_radius(35);
                    save_settings();
                }
                _ => {}
            }
            0
        }
        WM_COMMAND if wp & 0xffff == 103 => {
            toggle_overlay();
            0
        }
        WM_COMMAND if wp & 0xffff == 101 => {
            restore_default();
            0
        }
        WM_COMMAND if wp & 0xffff == 102 => {
            DestroyWindow(hwnd);
            0
        }
        TRAY_MSG => {
            match lp as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_settings(hwnd),
                WM_RBUTTONUP => tray_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_COMMAND if (210..=214).contains(&(wp & 0xffff)) => {
            let id = wp & 0xffff;
            TEST_FLAGS.with(|v| {
                v.set(if id == 214 {
                    0
                } else {
                    v.get() ^ (1u8 << (id - 210))
                })
            });
            update_signals(hwnd);
            0
        }
        WM_COMMAND if wp & 0xffff == 201 => {
            show_settings(hwnd);
            0
        }
        WM_COMMAND if wp & 0xffff == 202 => {
            toggle_overlay();
            0
        }
        WM_COMMAND if wp & 0xffff == 203 || wp & 0xffff == 204 => {
            let enable = wp & 0xffff == 203;
            let (message, flags) = match startup_command(enable) {
                Ok(()) => (
                    if enable {
                        "Windows startup enabled.".to_string()
                    } else {
                        "Windows startup disabled.".to_string()
                    },
                    MB_OK,
                ),
                Err(e) => (
                    format!("Could not change startup: {e}"),
                    MB_OK | MB_ICONERROR,
                ),
            };
            MessageBoxW(hwnd, wide(&message).as_ptr(), wide("Arco").as_ptr(), flags);
            0
        }
        WM_CLOSE => {
            if TRAY.with(Cell::get) {
                ShowWindow(hwnd, SW_HIDE);
            } else {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            stop_glide(hwnd);
            KillTimer(hwnd, ZORDER_TIMER);
            ZORDER_PENDING.with(|p| p.set(false));
            KillTimer(hwnd, DISPLAY_REFRESH_TIMER);
            KillTimer(hwnd, NETWORK_TIMER);
            KillTimer(hwnd, CAMERA_TIMER);
            stop_camera_monitor();
            KillTimer(hwnd, POWER_TIMER);
            KillTimer(hwnd, AMBIENT_TIMER);
            KillTimer(hwnd, ANIMATION_TIMER);
            if TRAY.with(Cell::get) {
                Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// Windows 10 1703+ native per-monitor DPI APIs.
#[link(name = "user32")]
extern "system" {
    fn SetProcessDpiAwarenessContext(value: *mut c_void) -> i32;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn AdjustWindowRectExForDpi(
        rect: *mut RECT,
        style: u32,
        menu: i32,
        ex_style: u32,
        dpi: u32,
    ) -> i32;
}
unsafe fn window_dpi(hwnd: HWND) -> u32 {
    let dpi = GetDpiForWindow(hwnd);
    if dpi == 0 {
        96
    } else {
        dpi
    }
}
fn scaled(n: i32, dpi: u32) -> i32 {
    (n * dpi as i32 + 48) / 96
}
unsafe fn mouse_xy(hwnd: HWND, lp: LPARAM) -> (i32, i32) {
    let dpi = window_dpi(hwnd) as f32;
    let x = (lp as u16 as i16) as f32;
    let y = ((lp >> 16) as u16 as i16) as f32;
    (
        (x * 96. / dpi).round() as i32,
        (y * 96. / dpi).round() as i32,
    )
}
unsafe fn settings_bounds(dpi: u32, style: u32) -> RECT {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: scaled(SETTINGS_WIDTH, dpi),
        bottom: scaled(SETTINGS_HEIGHT, dpi),
    };
    if AdjustWindowRectExForDpi(&mut r, style, 0, 0, dpi) == 0 {
        AdjustWindowRect(&mut r, style, 0);
    }
    r
}
unsafe fn slider_at(x: i32) {
    let raw = (x - PANEL_X).clamp(0, SLIDER_WIDTH) as f32 * 35.0 / SLIDER_WIDTH as f32;
    GLIDE_TARGET.with(|v| v.set(magnetic(raw)));
    let hwnd = SETTINGS.with(Cell::get);
    if GLIDE_LAST.with(Cell::get).is_none() {
        GLIDE_LAST.with(|v| v.set(Some(std::time::Instant::now())));
        if SetTimer(hwnd, GLIDE_TIMER, 16, None) == 0 {
            apply_radius(raw.round() as i32);
        }
    }
}
unsafe fn refresh_ui() {
    sync_guide();
    SETTINGS.with(|v| {
        if !v.get().is_null() && IsWindowVisible(v.get()) != 0 {
            InvalidateRect(v.get(), ptr::null(), 0);
        }
    });
}
unsafe fn shape(dc: HDC, x: i32, y: i32, w: i32, h: i32, r: i32, color: u32) {
    let brush = CreateSolidBrush(color);
    let old = SelectObject(dc, brush);
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    RoundRect(dc, x, y, x + w, y + h, r, r);
    SelectObject(dc, pen);
    SelectObject(dc, old);
    DeleteObject(brush);
}
unsafe fn words(dc: HDC, x: i32, y: i32, value: &str, size: i32, weight: i32, color: u32) {
    let font = CreateFontW(
        -size,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        wide("Segoe UI").as_ptr(),
    );
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, color);
    let text = wide(value);
    TextOutW(dc, x, y, text.as_ptr(), (text.len() - 1) as i32);
    SelectObject(dc, old);
    DeleteObject(font);
}
// Muted blue display preview with deterministic ordered dithering.
fn preview_color(x: i32, y: i32, t: f32) -> u32 {
    const COLORS: [[f32; 3]; 4] = [
        [24., 42., 67.],
        [36., 59., 91.],
        [26., 45., 72.],
        [19., 31., 50.],
    ];
    const STOPS: [f32; 4] = [0., 0.33, 0.67, 1.];
    const BAYER: [[f32; 4]; 4] = [
        [0., 8., 2., 10.],
        [12., 4., 14., 6.],
        [3., 11., 1., 9.],
        [15., 7., 13., 5.],
    ];
    let wave = (x as f32 * 0.009 + t * 3.0).sin() * 0.13;
    let t = (t + wave).clamp(0.0, 1.0);
    let i = if t < STOPS[1] {
        0
    } else if t < STOPS[2] {
        1
    } else {
        2
    };
    let u = (t - STOPS[i]) / (STOPS[i + 1] - STOPS[i]);
    let d = (BAYER[(y & 3) as usize][(x & 3) as usize] + 0.5) / 16.;
    let mut rgb = 0u32;
    for k in 0..3 {
        let v = COLORS[i][k] + (COLORS[i + 1][k] - COLORS[i][k]) * u;
        rgb = (rgb << 8) | (v + d).floor().clamp(0., 255.) as u32;
    }
    rgb
}

unsafe fn paint_preview_legacy(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = mem::zeroed();
    let target = BeginPaint(hwnd, &mut ps);
    if target.is_null() {
        return;
    }
    let mut rect: RECT = mem::zeroed();
    GetClientRect(hwnd, &mut rect);
    let dc = CreateCompatibleDC(target);
    if dc.is_null() {
        EndPaint(hwnd, &ps);
        return;
    }
    let buffer = CreateCompatibleBitmap(target, rect.right.max(1), rect.bottom.max(1));
    if buffer.is_null() {
        DeleteDC(dc);
        EndPaint(hwnd, &ps);
        return;
    }
    let old_buffer = SelectObject(dc, buffer);
    let bg = CreateSolidBrush(SETTINGS_BACKGROUND);
    FillRect(dc, &rect, bg);
    DeleteObject(bg);
    let dpi = window_dpi(hwnd);
    SetMapMode(dc, MM_ANISOTROPIC);
    SetWindowExtEx(dc, 96, 96, ptr::null_mut());
    SetViewportExtEx(dc, dpi as i32, dpi as i32, ptr::null_mut());
    let enabled = ENABLED.with(Cell::get);
    let (w, h) = (380i32, 218i32);
    let mut pixels = vec![0u32; (w * h) as usize];
    let rad = DISPLAY_RADIUS.with(Cell::get);
    for y in 0..h {
        for x in 0..w {
            let center_x = x as f32 + 0.5;
            let center_y = y as f32 + 0.5;
            let index = (y * w + x) as usize;
            pixels[index] =
                if !is_inside_rounded_rect(center_x, center_y, w, h, PREVIEW_BEZEL_RADIUS) {
                    PREVIEW_BEZEL
                } else if !is_inside_rounded_rect(center_x, center_y, w, h, rad) {
                    0x050505
                } else {
                    preview_color(x, y, y as f32 / 217.0)
                };
        }
    }
    let mut info: BITMAPINFO = mem::zeroed();
    info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    shape(dc, 40, 128, 388, 226, 20, 0x433a33);
    shape(dc, 42, 130, 384, 222, 16, 0x0e0b09);
    shape(dc, 210, 350, 44, 23, 6, 0x433a33);
    shape(dc, 151, 389, 118, 7, 7, 0x554941);
    StretchDIBits(
        dc,
        PREVIEW_X,
        PREVIEW_Y,
        w,
        h,
        0,
        0,
        w,
        h,
        pixels.as_ptr() as *const c_void,
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    let names = ["Microphone", "Camera", "Battery / power", "Connectivity"];
    let colors = [0x42adff, 0x8ad942, 0x5252ff, 0xff8e52];
    let opacity = guide_opacity();
    if opacity >= 1. / 255. {
        let c = ambient_center(rad).round() as i32;
        for i in 0..4 {
            let x = if i % 2 == 0 {
                PREVIEW_X + c
            } else {
                PREVIEW_X + 379 - c
            };
            let y = if i < 2 {
                PREVIEW_Y + c
            } else {
                PREVIEW_Y + 217 - c
            };
            let d = (ambient_center(rad).min(3.) * opacity).round() as i32;
            if d > 0 {
                shape(
                    dc,
                    x - d,
                    y - d,
                    d * 2,
                    d * 2,
                    d * 2,
                    mix_color(0x050505, colors[i], opacity),
                );
            }
            let ink = mix_color(
                if i < 2 { 0x9c5e4b } else { 0xa5d3ff },
                if i < 2 { 0xffffff } else { 0x302030 },
                opacity,
            );
            let align = SetTextAlign(dc, if i % 2 == 0 { 0 } else { 2 });
            words(
                dc,
                if i % 2 == 0 { 72 } else { 410 },
                if i < 2 { 151 } else { 312 },
                names[i],
                11,
                400,
                ink,
            );
            SetTextAlign(dc, align);
        }
    }
    shape(dc, 452, 76, 1, 362, 0, 0x38332e);
    words(dc, PREVIEW_X, 96, &display_caption(), 15, 500, 0xf5bd82);
    words(dc, PANEL_X, 89, "Rounded corners", 17, 500, 0xeeeeee);
    words(dc, PANEL_X, 171, "Corner radius", 17, 500, 0xeeeeee);
    let position = slider_position(SLIDER_RADIUS.with(Cell::get)).round() as i32;
    let zone = slider_position(AMBIENT_MIN_RADIUS).round() as i32;
    shape(dc, PANEL_X, TRACK_Y, SLIDER_WIDTH, 6, 6, 0x59524d);
    shape(
        dc,
        zone,
        TRACK_Y,
        SLIDER_END - zone,
        6,
        6,
        if enabled { 0xba8852 } else { 0x625850 },
    );
    shape(
        dc,
        zone,
        TRACK_Y - 4,
        2,
        14,
        0,
        if enabled { 0xf5bd82 } else { 0x86796c },
    );
    words(
        dc,
        zone + 7,
        TRACK_Y - 26,
        "Ambient zone",
        12,
        400,
        if enabled { 0xf5bd82 } else { 0xaaaaaa },
    );
    shape(dc, position - 8, TRACK_Y - 5, 16, 16, 16, 0xf2f0ef);
    words(dc, PANEL_X, 263, "Square", 12, 400, 0xaaaaaa);
    let align = SetTextAlign(dc, 2);
    words(dc, SLIDER_END, 263, "Rounded", 12, 400, 0xaaaaaa);
    SetTextAlign(dc, align);
    words(dc, PANEL_X, 321, "Ambient Awareness", 17, 500, 0xeeeeee);
    for (y, active) in [(94, enabled), (327, AMBIENT_ENABLED.with(Cell::get))] {
        shape(
            dc,
            SLIDER_END - 42,
            y,
            42,
            24,
            24,
            if active { 0xd99152 } else { 0x59524d },
        );
        shape(
            dc,
            SLIDER_END - if active { 21 } else { 39 },
            y + 3,
            18,
            18,
            18,
            0xf2f0ef,
        );
    }
    words(
        dc,
        PANEL_X,
        400,
        "Restore default",
        14,
        400,
        if HOVER.with(Cell::get) == 4 {
            0xffffff
        } else {
            0xf5bd82
        },
    );
    words(dc, PREVIEW_X, 464, APP_VERSION, 12, 400, 0xaaaaaa);
    let align = SetTextAlign(dc, 2);
    words(
        dc,
        SLIDER_END,
        464,
        "Close to keep running",
        12,
        400,
        0xaaaaaa,
    );
    SetTextAlign(dc, align);
    SetMapMode(dc, MM_TEXT);
    BitBlt(target, 0, 0, rect.right, rect.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old_buffer);
    DeleteObject(buffer);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

// GDI+ vector renderer, scoped to the settings window. Desktop masks are unchanged.
mod polish {
    use super::*;
    type P = *mut c_void;
    #[repr(C)]
    struct Startup {
        version: u32,
        callback: P,
        background: i32,
        codecs: i32,
    }
    #[repr(C)]
    struct R {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    }
    #[link(name = "gdiplus")]
    extern "system" {
        fn GdiplusStartup(token: *mut usize, input: *const Startup, output: P) -> i32;
        fn GdiplusShutdown(token: usize);
        fn GdipCreateFromHDC(dc: HDC, g: *mut P) -> i32;
        fn GdipDeleteGraphics(g: P) -> i32;
        fn GdipScaleWorldTransform(g: P, x: f32, y: f32, order: i32) -> i32;
        fn GdipSetInterpolationMode(g: P, mode: i32) -> i32;
        fn GdipSetPageUnit(g: P, unit: i32) -> i32;
        fn GdipSetSmoothingMode(g: P, mode: i32) -> i32;
        fn GdipSetTextRenderingHint(g: P, mode: i32) -> i32;
        fn GdipGraphicsClear(g: P, color: u32) -> i32;
        fn GdipCreateSolidFill(color: u32, b: *mut P) -> i32;
        fn GdipDeleteBrush(b: P) -> i32;
        fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut P) -> i32;
        fn GdipDeletePen(pen: P) -> i32;
        fn GdipDrawArc(g: P, pen: P, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32)
            -> i32;
        fn GdipCreatePath(mode: i32, p: *mut P) -> i32;
        fn GdipDeletePath(p: P) -> i32;
        fn GdipAddPathArc(p: P, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
        fn GdipClosePathFigure(p: P) -> i32;
        fn GdipFillPath(g: P, b: P, p: P) -> i32;
        fn GdipFillRectangle(g: P, b: P, x: f32, y: f32, w: f32, h: f32) -> i32;
        fn GdipCreateFontFamilyFromName(name: *const u16, collection: P, f: *mut P) -> i32;
        fn GdipDeleteFontFamily(f: P) -> i32;
        fn GdipCreateFont(f: P, size: f32, style: i32, unit: i32, font: *mut P) -> i32;
        fn GdipDeleteFont(font: P) -> i32;
        fn GdipCreateStringFormat(attributes: i32, language: u16, format: *mut P) -> i32;
        fn GdipSetStringFormatAlign(format: P, align: i32) -> i32;
        fn GdipDeleteStringFormat(format: P) -> i32;
        fn GdipDrawString(
            g: P,
            text: *const u16,
            len: i32,
            font: P,
            rect: *const R,
            format: P,
            brush: P,
        ) -> i32;

    }
    unsafe fn path(x: f32, y: f32, w: f32, h: f32, r: f32) -> P {
        let mut p = ptr::null_mut();
        if GdipCreatePath(0, &mut p) != 0 {
            return p;
        }
        let d = 2.0 * r.min(w / 2.0).min(h / 2.0);
        GdipAddPathArc(p, x, y, d, d, 180., 90.);
        GdipAddPathArc(p, x + w - d, y, d, d, 270., 90.);
        GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0., 90.);
        GdipAddPathArc(p, x, y + h - d, d, d, 90., 90.);
        GdipClosePathFigure(p);
        p
    }
    unsafe fn rect(g: P, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
        let mut b = ptr::null_mut();
        if GdipCreateSolidFill(0xff000000 | color, &mut b) != 0 {
            return;
        }
        if r <= 0. {
            GdipFillRectangle(g, b, x, y, w, h);
        } else {
            let p = path(x, y, w, h, r);
            if !p.is_null() {
                GdipFillPath(g, b, p);
                GdipDeletePath(p);
            }
        }
        GdipDeleteBrush(b);
    }
    unsafe fn corner_label(g: P, f: P, i: usize, t: &str, color: u32) {
        let mut fmt = ptr::null_mut();
        let mut font = ptr::null_mut();
        let mut brush = ptr::null_mut();
        if GdipCreateStringFormat(0, 0, &mut fmt) == 0 {
            GdipSetStringFormatAlign(fmt, if i % 2 == 0 { 0 } else { 2 });
            if GdipCreateFont(f, 11., 0, 2, &mut font) == 0
                && GdipCreateSolidFill(color, &mut brush) == 0
            {
                let label = wide(t);
                GdipDrawString(
                    g,
                    label.as_ptr(),
                    (label.len() - 1) as i32,
                    font,
                    &R {
                        x: if i % 2 == 0 { 78. } else { 222. },
                        y: if i < 2 { 160. } else { 301. },
                        w: 168.,
                        h: 24.,
                    },
                    fmt,
                    brush,
                );
            }
            if !brush.is_null() {
                GdipDeleteBrush(brush);
            }
            if !font.is_null() {
                GdipDeleteFont(font);
            }
            GdipDeleteStringFormat(fmt);
        }
    }
    unsafe fn text(g: P, f: P, x: f32, y: f32, t: &str, size: f32, color: u32) {
        let mut font = ptr::null_mut();
        let mut b = ptr::null_mut();
        if GdipCreateFont(f, size, 0, 2, &mut font) != 0 {
            return;
        }
        if GdipCreateSolidFill(0xff000000 | color, &mut b) == 0 {
            let t = wide(t);
            GdipDrawString(
                g,
                t.as_ptr(),
                (t.len() - 1) as i32,
                font,
                &R {
                    x,
                    y,
                    w: 400.,
                    h: 32.,
                },
                ptr::null_mut(),
                b,
            );
            GdipDeleteBrush(b);
        }
        GdipDeleteFont(font);
    }
    unsafe fn card(g: P, x: f32, y: f32, w: f32, h: f32) {
        rect(g, x, y, w, h, 8., 0x383838);
        rect(g, x + 1., y + 1., w - 2., h - 2., 7., 0x292929);
    }
    // Brushed gunmetal: layered highlights, dark bevels and a separate live panel.
    unsafe fn monitor_chassis(g: P) {
        rect(g, 151., 382., 166., 8., 4., 0x1b1c1e);
        rect(g, 214., 337., 40., 45., 4., 0x36393e);
        rect(g, 216., 339., 9., 41., 2., 0x50545a);
        rect(g, 151., 378., 166., 8., 3., 0x45494f);
        rect(g, 153., 378., 162., 2., 1., 0x777b80);
        rect(g, 51., 136., 366., 209., 9., 0x74787d);
        rect(g, 52., 137., 364., 207., 8., 0x35383d);
        rect(g, 54., 139., 360., 203., 7., 0x090b0e);
        rect(g, 57., 338., 354., 2., 1., 0x51555a);
    }

    pub unsafe fn draw(dc: HDC, dpi: u32) -> bool {
        let mut token = 0;
        if GdiplusStartup(
            &mut token,
            &Startup {
                version: 1,
                callback: ptr::null_mut(),
                background: 0,
                codecs: 0,
            },
            ptr::null_mut(),
        ) != 0
        {
            return false;
        }
        let mut g = ptr::null_mut();
        let mut f = ptr::null_mut();
        let ok = GdipCreateFromHDC(dc, &mut g) == 0
            && GdipCreateFontFamilyFromName(wide("Segoe UI").as_ptr(), ptr::null_mut(), &mut f)
                == 0;
        if ok {
            GdipSetSmoothingMode(g, 4);
            GdipSetTextRenderingHint(g, 4);
            GdipGraphicsClear(g, 0xff202020);
            GdipSetPageUnit(g, 2);
            GdipScaleWorldTransform(g, dpi as f32 / 96., dpi as f32 / 96., 0);
            GdipSetInterpolationMode(g, 7);
            let en = ENABLED.with(Cell::get);
            text(g, f, 24., 18., "Arco", 30., 0xf5f5f5);
            text(g, f, 104., 30., "Settings", 12., 0xa6a6a6);
            card(g, 24., 76., 420., 362.);
            card(g, 468., 76., 404., 70.);
            card(g, 468., 158., 404., 140.);
            card(g, 468., 310., 404., 64.);
            card(g, 468., 386., 404., 52.);
            rect(
                g,
                40.,
                90.,
                388.,
                30.,
                4.,
                if HOVER.with(Cell::get) == 13 {
                    0x414141
                } else {
                    0x343434
                },
            );
            text(g, f, 50., 96., &display_caption(), 14., 0xf0f0f0);

            monitor_chassis(g);
            // Keep the screen inside the bezel at every simulated radius.
            // Vector preview: no per-pixel gradient or bitmap allocation on drag.
            let rad = if GLIDE_LAST.with(Cell::get).is_some() {
                SLIDER_RADIUS.with(Cell::get)
            } else {
                DISPLAY_RADIUS.with(Cell::get)
            };
            rect(g, 56., 141., 356., 195., 6., 0x08090a);
            rect(g, 56., 141., 356., 195., rad.max(6.), 0x20344f);
            let names = ["Microphone", "Camera", "Battery / power", "Connectivity"];
            let colors = [0xffad42, 0x42d98a, 0xff5252, 0x528eff];
            let opacity = guide_opacity();
            if opacity >= 1. / 255. {
                let c = ambient_center(rad);
                for i in 0..4 {
                    let x = if i % 2 == 0 {
                        56.0 + c
                    } else {
                        56.0 + 356. - c
                    };
                    let y = if i < 2 { 141.0 + c } else { 141.0 + 195. - c };
                    let ink = 0xf5f5f5;

                    let d = ambient_center(rad).min(3.) * opacity;
                    if d > 0. {
                        rect(
                            g,
                            x - d,
                            y - d,
                            d * 2.,
                            d * 2.,
                            d,
                            mix_color(0x050505, colors[i], opacity),
                        );
                    }
                    let mut pen = ptr::null_mut();
                    let arc_radius = rad.max(8.).min(35.);
                    let ax = if i % 2 == 0 {
                        56.0 + 9.
                    } else {
                        56.0 + 356. - 9. - 2. * arc_radius
                    };
                    let ay = if i < 2 {
                        141.0 + 9.
                    } else {
                        141.0 + 195. - 9. - 2. * arc_radius
                    };
                    if GdipCreatePen1(
                        ((opacity * 180.) as u32) << 24 | colors[i],
                        1.2,
                        2,
                        &mut pen,
                    ) == 0
                    {
                        GdipDrawArc(
                            g,
                            pen,
                            ax,
                            ay,
                            2. * arc_radius,
                            2. * arc_radius,
                            [180., 270., 90., 0.][i],
                            90.,
                        );
                        GdipDeletePen(pen);
                    }
                    corner_label(g, f, i, names[i], ((opacity * 255.) as u32) << 24 | ink);
                }
            }
            let left = PANEL_X as f32;
            let right = SLIDER_END as f32;
            let track = TRACK_Y as f32;
            let position = slider_position(SLIDER_RADIUS.with(Cell::get));
            text(g, f, 159., 402., "Display corner mapping", 12., 0xa6a6a6);
            text(g, f, left, 89., "Rounded corners", 16., 0xf5f5f5);
            text(
                g,
                f,
                left,
                112.,
                "Enable rounded corners on the selected display",
                12.,
                0xb5b5b5,
            );
            text(g, f, left, 171., "Corner radius", 16., 0xf5f5f5);
            text(
                g,
                f,
                left,
                194.,
                "Set the radius of the screen corners",
                12.,
                0xb5b5b5,
            );
            rect(g, right - 58., 170., 58., 28., 4., 0x383838);
            text(
                g,
                f,
                right - 51.,
                175.,
                &format!("{} px", SLIDER_RADIUS.with(Cell::get).round() as i32),
                14.,
                0xf5f5f5,
            );
            rect(g, left, track, SLIDER_WIDTH as f32, 4., 2., 0x626262);
            if position > left {
                rect(g, left, track, position - left, 4., 2., 0x70bdf0);
            }
            let zone = slider_position(AMBIENT_MIN_RADIUS);
            rect(g, zone, track - 5., right - zone, 14., 3., 0x3b4d5d);
            if position > zone {
                rect(g, zone, track, position - zone, 4., 2., 0x70bdf0);
            }
            for i in 0..=7 {
                let x = slider_position(i as f32 * 5.0);
                rect(
                    g,
                    x,
                    track + 12.,
                    1.,
                    if i == 5 { 7. } else { 4. },
                    0.,
                    if i == 5 { 0x70bdf0 } else { 0x777777 },
                );
            }
            text(g, f, zone - 32., track - 23., "Ambient zone", 11., 0x9acbfa);
            text(g, f, zone - 31., 278., "25 px · Default", 10., 0x9acbfa);
            rect(g, position - 9., track - 7., 18., 18., 9., 0x414141);
            rect(g, position - 6., track - 4., 12., 12., 6., 0x70bdf0);
            text(g, f, left, 263., "Square · 0 px", 12., 0xc0c0c0);
            text(g, f, right - 99., 263., "Rounded · 35 px", 12., 0xc0c0c0);
            text(g, f, left, 321., "Ambient Awareness", 16., 0xf5f5f5);
            text(
                g,
                f,
                left,
                344.,
                "Show device and connectivity activity",
                12.,
                0xb5b5b5,
            );
            for (y, active) in [(94., en), (327., AMBIENT_ENABLED.with(Cell::get))] {
                rect(
                    g,
                    right - 42.,
                    y,
                    42.,
                    22.,
                    11.,
                    if active { 0x70bdf0 } else { 0x505050 },
                );
                rect(
                    g,
                    if active { right - 19. } else { right - 39. },
                    y + 3.,
                    16.,
                    16.,
                    8.,
                    if active { 0x202020 } else { 0xd0d0d0 },
                );
            }
            rect(
                g,
                left,
                394.,
                156.,
                30.,
                4.,
                if HOVER.with(Cell::get) == 4 {
                    0x484848
                } else {
                    0x343434
                },
            );
            text(g, f, left + 10., 400., "↶  Restore default", 13., 0xf0f0f0);
            rect(g, 0., 452., 900., 1., 0., 0x383838);
            text(g, f, 24., 464., APP_VERSION, 12., 0xa6a6a6);
            rect(
                g,
                190.,
                470.,
                7.,
                7.,
                3.5,
                if en { 0x59bd91 } else { 0x777777 },
            );
            text(
                g,
                f,
                202.,
                464.,
                if en { "Active" } else { "Disabled" },
                12.,
                0xc0c0c0,
            );
            text(
                g,
                f,
                710.,
                464.,
                if TRAY.with(Cell::get) {
                    "Close to keep running"
                } else {
                    "Close to exit"
                },
                12.,
                0xa6a6a6,
            );
        }
        if !f.is_null() {
            GdipDeleteFontFamily(f);
        }
        if !g.is_null() {
            GdipDeleteGraphics(g);
        }
        GdiplusShutdown(token);
        ok
    }
}
unsafe fn paint_preview(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = mem::zeroed();
    let target = BeginPaint(hwnd, &mut ps);
    if target.is_null() {
        return;
    }
    let mut rc: RECT = mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let dc = CreateCompatibleDC(target);
    let mut ok = false;
    if !dc.is_null() {
        let bmp = CreateCompatibleBitmap(target, rc.right.max(1), rc.bottom.max(1));
        if !bmp.is_null() {
            let old = SelectObject(dc, bmp);
            ok = polish::draw(dc, window_dpi(hwnd));
            if ok {
                BitBlt(target, 0, 0, rc.right, rc.bottom, dc, 0, 0, SRCCOPY);
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
    }
    EndPaint(hwnd, &ps);
    if !ok {
        InvalidateRect(hwnd, ptr::null(), 0);
        paint_preview_legacy(hwnd);
    }
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: HWND, attribute: u32, value: *const c_void, size: u32) -> i32;
}
unsafe fn create_settings() -> Result<(), String> {
    let instance = GetModuleHandleW(ptr::null());
    let class = wide("ArcoSettings");
    let mut wc: WNDCLASSW = mem::zeroed();
    wc.lpfnWndProc = Some(settings_proc);
    wc.hInstance = instance;
    wc.lpszClassName = class.as_ptr();
    wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
    wc.hIcon = app_icon();
    if RegisterClassW(&wc) == 0 {
        return Err("Could not register settings window".into());
    }
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut bounds = RECT {
        left: 0,
        top: 0,
        right: SETTINGS_WIDTH,
        bottom: SETTINGS_HEIGHT,
    };
    AdjustWindowRect(&mut bounds, style, 0);
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("Arco").as_ptr(),
        style,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
        ptr::null_mut(),
        ptr::null_mut(),
        instance,
        ptr::null(),
    );
    if hwnd.is_null() {
        return Err("Could not create settings window".into());
    }
    let b = settings_bounds(window_dpi(hwnd), style);
    SetWindowPos(
        hwnd,
        ptr::null_mut(),
        0,
        0,
        b.right - b.left,
        b.bottom - b.top,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    SETTINGS.with(|v| v.set(hwnd));
    let dark: i32 = 1;
    let rounded: i32 = 2;
    DwmSetWindowAttribute(hwnd, 20, &dark as *const _ as *const c_void, 4);
    DwmSetWindowAttribute(hwnd, 33, &rounded as *const _ as *const c_void, 4);
    let tray_ok = Shell_NotifyIconW(NIM_ADD, &tray_data(hwnd)) != 0;
    TRAY.with(|v| v.set(tray_ok));
    if !tray_ok || !std::env::args().any(|arg| arg == "--hidden") {
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
    }
    Ok(())
}

fn main() {
    // Must run before creating any windows or enumerating displays.
    unsafe {
        SetProcessDpiAwarenessContext(-4isize as *mut c_void);
    }
    let Some(_instance_guard) = (unsafe { single_instance() }) else {
        return;
    };
    load_settings();
    DISPLAY_RADIUS.with(|v| v.set(target_radius()));
    SLIDER_RADIUS.with(|v| v.set(RADIUS.with(Cell::get) as f32));
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide(CLASS_NAME);

        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };

        if RegisterClassW(&wc) == 0 {
            eprintln!("RegisterClassW failed: {}", std::io::Error::last_os_error());
            return;
        }

        refresh_displays();

        if let Err(e) = create_settings() {
            MessageBoxW(
                ptr::null_mut(),
                wide(&e).as_ptr(),
                wide("Arco").as_ptr(),
                MB_OK | MB_ICONERROR,
            );
            return;
        }
        let settings = SETTINGS.with(Cell::get);
        let event_hooks = OverlayEventHooks::install();
        restore_overlay_order();
        poll_battery(settings);
        SetTimer(settings, POWER_TIMER, 30000, None);
        start_camera_monitor();
        poll_camera(settings);
        SetTimer(settings, CAMERA_TIMER, 1000, None);
        poll_network(settings);
        SetTimer(settings, NETWORK_TIMER, 250, None);
        // Keep the process alive so the overlay windows remain present.
        let mut message: MSG = mem::zeroed();
        while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        drop(event_hooks);
        OVERLAYS.with(|v| {
            for (hwnd, _) in v.borrow_mut().drain(..) {
                DestroyWindow(hwnd);
            }
        });
    }
}
