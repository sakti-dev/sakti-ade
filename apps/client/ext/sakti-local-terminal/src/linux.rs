use std::{
    collections::VecDeque,
    env,
    error::Error,
    io::{self, Read, Write},
    os::fd::BorrowedFd,
    thread,
};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustix::{
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    io::Errno,
};

use super::TerminalOutput;

const BUFFER_LIMIT: usize = 64 * 1024;

pub(super) struct Session {
    master: Box<dyn MasterPty + Send>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    child: Option<Box<dyn Child + Send + Sync>>,
    pending: VecDeque<u8>,
    exited: bool,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.max(1),
        rows: rows.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl Session {
    pub(super) fn open(
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let pair = native_pty_system().openpty(size(cols, rows))?;
        let fd = pair
            .master
            .as_raw_fd()
            .ok_or_else(|| io::Error::other("Missing PTY descriptor"))?;
        // SAFETY: the master owns this descriptor and stays alive for both fcntl calls.
        let fd = unsafe { BorrowedFd::borrow_raw(fd) };
        fcntl_setfl(fd, fcntl_getfl(fd)? | OFlags::NONBLOCK)?;
        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let mut command = CommandBuilder::new_default_prog();
        // Launchers such as nix develop set SHELL to their own interpreter.
        // Let portable-pty select the account's configured login shell.
        command.env_remove("SHELL");
        command.env("TERM", "xterm-256color");
        if let Some(cwd) = cwd {
            if !cwd.is_absolute()
                || cwd.canonicalize()?.as_os_str() != cwd.as_os_str()
                || !cwd.is_dir()
            {
                return Err(
                    io::Error::other("The terminal working directory is unavailable.").into(),
                );
            }
            command.cwd(cwd);
        } else if let Some(home) = env::home_dir() {
            command.cwd(home);
        }
        let child = pair.slave.spawn_command(command)?;
        drop(pair.slave);
        Ok(Self {
            master: pair.master,
            reader,
            writer,
            child: Some(child),
            pending: VecDeque::new(),
            exited: false,
        })
    }

    pub(super) fn input(&mut self, text: String) -> Result<(), String> {
        if self.pending.len().saturating_add(text.len()) > BUFFER_LIMIT {
            return Err("Terminal input queue is full.".into());
        }
        self.pending.extend(text.into_bytes());
        Ok(())
    }

    pub(super) fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        self.master
            .resize(size(cols, rows))
            .map_err(|error| error.to_string())
    }

    pub(super) fn poll(&mut self) -> io::Result<TerminalOutput> {
        if self.exited {
            return Ok(TerminalOutput {
                bytes: Vec::new(),
                exited: true,
            });
        }
        if !self.pending.is_empty() {
            match self.writer.write(self.pending.make_contiguous()) {
                Ok(written) => {
                    self.pending.drain(..written);
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                Err(error) if error.raw_os_error() == Some(Errno::IO.raw_os_error()) => {
                    self.pending.clear()
                }
                Err(error) => return Err(error),
            }
        }
        let mut bytes = vec![0; 8192];
        match self.reader.read(&mut bytes) {
            Ok(read) => {
                bytes.truncate(read);
                self.exited = read == 0;
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                bytes.clear()
            }
            Err(error) if error.raw_os_error() == Some(Errno::IO.raw_os_error()) => {
                bytes.clear();
                self.exited = true;
            }
            Err(error) => return Err(error),
        }
        Ok(TerminalOutput {
            bytes,
            exited: self.exited,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Closing the master hangs up the PTY. Reap the shell off the UI thread.
            thread::spawn(move || {
                if matches!(child.try_wait(), Ok(None)) {
                    let _ = child.kill();
                }
                let _ = child.wait();
            });
        }
    }
}
