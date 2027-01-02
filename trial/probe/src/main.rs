//! probe <limits, hex> <limits of the desktop, hex> <program> <arguments>…
//! Puts itself into a job with these limits and then runs the program in it.
#[cfg(windows)]
fn main() {
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let args: Vec<String> = std::env::args().collect();
    let number = |text: &str| u32::from_str_radix(text, 16).unwrap();
    let (limits, desktop) = (number(&args[1]), number(&args[2]));
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut given: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        given.BasicLimitInformation.LimitFlags = limits;
        given.BasicLimitInformation.ActiveProcessLimit = 512;
        given.JobMemoryLimit = 12 << 30;
        let size = std::mem::size_of_val(&given) as u32;
        assert!(SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const given).cast(), size) != 0);
        if desktop != 0 {
            let given = JOBOBJECT_BASIC_UI_RESTRICTIONS { UIRestrictionsClass: desktop };
            assert!(SetInformationJobObject(job, JobObjectBasicUIRestrictions, (&raw const given).cast(), 4) != 0);
        }
        assert!(AssignProcessToJobObject(job, GetCurrentProcess()) != 0, "{}", std::io::Error::last_os_error());
    }
    let status = std::process::Command::new(&args[3])
        .args(&args[4..])
        .stdin(std::process::Stdio::null())
        .status()
        .unwrap();
    std::process::exit(status.code().unwrap_or(-1));
}
#[cfg(not(windows))]
fn main() {}
