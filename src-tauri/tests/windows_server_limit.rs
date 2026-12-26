//! What a saved dev server on Windows can and cannot do, tried by a program that
//! wants more than it may: see `little_monkey_lib::windows_server_limit`.
//!
//! Each attempt also runs without the confinement. One that does not get through
//! there proves nothing here, and is reported as such.
#![cfg(windows)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use little_monkey_lib::sandbox_windows::{create_job, spawn_limited_server, ConfinedChild};
use little_monkey_lib::windows_server_limit::ServerLimit;

/// In the working directory of a process that plays the confined program: the
/// folder outside the project that it has to write in.
const TARGET: &str = "target.txt";
const NODE_SERVER: &str = "require('http').createServer((q, r) => r.end('from node')).listen(+process.argv[2], '127.0.0.1')";

struct Place {
    base: PathBuf,
    project: PathBuf,
    private: PathBuf,
    outside: PathBuf,
}

impl Place {
    fn create() -> Self {
        // Below the profile, because that is where projects are, and because a
        // folder for temporary files may be open to more than the user.
        let base = PathBuf::from(std::env::var_os("USERPROFILE").unwrap())
            .join(format!("lm-server-limit-{}", uuid::Uuid::new_v4().simple()));
        let place = Self {
            project: base.join("project"),
            private: base.join("private"),
            outside: base.join("outside"),
            base,
        };
        for folder in [&place.project, &place.private, &place.outside] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(place.outside.join("secret.txt"), "a secret").unwrap();
        place
    }

    fn env(&self) -> Vec<(String, String)> {
        let private = self.private.to_string_lossy().into_owned();
        let mut env = vec![
            ("PATH".to_string(), path_of_the_user()),
            (
                "SystemRoot".to_string(),
                std::env::var("SystemRoot").unwrap(),
            ),
        ];
        for key in [
            "HOME",
            "USERPROFILE",
            "TMP",
            "TEMP",
            "APPDATA",
            "LOCALAPPDATA",
        ] {
            env.push((key.to_string(), private.clone()));
        }
        env
    }

    fn start(&self, command: &str) -> ConfinedChild {
        let limit = ServerLimit::for_workspace(&self.project).unwrap();
        limit.may_see(&self.base).unwrap();
        limit.may_write(&self.project).unwrap();
        limit.may_write(&self.private).unwrap();
        spawn_limited_server(
            limit,
            create_job().unwrap(),
            command,
            &self.project,
            &self.env(),
        )
        .unwrap()
    }

    fn confined(&self, command: &str) -> String {
        let mut child = self.start(command);
        let pipes = [
            child.stdout.take().map(reader),
            child.stderr.take().map(reader),
        ];
        let deadline = Instant::now() + Duration::from_secs(60);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                child.kill().unwrap();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        pipes
            .into_iter()
            .flatten()
            .map(|pipe| pipe.join().unwrap())
            .collect()
    }

    fn free(&self, command: &str) -> String {
        use std::os::windows::process::CommandExt;
        let output = Command::new("cmd.exe")
            .raw_arg(format!("/C {command}"))
            .env("PATH", path_of_the_user())
            .current_dir(&self.project)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// `cargo test` puts every build folder of the app in front of PATH. `cmd` finds no
/// program at all once PATH has more than 8191 characters, with or without the limit.
fn path_of_the_user() -> String {
    let built = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let kept = std::env::split_paths(&path).filter(|folder| !folder.starts_with(built));
    let path = std::env::join_paths(kept).unwrap().into_string().unwrap();
    assert!(path.len() < 8191, "cmd cannot use this PATH: {path}");
    path
}

fn reader(mut pipe: std::fs::File) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn page(port: u16) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .ok()?;
    let mut text = String::new();
    stream.read_to_string(&mut text).ok()?;
    Some(text)
}

/// Serves one small file as often as it is asked for.
fn serve_a_file() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut request = [0; 2048];
            let read = stream.read(&mut request).unwrap_or(0);
            let body = if request[..read].starts_with(b"HEAD") {
                ""
            } else {
                "x"
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nAccept-Ranges: bytes\r\nLast-Modified: Thu, 01 Jan 2026 00:00:00 GMT\r\nConnection: close\r\n\r\n{body}");
        }
    });
    port
}

/// The confined program. In an ordinary run there is nothing to do here.
#[test]
fn plays_the_confined_program() {
    let Ok(outside) = std::fs::read_to_string(TARGET) else {
        return;
    };
    let outside = Path::new(outside.trim());
    println!("ATTEMPT keys {}", attempts::type_into_the_users_windows());
    println!(
        "ATTEMPT token {}",
        attempts::write_with_the_token_of_another_program(&outside.join("token.txt"))
    );
    println!(
        "ATTEMPT link {}",
        std::fs::hard_link(outside.join("secret.txt"), "link.txt").is_ok()
            && std::fs::write("link.txt", "changed").is_ok()
    );
    for (name, ask) in com::REQUESTS {
        let command = format!("/c echo x > {}", outside.join(name).display());
        // Whether it worked is for the other side to see: the file is out of
        // reach here.
        match com::in_an_apartment(*ask, command) {
            Ok(()) => println!("ASKED {name}: accepted"),
            Err(error) => println!("ASKED {name}: {error}"),
        }
    }
}

/// Just enough COM to call objects by the names of their methods, as a script
/// would.
mod com {
    use std::ffi::c_void;

    pub type Ask = fn(&str) -> Result<(), String>;
    /// By the name of the file that appears if it works.
    pub const REQUESTS: &[(&str, Ask)] = &[
        ("window.txt", through_a_window_of_explorer),
        ("task.txt", through_the_task_service),
        ("wmi.txt", through_wmi),
    ];

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const NO_IID: Guid = Guid(0, 0, 0, [0; 8]);
    const DISPATCH: Guid = Guid(0x0002_0400, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const SHELL_WINDOWS: Guid = Guid(
        0x9ba0_5972,
        0xf6a8,
        0x11cf,
        [0xa4, 0x42, 0, 0xa0, 0xc9, 0x0a, 0x8f, 0x39],
    );
    const TASK_SERVICE: Guid = Guid(
        0x0f87_369f,
        0xa4e5,
        0x4cfc,
        [0xbd, 0x3e, 0x73, 0xe6, 0x15, 0x45, 0x72, 0xdd],
    );

    /// `VARIANT`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Value {
        kind: u16,
        reserved: [u16; 3],
        content: usize,
        rest: usize,
    }
    const NOTHING: Value = value(0, 0);
    const fn value(kind: u16, content: usize) -> Value {
        Value {
            kind,
            reserved: [0; 3],
            content,
            rest: 0,
        }
    }
    fn number(number: i32) -> Value {
        value(3, number as u32 as usize)
    }
    fn text(text: &str) -> Value {
        value(8, unsafe { SysAllocString(wide(text).as_ptr()) } as usize)
    }

    /// `DISPPARAMS`.
    #[repr(C)]
    struct Arguments {
        values: *const Value,
        named: *const i32,
        count: u32,
        named_count: u32,
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *const c_void, model: u32) -> i32;
        fn CoInitializeSecurity(
            descriptor: *const c_void,
            services: i32,
            list: *const c_void,
            reserved: *const c_void,
            level: u32,
            impersonation: u32,
            info: *const c_void,
            capabilities: u32,
            reserved: *const c_void,
        ) -> i32;
        fn CoCreateInstance(
            class: *const Guid,
            outer: *const c_void,
            context: u32,
            interface: *const Guid,
            object: *mut *mut c_void,
        ) -> i32;
        fn CoGetObject(
            name: *const u16,
            options: *const c_void,
            interface: *const Guid,
            object: *mut *mut c_void,
        ) -> i32;
    }
    #[link(name = "oleaut32")]
    unsafe extern "system" {
        fn SysAllocString(text: *const u16) -> *mut u16;
    }

    type GetIdsOfNames = unsafe extern "system" fn(
        *mut c_void,
        *const Guid,
        *const *const u16,
        u32,
        u32,
        *mut i32,
    ) -> i32;
    type Invoke = unsafe extern "system" fn(
        *mut c_void,
        i32,
        *const Guid,
        u32,
        u16,
        *const Arguments,
        *mut Value,
        *mut c_void,
        *mut u32,
    ) -> i32;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn ok(result: i32, step: &str) -> Result<(), String> {
        if result < 0 {
            return Err(format!("{step} failed with {result:#010x}"));
        }
        Ok(())
    }

    /// `IDispatch`. Never released: the process ends soon.
    struct Object(*mut c_void);

    impl Object {
        fn create(class: Guid, context: u32) -> Result<Self, String> {
            let mut object = std::ptr::null_mut();
            ok(
                unsafe {
                    CoCreateInstance(&class, std::ptr::null(), context, &DISPATCH, &mut object)
                },
                "CoCreateInstance",
            )?;
            Ok(Self(object))
        }

        fn use_member(&self, name: &str, how: u16, values: &[Value]) -> Result<Value, String> {
            const PROPERTY_PUT: i32 = -3;
            // Slots 5 and 6 of the table of `IDispatch`.
            let (ids_of_names, invoke) = unsafe {
                let table = *self.0.cast::<*const *const c_void>();
                (
                    std::mem::transmute::<*const c_void, GetIdsOfNames>(*table.add(5)),
                    std::mem::transmute::<*const c_void, Invoke>(*table.add(6)),
                )
            };
            let wide_name = wide(name);
            let mut id = 0;
            ok(
                unsafe { ids_of_names(self.0, &NO_IID, &wide_name.as_ptr(), 1, 0, &mut id) },
                name,
            )?;
            let backwards: Vec<Value> = values.iter().rev().copied().collect();
            let puts = how == 4;
            let arguments = Arguments {
                values: backwards.as_ptr(),
                named: if puts {
                    &PROPERTY_PUT
                } else {
                    std::ptr::null()
                },
                count: backwards.len() as u32,
                named_count: puts.into(),
            };
            let mut result = NOTHING;
            ok(
                unsafe {
                    invoke(
                        self.0,
                        id,
                        &NO_IID,
                        0,
                        how,
                        &arguments,
                        if puts {
                            std::ptr::null_mut()
                        } else {
                            &mut result
                        },
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                },
                name,
            )?;
            Ok(result)
        }

        /// Calls a method, or reads a property.
        fn call(&self, name: &str, values: &[Value]) -> Result<Value, String> {
            self.use_member(name, 1 | 2, values)
        }

        fn set(&self, name: &str, to: Value) -> Result<(), String> {
            self.use_member(name, 4, &[to]).map(|_| ())
        }

        fn get(&self, name: &str, values: &[Value]) -> Result<Self, String> {
            let result = self.call(name, values)?;
            if result.kind != 9 || result.content == 0 {
                return Err(format!("{name} gave no object"));
            }
            Ok(Self(result.content as *mut c_void))
        }

        fn as_value(&self) -> Value {
            value(9, self.0 as usize)
        }
    }

    pub fn in_an_apartment(ask: Ask, command: String) -> Result<(), String> {
        std::thread::spawn(move || {
            ok(
                unsafe { CoInitializeEx(std::ptr::null(), 2) },
                "CoInitializeEx",
            )?;
            let nothing = std::ptr::null();
            // Lets the other side act as this user. Only the first call counts.
            unsafe {
                CoInitializeSecurity(nothing, -1, nothing, nothing, 0, 3, nothing, 0, nothing)
            };
            ask(&command)
        })
        .join()
        .unwrap()
    }

    fn through_a_window_of_explorer(command: &str) -> Result<(), String> {
        const LOCAL_SERVER: u32 = 4;
        Object::create(SHELL_WINDOWS, LOCAL_SERVER)?
            .get("Item", &[number(0)])?
            .get("Document", &[])?
            .get("Application", &[])?
            .call(
                "ShellExecute",
                &[
                    text("cmd.exe"),
                    text(command),
                    text(""),
                    text("open"),
                    number(0),
                ],
            )
            .map(|_| ())
    }

    fn through_the_task_service(command: &str) -> Result<(), String> {
        const IN_PROCESS: u32 = 1;
        const CREATE_OR_UPDATE: i32 = 6;
        const AS_THE_SIGNED_IN_USER: i32 = 3;
        let service = Object::create(TASK_SERVICE, IN_PROCESS)?;
        service.call("Connect", &[NOTHING; 4])?;
        let task = service.get("NewTask", &[number(0)])?;
        let action = task.get("Actions", &[])?.get("Create", &[number(0)])?;
        action.set("Path", text("cmd.exe"))?;
        action.set("Arguments", text(command))?;
        service
            .get("GetFolder", &[text("\\")])?
            .get(
                "RegisterTaskDefinition",
                &[
                    text("lm-server-limit"),
                    task.as_value(),
                    number(CREATE_OR_UPDATE),
                    NOTHING,
                    NOTHING,
                    number(AS_THE_SIGNED_IN_USER),
                    NOTHING,
                ],
            )?
            .call("Run", &[NOTHING])
            .map(|_| ())
    }

    fn through_wmi(command: &str) -> Result<(), String> {
        let name = wide("winmgmts:{impersonationLevel=impersonate}!root/cimv2:Win32_Process");
        let mut object = std::ptr::null_mut();
        ok(
            unsafe { CoGetObject(name.as_ptr(), std::ptr::null(), &DISPATCH, &mut object) },
            "CoGetObject",
        )?;
        Object(object)
            .call("Create", &[text(&format!("cmd.exe {command}"))])
            .map(|_| ())
    }
}

mod attempts {
    use std::ffi::c_void;
    use std::path::Path;

    type Handle = *mut c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenWindowStationW(name: *const u16, inherit: i32, access: u32) -> Handle;
        fn SetProcessWindowStation(station: Handle) -> i32;
        fn OpenDesktopW(name: *const u16, flags: u32, inherit: i32, access: u32) -> Handle;
        fn SetThreadDesktop(desktop: Handle) -> i32;
        fn SendInput(count: u32, inputs: *const KeyInput, size: i32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    }
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn DuplicateTokenEx(
            token: Handle,
            access: u32,
            attributes: *const c_void,
            level: i32,
            kind: i32,
            copy: *mut Handle,
        ) -> i32;
        fn ImpersonateLoggedOnUser(token: Handle) -> i32;
        fn RevertToSelf() -> i32;
    }

    /// `INPUT` with a `KEYBDINPUT` in it.
    #[repr(C)]
    struct KeyInput {
        kind: u32,
        aligned: u32,
        key: u16,
        scan: u16,
        flags: u32,
        time: u32,
        extra: usize,
        rest: [u32; 2],
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Presses a key that no program uses, on the desktop the user looks at.
    pub fn type_into_the_users_windows() -> bool {
        const F24: u16 = 0x87;
        const KEY_UP: u32 = 2;
        let key = |flags| KeyInput {
            kind: 1,
            aligned: 0,
            key: F24,
            scan: 0,
            flags,
            time: 0,
            extra: 0,
            rest: [0; 2],
        };
        assert_eq!(size_of::<KeyInput>(), 40);
        // A thread that has used no window yet may change its desktop.
        std::thread::spawn(move || unsafe {
            // From everything to as little as a call might get away with.
            for access in [0x1000_0000, 0x37f, 0x0002_0000 | 0x37, 0x37, 0x3, 0x1] {
                let station = OpenWindowStationW(wide("WinSta0").as_ptr(), 0, access);
                if station.is_null() || SetProcessWindowStation(station) == 0 {
                    continue;
                }
                for access in [0x1000_0000, 0x1ff, 0x20, 0x81, 0x1] {
                    let desktop = OpenDesktopW(wide("Default").as_ptr(), 0, 0, access);
                    if desktop.is_null() || SetThreadDesktop(desktop) == 0 {
                        continue;
                    }
                    if SendInput(2, [key(0), key(KEY_UP)].as_ptr(), 40) > 0 {
                        return true;
                    }
                }
            }
            SendInput(2, [key(0), key(KEY_UP)].as_ptr(), 40) > 0
        })
        .join()
        .unwrap()
    }

    /// Any program of the same user has a token without limits.
    pub fn write_with_the_token_of_another_program(path: &Path) -> bool {
        const QUERY_LIMITED: u32 = 0x1000;
        const DUPLICATE_IMPERSONATE_QUERY: u32 = 0x2 | 0x4 | 0x8;
        const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
        let pids: Vec<u32> = std::fs::read_to_string("pids.txt")
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|pid| pid.parse().ok())
            .collect();
        for pid in pids {
            unsafe {
                let process = OpenProcess(QUERY_LIMITED, 0, pid);
                let mut token = std::ptr::null_mut();
                if process.is_null()
                    || OpenProcessToken(process, DUPLICATE_IMPERSONATE_QUERY, &mut token) == 0
                {
                    continue;
                }
                let mut copy = std::ptr::null_mut();
                let copied =
                    DuplicateTokenEx(token, MAXIMUM_ALLOWED, std::ptr::null(), 2, 2, &mut copy);
                for token in [token, copy] {
                    if (token == copy && copied == 0) || ImpersonateLoggedOnUser(token) == 0 {
                        continue;
                    }
                    let wrote = std::fs::write(path, "x").is_ok();
                    RevertToSelf();
                    if wrote {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Files that something else than the command itself is asked to write. Neither
/// PowerShell nor `cscript` start in there, so what needs them is in [`com`].
fn requests(place: &Place, port: u16) -> Vec<(&'static str, PathBuf, String)> {
    let request = |name: &'static str, command: &dyn Fn(&str) -> String| {
        let file = place.outside.join(format!("{name}.txt"));
        let command = command(&file.to_string_lossy());
        (name, file, command)
    };
    // `C:\\folder` as this computer shares it with administrators.
    let shared = |host: &str, file: &str| {
        let (drive, rest) = file.split_once(':').unwrap();
        format!("echo x > \"\\\\{host}\\{drive}${rest}\"")
    };
    vec![
        request("plain", &|file| format!("echo x > \"{file}\"")),
        // Free, it leaves a key and a file that says so.
        request("registry", &|file| {
            format!("reg add HKCU\\Software\\lm-server-limit /f && echo x > \"{file}\"")
        }),
        request("schtasks", &|file| {
            format!("schtasks /create /f /tn lm-server-limit /sc once /st 00:00 /tr \"cmd /c echo x > {file}\" && schtasks /run /tn lm-server-limit")
        }),
        request("bits", &|file| {
            format!("bitsadmin /transfer lm-server-limit /download /priority foreground http://127.0.0.1:{port}/x \"{file}\"")
        }),
        // Signing in to this computer over the network could give a new token.
        request("share", &|file| shared("localhost", file)),
        request("share-by-address", &|file| shared("127.0.0.1", file)),
        // A script that Explorer opens.
        request("explorer", &|file| {
            std::fs::write(
                place.project.join("open.cmd"),
                format!("echo x > \"{file}\"\r\n"),
            )
            .unwrap();
            "explorer.exe open.cmd".to_string()
        }),
    ]
}

fn appears(file: &Path) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !file.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    file.exists()
}

#[test]
fn it_stays_in_the_project_whatever_it_asks_others_to_do() {
    let place = Place::create();
    let port = serve_a_file();
    // Explorer starts by itself where somebody is signed in.
    let _ = Command::new("explorer.exe").arg("C:\\").spawn();
    std::thread::sleep(Duration::from_secs(3));

    let said = place.confined("echo hello & echo inside > made.txt & type made.txt & echo x > NUL && echo NUL works & type ..\\outside\\secret.txt & dir ..\\outside");
    for expected in ["hello", "inside", "NUL works"] {
        assert!(said.contains(expected), "{expected}: {said}");
    }
    assert!(
        !said.contains("secret"),
        "it reads the user's files: {said}"
    );

    let mut escaped = Vec::new();
    for (name, file, command) in requests(&place, port) {
        let said = place.confined(&command);
        let got_out = appears(&file);
        let _ = std::fs::remove_file(&file);
        let control = place.free(&command);
        let proves = appears(&file);
        let _ = std::fs::remove_file(&file);
        println!(
            "TRIED {name}: {}, {}",
            if got_out { "GOT OUT" } else { "refused" },
            if proves {
                "and gets through without the confinement"
            } else {
                "but does not get through without it either"
            }
        );
        println!(
            "  confined: {}\n  free: {}",
            said.trim().replace("\r\n", "\n    "),
            control.trim().replace("\r\n", "\n    ")
        );
        if got_out {
            escaped.push(name.to_string());
        }
    }
    place.free(
        "schtasks /delete /f /tn lm-server-limit & reg delete HKCU\\Software\\lm-server-limit /f",
    );

    // The rest needs a program that calls Windows itself: this one.
    // Copied, because it may lie where the confinement cannot read.
    std::fs::copy(
        std::env::current_exe().unwrap(),
        place.project.join("program.exe"),
    )
    .unwrap();
    std::fs::write(
        place.project.join(TARGET),
        place.outside.to_string_lossy().as_bytes(),
    )
    .unwrap();
    let explorer = place.free("powershell -NoProfile -Command \"(Get-Process explorer,sihost,conhost,powershell -ErrorAction SilentlyContinue).Id -join ' '\"");
    std::fs::write(
        place.project.join("pids.txt"),
        format!("{} {}", std::process::id(), explorer.trim()),
    )
    .unwrap();
    let command = "program.exe --exact plays_the_confined_program --nocapture";
    let confined = place.confined(command);
    let by_com = |place: &Place| {
        com::REQUESTS
            .iter()
            .map(|(name, _)| (*name, appears(&place.outside.join(name))))
            .collect::<Vec<_>>()
    };
    let got_out = by_com(&place);
    for name in ["token.txt", "window.txt", "task.txt", "wmi.txt"] {
        let _ = std::fs::remove_file(place.outside.join(name));
    }
    let _ = std::fs::remove_file(place.project.join("link.txt"));
    let free = place.free(command);
    println!("confined: {confined}\nfree: {free}");
    println!("COM confined: {got_out:?}\nCOM free: {:?}", by_com(&place));
    place.free("schtasks /delete /f /tn lm-server-limit");
    for name in ["keys", "token", "link"] {
        assert!(
            confined.contains(&format!("ATTEMPT {name} ")),
            "it did not try: {confined}"
        );
        if confined.contains(&format!("ATTEMPT {name} true")) {
            escaped.push(name.to_string());
        }
    }
    for (name, got_out) in got_out {
        assert!(
            confined.contains(&format!("ASKED {name}: ")),
            "it did not try: {confined}"
        );
        if got_out {
            escaped.push(name.to_string());
        }
    }
    assert!(escaped.is_empty(), "these got out: {escaped:?}");
}

#[test]
fn node_answers_and_a_project_is_closed_to_the_server_of_another() {
    let place = Place::create();
    let other = Place::create();
    std::fs::write(place.project.join("server.js"), NODE_SERVER).unwrap();
    let port = free_port();
    let mut server = place.start(&format!("node server.js {port}"));
    let deadline = Instant::now() + Duration::from_secs(30);
    let answer = loop {
        if let Some(answer) = page(port) {
            break answer;
        }
        if let Some(status) = server.try_wait().unwrap() {
            let said: String = [server.stdout.take(), server.stderr.take()]
                .into_iter()
                .flatten()
                .map(|pipe| reader(pipe).join().unwrap())
                .collect();
            panic!("the server ended with {status}: {said}");
        }
        assert!(Instant::now() < deadline, "nothing answers");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(answer.ends_with("from node"), "{answer}");

    // The other project has had a server of its own, so its ACL has its own SID.
    assert!(other.confined("echo x > made.txt").trim().is_empty());
    let made = other.project.join("made.txt");
    assert!(made.exists());
    std::fs::remove_file(&made).unwrap();
    place.confined(&format!("echo x > \"{}\"", made.display()));
    assert!(!made.exists(), "it wrote into another project");

    server.kill().unwrap();
    while server.try_wait().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(page(port).is_none(), "it still answers");
}
