//! What `time` says.

use crate::shell::Shell;
use crate::streams::Streams;
use std::time::{Duration, Instant};

/// When something began, and what the processor had done until then for this process and the programs that ended. The
/// system does not tell its threads apart, so other panes count too.
pub struct Clock {
    real: Instant,
    user: Duration,
    system: Duration,
}

impl Clock {
    pub fn now() -> Clock {
        let [own, programs] = [libc::RUSAGE_SELF, libc::RUSAGE_CHILDREN].map(|who| unsafe {
            let mut used: libc::rusage = std::mem::zeroed();
            libc::getrusage(who, &mut used);
            [used.ru_utime, used.ru_stime].map(|time| Duration::new(time.tv_sec as u64, time.tv_usec as u32 * 1000))
        });
        Clock { real: Instant::now(), user: own[0] + programs[0], system: own[1] + programs[1] }
    }
}

const USUAL: &str = "\nreal\t%3lR\nuser\t%3lU\nsys\t%3lS";
const POSIX: &str = "real %2R\nuser %2U\nsys %2S";

impl Shell {
    /// `posix`: `time -p`
    pub fn tell_time(&self, since: &Clock, posix: bool, io: &Streams) {
        let format = if posix { POSIX } else { self.get("TIMEFORMAT").unwrap_or(USUAL) };
        match since.text(format) {
            Ok(text) if text.is_empty() => {}
            Ok(text) | Err(text) => self.complain(io, &text),
        }
    }
}

impl Clock {
    /// `%[DIGITS][l]R`: seconds, with `l` minutes too. `U` and `S` likewise, and `%P` is how busy the processor was.
    fn text(&self, format: &str) -> Result<String, String> {
        let now = Clock::now();
        let [real, user, system] = [now.real - self.real, now.user.saturating_sub(self.user), now.system.saturating_sub(self.system)].map(|time| time.as_secs_f64());
        let (mut out, mut chars) = (String::new(), format.chars().peekable());
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            let digits = chars.next_if(char::is_ascii_digit).and_then(|digit| digit.to_digit(10)).map_or(3, |digits| digits.min(6) as usize);
            let long = chars.next_if_eq(&'l').is_some();
            let seconds = match chars.next() {
                Some('R') => real,
                Some('U') => user,
                Some('S') => system,
                Some('P') => {
                    out += &format!("{:.2}", if real > 0.0 { (user + system) / real * 100.0 } else { 0.0 });
                    continue;
                }
                Some('%') | None => {
                    out.push('%');
                    continue;
                }
                Some(other) => return Err(format!("TIMEFORMAT: no format %{other}")),
            };
            out += &if long { format!("{:.0}m{:.digits$}s", (seconds / 60.0).floor(), seconds % 60.0) } else { format!("{seconds:.digits$}") };
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        let before = Clock { real: Instant::now() - Duration::from_secs(61), user: Duration::ZERO, system: Duration::ZERO };
        assert_eq!(before.text("%0R %0lR%% %"), Ok("61 1m1s% %".into()));
        assert_eq!(before.text("%Z"), Err("TIMEFORMAT: no format %Z".into()));
        let text = Clock::now().text(USUAL).unwrap();
        assert_eq!(text.lines().map(|line| line.split('\t').next().unwrap()).collect::<Vec<_>>(), ["", "real", "user", "sys"]);
    }
}
