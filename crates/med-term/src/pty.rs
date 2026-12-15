//! The pty, as alacritty's loop reads it, with the end of it read as an
//! end of file on Linux too.
//!
//! On Linux, a read of the pty after the program has closed its side fails
//! with EIO, where macOS reads an end of file. alacritty's loop reads what
//! there is, and puts it on the screen when it gets the screen's lock; if
//! the lock is taken (a view is drawing), it reads on meanwhile. An error
//! then ends the read, and what it had read and not yet put on the screen
//! is lost: the last of what a program wrote before it exited. So here
//! that error is an end of file, as on macOS, which the loop handles.

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::tty::{ChildEvent, EventedPty, EventedReadWrite};
use polling::{Event, PollMode, Poller};
use std::io::{self, Read};
use std::sync::Arc;

/// A pty, for alacritty's loop to read and write.
pub(crate) struct Pty<P> {
    pty: P,
}

impl<P> Pty<P> {
    pub(crate) fn new(pty: P) -> Self {
        Self { pty }
    }
}

/// Whether `err` is a read of a pty whose program has closed its side.
#[cfg(unix)]
fn is_end(err: &io::Error) -> bool {
    err.raw_os_error() == Some(libc::EIO)
}

#[cfg(not(unix))]
fn is_end(_: &io::Error) -> bool {
    false
}

impl<P: EventedReadWrite> Read for Pty<P> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.pty.reader().read(buf) {
            Err(err) if is_end(&err) => Ok(0),
            result => result,
        }
    }
}

impl<P: EventedReadWrite> EventedReadWrite for Pty<P> {
    type Reader = Self;
    type Writer = P::Writer;

    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        interest: Event,
        mode: PollMode,
    ) -> io::Result<()> {
        // SAFETY: the same as the caller's: the pty is in `self`.
        unsafe { self.pty.register(poll, interest, mode) }
    }

    fn reregister(
        &mut self,
        poll: &Arc<Poller>,
        interest: Event,
        mode: PollMode,
    ) -> io::Result<()> {
        self.pty.reregister(poll, interest, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut P::Writer {
        self.pty.writer()
    }
}

impl<P: EventedPty> EventedPty for Pty<P> {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl<P: OnResize> OnResize for Pty<P> {
    fn on_resize(&mut self, window_size: WindowSize) {
        self.pty.on_resize(window_size);
    }
}
