//! Local Linux shell sessions for the desktop terminal.
use nsh_core::prelude::*;

#[cfg(target_os = "linux")]
mod fonts;
#[cfg(target_os = "linux")]
mod linux;

#[native_module("sakti-local-terminal")]
fn native(registry: &mut Registry) {
    registry.class::<LocalTerminal>();
    registry.module::<TerminalFonts>();
}

/// Finds a local terminal font with common prompt glyphs.
#[module]
pub struct TerminalFonts;

#[module]
impl TerminalFonts {
    /// Resolve the automatic terminal font without blocking the Client.
    pub async fn detect() -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            let (send, receive) = futures_channel::oneshot::channel();
            std::thread::spawn(move || {
                let _ = send.send(fonts::detect());
            });
            receive.await.ok().flatten()
        }
        #[cfg(not(target_os = "linux"))]
        None
    }
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TerminalOutput {
    pub bytes: Vec<u8>,
    pub exited: bool,
}

/// Owns a single shell and its PTY until the Client disposes the session.
#[class]
pub struct LocalTerminal {
    #[cfg(target_os = "linux")]
    session: linux::Session,
}

#[class]
impl LocalTerminal {
    /// Start the user's shell in a selected working directory, or in their home.
    pub fn new(cols: u16, rows: u16, cwd: Option<String>) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        {
            linux::Session::open(cols, rows, cwd.as_deref().map(std::path::Path::new))
                .map(|session| Self { session })
                .map_err(|error| error.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (cols, rows, cwd);
            Err("The local terminal is available on Linux.".into())
        }
    }

    /// Queue keyboard input for the shell.
    pub fn input(&mut self, text: String) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            self.session.input(text)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = text;
            Ok(())
        }
    }

    /// Update the shell's terminal size.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            self.session.resize(cols, rows)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (cols, rows);
            Ok(())
        }
    }

    /// Flush queued input and read one bounded chunk of available output.
    pub fn poll(&mut self) -> Result<TerminalOutput, String> {
        #[cfg(target_os = "linux")]
        {
            self.session.poll().map_err(|error| error.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(TerminalOutput {
                bytes: Vec::new(),
                exited: true,
            })
        }
    }
}
