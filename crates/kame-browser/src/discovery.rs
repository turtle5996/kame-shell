//! Finds a Chromium-based browser that is already installed.

use crate::{BrowserError, Result};
use kame_protocol::Os;
use std::path::PathBuf;

pub const PATH_VARIABLE: &str = "KAME_BROWSER_PATH";

/// The browser in `KAME_BROWSER_PATH`, or else the first one that is installed.
pub fn find_browser() -> Result<PathBuf> {
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    find(Os::current(), env, |candidate| which::which(candidate).ok())
}

/// `resolve` turns a path or program name into the executable, if it exists.
fn find(
    os: Os,
    env: impl Fn(&str) -> Option<String>,
    resolve: impl Fn(&str) -> Option<PathBuf>,
) -> Result<PathBuf> {
    if let Some(wanted) = env(PATH_VARIABLE) {
        // Silently using another browser would hide the mistake.
        return resolve(&wanted).ok_or(BrowserError::BadPath(wanted));
    }
    candidates(os, env).iter().find_map(|c| resolve(c)).ok_or(BrowserError::NotInstalled)
}

fn candidates(os: Os, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut found = Vec::new();
    match os {
        Os::Macos => {
            let roots = [Some(String::new()), env("HOME")];
            for name in ["Google Chrome", "Chromium", "Brave Browser", "Microsoft Edge"] {
                for root in roots.iter().flatten() {
                    found.push(format!("{root}/Applications/{name}.app/Contents/MacOS/{name}"));
                }
            }
        }
        Os::Windows => {
            let roots = ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"].map(env);
            for program in [
                r"Google\Chrome\Application\chrome.exe",
                r"Chromium\Application\chrome.exe",
                r"BraveSoftware\Brave-Browser\Application\brave.exe",
                r"Microsoft\Edge\Application\msedge.exe",
            ] {
                found.extend(roots.iter().flatten().map(|root| format!(r"{root}\{program}")));
            }
            found.extend(["chrome.exe", "msedge.exe"].map(String::from));
        }
        Os::Linux => {}
    }
    if os != Os::Windows {
        found.extend(
            [
                "chromium",
                "chromium-browser",
                "google-chrome",
                "google-chrome-stable",
                "brave-browser",
                "microsoft-edge",
            ]
            .map(String::from),
        );
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_with(os: Os, vars: &[(&str, &str)], installed: &[&str]) -> Result<PathBuf> {
        let env = |name: &str| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string());
        find(os, env, |c| installed.contains(&c).then(|| c.into()))
    }

    #[test]
    fn finds_installed_browsers() {
        let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
        let edge = "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge";
        let home = "/Users/me/Applications/Chromium.app/Contents/MacOS/Chromium";
        let vars = [("HOME", "/Users/me")];
        assert_eq!(find_with(Os::Macos, &vars, &[edge, chrome]).unwrap(), PathBuf::from(chrome));
        assert_eq!(find_with(Os::Macos, &vars, &[edge]).unwrap(), PathBuf::from(edge));
        assert_eq!(find_with(Os::Macos, &vars, &[edge, home]).unwrap(), PathBuf::from(home));
        for name in ["chromium", "chromium-browser", "google-chrome"] {
            assert_eq!(find_with(Os::Linux, &[], &[name]).unwrap(), PathBuf::from(name));
        }
        let edge = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        let vars = [("ProgramFiles(x86)", r"C:\Program Files (x86)")];
        assert_eq!(find_with(Os::Windows, &vars, &[edge]).unwrap(), PathBuf::from(edge));
        assert_eq!(
            find_with(Os::Windows, &[], &["chrome.exe"]).unwrap(),
            PathBuf::from("chrome.exe")
        );
    }

    #[test]
    fn the_variable_wins_and_must_be_right() {
        let vars = [(PATH_VARIABLE, "/opt/chrome")];
        let found = find_with(Os::Linux, &vars, &["chromium", "/opt/chrome"]).unwrap();
        assert_eq!(found, PathBuf::from("/opt/chrome"));
        let error = find_with(Os::Linux, &vars, &["chromium"]).unwrap_err();
        assert!(matches!(error, BrowserError::BadPath(p) if p == "/opt/chrome"));
    }

    #[test]
    fn nothing_installed() {
        let error = find_with(Os::Linux, &[], &[]).unwrap_err();
        assert!(matches!(error, BrowserError::NotInstalled));
    }
}
