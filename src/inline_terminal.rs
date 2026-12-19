use anyhow::Result;
use crossterm::{
    cursor,
    event::{DisableMouseCapture, EnableMouseCapture},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, TerminalOptions, Viewport, backend::CrosstermBackend};
use std::io::{self, IsTerminal, Write};

pub(crate) type InlineTerminal = Terminal<CrosstermBackend<io::Stdout>>;

pub(crate) fn available() -> bool {
    io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && std::env::var_os("TERM").is_some_and(|term| term != "dumb")
}

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableMouseCapture, cursor::Show);
        let _ = disable_raw_mode();
    }
}

/// Use an inline viewport and restore the terminal on every return path.
pub(crate) fn run(
    height: u16,
    callback: impl FnOnce(&mut InlineTerminal) -> Result<()>,
) -> Result<()> {
    enable_raw_mode()?;
    let _restore = Restore;
    execute!(io::stdout(), EnableMouseCapture, cursor::Hide)?;
    let mut terminal = Terminal::with_options(
        CrosstermBackend::new(io::stdout()),
        TerminalOptions {
            viewport: Viewport::Inline(height),
        },
    )?;
    let result = callback(&mut terminal);
    let bottom = terminal.get_frame().area().bottom();
    let screen_height = terminal.size()?.height;
    execute!(
        terminal.backend_mut(),
        cursor::MoveTo(0, bottom.min(screen_height.saturating_sub(1))),
        cursor::Show
    )?;
    if bottom >= screen_height {
        write!(terminal.backend_mut(), "\r\n")?;
    }
    terminal.backend_mut().flush()?;
    result
}
