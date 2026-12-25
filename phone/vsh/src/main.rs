//! The shell on the phone. It has no screen: it dials the page around the
//! emulator, and each terminal there is a pane of this one process. Started
//! with arguments, it is a shell for the program that started it instead.

mod builtins;
mod bytes;
mod complete;
mod editor;
mod expand;
mod frame;
mod glob;
mod history;
mod job;
mod link;
mod pane;
mod parse;
mod phone;
mod program;
mod pty;
mod shell;
mod signals;
mod stack;
mod standalone;
mod streams;
#[cfg(test)]
mod testing;
mod tty;
mod width;

use std::time::Duration;

/// The phone may not dial often: its Shield counts 30 connections a minute.
const RETRY: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(4), Duration::from_secs(8)];

fn main() {
    let arguments: Vec<String> = std::env::args_os().skip(1).map(bytes::from_os).collect();
    if !arguments.is_empty() {
        std::process::exit(stack::spawn(|| standalone::run(arguments)).map_or(1, |shell| shell.join().unwrap_or(1)));
    }
    if phone::is_phone() {
        phone::keep_alive();
    }
    let [name, node, release, _, machine] = phone::system();
    let banner = format!("{name} {node} {release} {machine}");
    let mut failures = 0;
    loop {
        match link::dial() {
            Ok(stream) => {
                failures = 0;
                if let Err(error) = link::serve(stream, &banner) {
                    eprintln!("vsh: {error}");
                }
            }
            Err(error) if failures == 0 => eprintln!("vsh: {error}"),
            Err(_) => {}
        }
        std::thread::sleep(RETRY[failures.min(RETRY.len() - 1)]);
        failures += 1;
    }
}
