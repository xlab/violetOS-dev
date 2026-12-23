//! Regular expressions, by the C library.

use super::usage;
use crate::bytes::{decode, encode};
use std::ffi::{CStr, CString};
use std::io;
use std::sync::Once;

pub struct Regex {
    compiled: libc::regex_t,
    /// How many `( )` there are; one in `[ ]` counts too.
    groups: usize,
}

impl Regex {
    pub fn new(pattern: &str, extended: bool, any_case: bool) -> io::Result<Regex> {
        static CHARACTERS: Once = Once::new();
        // Without this the library takes each byte for a character.
        CHARACTERS.call_once(|| unsafe {
            if libc::setlocale(libc::LC_CTYPE, c"C.UTF-8".as_ptr()).is_null() {
                libc::setlocale(libc::LC_CTYPE, c"UTF-8".as_ptr());
            }
        });
        let text = CString::new(pattern).map_err(|_| usage("the pattern has a zero byte"))?;
        let flags = if extended { libc::REG_EXTENDED } else { 0 } | if any_case { libc::REG_ICASE } else { 0 };
        unsafe {
            let mut compiled = std::mem::zeroed();
            let error = libc::regcomp(&mut compiled, text.as_ptr(), flags);
            if error != 0 {
                let mut why = [0; 128];
                libc::regerror(error, &compiled, why.as_mut_ptr(), why.len());
                return Err(usage(&format!("{pattern}: {}", CStr::from_ptr(why.as_ptr()).to_string_lossy())));
            }
            Ok(Regex { compiled, groups: pattern.matches('(').count() - pattern.matches("\\(").count() })
        }
    }

    /// (start, end) of the first match at or after `from`. Text is looked at up to its first zero byte.
    pub fn find(&self, text: &CStr, from: usize) -> Option<(usize, usize)> {
        let rest = text.to_bytes_with_nul().get(from..).filter(|rest| !rest.is_empty())?;
        let (start, end) = self.run(CStr::from_bytes_with_nul(rest).ok()?, 1, if from > 0 { libc::REG_NOTBOL } else { 0 }).first().copied()??;
        Some((from + start, from + end))
    }

    /// The first match, then what each `( )` in it matched. Nothing when there is no match.
    pub fn groups(&self, text: &CStr) -> Vec<Option<(usize, usize)>> {
        self.run(text, self.groups + 1, 0)
    }

    fn run(&self, text: &CStr, count: usize, flags: i32) -> Vec<Option<(usize, usize)>> {
        // The library gives up at a byte that is no character, but not at what stands in for one.
        let is_text = text.to_str().is_ok_and(|text| !text.as_bytes().contains(&0xf4));
        let readable = (!is_text).then(|| decode(text.to_bytes()));
        let given = readable.as_ref().map(|text| CString::new(text.as_str()).unwrap());
        let mut found = vec![libc::regmatch_t { rm_so: -1, rm_eo: -1 }; count];
        let status = unsafe { libc::regexec(&self.compiled, given.as_deref().unwrap_or(text).as_ptr(), count, found.as_mut_ptr(), flags) };
        let place = |at: usize| readable.as_ref().map_or(at, |text| encode(&text[..at]).len());
        let group = |group: libc::regmatch_t| (group.rm_so >= 0).then(|| (place(group.rm_so as usize), place(group.rm_eo as usize)));
        if status == 0 { found.into_iter().map(group).collect() } else { Vec::new() }
    }
}

impl Drop for Regex {
    fn drop(&mut self) {
        unsafe { libc::regfree(&mut self.compiled) };
    }
}

/// Text that matches itself.
pub fn literal(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if r"\.[]{}()*+?^$|".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
