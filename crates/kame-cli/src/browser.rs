//! `kame browser`: test web apps in the headless browser of kame-core.

use crate::{
    client::{send, Client},
    print, read_stdin,
};
use anyhow::{Context, Result};
use base64::{prelude::BASE64_STANDARD, Engine};
use clap::Subcommand;
use kame_protocol::*;
use reqwest::Method;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub enum Browser {
    /// Open a page and wait until it is loaded, e.g. `localhost:3000`.
    Open {
        url: String,
        /// Size of the viewport, 1280x800 at first.
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
    },
    /// Save what the page looks like as a PNG and print its path.
    Screenshot {
        /// Where to save it, instead of a new temporary file.
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// The whole page instead of the visible part.
        #[arg(long)]
        full_page: bool,
    },
    /// Click the first element that matches a CSS selector.
    Click { selector: String },
    /// Type at the end of the text field that matches a CSS selector.
    Type {
        selector: String,
        /// The text; read from stdin when omitted.
        #[arg(allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Evaluate a JavaScript expression and print the result as JSON.
    Eval {
        /// The expression; read from stdin when omitted.
        #[arg(allow_hyphen_values = true)]
        js: Vec<String>,
    },
    /// Show recent console messages, uncaught errors and failed requests.
    Console,
    /// Shut the browser down. It also stops by itself when it is not used.
    Close,
}

pub async fn run(client: &Client, command: Browser, as_json: bool) -> Result<()> {
    match command {
        Browser::Open { url, width, height } => {
            let body = BrowserOpenRequest { url, width, height, mobile: None };
            print_state(&post(client, "open", &body).await?, as_json)
        }
        Browser::Screenshot { out, full_page } => {
            let body = BrowserScreenshotRequest { full_page, ..Default::default() };
            let image: BrowserScreenshotResponse = post(client, "screenshot", &body).await?;
            let path = save(&image, out.as_deref())?;
            if as_json {
                let (width, height) = (image.width, image.height);
                let info = json!({"path": path, "width": width, "height": height,
                    "truncated": image.truncated});
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                println!("{}", path.display());
            }
            if image.truncated {
                eprintln!("(the page is too long; its end is missing)");
            }
            Ok(())
        }
        Browser::Click { selector } => {
            let body = BrowserClickRequest { selector };
            print_state(&post(client, "click", &body).await?, as_json)
        }
        Browser::Type { selector, text } => {
            let text = if text.is_empty() { read_stdin()? } else { text.join(" ") };
            let body = BrowserTypeRequest { selector, text };
            print_state(&post(client, "type", &body).await?, as_json)
        }
        Browser::Eval { js } => {
            let js = if js.is_empty() { read_stdin()? } else { js.join(" ") };
            let reply: BrowserEvalResponse =
                post(client, "eval", &BrowserEvalRequest { js }).await?;
            println!("{}", serde_json::to_string_pretty(&reply.result)?);
            Ok(())
        }
        Browser::Console => {
            let entries: Vec<BrowserConsoleEntry> = client.get("/browser/console", &[]).await?;
            print(as_json, &entries, console_line)
        }
        Browser::Close => {
            let state: BrowserState = post(client, "close", &Value::Null).await?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&state)?);
            }
            Ok(())
        }
    }
}

async fn post<T: serde::de::DeserializeOwned>(
    client: &Client,
    operation: &str,
    body: &impl Serialize,
) -> Result<T> {
    send(client.request(Method::POST, &format!("/browser/{operation}")).json(body)).await
}

fn print_state(state: &BrowserState, as_json: bool) -> Result<()> {
    if as_json {
        println!("{}", serde_json::to_string_pretty(state)?);
        return Ok(());
    }
    let status = state.status.map(|s| format!("{s} ")).unwrap_or_default();
    println!("{status}{} {}", state.url, state.title);
    if state.loading {
        eprintln!("(still loading)");
    }
    Ok(())
}

fn console_line(entry: &BrowserConsoleEntry) -> String {
    let place = match (&entry.url, entry.line) {
        (Some(url), Some(line)) => format!(" ({url}:{line})"),
        (Some(url), None) => format!(" ({url})"),
        _ => String::new(),
    };
    format!("[{} {}] {}{place}", entry.source, entry.level, entry.text)
}

/// Returns the absolute path, so that it is right in any directory.
fn save(image: &BrowserScreenshotResponse, out: Option<&Path>) -> Result<PathBuf> {
    let png = BASE64_STANDARD.decode(&image.data_base64).context("the screenshot is damaged")?;
    if let Some(path) = out {
        std::fs::write(path, png).with_context(|| format!("cannot write {}", path.display()))?;
        return Ok(std::path::absolute(path)?);
    }
    let mut file = tempfile::Builder::new().prefix("kame-screenshot-").suffix(".png").tempfile()?;
    file.write_all(&png)?;
    Ok(file.keep()?.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Args, Command};
    use clap::Parser;

    fn parse(args: &[&str]) -> Browser {
        let args = Args::parse_from(["kame", "browser"].iter().chain(args));
        let Command::Browser { command } = args.command else { panic!() };
        command
    }

    #[test]
    fn arguments() {
        let Browser::Type { selector, text } = parse(&["type", "#q", "-5", "안녕"]) else {
            panic!()
        };
        assert_eq!((selector.as_str(), text.join(" ").as_str()), ("#q", "-5 안녕"));
        let Browser::Eval { js } = parse(&["eval", "-1 + 2"]) else { panic!() };
        assert_eq!(js, ["-1 + 2"]);
        let open = parse(&["open", "localhost:3000", "--width", "390", "--height", "844"]);
        assert!(matches!(open, Browser::Open { width: Some(390), height: Some(844), .. }));
    }

    #[test]
    fn saves_screenshots() {
        let mut image = BrowserScreenshotResponse {
            mime_type: "image/png".into(),
            data_base64: BASE64_STANDARD.encode("png"),
            width: 1,
            height: 1,
            truncated: false,
        };
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("a.png");
        assert_eq!(save(&image, Some(&out)).unwrap(), out);
        assert_eq!(std::fs::read(&out).unwrap(), b"png");
        let path = save(&image, None).unwrap();
        assert!(path.is_absolute() && path.extension().unwrap() == "png");
        assert_eq!(std::fs::read(&path).unwrap(), b"png");
        std::fs::remove_file(path).unwrap();
        image.data_base64 = "?".into();
        assert!(save(&image, None).is_err());
    }
}
