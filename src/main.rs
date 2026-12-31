use std::fs;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, Submenu};
use ksni::{Handle, Status, ToolTip, Tray, TrayMethods};
use serde_json::{json, Value};

const REFRESH_OUTPUTS: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Output {
    name: String,
    model: String,
    focused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Active {
    pid: i32,
    source: String,
    destination: String,
}

struct MirrorTray {
    outputs: Vec<Output>,
    primary: Option<String>,
    active: Option<Active>,
    outputs_checked: Option<Instant>,
    last_error: String,
}

impl MirrorTray {
    fn new() -> Self {
        let mut tray = Self {
            outputs: Vec::new(),
            primary: None,
            active: None,
            outputs_checked: None,
            last_error: String::new(),
        };
        tray.refresh_outputs();
        tray.refresh_active();
        tray
    }

    // -- state -------------------------------------------------------------

    fn status_text(&self) -> String {
        match &self.active {
            Some(active) => format!(
                "Espejando {} en {}",
                active.source, active.destination
            ),
            None => "Sin espejo".to_string(),
        }
    }

    fn tick(&mut self) -> bool {
        let mut changed = false;
        if self
            .outputs_checked
            .is_none_or(|at| at.elapsed() >= REFRESH_OUTPUTS)
        {
            changed |= self.refresh_outputs();
        }
        changed |= self.refresh_active();
        changed
    }

    fn refresh_active(&mut self) -> bool {
        let active = read_active();
        if active != self.active {
            self.active = active;
            true
        } else {
            false
        }
    }

    fn refresh_outputs(&mut self) -> bool {
        self.outputs_checked = Some(Instant::now());
        let mut outputs = Vec::new();
        match Command::new("umbriel").args(["outputs", "--json"]).output() {
            Ok(completed) if completed.status.success() => {
                match serde_json::from_slice::<Value>(&completed.stdout) {
                    Ok(raw) => {
                        let payload = match raw {
                            Value::Object(mut object) => {
                                if let Some(ok) = object.remove("ok") {
                                    ok
                                } else if let Some(list) = object.remove("outputs") {
                                    list
                                } else {
                                    Value::Object(object)
                                }
                            }
                            other => other,
                        };
                        if let Some(items) = payload.as_array() {
                            for item in items {
                                let Some(name) = item.get("name").and_then(Value::as_str) else {
                                    continue;
                                };
                                if item.get("enabled").and_then(Value::as_bool) == Some(false) {
                                    continue;
                                }
                                outputs.push(Output {
                                    name: name.to_string(),
                                    model: item
                                        .get("model")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string(),
                                    focused: item
                                        .get("focused")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false),
                                });
                            }
                        }
                    }
                    Err(err) => self.last_error = err.to_string(),
                }
            }
            Ok(completed) => {
                self.last_error = String::from_utf8_lossy(&completed.stderr)
                    .trim()
                    .to_string();
            }
            Err(err) => self.last_error = err.to_string(),
        }

        let mut primary = read_mandara_primary();
        if primary.is_none() {
            primary = outputs
                .iter()
                .find(|output| output.focused)
                .map(|output| output.name.clone());
        }
        if primary.is_none() {
            primary = outputs.first().map(|output| output.name.clone());
        }

        let changed = outputs != self.outputs || primary != self.primary;
        self.outputs = outputs;
        self.primary = primary;
        changed
    }

    // -- wl-mirror ---------------------------------------------------------

    fn start_mirror(&mut self, source: &str, destination: &str) {
        if source.is_empty() || destination.is_empty() || source == destination {
            return;
        }
        self.stop_mirror(false);
        let log_path = log_path();
        if let Some(parent) = log_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path);
        let stderr = match log {
            Ok(file) => Stdio::from(file),
            Err(_) => Stdio::null(),
        };
        let child = Command::new("wl-mirror")
            .args([
                "--fullscreen-output",
                destination,
                "--scaling",
                "fit",
                "--no-show-cursor",
                source,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr)
            .process_group(0)
            .spawn();
        match child {
            Ok(child) => {
                let active = Active {
                    pid: child.id() as i32,
                    source: source.to_string(),
                    destination: destination.to_string(),
                };
                let contents = json!({
                    "pid": active.pid,
                    "source": active.source,
                    "destination": active.destination,
                });
                let _ = fs::write(pidfile_path(), contents.to_string());
                self.active = Some(active);
                self.last_error.clear();
            }
            Err(err) => {
                self.last_error = err.to_string();
                self.active = None;
            }
        }
    }

    fn stop_mirror(&mut self, _notify: bool) {
        if let Some(active) = read_active() {
            unsafe {
                libc::kill(active.pid, libc::SIGTERM);
            }
            for _ in 0..10 {
                if !process_alive(active.pid) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if process_alive(active.pid) {
                unsafe {
                    libc::kill(active.pid, libc::SIGKILL);
                }
            }
        }
        let _ = fs::remove_file(pidfile_path());
        self.active = None;
    }
}

impl Tray for MirrorTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "spacium-mirror".to_string()
    }

    fn title(&self) -> String {
        "Espejo de pantalla".to_string()
    }

    fn icon_name(&self) -> String {
        "video-display-symbolic".to_string()
    }

    fn status(&self) -> Status {
        Status::Active
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: "video-display-symbolic".to_string(),
            title: "Espejo de pantalla".to_string(),
            description: self.status_text(),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items = Vec::new();
        items.push(
            StandardItem {
                label: self.status_text(),
                enabled: false,
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Detener espejo".to_string(),
                enabled: self.active.is_some(),
                activate: Box::new(|this: &mut Self, _| this.stop_mirror(true)),
                ..Default::default()
            }
            .into(),
        );
        items.push(MenuItem::Separator);

        if self.outputs.len() < 2 {
            items.push(
                StandardItem {
                    label: "Se necesitan al menos dos monitores".to_string(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            return items;
        }

        for dst in &self.outputs {
            let mut sources: Vec<&Output> = self
                .outputs
                .iter()
                .filter(|output| output.name != dst.name)
                .collect();
            sources.sort_by_key(|output| {
                (
                    self.primary.as_deref() != Some(output.name.as_str()),
                    output.name.clone(),
                )
            });
            let mut submenu = Vec::new();
            for src in sources {
                let is_active = matches!(
                    &self.active,
                    Some(active) if active.source == src.name && active.destination == dst.name
                );
                let mut label = output_label(src);
                if self.primary.as_deref() == Some(src.name.as_str()) {
                    label.push_str(" (principal)");
                }
                let source = src.name.clone();
                let destination = dst.name.clone();
                submenu.push(
                    CheckmarkItem {
                        label,
                        checked: is_active,
                        activate: Box::new(move |this: &mut Self, _| {
                            if is_active {
                                this.stop_mirror(true);
                            } else {
                                this.start_mirror(&source, &destination);
                            }
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            items.push(
                Submenu {
                    label: format!("Espejar en {}", output_label(dst)),
                    submenu,
                    ..Default::default()
                }
                .into(),
            );
        }
        items
    }

    fn menu_about_to_show(&mut self) {
        self.refresh_outputs();
        self.refresh_active();
    }
}

fn output_label(output: &Output) -> String {
    if !output.model.is_empty() && !output.name.to_lowercase().contains(&output.model.to_lowercase())
    {
        format!("{} ({})", output.name, output.model)
    } else {
        output.name.clone()
    }
}

fn pidfile_path() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    runtime.join(format!("spacium-mirror-{}.json", unsafe { libc::getuid() }))
}

fn log_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("spacium").join("mirror.log")
}

fn process_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let proc_dir = PathBuf::from("/proc").join(pid.to_string());
    if !proc_dir.exists() {
        return false;
    }
    match fs::read(proc_dir.join("cmdline")) {
        Ok(bytes) => {
            let cmdline = String::from_utf8_lossy(&bytes);
            cmdline.contains("wl-mirror")
        }
        Err(_) => false,
    }
}

fn read_active() -> Option<Active> {
    let text = fs::read_to_string(pidfile_path()).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let pid = value.get("pid")?.as_i64()? as i32;
    let source = value.get("source")?.as_str()?.to_string();
    let destination = value.get("destination")?.as_str()?.to_string();
    if source.is_empty() || destination.is_empty() || !process_alive(pid) {
        let _ = fs::remove_file(pidfile_path());
        return None;
    }
    Some(Active {
        pid,
        source,
        destination,
    })
}

fn read_mandara_primary() -> Option<String> {
    let path = PathBuf::from(std::env::var_os("HOME")?).join(".config/mandara/config.toml");
    let text = fs::read_to_string(path).ok()?;
    let mut in_displays = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_displays = line == "[displays]";
            continue;
        }
        if !in_displays {
            continue;
        }
        let Some(rest) = line.strip_prefix("primary") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let value = rest.trim();
        if let Some(value) = value.strip_prefix('"').and_then(|v| v.split('"').next()) {
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let tray = MirrorTray::new();
    // Mandara owns the StatusNotifierWatcher; start before it does and let
    // ksni register the item when the watcher appears.
    let handle: Handle<MirrorTray> = tray.assume_sni_available(true).spawn().await?;
    loop {
        tokio::time::sleep(TICK).await;
        handle
            .update(|tray: &mut MirrorTray| {
                tray.tick();
            })
            .await;
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("spacium-mirror-tray: {err}");
        std::process::exit(1);
    }
}
