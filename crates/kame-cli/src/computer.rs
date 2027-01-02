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
    /// Inspect the active window and list short-lived element IDs.
    Observe {
        #[arg(long)]
        screenshot: bool,
        #[arg(long)]
        ocr: bool,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Submit a JSON computer action. Wait for approval on desktop or mobile when required.
    Act {
        #[arg(value_parser=parse_action)]
        action: ComputerUseAction,
    },
    Invoke {
        element_id: String,
    },
    SetValue {
        element_id: String,
        #[arg(allow_hyphen_values = true)]
        value: String,
    },
    DoubleClick {
        #[arg(allow_negative_numbers = true)]
        x: i32,
        #[arg(allow_negative_numbers = true)]
        y: i32,
    },
    RightClick {
        #[arg(allow_negative_numbers = true)]
        x: i32,
        #[arg(allow_negative_numbers = true)]
        y: i32,
    },
    Scroll {
        #[arg(allow_negative_numbers = true)]
        x: i32,
        #[arg(allow_negative_numbers = true)]
        y: i32,
        #[arg(allow_negative_numbers = true)]
        delta_x: i32,
        #[arg(allow_negative_numbers = true)]
        delta_y: i32,
    },
    Open {
        target: String,
    },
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

fn parse_action(raw: &str) -> Result<ComputerUseAction, String> {
    serde_json::from_str(raw).map_err(|e| e.to_string())
}

fn element_row(e: &kame_protocol::UiElement) -> String {
    format!(
        "[{}] {} {:?} {},{} {}x{} {}{}{}{}",
        e.id,
        e.role.replace(char::is_control, " "),
        e.label,
        e.x,
        e.y,
        e.width,
        e.height,
        e.source,
        if e.enabled { "" } else { " disabled" },
        if e.focused { " focused" } else { "" },
        e.value.as_ref().map(|value| format!(" value={value:?}")).unwrap_or_default()
    )
}

impl Computer {
    /// The request to send, and where a screenshot goes.
    fn into_action(self) -> (ComputerUseAction, Option<PathBuf>) {
        let action = match self {
            Self::Observe { screenshot, ocr, out } => {
                return (
                    ComputerUseAction::Observe {
                        include_screenshot: screenshot || out.is_some(),
                        include_ocr: ocr,
                    },
                    out,
                )
            }
            Self::Act { action, .. } => action,
            Self::Invoke { element_id } => ComputerUseAction::InvokeElement { element_id },
            Self::SetValue { element_id, value } => {
                ComputerUseAction::SetElementValue { element_id, value }
            }
            Self::Open { target } => ComputerUseAction::Open { target },
            Self::DoubleClick { x, y } => ComputerUseAction::DoubleClick { x, y },
            Self::RightClick { x, y } => ComputerUseAction::RightClick { x, y },
            Self::Scroll { x, y, delta_x, delta_y } => {
                ComputerUseAction::Scroll { x, y, delta_x, delta_y }
            }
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
    let legacy = matches!(&command, Computer::Screenshot { .. } | Computer::Windows);
    let (action, out) = command.into_action();
    match client.use_computer(node, &action, legacy).await? {
        ComputerUseResult::Observation(mut obs) => {
            let path = obs.screenshot.take().map(|shot| save(&shot, out.as_deref())).transpose()?;
            if as_json {
                let mut data = serde_json::to_value(obs)?;
                data["path"] = json!(path);
                println!("{data}");
            } else {
                println!(
                    "{:?} {:?} {} {:?}",
                    obs.app, obs.window_title, obs.screen_hash, obs.capabilities
                );
                for e in &obs.elements {
                    println!("{}", element_row(e));
                }
                if let Some(path) = path {
                    println!("{}", path.display());
                }
            }
        }
        ComputerUseResult::TextLocations { screenshot, points } => {
            let path = save(&screenshot, out.as_deref())?;
            if as_json {
                println!(
                    "{}",
                    json!({"path":path,"points":points,"width":screenshot.width,"height":screenshot.height,"scale":screenshot.scale})
                );
            } else {
                println!("{}", path.display());
                for [x, y] in points {
                    println!("{x} {y}");
                }
            }
        }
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
    fn observation_and_element_commands() {
        assert_eq!(
            parse(&["observe", "--ocr", "--out", "a.png"]).unwrap().1,
            ComputerUseAction::Observe { include_screenshot: true, include_ocr: true }
        );
        assert_eq!(
            parse(&["invoke", "e4"]).unwrap().1,
            parse(&["act", r#"{"type":"invoke_element","element_id":"e4"}"#]).unwrap().1
        );
        assert!(matches!(
            parse(&["set-value", "e2", "hello world"]).unwrap().1,
            ComputerUseAction::SetElementValue { .. }
        ));
        for value in ["-5", "--flag", "-"] {
            assert_eq!(
                parse(&["set-value", "e2", value]).unwrap().1,
                ComputerUseAction::SetElementValue { element_id: "e2".into(), value: value.into() }
            );
        }
        let e = kame_protocol::UiElement {
            id: "e4".into(),
            label: "one\ntwo".into(),
            role: "button".into(),
            source: "ax".into(),
            value: None,
            enabled: true,
            focused: false,
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        };
        assert_eq!(element_row(&e), r#"[e4] button "one\ntwo" 1,2 3x4 ax"#);
        let e = kame_protocol::UiElement { value: Some("a\nb".into()), focused: true, ..e };
        assert_eq!(element_row(&e), r#"[e4] button "one\ntwo" 1,2 3x4 ax focused value="a\nb""#);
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
