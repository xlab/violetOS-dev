//! The connection to the page: one TCP stream to `shell.violet`, which the
//! phone's network hands to the page by name. It carries every pane. What a
//! shell asks the page for goes over a connection of its own.

use crate::frame::{self, Decoder, Frame};
use crate::job::Job;
use crate::pane;
use crate::phone;
use crate::tty::Tty;
use std::collections::HashMap;
use std::io::{self, ErrorKind, Write};
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const PING_EVERY: Duration = Duration::from_secs(2);
/// A read that waits makes the phone's runtime turn every 2 ms for as long as
/// it waits, so this looks and sleeps instead: often while there is traffic.
const LOOK_AGAIN: Duration = Duration::from_millis(4);
const LOOK_AGAIN_IDLE: Duration = Duration::from_millis(30);
const IDLE_AFTER: Duration = Duration::from_secs(2);
/// How long the page may take to answer a request. Before it says that an app did not open, it waits 15 s for the phone.
const ANSWERING: Duration = Duration::from_secs(20);

pub fn dial() -> io::Result<TcpStream> {
    let host = if phone::is_phone() { "shell.violet" } else { "127.0.0.1" };
    TcpStream::connect((host, 7681)).map_err(|error| io::Error::new(error.kind(), format!("the page: {error}")))
}

/// One request on a connection of its own, and what the page says to it.
pub fn ask(mut stream: TcpStream, request: &str, job: &Job) -> io::Result<String> {
    let mut bytes = Vec::new();
    frame::put(&mut bytes, frame::HOSTREQ, 0, request.as_bytes());
    stream.write_all(&bytes)?;
    let (mut decoder, mut buffer, asked) = (Decoder::default(), [0; 1024], Instant::now());
    while asked.elapsed() < ANSWERING {
        match read_now(&stream, &mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let frames = decoder.push(&buffer[..count]).map_err(io::Error::other)?;
                if let Some(answer) = frames.into_iter().find(|frame| frame.kind == frame::HOSTREQ) {
                    return Ok(String::from_utf8_lossy(&answer.payload).into_owned());
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => job.sleep(LOOK_AGAIN)?,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("the page does not answer"))
}

/// Frames on their way out.
#[derive(Default)]
pub struct Outbox {
    queue: Mutex<Queue>,
    filled: Condvar,
}

#[derive(Default)]
struct Queue {
    bytes: Vec<u8>,
    closed: bool,
}

impl Outbox {
    pub fn send(&self, kind: u8, pane: u16, payload: &[u8]) {
        let mut queue = self.queue.lock().unwrap();
        if !queue.closed {
            frame::put(&mut queue.bytes, kind, pane, payload);
            self.filled.notify_one();
        }
    }

    /// Everything queued; waits for it. None once closed.
    fn take(&self) -> Option<Vec<u8>> {
        let mut queue = self.filled.wait_while(self.queue.lock().unwrap(), |queue| queue.bytes.is_empty() && !queue.closed).unwrap();
        if queue.closed { None } else { Some(std::mem::take(&mut queue.bytes)) }
    }

    fn close(&self) {
        self.queue.lock().unwrap().closed = true;
        self.filled.notify_one();
    }

    #[cfg(test)]
    pub fn take_now(&self) -> Vec<u8> {
        std::mem::take(&mut self.queue.lock().unwrap().bytes)
    }

    #[cfg(test)]
    pub fn queued(&self) -> usize {
        self.queue.lock().unwrap().bytes.len()
    }
}

pub type Panes = Arc<Mutex<HashMap<u16, Arc<Tty>>>>;

/// Serves panes until the connection ends.
pub fn serve(stream: TcpStream, banner: &str) -> Result<(), String> {
    let outbox = Arc::new(Outbox::default());
    let panes = Panes::default();
    outbox.send(frame::HELLO, 0, &frame::hello(std::process::id(), banner));
    let writer = thread::spawn({
        let (outbox, mut stream) = (outbox.clone(), stream.try_clone().map_err(|e| e.to_string())?);
        move || {
            while let Some(bytes) = outbox.take() {
                if stream.write_all(&bytes).is_err() {
                    break;
                }
            }
        }
    });
    let ended = receive(&stream, &outbox, &panes);
    for tty in panes.lock().unwrap().values() {
        tty.close();
    }
    outbox.close();
    let _ = stream.shutdown(std::net::Shutdown::Both);
    let _ = writer.join();
    ended
}

fn receive(stream: &TcpStream, outbox: &Arc<Outbox>, panes: &Panes) -> Result<(), String> {
    let mut decoder = Decoder::default();
    let mut buffer = [0; 16384];
    let mut greeted = false;
    let mut last_traffic = Instant::now();
    let mut last_ping = Instant::now();
    let mut pings = 0u64;
    loop {
        if last_ping.elapsed() >= PING_EVERY {
            last_ping = Instant::now();
            pings += 1;
            outbox.send(frame::PING, 0, &pings.to_le_bytes());
        }
        match read_now(stream, &mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => {
                last_traffic = Instant::now();
                for frame in decoder.push(&buffer[..count])? {
                    if frame.kind == frame::HELLO {
                        greeted = frame::is_hello(&frame.payload);
                    }
                    if !greeted {
                        return Err("the other end is not a VioletOS page".into());
                    }
                    take(frame, outbox, panes);
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(if last_traffic.elapsed() < IDLE_AFTER { LOOK_AGAIN } else { LOOK_AGAIN_IDLE });
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error.to_string()),
        }
    }
}

/// Reads what is there. The stream itself stays a blocking one, for the writer.
fn read_now(stream: &TcpStream, buffer: &mut [u8]) -> io::Result<usize> {
    let count = unsafe { libc::recv(stream.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), libc::MSG_DONTWAIT) };
    if count < 0 { Err(io::Error::last_os_error()) } else { Ok(count as usize) }
}

/// Runs on the reader's thread: nothing here may wait for a pane or for the network.
fn take(frame: Frame, outbox: &Arc<Outbox>, panes: &Panes) {
    let Frame { kind, pane, payload } = frame;
    if kind == frame::OPEN {
        return match frame::open(&payload) {
            Some(open) if pane != 0 => pane::start(pane, open, outbox, panes),
            _ => outbox.send(frame::OPENED, pane, &libc::EINVAL.to_le_bytes()),
        };
    }
    let Some(tty) = panes.lock().unwrap().get(&pane).cloned() else { return };
    match kind {
        frame::DATA => tty.typed(&payload),
        frame::RESIZE => {
            if let (Some(cols), Some(rows)) = (frame::u16_at(&payload, 0), frame::u16_at(&payload, 2)) {
                tty.resize(cols, rows);
            }
        }
        frame::SIGNAL => {
            if let Some(&signal) = payload.first() {
                tty.signal(signal as i32);
            }
        }
        frame::CREDIT => {
            if let Some(bytes) = frame::u32_at(&payload, 0) {
                tty.drawn(bytes as usize);
            }
        }
        frame::CLOSE => tty.close(),
        _ => {}
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::frame::*;
    use crate::tty::RESET_MODES;
    use std::io::Read;
    use std::net::TcpListener;

    /// The page's end of a served connection.
    pub struct Page {
        stream: TcpStream,
        decoder: Decoder,
        frames: Vec<Frame>,
        served: thread::JoinHandle<Result<(), String>>,
    }

    impl Page {
        fn silent() -> Page {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let phone = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let served = thread::spawn(move || serve(phone, "a phone"));
            Page { stream, decoder: Decoder::default(), frames: Vec::new(), served }
        }

        fn new() -> Page {
            let mut page = Page::silent();
            page.send(HELLO, 0, &hello(0, ""));
            assert!(is_hello(&page.next(HELLO, 0)));
            page
        }

        pub fn send(&mut self, kind: u8, pane: u16, payload: &[u8]) {
            let mut bytes = Vec::new();
            put(&mut bytes, kind, pane, payload);
            self.stream.write_all(&bytes).unwrap();
        }

        fn open(&mut self, pane: u16, command: &str) {
            self.open_with(pane, "dumb", command);
        }

        /// A pane that somebody types into, up to its first prompt. As `pipes` its programs find no terminal, as on an image
        /// without /dev/ptmx.
        pub fn typed_into(term: &str) -> Page {
            let mut page = Page::new();
            page.open_with(1, term, "");
            page.until(1, PROMPT);
            page
        }

        fn open_with(&mut self, pane: u16, term: &str, command: &str) {
            let mut payload = vec![80, 0, 24, 0, term.len() as u8, 0];
            payload.extend_from_slice(term.as_bytes());
            payload.extend_from_slice(&(command.len() as u16).to_le_bytes());
            payload.extend_from_slice(command.as_bytes());
            self.send(OPEN, pane, &payload);
        }

        fn more(&mut self) {
            let mut buffer = [0; 4096];
            let count = match self.stream.read(&mut buffer) {
                // Linux may end a read that has a time limit when a program of another test ends.
                Err(error) if error.kind() == ErrorKind::Interrupted => return,
                result => result.expect("nothing more came"),
            };
            assert!(count > 0, "the phone hung up");
            self.frames.extend(self.decoder.push(&buffer[..count]).unwrap());
        }

        pub fn next(&mut self, kind: u8, pane: u16) -> Vec<u8> {
            let started = Instant::now();
            loop {
                if let Some(at) = self.frames.iter().position(|frame| (frame.kind, frame.pane) == (kind, pane)) {
                    return self.frames.remove(at).payload;
                }
                assert!(started.elapsed() < Duration::from_secs(20), "it does not come");
                self.more();
            }
        }

        /// What the pane shows, up to and with `last`.
        pub fn until(&mut self, pane: u16, last: &str) -> String {
            let mut seen = String::new();
            while !seen.ends_with(last) {
                let started = Instant::now();
                while !self.frames.iter().any(|frame| (frame.kind, frame.pane) == (DATA, pane)) {
                    assert!(started.elapsed() < Duration::from_secs(20), "no {last:?} after {seen:?}");
                    self.more();
                }
                let shown = self.next(DATA, pane);
                self.send(CREDIT, pane, &(shown.len() as u32).to_le_bytes());
                seen += &String::from_utf8(shown).unwrap();
            }
            seen
        }

        /// What a line shows, typed at the prompt of the only pane.
        pub fn run(&mut self, line: &str) -> String {
            self.send(DATA, 1, format!("{line}\r").as_bytes());
            self.shows()
        }

        /// The same for a line that runs already.
        pub fn shows(&mut self) -> String {
            let mut shown = self.until(1, PROMPT);
            // The editor may have drawn that line again.
            while !shown.contains("\x1b]133;D;") {
                shown += &self.until(1, PROMPT);
            }
            let shown = shown.split_once("\x1b]133;D;").unwrap().0;
            shown.split_once("\x1b]133;C;").map_or(shown, |(_, line)| line.split_once('\x07').unwrap().1).to_string()
        }

        /// Everything the pane shows until it ends, and its status.
        fn rest(&mut self, pane: u16) -> (String, i32) {
            let status = i32::from_le_bytes(self.next(EXIT, pane).try_into().unwrap());
            let shown = self.frames.extract_if(.., |frame| (frame.kind, frame.pane) == (DATA, pane));
            (shown.map(|frame| String::from_utf8(frame.payload).unwrap()).collect(), status)
        }
    }

    pub const PROMPT: &str = "$ \x1b]133;B\x07";

    #[test]
    fn a_session() {
        let mut page = Page::new();
        page.open(7, "");
        assert_eq!(page.next(OPENED, 7), [0; 4]);
        page.until(7, PROMPT);
        page.send(DATA, 7, b"printf 'a\\nb'\r");
        let shown = page.until(7, PROMPT);
        let (_, output) = shown.split_once("\x1b[?2004l").unwrap();
        assert!(output.starts_with("\x1b]133;C;cmdline_url=printf%20%27a%5Cnb%27\x07a\r\nb\r\n\x1b]133;D;0\x07\x1b[?2004h\x1b]133;A\x07"), "{output:?}");
        page.send(DATA, 7, b"if true\r");
        page.until(7, "> ");
        page.send(DATA, 7, b"then false; fi\r");
        assert!(page.until(7, PROMPT).contains("\x1b]133;D;1\x07"));
        page.send(DATA, 7, b"exit 3\r");
        assert_eq!(page.rest(7).1, 3);
    }

    #[test]
    fn exec_is_for_the_lines_that_follow() {
        let mut page = Page::typed_into("dumb");
        let file = std::env::temp_dir().join(format!("vsh-test-{}-kept", std::process::id()));
        for (line, shows) in [(format!("exec 3>&1 > {}", file.display()), ""), ("echo a; echo b >&3".into(), "b\r\n"), ("exec > /dev/tty; echo c".into(), "c\r\n")] {
            page.send(DATA, 1, format!("{line}\r").as_bytes());
            let shown = page.until(1, PROMPT);
            assert!(shown.contains(&format!("\x07{shows}\x1b]133;D;0")), "{shown:?}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a\n");
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn one_command_line_shows_only_its_output() {
        let mut page = Page::new();
        page.open(1, "echo one; cat; exit 5");
        page.send(DATA, 1, b"typed\r");
        assert_eq!(page.rest(1), ("one\r\n".into(), 5));
        page.open(1, "false");
        assert_eq!(page.rest(1), ("".into(), 1), "the number is free after EXIT");
    }

    #[test]
    fn panes_do_not_wait_for_each_other() {
        let mut page = Page::new();
        page.open(1, "yes");
        page.open(2, "sleep 60");
        page.open(3, "echo here");
        assert_eq!(page.rest(3), ("here\r\n".into(), 0));
        let mut shown = 0;
        while shown + MAX_PAYLOAD < WINDOW {
            shown += page.next(DATA, 1).len();
        }
        page.send(SIGNAL, 2, &[libc::SIGINT as u8]);
        assert_eq!(page.rest(2).1, 130);
        page.send(CREDIT, 1, &(shown as u32).to_le_bytes());
        page.next(DATA, 1);
        page.send(CLOSE, 1, &[]);
        page.next(EXIT, 1);
    }

    #[test]
    fn a_pane_that_ends_itself_ends_no_other() {
        let mut page = Page::new();
        for pane in [1, 2] {
            page.open(pane, "");
            page.until(pane, PROMPT);
        }
        for (line, shows) in [
            ("kill $$; kill -INT $$; kill 0; echo $?", "0"),
            ("sh 2> /dev/null; echo $?", "1"),
            ("sh -c 'kill $$'; echo $?", "143"),
            ("sh -c 'kill 0'; echo $?", "143"),
            ("sh -c $'set -u\\necho $a\\necho no' 2> /dev/null; echo $?", "127"),
        ] {
            page.send(DATA, 1, format!("{line}\r").as_bytes());
            let shown = page.until(1, PROMPT);
            assert!(shown.contains(&format!("\x07{shows}\r\n")), "{shown:?}");
        }
        page.send(DATA, 1, b"kill -9 $$\r");
        page.next(EXIT, 1);
        page.send(DATA, 2, b"echo here\r");
        assert!(page.until(2, PROMPT).contains("\x07here\r\n"));
        page.open(3, "kill $$; echo no");
        assert_eq!(page.rest(3), ("".into(), 143));
    }

    #[test]
    fn closing_a_pane_that_waits_for_a_pipe() {
        for term in ["dumb", "pipes"] {
            let mut page = Page::typed_into(term);
            page.send(DATA, 1, b"{ /bin/sleep 61 & echo $!; } | cat\r");
            page.until(1, "\x07");
            let shown = page.until(1, "\r\n");
            let pid: i32 = shown.trim().parse().unwrap();
            page.send(CLOSE, 1, &[]);
            page.next(EXIT, 1);
            let started = Instant::now();
            while unsafe { libc::kill(pid, 0) } == 0 {
                assert!(started.elapsed() < Duration::from_secs(5), "{term}: its background program is still there");
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn a_program_that_takes_no_notice_of_an_interrupt() {
        let mut page = Page::typed_into("pipes");
        page.send(DATA, 1, b"/bin/sh -c 'trap : INT; echo on; while :; do sleep 0.01; done'\r");
        page.until(1, "on\r\n");
        page.send(DATA, 1, b"ls\r\x03");
        assert_eq!(page.until(1, "it\r\n"), "ls\r\n^C\r\n/bin/sh still runs; ^C again ends it\r\n");
        page.send(DATA, 1, b"\x03");
        assert!(page.until(1, PROMPT).starts_with(&format!("^C{RESET_MODES}\r\n\x1b]133;D;137\x07")));
    }

    #[test]
    fn a_killed_program_leaves_the_terminal_in_order() {
        for term in ["dumb", "pipes"] {
            let mut page = Page::typed_into(term);
            let full_screen = |end: &str| format!("/bin/sh -c 'printf \"\\033[?1049h\\033[?25l\"; {end}'\r");
            page.send(DATA, 1, full_screen("kill -9 $$").as_bytes());
            let shown = page.until(1, PROMPT);
            let closed = format!("\x1b[?25l{RESET_MODES}/bin/sh: closed by the phone");
            assert!(shown.contains(&closed), "{term}: {shown:?}");
            page.send(DATA, 1, full_screen("exit 3").as_bytes());
            assert!(!page.until(1, PROMPT).contains(RESET_MODES), "{term}");
            // Another command may be in front of a job in the background.
            page.send(DATA, 1, b"/bin/sleep 60 & kill %1; wait; reset\r");
            let shown = page.until(1, PROMPT);
            assert_eq!(shown.matches(RESET_MODES).count(), 1, "{term}: {shown:?}");
        }
    }

    #[test]
    fn less_takes_every_key_that_comes() {
        let mut page = Page::typed_into("dumb");
        page.send(DATA, 1, b"seq 100 | less\r");
        page.until(1, "\x1b[7m23%\x1b[0m\x1b[K");
        for (keys, first, last) in [
            ("\x1b[B\x1b[B\x1bOB", "4", "26%"),
            ("jjk\x1b[Aj", "5", "27%"),
            ("Gjjk", "77", "99%"),
            ("g\x1b[6~j\x1bx\u{65e5}", "25", "47%"),
            ("/421\x7f\r", "\x1b[7m42\x1b[27m", "64%"),
        ] {
            page.send(DATA, 1, keys.as_bytes());
            let shown = page.until(1, "%\x1b[0m\x1b[K");
            assert!(shown.starts_with(&format!("\x1b[H{first}\x1b[K")) && shown.contains(last), "{keys:?}: {shown:?}");
        }
        page.send(DATA, 1, b"jqecho left\r");
        assert!(page.until(1, PROMPT).contains("\x1b]133;D;0\x07"));
        assert!(page.until(1, PROMPT).contains("\x07left\r\n"), "what follows the q is typed for the shell");
    }

    #[test]
    fn a_pane_that_cannot_open() {
        let mut page = Page::new();
        page.send(OPEN, 4, &[80, 0, 24, 0, 200, 0]);
        assert_eq!(page.next(OPENED, 4), libc::EINVAL.to_le_bytes());
        page.open(0, "");
        assert_eq!(page.next(OPENED, 0), libc::EINVAL.to_le_bytes());
    }

    #[test]
    fn a_stranger_gets_no_shell() {
        let mut page = Page::silent();
        page.open(1, "echo here");
        assert!(page.served.join().unwrap().is_err());
    }

    #[test]
    fn one_request() {
        // Longer than one read.
        let request = format!("open https://example.com/{}", "a".repeat(3000));
        for (answer, result) in [(Some("ok"), Ok("ok")), (Some("no"), Ok("no")), (None, Err("the page does not answer"))] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let phone = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let page = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let (mut decoder, mut buffer) = (Decoder::default(), [0; 1000]);
                loop {
                    let count = stream.read(&mut buffer).unwrap();
                    if let Some(frame) = decoder.push(&buffer[..count]).unwrap().pop() {
                        let mut bytes = Vec::new();
                        if let Some(answer) = answer {
                            put(&mut bytes, HOSTREQ, 0, answer.as_bytes());
                        }
                        stream.write_all(&bytes).unwrap();
                        return frame;
                    }
                }
            });
            assert_eq!(ask(phone, &request, &Job::new()).map_err(|error| error.to_string()), result.map(String::from).map_err(String::from));
            assert_eq!(page.join().unwrap(), Frame { kind: HOSTREQ, pane: 0, payload: request.clone().into_bytes() });
        }
    }

    #[test]
    fn the_page_hangs_up() {
        let mut page = Page::typed_into("dumb");
        page.send(DATA, 1, b"sleep 60\r");
        page.until(1, "\x07");
        page.stream.shutdown(std::net::Shutdown::Both).unwrap();
        assert_eq!(page.served.join().unwrap(), Ok(()));
    }
}
