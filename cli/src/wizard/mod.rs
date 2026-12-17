mod model;
mod review;
mod terminal;
mod view;

use crossterm::event::{KeyCode as Key, KeyEvent, KeyEventKind, KeyModifiers as Mod};
use kextra_core::{
    Error, Result, Store,
    config::{self, Config},
    transaction as tx,
};
use model::{Draft, Next, Page, Step};
use serde_json::{Value, json};
use std::{
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

#[cfg(test)]
trait TestTransactions {
    fn preview(
        &self,
        store: &Store,
        request: &mut kextra_core::preview::Request,
    ) -> Result<Vec<kextra_core::preview::Preview>>;
    fn review(&self, action: tx::Action, expires: u64) -> Result<tx::Review>;
    fn apply(&self, receipt: &tx::Receipt) -> Result<tx::Report>;
    fn verify(&self, run: &str) -> Result<tx::Report>;
}

struct Wizard<'a> {
    #[cfg(test)]
    transactions: Option<&'a dyn TestTransactions>,
    data: &'a Path,
    state: Option<&'a Path>,
    path: Option<PathBuf>,
    store: Store,
    config: Config,
    history: Vec<(Draft, Page)>,
    draft: Draft,
    page: Page,
    lines: Vec<String>,
    plan: Option<tx::Plan>,
    copy: Option<tx::ReviewCopy>,
    receipt: Option<tx::Receipt>,
    help: bool,
    manual_scroll: bool,
    scroll: usize,
    message: String,
    report: Option<tx::Report>,
}

impl<'a> Wizard<'a> {
    fn new(data: &'a Path, path: Option<PathBuf>, state: Option<&'a Path>) -> Result<Self> {
        let config: Config = path
            .as_deref()
            .map(config::read)
            .transpose()?
            .unwrap_or_default();
        config.validate()?;
        Ok(Self {
            #[cfg(test)]
            transactions: None,
            data,
            state,
            path,
            store: Store::open(data)?,
            config,
            history: vec![],
            draft: Draft::default(),
            page: Page::menu(),
            lines: vec![],
            plan: None,
            copy: None,
            receipt: None,
            help: false,
            manual_scroll: false,
            scroll: 0,
            message: String::new(),
            report: None,
        })
    }
    fn state(&self) -> Result<&Path> {
        self.state.ok_or(Error::Storage)
    }
    fn clear_review(&mut self) {
        self.copy = None;
        self.plan = None;
        self.receipt = None;
        self.lines.clear();
        self.manual_scroll = false;
        self.scroll = 0;
    }
    fn back(&mut self) -> bool {
        self.clear_review();
        if let Some((draft, page)) = self.history.pop() {
            self.draft = draft;
            self.page = page;
            true
        } else {
            false
        }
    }
    fn report(&mut self, r: tx::Report) {
        self.clear_review();
        self.history.clear();
        self.page = Page::new(
            Step::Report,
            if r.failed() {
                "Incomplete / verify before recovery"
            } else {
                "Verification"
            },
        );
        self.lines = serde_json::to_string_pretty(&r)
            .expect("report")
            .lines()
            .map(String::from)
            .collect();
        self.report = Some(r);
    }
    fn preview(&mut self, action: tx::Action) -> Result<()> {
        let screen = review::prepare(self, action)?;
        self.page = Page::new(Step::Preview, "Preview");
        self.lines = screen.lines;
        self.plan = screen.plan;
        self.manual_scroll = false;
        self.scroll = 0;
        Ok(())
    }
    fn preview_reports(
        &self,
        request: &mut kextra_core::preview::Request,
    ) -> Result<Vec<kextra_core::preview::Preview>> {
        #[cfg(test)]
        if let Some(engine) = self.transactions {
            return engine.preview(&self.store, request);
        }
        kextra_core::preview::preview(&self.store, request)
    }
    fn apply(&self, receipt: &tx::Receipt) -> Result<tx::Report> {
        #[cfg(test)]
        if let Some(engine) = self.transactions {
            return engine.apply(receipt);
        }
        tx::apply(self.data, self.state()?, receipt)
    }
    fn verify(&self, id: &str) -> Result<tx::Report> {
        #[cfg(test)]
        if let Some(engine) = self.transactions {
            return engine.verify(id);
        }
        tx::verify(self.data, self.state()?, id)
    }
    fn submit(&mut self) -> Result<bool> {
        let input = &self.page.input;
        if input.trim().is_empty() && self.page.marked.is_empty() {
            return Ok(false);
        }
        match self.page.step {
            Step::Receipt => {
                let receipt: tx::Receipt =
                    config::read(Path::new(input)).map_err(|_| Error::Approval)?;
                if !receipt.matches(self.plan.as_ref().ok_or(Error::Approval)?) {
                    return Err(Error::Approval);
                }
                self.lines = vec![
                    format!(
                        "Plan {}",
                        self.plan.as_ref().ok_or(Error::Approval)?.digest()
                    ),
                    "The signature and current state will be checked at apply.".into(),
                ];
                self.scroll = 0;
                self.receipt = Some(receipt);
                self.copy = None;
                self.page = Page::new(Step::Closed, "Kangentic closed? Type CLOSED");
            }
            Step::Closed => {
                if input != "CLOSED" {
                    return Ok(false);
                }
                self.page = Page::new(Step::Confirm, "Type APPLY to write this plan");
            }
            Step::Confirm => {
                if input != "APPLY" {
                    return Ok(false);
                }
                let receipt = self.receipt.take().ok_or(Error::Approval)?;
                let r = self.apply(&receipt)?;
                self.report(r);
            }
            Step::Preview | Step::Report => return Ok(false),
            _ => {
                let mut draft = self.draft.clone();
                let next = draft.next(&self.page, &self.store, &self.config, self.path.clone())?;
                let previous = (self.draft.clone(), self.page.clone());
                match next {
                    Next::Page(p) => self.page = p,
                    Next::Verify(id) => {
                        self.report(self.verify(&id)?);
                        return Ok(true);
                    }
                    Next::Preview(a) => self.preview(a)?,
                }
                self.scroll = 0;
                self.manual_scroll = false;
                self.history.push(previous);
                self.draft = draft;
            }
        }
        Ok(true)
    }
    fn start_review(&mut self) -> Result<()> {
        let plan = self.plan.as_ref().ok_or(Error::Blocked)?;
        let copy = plan.review_copy(self.state()?)?;
        self.lines=vec![
            format!("Private review copy in --state / {}",copy.name()),
            format!("Digest {}",plan.digest()),
            "Have an independent approver review and sign this exact plan. Enter the signed receipt file path.".into()];
        self.copy = Some(copy);
        self.page = Page::new(Step::Receipt, "Independent approval");
        self.manual_scroll = false;
        self.scroll = 0;
        Ok(())
    }
    fn key(&mut self, key: KeyEvent, height: usize) -> Result<bool> {
        if key.kind == KeyEventKind::Release {
            return Ok(true);
        }
        let code = key.code;
        if code == Key::Esc
            || (key.modifiers.contains(Mod::CONTROL) && matches!(code, Key::Char('c' | 'd')))
        {
            return Ok(false);
        }
        if key
            .modifiers
            .intersects(Mod::CONTROL | Mod::ALT | Mod::SUPER)
        {
            return Ok(true);
        }
        self.message.clear();
        if code == Key::F(1)
            || (code == Key::Char('?')
                && !matches!(self.page.step, Step::Receipt | Step::Confirm | Step::Closed))
        {
            self.help = !self.help;
            self.manual_scroll = false;
            self.scroll = 0;
            return Ok(true);
        }
        let reading = self.help || !self.lines.is_empty();
        if matches!(code, Key::PageUp | Key::PageDown | Key::Home | Key::End) {
            self.manual_scroll = true;
        }
        match code {
            Key::PageUp => self.scroll = self.scroll.saturating_sub(height),
            Key::PageDown => self.scroll = self.scroll.saturating_add(height),
            Key::Home => self.scroll = 0,
            Key::End => self.scroll = usize::MAX,
            Key::Up if reading => self.scroll = self.scroll.saturating_sub(1),
            Key::Down if reading => self.scroll = self.scroll.saturating_add(1),
            _ if self.help => {
                self.help = false;
                self.manual_scroll = false;
                self.scroll = 0;
            }
            Key::Left | Key::BackTab => return Ok(self.back()),
            Key::Enter => return self.submit(),
            Key::Char('r') if self.page.step == Step::Preview => self.start_review()?,
            Key::Char('v' | 'u' | 'l') if self.page.step == Step::Report => {
                let id = self
                    .report
                    .as_ref()
                    .ok_or(Error::Recovery)?
                    .run_id()
                    .to_string();
                match code {
                    Key::Char('v') => self.report(self.verify(&id)?),
                    Key::Char('u') => self.preview(tx::Action::Rollback(id))?,
                    _ => self.preview(tx::Action::RemoveLayer(id))?,
                }
            }
            _ if matches!(self.page.step, Step::Preview | Step::Report) => {}
            Key::Up | Key::Down | Key::Tab if !self.page.choices.is_empty() => {
                let len = self.page.choices.len();
                self.page.focus =
                    (self.page.focus + if code == Key::Up { len - 1 } else { 1 }) % len;
                self.manual_scroll = false;
                self.scroll = 0;
            }
            Key::Char(' ') if !self.page.choices.is_empty() && self.page.input.is_empty() => {
                self.manual_scroll = false;
                self.page.toggle();
            }
            Key::Backspace => {
                self.page.input.pop();
            }
            // A pasted tab is whitespace, not focus navigation at a literal gate.
            Key::Tab
                if matches!(self.page.step, Step::Closed | Step::Confirm)
                    && self.page.input.len() < 4096 =>
            {
                self.page.input.push('\t');
            }
            Key::Char(c) if !c.is_control() && self.page.input.len() < 4096 => {
                self.page.marked.clear();
                self.page.input.push(c);
            }
            _ => {}
        }
        Ok(true)
    }
}

pub fn run(data: &Path, path: Option<PathBuf>, state: Option<&Path>) -> Result<Value> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(Error::Terminal);
    }
    let mut wizard = Wizard::new(data, path, state)?;
    let result = terminal::run(&mut wizard);
    finish(result, wizard.report.as_ref(), io::stdout(), io::stderr())
}

fn finish(
    result: Result<()>,
    report: Option<&tx::Report>,
    mut output: impl Write,
    mut diagnostic: impl Write,
) -> Result<Value> {
    let Some(report) = report else {
        return result.map(|()| Value::Null);
    };
    let body = serde_json::to_string_pretty(report).map_err(|_| Error::Invalid)?;
    if result.is_err()
        || writeln!(output, "{body}")
            .and_then(|()| output.flush())
            .is_err()
    {
        writeln!(
            diagnostic,
            "Verify run {} before retrying or undoing.\n{body}",
            report.run_id()
        )
        .and_then(|()| diagnostic.flush())
        .map_err(|_| Error::Terminal)?;
        result?;
        return Err(Error::Terminal);
    }
    Ok(json!({"failed":report.failed()}))
}
