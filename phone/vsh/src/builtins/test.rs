//! `test` and `[`, and the tests that `[[ ]]` has in common with them.

use super::Call;
use crate::shell::Shell;
use crate::stack;
use crate::streams::{Input, Output, Streams};
use std::fs::File;
use std::io::{self, IsTerminal};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;

pub const BINARY_TESTS: [&str; 15] = ["=", "==", "!=", "=~", "<", ">", "-eq", "-ne", "-lt", "-le", "-gt", "-ge", "-nt", "-ot", "-ef"];

pub fn is_unary_test(operator: &str) -> bool {
    operator.strip_prefix('-').is_some_and(|letter| letter.len() == 1 && "aefdshLrwxbcpStvRznNoOGugk".contains(letter))
}

/// `-f NAME`
pub fn test_word(shell: &mut Shell, io: &Streams, operator: &str, word: &str) -> bool {
    let path = shell.path(word);
    let about = || path.metadata().ok().filter(|_| !word.is_empty());
    // `[ -x "$(command -v less)" ]`: what the shell runs by this path is there for a script.
    let is_program = || word.starts_with('/') && !path.exists() && super::is_program(word);
    let kind = |is: fn(&std::fs::FileType) -> bool| about().is_some_and(|file| is(&file.file_type()));
    match operator {
        "-n" => !word.is_empty(),
        "-z" => word.is_empty(),
        "-e" | "-a" | "-f" | "-r" | "-x" if is_program() => true,
        "-f" => about().is_some_and(|file| file.is_file()),
        "-d" => about().is_some_and(|file| file.is_dir()),
        "-s" => about().is_some_and(|file| file.len() > 0),
        "-N" => about().is_some_and(|file| file.mtime() > file.atime()),
        "-L" | "-h" => path.is_symlink() && !word.is_empty(),
        "-r" => about().is_some() && may(&path, libc::R_OK),
        "-w" => about().is_some() && may(&path, libc::W_OK),
        "-x" => about().is_some() && may(&path, libc::X_OK),
        "-b" => kind(FileTypeExt::is_block_device),
        "-c" => kind(FileTypeExt::is_char_device),
        "-p" => kind(FileTypeExt::is_fifo),
        "-S" => kind(FileTypeExt::is_socket),
        "-O" => about().is_some_and(|file| file.uid() == unsafe { libc::geteuid() }),
        "-G" => about().is_some_and(|file| file.gid() == unsafe { libc::getegid() }),
        "-u" => about().is_some_and(|file| file.mode() & 0o4000 != 0),
        "-g" => about().is_some_and(|file| file.mode() & 0o2000 != 0),
        "-k" => about().is_some_and(|file| file.mode() & 0o1000 != 0),
        "-o" => shell.options.has(word),
        "-t" => match word {
            "0" => matches!(&io.input, Input::Tty(_)) || matches!(&io.input, Input::File(file) if is_terminal(file)),
            "1" => shows(&io.out),
            "2" => shows(&io.err),
            _ => false,
        },
        "-v" => shell.is_set(word),
        "-R" => shell.reference(word).is_some(),
        _ => about().is_some(),
    }
}

fn may(path: &Path, how: i32) -> bool {
    std::ffi::CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| unsafe { libc::access(path.as_ptr(), how) } == 0)
}

fn shows(output: &Output) -> bool {
    output.terminal().is_some() || matches!(output, Output::File(file) if is_terminal(file))
}

fn is_terminal(file: &File) -> bool {
    file.is_terminal()
}

/// `A == B`. `number`: what a side of `-eq` and its like stands for.
pub fn test_words(shell: &mut Shell, left: &str, operator: &str, right: &str, number: fn(&str, &mut Shell) -> Result<i64, String>) -> Result<bool, String> {
    let time = |name: &str| shell.path(name).metadata().and_then(|file| file.modified()).ok();
    let place = |name: &str| shell.path(name).metadata().map(|file| (file.dev(), file.ino())).ok();
    Ok(match operator {
        "=" | "==" => left == right,
        "!=" => left != right,
        "<" => left < right,
        ">" => left > right,
        "-nt" => time(left) > time(right),
        "-ot" => time(left) < time(right),
        "-ef" => place(left).is_some() && place(left) == place(right),
        _ => {
            let order = number(left, shell)?.cmp(&number(right, shell)?);
            match operator {
                "-eq" => order.is_eq(),
                "-ne" => order.is_ne(),
                "-lt" => order.is_lt(),
                "-le" => order.is_le(),
                "-gt" => order.is_gt(),
                _ => order.is_ge(),
            }
        }
    })
}

/// 2 when it is no test: neither yes nor no.
pub fn test(call: &mut Call) -> io::Result<i32> {
    let mut args: Vec<&str> = call.args.iter().map(String::as_str).collect();
    let result = if call.name == "[" && args.pop() != Some("]") { Err("needs a ] at the end".into()) } else { evaluate(call, &args) };
    match result {
        Ok(yes) => Ok(!yes as i32),
        Err(what) => {
            call.complain(&what);
            Ok(2)
        }
    }
}

fn integer(text: &str, _: &mut Shell) -> Result<i64, String> {
    text.trim().parse().map_err(|_| format!("\"{text}\" is not a number"))
}

fn evaluate(call: &mut Call, args: &[&str]) -> Result<bool, String> {
    if !stack::has_room() {
        return Err("too many tests in one".into());
    }
    // Three words with an operator in the middle are never anything else.
    if let [left, operator, right] = args
        && BINARY_TESTS.contains(operator)
        && *operator != "=~"
    {
        return test_words(call.shell, left, operator, right, integer);
    }
    match args {
        [] => return Ok(false),
        [left, "-a", right] => return Ok(!left.is_empty() && !right.is_empty()),
        [left, "-o", right] => return Ok(!left.is_empty() || !right.is_empty()),
        [text] => return Ok(!text.is_empty()),
        [operator, word] if is_unary_test(operator) => return Ok(test_word(call.shell, call.io, operator, word)),
        ["!", rest @ ..] if rest.len() < 4 => return Ok(!evaluate(call, rest)?),
        _ => {}
    }
    for (operator, any) in [("-o", true), ("-a", false)] {
        let mut depth = 0;
        let at = args.iter().position(|arg| {
            depth += (*arg == "(") as i32 - (*arg == ")") as i32;
            *arg == operator && depth == 0
        });
        if let Some(at) = at.filter(|&at| at > 0 && at + 1 < args.len()) {
            let (left, right) = (evaluate(call, &args[..at])?, evaluate(call, &args[at + 1..])?);
            return Ok(if any { left || right } else { left && right });
        }
    }
    match args {
        ["!", rest @ ..] => Ok(!evaluate(call, rest)?),
        ["(", inner @ .., ")"] => evaluate(call, inner),
        [operator, _] if BINARY_TESTS.contains(operator) => Err(format!("nothing before {operator}; an empty value needs quotes")),
        [_, operator] if BINARY_TESTS.contains(operator) => Err(format!("nothing after {operator}; an empty value needs quotes")),
        _ => Err(format!("{} is no test", args.join(" "))),
    }
}
