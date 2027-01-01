//! `kame computer`: the desktop of a node, for people and AI CLIs.

use crate::{client::Client, print};
use anyhow::{bail, Context, Result};
use base64::{prelude::BASE64_STANDARD, Engine};
use clap::Subcommand;
use kame_protocol::{ComputerUseAction, ComputerUseResult, Screenshot, WindowInfo};
use serde_json::json;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Subcommand)]
pub enum Computer {
    /// Save a PNG of the main display and print its path.
    Screenshot {
        /// Where to save it, instead of a new file in the temporary directory.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// List open windows with their position and size in screen points.
    Windows,
    /// Click at a position in screen points.
    Click {
        #[arg(allow_negative_numbers = true)]
        x: i32,
        #[arg(allow_negative_numbers = true)]
        y: i32,
    },
    /// Type text into the focused field. Press Return with `hotkey enter`.
    Type {
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// Press modifiers plus one key, e.g. `cmd shift t`, or `ctrl shift t` on Windows.
    Hotkey {
        #[arg(required = true)]
        keys: Vec<String>,
    },
}

impl Computer {
    /// The request to send, and where a screenshot goes.
    fn into_action(self) -> (ComputerUseAction, Option<PathBuf>) {
        let action = match self {
            Self::Screenshot { out } => return (ComputerUseAction::Screenshot, out),
            Self::Windows => ComputerUseAction::ListWindows,
            Self::Click { x, y } => ComputerUseAction::Click { x, y },
            Self::Type { text } => ComputerUseAction::TypeText { text: text.join(" ") },
            Self::Hotkey { keys } => ComputerUseAction::Hotkey { keys },
        };
        (action, None)
    }
}

pub async fn run(
    client: &Client,
    node: Option<&str>,
    command: Computer,
    as_json: bool,
) -> Result<()> {
    let (action, out) = command.into_action();
    match client.use_computer(node, &action).await? {
        ComputerUseResult::TextLocations { .. } => bail!("unexpected text search result"),
        ComputerUseResult::Screenshot(shot) => {
            let path = save(&shot, out.as_deref())?;
            let Screenshot { width, height, scale, .. } = shot;
            if as_json {
                let saved = json!({"path": path, "width": width, "height": height, "scale": scale});
                println!("{}", serde_json::to_string_pretty(&saved)?);
                return Ok(());
            }
            println!("{}\n{width}x{height} px", path.display());
            if scale != 1.0 {
                println!("scale {scale}: divide pixel positions by {scale} for `click`");
            }
        }
        ComputerUseResult::Windows { windows } => print(as_json, &windows, window_row)?,
        ComputerUseResult::Done if as_json => println!("{}", json!({"type": "done"})),
        ComputerUseResult::Done => println!("done"),
    }
    Ok(())
}

/// Writes the image and returns its absolute path.
fn save(shot: &Screenshot, out: Option<&Path>) -> Result<PathBuf> {
    let ext = match shot.mime_type.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        other => bail!("expected a PNG or JPEG, got {other}"),
    };
    let bytes = BASE64_STANDARD.decode(&shot.data_base64).context("the screenshot is damaged")?;
    let path = match out {
        Some(path) => {
            std::fs::write(path, bytes)
                .with_context(|| format!("cannot write {}", path.display()))?;
            path.to_owned()
        }
        None => {
            // Only readable by the user, as the directory may be shared. Claude
            // is allowed to read files with this prefix; see `kame-ai`.
            let prefix = format!("kame-shot-{}-", chrono::Utc::now().format("%Y%m%d-%H%M%S"));
            let suffix = format!(".{ext}");
            let mut file = tempfile::Builder::new().prefix(&prefix).suffix(&suffix).tempfile()?;
            file.write_all(&bytes)?;
            file.keep()?.1
        }
    };
    // On Windows this would give a `\\?\` path, which few programs understand.
    let full = if cfg!(windows) { std::path::absolute(&path) } else { path.canonicalize() };
    Ok(full.unwrap_or(path))
}

fn window_row(window: &WindowInfo) -> String {
    let WindowInfo { app, title, x, y, width, height } = window;
    // A title must not be able to look like another window.
    let title = title.replace(char::is_control, " ");
    let (position, size) = (format!("{x},{y}"), format!("{width}x{height}"));
    format!("{position:<12} {size:<12} {app:<20} {title}").trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Args, Command};
    use clap::Parser;

    fn parse(line: &[&str]) -> Result<(Option<String>, ComputerUseAction, Option<PathBuf>)> {
        let args = Args::try_parse_from(["kame", "computer"].iter().chain(line))?;
        let Command::Computer { node, command } = args.command else { panic!() };
        let (action, out) = command.into_action();
        Ok((node, action, out))
    }

    #[test]
    fn arguments_become_actions() {
        let text = |text: &str| ComputerUseAction::TypeText { text: text.into() };
        let keys = |keys: &[&str]| ComputerUseAction::Hotkey {
            keys: keys.iter().map(|k| k.to_string()).collect(),
        };
        for (line, node, action) in [
            (&["screenshot"][..], None, ComputerUseAction::Screenshot),
            (&["windows", "--node", "mini"], Some("mini"), ComputerUseAction::ListWindows),
            (&["--node", "mini", "windows"], Some("mini"), ComputerUseAction::ListWindows),
            (&["click", "-5", "7"], None, ComputerUseAction::Click { x: -5, y: 7 }),
            (&["type", "안녕", "거북이", "--node", "n"], Some("n"), text("안녕 거북이")),
            (&["type", "--", "--node"], None, text("--node")),
            (&["hotkey", "cmd", "c"], None, keys(&["cmd", "c"])),
            (&["hotkey", "cmd", "-"], None, keys(&["cmd", "-"])),
        ] {
            let expected = (node.map(str::to_owned), action, None);
            assert_eq!(parse(line).unwrap(), expected, "{line:?}");
        }
        assert_eq!(parse(&["screenshot", "--out", "a.png"]).unwrap().2, Some("a.png".into()));
        for line in [&[][..], &["click", "1"], &["click", "a", "b"], &["type"], &["hotkey"]] {
            assert!(parse(line).is_err(), "{line:?}");
        }
    }

    #[test]
    fn screenshots_are_saved_as_png_files() {
        let shot = |data: &str| Screenshot {
            mime_type: "image/png".into(),
            data_base64: data.into(),
            width: 1,
            height: 1,
            scale: 2.0,
        };
        let paths = [(); 2].map(|()| save(&shot("aGk="), None).unwrap());
        assert_ne!(paths[0], paths[1]);
        for path in paths {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(path.is_absolute() && name.starts_with("kame-shot-") && name.ends_with(".png"));
            assert_eq!(std::fs::read(&path).unwrap(), b"hi");
            std::fs::remove_file(path).unwrap();
        }

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("한글.png");
        assert_eq!(std::fs::read(save(&shot("aGk="), Some(&out)).unwrap()).unwrap(), b"hi");
        let jpeg = Screenshot { mime_type: "image/jpeg".into(), ..shot("aGk=") };
        let jpeg_path = save(&jpeg, None).unwrap();
        assert!(jpeg_path.file_name().unwrap().to_str().unwrap().ends_with(".jpg"));
        std::fs::remove_file(jpeg_path).unwrap();
        assert!(save(&shot("not base64"), None).is_err());
        let bad_mime = Screenshot { mime_type: "image/gif".into(), ..shot("aGk=") };
        assert!(save(&bad_mime, None).is_err());
    }

    #[test]
    fn a_window_is_one_line() {
        let (app, title) = ("Editor".into(), "a\nb".into());
        let row = window_row(&WindowInfo { app, title, x: 0, y: 25, width: 800, height: 600 });
        assert_eq!(row, "0,25         800x600      Editor               a b");
    }
}
