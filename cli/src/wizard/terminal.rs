use super::Wizard;
use crossterm::{
    cursor::{Hide, Show},
    event::{self, Event},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use kextra_core::{Error, Result};
use ratatui_core::terminal::Terminal;
use ratatui_crossterm::CrosstermBackend;
use std::io::{self, stdout};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mode {
    Raw,
    Alternate,
    Hidden,
}
fn switch(mode: Mode, on: bool) -> io::Result<()> {
    match (mode, on) {
        (Mode::Raw, true) => terminal::enable_raw_mode(),
        (Mode::Raw, false) => terminal::disable_raw_mode(),
        (Mode::Alternate, true) => execute!(stdout(), EnterAlternateScreen),
        (Mode::Alternate, false) => execute!(stdout(), LeaveAlternateScreen),
        (Mode::Hidden, true) => execute!(stdout(), Hide),
        (Mode::Hidden, false) => execute!(stdout(), Show),
    }
}
struct Guard<F: FnMut(Mode, bool) -> io::Result<()>> {
    switch: F,
    modes: Vec<Mode>,
}
impl<F: FnMut(Mode, bool) -> io::Result<()>> Guard<F> {
    fn enter(switch: F) -> io::Result<Self> {
        let mut guard = Self {
            switch,
            modes: vec![],
        };
        for mode in [Mode::Raw, Mode::Alternate, Mode::Hidden] {
            guard.modes.push(mode);
            (guard.switch)(mode, true)?;
        }
        Ok(guard)
    }
    fn restore(&mut self) -> io::Result<()> {
        let mut result = Ok(());
        while let Some(mode) = self.modes.pop() {
            result = result.and((self.switch)(mode, false));
        }
        result
    }
}
impl<F: FnMut(Mode, bool) -> io::Result<()>> Drop for Guard<F> {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}
pub(super) fn run(w: &mut Wizard) -> Result<()> {
    scoped(switch, || {
        let mut term =
            Terminal::new(CrosstermBackend::new(stdout())).map_err(|_| Error::Terminal)?;
        let color = std::env::var_os("NO_COLOR").is_none();
        drive(
            w,
            |w| {
                term.draw(|frame| super::view::draw(frame, w, color))
                    .map(|f| f.area)
            },
            event::read,
        )
    })
}
pub(super) fn scoped(
    switch: impl FnMut(Mode, bool) -> io::Result<()>,
    work: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut guard = Guard::enter(switch).map_err(|_| Error::Terminal)?;
    let result = work();
    guard.restore().map_err(|_| Error::Terminal)?;
    result
}
pub(super) fn drive(
    w: &mut Wizard,
    mut draw: impl FnMut(&mut Wizard) -> io::Result<ratatui_core::layout::Rect>,
    mut read: impl FnMut() -> io::Result<Event>,
) -> Result<()> {
    loop {
        let size = draw(w).map_err(|_| Error::Terminal)?;
        let key = match read() {
            Ok(Event::Key(key)) => key,
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(_) => return Err(Error::Terminal),
        };
        if (size.width < 16 || size.height < 6)
            && key.code != event::KeyCode::Esc
            && !key.modifiers.contains(event::KeyModifiers::CONTROL)
        {
            continue;
        }
        match w.key(key, usize::from(size.height.saturating_sub(5).max(1))) {
            Ok(false) => return Ok(()),
            Err(e) if w.page.step == super::Step::Confirm => return Err(e),
            Err(e) => {
                w.message = match e {
                    Error::Usage => "Choose a listed number or valid value".into(),
                    Error::Storage if w.state.is_none() => {
                        "Supply --state for private transactions".into()
                    }
                    _ => e.to_string(),
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Mode::*;
    #[test]
    fn independent_cleanup_on_partial_setup_failure_and_unwind() {
        for stop in [Some(Raw), Some(Alternate), Some(Hidden), None] {
            let mut log = vec![];
            let result = scoped(
                |mode, on| {
                    log.push((mode, on));
                    if Some(mode) == stop || (!on && mode == Hidden) {
                        return Err(io::Error::other("injected"));
                    }
                    Ok(())
                },
                || Ok(()),
            );
            assert!(result.is_err());
            let n = log.len() / 2;
            assert_eq!(
                log[..n]
                    .iter()
                    .rev()
                    .map(|(m, _)| (*m, false))
                    .collect::<Vec<_>>(),
                log[n..]
            );
            assert_eq!(log.last(), Some(&(Raw, false)));
        }
        let mut restores = vec![];
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = scoped(
                |m, on| {
                    if !on {
                        restores.push(m);
                    }
                    Ok(())
                },
                || panic!("injected"),
            );
        }));
        assert!(panic.is_err());
        assert_eq!(restores, [Hidden, Alternate, Raw]);
    }
}
