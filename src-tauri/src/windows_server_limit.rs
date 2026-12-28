//! The confinement of a dev server on Windows: it may use the network, and of the
//! user's own folder it sees the project and what it needs to run.
//!
//! An AppContainer, which holds every other command of the agent, gets no
//! connections from outside itself, and Node does not start in one. So a saved
//! dev server runs with a *restricted* copy of the user's own token. Everything it
//! opens must be allowed twice: to the user, and to one of the SIDs listed here.
//! These are the groups that every user of the computer is in, which open Windows
//! and the installed programs, and one SID that is made up for the workspace. That
//! one stands in the ACL of the workspace and of the command's private folder. A
//! second one, for reading, stands in the ACL of the tools in the user's folder.
//!
//! What it does not do: keep the server from the network, from what every user may
//! read, or from making new files where every user may. That is why the person is
//! asked each time, in every mode; see `dev_server_tool`.
//!
//! A token that is restricted for writing only would be simpler, and hold less:
//! with one, the server can ask the Explorer of the user to open a script, which
//! then runs without any limits. `tests/windows_server_limit.rs` tries that.
//!
//! The command also gets a window station of its own. Without one it could type
//! into the user's windows, and so have another program act for it.
//!
//! Named pipes that a program makes without saying who may use them are writable
//! for the user only, which this token does not satisfy. Node makes such pipes
//! for a child process it talks to, so tools that need one (Next.js, the esbuild
//! in Vite 7) fail with `spawn EPERM`. They work once dev servers have a Windows
//! account of their own: see [`crate::windows_server_account`], which uses this
//! confinement inside that account.

use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::Mutex;

use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{LocalFree, HANDLE};
use windows_sys::Win32::Security::Authorization::{
    SetEntriesInAclW, EXPLICIT_ACCESS_W, GRANT_ACCESS, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN,
    TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    CopySid, CreateRestrictedToken, CreateWellKnownSid, GetLengthSid, GetTokenInformation,
    InitializeSecurityDescriptor, SetSecurityDescriptorDacl, SetTokenInformation,
    SetUserObjectSecurity, TokenDefaultDacl, TokenUser, WinBuiltinUsersSid,
    WinCreatorOwnerRightsSid, WinLocalSystemSid, WinWorldSid, ACL, DACL_SECURITY_INFORMATION,
    DISABLE_MAX_PRIVILEGE, LUA_TOKEN, NO_INHERITANCE, PSID, SECURITY_ATTRIBUTES,
    SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES, TOKEN_ALL_ACCESS,
    TOKEN_DEFAULT_DACL, TOKEN_USER,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, CloseWindowStation, CreateDesktopW, CreateWindowStationW,
    GetProcessWindowStation, GetUserObjectInformationW, SetProcessWindowStation, HDESK, HWINSTA,
    UOI_NAME,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const GENERIC_ALL: u32 = 0x1000_0000;
const READ_CONTROL: u32 = 0x0002_0000;
const SECURITY_DESCRIPTOR_REVISION: u32 = 1;
/// Bump it to give every workspace a new SID, which leaves the old ones without
/// any use.
const POLICY_VERSION: &[u8] = b"workspace-server-limit-v1";

fn os_error(call: &str) -> io::Error {
    let error = io::Error::last_os_error();
    io::Error::new(error.kind(), format!("{call} failed: {error}"))
}

/// A SID for `name` that belongs to no account. `S-1-9` is the authority that
/// Windows leaves to programs for their own SIDs.
fn own_sid(name: &[u8]) -> Vec<u32> {
    let digest = Sha256::new()
        .chain_update(POLICY_VERSION)
        .chain_update(name)
        .finalize();
    // Revision 1, eight parts, authority 9, and the parts.
    let mut sid = vec![
        u32::from_le_bytes([1, 8, 0, 0]),
        u32::from_le_bytes([0, 0, 0, 9]),
    ];
    sid.extend(
        digest
            .chunks_exact(4)
            .map(|part| u32::from_le_bytes([part[0], part[1], part[2], part[3]])),
    );
    sid
}

/// Two workspaces never share one, so a server of the one cannot reach the other.
pub(crate) fn workspace_sid(workspace: &Path) -> io::Result<Vec<u32>> {
    Ok(own_sid(
        workspace.canonicalize()?.as_os_str().as_encoded_bytes(),
    ))
}

/// Windows gives a sign-in one unnamed window station, so all these commands
/// share it, each with a desktop of its own.
fn station_sid() -> Vec<u32> {
    own_sid(b"window station")
}

/// The same for every workspace: to open a tool means to go through each of its
/// files, which takes a minute for a Rust toolchain.
pub(crate) fn tools_sid() -> Vec<u32> {
    own_sid(b"tools")
}

pub(crate) fn well_known_sid(kind: i32) -> io::Result<Vec<u32>> {
    let mut size = SECURITY_MAX_SID_SIZE;
    let mut sid = vec![0_u32; (size as usize).div_ceil(size_of::<u32>())];
    if unsafe {
        CreateWellKnownSid(
            kind,
            std::ptr::null_mut(),
            sid.as_mut_ptr().cast(),
            &mut size,
        )
    } == 0
    {
        return Err(os_error("CreateWellKnownSid"));
    }
    Ok(sid)
}

/// The user this process runs as.
pub(crate) fn own_user() -> io::Result<Vec<u32>> {
    let user = token_user(&own_token()?)?;
    unsafe { copied((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// # Safety
/// `sid` points to a valid SID.
pub(crate) unsafe fn copied(sid: PSID) -> io::Result<Vec<u32>> {
    let size = GetLengthSid(sid);
    let mut copy = vec![0_u32; (size as usize).div_ceil(size_of::<u32>())];
    if CopySid(size, copy.as_mut_ptr().cast(), sid) == 0 {
        return Err(os_error("CopySid"));
    }
    Ok(copy)
}

pub(crate) fn as_psid(sid: &[u32]) -> PSID {
    sid.as_ptr() as PSID
}

pub(crate) fn own_token() -> io::Result<OwnedHandle> {
    let mut own: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut own) } == 0 {
        return Err(os_error("OpenProcessToken"));
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(own) })
}

/// What a token says about its user: a `TOKEN_USER` and the SID it points to.
fn token_user(token: &OwnedHandle) -> io::Result<Vec<usize>> {
    let mut size = 0;
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            std::ptr::null_mut(),
            0,
            &mut size,
        );
    }
    let mut buffer = vec![0_usize; (size as usize).div_ceil(size_of::<usize>()).max(1)];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(os_error("GetTokenInformation(TokenUser)"));
    }
    Ok(buffer)
}

/// An ACL for something that is not a file.
pub(crate) struct FullAccess(*mut ACL);

impl FullAccess {
    /// Gives each of `sids` everything and nobody else anything.
    pub(crate) fn to(sids: &[PSID]) -> io::Result<Self> {
        let all: Vec<(PSID, u32)> = sids.iter().map(|sid| (*sid, GENERIC_ALL)).collect();
        Self::granting(&all)
    }

    /// Like [`Self::to`]. Besides, whoever owns the object may only look at its
    /// ACL. Windows lets an owner change it otherwise, and all dev servers run
    /// as the same user, so any of them would own what another one makes.
    pub(crate) fn even_against_the_owner(sids: &[PSID]) -> io::Result<Self> {
        let owner = well_known_sid(WinCreatorOwnerRightsSid)?;
        let mut all: Vec<(PSID, u32)> = sids.iter().map(|sid| (*sid, GENERIC_ALL)).collect();
        all.push((as_psid(&owner), READ_CONTROL));
        Self::granting(&all)
    }

    fn granting(grants: &[(PSID, u32)]) -> io::Result<Self> {
        let entries: Vec<EXPLICIT_ACCESS_W> = grants
            .iter()
            .map(|(sid, permissions)| EXPLICIT_ACCESS_W {
                grfAccessPermissions: *permissions,
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: NO_INHERITANCE,
                Trustee: TRUSTEE_W {
                    pMultipleTrustee: std::ptr::null_mut(),
                    MultipleTrusteeOperation: 0,
                    TrusteeForm: TRUSTEE_IS_SID,
                    TrusteeType: TRUSTEE_IS_UNKNOWN,
                    ptstrName: sid.cast(),
                },
            })
            .collect();
        let mut acl = std::ptr::null_mut();
        let made = unsafe {
            SetEntriesInAclW(
                entries.len() as u32,
                entries.as_ptr(),
                std::ptr::null(),
                &mut acl,
            )
        };
        if made != 0 {
            return Err(io::Error::from_raw_os_error(made as i32));
        }
        Ok(Self(acl))
    }

    /// For something new that gets this ACL. `descriptor` has to live as long.
    pub(crate) fn attributes(
        &self,
        descriptor: &mut SECURITY_DESCRIPTOR,
    ) -> io::Result<SECURITY_ATTRIBUTES> {
        let descriptor: *mut SECURITY_DESCRIPTOR = descriptor;
        if unsafe { InitializeSecurityDescriptor(descriptor.cast(), SECURITY_DESCRIPTOR_REVISION) }
            == 0
            || unsafe { SetSecurityDescriptorDacl(descriptor.cast(), 1, self.0, 0) } == 0
        {
            return Err(os_error("SetSecurityDescriptorDacl"));
        }
        Ok(SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.cast(),
            bInheritHandle: 0,
        })
    }
}

impl Drop for FullAccess {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0.cast());
        }
    }
}

/// A desktop in another window station than the user's, who never sees it. From
/// there the user's own windows cannot be reached.
pub(crate) struct PrivateDesktop {
    station: HWINSTA,
    desktop: HDESK,
    /// `station\desktop`, as a process is told where to run.
    name: Vec<u16>,
}

// Two handles that are only passed to calls that close them.
unsafe impl Send for PrivateDesktop {}
unsafe impl Sync for PrivateDesktop {}

impl PrivateDesktop {
    /// One that this user makes for a process of the user `account`.
    pub(crate) fn for_account(account: &[u32]) -> io::Result<Self> {
        let user = own_user()?;
        let system = well_known_sid(WinLocalSystemSid)?;
        let station = station_sid();
        let station_access =
            FullAccess::to(&[&user, &system, &station, account].map(|sid| as_psid(sid)))?;
        let desktop_access = FullAccess::to(&[&user, &system, account].map(|sid| as_psid(sid)))?;
        let private = Self::create(&station_access, &desktop_access)?;
        // The window station may be there already, for a server without an account.
        let mut descriptor: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let attributes = station_access.attributes(&mut descriptor)?;
        if unsafe {
            SetUserObjectSecurity(
                private.station.cast(),
                &DACL_SECURITY_INFORMATION,
                attributes.lpSecurityDescriptor,
            )
        } == 0
        {
            return Err(os_error("SetUserObjectSecurity"));
        }
        Ok(private)
    }

    /// `station\desktop`, with the terminating zero.
    pub(crate) fn name(&self) -> &[u16] {
        &self.name
    }

    fn create(station_access: &FullAccess, desktop_access: &FullAccess) -> io::Result<Self> {
        /// A desktop is made in the window station this process is in, so the
        /// process has to be there for a moment, and only for one desktop at once.
        static MOVING: Mutex<()> = Mutex::new(());

        let mut for_station: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let for_station = station_access.attributes(&mut for_station)?;
        let mut for_desktop: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let for_desktop = desktop_access.attributes(&mut for_desktop)?;

        let _moving = MOVING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let station =
            unsafe { CreateWindowStationW(std::ptr::null(), 0, GENERIC_ALL, &for_station) };
        if station.is_null() {
            return Err(os_error("CreateWindowStationW"));
        }
        // From here on dropping `private` closes what there is.
        let mut private = Self {
            station,
            desktop: std::ptr::null_mut(),
            name: station_name(station)?,
        };
        let desktop_name: Vec<u16> = format!("dev-server-{}", uuid::Uuid::new_v4().simple())
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            let home = GetProcessWindowStation();
            if SetProcessWindowStation(station) == 0 {
                return Err(os_error("SetProcessWindowStation"));
            }
            private.desktop = CreateDesktopW(
                desktop_name.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                GENERIC_ALL,
                &for_desktop,
            );
            let made = (!private.desktop.is_null())
                .then_some(())
                .ok_or_else(|| os_error("CreateDesktopW"));
            if SetProcessWindowStation(home) == 0 {
                return Err(os_error("SetProcessWindowStation(back)"));
            }
            made?;
        }
        private.name.push(u16::from(b'\\'));
        private.name.extend(desktop_name);
        Ok(private)
    }
}

impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        unsafe {
            if !self.desktop.is_null() {
                CloseDesktop(self.desktop);
            }
            CloseWindowStation(self.station);
        }
    }
}

/// Without the terminating zero.
fn station_name(station: HWINSTA) -> io::Result<Vec<u16>> {
    let mut name = vec![0_u16; 256];
    let mut bytes = 0;
    if unsafe {
        GetUserObjectInformationW(
            station.cast(),
            UOI_NAME,
            name.as_mut_ptr().cast(),
            (name.len() * size_of::<u16>()) as u32,
            &mut bytes,
        )
    } == 0
    {
        let error = os_error("GetUserObjectInformationW");
        unsafe { CloseWindowStation(station) };
        return Err(error);
    }
    name.truncate((bytes as usize / size_of::<u16>()).saturating_sub(1));
    Ok(name)
}

enum Desktop {
    Own(PrivateDesktop),
    /// Of the user who started this process, who also keeps it.
    Given(Vec<u16>),
}

/// What a command needs to run like this. It is held as long as the command runs.
pub struct ServerLimit {
    sid: Vec<u32>,
    token: OwnedHandle,
    desktop: Desktop,
}

/// Who else than the command itself may use what it makes, and where it runs.
/// This is for a process in the account of the dev servers.
pub(crate) struct InAccount<'a> {
    /// The user who asked for the server.
    pub person: &'a [u32],
    /// The group that only the account is in.
    pub group: &'a [u32],
    pub desktop: Vec<u16>,
}

impl ServerLimit {
    pub fn for_workspace(workspace: &Path) -> io::Result<Self> {
        Self::new(workspace_sid(workspace)?, None)
    }

    pub(crate) fn in_account(workspace_sid: Vec<u32>, account: InAccount<'_>) -> io::Result<Self> {
        Self::new(workspace_sid, Some(account))
    }

    fn new(sid: Vec<u32>, account: Option<InAccount<'_>>) -> io::Result<Self> {
        let user = own_user()?;
        let tools = tools_sid();
        let station = station_sid();
        let everyone = well_known_sid(WinWorldSid)?;
        let users = well_known_sid(WinBuiltinUsersSid)?;
        let system = well_known_sid(WinLocalSystemSid)?;

        // "Everyone" is what makes `NUL` and the like work, "Users" opens Windows
        // and the installed programs. An account of its own has nothing to lose,
        // and with its SID the pipes to child processes work.
        let last = if account.is_some() { &user } else { &station };
        let also_allowed = [&sid, &tools, &everyone, &users, last].map(|sid| SID_AND_ATTRIBUTES {
            Sid: as_psid(sid),
            Attributes: 0,
        });
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe {
            CreateRestrictedToken(
                own_token()?.as_raw_handle(),
                DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
                0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                also_allowed.len() as u32,
                also_allowed.as_ptr(),
                &mut token,
            )
        } == 0
        {
            return Err(os_error("CreateRestrictedToken"));
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token) };

        // What the command makes without an ACL of its own, such as a process or
        // an event, has to stay usable for the command itself.
        let access = match &account {
            None => FullAccess::to(&[as_psid(&user), as_psid(&system), as_psid(&sid)])?,
            // And closed to the server of another project, which is the same user.
            Some(account) => FullAccess::even_against_the_owner(&[
                as_psid(account.person),
                as_psid(&system),
                as_psid(account.group),
                as_psid(&sid),
            ])?,
        };
        let default = TOKEN_DEFAULT_DACL {
            DefaultDacl: access.0,
        };
        if unsafe {
            SetTokenInformation(
                token.as_raw_handle(),
                TokenDefaultDacl,
                (&raw const default).cast(),
                size_of::<TOKEN_DEFAULT_DACL>() as u32,
            )
        } == 0
        {
            return Err(os_error("SetTokenInformation(TokenDefaultDacl)"));
        }
        let desktop = match account {
            Some(account) => Desktop::Given(account.desktop),
            None => {
                let station_access =
                    FullAccess::to(&[as_psid(&user), as_psid(&system), as_psid(&station)])?;
                Desktop::Own(PrivateDesktop::create(&station_access, &access)?)
            }
        };
        Ok(Self {
            sid,
            token,
            desktop,
        })
    }

    pub(crate) fn sid(&self) -> PSID {
        as_psid(&self.sid)
    }

    pub(crate) fn token(&self) -> HANDLE {
        self.token.as_raw_handle()
    }

    /// For `STARTUPINFOW::lpDesktop`.
    pub(crate) fn desktop(&self) -> *mut u16 {
        match &self.desktop {
            Desktop::Own(desktop) => desktop.name.as_ptr().cast_mut(),
            Desktop::Given(name) => name.as_ptr().cast_mut(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_keeps_its_sid_and_shares_it_with_no_other() {
        let base = std::env::temp_dir().join(format!("lm-limit-{}", uuid::Uuid::new_v4()));
        for name in ["one", "two"] {
            std::fs::create_dir_all(base.join(name)).unwrap();
        }
        let one = workspace_sid(&base.join("one")).unwrap();
        assert_eq!(one, workspace_sid(&base.join("two/../one")).unwrap());
        assert_ne!(one, workspace_sid(&base.join("two")).unwrap());
        assert_ne!(
            unsafe { windows_sys::Win32::Security::IsValidSid(one.as_ptr() as PSID) },
            0
        );
        std::fs::remove_dir_all(base).unwrap();
    }
}
