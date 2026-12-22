//! Regular expressions, by the C library.

use super::usage;
use crate::bytes::encode;
use std::ffi::{CStr, CString};
use std::io;

pub struct Regex {
    compiled: libc::regex_t,
    /// How many `( )` there are; one in `[ ]` counts too.
    groups: usize,
}

impl Regex {
    pub fn new(pattern: &str, extended: bool, any_case: bool) -> io::Result<Regex> {
        let text = CString::new(encode(pattern)).map_err(|_| usage("the pattern has a zero byte"))?;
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
        let mut found = [libc::regmatch_t { rm_so: 0, rm_eo: 0 }];
        let flags = if from > 0 { libc::REG_NOTBOL } else { 0 };
        let rest = text.to_bytes_with_nul().get(from..).filter(|rest| !rest.is_empty())?;
        let status = unsafe { libc::regexec(&self.compiled, rest.as_ptr().cast(), 1, found.as_mut_ptr(), flags) };
        (status == 0).then(|| (from + found[0].rm_so as usize, from + found[0].rm_eo as usize))
    }

    /// The first match, then what each `( )` in it matched. Nothing when there is no match.
    pub fn groups(&self, text: &CStr) -> Vec<Option<(usize, usize)>> {
        let mut found = vec![libc::regmatch_t { rm_so: -1, rm_eo: -1 }; self.groups + 1];
        let status = unsafe { libc::regexec(&self.compiled, text.as_ptr(), found.len(), found.as_mut_ptr(), 0) };
        let place = |group: libc::regmatch_t| (group.rm_so >= 0).then_some((group.rm_so as usize, group.rm_eo as usize));
        if status == 0 { found.into_iter().map(place).collect() } else { Vec::new() }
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
