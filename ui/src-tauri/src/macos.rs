//! The macOS privacy permissions of this app. Checking them never sets off a
//! prompt; only the user can grant them, in the System Settings.

use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct MacosPermissions {
    /// Whether this is macOS at all.
    supported: bool,
    full_disk_access: bool,
    accessibility: Option<bool>,
    screen_recording: Option<bool>,
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn macos_permissions() -> MacosPermissions {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        /// A `Boolean`, which is an `unsigned char`.
        fn AXIsProcessTrusted() -> u8;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
    }
    // Always there and readable by everyone, but for this permission.
    const GUARDED: &str = "/Library/Application Support/com.apple.TCC/TCC.db";

    MacosPermissions {
        supported: true,
        full_disk_access: std::fs::File::open(GUARDED).is_ok(),
        // SAFETY: neither takes arguments nor has preconditions.
        accessibility: Some(unsafe { AXIsProcessTrusted() } != 0),
        screen_recording: Some(unsafe { CGPreflightScreenCaptureAccess() }),
    }
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub fn macos_permissions() -> MacosPermissions {
    MacosPermissions {
        supported: false,
        full_disk_access: true,
        accessibility: None,
        screen_recording: None,
    }
}

/// Shows one list of the privacy settings. Off the main thread, as it waits for `open`.
#[cfg(target_os = "macos")]
#[tauri::command(async)]
pub fn open_macos_privacy(pane: String) -> Result<(), String> {
    let url = privacy_url(&pane).ok_or_else(|| format!("unknown privacy pane: {pane}"))?;
    let status = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map_err(|e| format!("cannot open the System Settings: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cannot open the System Settings: {status}"))
    }
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub fn open_macos_privacy(pane: String) -> Result<(), String> {
    let _ = pane;
    Ok(())
}

#[cfg(target_os = "macos")]
fn privacy_url(pane: &str) -> Option<&'static str> {
    Some(match pane {
        "full_disk" => "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles",
        "files" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders"
        }
        "accessibility" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        }
        "screen" => "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
        "microphone" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        }
        _ => return None,
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn permissions_are_told_and_unknown_panes_refused() {
        let found = macos_permissions();
        assert!(found.supported && found.accessibility.is_some());
        assert!(found.screen_recording.is_some());
        for pane in ["full_disk", "files", "accessibility", "screen", "microphone"] {
            assert!(privacy_url(pane).is_some(), "{pane}");
        }
        // Nothing but the known panes may reach `open`.
        assert!(open_macos_privacy("https://example.com".into()).is_err());
    }
}
