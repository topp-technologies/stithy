//! Web attachments through a PTY running the multiplexer's own attach client,
//! so the browser sees exactly what an SSH user's terminal would.

use std::io::{Read, Write};

use anyhow::Context;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::TerminalAttachment;

/// Runs `cmd` in a new PTY of the given size. Sets `TERM`/`COLORTERM` and a
/// working directory that exists for service users.
pub fn attach(mut cmd: CommandBuilder, cols: u16, rows: u16) -> anyhow::Result<Box<dyn TerminalAttachment>> {
    let pair = native_pty_system().openpty(size(cols, rows)).context("opening pty")?;
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    // portable-pty defaults to $HOME, which may not exist for service users.
    cmd.cwd("/");
    let child = pair.slave.spawn_command(cmd).context("spawning attach client")?;
    drop(pair.slave);
    Ok(Box::new(PtyAttachment {
        master: pair.master,
        child: Some(child),
    }))
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

struct PtyAttachment {
    master: Box<dyn MasterPty + Send>,
    child: Option<Box<dyn Child + Send + Sync>>,
}

impl TerminalAttachment for PtyAttachment {
    fn take_reader(&mut self) -> anyhow::Result<Box<dyn Read + Send>> {
        self.master.try_clone_reader()
    }

    fn take_writer(&mut self) -> anyhow::Result<Box<dyn Write + Send>> {
        self.master.take_writer()
    }

    fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        self.master.resize(size(cols, rows))
    }

    fn close(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Killing the attach client detaches; the terminal lives on.
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for PtyAttachment {
    fn drop(&mut self) {
        self.close();
    }
}
