//! On-disk settings, legacy migration and Windows startup registration.

use super::{
    save_active_profile, DisplayProfile, AMBIENT_ENABLED, ENABLED, MIRROR_PROFILE, PER_DISPLAY,
    PROFILES, RADIUS,
};
use std::cell::Cell;

// Settings live in the current user's roaming application data.
fn config_path() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Arco")
            .join("settings.txt"),
    )
}
// Load saved display profiles and migrate settings from older versions.
pub(super) fn load_settings() {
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
// Persist mirror mode and individual display profiles in the existing text format.
pub(super) fn save_settings() {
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
// Add or remove Arco's per-user Windows startup entry.
pub(super) fn startup_command(enable: bool) -> Result<(), String> {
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
