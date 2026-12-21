//! What only this phone has: the shell's folder, /dev/violet/sys, and the way
//! to stay running behind other apps. On a Mac, for development, nothing of it.

use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::IntoRawFd;
use std::os::unix::fs::OpenOptionsExt;

pub fn is_phone() -> bool {
    std::env::var_os("VIOLET").is_some()
}

/// The only folder under /data that the phone shows this app.
pub fn home() -> String {
    if is_phone() { "/data/vsh".into() } else { std::env::temp_dir().join("vsh").to_string_lossy().into_owned() }
}

/// One command to the phone's runtime, and its answer.
pub fn sys(line: &str) -> io::Result<String> {
    let mut device = OpenOptions::new().read(true).write(true).open("/dev/violet/sys")?;
    device.write_all(format!("{line}\n").as_bytes())?;
    let mut answer = Vec::new();
    device.read_to_end(&mut answer)?;
    Ok(String::from_utf8_lossy(&answer).into_owned())
}

/// An open audio output keeps the app running behind the others, and makes it
/// the last one the phone closes. It is never written to and never closed.
/// Should it fail, the PING frames keep the app running.
pub fn keep_alive() {
    match OpenOptions::new().write(true).custom_flags(libc::O_CLOEXEC).open("/dev/violet/audio") {
        Ok(device) => drop(device.into_raw_fd()),
        Err(error) => eprintln!("vsh: /dev/violet/audio: {error}"),
    }
}

/// The time zones of the cities in Settings, in the order of its `time.city`
/// (VioletOS runtime/open/tz.rs).
const ZONES: [&str; 20] = [
    "PST8PDT,M3.2.0,M11.1.0",
    "PST8PDT,M3.2.0,M11.1.0",
    "PST8PDT,M3.2.0,M11.1.0",
    "PST8PDT,M3.2.0,M11.1.0",
    "EST5EDT,M3.2.0,M11.1.0",
    "CST6CDT,M3.2.0,M11.1.0",
    "CST6CDT,M3.2.0,M11.1.0",
    "EST5EDT,M3.2.0,M11.1.0",
    "MST7MDT,M3.2.0,M11.1.0",
    "EST5EDT,M3.2.0,M11.1.0",
    "HST10",
    "AKST9AKDT,M3.2.0,M11.1.0",
    "CST6",
    "GMT0BST,M3.5.0/1,M10.5.0",
    "CET-1CEST,M3.5.0,M10.5.0/3",
    "CET-1CEST,M3.5.0,M10.5.0/3",
    "JST-9",
    "AEST-10AEDT,M10.1.0,M4.1.0/3",
    "IST-5:30",
    "EET-2EEST,M4.5.5/0,M10.5.4/24",
];

/// As the status bar shows the time: San Francisco until Settings names another city.
pub const FIRST_ZONE: &str = ZONES[0];

/// None: Settings names no city, or cannot be read before the phone was unlocked once.
pub fn time_zone() -> Option<&'static str> {
    let city = sys("get time.city").ok()?.trim().parse::<usize>().ok()?;
    ZONES.get(city).copied()
}

/// "Linux violet 6.1.0-violetos aarch64"
pub fn system() -> [String; 5] {
    let mut names: libc::utsname = unsafe { std::mem::zeroed() };
    unsafe { libc::uname(&mut names) };
    let text = |field: &[libc::c_char]| {
        let bytes: Vec<u8> = field.iter().map(|&c| c as u8).take_while(|&byte| byte != 0).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    [text(&names.sysname), text(&names.nodename), text(&names.release), text(&names.version), text(&names.machine)]
}
