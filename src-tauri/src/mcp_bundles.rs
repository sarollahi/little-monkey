//! Installs MCP servers that come as one file, an MCP bundle (`.mcpb`, earlier
//! `.dxt`): a ZIP with the server, everything it needs, and a `manifest.json`
//! that says how to start it and what to ask the user.
//! <https://github.com/modelcontextprotocol/mcpb/blob/main/MANIFEST.md>
//!
//! Installing happens in two steps. [`mcp_bundle_open`] only reads the file and
//! describes it. [`mcp_bundle_install`] unpacks it after the user has agreed,
//! and refuses a file that is no longer the one that was described. The result
//! is an ordinary entry in `mcp_servers.json`, so connecting, permissions and
//! the tool allowlist work as for any other server.
//!
//! What the user marks as secret goes to the system keychain. The entry then
//! holds the manifest's own placeholder, `${user_config.<key>}`, which
//! [`with_secrets`] fills in right before the server starts.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::Manager;

use crate::mcp::{McpServerEntry, McpTransport};
use crate::profiles::ProfileScopedPaths;
use crate::safe_zip::{SafeZip, ZipLimits};
use crate::AppState;

/// `<profile data>/mcp-bundles/<server id>/` holds [`RECORD_FILE`] and one
/// folder with the unpacked bundle.
const DIR_NAME: &str = "mcp-bundles";
const RECORD_FILE: &str = "bundle.json";
const MANIFEST_FILE: &str = "manifest.json";
const MAX_ID_CHARS: usize = 32;
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
const LIMITS: ZipLimits = ZipLimits {
    entries: 60_000,
    member_bytes: 512 * 1024 * 1024,
    total_bytes: 1024 * 1024 * 1024,
    // More than the format can reach, because the sizes above are the limit.
    compression_ratio: 1_100,
};

const PLATFORM: &str = if cfg!(target_os = "macos") {
    "darwin"
} else if cfg!(windows) {
    "win32"
} else {
    "linux"
};

#[derive(Debug, Deserialize)]
struct Manifest {
    manifest_version: Option<String>,
    /// The name of the field when the files were called `.dxt`.
    dxt_version: Option<String>,
    name: String,
    display_name: Option<String>,
    version: String,
    #[serde(default)]
    description: String,
    author: Author,
    license: Option<String>,
    #[serde(default)]
    privacy_policies: Vec<String>,
    server: Server,
    #[serde(default)]
    tools: Vec<BundleTool>,
    #[serde(default)]
    tools_generated: bool,
    #[serde(default)]
    compatibility: Compatibility,
    #[serde(default, deserialize_with = "in_order")]
    user_config: Vec<(String, Field)>,
}

#[derive(Debug, Deserialize)]
struct Author {
    name: String,
}

#[derive(Debug, Deserialize)]
struct Server {
    #[serde(rename = "type")]
    kind: String,
    mcp_config: Option<LaunchConfig>,
}

#[derive(Debug, Default, Clone, Deserialize)]
struct LaunchConfig {
    #[serde(default)]
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    platform_overrides: BTreeMap<String, LaunchOverride>,
}

#[derive(Debug, Default, Clone, Deserialize)]
struct LaunchOverride {
    command: Option<String>,
    args: Option<Vec<String>>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
struct Compatibility {
    #[serde(default)]
    platforms: Vec<String>,
    #[serde(default)]
    runtimes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleTool {
    name: String,
    #[serde(default)]
    description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FieldKind {
    String,
    Number,
    Boolean,
    Directory,
    File,
}

#[derive(Debug, Clone, Deserialize)]
struct Field {
    #[serde(rename = "type")]
    kind: FieldKind,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    default: Value,
    #[serde(default)]
    multiple: bool,
    #[serde(default)]
    sensitive: bool,
    min: Option<f64>,
    max: Option<f64>,
}

impl Field {
    fn is_secret(&self) -> bool {
        self.sensitive && self.kind == FieldKind::String
    }
}

/// Keeps the settings in the order in which the author wrote them.
fn in_order<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<(String, Field)>, D::Error> {
    struct Visitor;
    impl<'de> serde::de::Visitor<'de> for Visitor {
        type Value = Vec<(String, Field)>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("an object with one entry per setting")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut fields = Vec::new();
            while let Some(entry) = map.next_entry()? {
                fields.push(entry);
            }
            Ok(fields)
        }
    }
    deserializer.deserialize_map(Visitor)
}

/// One setting, as the form shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleField {
    key: String,
    kind: FieldKind,
    title: String,
    description: String,
    required: bool,
    multiple: bool,
    secret: bool,
    /// What to fill in first: the value from the last time, or the default.
    value: Value,
    /// A secret from the last time is still in the keychain.
    saved: bool,
    min: Option<f64>,
    max: Option<f64>,
}

/// What the user sees before anything is installed.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundlePreview {
    path: String,
    sha256: String,
    title: String,
    version: String,
    description: String,
    author: String,
    license: Option<String>,
    privacy_policies: Vec<String>,
    tools: Vec<BundleTool>,
    more_tools: bool,
    /// The program and its arguments, as the manifest has them.
    command: String,
    fields: Vec<BundleField>,
    /// A program the bundle needs and that is not on this computer.
    missing_program: Option<String>,
    installed_version: Option<String>,
}

/// What is remembered about an installed bundle.
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    name: String,
    version: String,
    sha256: String,
    folder: String,
    /// Everything but the secrets.
    values: BTreeMap<String, Value>,
    /// The settings whose values are in the keychain.
    secrets: Vec<String>,
}

/// The folders a manifest can refer to.
#[derive(Debug, Clone, Default)]
struct Folders {
    home: String,
    desktop: String,
    documents: String,
    downloads: String,
}

impl Folders {
    fn of(app: &tauri::AppHandle) -> Self {
        let text = |path: tauri::Result<PathBuf>| {
            path.map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        Self {
            home: text(app.path().home_dir()),
            desktop: text(app.path().desktop_dir()),
            documents: text(app.path().document_dir()),
            downloads: text(app.path().download_dir()),
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        match name {
            "HOME" => Some(&self.home),
            "DESKTOP" => Some(&self.desktop),
            "DOCUMENTS" => Some(&self.documents),
            "DOWNLOADS" => Some(&self.downloads),
            "pathSeparator" | "/" => Some(std::path::MAIN_SEPARATOR_STR),
            _ => None,
        }
    }
}

trait SecretStore {
    fn get(&self, id: &str, key: &str) -> Option<String>;
    fn set(&self, id: &str, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, id: &str, key: &str);
}

struct Keychain;

impl Keychain {
    /// Server ids contain no colon, so this cannot be another server's entry.
    fn entry(id: &str, key: &str) -> keyring::Result<keyring::Entry> {
        let service = crate::profiles::keychain_service("com.littlemonkey.app");
        keyring::Entry::new(&service, &format!("mcp:{id}:user_config:{key}"))
    }
}

impl SecretStore for Keychain {
    fn get(&self, id: &str, key: &str) -> Option<String> {
        Self::entry(id, key).ok()?.get_password().ok()
    }

    fn set(&self, id: &str, key: &str, value: &str) -> Result<(), String> {
        Self::entry(id, key)
            .and_then(|entry| entry.set_password(value))
            .map_err(|error| format!("Failed to save a setting in the system keychain: {error}"))
    }

    fn delete(&self, id: &str, key: &str) {
        let _ = Self::entry(id, key).and_then(|entry| entry.delete_credential());
    }
}

/// Replaces every `${name}` that `value` knows and leaves the others alone.
/// What is filled in is not looked at again.
fn fill<'a>(template: &'a str, mut value: impl FnMut(&str) -> Option<String>) -> Cow<'a, str> {
    if !template.contains("${") {
        return Cow::Borrowed(template);
    }
    let mut filled = String::new();
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        filled.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find('}').map_or(rest.len(), |end| end + 1);
        let name = rest[2..end].trim_end_matches('}');
        filled.push_str(&value(name).unwrap_or_else(|| rest[..end].to_string()));
        rest = &rest[end..];
    }
    filled.push_str(rest);
    Cow::Owned(filled)
}

/// The name of the setting, when `text` is one placeholder and nothing else.
fn only_setting(text: &str) -> Option<&str> {
    text.strip_prefix("${user_config.")?
        .strip_suffix('}')
        .filter(|key| valid_key(key))
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 100
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path)
        .map_err(|error| format!("Failed to read {}: {error}", path.display()))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err("The extension is larger than 256 MB".to_string());
    }
    std::fs::read(path).map_err(|error| format!("Failed to read {}: {error}", path.display()))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_manifest(zip: &SafeZip<'_>) -> Result<Manifest, String> {
    let bytes = zip
        .read(MANIFEST_FILE)
        .map_err(|error| error.to_string())?
        .ok_or("This is not an MCP extension: it has no manifest.json")?;
    let text = String::from_utf8(bytes).map_err(|_| "The manifest is not UTF-8".to_string())?;
    let manifest: Manifest = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("The extension's manifest is not valid: {error}"))?;

    let format = manifest
        .manifest_version
        .as_ref()
        .or(manifest.dxt_version.as_ref())
        .ok_or("The extension's manifest does not say which version of the format it uses")?;
    if !format.starts_with("0.") {
        return Err(format!(
            "The extension uses version {format} of the format, which this app does not know"
        ));
    }
    let platforms = &manifest.compatibility.platforms;
    if !platforms.is_empty() && !platforms.iter().any(|name| name == PLATFORM) {
        return Err(format!(
            "The extension does not run on this system, only on: {}",
            platforms.join(", ")
        ));
    }
    if manifest.server.kind == "uv" {
        return Err(
            "The extension wants the app to install Python packages with uv, which is not supported"
                .to_string(),
        );
    }
    if launch_config(&manifest).command.trim().is_empty() {
        return Err("The extension's manifest does not say how to start it".to_string());
    }
    if let Some((key, _)) = manifest.user_config.iter().find(|(key, _)| !valid_key(key)) {
        return Err(format!("The setting name {key:?} is not valid"));
    }
    Ok(manifest)
}

fn launch_config(manifest: &Manifest) -> LaunchConfig {
    let mut config = manifest.server.mcp_config.clone().unwrap_or_default();
    if let Some(here) = config.platform_overrides.remove(PLATFORM) {
        config.command = here.command.unwrap_or(config.command);
        config.args = here.args.unwrap_or(config.args);
        config.env.extend(here.env);
    }
    config
}

fn on_path(program: &str) -> bool {
    let endings: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|folder| {
            endings
                .iter()
                .any(|ending| folder.join(format!("{program}{ending}")).is_file())
        })
    })
}

/// Many systems have Python only under the name with its version.
fn known_name(command: &str, on_path: impl Fn(&str) -> bool) -> &str {
    if command == "python" && !on_path("python") && on_path("python3") {
        "python3"
    } else {
        command
    }
}

fn bundle_dir(data_root: &Path, id: &str) -> PathBuf {
    data_root.join(DIR_NAME).join(id)
}

fn read_record(folder: &Path) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(folder.join(RECORD_FILE)).ok()?).ok()
}

fn slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.chars() {
        if slug.len() >= MAX_ID_CHARS {
            break;
        }
        if character.is_ascii_alphanumeric() || character == '_' {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() { "extension" } else { slug }.to_string()
}

/// The server id for a bundle, with its entry if it is already installed. An id
/// that another server has is never taken over.
fn find_place(
    data_root: &Path,
    servers: &[McpServerEntry],
    name: &str,
) -> (String, Option<(McpServerEntry, Record)>) {
    let base = slug(name);
    let mut number = 1;
    loop {
        let id = if number == 1 {
            base.clone()
        } else {
            format!("{base}-{number}")
        };
        let Some(entry) = servers.iter().find(|entry| entry.id == id) else {
            return (id, None);
        };
        if let Some(record) = read_record(&bundle_dir(data_root, &id)) {
            if record.name == name {
                return (id, Some((entry.clone(), record)));
            }
        }
        number += 1;
    }
}

fn preview(
    data_root: &Path,
    servers: &[McpServerEntry],
    folders: &Folders,
    path: &Path,
    secrets: &dyn SecretStore,
) -> Result<BundlePreview, String> {
    let bytes = read_file(path)?;
    let zip = SafeZip::open(&bytes, &LIMITS).map_err(|error| error.to_string())?;
    let manifest = read_manifest(&zip)?;
    let config = launch_config(&manifest);
    let (id, installed) = find_place(data_root, servers, &manifest.name);

    let missing_program = {
        let command = known_name(&config.command, on_path);
        let is_own = command.contains(['/', '\\', '$']) || zip.names().any(|name| name == command);
        (!is_own && !on_path(command)).then(|| {
            match manifest.compatibility.runtimes.get(&manifest.server.kind) {
                Some(version) => format!("{command} {version}"),
                None => command.to_string(),
            }
        })
    };
    let fields = manifest
        .user_config
        .iter()
        .map(|(key, field)| {
            let record = installed.as_ref().map(|(_, record)| record);
            let value = match record.and_then(|record| record.values.get(key)) {
                Some(value) => value.clone(),
                None => fill_value(&field.default, folders),
            };
            let secret = field.is_secret();
            BundleField {
                key: key.clone(),
                kind: field.kind,
                title: if field.title.is_empty() {
                    key.clone()
                } else {
                    field.title.clone()
                },
                description: field.description.clone(),
                required: field.required,
                multiple: field.multiple,
                secret,
                value: if secret { Value::Null } else { value },
                saved: secret
                    && record.is_some_and(|record| record.secrets.contains(key))
                    && secrets.get(&id, key).is_some(),
                min: field.min,
                max: field.max,
            }
        })
        .collect();
    Ok(BundlePreview {
        path: path.to_string_lossy().into_owned(),
        sha256: digest(&bytes),
        title: manifest.display_name.unwrap_or(manifest.name),
        version: manifest.version,
        description: manifest.description,
        author: manifest.author.name,
        license: manifest.license,
        privacy_policies: manifest.privacy_policies,
        tools: manifest.tools,
        more_tools: manifest.tools_generated,
        command: std::iter::once(config.command)
            .chain(config.args)
            .collect::<Vec<_>>()
            .join(" "),
        fields,
        missing_program,
        installed_version: installed.map(|(_, record)| record.version),
    })
}

/// A default can name the user's folders, also inside a list.
fn fill_value(value: &Value, folders: &Folders) -> Value {
    match value {
        Value::String(text) => {
            Value::String(fill(text, |name| folders.get(name).map(str::to_string)).into_owned())
        }
        Value::Array(items) => items.iter().map(|item| fill_value(item, folders)).collect(),
        other => other.clone(),
    }
}

/// A checked setting, ready to be put into the command.
#[derive(Debug, PartialEq)]
enum Setting {
    Unset,
    Text(String),
    List(Vec<String>),
    Secret,
}

fn check_text(title: &str, kind: FieldKind, value: &Value) -> Result<Option<String>, String> {
    let text = value
        .as_str()
        .ok_or_else(|| format!("“{title}” has to be text"))?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    match kind {
        FieldKind::Directory if !Path::new(text).is_dir() => {
            Err(format!("“{title}”: there is no folder {text}"))
        }
        FieldKind::File if !Path::new(text).is_file() => {
            Err(format!("“{title}”: there is no file {text}"))
        }
        _ => Ok(Some(text.to_string())),
    }
}

fn check(key: &str, field: &Field, value: &Value, has_secret: bool) -> Result<Setting, String> {
    let title = if field.title.is_empty() {
        key
    } else {
        &field.title
    };
    let setting = match (value, field.kind) {
        (Value::Null, _) => Setting::Unset,
        (Value::Bool(on), FieldKind::Boolean) => Setting::Text(on.to_string()),
        (Value::Number(number), FieldKind::Number) => {
            let amount = number.as_f64().unwrap_or(f64::NAN);
            if field.min.is_some_and(|min| amount < min)
                || field.max.is_some_and(|max| amount > max)
            {
                return Err(format!("“{title}” is outside the allowed range"));
            }
            Setting::Text(number.to_string())
        }
        (_, FieldKind::Boolean | FieldKind::Number) => {
            return Err(format!("“{title}” has the wrong kind of value"));
        }
        (Value::Array(items), kind) if field.multiple => {
            let mut list = Vec::new();
            for item in items {
                list.extend(check_text(title, kind, item)?);
            }
            if list.is_empty() {
                Setting::Unset
            } else {
                Setting::List(list)
            }
        }
        (value, kind) => match check_text(title, kind, value)? {
            Some(_) if field.is_secret() => Setting::Secret,
            Some(text) if field.multiple => Setting::List(vec![text]),
            Some(text) => Setting::Text(text),
            None => Setting::Unset,
        },
    };
    match setting {
        Setting::Unset if has_secret => Ok(Setting::Secret),
        Setting::Unset if field.required => Err(format!("“{title}” is required")),
        setting => Ok(setting),
    }
}

/// How to start the bundle that is unpacked in `folder`.
fn transport(
    config: LaunchConfig,
    folder: &Path,
    folders: &Folders,
    settings: &BTreeMap<String, Setting>,
    on_path: impl Fn(&str) -> bool,
) -> McpTransport {
    let folder_text = folder.to_string_lossy();
    let fill = |template: &str| {
        fill(template, |name| {
            if name == "__dirname" {
                return Some(folder_text.to_string());
            }
            let Some(key) = name.strip_prefix("user_config.") else {
                return folders.get(name).map(str::to_string);
            };
            match settings.get(key)? {
                Setting::Unset => Some(String::new()),
                Setting::Text(text) => Some(text.clone()),
                Setting::List(list) => Some(list.join(",")),
                Setting::Secret => None,
            }
        })
        .into_owned()
    };
    // Manifests also name their own files without `${__dirname}`.
    let own_file = |text: String| {
        let path = Path::new(&text);
        let inside = !text.is_empty()
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        match folder.join(path) {
            full if inside && full.exists() => full.to_string_lossy().into_owned(),
            _ => text,
        }
    };

    let command = fill(&config.command);
    // Without a slash it is a program of the system, unless the bundle has a
    // file, not just a folder, of that name.
    let command = [command.clone(), format!("{command}.exe")]
        .into_iter()
        .take(if cfg!(windows) { 2 } else { 1 })
        .map(own_file)
        .find(|command| Path::new(command).is_file())
        .unwrap_or_else(|| known_name(&command, on_path).to_string());
    let args = config
        .args
        .iter()
        .flat_map(|arg| match only_setting(arg).map(|key| settings.get(key)) {
            Some(Some(Setting::List(list))) => list.clone(),
            _ if arg.contains('/') => vec![own_file(fill(arg))],
            _ => vec![fill(arg)],
        })
        .collect();
    let env = config
        .env
        .iter()
        .filter(|(_, value)| {
            !matches!(
                only_setting(value).map(|key| settings.get(key)),
                Some(Some(Setting::Unset))
            )
        })
        .map(|(name, value)| {
            let filled = fill(value);
            let value = if value.contains('/') {
                own_file(filled)
            } else {
                filled
            };
            (name.clone(), value)
        })
        .collect();
    McpTransport::Stdio { command, args, env }
}

fn unpack(zip: &SafeZip<'_>, folder: &Path) -> Result<(), String> {
    use std::io::Write;
    const FILE_TYPE: u32 = 0o170_000;
    const SYMLINK: u32 = 0o120_000;
    for name in zip.names() {
        if zip.unix_mode(name) & FILE_TYPE == SYMLINK {
            return Err(format!("The extension contains a link, {name}"));
        }
        // These mean something else to Windows than a file of that name.
        if cfg!(windows)
            && name
                .split('/')
                .any(|part| part.contains(':') || part.ends_with(['.', ' ']))
        {
            return Err(format!("The extension contains an invalid name, {name}"));
        }
        let failed = |error: std::io::Error| format!("Failed to unpack {name}: {error}");
        let bytes = zip.require(name).map_err(|error| error.to_string())?;
        let path = folder.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        // Refuses names that differ only in case where that is the same file.
        let mut file = std::fs::File::create_new(&path).map_err(failed)?;
        file.write_all(&bytes).map_err(failed)?;
        #[cfg(unix)]
        if zip.unix_mode(name) & 0o111 != 0 {
            make_executable(&path).map_err(failed)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)?.permissions().mode();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o755))
}

/// Unpacks the bundle and adds or updates its server. Returns the entry and the
/// folders of earlier versions, which can go once the server has stopped.
#[allow(clippy::too_many_arguments)]
fn install(
    state: &AppState,
    data_root: &Path,
    config_path: &Path,
    folders: &Folders,
    path: &Path,
    sha256: &str,
    values: &BTreeMap<String, Value>,
    secrets: &dyn SecretStore,
) -> Result<(McpServerEntry, Vec<PathBuf>), String> {
    let bytes = read_file(path)?;
    if digest(&bytes) != sha256 {
        return Err("The file has changed since you opened it. Open it again.".to_string());
    }
    let zip = SafeZip::open(&bytes, &LIMITS).map_err(|error| error.to_string())?;
    let manifest = read_manifest(&zip)?;
    let servers = crate::mcp::load_config_impl(config_path)?.servers;
    let (id, installed) = find_place(data_root, &servers, &manifest.name);

    let mut settings = BTreeMap::new();
    let mut new_secrets = Vec::new();
    let mut record = Record {
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        sha256: sha256.to_string(),
        folder: uuid::Uuid::new_v4().simple().to_string(),
        values: BTreeMap::new(),
        secrets: Vec::new(),
    };
    for (key, field) in &manifest.user_config {
        let value = values.get(key).unwrap_or(&Value::Null);
        let saved = field.is_secret()
            && installed
                .as_ref()
                .is_some_and(|(_, record)| record.secrets.contains(key))
            && secrets.get(&id, key).is_some();
        let setting = check(key, field, value, saved)?;
        if setting == Setting::Secret {
            record.secrets.push(key.clone());
            if let Some(text) = value.as_str().filter(|text| !text.trim().is_empty()) {
                new_secrets.push((key, text));
            }
        } else if !value.is_null() {
            record.values.insert(key.clone(), value.clone());
        }
        settings.insert(key.clone(), setting);
    }

    let home = bundle_dir(data_root, &id);
    let folder = home.join(&record.folder);
    let finish = || -> Result<McpServerEntry, String> {
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("Failed to create {}: {error}", folder.display()))?;
        unpack(&zip, &folder)?;
        let transport = transport(
            launch_config(&manifest),
            &folder,
            folders,
            &settings,
            on_path,
        );
        #[cfg(unix)]
        if let McpTransport::Stdio { command, .. } = &transport {
            if Path::new(command).starts_with(&folder) {
                make_executable(Path::new(command))
                    .map_err(|error| format!("Failed to prepare {command}: {error}"))?;
            }
        }
        for (key, value) in &new_secrets {
            secrets.set(&id, key, value)?;
        }
        let (tool_allowlist, timeout_secs) = installed
            .as_ref()
            .map(|(entry, _)| (entry.tool_allowlist.clone(), entry.timeout_secs))
            .unwrap_or_default();
        let entry = McpServerEntry {
            id: id.clone(),
            label: manifest
                .display_name
                .clone()
                .unwrap_or_else(|| manifest.name.clone()),
            transport,
            enabled: true,
            tool_allowlist,
            timeout_secs,
        };
        // Everything that can fail comes before the server list is changed.
        let record = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
        let new_record = home.join("bundle.json.new");
        std::fs::write(&new_record, record)
            .map_err(|error| format!("Failed to remember the extension: {error}"))?;
        if installed.is_some() {
            crate::mcp::update_server_with_state_impl(state, config_path, entry.clone(), None)?;
        } else {
            crate::mcp::add_server_with_state_impl(state, config_path, entry.clone(), None)?;
        }
        if let Err(error) = std::fs::rename(&new_record, home.join(RECORD_FILE)) {
            eprintln!("Failed to remember the MCP extension {id}: {error}");
        }
        Ok(entry)
    };
    let entry = finish().inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&folder);
    })?;

    if let Some((_, before)) = &installed {
        for key in &before.secrets {
            if !record.secrets.contains(key) {
                secrets.delete(&id, key);
            }
        }
    }
    let old = std::fs::read_dir(&home)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir() && *path != folder)
                .collect()
        })
        .unwrap_or_default();
    Ok((entry, old))
}

/// Deletes what installing the server `id` has put on disk and in the keychain.
/// Does nothing for a server that did not come from a bundle.
fn forget(data_root: &Path, id: &str, secrets: &dyn SecretStore) {
    let folder = bundle_dir(data_root, id);
    let Some(record) = read_record(&folder) else {
        return;
    };
    for key in &record.secrets {
        secrets.delete(id, key);
    }
    let _ = std::fs::remove_dir_all(folder);
}

/// Called after the server `id` was removed.
pub(crate) async fn removed(app: &tauri::AppHandle, id: &str) {
    if let Ok(data_root) = app.profile_data_dir() {
        let id = id.to_string();
        let _ =
            tauri::async_runtime::spawn_blocking(move || forget(&data_root, &id, &Keychain)).await;
    }
}

fn fill_secrets(
    id: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    secrets: &dyn SecretStore,
) -> Result<(Vec<String>, BTreeMap<String, String>), String> {
    let mut missing = None;
    let mut fill = |text: &String| {
        fill(text, |name| {
            let key = name.strip_prefix("user_config.")?;
            let value = secrets.get(id, key);
            if value.is_none() {
                missing = Some(key.to_string());
            }
            value
        })
        .into_owned()
    };
    let args = args.iter().map(&mut fill).collect();
    let env = env
        .iter()
        .map(|(name, value)| (name.clone(), fill(value)))
        .collect();
    match missing {
        None => Ok((args, env)),
        Some(key) => Err(format!(
            "The setting \"{key}\" of MCP server '{id}' is not in the system keychain. Install the extension again to enter it."
        )),
    }
}

/// The arguments and environment of a server with its secrets filled in.
pub(crate) fn with_secrets(
    id: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> Result<(Vec<String>, BTreeMap<String, String>), String> {
    fill_secrets(id, args, env, &Keychain)
}

fn data_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.profile_data_dir()
        .map_err(|error| format!("Failed to resolve app data dir: {error}"))
}

/// Reads an MCP bundle and describes it. Nothing is unpacked or started.
#[tauri::command]
pub async fn mcp_bundle_open(
    app: tauri::AppHandle,
    path: PathBuf,
) -> Result<BundlePreview, String> {
    let data_root = data_root(&app)?;
    let config_path = crate::mcp::config_file_path(&app)?;
    let folders = Folders::of(&app);
    tauri::async_runtime::spawn_blocking(move || {
        let servers = crate::mcp::load_config_impl(&config_path)?.servers;
        preview(&data_root, &servers, &folders, &path, &Keychain)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Installs the bundle that [`mcp_bundle_open`] described, or updates it.
/// `sha256` is the one from the description. Does not connect the server.
#[tauri::command]
pub async fn mcp_bundle_install(
    app: tauri::AppHandle,
    path: PathBuf,
    sha256: String,
    values: BTreeMap<String, Value>,
) -> Result<McpServerEntry, String> {
    let data_root = data_root(&app)?;
    let config_path = crate::mcp::config_file_path(&app)?;
    let folders = Folders::of(&app);
    let handle = app.clone();
    let (entry, old) = tauri::async_runtime::spawn_blocking(move || {
        install(
            handle.state::<AppState>().inner(),
            &data_root,
            &config_path,
            &folders,
            &path,
            &sha256,
            &values,
            &Keychain,
        )
    })
    .await
    .map_err(|error| error.to_string())??;
    crate::mcp::disconnect_impl(app.state::<AppState>().inner(), &entry.id).await;
    let _ = tauri::async_runtime::spawn_blocking(move || {
        for folder in old {
            let _ = std::fs::remove_dir_all(folder);
        }
    })
    .await;
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safe_zip::stored_zip;
    use serde_json::json;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Memory(RefCell<BTreeMap<String, String>>);

    impl SecretStore for Memory {
        fn get(&self, id: &str, key: &str) -> Option<String> {
            self.0.borrow().get(&format!("{id}/{key}")).cloned()
        }
        fn set(&self, id: &str, key: &str, value: &str) -> Result<(), String> {
            self.0
                .borrow_mut()
                .insert(format!("{id}/{key}"), value.to_string());
            Ok(())
        }
        fn delete(&self, id: &str, key: &str) {
            self.0.borrow_mut().remove(&format!("{id}/{key}"));
        }
    }

    /// A profile's data folder with a bundle beside it.
    struct Fixture {
        root: PathBuf,
        state: AppState,
        secrets: Memory,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("little-monkey-bundle-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join("data")).unwrap();
            Self {
                root,
                state: AppState::default(),
                secrets: Memory::default(),
            }
        }
        fn data(&self) -> PathBuf {
            self.root.join("data")
        }
        fn config(&self) -> PathBuf {
            self.data().join("mcp_servers.json")
        }
        fn servers(&self) -> Vec<McpServerEntry> {
            crate::mcp::load_config_impl(&self.config())
                .unwrap()
                .servers
        }
        fn write(&self, manifest: &Value, files: &[(&str, &[u8], u32)]) -> PathBuf {
            let manifest = manifest.to_string();
            let mut entries = vec![(MANIFEST_FILE, manifest.as_bytes(), 0o100644)];
            entries.extend_from_slice(files);
            let path = self.root.join("extension.mcpb");
            std::fs::write(&path, stored_zip(&entries)).unwrap();
            path
        }
        fn open(&self, path: &Path) -> Result<BundlePreview, String> {
            let folders = Folders {
                documents: "/home/me/Documents".to_string(),
                ..Folders::default()
            };
            preview(&self.data(), &self.servers(), &folders, path, &self.secrets)
        }
        fn install(
            &self,
            path: &Path,
            values: Value,
        ) -> Result<(McpServerEntry, Vec<PathBuf>), String> {
            install(
                &self.state,
                &self.data(),
                &self.config(),
                &Folders::default(),
                path,
                &digest(&std::fs::read(path).unwrap()),
                &serde_json::from_value(values).unwrap(),
                &self.secrets,
            )
        }
    }

    fn manifest(server: Value, user_config: Value) -> Value {
        json!({
            "manifest_version": "0.3",
            "name": "My Notes!",
            "display_name": "Notes",
            "version": "1.0.0",
            "description": "Reads notes",
            "author": { "name": "Ann" },
            "server": server,
            "user_config": user_config,
        })
    }

    fn node(args: Value, env: Value) -> Value {
        json!({ "type": "node", "entry_point": "server/index.js",
            "mcp_config": { "command": "node", "args": args, "env": env } })
    }

    fn stdio(entry: &McpServerEntry) -> (&str, &[String], &BTreeMap<String, String>) {
        match &entry.transport {
            McpTransport::Stdio { command, args, env } => (command, args, env),
            McpTransport::Http { .. } => panic!("not a local server"),
        }
    }

    fn unpacked(fixture: &Fixture, id: &str) -> PathBuf {
        let home = bundle_dir(&fixture.data(), id);
        home.join(read_record(&home).unwrap().folder)
    }

    #[test]
    fn a_bundle_becomes_a_server_and_its_secret_stays_off_the_disk() {
        let fixture = Fixture::new();
        let path = fixture.write(
            &manifest(
                node(
                    json!(["${__dirname}/server/index.js", "--limit", "${user_config.limit}",
                        "--note", "${user_config.note}", "${user_config.folders}", "server/a.json"]),
                    json!({ "TOKEN": "Bearer ${user_config.token}", "NOTE": "${user_config.note}",
                        "OTHER": "${something}" }),
                ),
                json!({
                    "token": { "type": "string", "title": "Token", "sensitive": true, "required": true },
                    "folders": { "type": "directory", "multiple": true, "default": ["${DOCUMENTS}/notes"] },
                    "limit": { "type": "number", "default": 5, "min": 1, "max": 10 },
                    "note": { "type": "string" },
                }),
            ),
            &[("server/index.js", b"//", 0o100644), ("server/a.json", b"{}", 0)],
        );

        let shown = fixture.open(&path).unwrap();
        assert_eq!(
            (shown.title.as_str(), shown.author.as_str()),
            ("Notes", "Ann")
        );
        assert!(shown
            .command
            .starts_with("node ${__dirname}/server/index.js"));
        assert_eq!(shown.installed_version, None);
        let keys: Vec<_> = shown
            .fields
            .iter()
            .map(|field| field.key.as_str())
            .collect();
        // `json!` sorts; `settings_keep_their_order` covers the order.
        assert_eq!(keys, ["folders", "limit", "note", "token"]);
        assert_eq!(shown.fields[0].value, json!(["/home/me/Documents/notes"]));
        assert!(shown.fields[3].secret && !shown.fields[3].saved);
        assert!(fixture.servers().is_empty(), "opening must not install");

        let one = fixture.root.join("one");
        let two = fixture.root.join("two");
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        let (entry, old) = fixture
            .install(
                &path,
                json!({ "token": "s3cret", "folders": [one, two], "limit": 7, "note": " " }),
            )
            .unwrap();
        assert!(old.is_empty());
        assert_eq!(
            (entry.id.as_str(), entry.label.as_str()),
            ("my-notes", "Notes")
        );
        assert_eq!(fixture.servers(), [entry.clone()]);

        let folder = unpacked(&fixture, "my-notes");
        let text = |path: PathBuf| path.to_string_lossy().into_owned();
        let (command, args, env) = stdio(&entry);
        assert_eq!(command, "node");
        assert_eq!(
            args,
            [
                format!("{}/server/index.js", folder.display()),
                "--limit".to_string(),
                "7".to_string(),
                "--note".to_string(),
                String::new(),
                text(one),
                text(two),
                text(folder.join("server/a.json")),
            ]
        );
        assert_eq!(env["TOKEN"], "Bearer ${user_config.token}");
        assert_eq!(env["OTHER"], "${something}");
        assert!(
            !env.contains_key("NOTE"),
            "an empty setting is not passed on"
        );

        let (_, env) = fill_secrets("my-notes", args, env, &fixture.secrets).unwrap();
        assert_eq!(env["TOKEN"], "Bearer s3cret");
        for file in walkdir::WalkDir::new(fixture.data()).into_iter().flatten() {
            if file.file_type().is_file() {
                let bytes = std::fs::read(file.path()).unwrap();
                assert!(
                    !bytes.windows(6).any(|part| part == b"s3cret"),
                    "{}",
                    file.path().display()
                );
            }
        }
    }

    #[test]
    fn an_update_keeps_what_the_user_chose_and_drops_the_old_files() {
        let fixture = Fixture::new();
        let settings = json!({
            "token": { "type": "string", "sensitive": true, "required": true },
            "mode": { "type": "string", "default": "slow" },
        });
        let mut description = manifest(
            node(
                json!(["${__dirname}/a.js"]),
                json!({ "T": "${user_config.token}" }),
            ),
            settings,
        );
        let path = fixture.write(&description, &[("a.js", b"1", 0)]);
        assert!(fixture
            .install(&path, json!({}))
            .unwrap_err()
            .contains("required"));
        assert!(fixture.servers().is_empty());
        let (mut entry, _) = fixture
            .install(&path, json!({ "token": "s3cret", "mode": "fast" }))
            .unwrap();
        let first = unpacked(&fixture, "my-notes");
        entry.tool_allowlist = Some(vec!["read".to_string()]);
        entry.timeout_secs = Some(5);
        crate::mcp::update_server_impl(&fixture.config(), entry, None).unwrap();

        description["version"] = json!("2.0.0");
        let path = fixture.write(&description, &[("a.js", b"2", 0)]);
        let shown = fixture.open(&path).unwrap();
        assert_eq!(shown.installed_version.as_deref(), Some("1.0.0"));
        assert_eq!(shown.fields[0].value, json!("fast"));
        assert!(shown.fields[1].saved);
        assert_eq!(
            shown.fields[1].value,
            Value::Null,
            "secrets are never shown"
        );

        let (entry, old) = fixture.install(&path, json!({ "mode": "fast" })).unwrap();
        assert_eq!(entry.tool_allowlist, Some(vec!["read".to_string()]));
        assert_eq!(entry.timeout_secs, Some(5));
        assert_eq!(old, [first]);
        assert_eq!(fixture.servers().len(), 1);
        assert_eq!(
            fixture.secrets.get("my-notes", "token").as_deref(),
            Some("s3cret")
        );

        forget(&fixture.data(), "my-notes", &fixture.secrets);
        assert!(!bundle_dir(&fixture.data(), "my-notes").exists());
        assert!(fixture.secrets.0.borrow().is_empty());
    }

    #[test]
    fn a_bundle_never_takes_over_another_server() {
        let fixture = Fixture::new();
        let other = McpServerEntry {
            id: "my-notes".to_string(),
            label: "Mine".to_string(),
            transport: McpTransport::Http {
                url: "https://example.com".to_string(),
            },
            enabled: true,
            tool_allowlist: None,
            timeout_secs: None,
        };
        crate::mcp::add_server_impl(&fixture.config(), other.clone(), None).unwrap();
        let path = fixture.write(&manifest(node(json!([]), json!({})), json!({})), &[]);
        let (entry, _) = fixture.install(&path, json!({})).unwrap();
        assert_eq!(entry.id, "my-notes-2");
        assert_eq!(fixture.servers(), [other, entry]);

        // Removing a server that is not from a bundle touches nothing.
        forget(&fixture.data(), "my-notes", &fixture.secrets);
        assert!(bundle_dir(&fixture.data(), "my-notes-2").exists());
    }

    #[test]
    fn a_file_that_changed_after_it_was_shown_is_not_installed() {
        let fixture = Fixture::new();
        let path = fixture.write(&manifest(node(json!([]), json!({})), json!({})), &[]);
        let shown = fixture.open(&path).unwrap();
        fixture.write(
            &manifest(node(json!(["--other"]), json!({})), json!({})),
            &[],
        );
        let error = install(
            &fixture.state,
            &fixture.data(),
            &fixture.config(),
            &Folders::default(),
            &path,
            &shown.sha256,
            &BTreeMap::new(),
            &fixture.secrets,
        )
        .unwrap_err();
        assert!(error.contains("changed"), "{error}");
        assert!(!fixture.data().join(DIR_NAME).exists());
    }

    #[test]
    fn what_cannot_run_here_is_refused_with_a_reason() {
        let fixture = Fixture::new();
        let refused = |change: &dyn Fn(&mut Value)| {
            let mut manifest = manifest(node(json!([]), json!({})), json!({}));
            change(&mut manifest);
            fixture
                .open(&fixture.write(&manifest, &[]))
                .err()
                .unwrap_or_default()
        };
        assert_eq!(refused(&|_| ()), "");
        assert!(
            refused(&|m| m["compatibility"] = json!({ "platforms": ["amiga"] })).contains("amiga")
        );
        assert_eq!(
            refused(&|m| m["compatibility"] = json!({ "platforms": [PLATFORM, "amiga"] })),
            ""
        );
        assert!(refused(&|m| m["server"]["type"] = json!("uv")).contains("uv"));
        assert!(refused(&|m| m["manifest_version"] = json!("1.0")).contains("1.0"));
        assert!(refused(&|m| m["manifest_version"] = Value::Null).contains("version"));
        assert!(refused(&|m| m["server"] = json!({ "type": "node" })).contains("start"));
        assert!(
            refused(&|m| m["user_config"] = json!({ "a b": { "type": "string" } })).contains("a b")
        );
        assert_eq!(
            refused(&|m| {
                m["manifest_version"] = Value::Null;
                m["dxt_version"] = json!("0.1");
            }),
            ""
        );

        let empty = fixture.root.join("empty.mcpb");
        std::fs::write(&empty, stored_zip(&[("a", b"", 0)])).unwrap();
        assert!(fixture.open(&empty).unwrap_err().contains("manifest.json"));

        let link = fixture.write(
            &manifest(node(json!([]), json!({})), json!({})),
            &[("link", b"/etc/passwd", 0o120777)],
        );
        assert!(fixture
            .install(&link, json!({}))
            .unwrap_err()
            .contains("link"));
        assert!(fixture.servers().is_empty());
        let left: Vec<_> = std::fs::read_dir(bundle_dir(&fixture.data(), "my-notes"))
            .unwrap()
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn settings_are_checked() {
        let field = |field: Value| serde_json::from_value::<Field>(field).unwrap();
        let number = field(json!({ "type": "number", "title": "Limit", "min": 1, "max": 3 }));
        let result = |field: &Field, value: Value| check("key", field, &value, false);
        assert_eq!(
            result(&number, json!(2)),
            Ok(Setting::Text("2".to_string()))
        );
        assert!(result(&number, json!(4)).unwrap_err().contains("Limit"));
        assert!(result(&number, json!("2")).is_err());
        assert_eq!(result(&number, Value::Null), Ok(Setting::Unset));

        let boolean = field(json!({ "type": "boolean", "required": true }));
        assert_eq!(
            result(&boolean, json!(false)),
            Ok(Setting::Text("false".to_string()))
        );
        assert!(result(&boolean, Value::Null).unwrap_err().contains("key"));

        let folder = field(json!({ "type": "directory" }));
        assert!(result(&folder, json!("/no/such/folder")).is_err());
        assert!(
            result(&folder, json!(["/"])).is_err(),
            "only one is allowed"
        );

        let secret = field(json!({ "type": "string", "sensitive": true, "required": true }));
        assert_eq!(result(&secret, json!("x")), Ok(Setting::Secret));
        assert!(result(&secret, json!(" ")).is_err());
        assert_eq!(
            check("key", &secret, &Value::Null, true),
            Ok(Setting::Secret)
        );
    }

    #[test]
    fn settings_keep_their_order() {
        let text = r#"{ "manifest_version": "0.2", "name": "n", "version": "1", "author": { "name": "a" },
            "server": { "type": "binary", "mcp_config": { "command": "run" } },
            "user_config": { "z": { "type": "string" }, "a": { "type": "file" }, "m": { "type": "boolean" } } }"#;
        let manifest: Manifest = serde_json::from_str(text).unwrap();
        let keys: Vec<_> = manifest
            .user_config
            .iter()
            .map(|(key, _)| key.as_str())
            .collect();
        assert_eq!(keys, ["z", "a", "m"]);
    }

    #[test]
    fn only_known_placeholders_are_filled_in_and_only_once() {
        let value = |name: &str| (name == "a").then(|| "${b} é".to_string());
        assert_eq!(fill("x ${a}${b}", value), "x ${b} é${b}");
        assert_eq!(fill("${a", |_| None), "${a");
        assert_eq!(fill("$a", value), "$a");
        assert!(fill_secrets(
            "id",
            &["${user_config.gone}".to_string()],
            &BTreeMap::new(),
            &Memory::default()
        )
        .unwrap_err()
        .contains("gone"));
    }

    #[test]
    fn python_is_found_under_its_other_name() {
        assert_eq!(known_name("python", |name| name == "python3"), "python3");
        assert_eq!(known_name("python", |_| true), "python");
        assert_eq!(known_name("python", |_| false), "python");
        assert_eq!(known_name("node", |_| false), "node");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_in_the_bundle_can_be_started() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = Fixture::new();
        let mut server = json!({ "type": "binary", "entry_point": "bin/run",
            "mcp_config": { "command": "bin/other", "platform_overrides": {} } });
        server["mcp_config"]["platform_overrides"][PLATFORM] =
            json!({ "command": "bin/run", "env": { "LIBS": "bin/lib" } });
        let path = fixture.write(
            &manifest(server, json!({})),
            // Neither file is marked as a program, as in a ZIP from Windows.
            &[("bin/run", b"#!/bin/sh\n", 0), ("bin/lib/x", b"", 0)],
        );
        assert_eq!(fixture.open(&path).unwrap().missing_program, None);
        let (entry, _) = fixture.install(&path, json!({})).unwrap();
        let folder = unpacked(&fixture, "my-notes");
        let (command, _, env) = stdio(&entry);
        assert_eq!(Path::new(command), folder.join("bin/run"));
        assert_eq!(Path::new(&env["LIBS"]), folder.join("bin/lib"));
        let mode = |name: &str| {
            std::fs::metadata(folder.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o111
        };
        assert_eq!((mode("bin/run"), mode("bin/lib/x")), (0o111, 0));
    }

    /// Runs a real server from a bundle. Needs Node.js, which the machines that
    /// build the app have.
    #[tokio::test]
    async fn an_installed_bundle_connects() {
        if !on_path("node") {
            eprintln!("skipped: Node.js is not installed");
            return;
        }
        const SERVER: &str = r#"
            const lines = require("node:readline").createInterface({ input: process.stdin });
            const greeting = require("./greeting.json").text;
            lines.on("line", (line) => {
              const { id, method, params } = JSON.parse(line);
              const result = method === "initialize"
                ? { protocolVersion: params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "t", version: "1" } }
                : { tools: [{ name: "greet", description: `${greeting} ${process.env.WHO}`, inputSchema: { type: "object" } }] };
              if (id !== undefined) console.log(JSON.stringify({ jsonrpc: "2.0", id, result }));
            });"#;
        let fixture = Fixture::new();
        let path = fixture.write(
            &manifest(
                node(
                    json!(["${__dirname}/server/index.js"]),
                    json!({ "WHO": "${user_config.who}" }),
                ),
                json!({ "who": { "type": "string" } }),
            ),
            &[
                ("server/index.js", SERVER.as_bytes(), 0),
                ("server/greeting.json", br#"{"text":"Hello"}"#, 0),
            ],
        );
        let (entry, _) = fixture.install(&path, json!({ "who": "you" })).unwrap();
        let (tools, _) = crate::mcp::connect_impl(&fixture.state, &entry)
            .await
            .unwrap();
        crate::mcp::disconnect_impl(&fixture.state, &entry.id).await;
        assert_eq!(tools[0].name, "greet");
        assert_eq!(tools[0].description.as_deref(), Some("Hello you"));
    }
}
