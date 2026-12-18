use kextra_core::{
    Error, Result, Store,
    config::Config,
    preview::{Configure, Operation},
    transaction::{Action, Edit, Scope as Targets},
};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Menu,
    Source,
    Scope,
    Boards,
    Exclude,
    Mapping,
    Columns,
    Field,
    Value,
    Limit,
    Base,
    Layers,
    Run,
    Preview,
    Receipt,
    Closed,
    Confirm,
    Report,
}

#[derive(Clone, Default)]
pub struct Draft {
    task: usize,
    source: Option<String>,
    group: Option<String>,
    names: Vec<String>,
    columns: Vec<String>,
    field: &'static str,
    base: Configure,
    pub directory: Option<PathBuf>,
    choices: Vec<kextra_core::transaction::definitions::Choice>,
}
#[derive(Clone)]
pub struct Page {
    pub step: Step,
    pub title: &'static str,
    pub choices: Vec<String>,
    pub many: bool,
    pub focus: usize,
    pub marked: BTreeSet<usize>,
    pub input: String,
}
impl Page {
    pub fn new(step: Step, title: &'static str) -> Self {
        Self {
            step,
            title,
            choices: vec![],
            many: false,
            focus: 0,
            marked: BTreeSet::new(),
            input: String::new(),
        }
    }
    fn list(step: Step, title: &'static str, choices: Vec<String>, many: bool) -> Result<Self> {
        if choices.is_empty() {
            return Err(Error::Missing);
        }
        Ok(Self {
            choices,
            many,
            ..Self::new(step, title)
        })
    }
    fn single(step: Step, title: &'static str, labels: &[&str]) -> Self {
        Self {
            choices: labels.iter().map(|s| s.to_string()).collect(),
            ..Self::new(step, title)
        }
    }
    pub fn menu() -> Self {
        Self::single(
            Step::Menu,
            "Configure Board",
            &[
                "Copy template",
                "Edit work columns",
                "Sync Board Health prompts",
                "Base profile and Layers",
                "Verify run",
                "Undo run",
                "Remove layer from run",
            ],
        )
    }
    pub fn toggle(&mut self) {
        self.input.clear();
        if !self.marked.remove(&self.focus) {
            if !self.many {
                self.marked.clear();
            }
            self.marked.insert(self.focus);
        }
    }
    pub fn selection(&self) -> Result<Vec<usize>> {
        let input = self.input.trim();
        if self.choices.is_empty() {
            return Ok(vec![]);
        }
        if input.is_empty() {
            return Ok(self.marked.iter().copied().collect());
        }
        if self.many && input == "all" {
            return Ok((0..self.choices.len()).collect());
        }
        if self.step == Step::Exclude && input == "0" {
            return Ok(vec![]);
        }
        if !self.many && input.contains(',') {
            return Err(Error::Usage);
        }
        let picks = input
            .split(',')
            .map(|v| {
                let v = v.trim();
                if !v.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(Error::Usage);
                }
                v.parse::<usize>()
                    .ok()
                    .filter(|n| (1..=self.choices.len()).contains(n))
                    .map(|n| n - 1)
                    .ok_or(Error::Usage)
            })
            .collect::<Result<BTreeSet<_>>>()?;
        Ok(picks.into_iter().collect())
    }
}

pub enum Next {
    Page(Page),
    Preview(Action),
    Verify(String),
}

impl Draft {
    fn scope_page(&self, config: &Config) -> Result<Page> {
        let mut labels = vec!["Choose boards".into(), "All boards".into()];
        labels.extend(config.groups.keys().map(|g| format!("Group / {g}")));
        Page::list(Step::Scope, "Destinations", labels, false)
    }
    fn exclude(&self) -> Result<Page> {
        Page::list(
            Step::Exclude,
            "0 keeps all / Exclude boards",
            self.names.clone(),
            true,
        )
    }
    fn columns(&self, store: &Store) -> Result<Page> {
        let mut boards = store.list(&self.names)?.into_iter();
        let first = boards.next().ok_or(Error::Missing)?;
        let mut labels: Vec<_> = first.columns.into_iter().map(|c| c.name).collect();
        for board in boards {
            labels.retain(|name| board.columns.iter().any(|c| &c.name == name));
        }
        Page::list(Step::Columns, "Shared work columns", labels, true)
    }
    pub fn next(
        &mut self,
        p: &Page,
        store: &Store,
        config: &Config,
        path: Option<PathBuf>,
    ) -> Result<Next> {
        use Step::*;
        let picks = p.selection()?;
        let i = picks.first().copied().unwrap_or_default();
        let selected = || {
            picks
                .iter()
                .map(|&n| p.choices[n].clone())
                .collect::<Vec<_>>()
        };
        let boards = || {
            store
                .projects()
                .iter()
                .map(|p| p.name.clone())
                .collect::<Vec<_>>()
        };
        let operation = match p.step {
            Menu => {
                self.task = i;
                return Ok(Next::Page(match i {
                    0 => Page::list(Source, "Template board", boards(), false)?,
                    1..=3 => self.scope_page(config)?,
                    _ => Page::new(Run, "Recorded run ID"),
                }));
            }
            Run => {
                return Ok(match self.task {
                    4 => Next::Verify(p.input.clone()),
                    5 => Next::Preview(Action::Rollback(p.input.clone())),
                    _ => Next::Preview(Action::RemoveLayer(p.input.clone())),
                });
            }
            Source => {
                self.source = Some(p.choices[i].clone());
                return Ok(Next::Page(self.scope_page(config)?));
            }
            Scope => {
                self.group = i
                    .checked_sub(2)
                    .and_then(|n| config.groups.keys().nth(n).cloned());
                self.names = if let Some(group) = &self.group {
                    config.groups[group].keys().cloned().collect()
                } else {
                    boards()
                };
                self.names.retain(|n| Some(n) != self.source.as_ref());
                return Ok(Next::Page(if i == 0 {
                    Page::list(Boards, "Destination boards", self.names.clone(), true)?
                } else {
                    self.exclude()?
                }));
            }
            Boards => {
                self.names = selected();
                return Ok(Next::Page(self.exclude()?));
            }
            Exclude => {
                self.names = p
                    .choices
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| !picks.contains(n))
                    .map(|(_, s)| s.clone())
                    .collect();
                if self.names.is_empty() {
                    return Err(Error::Missing);
                }
                match self.task {
                    0 => Operation::Configure(Configure {
                        template: self.source.clone(),
                        ..Default::default()
                    }),
                    1 if self.group.is_some() => {
                        return Ok(Next::Page(Page::single(
                            Mapping,
                            "Group columns",
                            &["Use mapped column per board", "Choose shared work columns"],
                        )));
                    }
                    1 => return Ok(Next::Page(self.columns(store)?)),
                    2 => Operation::Prompts,
                    _ => {
                        if self.directory.is_none() {
                            self.directory = kextra_core::transaction::definitions::directory()?;
                        }
                        self.choices = kextra_core::transaction::definitions::choices(
                            self.directory.as_deref(),
                        )?;
                        let mut choices = vec!["Off (keep configured defaults)".into()];
                        choices.extend(self.choices.iter().filter(|c| c.base).map(choice_label));
                        choices.extend(config.profiles.keys().map(|n| format!("Profile / {n}")));
                        return Ok(Next::Page(Page::list(
                            Base,
                            "Base profile",
                            choices,
                            false,
                        )?));
                    }
                }
            }
            Mapping if i == 1 => return Ok(Next::Page(self.columns(store)?)),
            Mapping | Columns => {
                if p.step == Columns {
                    self.columns = selected();
                }
                return Ok(Next::Page(Page::single(
                    Field,
                    "Setting",
                    &[
                        "Start agents automatically",
                        "Hand off context",
                        "Maximum simultaneous agents",
                    ],
                )));
            }
            Field => {
                self.field = ["autoSpawn", "handoffContext", "maxAgents"][i];
                return Ok(Next::Page(if i == 2 {
                    Page::new(Limit, "Agent limit (1-999999 or unlimited)")
                } else {
                    Page::single(Value, "Value", &["On", "Off"])
                }));
            }
            Value | Limit => {
                let value = if p.step == Limit {
                    p.input.trim()
                } else if i == 0 {
                    "true"
                } else {
                    "false"
                };
                kextra_core::preview::settings(
                    self.columns.clone(),
                    &[format!("{}={value}", self.field)],
                )?
            }
            Base => {
                let bases: Vec<_> = self.choices.iter().filter(|c| c.base).collect();
                if i > 0 {
                    if let Some(c) = bases.get(i - 1) {
                        self.base.preset = Some(format!("{}@{}", c.id, c.version));
                    } else {
                        self.base.profile =
                            config.profiles.keys().nth(i - 1 - bases.len()).cloned();
                    }
                }
                let mut layers = vec!["Off (no new layer)".into()];
                layers.extend(self.choices.iter().filter(|c| !c.base).map(choice_label));
                return Ok(Next::Page(Page::list(Layers, "Layers", layers, true)?));
            }
            Layers => {
                if picks.contains(&0) && picks.len() > 1 && p.input.trim() != "all" {
                    return Err(Error::Usage);
                }
                let layers: Vec<_> = self.choices.iter().filter(|c| !c.base).collect();
                for n in picks.into_iter().filter(|n| *n != 0) {
                    self.base.layers.push(layers[n - 1].id.clone());
                }
                if self.base.preset.is_some() || !self.base.layers.is_empty() {
                    self.base.directory = self.directory.clone();
                }
                Operation::Configure(self.base.clone())
            }
            _ => return Err(Error::Usage),
        };
        let scope = if let Some(group) = &self.group {
            Targets::GroupBoards {
                group: group.clone(),
                boards: self.names.clone(),
            }
        } else {
            Targets::Boards(self.names.clone())
        };
        Ok(Next::Preview(Action::Apply(Edit {
            scope,
            operation,
            config: path,
            map: None,
        })))
    }
}

fn choice_label(choice: &kextra_core::transaction::definitions::Choice) -> String {
    let origin = if choice.local { "Local / " } else { "" };
    let dependencies = if choice.requires.is_empty() {
        String::new()
    } else {
        format!(" / requires {}", choice.requires.join(", "))
    };
    format!(
        "{origin}{} @{} [{}]{dependencies}",
        choice.description, choice.version, choice.id
    )
}
