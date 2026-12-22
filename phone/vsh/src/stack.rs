//! The threads that run commands. A command may hold or call others without end, and a thread that comes to the end of
//! its stack takes the whole app with it, so every command looks first at what is left.

use std::cell::Cell;
use std::io;
use std::thread::{Builder, JoinHandle, Scope, ScopedJoinHandle};

/// As much as a program's first thread has. The phone gives memory for it only as far as it is used. A call within a
/// call takes 3 to 8 KiB, in a debug build 12 to 25: what is seldom needed is not inlined where commands hold others.
const SIZE: usize = 8 << 20;
/// Kept for what looks no further: a built-in, starting a program, copying and dropping commands (parse.rs).
const SPARE: usize = 2 << 20;

thread_local! {
    /// Where no command may begin any more. Threads that were not started here do not know, and run none.
    static END: Cell<usize> = const { Cell::new(0) };
}

fn here() -> usize {
    let place = 0u8;
    std::hint::black_box(&raw const place) as usize
}

/// Whether a command within all those that this thread runs has room.
pub fn has_room() -> bool {
    here() > END.get()
}

fn begin<T>(run: impl FnOnce() -> T) -> impl FnOnce() -> T {
    || {
        END.set(here() - (SIZE - SPARE));
        run()
    }
}

pub fn spawn<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> io::Result<JoinHandle<T>> {
    Builder::new().stack_size(SIZE).spawn(begin(run))
}

pub fn spawn_scoped<'a, T: Send + 'a>(scope: &'a Scope<'a, '_>, run: impl FnOnce() -> T + Send + 'a) -> io::Result<ScopedJoinHandle<'a, T>> {
    Builder::new().stack_size(SIZE).spawn_scoped(scope, begin(run))
}
