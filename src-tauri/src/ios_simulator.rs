//! The iOS Simulator, for the panel beside the chat and for the agent.
//!
//! Apple's `simctl`, which comes with Xcode, starts devices, installs and opens
//! apps and takes the picture. It can neither touch the screen nor say what is on
//! it. AXe does that (<https://github.com/cameroncooke/AXe>), once the user has
//! installed it. Both get their arguments one by one, never through a shell.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

/// How the user installs the program that touches and reads the screen.
pub const INSTALL_AXE: &str = "brew install cameroncooke/axe/axe";

const QUICK: Duration = Duration::from_secs(20);
/// A device that starts for the first time prepares its data for minutes.
const START: Duration = Duration::from_secs(300);
const INSTALL: Duration = Duration::from_secs(180);
/// How long an app gets to react before the screen is read again.
const SETTLE: Duration = Duration::from_millis(800);
const MAX_ELEMENTS: usize = 150;
const RETURN_KEY: &str = "40";

pub struct Tools {
    xcrun: PathBuf,
    plutil: PathBuf,
    axe: Option<PathBuf>,
}

/// What this Mac has. `None` without Xcode, and on every other system.
pub fn tools() -> Option<Tools> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    // Asked first, because without developer tools `xcrun` opens a window that
    // offers to install them.
    let selected = run(Path::new("/usr/bin/xcode-select"), &["-p"], None, QUICK).ok()?;
    let developer = PathBuf::from(String::from_utf8(selected).ok()?.trim());
    if !developer.join("usr/bin/simctl").is_file() {
        return None;
    }
    Some(Tools {
        xcrun: "/usr/bin/xcrun".into(),
        plutil: "/usr/bin/plutil".into(),
        // An app does not get the `PATH` of the user's shell.
        axe: ["/opt/homebrew/bin/axe", "/usr/local/bin/axe"]
            .into_iter()
            .map(PathBuf::from)
            .find(|path| path.is_file()),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Device {
    pub udid: String,
    pub name: String,
    /// Such as "iOS 26.2".
    pub system: String,
    pub running: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct Element {
    element: usize,
    kind: String,
    name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    value: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    disabled: bool,
    #[serde(skip)]
    center: (f64, f64),
}

/// What is on the screen of a device, in points.
#[derive(Clone, Debug)]
pub struct Screen {
    device: String,
    width: f64,
    height: f64,
    elements: Vec<Element>,
    not_listed: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Devices,
    Start,
    Stop,
    /// Installs an app that was built for the simulator, and opens it.
    Install {
        path: PathBuf,
    },
    Launch {
        app: String,
    },
    OpenUrl {
        url: String,
    },
    Read,
    Tap {
        element: usize,
    },
    Type {
        text: String,
        submit: bool,
    },
    Scroll {
        direction: String,
    },
    Home,
}

impl Screen {
    /// What the user is told that an element is.
    pub fn describe(&self, number: usize) -> Option<String> {
        let element = self.elements.iter().find(|entry| entry.element == number)?;
        Some(format!("{:?} ({})", element.name, element.kind))
    }
}

impl Tools {
    pub fn can_touch(&self) -> bool {
        self.axe.is_some()
    }

    fn simctl(&self, args: &[&str], timeout: Duration) -> Result<Vec<u8>, String> {
        run(&self.xcrun, &[&["simctl"], args].concat(), None, timeout)
    }

    fn axe(&self, device: &Device, args: &[&str], input: Option<&str>) -> Result<Vec<u8>, String> {
        let axe = self.axe.as_ref().ok_or_else(|| {
            format!("This needs AXe. The user can install it with: {INSTALL_AXE}")
        })?;
        run(
            axe,
            &[args, &["--udid", device.udid.as_str()]].concat(),
            input,
            QUICK,
        )
    }

    pub fn devices(&self) -> Result<Vec<Device>, String> {
        parse_devices(&self.simctl(&["list", "devices", "-j"], QUICK)?)
    }

    /// The device with this name or id, or else the one that runs.
    fn device(&self, wanted: Option<&str>) -> Result<Device, String> {
        let devices = self.devices()?;
        let wanted = wanted.map(str::trim).filter(|wanted| !wanted.is_empty());
        let found = devices
            .iter()
            .filter(|device| match wanted {
                Some(wanted) => {
                    device.udid.eq_ignore_ascii_case(wanted)
                        || device.name.eq_ignore_ascii_case(wanted)
                }
                None => device.running,
            })
            // The same name exists once per system. Take the one that runs, or
            // the newest, which is listed last.
            .max_by_key(|device| device.running);
        found.cloned().ok_or_else(|| match wanted {
            Some(wanted) => format!("There is no simulator called \"{wanted}\""),
            None => "No simulator is running. Start one first.".to_string(),
        })
    }

    fn start(&self, device: &Device) -> Result<(), String> {
        // Starts the device if it has to, and returns once it is ready.
        self.simctl(&["bootstatus", &device.udid, "-b"], START)
            .map(|_| ())
    }

    fn install(&self, device: &Device, app: &Path) -> Result<String, String> {
        let path = app.to_str().ok_or("The app's path is not readable text")?;
        if !app.is_absolute() || !path.ends_with(".app") || !app.is_dir() {
            return Err(format!("{path} is not an app built for the simulator"));
        }
        let info = app.join("Info.plist");
        let id = run(
            &self.plutil,
            &[
                "-extract",
                "CFBundleIdentifier",
                "raw",
                "-o",
                "-",
                &info.to_string_lossy(),
            ],
            None,
            QUICK,
        )?;
        let id = String::from_utf8_lossy(&id).trim().to_string();
        self.simctl(&["install", &device.udid, path], INSTALL)?;
        self.launch(device, &id)?;
        Ok(id)
    }

    /// Opens an app from its beginning, also when it is open already.
    fn launch(&self, device: &Device, app: &str) -> Result<(), String> {
        let sound = app
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'));
        if !sound || app.is_empty() || app.starts_with('-') {
            return Err(format!("\"{app}\" is not the identifier of an app"));
        }
        let _ = self.simctl(&["terminate", &device.udid, app], QUICK);
        self.simctl(&["launch", &device.udid, app], QUICK)
            .map(|_| ())
    }

    fn open_url(&self, device: &Device, url: &str) -> Result<(), String> {
        let url = tauri::Url::parse(url).map_err(|error| format!("{url}: {error}"))?;
        if url.scheme() == "file" {
            return Err("Only web addresses and links of apps can be opened".to_string());
        }
        self.simctl(&["openurl", &device.udid, url.as_str()], QUICK)
            .map(|_| ())
    }

    fn read(&self, device: &Device) -> Result<Screen, String> {
        parse_screen(device, &self.axe(device, &["describe-ui"], None)?)
    }

    fn tap(&self, device: &Device, (x, y): (f64, f64)) -> Result<(), String> {
        let (x, y) = (points(x), points(y));
        self.axe(device, &["tap", "-x", &x, "-y", &y], None)
            .map(|_| ())
    }

    fn type_text(&self, device: &Device, text: &str, submit: bool) -> Result<(), String> {
        if !text.is_empty() {
            self.axe(device, &["type", "--stdin"], Some(text))?;
        }
        if submit {
            self.axe(device, &["key", RETURN_KEY], None)?;
        }
        Ok(())
    }

    fn home(&self, device: &Device) -> Result<(), String> {
        self.axe(device, &["button", "home"], None).map(|_| ())
    }

    fn picture(&self, device: &Device) -> Result<Vec<u8>, String> {
        let file = std::env::temp_dir().join(format!("lm-simulator-{}.jpg", uuid::Uuid::new_v4()));
        let taken = self
            .simctl(
                &[
                    "io",
                    &device.udid,
                    "screenshot",
                    "--type=jpeg",
                    &file.to_string_lossy(),
                ],
                QUICK,
            )
            .and_then(|_| std::fs::read(&file).map_err(|error| error.to_string()));
        let _ = std::fs::remove_file(&file);
        taken
    }

    /// One step of the agent. `last` is the screen it saw last, which is what the
    /// number of an element refers to.
    pub fn carry_out(
        &self,
        action: &Action,
        device: Option<&str>,
        last: &mut Option<Screen>,
    ) -> Result<Value, String> {
        if *action == Action::Devices {
            return Ok(json!({ "devices": self.devices()? }));
        }
        let device = self.device(device)?;
        let mut installed = None;
        match action {
            Action::Devices | Action::Read => {}
            Action::Start => self.start(&device)?,
            Action::Stop => {
                self.simctl(&["shutdown", &device.udid], QUICK)?;
                return Ok(json!({ "stopped": device.name }));
            }
            Action::Install { path } => installed = Some(self.install(&device, path)?),
            Action::Launch { app } => self.launch(&device, app)?,
            Action::OpenUrl { url } => self.open_url(&device, url)?,
            Action::Tap { element } => {
                let center = last
                    .as_ref()
                    .filter(|screen| screen.device == device.udid)
                    .and_then(|screen| {
                        screen
                            .elements
                            .iter()
                            .find(|entry| entry.element == *element)
                    })
                    .map(|entry| entry.center)
                    .ok_or_else(|| {
                        format!("There is no element {element}. Read the screen first.")
                    })?;
                self.tap(&device, center)?;
            }
            Action::Type { text, submit } => self.type_text(&device, text, *submit)?,
            Action::Scroll { direction } => {
                // AXe names where the finger goes, which is the other way.
                let gesture = match direction.as_str() {
                    "up" => "scroll-down",
                    "down" => "scroll-up",
                    "left" => "scroll-right",
                    "right" => "scroll-left",
                    _ => return Err("scroll goes up, down, left or right".to_string()),
                };
                self.axe(&device, &["gesture", gesture], None)?;
            }
            Action::Home => self.home(&device)?,
        }
        let mut result = json!({ "device": device.name });
        if let Some(app) = installed {
            result["app"] = app.into();
        }
        if !self.can_touch() {
            result["screen"] =
                format!("Cannot be read without AXe. The user can install it with: {INSTALL_AXE}")
                    .into();
            return Ok(result);
        }
        if *action != Action::Read {
            std::thread::sleep(SETTLE);
        }
        let screen = self.read(&device)?;
        result["elements"] = json!(screen.elements);
        if screen.not_listed > 0 {
            result["elements_not_listed"] = screen.not_listed.into();
        }
        *last = Some(screen);
        Ok(result)
    }
}

fn points(value: f64) -> String {
    format!("{:.1}", value.max(0.0))
}

fn parse_devices(list: &[u8]) -> Result<Vec<Device>, String> {
    let list: Value = serde_json::from_slice(list)
        .map_err(|error| format!("The list of simulators could not be read: {error}"))?;
    let mut devices = Vec::new();
    for (runtime, entries) in list["devices"].as_object().into_iter().flatten() {
        // com.apple.CoreSimulator.SimRuntime.iOS-26-2
        let name = runtime.rsplit('.').next().unwrap_or(runtime);
        let Some(version) = name.strip_prefix("iOS-") else {
            continue;
        };
        for entry in entries.as_array().into_iter().flatten() {
            let (Some(udid), Some(name)) = (entry["udid"].as_str(), entry["name"].as_str()) else {
                continue;
            };
            if entry["isAvailable"] == false {
                continue;
            }
            devices.push((
                version
                    .split('-')
                    .map(|part| part.parse().unwrap_or(0))
                    .collect::<Vec<u32>>(),
                Device {
                    udid: udid.to_string(),
                    name: name.to_string(),
                    system: format!("iOS {}", version.replace('-', ".")),
                    running: entry["state"] == "Booted",
                },
            ));
        }
    }
    devices.sort_by(|(left, _), (right, _)| left.cmp(right));
    Ok(devices.into_iter().map(|(_, device)| device).collect())
}

fn parse_screen(device: &Device, tree: &[u8]) -> Result<Screen, String> {
    let tree: Value = serde_json::from_slice(tree)
        .map_err(|error| format!("The screen could not be read: {error}"))?;
    let roots = match tree {
        Value::Array(roots) => roots,
        root => vec![root],
    };
    let frame = |node: &Value| {
        let side = |name: &str| node["frame"][name].as_f64();
        Some((side("x")?, side("y")?, side("width")?, side("height")?))
    };
    let (_, _, width, height) = roots
        .first()
        .and_then(frame)
        .filter(|(_, _, width, height)| *width > 0.0 && *height > 0.0)
        .ok_or("The screen could not be read: it has no size")?;
    let mut screen = Screen {
        device: device.udid.clone(),
        width,
        height,
        elements: Vec::new(),
        not_listed: 0,
    };
    let text = |value: &Value| -> String {
        let text = value.as_str().map(str::to_string);
        let text = text.or_else(|| value.is_number().then(|| value.to_string()));
        let words = text.unwrap_or_default();
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        words.chars().take(200).collect()
    };
    let mut open: Vec<&Value> = roots.iter().rev().collect();
    while let Some(node) = open.pop() {
        open.extend(node["children"].as_array().into_iter().flatten().rev());
        let kind = node["type"].as_str().unwrap_or("Element");
        let name = [&node["AXLabel"], &node["title"], &node["AXUniqueId"]]
            .into_iter()
            .map(text)
            .find(|name| !name.is_empty())
            .unwrap_or_default();
        let value = text(&node["AXValue"]);
        if kind == "Application" || (name.is_empty() && value.is_empty()) {
            continue;
        }
        let Some((x, y, w, h)) = frame(node) else {
            continue;
        };
        let center = (x + w / 2.0, y + h / 2.0);
        let on_screen = (0.0..width).contains(&center.0) && (0.0..height).contains(&center.1);
        if !on_screen || screen.elements.len() == MAX_ELEMENTS {
            screen.not_listed += 1;
            continue;
        }
        screen.elements.push(Element {
            element: screen.elements.len() + 1,
            kind: kind.to_string(),
            name,
            value,
            disabled: node["enabled"] == false,
            center,
        });
    }
    Ok(screen)
}

/// Runs a program to its end and returns what it printed.
fn run(
    program: &Path,
    args: &[&str],
    input: Option<&str>,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{name} could not be started: {error}"))?;
    if let (Some(mut stdin), Some(input)) = (child.stdin.take(), input) {
        // A program that does not want it says why itself.
        let _ = stdin.write_all(input.as_bytes());
    }
    // Read while it runs, or a full pipe would stop it.
    fn collect(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    }
    let printed = collect(child.stdout.take());
    let complaints = collect(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{name} did not finish in time"));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let printed = printed.join().unwrap_or_default();
    if status.success() {
        return Ok(printed);
    }
    let complaints = complaints.join().unwrap_or_default();
    let complaints = String::from_utf8_lossy(&complaints);
    match complaints.trim() {
        "" => Err(format!("{name} failed: {status}")),
        reason => Err(reason.chars().take(1000).collect()),
    }
}

// ----------------------------------------------------------------- the panel

#[derive(Serialize)]
pub struct SimulatorView {
    devices: Vec<Device>,
    can_touch: bool,
    install_axe: &'static str,
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Touch {
    /// Parts of the picture's width and height, from 0 to 1.
    Tap {
        x: f64,
        y: f64,
    },
    Swipe {
        from: (f64, f64),
        to: (f64, f64),
    },
    Type {
        text: String,
        submit: bool,
    },
    Home,
}

/// The size of each device's screen in points, which AXe takes a moment to say.
/// Turning a device changes it.
static SIZES: Mutex<Option<HashMap<(String, bool), (f64, f64)>>> = Mutex::new(None);

async fn with_tools<T: Send + 'static>(
    work: impl FnOnce(Tools) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        work(tools().ok_or("The iOS Simulator needs a Mac with Xcode")?)
    })
    .await
    .map_err(|error| error.to_string())?
}

impl Tools {
    fn touch(&self, device: &Device, touch: Touch, landscape: bool) -> Result<(), String> {
        let place = |(x, y): (f64, f64)| -> Result<(f64, f64), String> {
            let key = (device.udid.clone(), landscape);
            let known = SIZES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_default()
                .get(&key)
                .copied();
            let (width, height) = match known {
                Some(size) => size,
                None => {
                    let screen = self.read(device)?;
                    let size = (screen.width, screen.height);
                    SIZES
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get_or_insert_default()
                        .insert(key, size);
                    size
                }
            };
            Ok((x.clamp(0.0, 1.0) * width, y.clamp(0.0, 1.0) * height))
        };
        match touch {
            Touch::Tap { x, y } => self.tap(device, place((x, y))?),
            Touch::Swipe { from, to } => {
                let (from, to) = (place(from)?, place(to)?);
                self.axe(
                    device,
                    &[
                        "swipe",
                        "--start-x",
                        &points(from.0),
                        "--start-y",
                        &points(from.1),
                        "--end-x",
                        &points(to.0),
                        "--end-y",
                        &points(to.1),
                    ],
                    None,
                )
                .map(|_| ())
            }
            Touch::Type { text, submit } => self.type_text(device, &text, submit),
            Touch::Home => self.home(device),
        }
    }
}

#[tauri::command]
pub async fn ios_simulator_available() -> bool {
    tauri::async_runtime::spawn_blocking(|| tools().is_some())
        .await
        .unwrap_or(false)
}

#[tauri::command]
pub async fn ios_simulator_view() -> Result<SimulatorView, String> {
    with_tools(|tools| {
        Ok(SimulatorView {
            devices: tools.devices()?,
            can_touch: tools.can_touch(),
            install_axe: INSTALL_AXE,
        })
    })
    .await
}

#[tauri::command]
pub async fn ios_simulator_run(udid: String, on: bool) -> Result<(), String> {
    with_tools(move |tools| {
        let device = tools.device(Some(&udid))?;
        if on {
            tools.start(&device)
        } else {
            tools.simctl(&["shutdown", &device.udid], QUICK).map(|_| ())
        }
    })
    .await
}

#[tauri::command]
pub async fn ios_simulator_install(udid: String, path: PathBuf) -> Result<(), String> {
    with_tools(move |tools| {
        tools
            .install(&tools.device(Some(&udid))?, &path)
            .map(|_| ())
    })
    .await
}

/// The screen as a JPEG.
#[tauri::command]
pub async fn ios_simulator_picture(udid: String) -> Result<tauri::ipc::Response, String> {
    with_tools(move |tools| tools.picture(&known(udid)))
        .await
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
pub async fn ios_simulator_touch(
    udid: String,
    touch: Touch,
    landscape: bool,
) -> Result<(), String> {
    with_tools(move |tools| tools.touch(&known(udid), touch, landscape)).await
}

/// A device of the list the panel already has: asking for the list again would
/// make every touch wait. An id that does not exist is refused by the programs.
fn known(udid: String) -> Device {
    Device {
        udid: udid.trim_start_matches('-').to_string(),
        name: String::new(),
        system: String::new(),
        running: true,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Stand-ins that write down how they were called and print a file.
    struct StandIns {
        root: PathBuf,
        tools: Tools,
    }

    impl StandIns {
        fn new(with_axe: bool) -> Self {
            let root = std::env::temp_dir().join(format!("lm-simulator-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join("Shop.app")).unwrap();
            std::fs::write(root.join("devices"), DEVICES).unwrap();
            std::fs::write(root.join("screen"), SCREEN).unwrap();
            let program = |name: &str, body: &str| {
                let path = root.join(name);
                let script = format!(
                    "#!/bin/sh\ncd '{}'\necho \"{name} $*\" >> calls\n{body}\n",
                    root.display()
                );
                std::fs::write(&path, script).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
                path
            };
            let xcrun = program(
                "xcrun",
                "case \"$2\" in list) cat devices;; io) for file; do :; done; printf JPEG > \"$file\";; \
                 terminate) echo 'not running' >&2; exit 3;; openurl) echo 'No app opens this' >&2; exit 4;; esac",
            );
            let plutil = program("plutil", "echo com.example.shop");
            let axe = program(
                "axe",
                "case \"$1\" in describe-ui) cat screen;; type) cat >> typed;; esac",
            );
            let tools = Tools {
                xcrun,
                plutil,
                axe: with_axe.then_some(axe),
            };
            Self { root, tools }
        }

        fn calls(&self) -> Vec<String> {
            let calls = std::fs::read_to_string(self.root.join("calls")).unwrap_or_default();
            let _ = std::fs::remove_file(self.root.join("calls"));
            calls
                .lines()
                .filter(|call| !call.contains("list devices"))
                .map(str::to_string)
                .collect()
        }
    }

    impl Drop for StandIns {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const DEVICES: &str = r#"{"devices":{
        "com.apple.CoreSimulator.SimRuntime.iOS-26-2":[
            {"udid":"NEW","name":"iPhone 17","state":"Shutdown","isAvailable":true},
            {"udid":"ON","name":"iPad Air","state":"Booted","isAvailable":true}],
        "com.apple.CoreSimulator.SimRuntime.iOS-9-3":[
            {"udid":"OLD","name":"iPhone 17","state":"Shutdown","isAvailable":true},
            {"udid":"GONE","name":"iPhone 5","state":"Shutdown","isAvailable":false}],
        "com.apple.CoreSimulator.SimRuntime.watchOS-26-2":[
            {"udid":"WATCH","name":"Watch","state":"Booted","isAvailable":true}]}}"#;

    const SCREEN: &str = r#"[{"type":"Application","AXLabel":"Shop","frame":{"x":0,"y":0,"width":400,"height":800},"children":[
        {"type":"Group","AXLabel":null,"frame":{"x":0,"y":0,"width":400,"height":100},"children":[
            {"type":"StaticText","AXLabel":"Your  cart\n","frame":{"x":0,"y":0,"width":400,"height":40},"enabled":true}]},
        {"type":"TextField","AXLabel":"Voucher","AXValue":"SAVE","frame":{"x":0,"y":100,"width":200,"height":40},"enabled":true},
        {"type":"Button","AXLabel":"Pay","frame":{"x":100,"y":700,"width":200,"height":50},"enabled":false},
        {"type":"Button","AXLabel":"Below","frame":{"x":100,"y":900,"width":200,"height":50},"enabled":true}]}]"#;

    #[test]
    fn devices_are_found_by_name_and_the_newest_or_running_one_wins() {
        let stand_ins = StandIns::new(false);
        let devices = stand_ins.tools.devices().unwrap();
        let listed: Vec<_> = devices
            .iter()
            .map(|device| (device.udid.as_str(), device.system.as_str()))
            .collect();
        assert_eq!(
            listed,
            [("OLD", "iOS 9.3"), ("NEW", "iOS 26.2"), ("ON", "iOS 26.2")]
        );
        let found = |wanted| stand_ins.tools.device(wanted).map(|device| device.udid);
        assert_eq!(found(Some("iphone 17")).unwrap(), "NEW");
        assert_eq!(found(Some("OLD")).unwrap(), "OLD");
        assert_eq!(found(None).unwrap(), "ON");
        assert!(found(Some("iPhone 5")).is_err());
    }

    #[test]
    fn the_agent_reads_the_screen_and_taps_what_it_read() {
        let stand_ins = StandIns::new(true);
        let mut last = None;
        let mut step = |action| stand_ins.tools.carry_out(&action, None, &mut last);
        assert!(step(Action::Tap { element: 3 })
            .unwrap_err()
            .contains("Read the screen"));
        let screen = step(Action::Read).unwrap();
        assert_eq!(
            screen,
            json!({ "device": "iPad Air", "elements_not_listed": 1, "elements": [
                { "element": 1, "kind": "StaticText", "name": "Your cart" },
                { "element": 2, "kind": "TextField", "name": "Voucher", "value": "SAVE" },
                { "element": 3, "kind": "Button", "name": "Pay", "disabled": true },
            ]})
        );
        stand_ins.calls();
        step(Action::Tap { element: 3 }).unwrap();
        step(Action::Type {
            text: "$(id) ü".to_string(),
            submit: true,
        })
        .unwrap();
        step(Action::Scroll {
            direction: "down".to_string(),
        })
        .unwrap();
        assert!(step(Action::Scroll {
            direction: "in --udid X".to_string()
        })
        .is_err());
        assert_eq!(
            stand_ins.calls(),
            [
                "axe tap -x 200.0 -y 725.0 --udid ON",
                "axe describe-ui --udid ON",
                "axe type --stdin --udid ON",
                "axe key 40 --udid ON",
                "axe describe-ui --udid ON",
                "axe gesture scroll-up --udid ON",
                "axe describe-ui --udid ON",
            ]
        );
        assert_eq!(
            std::fs::read_to_string(stand_ins.root.join("typed")).unwrap(),
            "$(id) ü"
        );
        assert_eq!(last.unwrap().describe(3).unwrap(), "\"Pay\" (Button)");
    }

    #[test]
    fn apps_are_installed_and_opened_without_axe_too() {
        let stand_ins = StandIns::new(false);
        let step = |action| stand_ins.tools.carry_out(&action, None, &mut None);
        let app = stand_ins.root.join("Shop.app");
        let result = step(Action::Install { path: app.clone() }).unwrap();
        assert_eq!(result["app"], "com.example.shop");
        assert!(result["screen"].as_str().unwrap().contains(INSTALL_AXE));
        assert_eq!(
            stand_ins.calls()[1..],
            [
                format!("xcrun simctl install ON {}", app.display()),
                "xcrun simctl terminate ON com.example.shop".to_string(),
                "xcrun simctl launch ON com.example.shop".to_string(),
            ]
        );
        for refused in [
            Action::Install {
                path: stand_ins.root.join("missing.app"),
            },
            Action::Install {
                path: "Shop.app".into(),
            },
            Action::Launch {
                app: "--console".to_string(),
            },
            Action::OpenUrl {
                url: "file:///etc/passwd".to_string(),
            },
            Action::Read,
        ] {
            let read = refused == Action::Read;
            assert!(step(refused).is_err() || read);
        }
        assert!(stand_ins.calls().is_empty());
        let unopened = step(Action::OpenUrl {
            url: "shop://cart".to_string(),
        });
        assert_eq!(unopened.unwrap_err(), "No app opens this");
    }

    #[test]
    fn a_touch_on_the_picture_lands_at_the_same_place_on_the_screen() {
        let stand_ins = StandIns::new(true);
        // Its own id, because the sizes are kept for the whole process.
        let device = known(uuid::Uuid::new_v4().to_string());
        let touch = |touch| stand_ins.tools.touch(&device, touch, false).unwrap();
        touch(Touch::Tap { x: 0.5, y: 0.25 });
        touch(Touch::Swipe {
            from: (0.5, 0.9),
            to: (0.5, -1.0),
        });
        touch(Touch::Home);
        let udid = &device.udid;
        assert_eq!(
            stand_ins.calls(),
            [
                format!("axe describe-ui --udid {udid}"),
                format!("axe tap -x 200.0 -y 200.0 --udid {udid}"),
                format!("axe swipe --start-x 200.0 --start-y 720.0 --end-x 200.0 --end-y 0.0 --udid {udid}"),
                format!("axe button home --udid {udid}"),
            ]
        );
        assert_eq!(stand_ins.tools.picture(&device).unwrap(), b"JPEG");
    }

    #[test]
    fn a_program_that_hangs_is_stopped() {
        let stand_ins = StandIns::new(false);
        std::fs::write(&stand_ins.tools.plutil, "#!/bin/sh\nexec sleep 30\n").unwrap();
        let started = Instant::now();
        let ended = run(
            &stand_ins.tools.plutil,
            &[],
            None,
            Duration::from_millis(200),
        );
        assert!(ended.unwrap_err().contains("in time"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
