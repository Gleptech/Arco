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

// Secure Arrival: one temporary spectrum after the current session unlocks.
const SESSION_CHANGE_MSG: u32 = 0x02B1;
const SESSION_LOCK: usize = 0x7;
const SESSION_UNLOCK: usize = 0x8;
const SESSION_SELF: u32 = 0;
const ARRIVAL_TIMER: usize = 52;
const ARRIVAL_DELAY_MS: u32 = 250;
const ARRIVAL_SECONDS: f32 = 1.8;
const ARRIVAL_FRAME_MS: u32 = 16;

#[link(name = "wtsapi32")]
extern "system" {
    fn WTSRegisterSessionNotification(hwnd: HWND, flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(hwnd: HWND) -> i32;
}
thread_local! {
    static ARRIVAL_REGISTERED: Cell<bool> = const { Cell::new(false) };
    static ARRIVAL_START: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

unsafe fn cancel_arrival(hwnd: HWND, repaint: bool) {
    KillTimer(hwnd, ARRIVAL_TIMER);
    if ARRIVAL_START.with(|s| s.replace(None)).is_some() && repaint {
        repaint_displays(false, false);
    }
}

unsafe fn begin_arrival(hwnd: HWND) {
    cancel_arrival(hwnd, true);
    // Give the desktop compositor time to switch away from the lock screen.
    let start = std::time::Instant::now() + std::time::Duration::from_millis(ARRIVAL_DELAY_MS as u64);
    ARRIVAL_START.with(|s| s.set(Some(start)));
    if SetTimer(hwnd, ARRIVAL_TIMER, ARRIVAL_FRAME_MS, None) == 0 {
        ARRIVAL_START.with(|s| s.set(None));
    }
}

unsafe fn arrival_tick(hwnd: HWND) {
    let Some(start) = ARRIVAL_START.with(Cell::get) else {
        KillTimer(hwnd, ARRIVAL_TIMER);
        return;
    };
    let now = std::time::Instant::now();
    if now < start { return; }
    if now.duration_since(start).as_secs_f32() >= ARRIVAL_SECONDS {
        cancel_arrival(hwnd, true);
    } else {
        // Existing click-through overlays; no persistent extra windows.
        OVERLAYS.with(|overlays| {
            for (window, monitor) in overlays.borrow().iter() {
                let (radius, ambient) = render_profile(monitor);
                if radius > 0.0 && IsWindowVisible(*window) != 0 {
                    if let Err(error) = paint_overlay(*window, monitor, radius, ambient) {
                        eprintln!("{error}");
                    }
                }
            }
        });
    }
}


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
                    if let Some(value) = line.strip_prefix("privacy-fusion=") {
                        FUSION_ENABLED.with(|v| v.set(value == "true"));
                        continue;
                    }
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
        contents.push_str(if FUSION_ENABLED.with(Cell::get) {"privacy-fusion=true\n"} else {"privacy-fusion=false\n"});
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
    let now = std::time::Instant::now();
    advance_fusion(now);
    let guide_active = RADIUS_GUIDE.with(|v| v.get().is_some());
    let wants_entry = guide_active && DISPLAY_RADIUS.with(Cell::get) >= SIGNAL_ENTRY_RADIUS;
    retarget_signal_entry(now, wants_entry);
    let guide_visible = guide_active && (wants_entry || signal_entry_progress(now) > 0.0);
    if guide_visible {
        sample_radius_ink();
        SIGNAL_LAST_PAINT.with(|v| v.set(Some(std::time::Instant::now())));
    }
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
                    let should_show = radius > 0.0 || (is_active_display(monitor) && guide_visible);
                    if should_show && !visible {
                        ShowWindow(*window, SW_SHOWNOACTIVATE);
                        raise_overlay(*window);
                    } else if !should_show && visible {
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
// Keep Core Audio endpoint meter interfaces on the UI COM apartment. A peak
// meter reads scalar levels only; it does not start or own a capture stream.
thread_local! {
    static MIC_METERS: RefCell<Vec<AudioCom>> = const { RefCell::new(Vec::new()) };
    static MIC_METER_COM: Cell<bool> = const { Cell::new(false) };
    static MIC_METER_READY: Cell<bool> = const { Cell::new(false) };
}
unsafe fn start_microphone_meter() {
    let hr = CoInitializeEx(ptr::null_mut(), 0);
    MIC_METER_COM.with(|v| v.set(hr >= 0));
    MIC_METER_READY.with(|v| v.set(hr >= 0 || hr == 0x80010106u32 as i32));
}
unsafe fn stop_microphone_meter() {
    MIC_METERS.with(|v| v.borrow_mut().clear());
    MIC_METER_READY.with(|v| v.set(false));
    if MIC_METER_COM.with(|v| v.replace(false)) { CoUninitialize(); }
}
unsafe fn microphone_peak() -> f32 {
    MIC_METERS.with(|v| {
        let meters = v.borrow();
        let mut peak = 0.0f32;
        for meter in meters.iter() {
            let get: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32 =
                mem::transmute(meter.slot(3));
            let mut value = 0.0f32;
            if get(meter.0, &mut value) >= 0 && value.is_finite() {
                peak = peak.max(value.clamp(0.0, 1.0));
            }
        }
        peak
    })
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
    let meter_iid = NetworkGuid {
        a: 0xc02216f6, b: 0x8c67, c: 0x4b5b,
        d: [0x9d, 0x00, 0xd0, 0x08, 0xe7, 0x3e, 0x00, 0x64],
    };
    let want_meters = FUSION_ENABLED.with(Cell::get) && MIC_METER_READY.with(Cell::get);
    let mut complete = true;
    let mut found = false;
    let mut meters = Vec::new();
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
        let mut device_active = false;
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
                found = true;
                device_active = true;
                break;
            }
            if hr < 0 {
                complete = false;
            }
        }
        if device_active && want_meters {
            p = ptr::null_mut();
            if let Some(meter) = AudioCom::from_result(
                activate(device.0, &meter_iid, 23, ptr::null_mut(), &mut p), p,
            ) {
                meters.push(meter);
            }
        }
    }
    MIC_METERS.with(|v| *v.borrow_mut() = meters);
    if found {
        Some(true)
    } else if complete {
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
    if result.is_none() { MIC_METERS.with(|v| v.borrow_mut().clear()); }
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
    if (old ^ next) & 3 != 0 { FUSION_LAST.with(|v| v.set(Some(std::time::Instant::now()))); }
    retarget_privacy(hwnd, next);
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
        if fusion_needs_frame() { start_motion_clock(hwnd); }
        if flags & 1 == 0 && flags & 4 == 0 && !event_pulsing && !fusion_needs_frame() {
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
    if FUSION_ENABLED.with(Cell::get) { toggle_privacy_fusion(SETTINGS.with(Cell::get)); }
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
    AppendMenuW(menu, MF_STRING, 215, wide("Preview Secure Arrival").as_ptr());
    AppendMenuW(menu, MF_STRING | if FUSION_ENABLED.with(Cell::get) { MF_CHECKED } else {0},
        216, wide("Privacy Fusion").as_ptr());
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

// Temporary radius guide; independent of the activation sweep.
const RADIUS_GUIDE_TIMER: usize = 51;
const SIGNAL_PULSE_SECONDS: f32 = 0.8;
const SIGNAL_PULSE_INTENSITY: f32 = 1.0;
const SIGNAL_MIN_RADIUS: f32 = 10.0;
const SIGNAL_ENTRY_RADIUS: f32 = 5.0;
const SIGNAL_ENTRY_SECONDS: f32 = 0.22;
const SIGNAL_RETRACT_SECONDS: f32 = 0.26;
const MOTION_MSG: u32 = WM_APP + 4;
#[link(name = "winmm")]
extern "system" { fn timeBeginPeriod(period: u32) -> u32; fn timeEndPeriod(period: u32) -> u32; }
struct MotionClock {
    stop: std::sync::mpsc::Sender<()>,
    pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: std::thread::JoinHandle<()>,
}
thread_local! { static MOTION_CLOCK: RefCell<Option<MotionClock>> = const { RefCell::new(None) }; }
unsafe fn motion_hz() -> u32 {
    OVERLAYS.with(|overlays| {
        overlays.borrow().iter().filter(|(_, m)| is_active_display(m)).map(|(_, m)| {
            let device: Vec<u16> = format!(r"\\.\DISPLAY{}", m.label.trim_start_matches("Display ")).encode_utf16().chain(std::iter::once(0)).collect();
            let mut mode: DEVMODEW = mem::zeroed();
            mode.dmSize = mem::size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(device.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0 && mode.dmDisplayFrequency > 1 { mode.dmDisplayFrequency.clamp(30, 240) } else { 60 }
        }).max().unwrap_or(60)
    })
}
unsafe fn start_motion_clock(hwnd: HWND) {
    if MOTION_CLOCK.with(|c| c.borrow().is_some()) { return; }
    let interval = std::time::Duration::from_secs_f64(1.0 / motion_hz() as f64);
    let (stop, rx) = std::sync::mpsc::channel();
    let pending = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = pending.clone();
    let window = hwnd as usize;
    let worker = std::thread::spawn(move || {
        use std::sync::atomic::Ordering;
        let fine = unsafe { timeBeginPeriod(1) == 0 };
        let mut deadline = std::time::Instant::now() + interval;
        loop {
            match rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}, _ => break,
            }
            if !flag.swap(true, Ordering::AcqRel) {
                if unsafe { PostMessageW(window as HWND, MOTION_MSG, 0, 0) } == 0 { break; }
            }
            deadline += interval;
            if deadline <= std::time::Instant::now() { deadline = std::time::Instant::now() + interval; }
        }
        if fine { unsafe { timeEndPeriod(1); } }
    });
    MOTION_CLOCK.with(|c| *c.borrow_mut() = Some(MotionClock { stop, pending, worker }));
}
fn stop_motion_clock() {
    if let Some(clock) = MOTION_CLOCK.with(|c| c.borrow_mut().take()) { let _ = clock.stop.send(()); let _ = clock.worker.join(); }
}

const SIGNAL_RELEASE_SECONDS: f32 = 0.35;
thread_local! {
    static SIGNAL_FADE_FROM: Cell<f32> = const { Cell::new(1.0) };
    static SIGNAL_RECOVER: Cell<Option<(std::time::Instant, f32)>> = const { Cell::new(None) };
    static SIGNAL_ENTRY: Cell<Option<(std::time::Instant, f32, f32)>> = const { Cell::new(None) };
    static SIGNAL_LAST_PAINT: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    static RADIUS_INK: RefCell<BTreeMap<String, [f32; 4]>> = RefCell::new(BTreeMap::new());
    static RADIUS_GUIDE: Cell<Option<(std::time::Instant, Option<std::time::Instant>)>> = const { Cell::new(None) };
}
unsafe fn sample_radius_ink() {
    if RADIUS_INK.with(|cache| !cache.borrow().is_empty()) { return; }
    let dc = GetDC(ptr::null_mut());
    if !dc.is_null() {
        OVERLAYS.with(|overlays| {
            for (_, monitor) in overlays.borrow().iter() {
                if !is_active_display(monitor) { continue; }
                let mut inks = [255.0; 4];
                for corner in 0..4 {
                    let x = if corner % 2 == 0 { 40 } else { monitor.width - 41 };
                    let y = if corner < 2 { 40 } else { monitor.height - 41 };
                    let color = GetPixel(dc, monitor.left + x.clamp(0, monitor.width-1), monitor.top + y.clamp(0, monitor.height-1));
                    let l = 0.2126 * (color & 255) as f32 + 0.7152 * ((color >> 8) & 255) as f32 + 0.0722 * ((color >> 16) & 255) as f32;
                    if color != u32::MAX && l > 145.0 { inks[corner] = 0.0; }
                }
                RADIUS_INK.with(|cache| cache.borrow_mut().insert(monitor.id.clone(), inks));
            }
        });
        ReleaseDC(ptr::null_mut(), dc);
    }
}
fn signal_entry_progress(now: std::time::Instant) -> f32 {
    SIGNAL_ENTRY.with(Cell::get).map(|(start, from, to)| {
        let duration = if to > from { SIGNAL_ENTRY_SECONDS } else { SIGNAL_RETRACT_SECONDS };
        let t = (now.saturating_duration_since(start).as_secs_f32() / duration).clamp(0.0, 1.0);
        let ease = if to > from { 1.0 - (1.0-t).powi(3) } else { t*t*(3.0-2.0*t) };
        from + (to-from)*ease
    }).unwrap_or(0.0)
}
fn retarget_signal_entry(now: std::time::Instant, visible: bool) {
    let to = if visible { 1.0 } else { 0.0 };
    if SIGNAL_ENTRY.with(Cell::get).map(|(_, _, target)| target).unwrap_or(0.0) != to {
        let from = signal_entry_progress(now);
        SIGNAL_ENTRY.with(|v| v.set(Some((now, from, to))));
    }
}
fn signal_opacity(now: std::time::Instant) -> f32 {
    let smooth = |x: f32| { let t = x.clamp(0.0, 1.0); t*t*(3.0-2.0*t) };
    match RADIUS_GUIDE.with(Cell::get) {
        Some((_, Some(end))) => SIGNAL_FADE_FROM.with(Cell::get) * (1.0-smooth(now.saturating_duration_since(end).as_secs_f32()/SIGNAL_RELEASE_SECONDS)),
        Some((_, None)) => SIGNAL_RECOVER.with(Cell::get).map(|(t, from)| from+(1.0-from)*smooth(now.saturating_duration_since(t).as_secs_f32()/0.12)).unwrap_or(1.0),
        None => 0.0,
    }
}
unsafe fn begin_radius_guide(hwnd: HWND) {
    let now = std::time::Instant::now();
    let previous = RADIUS_GUIDE.with(Cell::get);
    if let Some((start, _)) = previous {
        let opacity = signal_opacity(now);
        SIGNAL_RECOVER.with(|v| v.set(Some((now, opacity))));
        RADIUS_GUIDE.with(|v| v.set(Some((start, None))));
    } else {
        RADIUS_INK.with(|cache| cache.borrow_mut().clear());
        SIGNAL_LAST_PAINT.with(|v| v.set(None));
        SIGNAL_ENTRY.with(|v| v.set(None));
        SIGNAL_RECOVER.with(|v| v.set(None));
        RADIUS_GUIDE.with(|v| v.set(Some((now, None))));
    }
    start_motion_clock(hwnd);
}
unsafe fn release_radius_guide(hwnd: HWND) {
    if let Some((start, None)) = RADIUS_GUIDE.with(Cell::get) {
        let now = std::time::Instant::now();
        SIGNAL_FADE_FROM.with(|v| v.set(signal_opacity(now)));
        RADIUS_GUIDE.with(|v| v.set(Some((start, Some(now)))));
        start_motion_clock(hwnd);
    }
}
unsafe fn radius_guide_tick(_hwnd: HWND) {
    let state = RADIUS_GUIDE.with(Cell::get);
    if state.is_none() { return; }
    let done = state.and_then(|(_, end)| end).map(|end| end.elapsed().as_secs_f32() >= SIGNAL_RELEASE_SECONDS).unwrap_or(false);
    if done { RADIUS_GUIDE.with(|v| v.set(None)); }
    let now = std::time::Instant::now();
    let was_visible = SIGNAL_ENTRY.with(Cell::get).is_some();
    if done || DISPLAY_RADIUS.with(Cell::get) >= SIGNAL_ENTRY_RADIUS || was_visible {
        repaint_displays(true, false);
    }
    if done || (DISPLAY_RADIUS.with(Cell::get) < SIGNAL_ENTRY_RADIUS && signal_entry_progress(now) <= 0.0) {
        SIGNAL_ENTRY.with(|v| v.set(None));
    }
}
unsafe fn paint_radius_guide(pixels: &mut [u8], monitor: &MonitorRect, radius: f32) {
    let Some((start, _end)) = RADIUS_GUIDE.with(Cell::get) else { return; };
    let r = radius.min(monitor.width as f32 / 2.0).min(monitor.height as f32 / 2.0);
    if monitor.width < 100 || monitor.height < 100 { return; }
    let now = std::time::Instant::now();
    let entry_ease = signal_entry_progress(now);
    if entry_ease <= 0.0 { return; }
    let elapsed = now.duration_since(start).as_secs_f32();
    let entry_t = 1.0 - (1.0-entry_ease).cbrt();
    let dot_scale = entry_ease.sqrt();
    let fade = signal_opacity(now);
    let phase = (elapsed / SIGNAL_PULSE_SECONDS).fract();
    let inks = RADIUS_INK.with(|cache| cache.borrow().get(&monitor.id).copied().unwrap_or([255.0; 4]));
    paint_signal_geometry(pixels, monitor, r, entry_ease, entry_t, dot_scale, fade, phase, 1.0, inks.map(|v| Some([v; 3])));
}
fn paint_signal_geometry(pixels: &mut [u8], monitor: &MonitorRect, r: f32, entry_ease: f32, entry_t: f32, dot_scale: f32, fade: f32, phase: f32, pulse_gain: f32, inks: [Option<[f32;3]>;4]) {
    let smooth = |x: f32| { let t = x.clamp(0.0, 1.0); t*t*(3.0-2.0*t) };
    let growth = (r - SIGNAL_MIN_RADIUS).max(0.0);
    let center = growth + 10.0;
    let half_arc = growth * std::f32::consts::FRAC_PI_4;
    // Match the preview: 10 px pitch, 5 px maximum normal thickness.
    let extent = (95.0 + 120.0 * smooth(growth / 22.0)) / 3.4;
    // Draw the origin last so emerging pairs cannot obscure it.
    for i in (-6i32..=6).filter(|i| *i != 0).chain(std::iter::once(0)) {
        let n = i.abs() as f32;
        let d = n * 10.0 / extent;
        if i != 0 && d >= 1.0 { continue; }
        let progress = if i == 0 { 1.0 } else { smooth((growth - (n-1.0)*2.6)/5.5) * smooth(entry_t) };
        if progress <= 0.0 { continue; }
        let strength = (1.0-d).max(0.0).powf(0.85);
        let s = i as f32 * 10.0 * progress;
        let wave = pulse_gain * (-((s.abs()/extent - (-0.22 + phase*1.5))/0.21).powi(2)).exp();
        let opacity = if i == 0 {
            0.86 + 0.14*fade*pulse_gain*(phase*std::f32::consts::TAU).cos()
        } else {
            (0.10 + 0.58*strength + 0.85*SIGNAL_PULSE_INTENSITY*wave*fade).min(1.0)*progress
        } * fade * if i == 0 { dot_scale } else { 1.0 };
        let (cx, cy, tx, ty) = if s < -half_arc {
            (10.0, center - s - half_arc, 0.0, -1.0)
        } else if s > half_arc {
            (center + s - half_arc, 10.0, 1.0, 0.0)
        } else if growth > 0.0001 {
            let a = std::f32::consts::FRAC_PI_4 + s / growth;
            let (sn, cs) = a.sin_cos();
            (center - growth * cs, center - growth * sn, sn, -cs)
        } else {
            (10.0, 10.0, std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2)
        };
        // Launch the origin diagonally from the physical screen corner.
        let (cx, cy) = if i == 0 { (cx * entry_ease, cy * entry_ease) } else { (cx, cy) };
        let half_width = 1.2 * progress * if i == 0 { dot_scale } else { 1.0 };
        let half_height = if i == 0 { (2.4 + 2.6*smooth(growth/9.0))*0.5*dot_scale } else { 2.5*(0.35+0.65*strength)*progress };
        let cap = half_height.min(half_width);
        let straight = (half_height - half_width).abs();
        let bound = half_width.max(half_height) + 1.0;
        for corner in 0..4 {
            let Some(ink) = inks[corner] else { continue; };
            for y in ((cy-bound).floor() as i32).max(0)..=((cy+bound).ceil() as i32).min(monitor.height/2-1) {
                for x in ((cx-bound).floor() as i32).max(0)..=((cx+bound).ceil() as i32).min(monitor.width/2-1) {
                    let dx = x as f32 + 0.5 - cx;
                    let dy = y as f32 + 0.5 - cy;
                    let along = dx * tx + dy * ty;
                    let across = -dx * ty + dy * tx;
                    let dist = if half_height >= half_width { (across.abs() - straight).max(0.0).hypot(along) } else { (along.abs() - straight).max(0.0).hypot(across) };
                    let alpha = opacity * (cap + 0.5 - dist).clamp(0.0, 1.0);
                    if alpha <= 0.0 { continue; }
                    let px = if corner % 2 == 0 { x } else { monitor.width - 1 - x };
                    let py = if corner < 2 { y } else { monitor.height - 1 - y };
                    let index = (py as usize * monitor.width as usize + px as usize)*4;
                    for c in 0..3 { pixels[index+c] = (ink[c]*alpha + pixels[index+c] as f32*(1.0-alpha)).round() as u8; }
                    pixels[index+3] = (255.0*alpha + pixels[index+3] as f32*(1.0-alpha)).round() as u8;
                }
            }
        }
    }
}

thread_local! {
    static PRIVACY_DIRTY: Cell<bool> = const { Cell::new(false) };
    static PRIVACY_MOTION: Cell<[Option<(std::time::Instant,f32,f32)>;2]> = const { Cell::new([None;2]) };
}
fn privacy_progress(state: Option<(std::time::Instant,f32,f32)>, now: std::time::Instant) -> f32 {
    state.map(|(start,from,to)| {
        let duration = if to > from { 0.55 } else { 0.35 };
        let t = (now.saturating_duration_since(start).as_secs_f32()/duration).clamp(0.0,1.0);
        from+(to-from)*t*t*(3.0-2.0*t)
    }).unwrap_or(0.0)
}
fn privacy_animating() -> bool {
    PRIVACY_MOTION.with(|v| v.get().iter().flatten().any(|(start,from,to)| start.elapsed().as_secs_f32() < if to > from {0.55} else {0.35}))
}
unsafe fn retarget_privacy(hwnd: HWND, flags: u8) {
    let now = std::time::Instant::now();
    PRIVACY_MOTION.with(|v| {
        let mut states = v.get();
        for i in 0..2 {
            let to = if flags & (1<<i) != 0 {1.0} else {0.0};
            if states[i].map(|(_,_,t)| t).unwrap_or(0.0) != to {
                states[i] = Some((now,privacy_progress(states[i],now),to));
            }
        }
        v.set(states);
    });
    if privacy_animating() { PRIVACY_DIRTY.with(|v| v.set(true)); start_motion_clock(hwnd); }
}
// Optional Spectral Pulse / Privacy Fusion. Values are physical pixels.
// A microphone alone owns the orange center pill; a camera alone owns the
// original green corner dot. Fusion adds separate, circular colored dots.
const SPECTRAL_AMBER: [f32; 3] = [53.0, 159.0, 255.0]; // BGRA
const SPECTRAL_GREEN: [f32; 3] = [134.0, 223.0, 54.0];
const SPECTRAL_WHITE: [f32; 3] = [245.0; 3];
const SPECTRAL_HISTORY: usize = 96;
const SPECTRAL_SAMPLE: f32 = 0.010;

#[derive(Clone, Copy)]
struct FusionMotion {
    mic: f32,
    joined: f32,
    voice: f32,
    phase: f32,
    history: [f32; SPECTRAL_HISTORY],
    cursor: usize,
    remainder: f32,
}
fn spectral_ease(value: f32, target: f32, dt: f32, tau: f32) -> f32 {
    let next = target + (value - target) * (-dt / tau).exp();
    if (next - target).abs() < 0.001 { target } else { next }
}
impl FusionMotion {
    const fn new() -> Self {
        Self { mic: 0.0, joined: 0.0, voice: 0.0, phase: 0.0,
            history: [0.0; SPECTRAL_HISTORY], cursor: 0, remainder: 0.0 }
    }
    fn targets(flags: u8, enabled: bool) -> (f32, f32) {
        ((enabled && flags & 1 != 0) as u8 as f32, (enabled && flags & 3 == 3) as u8 as f32)
    }
    fn step(&mut self, flags: u8, enabled: bool, reduced: bool, dt: f32, peak: f32) {
        let (mic, joined) = Self::targets(flags, enabled);
        if reduced {
            *self = Self::new();
            self.mic = mic;
            self.joined = joined;
            return;
        }
        let dt = dt.clamp(0.0, 0.12);
        self.mic = spectral_ease(self.mic, mic, dt, if mic > self.mic { 0.105 } else { 0.085 });
        self.joined = spectral_ease(self.joined, joined, dt, if joined > self.joined { 0.140 } else { 0.095 });
        let target = if mic > 0.0 { peak.clamp(0.0, 1.0) } else { 0.0 };
        self.voice = spectral_ease(self.voice, target, dt, if target > self.voice { 0.038 } else { 0.100 });
        self.phase = (self.phase + dt * 15.0) % std::f32::consts::TAU;
        self.remainder += dt;
        while self.remainder >= SPECTRAL_SAMPLE {
            self.remainder -= SPECTRAL_SAMPLE;
            self.cursor = (self.cursor + 1) % SPECTRAL_HISTORY;
            self.history[self.cursor] = self.voice;
        }
    }
    fn delayed(self, seconds: f32) -> f32 {
        if seconds <= 0.0 { return self.voice; }
        let age = ((seconds - self.remainder) / SPECTRAL_SAMPLE).max(0.0);
        let i = (age.floor() as usize).min(SPECTRAL_HISTORY - 2);
        let f = age.fract();
        let a = self.history[(self.cursor + SPECTRAL_HISTORY - i) % SPECTRAL_HISTORY];
        let b = self.history[(self.cursor + SPECTRAL_HISTORY - i - 1) % SPECTRAL_HISTORY];
        a + (b - a) * f
    }
    fn running(self, flags: u8, enabled: bool) -> bool {
        let (mic, joined) = Self::targets(flags, enabled);
        (self.mic - mic).abs() > 0.001 || (self.joined - joined).abs() > 0.001
            || (mic > 0.0 && (self.voice > 0.001 ||
                (joined > 0.0 && self.history.iter().any(|&p| p > 0.001))))
    }
}
thread_local! {
    static FUSION_ENABLED: Cell<bool> = const { Cell::new(false) };
    static FUSION_REDUCED: Cell<bool> = const { Cell::new(false) };
    static FUSION_MOTION: Cell<FusionMotion> = const { Cell::new(FusionMotion::new()) };
    static FUSION_LAST: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    static SPECTRAL_PEAK: Cell<(Option<std::time::Instant>, f32)> = const { Cell::new((None, 0.0)) };
    static SPECTRAL_TEST_START: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}
unsafe fn read_fusion_motion_preference() {
    let mut animate = 1i32;
    if arco_theme_spi(0x1042, 0, &mut animate as *mut _ as *mut c_void, 0) != 0 {
        FUSION_REDUCED.with(|v| v.set(animate == 0));
    }
}
fn spectral_peak(now: std::time::Instant, flags: u8, enabled: bool, reduced: bool) -> f32 {
    if !enabled || reduced || flags & 1 == 0 || !fusion_eligible() {
        SPECTRAL_PEAK.with(|v| v.set((None, 0.0)));
        SPECTRAL_TEST_START.with(|v| v.set(None));
        return 0.0;
    }
    if TEST_FLAGS.with(Cell::get) & 1 != 0 {
        let start = SPECTRAL_TEST_START.with(|v| {
            let previous = v.get().unwrap_or(now);
            v.set(Some(previous));
            previous
        });
        // Only the explicit tray test uses simulated speech.
        return (now.saturating_duration_since(start).as_secs_f32() * 2.7).sin().max(0.0).powi(6);
    }
    SPECTRAL_TEST_START.with(|v| v.set(None));
    if !MIC_ACTIVE.with(Cell::get) { return 0.0; }
    SPECTRAL_PEAK.with(|cache| {
        let (last, value) = cache.get();
        if last.map(|t| now.saturating_duration_since(t).as_millis() < 24).unwrap_or(false) {
            return value;
        }
        // Endpoint peak metering only. No capture stream or audio samples.
        let raw = unsafe { microphone_peak() };
        let value = ((raw - 0.025) / 0.50).clamp(0.0, 1.0).sqrt();
        cache.set((Some(now), value));
        value
    })
}
fn advance_fusion(now: std::time::Instant) {
    let dt = FUSION_LAST.with(|v| v.replace(Some(now))).map(|t|
        now.saturating_duration_since(t).as_secs_f32()).unwrap_or(0.016);
    let flags = AMBIENT.with(Cell::get);
    let enabled = FUSION_ENABLED.with(Cell::get);
    let reduced = FUSION_REDUCED.with(Cell::get);
    let peak = spectral_peak(now, flags, enabled, reduced);
    FUSION_MOTION.with(|state| {
        let mut motion = state.get();
        motion.step(flags, enabled, reduced, dt, peak);
        state.set(motion);
    });
}
fn fusion_running() -> bool {
    FUSION_MOTION.with(Cell::get).running(AMBIENT.with(Cell::get), FUSION_ENABLED.with(Cell::get))
}
fn fusion_eligible() -> bool {
    OVERLAYS.with(|overlays| overlays.borrow().iter().any(|(_, m)| {
        let (r, ambient) = render_profile(m);
        ambient && r >= AMBIENT_MIN_RADIUS && m.width >= 100 && m.height >= 100
    }))
}
fn fusion_needs_frame() -> bool {
    !FUSION_REDUCED.with(Cell::get) && fusion_running() && fusion_eligible()
}
unsafe fn toggle_privacy_fusion(hwnd: HWND) {
    FUSION_ENABLED.with(|v| v.set(!v.get()));
    FUSION_LAST.with(|v| v.set(Some(std::time::Instant::now())));
    // Refresh endpoint meters immediately; reuse the ambient and motion clocks.
    poll_camera(hwnd);
    if fusion_eligible() { SetTimer(hwnd, AMBIENT_TIMER, 16, None); }
    repaint_displays(false, true);
    if fusion_needs_frame() { start_motion_clock(hwnd); }
    save_settings();
    refresh_ui();
}
fn fusion_blend(pixels: &mut [u8], w: i32, x: i32, y: i32, color: [f32; 3], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 { return; }
    let index = (y as usize * w as usize + x as usize) * 4;
    for c in 0..3 { pixels[index+c] = (color[c]*a + pixels[index+c] as f32*(1.0-a)).round() as u8; }
    pixels[index+3] = (255.0*a + pixels[index+3] as f32*(1.0-a)).round() as u8;
}
// Antialiased straight capsule; equal width/height produces a true circle.
fn paint_spectral_capsule(pixels: &mut [u8], monitor: &MonitorRect,
    cx: f32, cy: f32, width: f32, height: f32, color: [f32; 3], opacity: f32) {
    if opacity <= 0.001 || width < 0.05 || height < 0.05 { return; }
    let hw = width * 0.5;
    let hh = height * 0.5;
    let radius = hw.min(hh);
    for y in ((cy-hh-1.0).floor() as i32).max(0)..=((cy+hh+1.0).ceil() as i32).min(monitor.height-1) {
        for x in ((cx-hw-1.0).floor() as i32).max(0)..=((cx+hw+1.0).ceil() as i32).min(monitor.width-1) {
            let dx = ((x as f32+0.5-cx).abs() - (hw-radius)).max(0.0);
            let dy = ((y as f32+0.5-cy).abs() - (hh-radius)).max(0.0);
            let alpha = opacity * (radius + 0.5 - dx.hypot(dy)).clamp(0.0,1.0);
            fusion_blend(pixels, monitor.width, x, y, color, alpha);
        }
    }
}
fn paint_privacy_signal(pixels: &mut [u8], monitor: &MonitorRect, radius: f32, motion: FusionMotion) {
    if monitor.width < 100 || monitor.height < 100 { return; }
    let now = std::time::Instant::now();
    let states = PRIVACY_MOTION.with(Cell::get);
    let flags = AMBIENT.with(Cell::get);
    let reduced = FUSION_REDUCED.with(Cell::get);
    let inset = ambient_center(radius.min(monitor.width as f32/2.0).min(monitor.height as f32/2.0));
    for i in 0..2 {
        let p = if reduced { ((flags & (1 << i)) != 0) as u8 as f32 }
            else { privacy_progress(states[i], now) };
        let gain = if i == 0 { 1.0 - smooth_glow(motion.mic * 2.0) }
            else { 1.0 - motion.joined };
        let diameter = 6.0 * p.sqrt();
        let cx = if i == 0 { inset } else { monitor.width as f32 - inset };
        paint_spectral_capsule(pixels, monitor, cx, inset, diameter, diameter,
            if i == 0 { SPECTRAL_AMBER } else { SPECTRAL_GREEN }, p * gain);
    }
}
fn paint_fusion(pixels: &mut [u8], monitor: &MonitorRect, radius: f32, motion: FusionMotion) {
    if monitor.width < 100 || monitor.height < 100 { return; }
    let m = motion.mic.clamp(0.0, 1.0);
    let f = motion.joined.clamp(0.0, 1.0);
    let scale = (monitor.width as f32 / 280.0).min(1.0);
    let center = monitor.width as f32 * 0.5;
    let y = 20.0 * scale;
    let corner = ambient_center(radius);
    // Whisper echo propagates in both directions with the same delay and
    // amplitude. Orange and green are never mixed.
    for side in [-1.0f32, 1.0] {
        let color = if side < 0.0 { SPECTRAL_AMBER } else { SPECTRAL_GREEN };
        let origin = if side < 0.0 { corner } else { monitor.width as f32 - corner };
        for i in 0..7 {
            let u = i as f32 / 6.0;
            let delay = 0.120 + i as f32 * 0.065;
            let p = (motion.delayed(delay) + 0.20 * motion.delayed(delay + 0.240)).clamp(0.0, 1.0) * f;
            let r = (4.2 - u * 2.9) * scale * (1.0 + 0.08*p);
            let target = center + side * (58.0 + u * 65.0 + 0.8*p) * scale;
            let t = smooth_glow(f);
            let cx = origin + (target-origin)*t;
            let cy = corner + (y-corner)*t;
            let opacity = f * smooth_glow((f - 0.10 - (1.0-u)*0.08) / 0.25);
            paint_spectral_capsule(pixels, monitor, cx, cy, 2.0*r, 2.0*r, color, opacity);
        }
    }
    // Orange mic-only; transition to neutral white without any green tint.
    let ink = std::array::from_fn(|i| SPECTRAL_AMBER[i] + (SPECTRAL_WHITE[i]-SPECTRAL_AMBER[i])*f);
    let blend = smooth_glow(motion.voice * 6.0);
    let open = smooth_glow(m);
    paint_spectral_capsule(pixels, monitor, center, y, 96.0*scale*open, 8.0*scale*open,
        ink, m*(1.0-blend));
    for i in 0..15 {
        let q = i as f32 - 7.0;
        let env = (std::f32::consts::PI * i as f32 / 14.0).sin().max(0.0).powf(0.7);
        let p = motion.delayed(q.abs()*0.022);
        let texture = 0.35 + 0.65*(motion.phase + i as f32*0.65).sin().abs();
        let h = (5.0 + p*env*29.0*texture)*scale*open;
        paint_spectral_capsule(pixels, monitor, center+q*6.5*scale*open, y, 4.0*scale*open,
            h, ink, m*blend);
    }
}
#[cfg(test)]
mod privacy_fusion_tests {
    use super::*;
    #[test]
    fn all_four_states_and_preference_reversals_settle() {
        let mut m = FusionMotion::new();
        for flags in [0, 1, 3, 1, 3, 2, 0, 2, 3, 0] {
            for _ in 0..240 { m.step(flags, true, false, 1.0/120.0, 0.0); }
            assert_eq!((m.mic, m.joined), FusionMotion::targets(flags, true));
            assert!(!m.running(flags, true));
        }
        for _ in 0..240 { m.step(3, true, false, 1.0/120.0, 0.0); }
        for _ in 0..240 { m.step(3, false, false, 1.0/120.0, 0.0); }
        assert_eq!((m.mic, m.joined), (0.0, 0.0));
    }
    #[test]
    fn mic_remains_active_during_camera_transitions() {
        let mut m = FusionMotion::new();
        for _ in 0..240 { m.step(1, true, false, 1.0/120.0, 0.8); }
        for flags in [3,1,3] {
            for _ in 0..240 {
                m.step(flags, true, false, 1.0/120.0, 0.8);
                assert_eq!(m.mic, 1.0);
                assert!(m.voice > 0.6);
            }
        }
    }
    #[test]
    fn whisper_delay_and_silence() {
        let mut m = FusionMotion::new();
        for _ in 0..6 { m.step(3, true, false, 0.010, 1.0); }
        assert!(m.voice > 0.5 && m.delayed(0.120) == 0.0);
        for _ in 0..20 { m.step(3, true, false, 0.010, 0.0); }
        assert!(m.delayed(0.200) > 0.1 && m.delayed(0.510) == 0.0);
        for _ in 0..240 { m.step(3, true, false, 0.010, 0.0); }
        assert_eq!(m.voice, 0.0);
        assert!(!m.running(3, true));
    }
    #[test]
    fn reduced_motion_uses_static_indicator_without_echo() {
        let mut m = FusionMotion::new();
        m.step(3, true, true, 0.016, 1.0);
        assert_eq!((m.mic, m.joined, m.voice), (1.0, 1.0, 0.0));
        m.step(2, true, true, 0.016, 1.0);
        assert_eq!((m.mic, m.joined), (0.0, 0.0));
        assert!(!m.running(2, true));
    }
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
    // Draw behind the existing ambient dots, and never on disabled displays.
    let enabled = if is_active_display(monitor) {
        ENABLED.with(Cell::get)
    } else {
        stored_profile(&monitor.id).enabled
    };
    if enabled && radius > 0.0 {
        if let Some(start) = ARRIVAL_START.with(Cell::get) {
            let now = std::time::Instant::now();
            if now >= start {
                paint_secure_arrival(pixels, monitor.width, monitor.height, radius,
                    now.duration_since(start).as_secs_f32());
            }
        }
    }
    let fusion = FUSION_MOTION.with(Cell::get);
    if ambient && radius >= AMBIENT_MIN_RADIUS {
        let mut levels = signal_levels();
        // Privacy dots are painted once, independently of the legacy ambient geometry.
        levels[0] = 0.0;
        levels[1] = 0.0;
        paint_corner_aura(pixels, monitor.width, monitor.height, radius);
        paint_ambient(
            pixels,
            monitor.width,
            monitor.height,
            radius,
            levels,
        );
    }
    if is_active_display(monitor) {
        if let Some(progress) = corner_sweep_progress() {
            paint_split_sweep(pixels, monitor.width, monitor.height, radius, progress);
        }
    }

    if is_active_display(monitor) {
        paint_radius_guide(pixels, monitor, radius);
    }
    if ambient && radius >= AMBIENT_MIN_RADIUS {
        paint_privacy_signal(pixels, monitor, radius, fusion);
        paint_fusion(pixels,monitor,radius,fusion);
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
// Single cyclic spectrum, with the first and final colors matching at the seam.
fn arrival_color(turn: f32) -> [f32; 3] {
    // BGRA order for the layered DIB; restrained, luminous accents.
    const PALETTE: [[f32; 3]; 7] = [
        [113., 77., 255.], [68., 159., 255.], [101., 222., 249.],
        [174., 230., 91.], [255., 184., 72.], [255., 112., 121.],
        [113., 77., 255.],
    ];
    let p = turn.rem_euclid(1.0) * 6.0;
    let i = (p.floor() as usize).min(5);
    let t = smooth_glow(p - i as f32);
    std::array::from_fn(|c| PALETTE[i][c] + (PALETTE[i + 1][c] - PALETTE[i][c]) * t)
}
fn arrival_envelope(elapsed: f32) -> f32 {
    smooth_glow(elapsed / 0.28) *
        (1.0 - smooth_glow((elapsed - 0.72) / (ARRIVAL_SECONDS - 0.72)))
}
fn paint_secure_arrival(pixels: &mut [u8], w: i32, h: i32, radius: f32, elapsed: f32) {
    if w < 2 || h < 2 || !(0.0..ARRIVAL_SECONDS).contains(&elapsed) { return; }
    let envelope = arrival_envelope(elapsed);
    if envelope <= 0.0 { return; }
    let r = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let band = (r + 9.0).ceil() as i32;
    let wf = w as f32;
    let hf = h as f32;
    let rotation = 0.35 * smooth_glow(elapsed / ARRIVAL_SECONDS);
    // Only visit the perimeter bands. The centre of the overlay is untouched.
    for y in 0..h {
        let full = y < band || y >= h - band;
        let side = band.min(w / 2);
        let count = if full { w } else { 2 * side };
        let yy = y as f32 + 0.5;
        let v = yy.min(hf - yy);
        for k in 0..count {
            let x = if full || k < side { k } else { w - side + k - side };
            let xx = x as f32 + 0.5;
            let u = xx.min(wf - xx);
            let depth = if u < r && v < r {
                r - (r - u).hypot(r - v)
            } else { u.min(v) };
            if !(0.0..9.0).contains(&depth) { continue; }
            // Radial angle in normalized monitor space: precisely one spectrum
            // regardless of screen aspect ratio, with a gradual clockwise drift.
            let angle = (yy / hf - 0.5).atan2(xx / wf - 0.5);
            let color = arrival_color(angle / std::f32::consts::TAU - rotation);
            let core = (-0.5 * ((depth - 1.0) / 0.9).powi(2)).exp();
            let halo = (-0.5 * ((depth - 1.0) / 3.0).powi(2)).exp()
                * (1.0 - smooth_glow((depth - 6.0) / 3.0));
            let alpha = envelope * (0.76 * core + 0.23 * halo);
            let index = (y as usize * w as usize + x as usize) * 4;
            let pixel = &mut pixels[index..index + 4];
            // Preserve the antialiased black corner mask (premultiplied BGRA).
            let contribution = alpha * (255.0 - f32::from(pixel[3]));
            for c in 0..3 {
                pixel[c] = (f32::from(pixel[c]) + color[c] * contribution / 255.0)
                    .round().clamp(0.0, 255.0) as u8;
            }
            pixel[3] = (f32::from(pixel[3]) + contribution).round().min(255.0) as u8;
        }
    }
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
    let mut next = old + (target - old) * (1.0 - (-dt / 0.045).exp());
    let settled = (target - next).abs() < 0.025;
    if settled {
        next = target;
    }
    SLIDER_RADIUS.with(|v| v.set(next));
    let dragging = DRAG.with(Cell::get);
    let due = true;
    if due || (!dragging && settled) {
        let rounded = next.round() as i32;
        let previous = RADIUS.with(|v| v.replace(rounded));
        ENABLED.with(|v| v.set(rounded > 0));
        if rounded < CORNER_RADIUS { AMBIENT_ENABLED.with(|v| v.set(false)); }
        else if previous < CORNER_RADIUS { AMBIENT_ENABLED.with(|v| v.set(true)); }
        let visual = if !dragging && settled { target_radius() } else { next };
        if DISPLAY_RADIUS.with(Cell::get) != visual { render_radius(visual); }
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
    if GLIDE_LAST.with(Cell::get).is_none() { GLIDE_LAST.with(|v| v.set(Some(std::time::Instant::now()))); }
    start_motion_clock(hwnd);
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
// Fluent-inspired settings tokens, independent of the desktop overlay palette.
#[derive(Clone, Copy, PartialEq, Eq)]
struct FluentTheme {
    dark: bool,
    high_contrast: bool,
    base: u32,
    surface: u32,
    stroke: u32,
    text: u32,
    secondary: u32,
    control: u32,
    hover: u32,
    pressed: u32,
    accent: u32,
    on_accent: u32,
    track: u32,
    zone: u32,
    thumb: u32,
}
const DARK_THEME: FluentTheme = FluentTheme {
    dark: true, high_contrast: false, base: 0x202020, surface: 0x292929,
    stroke: 0x3b3b3b, text: 0xf5f5f5, secondary: 0xbdbdbd,
    control: 0x343434, hover: 0x414141, pressed: 0x252525,
    accent: 0x70bdf0, on_accent: 0x102433, track: 0x777777,
    zone: 0x354c60, thumb: 0xf3f3f3,
};
const LIGHT_THEME: FluentTheme = FluentTheme {
    dark: false, high_contrast: false, base: 0xf3f3f3, surface: 0xfafafa,
    stroke: 0xd9d9d9, text: 0x202020, secondary: 0x555555,
    control: 0xffffff, hover: 0xededed, pressed: 0xe0e0e0,
    accent: 0x0067a6, on_accent: 0xffffff, track: 0x777777,
    zone: 0xd6e8f7, thumb: 0xffffff,
};
const FLUENT_REVEAL_TIMER: usize = 53;
const FLUENT_REVEAL_SECONDS: f32 = 1.800;
const FABRICATION_ENTER: f32 = 0.45;
const FABRICATION_EXIT: f32 = 0.55;
const FLUENT_RECONSTRUCTION_MAX_DIP: f32 = 12.0;
// Only values used by the normal settings renderer invalidate its cached
// target material. Moving controls remain live even during reconstruction.
#[derive(PartialEq, Eq)]
struct RevealTargetKey {
    theme: FluentTheme,
    mica: bool,
    radius: u32,
    slider: u32,
    guide: u8,
    enabled: bool,
    hover: i32,
    pressed: i32,
    drag: bool,
    ambient: bool,
    fusion: bool,
    tray: bool,
    caption: String,
}
impl RevealTargetKey {
    fn capture(radius: f32) -> Self {
        Self {
            theme: fluent_theme(), mica: FLUENT_MICA_ALPHA.with(Cell::get),
            radius: radius.to_bits(), slider: SLIDER_RADIUS.with(Cell::get).to_bits(),
            guide: (guide_opacity().clamp(0.,1.)*255.).round() as u8,
            enabled: ENABLED.with(Cell::get), hover: HOVER.with(Cell::get),
            pressed: PRESSED.with(Cell::get), drag: DRAG.with(Cell::get),
            ambient: AMBIENT_ENABLED.with(Cell::get), fusion: FUSION_ENABLED.with(Cell::get), tray: TRAY.with(Cell::get),
            caption: display_caption(),
        }
    }
}
struct FluentReveal {
    from: FluentTheme,
    started: std::time::Instant,
    snapshot: Vec<u8>,
    target: Vec<u8>,
    target_key: Option<RevealTargetKey>,
    dpi: u32,
    fine_timer: bool,
    blueprint: Vec<u8>,
    blueprint_solid: bool,
    blueprint_exit: bool,
    blueprint_dpi: u32,
    blueprint_trace: u32,
    blueprint_key: Option<RevealTargetKey>,
    width: i32,
    height: i32,
}
thread_local! {
    static FLUENT_THEME: Cell<FluentTheme> = const { Cell::new(DARK_THEME) };
    static FLUENT_MICA_ALPHA: Cell<bool> = const { Cell::new(false) };
    static FLUENT_THEME_READY: Cell<bool> = const { Cell::new(false) };
    static FLUENT_REVEAL: RefCell<Option<FluentReveal>> = const { RefCell::new(None) };
}
// Ephemeral client-only state. Never serialized, advertised or exposed to a menu.
const PRIVATE_VIEW_TIMER: usize = 54;
const PRIVATE_VIEW_IDLE: std::time::Duration = std::time::Duration::from_secs(60);
const TITLE_CLICK_GAP: std::time::Duration = std::time::Duration::from_millis(1500);
const PRIVATE_VIEW_SECONDS: f32 = 0.900;
#[derive(Clone, Copy)]
struct PrivateView {
    active: bool,
    last_input: Option<std::time::Instant>,
    last_click: Option<std::time::Instant>,
    clicks: u8,
    title_down: bool,
    menu_open: bool,
    last_mouse: Option<(i32, i32)>,
    transition: Option<(std::time::Instant, f32)>,
}
impl PrivateView {
    const fn new() -> Self {
        Self { active: false, last_input: None, last_click: None, clicks: 0,
            title_down: false, menu_open: false, last_mouse: None, transition: None }
    }
    fn trace(self, now: std::time::Instant) -> f32 {
        let target = if self.active { 1.0 } else { 0.0 };
        self.transition.map(|(start, from)| {
            let t = (now.saturating_duration_since(start).as_secs_f32() / PRIVATE_VIEW_SECONDS).clamp(0.,1.);
            from + (target-from)*t
        }).unwrap_or(target)
    }
    fn title_click(&mut self, now: std::time::Instant) -> bool {
        if self.last_click.map(|t| now.saturating_duration_since(t) > TITLE_CLICK_GAP).unwrap_or(true) {
            self.clicks = 0;
        }
        self.last_click = Some(now);
        self.clicks += 1;
        if self.clicks == 10 {
            self.clicks = 0;
            self.last_click = None;
            true
        } else { false }
    }
    fn expired(self, now: std::time::Instant) -> bool {
        self.active && self.last_input.map(|t| now.saturating_duration_since(t) >= PRIVATE_VIEW_IDLE).unwrap_or(false)
    }
}
thread_local! {
    static PRIVATE_VIEW: Cell<PrivateView> = const { Cell::new(PrivateView::new()) };
    static PRIVATE_DRAW: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}
fn title_region(x: i32, y: i32) -> bool {
    TITLE_REGION.contains(x,y)
}
fn private_view_visible() -> bool {
    PRIVATE_VIEW.with(|v| { let s = v.get(); s.active || s.transition.is_some() })
}
unsafe fn reset_private_view(hwnd: HWND) {
    KillTimer(hwnd, PRIVATE_VIEW_TIMER);
    PRIVATE_VIEW.with(|v| v.set(PrivateView::new()));
    PRIVATE_DRAW.with(|v| *v.borrow_mut() = Vec::new());
}
unsafe fn private_motion_allowed() -> bool {
    let mut animate = 0i32;
    arco_theme_spi(0x1042, 0, &mut animate as *mut _ as *mut c_void, 0) != 0 && animate != 0
}
unsafe fn set_private_view(hwnd: HWND, active: bool) {
    if fluent_theme().high_contrast || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        reset_private_view(hwnd);
        return;
    }
    stop_fluent_reveal(hwnd);
    let now = std::time::Instant::now();
    let motion = private_motion_allowed();
    PRIVATE_VIEW.with(|v| {
        let mut s = v.get();
        let from = s.trace(now);
        s.active = active;
        s.last_input = active.then_some(now);
        s.transition = if motion { Some((now, from)) } else { None };
        s.clicks = 0;
        s.last_click = None;
        v.set(s);
    });
    let interval = if motion { 16 } else { 1000 };
    if (!active && !motion) || SetTimer(hwnd, PRIVATE_VIEW_TIMER, interval, None) == 0 {
        reset_private_view(hwnd);
    }
    InvalidateRect(hwnd, ptr::null(), 0);
}
unsafe fn private_view_tick(hwnd: HWND) {
    if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        reset_private_view(hwnd);
        return;
    }
    let now = std::time::Instant::now();
    let mut s = PRIVATE_VIEW.with(Cell::get);
    if s.expired(now) && !s.menu_open && !DRAG.with(Cell::get) && PRESSED.with(Cell::get) == 0 {
        set_private_view(hwnd, false);
        return;
    }
    if let Some((start, _)) = s.transition {
        if now.saturating_duration_since(start).as_secs_f32() >= PRIVATE_VIEW_SECONDS {
            s.transition = None;
            PRIVATE_VIEW.with(|v| v.set(s));
            PRIVATE_DRAW.with(|v| *v.borrow_mut() = Vec::new());
            if !s.active || SetTimer(hwnd, PRIVATE_VIEW_TIMER, 1000, None) == 0 {
                reset_private_view(hwnd);
            }
        }
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}
fn private_activity(mouse: Option<(i32, i32)>) {
    PRIVATE_VIEW.with(|v| {
        let mut s = v.get();
        if s.active && (mouse.is_none() || mouse != s.last_mouse) {
            s.last_input = Some(std::time::Instant::now());
            if mouse.is_some() { s.last_mouse = mouse; }
            v.set(s);
        }
    });
}
fn private_title_down(x: i32, y: i32) {
    PRIVATE_VIEW.with(|v| {
        let mut s = v.get();
        s.title_down = title_region(x,y);
        if !s.title_down { s.clicks = 0; s.last_click = None; }
        v.set(s);
    });
}
unsafe fn private_title_up(hwnd: HWND, x: i32, y: i32) {
    let toggle = PRIVATE_VIEW.with(|v| {
        let mut s = v.get();
        let valid = s.title_down && title_region(x,y);
        s.title_down = false;
        let toggle = if valid { s.title_click(std::time::Instant::now()) }
            else { s.clicks = 0; s.last_click = None; false };
        v.set(s);
        toggle
    });
    if toggle { set_private_view(hwnd, !PRIVATE_VIEW.with(|v| v.get().active)); }
}

unsafe fn stop_fluent_reveal(hwnd: HWND) {
    KillTimer(hwnd, FLUENT_REVEAL_TIMER);
    if let Some(reveal) = FLUENT_REVEAL.with(|v| v.borrow_mut().take()) {
        if reveal.fine_timer { timeEndPeriod(1); }
    }
    polish::end_reveal_session();
}
unsafe fn start_fluent_reveal(hwnd: HWND, from: FluentTheme) {
    stop_fluent_reveal(hwnd);
    polish::begin_reveal_session();
    let fine_timer = timeBeginPeriod(1) == 0;
    FLUENT_REVEAL.with(|v| *v.borrow_mut() = Some(FluentReveal {
        from, started: std::time::Instant::now(), snapshot: Vec::new(),
        target: Vec::new(), target_key: None, dpi: 0, fine_timer,
        blueprint: Vec::new(), blueprint_solid: false, blueprint_exit: false,
        blueprint_dpi: 0, blueprint_trace: u32::MAX, blueprint_key: None,
        width: 0, height: 0,
    }));
    if SetTimer(hwnd, FLUENT_REVEAL_TIMER, 16, None) == 0 {
        stop_fluent_reveal(hwnd);
    }
}
unsafe fn fluent_reveal_tick(hwnd: HWND) {
    let done = FLUENT_REVEAL.with(|v| v.borrow().as_ref()
        .map(|r| r.started.elapsed().as_secs_f32() >= FLUENT_REVEAL_SECONDS).unwrap_or(true));
    if done || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        stop_fluent_reveal(hwnd);
    }
    InvalidateRect(hwnd, ptr::null(), 0);
}

// Seamless Reconstruction: dissolve into an aligned pixel grid, blend the
// two themes while the resolution is lowest, then restore the sharp image.
// Scale the maximum grid size with DPI so 12px means 12px at 100% scaling.
fn reconstruction_block(progress: f32, dpi: u32) -> usize {
    let t = progress.clamp(0.0, 1.0);
    let limit = (FLUENT_RECONSTRUCTION_MAX_DIP * dpi.max(96) as f32 / 96.0)
        .round().clamp(1.0, 96.0) as usize;
    let degradation = (std::f32::consts::PI * t).sin().max(0.0).powf(1.5);
    1 + (degradation * (limit - 1) as f32).round() as usize
}

fn reconstruction_blend(progress: f32) -> u32 {
    // Preserve the old material for the first 35%, and the new one for the
    // last 35%. Smoothly crossfade in the low-resolution middle section.
    (smooth_glow((progress - 0.35) / 0.30) * 256.0).round() as u32
}

// Both images contain premultiplied BGRA, including Mica alpha. Average the
// colors and alpha together, then fill each aligned tile. No per-frame
// allocations or additional temporary full-size images are needed.
fn composite_fluent_reconstruction(next: &mut [u8], old: &[u8],
    w: usize, h: usize, progress: f32, dpi: u32) {
    let Some(len) = w.checked_mul(h).and_then(|n| n.checked_mul(4)) else { return; };
    if len == 0 || next.len() != len || old.len() != len || progress >= 1.0 { return; }
    if progress <= 0.0 { next.copy_from_slice(old); return; }
    let block = reconstruction_block(progress, dpi);
    let blend = reconstruction_blend(progress);
    if block == 1 && blend == 0 { next.copy_from_slice(old); return; }
    if block == 1 && blend == 256 { return; }

    for y in (0..h).step_by(block) {
        let end_y = (y + block).min(h);
        for x in (0..w).step_by(block) {
            let end_x = (x + block).min(w);
            let count = ((end_x - x) * (end_y - y)) as u32;
            // Each grid cell is processed before overwriting it, so samples
            // never include pixels changed by an earlier cell.
            let mut from = [0u32; 4];
            let mut to = [0u32; 4];
            for yy in y..end_y {
                let start = (yy * w + x) * 4;
                let end = (yy * w + end_x) * 4;
                if blend != 256 {
                    for pixel in old[start..end].chunks_exact(4) {
                        for c in 0..4 { from[c] += u32::from(pixel[c]); }
                    }
                }
                if blend != 0 {
                    for pixel in next[start..end].chunks_exact(4) {
                        for c in 0..4 { to[c] += u32::from(pixel[c]); }
                    }
                }
            }
            let mut pixel = [0u8; 4];
            let denominator = count * 256;
            for c in 0..4 {
                // Max tile size is 96x96, so the weighted sum is safely u32.
                let weighted = from[c] * (256 - blend) + to[c] * blend;
                pixel[c] = ((weighted + denominator / 2) / denominator) as u8;
            }
            for yy in y..end_y {
                let start = (yy * w + x) * 4;
                let end = (yy * w + end_x) * 4;
                for output in next[start..end].chunks_exact_mut(4) {
                    output.copy_from_slice(&pixel);
                }
            }
        }
    }
}
// The blueprint is a transparent, freshly traced layer, not a screenshot.
// Material changes underneath it; the real target Mica alpha returns at exit.
fn fabrication_trace(progress: f32) -> f32 {
    if progress < FABRICATION_ENTER {
        (progress / FABRICATION_ENTER).clamp(0.0, 1.0)
    } else if progress > FABRICATION_EXIT {
        ((1.0 - progress) / (1.0 - FABRICATION_EXIT)).clamp(0.0, 1.0)
    } else { 1.0 }
}

fn fabrication_material(progress: f32) -> u32 {
    let span = if progress > FABRICATION_EXIT { 0.34 } else { 0.82 };
    (smooth_glow(fabrication_trace(progress)/span)*256.0).round() as u32
}

fn composite_fabrication(next: &mut [u8], old: &[u8], blueprint: &[u8],
    progress: f32) {
    if next.len() != old.len() || next.len() != blueprint.len() { return; }
    if progress <= 0.0 { next.copy_from_slice(old); return; }
    if progress >= 1.0 { return; }
    let material = fabrication_material(progress);
    let slate = [45u32, 35, 20, 255]; // Premultiplied BGRA, #14232d.
    let entering = progress <= FABRICATION_ENTER;
    let mut lut = [[0u8;256];4];
    for c in 0..4 {
        for (value,out) in lut[c].iter_mut().enumerate() {
            *out = ((value as u32*(256-material)+slate[c]*material+128)/256) as u8;
        }
    }
    for ((dst, from), ink) in next.chunks_exact_mut(4)
        .zip(old.chunks_exact(4)).zip(blueprint.chunks_exact(4)) {
        if ink[3] == 255 {
            dst.copy_from_slice(ink);
            continue;
        }
        let source = if entering { from } else { &*dst };
        let base = [lut[0][source[0] as usize], lut[1][source[1] as usize],
            lut[2][source[2] as usize], lut[3][source[3] as usize]];
        if ink[3] == 0 {
            dst.copy_from_slice(&base);
            continue;
        }
        let inv_alpha = 255-u32::from(ink[3]);
        for c in 0..4 {
            dst[c] = (u32::from(ink[c])+(u32::from(base[c])*inv_alpha+127)/255).min(255) as u8;
        }
    }
}

// Paint the transition directly. Do not render an entire normal frame and
// immediately cover it. Return false only when normal rendering is required.
unsafe fn paint_fluent_reveal(bits: *mut u8, w: i32, h: i32, dpi: u32) -> bool {
    FLUENT_REVEAL.with(|cell| {
        let mut state = cell.borrow_mut();
        let Some(r) = state.as_mut() else { return false; };
        let progress = r.started.elapsed().as_secs_f32() / FLUENT_REVEAL_SECONDS;
        if progress >= 1.0 { return false; }
        let len = w as usize * h as usize * 4;
        if r.width != w || r.height != h || r.dpi != dpi {
            r.snapshot.clear();
            r.target.clear();
            r.target_key = None;
            r.blueprint.clear();
            r.width = w;
            r.height = h;
            r.dpi = dpi;
        }
        let trace_value = fabrication_trace(progress);
        let trace = (trace_value * 256.0).round() as u32;
        let material = fabrication_material(progress);
        let solid = material == 256;
        let forward_exit = progress > FABRICATION_EXIT;
        let radius = if GLIDE_LAST.with(Cell::get).is_some() {
            SLIDER_RADIUS.with(Cell::get)
        } else { DISPLAY_RADIUS.with(Cell::get) };
        let blueprint_key=RevealTargetKey::capture(radius);
        if r.blueprint.len() != len || r.blueprint_dpi != dpi || r.blueprint_trace != trace
            || r.blueprint_solid != solid || r.blueprint_exit != forward_exit
            || r.blueprint_key.as_ref() != Some(&blueprint_key) {
            r.blueprint.resize(len, 0);
            if polish::draw_blueprint(r.blueprint.as_mut_ptr(), w, h, dpi, radius,
                trace as f32 / 256.0, false, solid, forward_exit) {
                r.blueprint_trace = trace;
                r.blueprint_exit = forward_exit;
                r.blueprint_solid = solid;
                r.blueprint_dpi = dpi;
                r.blueprint_key = Some(blueprint_key);
            } else {
                r.blueprint.clear();
            }
        }
        let next = std::slice::from_raw_parts_mut(bits, len);
        if solid && r.blueprint.len() == len {
            // A completely opaque schematic requires neither normal-theme
            // rendering nor per-pixel blending. Reuse its pixels at the hold.
            next.copy_from_slice(&r.blueprint);
            return true;
        }
        let fallback = r.blueprint.len() != len;
        let entering = progress <= FABRICATION_ENTER;
        if (entering || fallback) && r.snapshot.len() != len {
            r.snapshot.resize(len,0);
            if !polish::draw(r.snapshot.as_mut_ptr(),w,h,dpi,r.from,false) {
                r.snapshot.clear();
                return false;
            }
        }
        if !entering || fallback {
            let key = RevealTargetKey::capture(radius);
            if r.target.len() != len || r.target_key.as_ref() != Some(&key) {
                r.target.resize(len,0);
                if !polish::draw(r.target.as_mut_ptr(),w,h,dpi,key.theme,key.mica) {
                    r.target.clear();
                    r.target_key = None;
                    return false;
                }
                r.target_key = Some(key);
            }
            next.copy_from_slice(&r.target);
        }
        if fallback {
            composite_fluent_reconstruction(next, &r.snapshot,w as usize,h as usize,progress,dpi);
        } else {
            // During exit, the old image is irrelevant. A valid same-length
            // reference permits the compositor to use the cached target.
            let old = if entering { &r.snapshot } else { &r.target };
            composite_fabrication(next,old,&r.blueprint,progress);
        }
        true
    })
}
fn fluent_theme() -> FluentTheme { FLUENT_THEME.with(Cell::get) }
fn rgb_to_colorref(c: u32) -> u32 {
    ((c & 255) << 16) | (c & 0xff00) | ((c >> 16) & 255)
}
#[repr(C)]
struct ContrastState { size: u32, flags: u32, scheme: *mut u16 }
#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(key: *mut c_void, subkey: *const u16, value: *const u16,
        flags: u32, kind: *mut u32, data: *mut c_void, size: *mut u32) -> i32;
}
#[link(name = "user32")]
extern "system" {
    #[link_name = "SystemParametersInfoW"]
    fn arco_theme_spi(action: u32, param: u32, data: *mut c_void, flags: u32) -> i32;
    #[link_name = "GetSysColor"]
    fn arco_theme_color(index: i32) -> u32;
}
unsafe fn personalization_value(name: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    let result = RegGetValueW(
        (-2147483647isize) as *mut c_void, // HKEY_CURRENT_USER
        wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
        wide(name).as_ptr(), 0x10, ptr::null_mut(),
        &mut value as *mut _ as *mut c_void, &mut size,
    );
    (result == 0 && size == 4).then_some(value)
}
unsafe fn update_fluent_theme(hwnd: HWND) {
    let mut contrast = ContrastState { size: mem::size_of::<ContrastState>() as u32,
        flags: 0, scheme: ptr::null_mut() };
    let high = arco_theme_spi(0x0042, contrast.size, &mut contrast as *mut _ as *mut c_void, 0) != 0
        && contrast.flags & 1 != 0;
    let window = rgb_to_colorref(arco_theme_color(5)); // system window background
    let dark = personalization_value("AppsUseLightTheme")
        .map(|v| v == 0).unwrap_or(window & 255 < 128);
    let mut theme = if dark { DARK_THEME } else { LIGHT_THEME };
    if high {
        let color = |index| rgb_to_colorref(arco_theme_color(index));
        theme = FluentTheme {
            dark: window & 255 < 128, high_contrast: true,
            base: window, surface: window, stroke: color(8), text: color(8),
            secondary: color(8), control: window, hover: window,
            pressed: window, accent: color(13), on_accent: color(14),
            track: color(8), zone: window, thumb: window,
        };
    }
    let previous = FLUENT_THEME.with(|v| v.replace(theme));
    let ready = FLUENT_THEME_READY.with(|v| v.replace(true));
    let animations_allowed = private_motion_allowed();
    if high {
        reset_private_view(hwnd);
    } else if !animations_allowed && private_view_visible() {
        let mut s = PRIVATE_VIEW.with(Cell::get);
        s.transition = None;
        PRIVATE_VIEW.with(|v| v.set(s));
        PRIVATE_DRAW.with(|v| *v.borrow_mut() = Vec::new());
        if !s.active || SetTimer(hwnd, PRIVATE_VIEW_TIMER, 1000, None) == 0 {
            reset_private_view(hwnd);
        }
    }
    if !animations_allowed || high || previous.high_contrast != theme.high_contrast || private_view_visible() {
        stop_fluent_reveal(hwnd);
    } else if ready && previous.dark != theme.dark && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
        start_fluent_reveal(hwnd, previous);
    }
    let transparency = personalization_value("EnableTransparency").unwrap_or(1) != 0;
    let dark_mode: i32 = (theme.dark && !high) as i32;
    let rounded: i32 = 2;
    DwmSetWindowAttribute(hwnd, 20, &dark_mode as *const _ as *const c_void, 4);
    DwmSetWindowAttribute(hwnd, 33, &rounded as *const _ as *const c_void, 4);
    // Windows 11 22H2+ supports the documented system backdrop attribute.
    let backdrop: i32 = if transparency && !high { 2 } else { 1 };
    let backdrop_ok = DwmSetWindowAttribute(hwnd, 38, &backdrop as *const _ as *const c_void, 4) >= 0;
    // 24H2+ supports premultiplied redirection alpha. On older builds the
    // client is deliberately solid, with native Mica still requested for the frame.
    let alpha: i32 = (backdrop == 2 && backdrop_ok) as i32;
    let alpha_ok = DwmSetWindowAttribute(hwnd, 39, &alpha as *const _ as *const c_void, 4) >= 0;
    FLUENT_MICA_ALPHA.with(|v| v.set(alpha != 0 && alpha_ok));
    InvalidateRect(hwnd, ptr::null(), 0);
}
unsafe fn disable_fluent_alpha(hwnd: HWND) {
    let off: i32 = 0;
    DwmSetWindowAttribute(hwnd, 39, &off as *const _ as *const c_void, 4);
    FLUENT_MICA_ALPHA.with(|v| v.set(false));
}

// Arco Design Foundations. All coordinates below are logical 96-DPI DIPs.
// Physical desktop overlay radii are still controlled by the existing model.
mod design {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct DipRect {
        pub x: i32, pub y: i32, pub w: i32, pub h: i32,
    }
    impl DipRect {
        pub const fn new(x:i32,y:i32,w:i32,h:i32) -> Self { Self { x,y,w,h } }
        pub const fn right(self) -> i32 { self.x+self.w }
        pub const fn bottom(self) -> i32 { self.y+self.h }
        pub const fn cx(self) -> i32 { self.x+self.w/2 }
        pub const fn inset(self,n:i32) -> Self {
            Self::new(self.x+n,self.y+n,self.w-2*n,self.h-2*n)
        }
        pub const fn contains(self,x:i32,y:i32) -> bool {
            x>=self.x && x<self.right() && y>=self.y && y<self.bottom()
        }
    }
    pub const S4:i32=4;
    pub const S8:i32=8;
    pub const S12:i32=12;
    pub const S16:i32=16;
    pub const S24:i32=24;
    pub const S32:i32=32;
    pub const SETTINGS_WIDTH:i32=900;
    pub const SETTINGS_HEIGHT:i32=566;
    pub const MARGIN:i32=S24;
    pub const COLUMN_GAP:i32=S24;
    pub const CARD_GAP:i32=S12;
    pub const CARD_PADDING:i32=S16;
    pub const CARD_RADIUS:i32=S8;
    pub const CONTROL_RADIUS:i32=S4;
    pub const STROKE:i32=1;
    pub const TITLE_Y:i32=10; // Optical, not structural, alignment.
    pub const SECTION_Y:i32=44;
    pub const DISPLAY_LABEL:&str="Display";
    pub const APPEARANCE_LABEL:&str="Appearance";
    pub const POWER_LABEL:&str="Rounded corners";
    pub const POWER_DESCRIPTION:&str="Soften the edges of this display";
    pub const RADIUS_LABEL:&str="Corner radius";
    pub const RADIUS_DESCRIPTION:&str="Adjust the corner curvature";
    pub const AMBIENT_LABEL:&str="Ambient Awareness";
    pub const AMBIENT_DESCRIPTION:&str="Show device and connection activity";
    pub const FUSION_LABEL:&str="Privacy Fusion";
    pub const FUSION_DESCRIPTION:&str="Voice pulse and privacy fusion";
    pub const PREVIEW_LABEL:&str="Live display preview";
    pub const RESET_LABEL:&str="Restore default";
    pub const GUIDE_LABELS:[&str;4]=["Microphone","Camera","Battery / power","Connectivity"];
    pub const TITLE_SIZE:f32=28.;
    pub const SECTION_SIZE:f32=14.;
    pub const HEADING_SIZE:f32=16.;
    pub const BODY_SIZE:f32=14.;
    pub const CAPTION_SIZE:f32=12.;
    pub const TITLE_REGION:DipRect=DipRect::new(MARGIN,TITLE_Y,76,33);
    pub const TOP:i32=SECTION_Y+S32;
    pub const PREVIEW_WIDTH:i32=420;
    pub const CONTROL_X:i32=MARGIN+PREVIEW_WIDTH+COLUMN_GAP;
    pub const CONTROL_WIDTH:i32=SETTINGS_WIDTH-MARGIN-CONTROL_X;
    pub const POWER_CARD:DipRect=DipRect::new(CONTROL_X,TOP,CONTROL_WIDTH,72);
    pub const RADIUS_CARD:DipRect=DipRect::new(CONTROL_X,POWER_CARD.bottom()+CARD_GAP,CONTROL_WIDTH,140);
    pub const AMBIENT_CARD:DipRect=DipRect::new(CONTROL_X,RADIUS_CARD.bottom()+CARD_GAP,CONTROL_WIDTH,64);
    pub const FUSION_CARD:DipRect=DipRect::new(CONTROL_X,AMBIENT_CARD.bottom()+CARD_GAP,CONTROL_WIDTH,64);
    pub const RESET_CARD:DipRect=DipRect::new(CONTROL_X,FUSION_CARD.bottom()+CARD_GAP,CONTROL_WIDTH,52);
    pub const DISPLAY_CARD:DipRect=DipRect::new(MARGIN,TOP,PREVIEW_WIDTH,RESET_CARD.bottom()-TOP);
    pub const CARDS:[DipRect;6]=[DISPLAY_CARD,POWER_CARD,RADIUS_CARD,AMBIENT_CARD,FUSION_CARD,RESET_CARD];
    pub const SELECTOR:DipRect=DipRect::new(DISPLAY_CARD.x+CARD_PADDING,TOP+S12,
        DISPLAY_CARD.w-2*CARD_PADDING,S32);
    pub const PANEL_X:i32=CONTROL_X+CARD_PADDING;
    pub const SLIDER_END:i32=POWER_CARD.right()-CARD_PADDING;
    pub const SLIDER_WIDTH:i32=SLIDER_END-PANEL_X;
    pub const TRACK_Y:i32=RADIUS_CARD.y+84;
    pub const TRACK_H:i32=S4;
    pub const ZONE_OUTSET:i32=5;
    pub const ZONE_H:i32=TRACK_H+2*ZONE_OUTSET;
    pub const ZONE_RADIUS:i32=3;
    pub const TICK_OFFSET:i32=S12;
    pub const TICK_SHORT:i32=S4;
    pub const TICK_LONG:i32=7;
    pub const THUMB_DIA:i32=20;
    pub const THUMB_INNER:i32=THUMB_DIA-2*STROKE;
    pub const SWITCH_W:i32=42;
    pub const SWITCH_H:i32=22;
    pub const SWITCH_KNOB:i32=S16;
    pub const SWITCH_INSET:i32=(SWITCH_H-SWITCH_KNOB)/2;
    pub const VALUE_FIELD:DipRect=DipRect::new(SLIDER_END-62,RADIUS_CARD.y+S12,62,28);
    pub const RESET_BUTTON:DipRect=DipRect::new(PANEL_X,RESET_CARD.y+(RESET_CARD.h-S32)/2,156,S32);
    pub const RESET_ICON_X:i32=11;
    pub const RESET_ICON_Y:i32=8;
    pub const RESET_ICON_DIA:f32=13.;
    pub const RESET_ICON_START:f32=205.;
    pub const RESET_ICON_SWEEP:f32=285.;
    pub const RESET_TEXT_X:i32=31;
    pub const RESET_TEXT_Y:i32=7;
    pub fn reset_arrow_lines() -> [(f32,f32,f32,f32);2] {
        let x=(RESET_BUTTON.x+RESET_ICON_X) as f32;
        let y=(RESET_BUTTON.y+13) as f32;
        [(x,y,x,y-6.),(x,y,x+6.,y)]
    }
    pub const RESET_HIT:DipRect=DipRect::new(RESET_BUTTON.x,RESET_BUTTON.y-S4,RESET_BUTTON.w,RESET_BUTTON.h+S4);
    pub const SLIDER_HIT:DipRect=DipRect::new(PANEL_X-S8,TRACK_Y-14,SLIDER_WIDTH+2*S8,33);
    pub const FOOTER_Y:i32=RESET_CARD.bottom()+S12;
    pub const FOOTER_TEXT_Y:i32=FOOTER_Y+S12;
    pub const BEZEL:i32=2;
    pub const BODY_RADIUS:i32=3;
    pub const SCREEN_MIN_RADIUS:f32=1.;
    pub const STAND_RADIUS:i32=2;
    pub const SCREEN_W_I:i32=362;
    pub const SCREEN_H_I:i32=205;
    pub const BODY:DipRect=DipRect::new(DISPLAY_CARD.cx()-SCREEN_W_I/2-BEZEL,
        SELECTOR.bottom()+S16,SCREEN_W_I+2*BEZEL,SCREEN_H_I+2*BEZEL);
    pub const SCREEN:DipRect=BODY.inset(BEZEL);
    pub const STEM:DipRect=DipRect::new(DISPLAY_CARD.cx()-15,SCREEN.bottom(),30,34);
    pub const STAND:DipRect=DipRect::new(DISPLAY_CARD.cx()-79,STEM.bottom(),158,5);
    pub const SCREEN_X:f32=SCREEN.x as f32;
    pub const SCREEN_Y:f32=SCREEN.y as f32;
    pub const SCREEN_W:f32=SCREEN.w as f32;
    pub const SCREEN_H:f32=SCREEN.h as f32;
    pub const fn switch_box(card:DipRect) -> DipRect {
        DipRect::new(SLIDER_END-SWITCH_W,card.y+(card.h-SWITCH_H)/2,SWITCH_W,SWITCH_H)
    }
    pub const fn switch_knob(switch:DipRect,active:bool) -> DipRect {
        DipRect::new(if active {switch.right()-SWITCH_INSET-SWITCH_KNOB} else {switch.x+SWITCH_INSET},
            switch.y+SWITCH_INSET,SWITCH_KNOB,SWITCH_KNOB)
    }
    pub fn thumb_core(drag:bool,hover:bool) -> f32 {
        if drag { 10. } else if hover { 14. } else { 12. }
    }
}
use design::*;
const PREVIEW_BEZEL: u32 = 0x090b0e;

fn display_selector_text() -> String {
    let caption=display_caption();
    let caption=caption.trim_end_matches('▾').trim_end();
    if caption.chars().count()>39 {
        format!("{}…",caption.chars().take(38).collect::<String>())
    } else { caption.to_owned() }
}
fn radius_value_text() -> String {
    format!("{} px",SLIDER_RADIUS.with(Cell::get).round() as i32)
}
fn settings_status_text(enabled:bool) -> &'static str {
    if enabled { "Active" } else { "Disabled" }
}
fn settings_close_text() -> &'static str {
    if TRAY.with(Cell::get) { "Close to keep running" } else { "Close to exit" }
}

fn slider_position(radius: f32) -> f32 {
    PANEL_X as f32 + radius * SLIDER_WIDTH as f32 / 35.0
}

fn hit(x: i32, y: i32) -> i32 {
    if POWER_CARD.contains(x,y) { 3 }
    else if SELECTOR.contains(x,y) { 13 }
    else if AMBIENT_CARD.contains(x,y) { 12 }
    else if FUSION_CARD.contains(x,y) { 14 }
    else if RESET_HIT.contains(x,y) { 4 }
    else if SLIDER_HIT.contains(x,y) { 6 }
    else { 0 }
}
unsafe fn activate(id: i32) {
    match id {
        13 => { display_menu(SETTINGS.with(Cell::get)); private_activity(None); },
        3 => toggle_overlay(),
        4 => restore_default(),
        14 => toggle_privacy_fusion(SETTINGS.with(Cell::get)),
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
        SESSION_CHANGE_MSG => {
            match wp {
                SESSION_UNLOCK => begin_arrival(hwnd),
                SESSION_LOCK => cancel_arrival(hwnd, true),
                _ => {}
            }
            0
        }
        WM_TIMER if wp == ARRIVAL_TIMER => {
            arrival_tick(hwnd);
            0
        }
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
        MOTION_MSG => {
            if MOTION_CLOCK.with(|c| c.borrow().is_none()) { return 0; }
            let before = DISPLAY_RADIUS.with(Cell::get);
            if GLIDE_LAST.with(Cell::get).is_some() { glide_tick(hwnd); }
            if before == DISPLAY_RADIUS.with(Cell::get) { radius_guide_tick(hwnd); }
            if PRIVACY_DIRTY.with(Cell::get) || fusion_needs_frame() { repaint_displays(false, true); PRIVACY_DIRTY.with(|v| v.set(privacy_animating())); }
            if GLIDE_LAST.with(Cell::get).is_none() && RADIUS_GUIDE.with(Cell::get).is_none() && !privacy_animating() && !fusion_needs_frame() { stop_motion_clock(); }
            else { MOTION_CLOCK.with(|c| { if let Some(clock) = c.borrow().as_ref() { clock.pending.store(false, std::sync::atomic::Ordering::Release); } }); }
            0
        }
        WM_TIMER if wp == RADIUS_GUIDE_TIMER => {
            radius_guide_tick(hwnd);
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
        WM_TIMER if wp == PRIVATE_VIEW_TIMER => {
            private_view_tick(hwnd);
            0
        }
        WM_SHOWWINDOW if wp == 0 => {
            stop_fluent_reveal(hwnd);
            reset_private_view(hwnd);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SIZE if wp == SIZE_MINIMIZED as usize => {
            stop_fluent_reveal(hwnd);
            reset_private_view(hwnd);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_TIMER if wp == FLUENT_REVEAL_TIMER => {
            fluent_reveal_tick(hwnd);
            0
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE | 0x031E => {
            read_fusion_motion_preference();
            repaint_displays(false,true);
            update_fluent_theme(hwnd);
            DefWindowProcW(hwnd, msg, wp, lp)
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
            private_activity(None);
            private_title_down(x, y);
            let id = hit(x, y);
            HOVER.with(|v| v.set(id));
            if id == 6 {
                stop_glide(hwnd);
                KillTimer(hwnd, ANIMATION_TIMER);
                ANIMATION.with(|v| v.set(None));
                SLIDER_ANIMATION.with(|v| v.set(None));
                CORNER_BURST.with(|v| v.set(None));
                DRAG.with(|v| v.set(true));
                begin_radius_guide(hwnd);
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
            private_activity(Some((x,y)));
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
            private_activity(None);
            private_title_up(hwnd, x, y);
            let id = hit(x, y);
            let p = PRESSED.with(|v| v.replace(0));
            if DRAG.with(|d| d.replace(false)) {
                slider_at(x);
                release_radius_guide(hwnd);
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
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            PRIVATE_VIEW.with(|v| { let mut s = v.get(); s.title_down = false; s.clicks = 0; s.last_click = None; v.set(s); });
            PRESSED.with(|v| v.set(0));
            if DRAG.with(|d| d.replace(false)) {
                release_radius_guide(hwnd);
                release_glide(hwnd);
            }
            refresh_ui();
            0
        }
        WM_ENTERMENULOOP => {
            PRIVATE_VIEW.with(|v| { let mut s = v.get(); s.menu_open = true; v.set(s); });
            private_activity(None);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_EXITMENULOOP => {
            PRIVATE_VIEW.with(|v| { let mut s = v.get(); s.menu_open = false; v.set(s); });
            private_activity(None);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_KEYDOWN => {
            private_activity(None);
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
        WM_COMMAND if wp & 0xffff == 216 => {
            toggle_privacy_fusion(hwnd);
            0
        }
        WM_COMMAND if wp & 0xffff == 215 => {
            begin_arrival(hwnd);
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
            reset_private_view(hwnd);
            if TRAY.with(Cell::get) {
                ShowWindow(hwnd, SW_HIDE);
            } else {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            cancel_arrival(hwnd, false);
            if ARRIVAL_REGISTERED.with(|r| r.replace(false)) {
                WTSUnRegisterSessionNotification(hwnd);
            }
            stop_motion_clock();
            stop_fluent_reveal(hwnd);
            KillTimer(hwnd, RADIUS_GUIDE_TIMER);
            reset_private_view(hwnd);
            RADIUS_GUIDE.with(|v| v.set(None));
            stop_glide(hwnd);
            KillTimer(hwnd, ZORDER_TIMER);
            ZORDER_PENDING.with(|p| p.set(false));
            KillTimer(hwnd, DISPLAY_REFRESH_TIMER);
            KillTimer(hwnd, NETWORK_TIMER);
            KillTimer(hwnd, CAMERA_TIMER);
            stop_microphone_meter();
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
        start_motion_clock(hwnd);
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
    let theme = fluent_theme();
    let bg = CreateSolidBrush(rgb_to_colorref(theme.base));
    FillRect(dc, &rect, bg);
    DeleteObject(bg);
    let dpi = window_dpi(hwnd);
    SetMapMode(dc, MM_ANISOTROPIC);
    SetWindowExtEx(dc, 96, 96, ptr::null_mut());
    SetViewportExtEx(dc, dpi as i32, dpi as i32, ptr::null_mut());
    let enabled = ENABLED.with(Cell::get);
    let (w,h)=(SCREEN.w,SCREEN.h);
    let mut pixels = vec![0u32; (w * h) as usize];
    let rad = DISPLAY_RADIUS.with(Cell::get);
    for y in 0..h {
        for x in 0..w {
            let center_x = x as f32 + 0.5;
            let center_y = y as f32 + 0.5;
            let index = (y * w + x) as usize;
            pixels[index] =
                if !is_inside_rounded_rect(center_x, center_y, w, h, SCREEN_MIN_RADIUS) {
                    PREVIEW_BEZEL
                } else if !is_inside_rounded_rect(center_x, center_y, w, h, rad.max(SCREEN_MIN_RADIUS)) {
                    0x050505
                } else {
                    preview_color(x, y, y as f32 / (h-1) as f32)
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
    for b in CARDS {
        shape(dc,b.x,b.y,b.w,b.h,2*CARD_RADIUS,rgb_to_colorref(theme.surface));
    }
    for (b,r,c) in [(STEM,STAND_RADIUS,0x433a33),(STAND,STAND_RADIUS,0x554941),(BODY,BODY_RADIUS,0x433a33),(BODY.inset(STROKE),BODY_RADIUS-STROKE,0x0e0b09)] {
        shape(dc,b.x,b.y,b.w,b.h,2*r,c);
    }
    StretchDIBits(
        dc,
        SCREEN.x,
        SCREEN.y,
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
                SCREEN.x + c
            } else {
                SCREEN.right()-1-c
            };
            let y = if i < 2 {
                SCREEN.y + c
            } else {
                SCREEN.bottom()-1-c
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
    words(dc,MARGIN,TITLE_Y,"Arco",TITLE_SIZE as i32,600,rgb_to_colorref(theme.text));
    words(dc,MARGIN,SECTION_Y,"Display",SECTION_SIZE as i32,400,rgb_to_colorref(theme.secondary));
    words(dc,CONTROL_X,SECTION_Y,"Appearance",SECTION_SIZE as i32,400,rgb_to_colorref(theme.secondary));
    shape(dc,SELECTOR.x,SELECTOR.y,SELECTOR.w,SELECTOR.h,2*CONTROL_RADIUS,rgb_to_colorref(theme.control));
    words(dc,SELECTOR.x+10,SELECTOR.y+8,&display_caption(),BODY_SIZE as i32,500,rgb_to_colorref(theme.accent));
    words(dc,PANEL_X,POWER_CARD.y+S12,"Rounded corners",HEADING_SIZE as i32,500,rgb_to_colorref(theme.text));
    words(dc,PANEL_X,RADIUS_CARD.y+S12,"Corner radius",HEADING_SIZE as i32,500,rgb_to_colorref(theme.text));
    shape(dc,VALUE_FIELD.x,VALUE_FIELD.y,VALUE_FIELD.w,VALUE_FIELD.h,2*CONTROL_RADIUS,rgb_to_colorref(theme.control));
    words(dc,VALUE_FIELD.x+S8,VALUE_FIELD.y+5,&format!("{} px",SLIDER_RADIUS.with(Cell::get).round() as i32),BODY_SIZE as i32,500,rgb_to_colorref(theme.text));
    let position = slider_position(SLIDER_RADIUS.with(Cell::get)).round() as i32;
    let zone = slider_position(AMBIENT_MIN_RADIUS).round() as i32;
    shape(dc,PANEL_X,TRACK_Y,SLIDER_WIDTH,TRACK_H,TRACK_H,rgb_to_colorref(theme.track));
    shape(
        dc,
        zone,
        TRACK_Y,
        SLIDER_END - zone,
        TRACK_H,
        TRACK_H,
        if enabled { rgb_to_colorref(theme.accent) } else { rgb_to_colorref(theme.zone) },
    );
    shape(
        dc,
        zone,
        TRACK_Y - 4,
        2,
        14,
        0,
        if enabled { rgb_to_colorref(theme.accent) } else { rgb_to_colorref(theme.track) },
    );
    words(
        dc,
        zone + 7,
        TRACK_Y - 26,
        "Ambient zone",
        12,
        400,
        if enabled { rgb_to_colorref(theme.accent) } else { rgb_to_colorref(theme.secondary) },
    );
    shape(dc,position-THUMB_DIA/2,TRACK_Y+TRACK_H/2-THUMB_DIA/2,THUMB_DIA,THUMB_DIA,THUMB_DIA,rgb_to_colorref(theme.thumb));
    words(dc,PANEL_X,TRACK_Y+19,"0 px",CAPTION_SIZE as i32,400,rgb_to_colorref(theme.secondary));
    let align = SetTextAlign(dc, 2);
    words(dc,SLIDER_END,TRACK_Y+19,"35 px",CAPTION_SIZE as i32,400,rgb_to_colorref(theme.secondary));
    SetTextAlign(dc, align);
    words(dc,PANEL_X,AMBIENT_CARD.y+S12,"Ambient Awareness",HEADING_SIZE as i32,500,rgb_to_colorref(theme.text));
    words(dc,PANEL_X,FUSION_CARD.y+S12,FUSION_LABEL,HEADING_SIZE as i32,500,rgb_to_colorref(theme.text));
    words(dc,PANEL_X,FUSION_CARD.y+S12+S24,FUSION_DESCRIPTION,BODY_SIZE as i32,400,rgb_to_colorref(theme.secondary));
    for (b,active) in [(POWER_CARD,enabled),(AMBIENT_CARD,AMBIENT_ENABLED.with(Cell::get)),(FUSION_CARD,FUSION_ENABLED.with(Cell::get))] {
        let sw=switch_box(b);
        let knob=switch_knob(sw,active);
        shape(dc,sw.x,sw.y,sw.w,sw.h,SWITCH_H,rgb_to_colorref(if active {theme.accent} else {theme.track}));
        shape(dc,knob.x,knob.y,knob.w,knob.h,SWITCH_KNOB,rgb_to_colorref(theme.thumb));
    }
    shape(dc,RESET_BUTTON.x,RESET_BUTTON.y,RESET_BUTTON.w,RESET_BUTTON.h,2*CONTROL_RADIUS,rgb_to_colorref(theme.control));
    words(dc,RESET_BUTTON.x+S12,RESET_BUTTON.y+7,"Restore default",BODY_SIZE as i32,400,
        rgb_to_colorref(if HOVER.with(Cell::get)==4 {theme.text} else {theme.accent}));
    words(dc,MARGIN,FOOTER_TEXT_Y,APP_VERSION,CAPTION_SIZE as i32,400,rgb_to_colorref(theme.secondary));
    let align = SetTextAlign(dc, 2);
    words(
        dc,
        SLIDER_END,
        FOOTER_TEXT_Y,
        "Close to keep running",
        12,
        400,
        rgb_to_colorref(theme.secondary),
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
        fn GdipCreateBitmapFromScan0(w: i32, h: i32, stride: i32, format: i32,
            scan: *mut u8, bitmap: *mut P) -> i32;
        fn GdipGetImageGraphicsContext(image: P, g: *mut P) -> i32;
        fn GdipDisposeImage(image: P) -> i32;
        fn GdipDrawLine(g: P, pen: P, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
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
        fn GdipDrawPath(g: P, pen: P, p: P) -> i32;
        fn GdipFillRectangle(g: P, b: P, x: f32, y: f32, w: f32, h: f32) -> i32;
        fn GdipCreateFontFamilyFromName(name: *const u16, collection: P, f: *mut P) -> i32;
        fn GdipDeleteFontFamily(f: P) -> i32;
        fn GdipCreateFont(f: P, size: f32, style: i32, unit: i32, font: *mut P) -> i32;
        fn GdipDeleteFont(font: P) -> i32;
        fn GdipCreateStringFormat(attributes: i32, language: u16, format: *mut P) -> i32;
        fn GdipSetStringFormatAlign(format: P, align: i32) -> i32;
        fn GdipDeleteStringFormat(format: P) -> i32;
        fn GdipSaveGraphics(g: P, state: *mut u32) -> i32;
        fn GdipRestoreGraphics(g: P, state: u32) -> i32;
        fn GdipSetClipRect(g: P, x: f32, y: f32, w: f32, h: f32, mode: i32) -> i32;
        fn GdipMeasureString(g: P, text: *const u16, len: i32, font: P, rect: *const R,
            format: P, bounds: *mut R, fitted: *mut i32, lines: *mut i32) -> i32;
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
    thread_local! {
        static REVEAL_GDI_TOKEN: Cell<usize> = const { Cell::new(0) };
    }
    unsafe fn startup_token() -> Option<usize> {
        let mut token = 0;
        (GdiplusStartup(&mut token, &Startup { version: 1, callback: ptr::null_mut(),
            background: 0, codecs: 0 }, ptr::null_mut()) == 0).then_some(token)
    }
    pub(super) unsafe fn begin_reveal_session() {
        REVEAL_GDI_TOKEN.with(|v| {
            if v.get() == 0 { if let Some(token) = startup_token() { v.set(token); } }
        });
    }
    pub(super) unsafe fn end_reveal_session() {
        let token = REVEAL_GDI_TOKEN.with(|v| v.replace(0));
        if token != 0 { GdiplusShutdown(token); }
    }
    struct GdiLease(usize);
    impl GdiLease {
        unsafe fn acquire() -> Option<Self> {
            if REVEAL_GDI_TOKEN.with(Cell::get) != 0 { Some(Self(0)) }
            else { startup_token().map(Self) }
        }
    }
    impl Drop for GdiLease {
        fn drop(&mut self) {
            if self.0 != 0 { unsafe { GdiplusShutdown(self.0); } }
        }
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
        fill(g, x, y, w, h, r, 0xff000000 | color);
    }
    unsafe fn fill(g: P, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
        if w <= 0. || h <= 0. { return; }
        let mut b = ptr::null_mut();
        if GdipCreateSolidFill(color, &mut b) != 0 {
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
                        x: if i%2==0 {SCREEN_X+25.} else {SCREEN_X+SCREEN_W-193.},
                        y: if i<2 {SCREEN_Y+22.} else {SCREEN_Y+SCREEN_H-42.},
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
        type_text(g, f, x, y, t, size, color, 0);
    }
    unsafe fn heading(g: P, f: P, x: f32, y: f32, t: &str, size: f32, color: u32) {
        type_text(g, f, x, y, t, size, color, 1);
    }
    unsafe fn type_text(g: P, f: P, x: f32, y: f32, t: &str, size: f32, color: u32, style: i32) {
        let mut font = ptr::null_mut();
        let mut b = ptr::null_mut();
        if GdipCreateFont(f, size, style, 2, &mut font) != 0
            && GdipCreateFont(f, size, 0, 2, &mut font) != 0 {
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
    unsafe fn card(g: P, t: FluentTheme, mica: bool, x: f32, y: f32, w: f32, h: f32) {
        let mica = mica && !t.high_contrast;
        fill(g, x, y, w, h, CARD_RADIUS as f32, (if mica { 0x50000000 } else { 0xff000000 }) | t.stroke);
        // Opaque inset on fallback; gently tinted inner surface on Mica.
        fill(g, x + STROKE as f32, y + STROKE as f32, w - 2.*STROKE as f32, h - 2.*STROKE as f32, (CARD_RADIUS-STROKE) as f32,
            (if mica { 0xc8000000 } else { 0xff000000 }) | t.surface);
    }
    unsafe fn rect_box(g:P,b:DipRect,r:i32,color:u32) {
        rect(g,b.x as f32,b.y as f32,b.w as f32,b.h as f32,r as f32,color);
    }
    unsafe fn monitor_chassis(g: P, t: FluentTheme) {
        let metal = if t.dark { 0x535960 } else { 0x777e85 };
        rect_box(g,STEM,STAND_RADIUS,metal);
        rect_box(g,STAND,STAND_RADIUS,metal);
        rect_box(g,BODY,BODY_RADIUS,if t.dark { 0x60666d } else { 0x42474c });
        rect_box(g,BODY.inset(STROKE),BODY_RADIUS-STROKE,0x15171a);
    }

    unsafe fn line(g: P, color: u32, x1: f32, y1: f32, x2: f32, y2: f32) {
        let mut pen = ptr::null_mut();
        if GdipCreatePen1(0xff000000 | color, 1.5, 2, &mut pen) == 0 {
            GdipDrawLine(g, pen, x1, y1, x2, y2);
            GdipDeletePen(pen);
        }
    }
    fn control_fill(t: FluentTheme, id: i32) -> u32 {
        if PRESSED.with(Cell::get) == id { t.pressed }
        else if HOVER.with(Cell::get) == id { t.hover }
        else { t.control }
    }
    unsafe fn control(g: P, t: FluentTheme, id: i32, x: f32, y: f32, w: f32, h: f32) {
        rect(g, x, y, w, h, CONTROL_RADIUS as f32, t.stroke);
        rect(g, x + STROKE as f32, y + STROKE as f32, w - 2.*STROKE as f32, h - 2.*STROKE as f32,
            (CONTROL_RADIUS-STROKE) as f32, control_fill(t, id));
    }
    unsafe fn control_box(g:P,t:FluentTheme,id:i32,b:DipRect) {
        control(g,t,id,b.x as f32,b.y as f32,b.w as f32,b.h as f32);
    }
    unsafe fn outline_box(g:P,pen:P,b:DipRect,r:i32) {
        drawing_outline(g,pen,b.x as f32,b.y as f32,b.w as f32,b.h as f32,r as f32);
    }
    unsafe fn component_heading(g:P,f:P,b:DipRect,label:&str,t:FluentTheme) {
        heading(g,f,(b.x+CARD_PADDING) as f32,(b.y+S12) as f32,label,HEADING_SIZE,t.text);
    }
    unsafe fn component_body(g:P,f:P,b:DipRect,label:&str,t:FluentTheme) {
        text(g,f,(b.x+CARD_PADDING) as f32,(b.y+S12+S24) as f32,label,BODY_SIZE,t.secondary);
    }
    // Dimensional Fabrication: a 96-DPI drawing in the same client coordinate
    // space as the real settings renderer. Measurements are UI DIPs, not
    // hardware dimensions. The native overlay radius remains a pixel setting.
    const DRAWING_INK: u32 = 0x8ec7df;
    const DRAWING_DETAIL: u32 = 0x537c92;
    const DRAWING_GRID: u32 = 0x203542;

    thread_local! {
        static DRAWING_TRACE: Cell<f32> = const { Cell::new(1.0) };
        static DRAWING_FORWARD_EXIT: Cell<bool> = const { Cell::new(false) };
    }
    // In the ordinary theme transition the pen advances, then its tail
    // follows in the same direction. The exit order matches the entry order.
    // Complete the strokes before the final material fade.
    pub(super) fn stroke_stage(trace: f32, start: f32, end: f32, forward_exit: bool) -> f32 {
        if forward_exit {
            1.0 - smooth_glow((1.0-trace-start*0.78)/((end-start)*0.78))
        } else {
            smooth_glow((trace-start)/(end-start))
        }
    }
    fn trace_stage(start: f32, end: f32) -> f32 {
        stroke_stage(DRAWING_TRACE.with(Cell::get), start, end, DRAWING_FORWARD_EXIT.with(Cell::get))
    }
    pub(super) fn stroke_range(t: f32, forward_exit: bool) -> (f32,f32) {
        let t = t.clamp(0.,1.);
        if forward_exit { (1.-t,1.) } else { (0.,t) }
    }
    unsafe fn trace_line(g: P, pen: P, x: f32, y: f32, a: f32, b: f32, t: f32) {
        if t <= 0.0 { return; }
        let (lo,hi) = stroke_range(t,DRAWING_FORWARD_EXIT.with(Cell::get));
        GdipDrawLine(g,pen,x+(a-x)*lo,y+(b-y)*lo,x+(a-x)*hi,y+(b-y)*hi);
    }
    // Intersect one segment with the visible interval of the full perimeter.
    // Both the head and the tail move clockwise, including the rounded arcs.
    pub(super) fn segment_range(lo: f32, hi: f32, offset: f32, length: f32) -> (f32,f32) {
        if length <= 0.0 { return (0.,0.); }
        (((lo-offset)/length).clamp(0.,1.), ((hi-offset)/length).clamp(0.,1.))
    }
    unsafe fn drawing_outline(g: P, pen: P, x: f32, y: f32, w: f32, h: f32, r: f32) {
        if w <= 0.0 || h <= 0.0 { return; }
        let lag = (x / SETTINGS_WIDTH as f32 + y / SETTINGS_HEIGHT as f32).clamp(0., 2.) * 0.055;
        let t = trace_stage(0.12 + lag, 0.69 + lag);
        if t <= 0.0 { return; }
        let r = r.clamp(0.0, w.min(h)/2.0);
        let horiz = w-2.*r;
        let vert = h-2.*r;
        let arc = std::f32::consts::FRAC_PI_2*r;
        let total = 2.*(horiz+vert)+4.*arc;
        let (head,tail) = stroke_range(t,DRAWING_FORWARD_EXIT.with(Cell::get));
        let (lo,hi) = (head*total,tail*total);
        let mut offset = 0.;
        for (x1,y1,x2,y2,cx,cy,angle,length) in [
            (x+r,y,x+w-r,y,x+w-2.*r,y,-90.,horiz),
            (x+w,y+r,x+w,y+h-r,x+w-2.*r,y+h-2.*r,0.,vert),
            (x+w-r,y+h,x+r,y+h,x,y+h-2.*r,90.,horiz),
            (x,y+h-r,x,y+r,x,y,180.,vert),
        ] {
            let (a,b) = segment_range(lo,hi,offset,length);
            if b > a {
                GdipDrawLine(g,pen,x1+(x2-x1)*a,y1+(y2-y1)*a,
                    x1+(x2-x1)*b,y1+(y2-y1)*b);
            }
            offset += length;
            if offset >= hi { break; }
            let (a,b) = segment_range(lo,hi,offset,arc);
            if b > a {
                GdipDrawArc(g,pen,cx,cy,2.*r,2.*r,angle+90.*a,90.*(b-a));
            }
            offset += arc;
            if offset >= hi { break; }
        }
    }
    unsafe fn drawing_line(g: P, pen: P, x: f32, y: f32, a: f32, b: f32) {
        trace_line(g,pen,x,y,a,b,trace_stage(0.25,0.73));
    }
    unsafe fn dimension_line(g: P, pen: P, x: f32, y: f32, a: f32, b: f32, step: u8) {
        let t = match step {
            0 => trace_stage(0.45,0.64),
            1 => trace_stage(0.55,0.79),
            _ => trace_stage(0.72,0.86),
        };
        trace_line(g,pen,x,y,a,b,t);
    }
    // Labels use a small set of repeated sizes and a single ink color.
    // Reuse GDI+ fonts and brushes within the drawing instead of creating
    // and deleting dozens of objects for each animation frame.
    #[derive(Default)]
    struct DrawingTextCache {
        fonts: Vec<(u32,P)>,
        brushes: Vec<(u32,P)>,
    }
    impl Drop for DrawingTextCache {
        fn drop(&mut self) {
            unsafe {
                for (_,font) in self.fonts.drain(..) { GdipDeleteFont(font); }
                for (_,brush) in self.brushes.drain(..) { GdipDeleteBrush(brush); }
            }
        }
    }
    thread_local! {
        static DRAWING_TEXT: RefCell<Option<DrawingTextCache>> = const { RefCell::new(None) };
    }
    unsafe fn drawing_label(g: P, f: P, x: f32, y: f32, label: &str, size: f32, color: u32) {
        let lag = (y / SETTINGS_HEIGHT as f32).clamp(0.,1.) * 0.08;
        let t = trace_stage(0.64+lag,0.91+lag);
        let count = (label.chars().count() as f32*t).floor() as usize;
        if count == 0 { return; }
        let end = label.char_indices().nth(count).map(|(i,_)| i).unwrap_or(label.len());
        let forward_exit = DRAWING_FORWARD_EXIT.with(Cell::get);
        DRAWING_TEXT.with(|cell| {
            let mut cache = cell.borrow_mut();
            let Some(cache) = cache.as_mut() else { return; };
            let key = size.to_bits();
            let font = if let Some(&(_,font)) = cache.fonts.iter().find(|(k,_)| *k == key) {
                font
            } else {
                let mut font = ptr::null_mut();
                if GdipCreateFont(f,size,0,2,&mut font) != 0 { return; }
                cache.fonts.push((key,font));
                font
            };
            let brush = if let Some(&(_,brush)) = cache.brushes.iter().find(|(k,_)| *k == color) {
                brush
            } else {
                let mut brush = ptr::null_mut();
                if GdipCreateSolidFill(0xff000000|color,&mut brush) != 0 { return; }
                cache.brushes.push((color,brush));
                brush
            };
            let layout = R { x,y,w:400.,h:32. };
            if forward_exit && count < label.chars().count() {
                let full = wide(label);
                let mut bounds = R { x:0.,y:0.,w:0.,h:0. };
                let mut saved = 0u32;
                if GdipMeasureString(g,full.as_ptr(),(full.len()-1) as i32,font,&layout,
                    ptr::null_mut(),&mut bounds,ptr::null_mut(),ptr::null_mut()) == 0
                    && bounds.w > 0.0 && GdipSaveGraphics(g,&mut saved) == 0 {
                    // Keep the label stationary; erase it left-to-right.
                    let left = bounds.x+bounds.w*(1.-t);
                    if GdipSetClipRect(g,left,y-2.,(bounds.x+bounds.w-left+2.).max(0.),36.,1) == 0 {
                        GdipDrawString(g,full.as_ptr(),(full.len()-1) as i32,font,
                            &layout,ptr::null_mut(),brush);
                    }
                    GdipRestoreGraphics(g,saved);
                } else {
                    // A leading-space fallback retains the monospace layout.
                    let skip = label.chars().count()-count;
                    let start = label.char_indices().nth(skip).map(|(i,_)| i).unwrap_or(label.len());
                    let suffix = wide(&format!("{}{}"," ".repeat(skip),&label[start..]));
                    GdipDrawString(g,suffix.as_ptr(),(suffix.len()-1) as i32,font,
                        &layout,ptr::null_mut(),brush);
                }
            } else {
                let label = wide(&label[..end]);
                GdipDrawString(g,label.as_ptr(),(label.len()-1) as i32,font,
                    &layout,ptr::null_mut(),brush);
            }
        });
    }
    unsafe fn dim_h(g: P, f: P, pen: P, a: f32, b: f32, y: f32, offset: f32, label: &str) {
        let yy = y + offset;
        dimension_line(g, pen, a, y, a, yy, 0);
        dimension_line(g, pen, b, y, b, yy, 0);
        dimension_line(g, pen, a, yy, b, yy, 1);
        for x in [a,b] { dimension_line(g, pen, x-2., yy+3., x+2., yy-3., 2); }
        drawing_label(g,f, (a+b)/2.-(label.chars().count() as f32*2.7), yy-14., label, 10., DRAWING_INK);
    }
    unsafe fn dim_v(g: P, f: P, pen: P, a: f32, b: f32, x: f32, offset: f32, label: &str) {
        let xx = x + offset;
        dimension_line(g, pen, x, a, xx, a, 0);
        dimension_line(g, pen, x, b, xx, b, 0);
        dimension_line(g, pen, xx, a, xx, b, 1);
        for y in [a,b] { dimension_line(g, pen, xx-3., y+2., xx+3., y-2., 2); }
        // Keep the horizontal dimension label inside the shared outer margin.
        drawing_label(g,f,xx+2.,(a+b)/2.-6.,label,8.,DRAWING_INK);
    }
    unsafe fn leader(g: P, f: P, pen: P, x: f32, y: f32, a: f32, b: f32, label: &str) {
        dimension_line(g, pen, x, y, a, b, 0);
        dimension_line(g, pen, a, b, a+10., b, 1);
        drawing_label(g,f, a+12., b-7., label, 10., DRAWING_INK);
    }

    pub(super) unsafe fn draw_blueprint(bits: *mut u8, width: i32, height: i32,
        dpi: u32, radius: f32, trace: f32, interactive: bool, solid: bool, forward_exit: bool) -> bool {
        let Some(_gdi) = GdiLease::acquire() else { return false; };
        let mut image = ptr::null_mut();
        let mut g = ptr::null_mut();
        let mut f = ptr::null_mut();
        let mut ink = ptr::null_mut();
        let mut grid = ptr::null_mut();
        let mut detail = ptr::null_mut();
        let ok = GdipCreateBitmapFromScan0(width, height, width*4, 0x000e200b, bits, &mut image) == 0
            && GdipGetImageGraphicsContext(image, &mut g) == 0
            && (GdipCreateFontFamilyFromName(wide("Consolas").as_ptr(), ptr::null_mut(), &mut f) == 0
                || GdipCreateFontFamilyFromName(wide("Segoe UI").as_ptr(), ptr::null_mut(), &mut f) == 0)
            && GdipCreatePen1(0xff000000 | DRAWING_INK, 0.8, 2, &mut ink) == 0
            && GdipCreatePen1(0xff000000 | DRAWING_GRID, 0.5, 2, &mut grid) == 0
            && GdipCreatePen1(0xff000000 | DRAWING_DETAIL, 0.65, 2, &mut detail) == 0;
        if ok {
            GdipSetSmoothingMode(g, 4);
            GdipSetTextRenderingHint(g, 4);
            GdipGraphicsClear(g, if solid { 0xff14232d } else { 0x00000000 });
            DRAWING_TRACE.with(|t| t.set(trace));
            DRAWING_FORWARD_EXIT.with(|v| v.set(forward_exit));
            DRAWING_TEXT.with(|cache| *cache.borrow_mut() = Some(DrawingTextCache::default()));
            GdipSetPageUnit(g, 2);
            GdipScaleWorldTransform(g, dpi as f32 / 96., dpi as f32 / 96., 0);
            for x in (0..=SETTINGS_WIDTH).step_by(16) {
                trace_line(g, grid, x as f32, 0., x as f32, SETTINGS_HEIGHT as f32,
                    trace_stage(0.01,0.42));
            }
            for y in (0..=SETTINGS_HEIGHT).step_by(16) {
                trace_line(g, grid, 0., y as f32, SETTINGS_WIDTH as f32, y as f32,
                    trace_stage(0.05,0.46));
            }
            drawing_outline(g, ink, 1., 1., SETTINGS_WIDTH as f32-2., SETTINGS_HEIGHT as f32-2., 0.);
            drawing_label(g,f,MARGIN as f32,TITLE_Y as f32,"Arco",TITLE_SIZE,DRAWING_INK);
            drawing_label(g,f,120.,15.,"DIMENSIONAL FABRICATION",13.,DRAWING_INK);
            drawing_label(g,f,120.,32.,&format!("{} DIP STROKE / R{} CARDS / {} DIP GAP / {} DIP INSET",
                STROKE,CARD_RADIUS,COLUMN_GAP,CARD_PADDING),9.,DRAWING_INK);
            drawing_label(g,f,650.,12.,&format!("{} x {} DIP / 96 DPI REF",SETTINGS_WIDTH,SETTINGS_HEIGHT),11.,DRAWING_INK);
            drawing_label(g,f,MARGIN as f32,SECTION_Y as f32,DISPLAY_LABEL,SECTION_SIZE,DRAWING_INK);
            drawing_label(g,f,CONTROL_X as f32,SECTION_Y as f32,APPEARANCE_LABEL,SECTION_SIZE,DRAWING_INK);

            // The schematic and normal renderer consume the same rectangles.
            for b in CARDS {
                outline_box(g,ink,b,CARD_RADIUS);
                outline_box(g,detail,b.inset(STROKE),CARD_RADIUS-STROKE);
            }
            for b in [DISPLAY_CARD,POWER_CARD] {
                dim_h(g,f,detail,b.x as f32,b.right() as f32,b.y as f32,-7.,&b.w.to_string());
            }
            dim_v(g,f,detail,DISPLAY_CARD.y as f32,DISPLAY_CARD.bottom() as f32,
                DISPLAY_CARD.x as f32,-15.,&DISPLAY_CARD.h.to_string());
            for b in [POWER_CARD,RADIUS_CARD,AMBIENT_CARD,FUSION_CARD,RESET_CARD] {
                dim_v(g,f,detail,b.y as f32,b.bottom() as f32,b.right() as f32,4.,&b.h.to_string());
            }
            outline_box(g,ink,SELECTOR,CONTROL_RADIUS);
            let caption=display_selector_text();
            drawing_label(g,f,(SELECTOR.x+10) as f32,(SELECTOR.y+8) as f32,&caption,BODY_SIZE,DRAWING_INK);
            let arrow_x=(SELECTOR.right()-16) as f32;
            let arrow_y=(SELECTOR.y+14) as f32;
            drawing_line(g,ink,arrow_x-5.,arrow_y,arrow_x,arrow_y+5.);
            drawing_line(g,ink,arrow_x,arrow_y+5.,arrow_x+5.,arrow_y);
            // Put the selector dimensions in the gap above the monitor body,
            // leaving the real selector caption unobstructed.
            drawing_label(g,f,(SELECTOR.x+10) as f32,(SELECTOR.bottom()+2) as f32,
                &format!("SELECTOR {} x {} / R{}",SELECTOR.w,SELECTOR.h,CONTROL_RADIUS),9.,DRAWING_INK);
            outline_box(g,ink,BODY,BODY_RADIUS);
            outline_box(g,detail,BODY.inset(STROKE),BODY_RADIUS-STROKE);
            outline_box(g,ink,SCREEN,1);
            let r = radius.max(0.).min(35.);
            drawing_outline(g,ink,SCREEN_X,SCREEN_Y,SCREEN_W,SCREEN_H,r.max(SCREEN_MIN_RADIUS));
            // Reference axes and corner radius leader.
            let cx=SCREEN_X+SCREEN_W/2.;
            let cy=SCREEN_Y+SCREEN_H/2.;
            drawing_line(g,detail,cx,SCREEN_Y,cx,SCREEN_Y+SCREEN_H);
            drawing_line(g,detail,SCREEN_X,cy,SCREEN_X+SCREEN_W,cy);
            let inset=ambient_center(r);
            let guide=guide_opacity();
            let drawn_radius=r.max(SCREEN_MIN_RADIUS);
            let anchor=drawn_radius*(1.-std::f32::consts::FRAC_1_SQRT_2);
            if guide<1./255. {
                leader(g,f,detail,SCREEN_X+anchor,SCREEN_Y+anchor,96.,164.,
                    &format!("SCREEN R{:.1}",drawn_radius));
                leader(g,f,detail,BODY.x as f32,BODY.y as f32,(BODY.x+22) as f32,(BODY.y+15) as f32,
                    &format!("BODY R{} / BEZEL {}",BODY_RADIUS,BEZEL));
            }
            drawing_label(g,f,cx-90.,cy-17.5,"ACTIVE AREA",CAPTION_SIZE,DRAWING_INK);
            drawing_label(g,f,cx-90.,cy+0.5,&format!("{} x {}",SCREEN.w,SCREEN.h),15.,DRAWING_INK);
            if guide >= 1./255. {
                let dot=inset.min(3.)*guide;
                for (i,(x,y)) in [(SCREEN_X+inset,SCREEN_Y+inset),
                    (SCREEN_X+SCREEN_W-inset,SCREEN_Y+inset),
                    (SCREEN_X+inset,SCREEN_Y+SCREEN_H-inset),
                    (SCREEN_X+SCREEN_W-inset,SCREEN_Y+SCREEN_H-inset)].into_iter().enumerate() {
                    if dot>0. {drawing_outline(g,ink,x-dot,y-dot,dot*2.,dot*2.,dot);}
                    let label=GUIDE_LABELS[i];
                    // The schematic uses monospaced annotation text. Keep its
                    // guide anchors inside the same screen areas as the UI.
                    let lx=if i%2==0 {SCREEN_X+25.} else {SCREEN_X+SCREEN_W-25.-label.chars().count() as f32*6.6};
                    let ly=if i<2 {SCREEN_Y+22.} else {SCREEN_Y+SCREEN_H-42.};
                    drawing_label(g,f,lx,ly,label,11.,DRAWING_INK);
                }
                drawing_label(g,f,SCREEN_X+13.,SCREEN_Y+SCREEN_H-20.,
                    &format!("DOT DIA {:.1} / INSET {:.2}",2.*dot,inset),9.,DRAWING_INK);
            }
            outline_box(g,ink,STEM,STAND_RADIUS);
            outline_box(g,ink,STAND,STAND_RADIUS);
            dim_h(g,f,detail,STAND.x as f32,STAND.right() as f32,STAND.bottom() as f32,9.,&STAND.w.to_string());
            drawing_label(g,f,(STEM.right()+15) as f32,(STEM.y+9) as f32,&format!("STEM {} x {}",STEM.w,STEM.h),10.,DRAWING_INK);
            drawing_label(g,f,(DISPLAY_CARD.cx()-81) as f32,(STAND.bottom()+20) as f32,PREVIEW_LABEL,CAPTION_SIZE,DRAWING_INK);
            drawing_label(g,f,BODY.x as f32,(STAND.bottom()+38) as f32,
                &format!("SCREEN {}x{} R{:.1} / BODY {}x{} R{} / BEZEL {}",SCREEN.w,SCREEN.h,drawn_radius,BODY.w,BODY.h,BODY_RADIUS,BEZEL),9.,DRAWING_INK);
            let left = PANEL_X as f32;
            let right = SLIDER_END as f32;
            let track = TRACK_Y as f32;
            drawing_label(g,f,left,(POWER_CARD.y+S12) as f32,POWER_LABEL,HEADING_SIZE,DRAWING_INK);
            drawing_label(g,f,left,(POWER_CARD.y+S12+S24) as f32,POWER_DESCRIPTION,BODY_SIZE,DRAWING_INK);
            drawing_label(g,f,left,(RADIUS_CARD.y+S12) as f32,RADIUS_LABEL,HEADING_SIZE,DRAWING_INK);
            outline_box(g,ink,VALUE_FIELD,CONTROL_RADIUS);
            let value=SLIDER_RADIUS.with(Cell::get);
            drawing_label(g,f,(VALUE_FIELD.x+S8) as f32,(VALUE_FIELD.y+5) as f32,&radius_value_text(),BODY_SIZE,DRAWING_INK);
            drawing_label(g,f,left,(RADIUS_CARD.y+S12+S24) as f32,RADIUS_DESCRIPTION,BODY_SIZE,DRAWING_INK);
            let zone = slider_position(AMBIENT_MIN_RADIUS);
            let pos = slider_position(value);
            drawing_outline(g,detail,zone,track-ZONE_OUTSET as f32,right-zone,ZONE_H as f32,ZONE_RADIUS as f32);
            drawing_outline(g,ink,left,track,SLIDER_WIDTH as f32,TRACK_H as f32,TRACK_H as f32/2.);
            if pos > left {
                trace_line(g,ink,left,track+TRACK_H as f32/2.,pos,track+TRACK_H as f32/2.,trace_stage(0.25,0.73));
            }
            for i in 0..=7 {
                let x=slider_position(i as f32*5.);
                let y=track+TICK_OFFSET as f32;
                drawing_line(g,detail,x,y,x,y+if i==5 {TICK_LONG as f32} else {TICK_SHORT as f32});
            }
            let inner_dia=thumb_core(DRAG.with(Cell::get),HOVER.with(Cell::get)==6);
            for dia in [THUMB_DIA as f32,THUMB_INNER as f32,inner_dia] {
                drawing_outline(g,ink,pos-dia/2.,track+TRACK_H as f32/2.-dia/2.,dia,dia,dia/2.);
            }
            drawing_label(g,f,zone-32.,track-23.,"Ambient zone",11.,DRAWING_INK);
            drawing_label(g,f,left,263.,"0 px",CAPTION_SIZE,DRAWING_INK);
            drawing_label(g,f,zone-32.,278.,"25 px · Default",11.,DRAWING_INK);
            drawing_label(g,f,right-34.,263.,"35 px",CAPTION_SIZE,DRAWING_INK);
            // Place the track measurement below the value labels and retain
            // the thumb specification in otherwise unused space.
            dim_h(g,f,detail,left,right,track+38.,8.,&SLIDER_WIDTH.to_string());
            drawing_label(g,f,left,track+33.,&format!("TRACK {} / THUMB DIA {},{},{:.0}",TRACK_H,THUMB_DIA,THUMB_INNER,inner_dia),9.,DRAWING_INK);
            drawing_label(g,f,left,(AMBIENT_CARD.y+S12) as f32,AMBIENT_LABEL,HEADING_SIZE,DRAWING_INK);
            drawing_label(g,f,left,(AMBIENT_CARD.y+S12+S24) as f32,AMBIENT_DESCRIPTION,BODY_SIZE,DRAWING_INK);
            drawing_label(g,f,left,(FUSION_CARD.y+S12) as f32,FUSION_LABEL,HEADING_SIZE,DRAWING_INK);
            drawing_label(g,f,left,(FUSION_CARD.y+S12+S24) as f32,FUSION_DESCRIPTION,BODY_SIZE,DRAWING_INK);
            for (id,b,active) in [(3,POWER_CARD,ENABLED.with(Cell::get)),(12,AMBIENT_CARD,AMBIENT_ENABLED.with(Cell::get)),(14,FUSION_CARD,FUSION_ENABLED.with(Cell::get))] {
                let sw=switch_box(b);
                outline_box(g,ink,sw,SWITCH_H/2);
                if !active { outline_box(g,detail,sw.inset(STROKE),SWITCH_H/2-STROKE); }
                outline_box(g,if active {ink} else {detail},switch_knob(sw,active),SWITCH_KNOB/2);
                let label=format!("{} / {}x{}",if active {"ON"} else {"OFF"},sw.w,sw.h);
                drawing_label(g,f,(sw.right()-90) as f32,(sw.bottom()+3) as f32,&label,9.,DRAWING_INK);
                if interactive && (HOVER.with(Cell::get)==id || PRESSED.with(Cell::get)==id) && trace>0.65 {
                    outline_box(g,detail,sw.inset(-2),SWITCH_H/2+2);
                }
            }
            outline_box(g,ink,RESET_BUTTON,CONTROL_RADIUS);
            let icon_trace=trace_stage(0.25,0.73);
            let (lo,hi)=stroke_range(icon_trace,forward_exit);
            if hi>lo {
                GdipDrawArc(g,ink,(RESET_BUTTON.x+RESET_ICON_X) as f32,(RESET_BUTTON.y+RESET_ICON_Y) as f32,
                    RESET_ICON_DIA,RESET_ICON_DIA,RESET_ICON_START+RESET_ICON_SWEEP*lo,RESET_ICON_SWEEP*(hi-lo));
            }
            for (x,y,a,b) in reset_arrow_lines() {drawing_line(g,ink,x,y,a,b);}
            drawing_label(g,f,(RESET_BUTTON.x+RESET_TEXT_X) as f32,(RESET_BUTTON.y+RESET_TEXT_Y) as f32,RESET_LABEL,BODY_SIZE,DRAWING_INK);
            drawing_label(g,f,(RESET_BUTTON.right()+S16) as f32,(RESET_BUTTON.y+8) as f32,
                &format!("{} x {} / R{}",RESET_BUTTON.w,RESET_BUTTON.h,CONTROL_RADIUS),10.,DRAWING_INK);
            dim_h(g,f,detail,DISPLAY_CARD.right() as f32,CONTROL_X as f32,DISPLAY_CARD.bottom() as f32,10.,&COLUMN_GAP.to_string());
            drawing_line(g,ink,MARGIN as f32,FOOTER_Y as f32,POWER_CARD.right() as f32,FOOTER_Y as f32);
            let enabled=ENABLED.with(Cell::get);
            drawing_label(g,f,MARGIN as f32,FOOTER_TEXT_Y as f32,APP_VERSION,CAPTION_SIZE,DRAWING_INK);
            drawing_outline(g,if enabled {ink} else {detail},190.,(FOOTER_TEXT_Y+6) as f32,7.,7.,3.5);
            drawing_label(g,f,202.,FOOTER_TEXT_Y as f32,settings_status_text(enabled),CAPTION_SIZE,DRAWING_INK);
            drawing_label(g,f,(POWER_CARD.right()-162) as f32,FOOTER_TEXT_Y as f32,settings_close_text(),CAPTION_SIZE,DRAWING_INK);
        }
        DRAWING_TEXT.with(|cache| { cache.borrow_mut().take(); });
        if !detail.is_null() { GdipDeletePen(detail); }
        if !grid.is_null() { GdipDeletePen(grid); }
        if !ink.is_null() { GdipDeletePen(ink); }
        if !f.is_null() { GdipDeleteFontFamily(f); }
        if !g.is_null() { GdipDeleteGraphics(g); }
        if !image.is_null() { GdipDisposeImage(image); }
        ok
    }

    pub(super) unsafe fn draw(bits: *mut u8, width: i32, height: i32, dpi: u32,
        t: FluentTheme, mica: bool) -> bool {
        let Some(_gdi) = GdiLease::acquire() else { return false; };
        let mut g = ptr::null_mut();
        let mut f = ptr::null_mut();
        let mut image = ptr::null_mut();
        let ok = GdipCreateBitmapFromScan0(width, height, width * 4, 0x000e200b, bits, &mut image) == 0
            && GdipGetImageGraphicsContext(image, &mut g) == 0
            && (GdipCreateFontFamilyFromName(wide("Segoe UI Variable Text").as_ptr(), ptr::null_mut(), &mut f) == 0
                || GdipCreateFontFamilyFromName(wide("Segoe UI").as_ptr(), ptr::null_mut(), &mut f) == 0);
        if ok {
            GdipSetSmoothingMode(g, 4);
            GdipSetTextRenderingHint(g, 4);
            GdipGraphicsClear(g, if mica { 0 } else { 0xff000000 | t.base });
            GdipSetPageUnit(g, 2);
            GdipScaleWorldTransform(g, dpi as f32 / 96., dpi as f32 / 96., 0);
            GdipSetInterpolationMode(g, 7);
            let en = ENABLED.with(Cell::get);
            heading(g,f,MARGIN as f32,TITLE_Y as f32,"Arco",TITLE_SIZE,t.text);
            text(g,f,MARGIN as f32,SECTION_Y as f32,DISPLAY_LABEL,SECTION_SIZE,t.secondary);
            text(g,f,CONTROL_X as f32,SECTION_Y as f32,APPEARANCE_LABEL,SECTION_SIZE,t.secondary);
            for b in CARDS {
                card(g,t,mica,b.x as f32,b.y as f32,b.w as f32,b.h as f32);
            }
            control_box(g,t,13,SELECTOR);
            let caption=display_selector_text();
            text(g,f,(SELECTOR.x+10) as f32,(SELECTOR.y+8) as f32,&caption,BODY_SIZE,t.text);
            let arrow_x=(SELECTOR.right()-16) as f32;
            let arrow_y=(SELECTOR.y+14) as f32;
            line(g,t.secondary,arrow_x-5.,arrow_y,arrow_x,arrow_y+5.);
            line(g,t.secondary,arrow_x,arrow_y+5.,arrow_x+5.,arrow_y);

            monitor_chassis(g, t);
            // Keep the screen inside the bezel at every simulated radius.
            // Vector preview: no per-pixel gradient or bitmap allocation on drag.
            let rad = if GLIDE_LAST.with(Cell::get).is_some() {
                SLIDER_RADIUS.with(Cell::get)
            } else {
                DISPLAY_RADIUS.with(Cell::get)
            };
            rect(g, SCREEN_X, SCREEN_Y, SCREEN_W, SCREEN_H, SCREEN_MIN_RADIUS, 0x08090a);
            rect(g, SCREEN_X, SCREEN_Y, SCREEN_W, SCREEN_H, rad.max(SCREEN_MIN_RADIUS),
                if t.dark { 0x20344f } else { 0xc9deef });
            let names = GUIDE_LABELS;
            let colors = [0xffad42, 0x42d98a, 0xff5252, 0x528eff];
            let opacity = guide_opacity();
            if opacity >= 1. / 255. {
                let c = ambient_center(rad);
                for i in 0..4 {
                    let x = if i % 2 == 0 {
                        SCREEN_X + c
                    } else {
                        SCREEN_X + SCREEN_W - c
                    };
                    let y = if i < 2 { SCREEN_Y + c } else { SCREEN_Y + SCREEN_H - c };
                    let ink = if t.dark { 0xf5f5f5 } else { 0x20344f };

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
                    corner_label(g, f, i, names[i], ((opacity * 255.) as u32) << 24 | ink);
                }
            }
            let left = PANEL_X as f32;
            let right = SLIDER_END as f32;
            let track = TRACK_Y as f32;
            let position = slider_position(SLIDER_RADIUS.with(Cell::get));
            text(g,f,(DISPLAY_CARD.cx()-81) as f32,(STAND.bottom()+20) as f32,PREVIEW_LABEL,CAPTION_SIZE,t.secondary);
            component_heading(g,f,POWER_CARD,POWER_LABEL,t);
            component_body(g,f,POWER_CARD,POWER_DESCRIPTION,t);
            component_heading(g,f,RADIUS_CARD,RADIUS_LABEL,t);
            component_body(g,f,RADIUS_CARD,RADIUS_DESCRIPTION,t);
            control_box(g,t,-1,VALUE_FIELD);
            heading(g,f,(VALUE_FIELD.x+S8) as f32,(VALUE_FIELD.y+5) as f32,
                &radius_value_text(),BODY_SIZE,t.text);
            let zone = slider_position(AMBIENT_MIN_RADIUS);
            rect(g,zone,track-ZONE_OUTSET as f32,right-zone,ZONE_H as f32,ZONE_RADIUS as f32,t.zone);
            rect(g,left,track,SLIDER_WIDTH as f32,TRACK_H as f32,TRACK_H as f32/2.,t.track);
            if position > left {
                rect(g,left,track,position-left,TRACK_H as f32,TRACK_H as f32/2.,t.accent);
            }
            for i in 0..=7 {
                let x = slider_position(i as f32 * 5.0);
                rect(g,x,track+TICK_OFFSET as f32,STROKE as f32,if i==5 {TICK_LONG as f32} else {TICK_SHORT as f32},0.,
                    if i == 5 { t.accent } else { t.track });
            }
            text(g, f, zone - 32., track - 23., "Ambient zone", 11., t.secondary);
            let cy=track+TRACK_H as f32/2.;
            let inner=thumb_core(DRAG.with(Cell::get),HOVER.with(Cell::get)==6);
            for (dia,color) in [(THUMB_DIA as f32,t.stroke),(THUMB_INNER as f32,t.thumb),(inner,t.accent)] {
                rect(g,position-dia/2.,cy-dia/2.,dia,dia,dia/2.,color);
            }
            text(g, f, left, 263., "0 px", 12., t.secondary);
            text(g, f, zone - 32., 278., "25 px · Default", 11., t.secondary);
            text(g, f, right - 34., 263., "35 px", 12., t.secondary);
            component_heading(g,f,AMBIENT_CARD,AMBIENT_LABEL,t);
            component_body(g,f,AMBIENT_CARD,AMBIENT_DESCRIPTION,t);
            component_heading(g,f,FUSION_CARD,FUSION_LABEL,t);
            component_body(g,f,FUSION_CARD,FUSION_DESCRIPTION,t);
            for (id,b,active) in [(3,POWER_CARD,en),(12,AMBIENT_CARD,AMBIENT_ENABLED.with(Cell::get)),(14,FUSION_CARD,FUSION_ENABLED.with(Cell::get))] {
                let sw=switch_box(b);
                rect_box(g,sw,SWITCH_H/2,if active {t.accent} else {t.track});
                if !active { rect_box(g,sw.inset(STROKE),SWITCH_H/2-STROKE,control_fill(t,id)); }
                rect_box(g,switch_knob(sw,active),SWITCH_KNOB/2,if active {t.on_accent} else {t.secondary});
            }
            control_box(g,t,4,RESET_BUTTON);
            // Consistent outline reset glyph, not font-dependent.
            let mut pen = ptr::null_mut();
            if GdipCreatePen1(0xff000000 | t.secondary, 1.5, 2, &mut pen) == 0 {
                GdipDrawArc(g,pen,(RESET_BUTTON.x+RESET_ICON_X) as f32,(RESET_BUTTON.y+RESET_ICON_Y) as f32,
                    RESET_ICON_DIA,RESET_ICON_DIA,RESET_ICON_START,RESET_ICON_SWEEP);
                GdipDeletePen(pen);
            }
            for (x,y,a,b) in reset_arrow_lines() { line(g,t.secondary,x,y,a,b); }
            text(g,f,(RESET_BUTTON.x+RESET_TEXT_X) as f32,(RESET_BUTTON.y+RESET_TEXT_Y) as f32,RESET_LABEL,BODY_SIZE,t.text);
            rect(g,MARGIN as f32,FOOTER_Y as f32,(SETTINGS_WIDTH-2*MARGIN) as f32,STROKE as f32,0.,t.stroke);
            text(g,f,MARGIN as f32,FOOTER_TEXT_Y as f32,APP_VERSION,CAPTION_SIZE,t.secondary);
            rect(g,190.,(FOOTER_TEXT_Y+6) as f32,7.,7.,3.5,if en {t.accent} else {t.track});
            text(g,f,202.,FOOTER_TEXT_Y as f32,settings_status_text(en),CAPTION_SIZE,t.secondary);
            text(g,f,(POWER_CARD.right()-162) as f32,FOOTER_TEXT_Y as f32,
                settings_close_text(),CAPTION_SIZE,t.secondary);
        }
        if !f.is_null() {
            GdipDeleteFontFamily(f);
        }
        if !g.is_null() {
            GdipDeleteGraphics(g);
        }
        if !image.is_null() { GdipDisposeImage(image); }
        ok
    }
}
// The normal settings hit targets remain unchanged. Only the paint path changes.
unsafe fn paint_private_view(bits: *mut u8, w: i32, h: i32, dpi: u32, state: PrivateView) -> bool {
    let trace = state.trace(std::time::Instant::now()).clamp(0.,1.);
    let radius = if GLIDE_LAST.with(Cell::get).is_some() { SLIDER_RADIUS.with(Cell::get) }
        else { DISPLAY_RADIUS.with(Cell::get) };
    if trace >= 1.0 {
        return polish::draw_blueprint(bits,w,h,dpi,radius,1.,true,true,false);
    }
    if !polish::draw(bits,w,h,dpi,fluent_theme(),FLUENT_MICA_ALPHA.with(Cell::get)) { return false; }
    if trace <= 0.0 { return true; }
    let len = w as usize * h as usize * 4;
    PRIVATE_DRAW.with(|buf| {
        let mut buf = buf.borrow_mut();
        buf.resize(len,0);
        if !polish::draw_blueprint(buf.as_mut_ptr(),w,h,dpi,radius,trace,true,false,false) { return false; }
        let next = std::slice::from_raw_parts_mut(bits,len);
        let material = (smooth_glow(trace/0.82)*256.).round() as u32;
        let slate = [45u32,35,20,255];
        for (dst,ink) in next.chunks_exact_mut(4).zip(buf.chunks_exact(4)) {
            let inv = 255-u32::from(ink[3]);
            for c in 0..4 {
                let base = (u32::from(dst[c])*(256-material)+slate[c]*material+128)/256;
                dst[c] = (u32::from(ink[c])+(base*inv+127)/255).min(255) as u8;
            }
        }
        true
    })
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
        let w = rc.right.max(1);
        let h = rc.bottom.max(1);
        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = ptr::null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bmp);
            if !old.is_null() && old as isize != -1 {
                let dpi = window_dpi(hwnd);
                let private = private_view_visible();
                if private {
                    ok = paint_private_view(bits as *mut u8,w,h,dpi,PRIVATE_VIEW.with(Cell::get));
                    if !ok { reset_private_view(hwnd); }
                }
                if !private || !ok {
                    ok = paint_fluent_reveal(bits as *mut u8, w, h, dpi);
                    if !ok {
                        ok = polish::draw(bits as *mut u8, w, h, dpi,
                            fluent_theme(), FLUENT_MICA_ALPHA.with(Cell::get));
                    }
                }
                if ok {
                    ok = BitBlt(target, 0, 0, rc.right, rc.bottom, dc, 0, 0, SRCCOPY) != 0;
                }
                SelectObject(dc, old);
            }
            DeleteObject(bmp);
        } else if !bmp.is_null() {
            DeleteObject(bmp);
        }
        DeleteDC(dc);
    }
    EndPaint(hwnd, &ps);
    if !ok {
        reset_private_view(hwnd);
        stop_fluent_reveal(hwnd);
        disable_fluent_alpha(hwnd);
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
    update_fluent_theme(hwnd);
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
        read_fusion_motion_preference();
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
        let registered = WTSRegisterSessionNotification(settings, SESSION_SELF) != 0;
        ARRIVAL_REGISTERED.with(|r| r.set(registered));
        if !registered {
            eprintln!("Secure Arrival registration failed: {}", std::io::Error::last_os_error());
        }
        let event_hooks = OverlayEventHooks::install();
        restore_overlay_order();
        poll_battery(settings);
        SetTimer(settings, POWER_TIMER, 30000, None);
        start_camera_monitor();
        start_microphone_meter();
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


#[cfg(test)]
mod secure_arrival_tests {
    use super::*;

    #[test]
    fn spectrum_has_a_continuous_seam() {
        assert_eq!(arrival_color(0.0), arrival_color(1.0));
        assert_eq!(arrival_color(-0.25), arrival_color(0.75));
    }

    #[test]
    fn envelope_enters_and_exits_smoothly() {
        assert_eq!(arrival_envelope(0.0), 0.0);
        assert_eq!(arrival_envelope(0.5), 1.0);
        assert_eq!(arrival_envelope(ARRIVAL_SECONDS), 0.0);
        assert!(arrival_envelope(1.2) > arrival_envelope(1.6));
    }

    #[test]
    fn rainbow_leaves_center_and_opaque_corners_untouched() {
        let (w, h) = (100, 80);
        let mut pixels = vec![0; (w*h*4) as usize];
        make_corner_mask(&mut pixels, w, h, 25.0);
        paint_secure_arrival(&mut pixels, w, h, 25.0, 0.5);
        assert_eq!(&pixels[..4], &[0, 0, 0, 255]);
        let center = ((h/2*w+w/2)*4) as usize;
        assert_eq!(&pixels[center..center+4], &[0, 0, 0, 0]);
        let edge = (w / 2 * 4) as usize;
        assert!(pixels[edge+3] > 0);
        assert!(pixels.chunks_exact(4).all(|p| p[..3].iter().all(|&c| c <= p[3])));
    }
}


#[cfg(test)]
mod fluent_reconstruction_tests {
    use super::*;

    #[test]
    fn drawing_and_ui_share_reset_icon_geometry() {
        for (x,y,a,b) in reset_arrow_lines() {
            for (px,py) in [(x,y),(a,b)] {
                assert!(RESET_BUTTON.contains(px as i32,py as i32));
            }
        }
        assert!(RESET_BUTTON.contains(RESET_BUTTON.x+RESET_TEXT_X,RESET_BUTTON.y+RESET_TEXT_Y));
        assert_eq!(settings_status_text(true),"Active");
        assert_eq!(settings_status_text(false),"Disabled");
    }

    #[test]
    fn design_grid_and_hit_targets_share_geometry() {
        assert_eq!(DISPLAY_CARD.x,MARGIN);
        assert_eq!(SETTINGS_WIDTH-POWER_CARD.right(),MARGIN);
        assert_eq!(CONTROL_X-DISPLAY_CARD.right(),COLUMN_GAP);
        assert_eq!(DISPLAY_CARD.bottom(),RESET_CARD.bottom());
        for pair in [POWER_CARD,RADIUS_CARD,AMBIENT_CARD,FUSION_CARD,RESET_CARD].windows(2) {
            assert_eq!(pair[1].y-pair[0].bottom(),CARD_GAP);
        }
        assert_eq!(PANEL_X-CONTROL_X,CARD_PADDING);
        assert_eq!(POWER_CARD.right()-SLIDER_END,CARD_PADDING);
        assert_eq!(hit(SELECTOR.cx(),SELECTOR.y+1),13);
        assert_eq!(hit(POWER_CARD.cx(),POWER_CARD.y+1),3);
        assert_eq!(hit(AMBIENT_CARD.cx(),AMBIENT_CARD.y+1),12);
        assert_eq!(hit(FUSION_CARD.cx(),FUSION_CARD.y+1),14);
        assert_eq!(hit(RESET_BUTTON.cx(),RESET_BUTTON.y+1),4);
        assert_eq!(hit(SLIDER_END,TRACK_Y),6);
        assert_eq!(hit(CONTROL_X-1,TRACK_Y),0);
        assert_eq!(slider_position(0.),PANEL_X as f32);
        assert_eq!(slider_position(35.),SLIDER_END as f32);
        assert_eq!(SCREEN.x-BODY.x,BEZEL);
        assert_eq!(BODY.right()-SCREEN.right(),BEZEL);
        for (dpi,margin) in [(96,24),(120,30),(144,36),(192,48)] {
            assert_eq!(scaled(MARGIN,dpi),margin);
            assert_eq!(scaled(SETTINGS_WIDTH,dpi)-scaled(POWER_CARD.right(),dpi),margin);
        }
    }

    #[test]
    fn private_view_requires_ten_consecutive_clicks() {
        let now = std::time::Instant::now();
        let mut s = PrivateView::new();
        for i in 0..9 {
            assert!(!s.title_click(now+std::time::Duration::from_millis(i*100)));
        }
        assert!(s.title_click(now+std::time::Duration::from_millis(900)));
        assert_eq!(s.clicks,0);
        assert!(!s.title_click(now+std::time::Duration::from_secs(2)));
        assert!(!s.title_click(now+std::time::Duration::from_secs(4)));
        assert_eq!(s.clicks,1);
        assert!(title_region(28,20));
        assert!(!title_region(110,20));
    }

    #[test]
    fn private_view_idle_and_transition() {
        let now = std::time::Instant::now();
        let mut s = PrivateView::new();
        s.active = true;
        s.last_input = Some(now);
        s.transition = Some((now,0.));
        assert_eq!(s.trace(now),0.);
        assert_eq!(s.trace(now+std::time::Duration::from_secs(1)),1.);
        assert!(!s.expired(now+std::time::Duration::from_secs(59)));
        assert!(s.expired(now+std::time::Duration::from_secs(60)));
        s.active = false;
        s.transition = Some((now,1.));
        assert_eq!(s.trace(now+std::time::Duration::from_secs(1)),0.);
        assert!(!s.expired(now+std::time::Duration::from_secs(60)));
    }

    #[test]
    fn fabrication_traces_and_restores_both_endpoints() {
        let old = [20, 30, 40, 255];
        let target = [80, 70, 60, 128];
        let ink = [60, 40, 20, 128];
        for t in [0.0, FABRICATION_ENTER, 0.5, FABRICATION_EXIT, 1.0] {
            let mut next = target;
            composite_fabrication(&mut next, &old, &ink, t);
            let expected = if t == 0.0 { old } else if t == 1.0 { target }
                else { [82, 57, 30, 255] };
            assert_eq!(next, expected);
        }
        assert_eq!(fabrication_trace(0.0), 0.0);
        assert_eq!(fabrication_trace(0.5), 1.0);
        assert_eq!(fabrication_trace(1.0), 0.0);
        assert!((fabrication_trace(0.225)-fabrication_trace(0.775)).abs() < 0.001);
    }

    #[test]
    fn fabrication_fast_paths_match_reference_blending() {
        let old = [20,30,40,255];
        let target = [20,40,60,100];
        let slate = [45u32,35,20,255];
        for t in [0.01,0.1,0.35,0.5,0.65,0.9,0.99] {
            let material = fabrication_material(t);
            let source = if t <= FABRICATION_ENTER { old } else { target };
            for ink in [[0u8,0,0,0],[60,40,20,128],[255,128,64,255]] {
                let mut actual = target;
                composite_fabrication(&mut actual,&old,&ink,t);
                let mut expected = [0u8;4];
                for c in 0..4 {
                    let base = (u32::from(source[c])*(256-material)+slate[c]*material+128)/256;
                    expected[c] = (u32::from(ink[c])+(base*(255-u32::from(ink[3]))+127)/255).min(255) as u8;
                }
                assert_eq!(actual,expected);
            }
        }
    }

    #[test]
    fn drawing_cycle_advances_without_reversing() {
        assert_eq!(polish::stroke_range(0.25,false),(0.,0.25));
        assert_eq!(polish::stroke_range(0.25,true),(0.75,1.));
        assert_eq!(polish::segment_range(75.,100.,50.,30.),(25./30.,1.));
        assert_eq!(polish::segment_range(75.,100.,0.,50.),(1.,1.));
        for (start,end) in [(0.01,0.42),(0.12,0.69),(0.64,0.99)] {
            assert_eq!(polish::stroke_stage(0.,start,end,false),0.);
            assert_eq!(polish::stroke_stage(1.,start,end,false),1.);
            assert_eq!(polish::stroke_stage(1.,start,end,true),1.);
            assert_eq!(polish::stroke_stage(0.,start,end,true),0.);
            let mut previous = 1.;
            for frame in 0..=100 {
                let remaining = polish::stroke_stage(1.-frame as f32/100.,start,end,true);
                assert!(remaining <= previous + 0.00001);
                previous = remaining;
            }
        }
        assert_eq!(fabrication_material(1.),0);
        assert_eq!(fabrication_material(FABRICATION_EXIT),256);
    }

    #[test]
    fn grid_degrades_then_recovers() {
        assert_eq!(reconstruction_block(0.0, 96), 1);
        assert_eq!(reconstruction_block(0.5, 96), 12);
        assert_eq!(reconstruction_block(1.0, 96), 1);
        assert_eq!(reconstruction_block(0.5, 144), 18);
        assert_eq!(reconstruction_block(0.25, 96), reconstruction_block(0.75, 96));
    }

    #[test]
    fn blend_is_confined_to_peak_fragmentation() {
        assert_eq!(reconstruction_blend(0.0), 0);
        assert_eq!(reconstruction_blend(0.35), 0);
        assert_eq!(reconstruction_blend(0.5), 128);
        assert_eq!(reconstruction_blend(0.65), 256);
        assert_eq!(reconstruction_blend(1.0), 256);
    }

    #[test]
    fn transition_endpoints_preserve_full_resolution_and_partial_tiles() {
        let (w, h) = (17, 13);
        let old = vec![0u8; w*h*4];
        let mut next = vec![255u8; old.len()];
        composite_fluent_reconstruction(&mut next, &old, w, h, 0.0, 96);
        assert!(next.iter().all(|&v| v == 0));
        next.fill(255);
        composite_fluent_reconstruction(&mut next, &old, w, h, 0.5, 96);
        assert!(next.iter().all(|&v| v == 128));
        next.fill(255);
        composite_fluent_reconstruction(&mut next, &old, w, h, 1.0, 96);
        assert!(next.iter().all(|&v| v == 255));
    }

    #[test]
    fn averaged_tiles_remain_premultiplied_and_preserve_edges() {
        // Old opaque colors and new alpha-varying colors; 13x1 includes
        // a partial final tile at the 12-pixel peak grid.
        let mut old = [0u8; 13*4];
        let mut next = [0u8; 13*4];
        for p in old.chunks_exact_mut(4) { p.copy_from_slice(&[100, 50, 25, 255]); }
        for p in next.chunks_exact_mut(4) { p.copy_from_slice(&[20, 10, 5, 40]); }
        next[48..52].copy_from_slice(&[0, 0, 0, 0]);
        composite_fluent_reconstruction(&mut next, &old, 13, 1, 0.5, 96);
        assert_eq!(&next[0..4], &[60, 30, 15, 148]);
        assert_eq!(&next[44..48], &[60, 30, 15, 148]);
        assert_eq!(&next[48..52], &[50, 25, 13, 128]);
        assert!(next.chunks_exact(4).all(|p| p[..3].iter().all(|&c| c <= p[3])));
    }
}
