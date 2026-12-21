//! Regular expressions, by the C library.

use super::usage;
use std::ffi::{CStr, CString};
use std::io;

pub struct Regex(libc::regex_t);

impl Regex {
    pub fn new(pattern: &str, extended: bool, any_case: bool) -> io::Result<Regex> {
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
            Ok(Regex(compiled))
        }
    }

    /// (start, end) of the first match at or after `from`. Text is looked at up to its first zero byte.
    pub fn find(&self, text: &CStr, from: usize) -> Option<(usize, usize)> {
        let mut found = [libc::regmatch_t { rm_so: 0, rm_eo: 0 }];
        let flags = if from > 0 { libc::REG_NOTBOL } else { 0 };
        let rest = text.to_bytes_with_nul().get(from..).filter(|rest| !rest.is_empty())?;
        let status = unsafe { libc::regexec(&self.0, rest.as_ptr().cast(), 1, found.as_mut_ptr(), flags) };
        (status == 0).then(|| (from + found[0].rm_so as usize, from + found[0].rm_eo as usize))
    }
}

impl Drop for Regex {
    fn drop(&mut self) {
        unsafe { libc::regfree(&mut self.0) };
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
