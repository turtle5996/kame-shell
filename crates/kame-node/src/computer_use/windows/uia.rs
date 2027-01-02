//! Windows PowerShell hosts the built-in .NET UI Automation client. A provider
//! can hang even on a single property read, so bound the process as well as the walk.
use crate::{NodeError, Result};
use kame_protocol::{ScreenObservation, Screenshot, UiElement};
use serde_json::Value;

const LIMIT: usize = 200;

fn element(row: Value) -> Option<UiElement> {
    let e: UiElement = serde_json::from_value(row).ok()?;
    (e.source == "uia" && e.width > 0 && e.height > 0 && !e.role.is_empty()).then_some(e)
}

fn parse_tree(bytes: &[u8]) -> Option<Vec<UiElement>> {
    let rows: Vec<Value> = serde_json::from_slice(bytes).ok()?;
    let useful = |e: &UiElement| {
        e.focused
            || !e.label.trim().is_empty()
            || e.value.is_some()
            || !matches!(e.role.as_str(), "pane" | "group" | "window" | "text")
    };
    Some(rows.into_iter().filter_map(element).filter(useful).take(LIMIT).collect())
}

/// The element under the point, then its ancestors up to the control it is in.
fn parse_hit(bytes: &[u8]) -> Vec<UiElement> {
    let rows: Vec<Value> = serde_json::from_slice(bytes).unwrap_or_default();
    rows.into_iter().filter_map(element).collect()
}

pub(super) fn observation(
    app: String,
    window_title: String,
    frame: Screenshot,
    tree: Option<Vec<UiElement>>,
) -> ScreenObservation {
    let elements = tree.unwrap_or_default();
    let mut capabilities = vec!["screenshot".into()];
    if !elements.is_empty() {
        capabilities.push("uia".into());
    }
    ScreenObservation {
        app,
        window_title,
        screenshot: Some(frame),
        elements,
        screen_hash: String::new(),
        capabilities,
    }
}

// Only an explicit lack of pattern support may trigger a click/type fallback.
fn ready(line: &str, expected: &UiElement) -> Result<bool> {
    let mut reply: Value = serde_json::from_str(line)
        .map_err(|_| NodeError::ComputerUse("UI Automation did not respond".into()))?;
    let target = reply.get_mut("target").and_then(|row| element(row.take()));
    if !target.is_some_and(|e| {
        e.enabled
            && e.role == expected.role
            && e.label == expected.label
            && (e.x, e.y, e.width, e.height)
                == (expected.x, expected.y, expected.width, expected.height)
    }) {
        return Err(NodeError::Conflict("UI Automation target changed; observe again".into()));
    }
    reply["supported"]
        .as_bool()
        .ok_or_else(|| NodeError::ComputerUse("invalid UI Automation reply".into()))
}

#[cfg(windows)]
use {
    std::{process::Stdio, time::Duration},
    tokio::{process::Command, time::timeout},
};

#[cfg(windows)]
const TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(windows)]
fn command(mode: &str, x: i32, y: i32) -> Command {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .env("KAME_MODE", mode)
        .env("KAME_X", x.to_string())
        .env("KAME_Y", y.to_string())
        .env("KAME_LIMIT", LIMIT.to_string())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    cmd
}

#[cfg(windows)]
pub(super) async fn tree(window: isize) -> Option<Vec<UiElement>> {
    if window == 0 {
        return None;
    }
    let mut cmd = command("tree", 0, 0);
    cmd.env("KAME_WINDOW", window.to_string());
    let output = timeout(TIMEOUT, cmd.output()).await.ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    parse_tree(&output.stdout)
}

#[cfg(windows)]
pub(super) async fn hit_test(x: i32, y: i32) -> Vec<UiElement> {
    match timeout(TIMEOUT, command("hit", x, y).output()).await {
        Ok(Ok(output)) if output.status.success() => parse_hit(&output.stdout),
        _ => Vec::new(),
    }
}

#[cfg(windows)]
pub(super) async fn action(
    expected: &UiElement,
    x: i32,
    y: i32,
    value: Option<&str>,
    authorize: impl std::future::Future<Output = Result<()>>,
) -> Result<bool> {
    use base64::{prelude::BASE64_STANDARD, Engine};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mode = if value.is_some() { "set" } else { "invoke" };
    let mut child = command(mode, x, y).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    timeout(TIMEOUT, async {
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).await?;
        let supported = ready(&line, expected)?;

        // No script interpolation or command-line exposure. EOF cancels the pending action.
        let input = format!("{}\n", BASE64_STANDARD.encode(value.unwrap_or_default()));
        authorize.await?;
        if !supported {
            return Ok(false);
        }
        child.stdin.take().unwrap().write_all(input.as_bytes()).await?;
        if !child.wait().await?.success() {
            return Err(NodeError::ComputerUse("UI Automation action failed".into()));
        }
        Ok(true)
    })
    .await
    .map_err(|_| NodeError::ComputerUse("UI Automation action timed out".into()))?
}

#[cfg(windows)]
const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
try {
    Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class KameDpi { [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context); }'
    [void][KameDpi]::SetProcessDpiAwarenessContext([IntPtr](-4))
} catch {}
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
function Clip([string]$s) {
    if ($s.Length -gt 256) { return $s.Substring(0,256) }
    return $s
}
function Describe($node) {
    $c = $node.Current
    $r = $c.BoundingRectangle
    if ($c.IsOffscreen -or $r.IsEmpty -or $r.Width -le 0 -or $r.Height -le 0) { return }
    foreach ($v in @($r.X,$r.Y,$r.Width,$r.Height)) {
        if ([double]::IsInfinity($v) -or [double]::IsNaN($v) -or $v -lt [int]::MinValue -or $v -gt [int]::MaxValue) { return }
    }
    $value = $null
    if (!$c.IsPassword) {
        try {
            $v = $node.GetCurrentPropertyValue([Windows.Automation.ValuePattern]::ValueProperty, $true)
            if ($v -is [string]) { $value = Clip $v }
        } catch {}
    }
    $role = $c.ControlType.ProgrammaticName.Split('.')[-1].ToLowerInvariant()
    if ($role -eq 'button') {
        try {
            $state = $node.GetCurrentPropertyValue([Windows.Automation.AutomationProperty]::LookupById(30096))
            if ([int]$state -band 0x100) { $role = 'default button' }
        } catch {}
    }
    return @{
        id=''; source='uia'; role=$role
        label=Clip $c.Name; value=$value; enabled=$c.IsEnabled; focused=$c.HasKeyboardFocus
        x=[int]$r.X; y=[int]$r.Y; width=[int]$r.Width; height=[int]$r.Height
    }
}
# An icon or text inside a button is not what acts on a click. List what was hit
# and its ancestors up to the first control, or only the former without one.
$controls = 'Button','CheckBox','ComboBox','DataItem','Edit','Hyperlink','ListItem','MenuItem',
    'RadioButton','Slider','Spinner','SplitButton','TabItem','TreeItem'
function Chain($node) {
    $found = [Collections.Generic.List[object]]::new()
    try {
        $at = $node
        while ($at -and $found.Count -lt 8) {
            $found.Add($at)
            if ($controls -contains $at.Current.ControlType.ProgrammaticName.Split('.')[-1]) {
                return ,$found.ToArray()
            }
            $at = [Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($at)
        }
    } catch {}
    return ,@($node)
}
function Visit($node, $depth) {
    $script:visited++
    try {
        $row = Describe $node
        if ($row) { $rows.Add($row) }
    } catch {}
    if ($depth -ge 12) { return }
    try {
        $child = $walker.GetFirstChild($node)
        while ($child -and $visited -lt 600 -and $rows.Count -lt $limit -and $clock.ElapsedMilliseconds -lt 1800) {
            Visit $child ($depth+1)
            $child = $walker.GetNextSibling($child)
        }
    } catch {}
}
$mode = $env:KAME_MODE
if ($mode -eq 'tree') {
    $root = [Windows.Automation.AutomationElement]::FromHandle([IntPtr]([long]$env:KAME_WINDOW))
    $walker = [Windows.Automation.TreeWalker]::ControlViewWalker
    $rows = [Collections.Generic.List[object]]::new()
    $visited = 0
    $limit = [int]$env:KAME_LIMIT
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Visit $root 0
    [Console]::WriteLine((ConvertTo-Json -InputObject $rows -Compress))
    exit 0
}
$point = [Windows.Point]::new([int]$env:KAME_X, [int]$env:KAME_Y)
$chain = Chain ([Windows.Automation.AutomationElement]::FromPoint($point))
if ($mode -eq 'hit') {
    $rows = @($chain | ForEach-Object { try { Describe $_ } catch {} })
    [Console]::WriteLine((ConvertTo-Json -InputObject $rows -Compress))
    exit 0
}
$node = $chain[-1]
try { $row = Describe $node } catch { exit 1 }
if (!$row) { exit 1 }
$pattern = $null
if ($mode -eq 'set') {
    $supported = $node.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)
    if ($supported -and $pattern.Current.IsReadOnly) { $supported = $false }
} else {
    $supported = $node.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)
}
[Console]::WriteLine((ConvertTo-Json -InputObject @{target=$row; supported=$supported} -Compress))
if (!$supported) { exit 0 }
$line = [Console]::ReadLine()
if ($null -eq $line) { exit 1 }
if ($mode -eq 'set') {
    $pattern.SetValue([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($line)))
} else {
    $pattern.Invoke()
}
exit 0
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row() -> Value {
        json!({"id":"","source":"uia","role":"edit","label":"이름","value":"거북이",
               "enabled":true,"focused":true,"x":-40,"y":20,"width":80,"height":30})
    }

    #[test]
    fn keeps_physical_bounds_and_state_but_skips_empty_or_broken_rows() {
        let mut pane = row();
        pane["role"] = json!("pane");
        pane["label"] = json!(" ");
        pane["value"] = Value::Null;
        pane["focused"] = json!(false);
        let mut hidden = row();
        hidden["width"] = json!(0);
        let mut disabled = row();
        disabled["enabled"] = json!(false);
        let rows = json!([null, {}, pane, hidden, disabled]);
        let elements = parse_tree(rows.to_string().as_bytes()).unwrap();
        assert_eq!(elements.len(), 1);
        let e = &elements[0];
        assert_eq!((e.x, e.y, e.width, e.height), (-40, 20, 80, 30));
        assert_eq!(e.label, "이름");
        assert_eq!(e.value.as_deref(), Some("거북이"));
        assert!(e.focused && !e.enabled && e.id.is_empty());
    }

    #[test]
    fn a_hit_lists_the_child_before_its_control() {
        let mut icon = row();
        icon["role"] = json!("image");
        icon["label"] = json!("");
        let hit = parse_hit(json!([icon, null, row()]).to_string().as_bytes());
        let roles: Vec<_> = hit.iter().map(|e| e.role.as_str()).collect();
        assert_eq!(roles, ["image", "edit"]);
        assert!(parse_hit(b"[]").is_empty() && parse_hit(b"").is_empty());
    }

    #[test]
    fn bounds_tree_and_keeps_frame_when_uia_fails() {
        let rows = serde_json::to_vec(&vec![row(); LIMIT + 1]).unwrap();
        assert_eq!(parse_tree(&rows).unwrap().len(), LIMIT);
        let frame = Screenshot {
            mime_type: "image/jpeg".into(),
            data_base64: "abc".into(),
            width: 1280,
            height: 720,
            scale: 0.5,
        };
        let obs = observation("app".into(), "title".into(), frame.clone(), parse_tree(b"invalid"));
        assert_eq!(obs.capabilities, ["screenshot"]);
        assert!(obs.elements.is_empty());
        assert_eq!(obs.screenshot, Some(frame));
    }

    #[test]
    fn only_unsupported_patterns_on_the_same_target_allow_fallback() {
        let mut expected = element(row()).unwrap();
        expected.id = "e42".into();
        let mut reply = json!({"target": row(), "supported": true});
        assert!(ready(&reply.to_string(), &expected).unwrap());
        reply["supported"] = json!(false);
        assert!(!ready(&reply.to_string(), &expected).unwrap());
        reply["target"]["label"] = json!("다른 이름");
        assert!(matches!(ready(&reply.to_string(), &expected), Err(NodeError::Conflict(_))));
        for bad in ["", "null", "[]", "{}"] {
            assert!(ready(bad, &expected).is_err());
        }
    }
}
