//! How the other computer of a chat is reached: over SSH, or through `wsl.exe`.
//!
//! The command names what to start there and nothing else. A folder never goes into
//! it as it is, because the shell on the other side would interpret it.

use std::path::Path;

use crate::execution_target::{SshRunnerConfig, TargetConfig, TargetRegistry};

pub const SSH: &str = "ssh:";
pub const WSL: &str = "wsl:";
/// The command line program, as a shell in WSL finds it.
pub const PROGRAM: &str = "monkey";

/// A program of this computer and its arguments.
#[derive(Debug, PartialEq, Eq)]
pub struct Connection {
    pub program: &'static str,
    pub arguments: Vec<String>,
}

pub fn targets() -> Result<TargetRegistry, String> {
    let path = crate::app_paths::data_dir()
        .ok_or("Could not resolve the app data directory")?
        .join("execution-targets.json");
    if !path.exists() {
        return Ok(TargetRegistry::default());
    }
    TargetRegistry::load(&path).map_err(|error| error.to_string())
}

/// What starts `monkey runner <words>` on `computer`, if wanted in a terminal.
pub fn connection(computer: &str, terminal: bool, words: &[&str]) -> Result<Connection, String> {
    if let Some(distribution) = computer.strip_prefix(WSL) {
        if distribution.is_empty() || distribution.starts_with('-') {
            return Err("The WSL distribution has no usable name".to_string());
        }
        let fixed = ["-d", distribution, "--", PROGRAM, "runner"];
        return Ok(Connection {
            program: "wsl.exe",
            arguments: fixed.iter().chain(words).map(ToString::to_string).collect(),
        });
    }
    let id = computer
        .strip_prefix(SSH)
        .ok_or("This kind of computer is not known")?;
    match targets()?.get(id).map_err(|error| error.to_string())? {
        TargetConfig::SshRunner { config, .. } => over_ssh(config, terminal, words),
        _ => Err(format!("'{id}' is not reached over SSH")),
    }
}

fn over_ssh(
    config: &SshRunnerConfig,
    terminal: bool,
    words: &[&str],
) -> Result<Connection, String> {
    let mut arguments: Vec<String> = [
        if terminal { "-t" } else { "-T" },
        "-o",
        "ConnectTimeout=20",
        // A connection that silently died is noticed after about a minute.
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=4",
    ]
    .map(str::to_string)
    .to_vec();
    arguments.extend(config.ssh_args().map_err(|error| error.to_string())?);
    arguments.extend([config.runner_binary.clone(), "runner".to_string()]);
    arguments.extend(words.iter().map(ToString::to_string));
    Ok(Connection {
        program: "ssh",
        arguments,
    })
}

/// What opens the person's shell in `folder` there. The folder is written in
/// letters and digits, which mean the same to every shell.
pub fn shell_connection(computer: &str, folder: &str) -> Result<Connection, String> {
    connection(computer, true, &["shell", &spelled(folder)])
}

fn spelled(folder: &str) -> String {
    folder.bytes().map(|byte| format!("{byte:02x}")).collect()
}

/// The other side of [`shell_connection`]: the folder it was given.
pub fn folder_from(spelled: &str) -> Result<String, String> {
    let bytes: Option<Vec<u8>> = spelled
        .as_bytes()
        .chunks(2)
        .map(|pair| {
            let digits = std::str::from_utf8(pair).ok()?;
            let whole = pair.len() == 2 && pair.iter().all(u8::is_ascii_hexdigit);
            whole.then(|| u8::from_str_radix(digits, 16).ok())?
        })
        .collect();
    bytes
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| "The app calls this with a folder in its own spelling".to_string())
}

/// Becomes the person's shell in `folder`, and returns only if it cannot.
pub fn become_shell(folder: &Path) -> Result<(), String> {
    let shell = crate::terminal::user_shell();
    let mut command = std::process::Command::new(&shell);
    command.current_dir(folder);
    let failed =
        |error: std::io::Error| format!("Could not start the shell '{}': {error}", shell.display());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // As a sign-in would, because nothing else has set this one up.
        Err(failed(command.arg("-l").exec()))
    }
    #[cfg(not(unix))]
    {
        let status = command.status().map_err(failed)?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

/// Takes the name apart that the app has for a folder on another computer, which is
/// `computer:path`. `None` for a folder of this computer.
pub fn elsewhere(name: &str) -> Option<(&str, &str)> {
    let kind = [SSH, WSL].into_iter().find(|kind| name.starts_with(kind))?;
    let end = kind.len() + name[kind.len()..].find(':')?;
    Some((&name[..end], &name[end + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> SshRunnerConfig {
        SshRunnerConfig {
            host: "box.example".into(),
            user: Some("me".into()),
            port: None,
            key_file: None,
            // Absolute on every system; "/home/…" is not on Windows.
            known_hosts: std::env::temp_dir().join("known_hosts"),
            jump_host: None,
            runner_binary: PROGRAM.into(),
        }
    }

    #[test]
    fn a_folder_reaches_the_other_shell_as_letters_and_digits() {
        let folder = "/home/me/it's $(here)/über; x";
        let there = over_ssh(&config(), true, &["shell", &spelled(folder)]).unwrap();
        assert_eq!(there.arguments[0], "-t");
        let last = there.arguments.last().unwrap();
        assert!(last.bytes().all(|byte| byte.is_ascii_alphanumeric()));
        assert_eq!(folder_from(last).unwrap(), folder);
        for odd in ["7", "7g", "+7", "ff"] {
            assert!(folder_from(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn tools_get_no_terminal_and_both_the_same_options() {
        let tools = over_ssh(&config(), false, &["tools"]).unwrap();
        assert_eq!(tools.arguments[0], "-T");
        assert!(tools.arguments.contains(&"BatchMode=yes".to_string()));
        assert!(tools
            .arguments
            .ends_with(&["box.example", PROGRAM, "runner", "tools"].map(str::to_string)));
        let wsl = connection("wsl:Ubuntu", false, &["tools"]).unwrap();
        assert_eq!(
            wsl.arguments,
            ["-d", "Ubuntu", "--", PROGRAM, "runner", "tools"]
        );
        assert!(connection("wsl:-x", false, &["tools"]).is_err());
        assert!(connection("docker:x", false, &["tools"]).is_err());
    }

    #[test]
    fn folders_of_this_computer_are_told_apart() {
        assert_eq!(elsewhere("ssh:box:~/a:b"), Some(("ssh:box", "~/a:b")));
        assert_eq!(
            elsewhere("wsl:Ubuntu:/home/me"),
            Some(("wsl:Ubuntu", "/home/me"))
        );
        for here in ["/home/me/ssh:x", "C:\\code", "ssh:box"] {
            assert_eq!(elsewhere(here), None, "{here}");
        }
    }
}
