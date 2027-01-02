use kame_protocol::Os;

/// Identity of the computer this process runs on.
#[derive(Debug, Clone)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub os: Os,
    /// A desktop session is available for Computer Use.
    pub has_gui: bool,
}

impl Machine {
    pub fn current() -> Self {
        let host = gethostname::gethostname().to_string_lossy().into_owned();
        let name = host.strip_suffix(".local").unwrap_or(&host).to_owned();
        let id = slugify(&name);
        Self {
            id: if id.is_empty() { "main-host".into() } else { id },
            name: if name.is_empty() { "Main Host".into() } else { name },
            os: Os::current(),
            has_gui: has_gui(Os::current(), |name| std::env::var(name).ok()),
        }
    }
}

fn has_gui(os: Os, env: impl Fn(&str) -> Option<String>) -> bool {
    let env = |name| env(name).filter(|value| !value.is_empty());
    match os {
        Os::Macos => console_user_is_logged_in(),
        // Not `SESSIONNAME`, which programs started by a scheduled task do not have.
        Os::Windows => in_a_logon_session(),
        // X11 forwarding sets a display with a host, like `localhost:10.0`. That is
        // the screen of whoever connected, not one of this machine.
        Os::Linux => {
            env("WAYLAND_DISPLAY").is_some()
                || env("DISPLAY").is_some_and(|display| {
                    [":", "unix:", "unix/"].iter().any(|local| display.starts_with(local))
                })
        }
    }
}

/// macOS hands `/dev/console` to whoever uses the desktop, and back to root
/// when nobody is logged in.
#[cfg(target_os = "macos")]
fn console_user_is_logged_in() -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/dev/console").is_ok_and(|console| console.uid() != 0)
}

#[cfg(not(target_os = "macos"))]
fn console_user_is_logged_in() -> bool {
    false
}

/// Services and SSH run in session 0, which has no desktop.
#[cfg(windows)]
fn in_a_logon_session() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let mut session = 0;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) != 0 && session != 0 }
}

#[cfg(not(windows))]
fn in_a_logon_session() -> bool {
    false
}

/// Lowercase ASCII identifier, safe in URLs and as a directory name.
pub fn slugify(text: &str) -> String {
    let mut slug = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(slug.trim_end_matches('-').len());
    slug
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_needs_a_desktop_session() {
        let gui = |os, vars: &[(&str, &str)]| {
            has_gui(os, |name| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()))
        };
        assert!(!gui(Os::Linux, &[]));
        assert!(!gui(Os::Linux, &[("DISPLAY", "")]));
        assert!(gui(Os::Linux, &[("DISPLAY", ":0")]));
        assert!(gui(Os::Linux, &[("DISPLAY", ":1.0"), ("SSH_CONNECTION", "a 1 b 22")]));
        for forwarded in ["localhost:10.0", "127.0.0.1:10.0", "desk.example:0", "[::1]:10"] {
            assert!(!gui(Os::Linux, &[("DISPLAY", forwarded)]), "{forwarded}");
        }
        assert!(gui(Os::Linux, &[("DISPLAY", ""), ("WAYLAND_DISPLAY", "wayland-0")]));
    }

    #[test]
    fn slugs_cannot_traverse() {
        assert_eq!(slugify("Mac Studio (2)"), "mac-studio-2");
        assert_eq!(slugify("../../etc"), "etc");
        assert_eq!(slugify("거북"), "");
    }
}
