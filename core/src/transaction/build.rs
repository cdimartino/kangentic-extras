use super::*;

pub(super) struct Batch {
    pub plan: Plan,
    pub originals: Vec<Option<Vec<u8>>>,
    pub outputs: Vec<Option<Vec<u8>>>,
}

fn source(path: &Path) -> Result<Value> {
    if path.extension().is_some_and(|e| e == "db") {
        return Ok(json!(crate::storage::fingerprint(path)?));
    }
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        _ => {
            let dir = Dir::open(path.parent().ok_or(Error::Storage)?)?;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or(Error::Storage)?;
            Ok(json!(dir.read(name)?.ok_or(Error::Stale)?.0))
        }
    }
}
impl Body {
    pub(super) fn validate_sources(&self) -> Result<()> {
        for (path, stamp) in &self.sources {
            if source(path)? != *stamp {
                return Err(Error::Stale);
            }
        }
        Ok(())
    }
    fn bind(&mut self, path: PathBuf) -> Result<()> {
        self.sources.insert(path.clone(), source(&path)?);
        Ok(())
    }
}
impl Edit {
    pub fn request(&self) -> Result<preview::Request> {
        let config: config::Config = self
            .config
            .as_deref()
            .map(config::read)
            .transpose()?
            .unwrap_or_default();
        config.validate()?;
        if self.map.is_some() && (self.config.is_some() || !matches!(self.scope, Scope::Group(_))) {
            return Err(Error::Usage);
        }
        let selection = match &self.scope {
            Scope::Boards(names) => {
                if names.is_empty() || names.iter().collect::<BTreeSet<_>>().len() != names.len() {
                    return Err(Error::Usage);
                }
                Selection::Boards(names.clone())
            }
            Scope::All => Selection::All,
            Scope::Group(name) | Scope::GroupBoards { group: name, .. } => {
                let external: Option<config::Groups> =
                    self.map.as_deref().map(config::read).transpose()?;
                let mut members = external
                    .as_ref()
                    .unwrap_or(&config.groups)
                    .get(name)
                    .ok_or(Error::Missing)?
                    .clone();
                if let Scope::GroupBoards { boards, .. } = &self.scope {
                    members.retain(|name, _| boards.contains(name));
                    if members.is_empty() || members.len() != boards.len() {
                        return Err(Error::Conflict);
                    }
                }
                Selection::Group(members)
            }
        };
        Ok(preview::Request {
            selection,
            operation: self.operation.clone(),
            config,
        })
    }
}
impl Engine<'_> {
    pub(super) fn build(&self, action: Action, expires: u64, nonce: String) -> Result<Batch> {
        let mut body = Body {
            version: 1,
            action: action.clone(),
            nonce,
            expires,
            data: self.data.into(),
            state: self.state.into(),
            state_id: self.state()?.id()?,
            adapter: self.adapter.name().into(),
            layer_version: 1,
            sources: BTreeMap::new(),
            targets: vec![],
        };
        if self
            .data
            .canonicalize()
            .map_err(|_| Error::Database)?
            .as_os_str()
            != self.data.as_os_str()
        {
            return Err(Error::Storage);
        }
        body.bind(self.data.join("index.db"))?;
        let store = Store::open(self.data)?;
        let mut originals = vec![];
        let mut outputs = vec![];
        let mut applied = None;
        let edit = match action {
            Action::Apply(edit) => edit,
            Action::RemoveLayer(id) => {
                let (_, r) = self.load(&id)?;
                r.plan.body.validate_sources()?;
                let Action::Apply(edit) = r.plan.body.action else {
                    return Err(Error::Recovery);
                };
                if !matches!(&edit.operation,Operation::Configure(o) if !o.layers.is_empty())
                    && !matches!(edit.operation, Operation::Prompts)
                {
                    return Err(Error::Recovery);
                }
                applied = Some((id, r.plan.body.targets));
                edit
            }
            Action::Rollback(id) => return self.inverse(body, &id),
        };
        for path in edit.config.iter().chain(&edit.map) {
            body.bind(path.clone())?;
        }
        let mut request = edit.request()?;
        let resolved = definitions::resolve(&edit.operation)?;
        for (file, stamp) in &resolved.files {
            body.sources.insert(file.clone(), json!(stamp));
        }
        let workflow = resolved.workflow();
        if workflow {
            body.layer_version = crate::workflow::PROMPT_REVISION;
        }
        if workflow && !self.adapter.workflow() {
            return Err(Error::Blocked);
        }
        let names: Vec<_> = match &request.selection {
            Selection::All => store.projects().iter().map(|p| &p.name).collect(),
            Selection::Boards(v) => v.iter().collect(),
            Selection::Group(g) => g.keys().collect(),
        };
        if let Operation::Configure(o) = &edit.operation
            && let Some(name) = &o.template
        {
            let t = crate::exact(store.projects().iter().filter(|p| &p.name == name))?;
            body.bind(self.data.join("projects").join(format!("{}.db", t.id)))?;
        }
        let mut locals = BTreeMap::new();
        for name in names.into_iter().collect::<BTreeSet<_>>() {
            let project = crate::exact(store.projects().iter().filter(|p| &p.name == name))?;
            body.bind(
                self.data
                    .join("projects")
                    .join(format!("{}.db", project.id)),
            )?;
            let folder = &project.local_folder;
            let dir = Dir::open(folder)?;
            dir.destination()?;
            if body
                .sources
                .contains_key(&folder.join(self.adapter.filename()))
                || dir.id()? == body.state_id
                || store.projects().iter().any(|p| {
                    p.id != project.id && p.local_folder.canonicalize().is_ok_and(|p| p == *folder)
                })
            {
                return Err(Error::Conflict);
            }
            let (before, bytes) = dir.read(self.adapter.filename())?.unzip();
            let local: Value = bytes
                .as_deref()
                .map(config::parse)
                .transpose()?
                .unwrap_or_else(|| json!({}));
            if resolved.prompts() && local.get("prompts").is_none() {
                body.bind(folder.join(".kangentic/config.json"))?;
            }
            let capabilities = if workflow {
                let inv = self.adapter.inventory(&project.id, &local)?;
                let fingerprint = evidence(&inv)?;
                request
                    .config
                    .boards
                    .entry(name.clone())
                    .or_default()
                    .inventory = Some(inv);
                Some(fingerprint)
            } else {
                None
            };
            originals.push(bytes);
            locals.insert(project.id.clone(), local);
            body.targets.push(Target {
                board: project.id.clone(),
                path: folder.join(self.adapter.filename()),
                parent: dir.id()?,
                group: before.as_ref().map(|s| s.gid),
                before,
                after: None,
                mode: 0o600,
                capabilities,
                preview: Value::Null,
            });
        }
        let reports = preview::compose_resolved(&store, &request, &resolved, workflow, |id, _| {
            locals.get(id).cloned().ok_or(Error::Invalid)
        })?;
        if let Some((id, targets)) = &applied {
            let status = self.verify(id)?;
            if status.failed() || !status.untouched.is_empty() || targets.len() != reports.len() {
                return Err(Error::Recovery);
            }
        }
        for (i, (board, mut report)) in reports.into_iter().enumerate() {
            let t = &mut body.targets[i];
            if t.board != report.board_id || !report.blockers.is_empty() {
                return Err(Error::Blocked);
            }
            let mut baseline = None;
            if let Some((id, targets)) = &applied {
                let prior = &targets[i];
                if prior.capabilities != t.capabilities
                    || prior.path != t.path
                    || prior.parent != t.parent
                {
                    return Err(Error::Stale);
                }
                let old: Preview =
                    serde_json::from_value(prior.preview.clone()).map_err(|_| Error::Recovery)?;
                report.changes = preview::remove_layer(&old, &report)?;
                if !report.changes.is_empty() {
                    let n = targets[..i].iter().filter(|t| t.changed()).count();
                    baseline = Some(if let Some(stamp) = &prior.before {
                        let data = self
                            .state()?
                            .run(id, false)?
                            .required(&format!("{n}.json"))?;
                        if hash(&data) != stamp.hash {
                            return Err(Error::Recovery);
                        }
                        config::parse(&data)?
                    } else {
                        json!({})
                    });
                }
                for c in &report.changes {
                    if c.field == "autoSpawn" && c.proposed == true {
                        report.risks.insert(format!("automatic start {}", c.target));
                    }
                }
                report.matched.clear();
                report.confirmation_required = !report.changes.is_empty();
            }
            let bytes = if report.changes.is_empty() {
                originals[i].clone()
            } else {
                if let Some(bytes) = &originals[i] {
                    patch::check_numbers(bytes)?;
                }
                Some(patch::render(
                    locals.remove(&t.board).ok_or(Error::Invalid)?,
                    &report.changes,
                    workflow,
                    baseline.as_ref(),
                )?)
            };
            t.mode = t.before.as_ref().map_or(0o600, |s| s.mode);
            t.after = bytes.as_deref().map(hash);
            t.preview = json!(report);
            patch::verify(&t.preview, bytes.as_deref())?;
            if applied.is_some() && !request.config.policy.is_empty() {
                let restored = bytes
                    .as_deref()
                    .map(config::parse)
                    .transpose()?
                    .unwrap_or_else(|| json!({}));
                preview::audit_removal(&board, &request.config.policy, &restored)?;
            }
            outputs.push(bytes);
        }
        body.validate_sources()?;
        Ok(Batch {
            plan: Plan::new(body)?,
            originals,
            outputs,
        })
    }
}
