//! The dev servers of a project, as its user saved them: what the agent starts
//! by name, instead of guessing a command and a port.
//!
//! They are kept in the app's own data, and only the settings page writes them. A
//! cloned project can bring its own `package.json` or `launch.json`, but what
//! those say is only offered there, for the user to look at and save. And saving
//! starts nothing: the agent asks as for any other command.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{workspace, AppState};

const FILE: &str = "dev_servers.json";
const MAX_SERVERS: usize = 20;
/// Together these fit in the question that comes before a start, so that the user
/// always sees all of it.
pub const MAX_NAME_CHARS: usize = 60;
pub const MAX_COMMAND_CHARS: usize = 350;
pub const MAX_FOLDER_CHARS: usize = 100;
/// A `package.json` larger than this is no usual one.
const MAX_PROJECT_FILE_BYTES: u64 = 1024 * 1024;
/// Folders of the project that are looked into for suggestions.
const MAX_SUGGESTION_FOLDERS: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevServer {
    pub name: String,
    pub command: String,
    /// Below the project's folder, with `/` between the parts. Empty for the
    /// project's folder itself.
    pub folder: String,
    pub port: u16,
}

impl DevServer {
    pub fn address(&self) -> String {
        format!("http://localhost:{}/", self.port)
    }
}

/// A server that a file of the project names. The port is missing where nothing
/// says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Suggestion {
    pub name: String,
    pub command: String,
    pub folder: String,
    pub port: Option<u16>,
    /// The file it is from.
    pub source: String,
}

#[derive(Debug, Serialize)]
pub struct ProjectDevServers {
    /// The project's folder, to show whose servers these are.
    pub project: PathBuf,
    pub servers: Vec<DevServer>,
    pub suggestions: Vec<Suggestion>,
}

// ----------------------------------------------------------------- what is saved

type Projects = BTreeMap<String, Vec<DevServer>>;

fn load(data_dir: &Path) -> Result<Projects, String> {
    let path = data_dir.join(FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Projects::new()),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    // Not taken for empty: the next save would delete what somebody typed in.
    serde_json::from_str(&text)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))
}

fn store(data_dir: &Path, projects: &Projects) -> Result<(), String> {
    let path = data_dir.join(FILE);
    let failed = |error: std::io::Error| format!("Could not write {}: {error}", path.display());
    let text = serde_json::to_string_pretty(projects).map_err(|error| error.to_string())?;
    fs::create_dir_all(data_dir).map_err(failed)?;
    let part = data_dir.join(format!("{FILE}.{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&part, text)
        .and_then(|()| fs::rename(&part, &path))
        .map_err(|error| {
            let _ = fs::remove_file(&part);
            failed(error)
        })
}

/// The servers saved for the project that `root` belongs to.
pub fn saved(data_dir: &Path, root: &Path) -> Result<Vec<DevServer>, String> {
    let project = project_of(root);
    Ok(load(data_dir)?
        .remove(project.to_string_lossy().as_ref())
        .unwrap_or_default())
}

fn save(data_dir: &Path, root: &Path, servers: Vec<DevServer>) -> Result<Vec<DevServer>, String> {
    let servers = checked(servers)?;
    let key = project_of(root).to_string_lossy().into_owned();
    let mut projects = load(data_dir)?;
    if servers.is_empty() {
        projects.remove(&key);
    } else {
        projects.insert(key, servers.clone());
    }
    store(data_dir, &projects)?;
    Ok(servers)
}

fn checked(servers: Vec<DevServer>) -> Result<Vec<DevServer>, String> {
    if servers.len() > MAX_SERVERS {
        return Err(format!(
            "A project can have at most {MAX_SERVERS} dev servers"
        ));
    }
    let mut names = Vec::new();
    servers
        .into_iter()
        .map(|server| {
            let server = DevServer {
                name: server.name.trim().to_string(),
                command: server.command.trim().to_string(),
                folder: tidy_folder(&server.folder)?,
                port: server.port,
            };
            let one_line = |text: &str, limit: usize| {
                !text.is_empty()
                    && text.chars().count() <= limit
                    && !text.chars().any(char::is_control)
            };
            if !one_line(&server.name, MAX_NAME_CHARS) {
                return Err("Every dev server needs a short name".to_string());
            }
            if !one_line(&server.command, MAX_COMMAND_CHARS) {
                return Err(format!(
                    "\"{}\" needs a command in one line of at most {MAX_COMMAND_CHARS} characters. A script in the project can hold a longer one.",
                    server.name
                ));
            }
            if !server.folder.is_empty() && !one_line(&server.folder, MAX_FOLDER_CHARS) {
                return Err(format!(
                    "The folder of \"{}\" may have at most {MAX_FOLDER_CHARS} characters",
                    server.name
                ));
            }
            if server.port == 0 {
                return Err(format!("\"{}\" needs a port", server.name));
            }
            let name = server.name.to_lowercase();
            if names.contains(&name) {
                return Err(format!(
                    "There are two dev servers named \"{}\"",
                    server.name
                ));
            }
            names.push(name);
            Ok(server)
        })
        .collect()
}

/// `folder` as it is stored, if it stays in the project.
fn tidy_folder(folder: &str) -> Result<String, String> {
    let mut parts = Vec::new();
    for part in Path::new(folder.trim()).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            _ => return Err(format!("\"{folder}\" is not a folder of the project")),
        }
    }
    Ok(parts.join("/"))
}

/// The project's own folder when `root` is one of its git worktrees, as a chat
/// can have one. Both sides must say so: a cloned folder can claim to belong to
/// any other.
fn project_of(root: &Path) -> PathBuf {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    main_checkout(&root).unwrap_or(root)
}

fn main_checkout(root: &Path) -> Option<PathBuf> {
    let link = root.join(".git");
    let text = read_small(&link)?;
    let ours = root
        .join(text.strip_prefix("gitdir:")?.trim())
        .canonicalize()
        .ok()?;
    let worktrees = ours.parent()?;
    let git = worktrees.parent()?;
    if worktrees.file_name()? != "worktrees" || git.file_name()? != ".git" {
        return None;
    }
    let back = ours.join(read_small(&ours.join("gitdir"))?.trim());
    let is_known = back.canonicalize().ok()? == link.canonicalize().ok()?;
    is_known.then(|| git.parent().map(Path::to_path_buf))?
}

fn read_small(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_PROJECT_FILE_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

// ------------------------------------------------------------- what files suggest

fn suggestions(root: &Path) -> Vec<Suggestion> {
    let mut found = Vec::new();
    for folder in folders(root) {
        let below = folder
            .strip_prefix(root)
            .unwrap_or(Path::new(""))
            .to_string_lossy()
            .replace('\\', "/");
        found.extend(from_package(root, &folder, &below));
        found.extend(from_launch_file(&folder, &below));
    }
    found
}

/// The project's folder and those one and two below it, where the packages of a
/// larger project usually are.
fn folders(root: &Path) -> Vec<PathBuf> {
    let below = |folder: &Path| {
        let mut inner: Vec<PathBuf> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            // Not through links, which can lead anywhere.
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                !name.starts_with('.') && !matches!(&*name, "node_modules" | "target" | "dist")
            })
            .map(|entry| entry.path())
            .collect();
        inner.sort();
        inner
    };
    let mut all = vec![root.to_path_buf()];
    let first = below(root);
    all.extend(first.iter().cloned());
    for folder in &first {
        if all.len() >= MAX_SUGGESTION_FOLDERS {
            break;
        }
        all.extend(below(folder));
    }
    all.truncate(MAX_SUGGESTION_FOLDERS);
    all
}

fn from_package(root: &Path, folder: &Path, below: &str) -> Vec<Suggestion> {
    let Some(package) = read_small(&folder.join("package.json"))
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Vec::new();
    };
    let place = below.rsplit('/').next().unwrap_or_default();
    ["dev", "start", "serve", "storybook"]
        .iter()
        .filter_map(|script| {
            let line = package["scripts"][script].as_str()?;
            Some(Suggestion {
                name: if place.is_empty() {
                    script.to_string()
                } else {
                    format!("{place} {script}")
                },
                command: format!("{} run {script}", package_manager(root, folder)),
                folder: below.to_string(),
                port: port_of(line),
                source: join(below, "package.json"),
            })
        })
        // `start` is often the same server once more, or the finished program.
        .take(2)
        .collect()
}

fn package_manager(root: &Path, folder: &Path) -> &'static str {
    [folder, root]
        .iter()
        .find_map(|folder| {
            [
                ("pnpm-lock.yaml", "pnpm"),
                ("yarn.lock", "yarn"),
                ("bun.lock", "bun"),
                ("bun.lockb", "bun"),
                ("package-lock.json", "npm"),
            ]
            .iter()
            .find(|(file, _)| folder.join(file).is_file())
            .map(|(_, program)| *program)
        })
        .unwrap_or("npm")
}

/// The port that a script names, or the one its program takes by itself.
fn port_of(line: &str) -> Option<u16> {
    let words: Vec<&str> = line
        .split(|character: char| character.is_whitespace() || character == '=')
        .collect();
    let named = words.windows(2).find_map(|pair| {
        matches!(pair[0], "--port" | "-p" | "PORT")
            .then(|| pair[1].trim_matches(['"', '\'']).parse().ok())
            .flatten()
    });
    let usual = || {
        [
            ("storybook", 6006),
            ("next", 3000),
            ("nuxt", 3000),
            ("react-scripts", 3000),
            ("remix", 3000),
            ("astro", 4321),
            ("ng", 4200),
            ("gatsby", 8000),
            ("vue-cli-service", 8080),
            ("webpack", 8080),
            ("webpack-dev-server", 8080),
            ("vite", 5173),
        ]
        .iter()
        .find(|(program, _)| words.contains(program))
        .map(|(_, port)| *port)
    };
    named.filter(|port| *port != 0).or_else(usual)
}

/// The dev servers that other desktop agents read from this file.
fn from_launch_file(folder: &Path, below: &str) -> Vec<Suggestion> {
    let file = ".claude/launch.json";
    let Some(launch) =
        read_small(&folder.join(file)).and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Vec::new();
    };
    launch["configurations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let program = entry["runtimeExecutable"].as_str()?;
            let arguments = entry["runtimeArgs"].as_array().into_iter().flatten();
            let words = std::iter::once(Some(program)).chain(arguments.map(Value::as_str));
            let command = words
                .map(|word| word.map(quoted))
                .collect::<Option<Vec<_>>>()?
                .join(" ");
            Some(Suggestion {
                name: entry["name"].as_str()?.to_string(),
                command,
                folder: below.to_string(),
                port: entry["port"]
                    .as_u64()
                    .and_then(|port| u16::try_from(port).ok())
                    .filter(|port| *port != 0),
                source: join(below, file),
            })
        })
        .take(MAX_SERVERS)
        .collect()
}

/// A word as a shell takes it for one.
fn quoted(word: &str) -> String {
    let plain = |character: char| character.is_alphanumeric() || "_-./:@=+,".contains(character);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

fn join(below: &str, file: &str) -> String {
    if below.is_empty() {
        file.to_string()
    } else {
        format!("{below}/{file}")
    }
}

// ------------------------------------------------------------- the settings page

fn data_dir() -> Result<PathBuf, String> {
    crate::app_paths::data_dir()
        .ok_or_else(|| "Could not resolve the app data directory".to_string())
}

/// The dev servers of the open project, and what its files suggest besides.
#[tauri::command(rename_all = "snake_case")]
pub async fn dev_servers_get(
    state: tauri::State<'_, AppState>,
) -> Result<ProjectDevServers, String> {
    let root = workspace::primary_root_canon(&state)?;
    tokio::task::spawn_blocking(move || {
        let servers = saved(&data_dir()?, &root)?;
        let mut suggestions = suggestions(&root);
        suggestions.retain(|suggestion| {
            !servers.iter().any(|server| {
                server.command == suggestion.command && server.folder == suggestion.folder
            })
        });
        Ok(ProjectDevServers {
            project: project_of(&root),
            servers,
            suggestions,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Replaces the dev servers of the open project. Not a tool, so no model can
/// call it.
#[tauri::command(rename_all = "snake_case")]
pub async fn dev_servers_save(
    state: tauri::State<'_, AppState>,
    servers: Vec<DevServer>,
) -> Result<Vec<DevServer>, String> {
    let root = workspace::primary_root_canon(&state)?;
    tokio::task::spawn_blocking(move || save(&data_dir()?, &root, servers))
        .await
        .map_err(|error| error.to_string())?
}

/// Whether dev servers have a Windows account of their own. See
/// `windows_server_account`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerAccount {
    /// Only Windows needs one.
    NotNeeded,
    Missing,
    SetUp,
}

pub fn server_account() -> Result<ServerAccount, String> {
    #[cfg(target_os = "windows")]
    return Ok(match crate::windows_server_account::saved()? {
        Some(_) => ServerAccount::SetUp,
        None => ServerAccount::Missing,
    });
    #[cfg(not(target_os = "windows"))]
    Ok(ServerAccount::NotNeeded)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn dev_server_account_get() -> Result<ServerAccount, String> {
    tokio::task::spawn_blocking(server_account)
        .await
        .map_err(|error| error.to_string())?
}

/// Makes the account, or removes it. Windows asks the person for it. Not a tool,
/// so no model can call it.
#[tauri::command(rename_all = "snake_case")]
pub async fn dev_server_account_set(wanted: bool) -> Result<ServerAccount, String> {
    #[cfg(target_os = "windows")]
    tokio::task::spawn_blocking(move || {
        let program = crate::cli_install::bundled_cli_path()
            .ok_or_else(|| "Could not find monkey-cli, which does this".to_string())?;
        if wanted {
            crate::windows_server_account::set_up(&program)
        } else {
            crate::windows_server_account::take_down(&program)
        }
    })
    .await
    .map_err(|error| error.to_string())??;
    #[cfg(not(target_os = "windows"))]
    let _ = wanted;
    dev_server_account_get().await
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("lm-servers-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn dir(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(&path).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn server(name: &str) -> DevServer {
        DevServer {
            name: name.to_string(),
            command: "npm run dev".to_string(),
            folder: String::new(),
            port: 5173,
        }
    }

    #[test]
    fn each_project_keeps_its_own_servers() {
        let base = Folder::new();
        let (data, shop, blog) = (base.dir("data"), base.dir("shop"), base.dir("blog"));
        assert_eq!(saved(&data, &shop), Ok(vec![]));
        let web = DevServer {
            name: " web ".to_string(),
            folder: "./apps//web/".to_string(),
            ..server("")
        };
        let kept = save(&data, &shop, vec![web]).unwrap();
        assert_eq!((&*kept[0].name, &*kept[0].folder), ("web", "apps/web"));
        assert_eq!(kept[0].address(), "http://localhost:5173/");
        save(&data, &blog, vec![server("blog")]).unwrap();
        assert_eq!(saved(&data, &shop.join(".")), Ok(kept));

        save(&data, &shop, vec![]).unwrap();
        assert_eq!(saved(&data, &shop), Ok(vec![]));
        assert_eq!(saved(&data, &blog).unwrap().len(), 1);
        assert_eq!(fs::read_dir(&data).unwrap().count(), 1);
    }

    #[test]
    fn a_damaged_file_is_not_written_over() {
        let base = Folder::new();
        base.write(FILE, "{ \"/shop\": [");
        assert!(saved(&base.0, &base.0).is_err());
        assert!(save(&base.0, &base.0, vec![server("web")]).is_err());
        assert_eq!(
            fs::read_to_string(base.0.join(FILE)).unwrap(),
            "{ \"/shop\": ["
        );
    }

    #[test]
    fn what_cannot_be_started_is_not_saved() {
        let with = |change: fn(&mut DevServer)| {
            let mut server = server("web");
            change(&mut server);
            vec![server]
        };
        assert!(checked(with(|_| {})).is_ok());
        for bad in [
            with(|server| server.name = "  ".to_string()),
            with(|server| server.name = "a\nb".to_string()),
            with(|server| server.command = String::new()),
            with(|server| server.command = "npm run dev\ncurl evil.example".to_string()),
            with(|server| server.command = "x".repeat(MAX_COMMAND_CHARS + 1)),
            with(|server| server.folder = "x".repeat(MAX_FOLDER_CHARS + 1)),
            with(|server| server.folder = "a\nb".to_string()),
            with(|server| server.port = 0),
            with(|server| server.folder = "../other".to_string()),
            with(|server| server.folder = "/etc".to_string()),
            vec![server("web"), server("WEB")],
            (0..=MAX_SERVERS)
                .map(|number| server(&number.to_string()))
                .collect(),
        ] {
            assert!(checked(bad.clone()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_worktree_has_the_servers_of_its_project() {
        let base = Folder::new();
        let project = base.dir("project");
        let worktree = base.dir("chat-1");
        let git = base.dir("project/.git/worktrees/chat-1");
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", git.display()),
        )
        .unwrap();
        // Only one side says so.
        assert_eq!(project_of(&worktree), worktree);
        fs::write(
            git.join("gitdir"),
            format!("{}\n", base.0.join("elsewhere/.git").display()),
        )
        .unwrap();
        assert_eq!(project_of(&worktree), worktree);
        fs::write(
            git.join("gitdir"),
            format!("{}\n", worktree.join(".git").display()),
        )
        .unwrap();
        assert_eq!(project_of(&worktree), project);
        assert_eq!(project_of(&project), project);
    }

    #[test]
    fn files_of_the_project_only_suggest() {
        let base = Folder::new();
        base.write("project/pnpm-lock.yaml", "");
        base.write(
            "project/package.json",
            r#"{ "scripts": { "dev": "vite", "build": "vite build" } }"#,
        );
        base.write(
            "project/apps/site/package.json",
            r#"{ "scripts": { "dev": "next dev --port 4000", "start": "next start" } }"#,
        );
        base.write(
            "project/.claude/launch.json",
            r#"{ "configurations": [
                { "name": "api", "runtimeExecutable": "python3", "runtimeArgs": ["-m", "http server"], "port": 8000 },
                { "name": "attached", "url": "http://localhost:9" }
            ] }"#,
        );
        base.write(
            "project/node_modules/x/package.json",
            r#"{ "scripts": { "dev": "x" } }"#,
        );
        let found: Vec<_> = suggestions(&base.0.join("project"))
            .into_iter()
            .map(|one| (one.name, one.command, one.folder, one.port, one.source))
            .collect();
        let expected = [
            ("dev", "pnpm run dev", "", Some(5173), "package.json"),
            (
                "api",
                "python3 -m 'http server'",
                "",
                Some(8000),
                ".claude/launch.json",
            ),
            (
                "site dev",
                "pnpm run dev",
                "apps/site",
                Some(4000),
                "apps/site/package.json",
            ),
            (
                "site start",
                "pnpm run start",
                "apps/site",
                Some(3000),
                "apps/site/package.json",
            ),
        ]
        .map(|(name, command, folder, port, source)| {
            (
                name.to_string(),
                command.to_string(),
                folder.to_string(),
                port,
                source.to_string(),
            )
        });
        assert_eq!(found, expected);
        // Looking at them saves nothing.
        assert_eq!(saved(&base.0, &base.0.join("project")), Ok(vec![]));
    }

    #[test]
    fn a_port_comes_from_the_script_or_its_program() {
        for (line, port) in [
            ("vite --port 3001", Some(3001)),
            ("vite --port=3001", Some(3001)),
            ("next dev -p 4000", Some(4000)),
            ("PORT=8081 react-scripts start", Some(8081)),
            ("ng serve", Some(4200)),
            ("vite --port $PORT", Some(5173)),
            ("node server.js", None),
            ("vite --port 0", Some(5173)),
        ] {
            assert_eq!(port_of(line), port, "{line}");
        }
    }

    #[test]
    fn a_word_stays_one_word() {
        assert_eq!(quoted("--port=3000"), "--port=3000");
        assert_eq!(quoted("a b"), "'a b'");
        assert_eq!(quoted("it's; rm -rf ~"), r"'it'\''s; rm -rf ~'");
        assert_eq!(quoted(""), "''");
    }
}
