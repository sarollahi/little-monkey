//! A Windows account of its own for dev servers.
//!
//! In the confinement of [`crate::windows_server_limit`] a server that runs as the
//! user cannot talk to a child process through a pipe, because Windows opens such
//! a pipe to the user only, and that is who the server must not be. Next.js and
//! the esbuild in Vite 7 need that. In an account that belongs to nobody else, the
//! server may be the user of that account. Windows then keeps it out of the
//! person's files by itself, and the confinement goes on top, so that the servers
//! of two projects stay apart and none can use what every signed-in user may.
//!
//! Only an administrator can make an account, so the person sets it up once, with
//! the question that Windows asks for it. Without it, servers run as before.
//!
//! - The account is not shown where people sign in, and cannot be used over the
//!   network. Its password is random, and only the credential store of the person
//!   who set it up has it.
//! - It is in a group of its own. The folders of a project are opened to that group
//!   and not to the account. See [`crate::sandbox_windows::ServerFolders`].
//! - Each Windows user of the computer who wants this has an account for it.
//!
//! `monkey-cli` plays two more parts for this, see [`play_role`]: it makes and
//! removes the account as an administrator, and it starts the server from inside
//! the account.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_NONE_MAPPED, WAIT_OBJECT_0,
};
use windows_sys::Win32::NetworkManagement::NetManagement::{
    NERR_GroupNotFound, NERR_Success, NERR_UserNotFound, NetApiBufferFree, NetLocalGroupAdd,
    NetLocalGroupAddMembers, NetLocalGroupDel, NetUserAdd, NetUserDel, NetUserGetInfo,
    LOCALGROUP_INFO_1, LOCALGROUP_MEMBERS_INFO_0, UF_DONT_EXPIRE_PASSWD, UF_PASSWD_CANT_CHANGE,
    UF_SCRIPT, USER_INFO_1, USER_PRIV_USER,
};
use windows_sys::Win32::Security::Authentication::Identity::{
    LsaAddAccountRights, LsaClose, LsaNtStatusToWinError, LsaOpenPolicy, LsaRemoveAccountRights,
    LSA_HANDLE, LSA_OBJECT_ATTRIBUTES, LSA_UNICODE_STRING, POLICY_CREATE_ACCOUNT,
    POLICY_LOOKUP_NAMES,
};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{LookupAccountNameW, PSID, SECURITY_MAX_SID_SIZE};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegSetKeyValueW, HKEY_LOCAL_MACHINE, REG_DWORD,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_HIDE};

use crate::sandbox_windows::{self, AccountStart, ConfinedChild, JobConfinement, ServerFolders};
use crate::windows_server_limit::{
    as_psid, own_user, workspace_sid, InAccount, PrivateDesktop, ServerLimit,
};

/// The first argument of `monkey-cli` when it plays one of the parts here.
const ROLE: &str = "--windows-server-account";
const COMMENT: &str = "Runs the dev servers of Little Monkey";
/// Accounts named here are not offered where people sign in.
const HIDDEN_ACCOUNTS: &str =
    "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon\\SpecialAccounts\\UserList";
/// It only has to be able to start a program on this computer.
const DENIED: [&str; 4] = [
    "SeDenyNetworkLogonRight",
    "SeDenyRemoteInteractiveLogonRight",
    "SeDenyBatchLogonRight",
    "SeDenyServiceLogonRight",
];
/// How long the person may take to answer the question of Windows.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10 * 60);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn system_error(call: &str, code: u32) -> String {
    format!("{call}: {}", io::Error::from_raw_os_error(code as i32))
}

struct Names {
    account: String,
    group: String,
}

impl Names {
    /// Of the account for the person with this SID.
    fn of(person: &str) -> Self {
        let digest = Sha256::digest(person.as_bytes());
        let id: String = digest[..4]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Self {
            // At most 20 characters.
            account: format!("lm-servers-{id}"),
            group: format!("lm-servers-{id}-group"),
        }
    }
}

pub(crate) fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let length = (0..)
        .take_while(|at| unsafe { *text.add(*at) } != 0)
        .count();
    let copy = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
    unsafe { LocalFree(text.cast()) };
    Ok(copy)
}

/// The SID of a user or group of this computer, if there is one with that name.
fn sid_of(name: &str) -> io::Result<Option<Vec<u32>>> {
    // With the computer in front, so that no domain is asked for it.
    let name = match std::env::var("COMPUTERNAME") {
        Ok(computer) => format!("{computer}\\{name}"),
        Err(_) => name.to_string(),
    };
    let mut sid = vec![0_u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(size_of::<u32>())];
    let mut size = SECURITY_MAX_SID_SIZE;
    let mut domain = [0_u16; 256];
    let mut domain_size = domain.len() as u32;
    let mut kind = 0;
    if unsafe {
        LookupAccountNameW(
            std::ptr::null(),
            wide(&name).as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut size,
            domain.as_mut_ptr(),
            &mut domain_size,
            &mut kind,
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(code) if code == ERROR_NONE_MAPPED as i32 => Ok(None),
            _ => Err(error),
        };
    }
    Ok(Some(sid))
}

// ------------------------------------------------------------- what the app uses

/// The account that is set up for the person who runs this process.
pub struct Account {
    name: String,
    password: String,
    group: Vec<u32>,
    sid: Vec<u32>,
    person: Vec<u32>,
}

/// Not one per profile of the app, because the account is not either.
fn credential(names: &Names) -> Result<keyring::Entry, String> {
    keyring::Entry::new("com.littlemonkey.app.dev-servers", &names.account)
        .map_err(|error| format!("Cannot open the credential of the dev server account: {error}"))
}

fn own_names() -> Result<(Vec<u32>, String, Names), String> {
    let person = own_user().map_err(|error| error.to_string())?;
    let text = sid_text(as_psid(&person)).map_err(|error| error.to_string())?;
    let names = Names::of(&text);
    Ok((person, text, names))
}

/// `None` as long as it is not set up, or when somebody removed it in Windows.
pub fn saved() -> Result<Option<Account>, String> {
    let (person, _, names) = own_names()?;
    let password = match credential(&names)?.get_password() {
        Ok(password) => password,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Cannot read the credential of the dev server account: {error}"
            ))
        }
    };
    let find = |name: &str| sid_of(name).map_err(|error| error.to_string());
    let (Some(sid), Some(group)) = (find(&names.account)?, find(&names.group)?) else {
        return Ok(None);
    };
    Ok(Some(Account {
        name: names.account,
        password,
        group,
        sid,
        person,
    }))
}

/// Makes the account, or makes it anew. Windows asks the person for it. `program`
/// is `monkey-cli`.
pub fn set_up(program: &Path) -> Result<(), String> {
    let (_, person, names) = own_names()?;
    let password = as_administrator(program, ROLE, &format!("create {person}"))?;
    credential(&names)?
        .set_password(&password)
        .map_err(|error| format!("Cannot save the credential of the dev server account: {error}"))
}

/// Removes the account. Windows asks the person for it.
pub fn take_down(program: &Path) -> Result<(), String> {
    let (_, person, names) = own_names()?;
    as_administrator(program, ROLE, &format!("remove {person}"))?;
    match credential(&names)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(format!(
            "Cannot remove the credential of the dev server account: {error}"
        )),
    }
}

/// What a server needs to run.
pub struct Server<'a> {
    pub workspace: &'a Path,
    pub command: &'a str,
    pub cwd: &'a Path,
    pub env: &'a [(String, String)],
    /// A folder for its own files, besides the workspace.
    pub private: &'a Path,
    /// Tools that it needs to read.
    pub readable: &'a [PathBuf],
}

impl Account {
    /// Starts `server` in the account, confined. `program` is `monkey-cli`.
    pub fn start(
        &self,
        program: &Path,
        server: &Server<'_>,
        job: JobConfinement,
    ) -> io::Result<ConfinedChild> {
        let workspace = workspace_sid(server.workspace)?;
        let folders = ServerFolders::for_account(&workspace, &self.group, &self.person)?;
        folders.may_write(server.workspace)?;
        folders.may_write(server.private)?;
        for folder in above(server.workspace) {
            folders.may_list(folder)?;
        }
        for folder in above(server.private) {
            folders.may_see(folder)?;
        }
        for tool in server.readable {
            folders.may_read(tool)?;
        }
        // It may be installed for the person only.
        folders.may_read(program)?;
        // Git does not look at a project of somebody else otherwise, and some
        // tools ask it for the branch or the time of a change.
        let mut env = server.env.to_vec();
        env.extend(
            [
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", "safe.directory"),
                ("GIT_CONFIG_VALUE_0", "*"),
            ]
            .map(|(key, value)| (key.to_string(), value.to_string())),
        );

        let desktop = PrivateDesktop::for_account(&self.sid)?;
        let order = serde_json::to_string(&Order {
            command: server.command.to_string(),
            cwd: server.cwd.to_path_buf(),
            env,
            workspace,
            group: self.group.clone(),
            person: self.person.clone(),
            desktop: desktop.name().to_vec(),
        })?;
        sandbox_windows::spawn_in_account(
            AccountStart {
                account: &self.name,
                password: &self.password,
                desktop,
                program,
                arguments: &format!("{ROLE} start"),
                order: &order,
            },
            job,
        )
    }
}

/// The folders above `path` in the person's own folder, and that one. Every user
/// may see the others anyway.
fn above(path: &Path) -> impl Iterator<Item = &Path> {
    let home = dirs::home_dir().and_then(|home| crate::sandbox::plain_canonical(&home).ok());
    path.ancestors()
        .skip(1)
        .take_while(move |folder| home.as_deref().is_some_and(|home| folder.starts_with(home)))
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
        ("start", []) => start_as_ordered(),
        ("create" | "remove", [person, port, token]) => administer(task, person, port, token),
        _ => Err("This is for the app itself".to_string()),
    };
    Some(match done {
        Ok(()) => 0,
        Err(error) => {
            println!("{error}");
            1
        }
    })
}

/// What the person's side tells the process in the account.
#[derive(Serialize, Deserialize)]
struct Order {
    command: String,
    cwd: PathBuf,
    env: Vec<(String, String)>,
    workspace: Vec<u32>,
    group: Vec<u32>,
    person: Vec<u32>,
    desktop: Vec<u16>,
}

fn start_as_ordered() -> Result<(), String> {
    let mut input = io::stdin().lock();
    let mut line = String::new();
    input
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    let order: Order = serde_json::from_str(&line).map_err(|error| error.to_string())?;
    let limit = ServerLimit::in_account(
        order.workspace,
        InAccount {
            person: &order.person,
            group: &order.group,
            desktop: order.desktop,
        },
    )
    .map_err(|error| error.to_string())?;
    sandbox_windows::start_from_account(&limit, &order.command, &order.cwd, &order.env, |pid| {
        println!("{pid}");
        io::stdout().flush()?;
        let mut line = String::new();
        input.read_line(&mut line)?;
        if line.trim() == "go" {
            Ok(())
        } else {
            Err(io::Error::other("nobody holds the server"))
        }
    })
    .map_err(|error| error.to_string())
}

/// What the administrator's side answers, in one line.
#[derive(Serialize, Deserialize)]
struct Answer {
    token: String,
    /// The new password, or nothing after a removal.
    result: Result<String, String>,
}

fn administer(task: &str, person: &str, port: &str, token: &str) -> Result<(), String> {
    let names = Names::of(person);
    let result = match task {
        "create" => create(&names),
        _ => remove(&names).map(|()| String::new()),
    };
    answer(port, token, result)
}

/// What the administrator's side has to say to [`as_administrator`].
pub(crate) fn answer(
    port: &str,
    token: &str,
    result: Result<String, String>,
) -> Result<(), String> {
    let port: u16 = port.parse().map_err(|_| "not a port".to_string())?;
    let answer = Answer {
        token: token.to_string(),
        result,
    };
    let mut stream =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|error| error.to_string())?;
    let line = serde_json::to_string(&answer).map_err(|error| error.to_string())?;
    writeln!(stream, "{line}").map_err(|error| error.to_string())
}

/// Runs `monkey-cli` as an administrator, after the question of Windows, and waits
/// for its answer. That comes over a connection inside this computer, because
/// Windows passes no standard streams on to such a process. `role` and `task` are
/// what tells it what to do, followed by what it needs for [`answer`].
pub(crate) fn as_administrator(program: &Path, role: &str, task: &str) -> Result<String, String> {
    let failed = |error: io::Error| error.to_string();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
    listener.set_nonblocking(true).map_err(failed)?;
    let port = listener.local_addr().map_err(failed)?.port();
    let token = uuid::Uuid::new_v4().simple().to_string();

    let verb = wide("runas");
    let file = wide(&program.to_string_lossy());
    let parameters = wide(&format!("{role} {task} {port} {token}"));
    let mut start = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        // The question then comes to the front, over the app.
        hwnd: unsafe { GetForegroundWindow() },
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_HIDE,
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe { ShellExecuteExW(&mut start) } == 0 {
        let error = io::Error::last_os_error();
        return Err(match error.raw_os_error() {
            Some(code) if code == ERROR_CANCELLED as i32 => {
                "Windows was not allowed to do this, so nothing has changed".to_string()
            }
            _ => format!("Could not ask for administrator rights: {error}"),
        });
    }
    let process = (!start.hProcess.is_null())
        .then(|| unsafe { OwnedHandle::from_raw_handle(start.hProcess) });
    let deadline = Instant::now() + ANSWER_TIMEOUT;
    loop {
        // Asked first, so that an answer just before the end is not missed.
        let over = process.as_ref().is_some_and(|process| {
            let waited = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) };
            waited == WAIT_OBJECT_0
        });
        while let Ok((stream, _)) = listener.accept() {
            if let Some(answer) = answer_from(stream, &token) {
                return answer.result;
            }
        }
        if over || Instant::now() >= deadline {
            return Err("The setup ended without an answer".to_string());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `None` for a connection from anybody else.
fn answer_from(stream: TcpStream, token: &str) -> Option<Answer> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(4_096))
        .read_line(&mut line)
        .ok()?;
    let answer: Answer = serde_json::from_str(&line).ok()?;
    (answer.token == token).then_some(answer)
}

// ------------------------------------------------------ as an administrator only

fn create(names: &Names) -> Result<String, String> {
    remove(names)?;
    // Long, random, and with every kind of character that a policy may ask for.
    let password = format!(
        "Lm-{}-{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let made = make(names, &password);
    if let Err(error) = made {
        let _ = remove(names);
        return Err(error);
    }
    Ok(password)
}

fn make(names: &Names, password: &str) -> Result<(), String> {
    let mut account = wide(&names.account);
    let mut group = wide(&names.group);
    let mut comment = wide(COMMENT);
    let mut secret = wide(password);
    let new_group = LOCALGROUP_INFO_1 {
        lgrpi1_name: group.as_mut_ptr(),
        lgrpi1_comment: comment.as_mut_ptr(),
    };
    let made = unsafe {
        NetLocalGroupAdd(
            std::ptr::null(),
            1,
            (&raw const new_group).cast(),
            std::ptr::null_mut(),
        )
    };
    if made != NERR_Success {
        return Err(system_error("Could not make the group", made));
    }
    let new_account = USER_INFO_1 {
        usri1_name: account.as_mut_ptr(),
        usri1_password: secret.as_mut_ptr(),
        usri1_password_age: 0,
        usri1_priv: USER_PRIV_USER,
        usri1_home_dir: std::ptr::null_mut(),
        usri1_comment: comment.as_mut_ptr(),
        usri1_flags: UF_SCRIPT | UF_DONT_EXPIRE_PASSWD | UF_PASSWD_CANT_CHANGE,
        usri1_script_path: std::ptr::null_mut(),
    };
    let made = unsafe {
        NetUserAdd(
            std::ptr::null(),
            1,
            (&raw const new_account).cast(),
            std::ptr::null_mut(),
        )
    };
    if made != NERR_Success {
        return Err(system_error("Could not make the account", made));
    }
    let sid = sid_of(&names.account)
        .map_err(|error| error.to_string())?
        .ok_or("Windows does not know the new account")?;
    let member = LOCALGROUP_MEMBERS_INFO_0 {
        lgrmi0_sid: as_psid(&sid),
    };
    let added = unsafe {
        NetLocalGroupAddMembers(
            std::ptr::null(),
            group.as_ptr(),
            0,
            (&raw const member).cast(),
            1,
        )
    };
    if added != NERR_Success {
        return Err(system_error(
            "Could not add the account to its group",
            added,
        ));
    }
    deny_other_sign_ins(&sid)?;
    let hidden = 0_u32;
    let set = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            wide(HIDDEN_ACCOUNTS).as_ptr(),
            account.as_ptr(),
            REG_DWORD,
            (&raw const hidden).cast(),
            size_of::<u32>() as u32,
        )
    };
    if set != 0 {
        return Err(system_error("Could not hide the account", set));
    }
    Ok(())
}

fn deny_other_sign_ins(sid: &[u32]) -> Result<(), String> {
    let mut names = DENIED.map(wide);
    let rights = names.each_mut().map(|name| LSA_UNICODE_STRING {
        // In bytes, without the zero at the end.
        Length: ((name.len() - 1) * size_of::<u16>()) as u16,
        MaximumLength: (name.len() * size_of::<u16>()) as u16,
        Buffer: name.as_mut_ptr(),
    });
    with_sign_in_rights(|policy| unsafe {
        LsaAddAccountRights(policy, as_psid(sid), rights.as_ptr(), rights.len() as u32)
    })
}

/// They would stay behind with the SID of an account that is gone.
fn forget_sign_in_rights(sid: &[u32]) -> Result<(), String> {
    with_sign_in_rights(|policy| unsafe {
        LsaRemoveAccountRights(policy, as_psid(sid), true, std::ptr::null(), 0)
    })
}

fn with_sign_in_rights(change: impl FnOnce(LSA_HANDLE) -> i32) -> Result<(), String> {
    let done = |status: i32| {
        if status >= 0 {
            return Ok(());
        }
        let code = unsafe { LsaNtStatusToWinError(status) };
        Err(system_error("Could not change the sign-in rights", code))
    };
    let attributes: LSA_OBJECT_ATTRIBUTES = unsafe { std::mem::zeroed() };
    let mut policy: LSA_HANDLE = unsafe { std::mem::zeroed() };
    let access = (POLICY_CREATE_ACCOUNT | POLICY_LOOKUP_NAMES) as u32;
    done(unsafe { LsaOpenPolicy(std::ptr::null(), &attributes, access, &mut policy) })?;
    let changed = done(change(policy));
    unsafe { LsaClose(policy) };
    changed
}

/// Removes what there is of the account. One of that name which this app did not
/// make stays, and is an error.
fn remove(names: &Names) -> Result<(), String> {
    let account = wide(&names.account);
    match comment_of(&account)? {
        None => {}
        Some(comment) if comment == COMMENT => {
            if let Some(sid) = sid_of(&names.account).map_err(|error| error.to_string())? {
                // Not worth keeping the account for.
                let _ = forget_sign_in_rights(&sid);
            }
            let removed = unsafe { NetUserDel(std::ptr::null(), account.as_ptr()) };
            if removed != NERR_Success && removed != NERR_UserNotFound {
                return Err(system_error("Could not remove the account", removed));
            }
        }
        Some(_) => {
            return Err(format!(
                "There is an account {} that this app did not make",
                names.account
            ))
        }
    }
    let removed = unsafe { NetLocalGroupDel(std::ptr::null(), wide(&names.group).as_ptr()) };
    if removed != NERR_Success && removed != NERR_GroupNotFound && removed != ERROR_NO_SUCH_ALIAS {
        return Err(system_error("Could not remove the group", removed));
    }
    let shown = unsafe {
        RegDeleteKeyValueW(
            HKEY_LOCAL_MACHINE,
            wide(HIDDEN_ACCOUNTS).as_ptr(),
            account.as_ptr(),
        )
    };
    if shown != 0 && shown != ERROR_FILE_NOT_FOUND {
        return Err(system_error(
            "Could not remove the entry that hides it",
            shown,
        ));
    }
    Ok(())
}

const ERROR_NO_SUCH_ALIAS: u32 = 1376;

fn comment_of(account: &[u16]) -> Result<Option<String>, String> {
    let mut buffer: *mut u8 = std::ptr::null_mut();
    let found = unsafe { NetUserGetInfo(std::ptr::null(), account.as_ptr(), 1, &mut buffer) };
    if found == NERR_UserNotFound {
        return Ok(None);
    }
    if found != NERR_Success {
        return Err(system_error("Could not look for the account", found));
    }
    let comment = unsafe {
        let text = (*buffer.cast::<USER_INFO_1>()).usri1_comment;
        let length = if text.is_null() {
            0
        } else {
            (0..).take_while(|at| *text.add(*at) != 0).count()
        };
        let comment = if length == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
        };
        NetApiBufferFree(buffer.cast());
        comment
    };
    Ok(Some(comment))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_person_has_an_account_with_a_name_that_windows_takes() {
        let one = Names::of("S-1-5-21-1-2-3-1001");
        assert_eq!(one.account, Names::of("S-1-5-21-1-2-3-1001").account);
        assert_ne!(one.account, Names::of("S-1-5-21-1-2-3-1002").account);
        assert!(one.account.len() <= 20, "{}", one.account);
    }

    #[test]
    fn only_its_own_first_argument_gives_the_program_another_part() {
        let arguments = |all: &[&str]| all.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(play_role(&arguments(&["monkey-cli"])), None);
        assert_eq!(
            play_role(&arguments(&["monkey-cli", "chat", "start"])),
            None
        );
        assert_eq!(
            play_role(&arguments(&["monkey-cli", ROLE, "dance"])),
            Some(1)
        );
    }

    #[test]
    fn only_the_program_that_was_started_can_answer() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let say = |token: &str| {
            let mut stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let answer = Answer {
                token: token.to_string(),
                result: Ok("secret".to_string()),
            };
            writeln!(stream, "{}", serde_json::to_string(&answer).unwrap()).unwrap();
            answer_from(listener.accept().unwrap().0, "right")
        };
        assert!(say("wrong").is_none());
        assert_eq!(say("right").unwrap().result.unwrap(), "secret");
    }

    #[test]
    fn a_name_without_an_account_is_not_an_error() {
        assert!(sid_of("lm-nobody-has-this").unwrap().is_none());
    }
}
