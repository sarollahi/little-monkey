//! What Node, npm and Git need to run in the AppContainer of the agent's commands.
//!
//! The AppContainer of [`crate::sandbox_windows`] keeps a command to its project and
//! off the network. It also takes three things away that most tools count on, and
//! each fails with an "access denied" that says nothing about the cause:
//!
//! 1. **`NUL`.** Windows opens it to nobody in an AppContainer. So `>nul`, Git, and
//!    every program that starts another one without its output fail.
//! 2. **Named pipes with a plain name.** A program in there may only make pipes in a
//!    folder of its own, `\\.\pipe\LOCAL\`. Node talks to every child process over a
//!    pipe, and does not know of that folder.
//! 3. **The folders above the project.** Node looks at each folder on the way to a
//!    file, from the drive on, and gives up at one that it may not even see. Git asks
//!    for the full name of its folder, for which Windows looks at them as well.
//!
//! # Names of its own for devices
//!
//! For the first two, Windows has a place: what `NUL` and `PIPE` stand for is looked
//! up in a list that belongs to the sign-in session, before the list for everybody.
//! So each command gets a session of its own ([`crate::sandbox_windows::spawn_in_session`]),
//! still as the same user, and `monkey-cli` puts two names into its list from inside.
//! `PIPE` leads to the folder that the container has anyway, `NUL` to [`Nothing`].
//! This opens nothing: every access is still checked against the container. The list
//! is gone with the session, when the command ends.
//!
//! # Folders above the project
//!
//! In the person's own folder the app can allow it by itself. The drive and the
//! folder that all users are in belong to the administrator, so the person allows
//! that once, with the question that Windows asks for it. It goes to [`capability`],
//! which only commands of the agent have, and is about the names of what is in the
//! two folders, not about any file. Without it, commands run as before, Node says
//! `EPERM: operation not permitted, lstat 'C:\'`, and Git
//! `unable to get current working directory: Permission denied`.
//!
//! # What still does not work
//!
//! - `sh.exe` of Git for Windows, and so Git hooks and cloning from a local folder:
//!   it needs objects that it would share with every other Git Bash of the user, and
//!   that is a way out.
//! - Windows PowerShell 5.1 finds commands such as `Get-ChildItem` only after an
//!   `Import-Module` for their module. PowerShell 7 finds them.

use std::io::{self, BufRead, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_PIPE_CONNECTED, HANDLE, UNICODE_STRING,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenStatistics, PSECURITY_DESCRIPTOR, TOKEN_STATISTICS,
};
use windows_sys::Win32::Storage::FileSystem::{
    FlushFileBuffers, GetDriveTypeW, GetLogicalDrives, ReadFile, WriteFile, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::System::Pipes::ConnectNamedPipe;
use windows_sys::Win32::System::Threading::CreateEventW;
use windows_sys::Win32::System::IO::{
    CancelIoEx, GetOverlappedResult, IO_STATUS_BLOCK, OVERLAPPED,
};
use windows_sys::Win32::UI::Shell::GetProfilesDirectoryW;

use crate::sandbox_windows::{self, AppContainer, Starter};
use crate::windows_server_account::{answer, as_administrator, sid_text};
use crate::windows_server_limit::{as_psid, own_token, own_user};

/// The first argument of `monkey-cli` when it plays one of the parts here.
const ROLE: &str = "--windows-command";
/// Known to Windows by this name only: anybody can work the SID out, but a program
/// has it in its token only if whoever started it put it there.
const CAPABILITY: &str = "littleMonkeyAgentCommand";
/// `fs.realpath.native` asks Windows for the name of an open file, and Windows then
/// asks the manager of the drives, which no container may. Node's own way to do it
/// does without. `EPERM` for a path that is really closed is what that says as well.
const REAL_PATHS: &str = r#""use strict";
const fs = require("fs");
for (const real of [fs.realpath, fs.realpathSync]) {
  const native = real.native;
  real.native = (path, options, done) => {
    if (real === fs.realpath) {
      if (typeof options === "function") [options, done] = [undefined, options];
      return native(path, options, (error, found) =>
        error && error.code === "EPERM" ? real(path, options, done) : done(error, found),
      );
    }
    try {
      return native(path, options);
    } catch (error) {
      if (error.code !== "EPERM") throw error;
      return real(path, options);
    }
  };
}
const { promises } = fs;
const native = promises.realpath;
promises.realpath = async (path, options) => {
  try {
    return await native(path, options);
  } catch (error) {
    if (error.code !== "EPERM") throw error;
    return fs.realpathSync(path, options);
  }
};
require("module").syncBuiltinESMExports();
"#;

// ------------------------------------------------------------- what the app uses

/// What commands of the agent have in their token, apart from their container.
pub fn capability() -> Vec<u32> {
    let name: Vec<u8> = CAPABILITY
        .to_uppercase()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    // As `DeriveCapabilitySidsFromName` does it. Revision 1, ten parts, authority 15.
    let mut sid = vec![
        u32::from_le_bytes([1, 10, 0, 0]),
        u32::from_le_bytes([0, 0, 0, 15]),
        3,
        1024,
    ];
    sid.extend(
        Sha256::digest(name)
            .chunks_exact(4)
            .map(|part| u32::from_le_bytes([part[0], part[1], part[2], part[3]])),
    );
    sid
}

/// Whether the person has let commands see the folders above every project.
pub fn sees_folders_above() -> Result<bool, String> {
    let capability = capability();
    for folder in shared_folders(Which::Needed).map_err(|error| error.to_string())? {
        if !sandbox_windows::may_list(&folder, as_psid(&capability))
            .map_err(|error| format!("Cannot look at {}: {error}", folder.display()))?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Lets them, or no longer. Windows asks the person for it. `program` is `monkey-cli`.
pub fn set_sees_folders_above(program: &Path, wanted: bool) -> Result<(), String> {
    as_administrator(program, ROLE, if wanted { "open" } else { "close" }).map(|_| ())
}

/// Lets `container` see the folders on the way to `workspace` and `private` that the
/// person may change, and adds to `env` what makes Node do without the rest.
pub(crate) fn prepare(
    container: &AppContainer,
    workspace: &Path,
    private: &Path,
    env: &mut Vec<(String, String)>,
) -> io::Result<()> {
    let lists = sees_folders_above().unwrap_or(false);
    let shared = shared_folders(Which::All)?;
    let above = |path: &Path| -> Vec<PathBuf> {
        path.ancestors()
            .skip(1)
            .filter(|folder| !shared.iter().any(|shared| shared == folder))
            .map(Path::to_path_buf)
            .collect()
    };
    for folder in above(workspace) {
        // Less works where this fails, and nothing is less safe.
        let _ = if lists {
            // esbuild reads every folder above a project, and gives up at one that it
            // cannot. Without the shared folders it gives up anyway.
            container.ensure_lists(&folder)
        } else {
            container.ensure_sees(&folder)
        };
    }
    for folder in above(private) {
        let _ = container.ensure_sees(&folder);
    }
    if !env.iter().any(|(key, _)| key == "NODE_OPTIONS") {
        let script = private.join("real-paths.cjs");
        std::fs::write(&script, REAL_PATHS)?;
        // Node reads a backslash in quotes as the start of something else.
        let script = script.to_string_lossy().replace('\\', "/");
        env.push(("NODE_OPTIONS".into(), format!("--require=\"{script}\"")));
    }
    Ok(())
}

/// A session of its own for one command, or `None` where Windows has none to give,
/// for example because its service "Secondary Logon" is turned off.
pub(crate) fn session() -> Option<Starter> {
    let program = crate::cli_install::bundled_cli_path()?;
    Starter::in_own_session(&program, &format!("{ROLE} start")).ok()
}

/// What `monkey-cli` is told to start in the session.
#[derive(Serialize, Deserialize)]
pub(crate) struct Order {
    pub container: Vec<u16>,
    pub command: String,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    /// The drive of Windows and the folder of all users.
    Needed,
    /// Every drive that belongs to the computer.
    All,
}

/// The folders above any project that belong to the administrator.
fn shared_folders(which: Which) -> io::Result<Vec<PathBuf>> {
    const DRIVE_FIXED: u32 = 3;
    let mut size = 0;
    unsafe { GetProfilesDirectoryW(std::ptr::null_mut(), &mut size) };
    let mut users = vec![0_u16; size as usize];
    if size == 0 || unsafe { GetProfilesDirectoryW(users.as_mut_ptr(), &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let length = users.iter().position(|unit| *unit == 0).unwrap_or(0);
    let users = PathBuf::from(String::from_utf16_lossy(&users[..length]));
    let mut folders: Vec<PathBuf> = users.ancestors().map(Path::to_path_buf).collect();
    if which == Which::All {
        let drives = unsafe { GetLogicalDrives() };
        for (index, letter) in ('A'..='Z').enumerate() {
            let root = format!("{letter}:\\");
            let name: Vec<u16> = root.encode_utf16().chain([0]).collect();
            let root = PathBuf::from(root);
            if drives & (1 << index) != 0
                && !folders.contains(&root)
                && unsafe { GetDriveTypeW(name.as_ptr()) } == DRIVE_FIXED
            {
                folders.push(root);
            }
        }
    }
    Ok(folders)
}

// ----------------------------------------------------------- the parts it plays

/// What `monkey-cli` does instead of its usual work when it is started for this,
/// and its exit code. `None` for every other start.
#[must_use]
pub fn play_role(arguments: &[String]) -> Option<i32> {
    let [_, role, task, rest @ ..] = arguments else {
        return None;
    };
    if role != ROLE {
        return None;
    }
    let done = match (task.as_str(), rest) {
        ("start", []) => start_as_ordered().map_err(|error| error.to_string()),
        ("open", [port, token]) => answer(port, token, open()),
        ("close", [port, token]) => answer(port, token, close()),
        _ => Err("This is for the app itself".to_string()),
    };
    Some(match done {
        Ok(()) => 0,
        Err(error) => {
            // Whoever started it reads that, unless the command has the stream.
            let _ = writeln!(io::stdout(), "{error}");
            1
        }
    })
}

/// Only for an administrator.
fn open() -> Result<String, String> {
    let capability = capability();
    let needed = shared_folders(Which::Needed).map_err(|error| error.to_string())?;
    for folder in shared_folders(Which::All).map_err(|error| error.to_string())? {
        let opened = sandbox_windows::let_list(&folder, as_psid(&capability));
        // A drive may have a file system without permissions.
        if let (Err(error), true) = (opened, needed.contains(&folder)) {
            return Err(format!("Cannot change {}: {error}", folder.display()));
        }
    }
    Ok(String::new())
}

fn close() -> Result<String, String> {
    let capability = capability();
    let mut failed = None;
    for folder in shared_folders(Which::All).map_err(|error| error.to_string())? {
        if !matches!(
            sandbox_windows::may_list(&folder, as_psid(&capability)),
            Ok(true)
        ) {
            continue;
        }
        if let Err(error) = sandbox_windows::no_longer_list(&folder, as_psid(&capability)) {
            failed.get_or_insert(format!("Cannot change {}: {error}", folder.display()));
        }
    }
    failed.map_or(Ok(String::new()), Err)
}

fn start_as_ordered() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut line = String::new();
    input.read_line(&mut line)?;
    let order: Order = serde_json::from_str(&line)?;
    let container = AppContainer::of_workspace(order.container)?;
    // Before `NUL` is something else.
    let stdin = sandbox_windows::null_device()?;
    let _names = DeviceNames::for_commands_in(&container)?;
    sandbox_windows::start_from_session(
        &container,
        &order.command,
        &order.cwd,
        &order.env,
        &stdin,
        |pid| {
            let mut output = io::stdout();
            writeln!(output, "{pid}")?;
            output.flush()?;
            let mut line = String::new();
            input.read_line(&mut line)?;
            if line.trim() == "go" {
                Ok(())
            } else {
                Err(io::Error::other("nobody holds the command"))
            }
        },
    )?;
    // The names are there as long as this process is. The app closes its end once
    // the command and all that it started are gone.
    io::copy(&mut input, &mut io::sink())?;
    Ok(())
}

// -------------------------------------------------- the names in this session

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root: HANDLE,
    name: *const UNICODE_STRING,
    attributes: u32,
    security: *const std::ffi::c_void,
    quality: *const std::ffi::c_void,
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn NtOpenDirectoryObject(
        directory: *mut HANDLE,
        access: u32,
        object: *const ObjectAttributes,
    ) -> i32;
    fn NtCreateDirectoryObject(
        directory: *mut HANDLE,
        access: u32,
        object: *const ObjectAttributes,
    ) -> i32;
    fn NtCreateSymbolicLinkObject(
        link: *mut HANDLE,
        access: u32,
        object: *const ObjectAttributes,
        target: *const UNICODE_STRING,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn NtCreateNamedPipeFile(
        pipe: *mut HANDLE,
        access: u32,
        object: *const ObjectAttributes,
        status: *mut IO_STATUS_BLOCK,
        share: u32,
        disposition: u32,
        options: u32,
        kind: u32,
        read_mode: u32,
        completion_mode: u32,
        most_instances: u32,
        inbound_quota: u32,
        outbound_quota: u32,
        default_timeout: *const i64,
    ) -> i32;
}

const OBJ_CASE_INSENSITIVE: u32 = 0x40;
const DIRECTORY_QUERY: u32 = 0x1;
const DIRECTORY_TRAVERSE: u32 = 0x2;
const DIRECTORY_ALL_ACCESS: u32 = 0x000F_000F;
const SYMBOLIC_LINK_QUERY: u32 = 0x1;
const SYMBOLIC_LINK_ALL_ACCESS: u32 = 0x000F_0001;

/// Text as the calls above take it. It has no terminating zero.
struct NtText(Vec<u16>);

impl NtText {
    fn new(text: &str) -> Self {
        Self(text.encode_utf16().collect())
    }

    fn get(&self) -> UNICODE_STRING {
        let bytes = (self.0.len() * 2) as u16;
        UNICODE_STRING {
            Length: bytes,
            MaximumLength: bytes,
            Buffer: self.0.as_ptr().cast_mut(),
        }
    }
}

/// Who may use something that is made here: this user, and a container.
struct Security(PSECURITY_DESCRIPTOR);

// Memory that nobody changes until it is given back.
unsafe impl Send for Security {}
unsafe impl Sync for Security {}

impl Security {
    fn for_container(container: &AppContainer, permissions: u32) -> io::Result<Self> {
        let user = sid_text(as_psid(&own_user()?))?;
        let container = sid_text(container.sid())?;
        // The last part lets a program write to it that Windows trusts less than this
        // one. Without it, that is closed whatever the rest says.
        let text =
            format!("D:(A;;GA;;;{user})(A;;{permissions:#x};;;{container})S:(ML;;NW;;;LW)\0");
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut security: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut security,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(security))
    }
}

impl Drop for Security {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

fn nt(call: &str, status: i32) -> io::Result<()> {
    if status < 0 {
        return Err(io::Error::other(format!("{call} failed: {status:#x}")));
    }
    Ok(())
}

/// Makes or opens something with a name, which `call` does with a pointer to it.
fn named(
    root: Option<&OwnedHandle>,
    name: &str,
    security: *const std::ffi::c_void,
    call: impl FnOnce(*mut HANDLE, *const ObjectAttributes) -> (&'static str, i32),
) -> io::Result<OwnedHandle> {
    let name = NtText::new(name);
    let name = name.get();
    let object = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root: root.map_or(std::ptr::null_mut(), |root| root.as_raw_handle()),
        name: &name,
        attributes: OBJ_CASE_INSENSITIVE,
        security,
        quality: std::ptr::null(),
    };
    let mut handle: HANDLE = std::ptr::null_mut();
    let (what, status) = call(&mut handle, &object);
    nt(what, status)?;
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// The names that a command finds here. Windows forgets each when it is closed.
struct DeviceNames {
    _names: Vec<OwnedHandle>,
    _nothing: Nothing,
}

impl DeviceNames {
    fn for_commands_in(container: &AppContainer) -> io::Result<Self> {
        let nothing = Nothing::for_commands_in(container)?;
        // Windows makes the list of a session when it is first asked for a name.
        let _ = Path::new("C:\\").exists();
        let list = named(
            None,
            &own_list()?,
            std::ptr::null(),
            |handle, object| unsafe {
                const READ_CONTROL: u32 = 0x0002_0000;
                const WRITE_DAC: u32 = 0x0004_0000;
                let access = DIRECTORY_ALL_ACCESS | READ_CONTROL | WRITE_DAC;
                (
                    "NtOpenDirectoryObject",
                    NtOpenDirectoryObject(handle, access, object),
                )
            },
        )?;
        let read = DIRECTORY_QUERY | DIRECTORY_TRAVERSE;
        sandbox_windows::also_allow(&list, container.sid(), read)?;

        let for_folders = Security::for_container(container, read)?;
        let for_links = Security::for_container(container, SYMBOLIC_LINK_QUERY)?;
        let folder = |root: &OwnedHandle, name: &str| {
            named(Some(root), name, for_folders.0, |handle, object| unsafe {
                (
                    "NtCreateDirectoryObject",
                    NtCreateDirectoryObject(handle, DIRECTORY_ALL_ACCESS, object),
                )
            })
        };
        let link = |root: &OwnedHandle, name: &str, target: &str| {
            let target = NtText::new(target);
            named(Some(root), name, for_links.0, |handle, object| unsafe {
                (
                    "NtCreateSymbolicLinkObject",
                    NtCreateSymbolicLinkObject(
                        handle,
                        SYMBOLIC_LINK_ALL_ACCESS,
                        object,
                        &target.get(),
                    ),
                )
            })
        };
        let mut names = vec![
            link(&list, "PIPE", "\\Device\\NamedPipe\\LOCAL")?,
            link(&list, "NUL", nothing.device())?,
        ];
        // The long name of `NUL`, which some programs use.
        let root = folder(&list, "GLOBALROOT")?;
        let devices = folder(&root, "Device")?;
        names.push(link(&devices, "Null", nothing.device())?);
        names.extend([devices, root, list]);
        Ok(Self {
            _names: names,
            _nothing: nothing,
        })
    }
}

/// Where the names of the session that this process is in are.
fn own_list() -> io::Result<String> {
    let mut about: TOKEN_STATISTICS = unsafe { std::mem::zeroed() };
    let mut size = size_of::<TOKEN_STATISTICS>() as u32;
    if unsafe {
        GetTokenInformation(
            own_token()?.as_raw_handle(),
            TokenStatistics,
            (&raw mut about).cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let session = about.AuthenticationId;
    Ok(format!(
        "\\Sessions\\0\\DosDevices\\{:08x}-{:08x}",
        session.HighPart, session.LowPart
    ))
}

// ------------------------------------------------------- what stands for `NUL`

/// A pipe that takes everything and has nothing to say.
///
/// Why a pipe: programs refuse a device of a kind that they do not know, and a file
/// cannot be opened twice for writing, which `>nul 2>nul` does.
struct Nothing(Arc<Instances>);

/// Each program that opens it is connected to an instance of its own.
struct Instances {
    device: String,
    security: Security,
}

/// How many can come at the same moment. There is a new one for each that is taken,
/// but Node can start programs faster than that, and gives up when none is free.
const WAITING: usize = 32;
/// How often somebody who reads is told that this is the end. Most programs need it
/// once. Node asks again and again until the pipe itself is gone, so after this many
/// it is. A program that writes to what it has read from this often is not known.
const ENDS: usize = 64;

impl Nothing {
    fn for_commands_in(container: &AppContainer) -> io::Result<Self> {
        let id = uuid::Uuid::new_v4().simple();
        let instances = Arc::new(Instances {
            device: format!("\\Device\\NamedPipe\\little-monkey-nothing-{id}"),
            security: Security::for_container(container, FILE_GENERIC_READ | FILE_GENERIC_WRITE)?,
        });
        for number in 0..WAITING {
            let pipe = instances.new_one(number == 0)?;
            instances.wait_with(pipe)?;
        }
        Ok(Self(instances))
    }

    fn device(&self) -> &str {
        &self.0.device
    }
}

impl Instances {
    /// By its full name, because `\\.\pipe\` leads somewhere else in this session.
    fn new_one(&self, first: bool) -> io::Result<OwnedHandle> {
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const FILE_CREATE: u32 = 2;
        const FILE_OPEN_IF: u32 = 3;
        // A message can be empty, which is how the end of a file is told.
        const MESSAGES: u32 = 1;
        const FROM_THIS_COMPUTER_ONLY: u32 = 2;
        const FIFTY_MILLISECONDS: i64 = -500_000;
        named(None, &self.device, self.security.0, |pipe, object| unsafe {
            let mut status: IO_STATUS_BLOCK = std::mem::zeroed();
            (
                "NtCreateNamedPipeFile",
                NtCreateNamedPipeFile(
                    pipe,
                    FILE_GENERIC_READ | FILE_GENERIC_WRITE | SYNCHRONIZE,
                    object,
                    &mut status,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    if first { FILE_CREATE } else { FILE_OPEN_IF },
                    0,
                    MESSAGES | FROM_THIS_COMPUTER_ONLY,
                    0,
                    0,
                    u32::MAX,
                    65_536,
                    65_536,
                    &FIFTY_MILLISECONDS,
                ),
            )
        })
    }

    fn wait_with(self: &Arc<Self>, pipe: OwnedHandle) -> io::Result<()> {
        let instances = Arc::clone(self);
        small_thread(move || {
            let connected = finished(&pipe, |state| unsafe {
                ConnectNamedPipe(pipe.as_raw_handle(), state)
            });
            // Before this one is served, so that the next program does not wait.
            if let Ok(next) = instances.new_one(false) {
                let _ = instances.wait_with(next);
            }
            if connected.is_ok() {
                serve(Arc::new(pipe));
            }
        })
    }
}

/// Until the program at the other end closes it, or has read the end often enough.
fn serve(pipe: Arc<OwnedHandle>) {
    let enough = Arc::new(AtomicBool::new(false));
    let (reader, reader_enough) = (Arc::clone(&pipe), Arc::clone(&enough));
    let told = small_thread(move || {
        for _ in 0..ENDS {
            let end = finished(&reader, |state| unsafe {
                WriteFile(
                    reader.as_raw_handle(),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    state,
                )
            });
            if end.is_err() {
                return;
            }
        }
        // Waits until all of it has been read, or the other end is closed.
        if unsafe { FlushFileBuffers(reader.as_raw_handle()) } == 0 {
            return;
        }
        reader_enough.store(true, Ordering::SeqCst);
        while Arc::strong_count(&reader) > 1 {
            unsafe { CancelIoEx(reader.as_raw_handle(), std::ptr::null()) };
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    if told.is_err() {
        return;
    }
    let mut buffer = vec![0_u8; 16 * 1024];
    while !enough.load(Ordering::SeqCst) {
        let taken = finished(&pipe, |state| unsafe {
            ReadFile(
                pipe.as_raw_handle(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                std::ptr::null_mut(),
                state,
            )
        });
        match taken {
            Ok(()) => {}
            Err(error) if error.raw_os_error() == Some(ERROR_MORE_DATA as i32) => {}
            Err(_) => break,
        }
    }
}

/// Begins something with the pipe and waits for its end. Two threads can do that at
/// the same time, which is why it is not simply one call.
fn finished(pipe: &OwnedHandle, begin: impl FnOnce(*mut OVERLAPPED) -> i32) -> io::Result<()> {
    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    let mut state: OVERLAPPED = unsafe { std::mem::zeroed() };
    state.hEvent = event.as_raw_handle();
    if begin(&mut state) == 0 {
        let error = io::Error::last_os_error();
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_IO_PENDING) => {}
            Some(ERROR_PIPE_CONNECTED) => return Ok(()),
            _ => return Err(error),
        }
    }
    let mut size = 0;
    if unsafe { GetOverlappedResult(pipe.as_raw_handle(), &state, &mut size, 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn small_thread(work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(work)
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_capability_is_the_one_windows_makes_of_its_name() {
        use windows_sys::Win32::Security::{DeriveCapabilitySidsFromName, EqualSid};
        let name: Vec<u16> = CAPABILITY.encode_utf16().chain([0]).collect();
        let (mut groups, mut sids) = (std::ptr::null_mut(), std::ptr::null_mut());
        let (mut group_count, mut sid_count) = (0, 0);
        let derived = unsafe {
            DeriveCapabilitySidsFromName(
                name.as_ptr(),
                &mut groups,
                &mut group_count,
                &mut sids,
                &mut sid_count,
            )
        };
        assert_ne!(derived, 0, "{}", io::Error::last_os_error());
        assert_eq!(sid_count, 1);
        let own = capability();
        assert_ne!(unsafe { EqualSid(*sids, as_psid(&own)) }, 0);
    }

    #[test]
    fn only_its_own_first_argument_gives_the_program_another_part() {
        let arguments = |words: &[&str]| -> Vec<String> {
            words.iter().map(|word| (*word).to_string()).collect()
        };
        assert_eq!(play_role(&arguments(&["monkey"])), None);
        assert_eq!(play_role(&arguments(&["monkey", "run", ROLE])), None);
        assert_eq!(play_role(&arguments(&["monkey", ROLE, "else"])), Some(1));
    }

    #[test]
    fn the_folders_of_the_administrator_are_the_drives_and_the_one_of_all_users() {
        let needed = shared_folders(Which::Needed).unwrap();
        assert_eq!(needed.len(), 2, "{needed:?}");
        assert!(needed[0].starts_with(&needed[1]));
        assert!(needed[1].parent().is_none());
        let all = shared_folders(Which::All).unwrap();
        assert!(needed.iter().all(|folder| all.contains(folder)));
    }
}
