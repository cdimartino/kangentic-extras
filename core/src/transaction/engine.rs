use super::{build::Batch, *};

#[derive(Serialize, Deserialize)]
struct Record {
    stamp: Option<Stamp>,
}
#[derive(Serialize, Deserialize)]
struct Intent {
    id: Option<Id>,
}

impl Target {
    fn current(&self, adapter: &dyn Adapter) -> Result<Option<Stamp>> {
        if self.path.file_name() != Some(adapter.filename().as_ref()) {
            return Err(Error::Storage);
        }
        Ok(self.dir()?.read(adapter.filename())?.map(|p| p.0))
    }
    fn readback(&self, adapter: &dyn Adapter) -> Result<(Option<Stamp>, bool)> {
        let (stamp, bytes) = self.dir()?.read(adapter.filename())?.unzip();
        let valid = self.matches(&stamp) && patch::verify(&self.preview, bytes.as_deref()).is_ok();
        Ok((stamp, valid))
    }
    fn matches(&self, stamp: &Option<Stamp>) -> bool {
        stamp.as_ref().map(|s| &s.hash) == self.after.as_ref()
            && stamp
                .as_ref()
                .is_none_or(|s| s.mode == self.mode && self.group.is_none_or(|gid| gid == s.gid))
    }
}
enum State {
    Completed,
    Untouched,
    Uncertain,
}
impl Engine<'_> {
    fn reconcile(&self, run: &Dir, i: usize, t: &Target, current: &Option<Stamp>) -> Result<State> {
        let Some((_, bytes)) = run.read(&format!("{i}.intent"))? else {
            return Ok(if *current == t.before {
                State::Untouched
            } else {
                State::Uncertain
            });
        };
        let intent: Intent = config::parse(&bytes)?;
        let replaced = run.read(&format!("{i}.replaced"))?;
        let verified = run.read(&format!("{i}.verified"))?;
        if let Some((_, bytes)) = &replaced
            && config::parse::<Intent>(bytes)?.id != intent.id
        {
            return Ok(State::Uncertain);
        }
        if *current == t.before && verified.is_none() && replaced.is_none() {
            return Ok(State::Untouched);
        }
        if !t.matches(current) || current.as_ref().map(|s| s.id) != intent.id {
            return Ok(State::Uncertain);
        }
        if let Some((_, bytes)) = verified
            && config::parse::<Record>(&bytes)?.stamp != *current
        {
            return Ok(State::Uncertain);
        }
        Ok(State::Completed)
    }

    pub(super) fn inverse(&self, mut body: Body, id: &str) -> Result<Batch> {
        let (run, r) = self.load(id)?;
        let old = r.plan.body;
        old.validate_sources()?;
        body.sources = old.sources;
        let mut originals = vec![];
        let mut outputs = vec![];
        for (i, mut t) in old.targets.into_iter().filter(Target::changed).enumerate() {
            let (current, bytes) = t.dir()?.read(self.adapter.filename())?.unzip();
            match self.reconcile(&run, i, &t, &current)? {
                State::Untouched => continue,
                State::Uncertain => return Err(Error::Recovery),
                State::Completed => (),
            }
            t.group = t.before.as_ref().map(|s| s.gid);
            let original = if let Some(stamp) = &t.before {
                let data = run.required(&format!("{i}.json"))?;
                if stamp.hash != hash(&data) {
                    return Err(Error::Recovery);
                }
                t.mode = stamp.mode;
                Some(data)
            } else {
                None
            };
            if t.capabilities.is_some() {
                let local = bytes
                    .as_deref()
                    .map(config::parse)
                    .transpose()?
                    .unwrap_or_else(|| json!({}));
                let inv = self.adapter.inventory(&t.board, &local)?;
                if Some(evidence(&inv)?) != t.capabilities
                    || inv.board_id != t.board
                    || t.preview["prerequisites"].as_array().is_some_and(|a| {
                        a.iter()
                            .any(|v| !inv.capabilities.contains(v.as_str().unwrap_or_default()))
                    })
                {
                    return Err(Error::Blocked);
                }
            }
            t.before = current;
            t.after = original.as_deref().map(hash);
            t.preview = json!({"restore":id,"prerequisites":t.preview["prerequisites"]});
            body.targets.push(t);
            originals.push(bytes);
            outputs.push(original);
        }
        if outputs.is_empty() {
            return Err(Error::Recovery);
        }
        Ok(Batch {
            plan: Plan::new(body)?,
            originals,
            outputs,
        })
    }
    pub(super) fn verify(&self, id: &str) -> Result<Report> {
        let (run, r) = self.load(id)?;
        let mut report = Report {
            run: id.into(),
            ..Default::default()
        };
        if let Err(error) = r.plan.body.validate_sources() {
            report.error = Some(error);
        }
        let mut index = 0;
        for t in &r.plan.body.targets {
            let (current, valid) = t.readback(self.adapter)?;
            let state = if t.changed() {
                let state = self.reconcile(&run, index, t, &current)?;
                index += 1;
                state
            } else if current == t.before {
                State::Completed
            } else {
                State::Uncertain
            };
            match state {
                State::Completed => report.completed.push(t.board.clone()),
                State::Untouched => report.untouched.push(t.board.clone()),
                State::Uncertain => report.uncertain.push(t.board.clone()),
            }
            report.persisted.insert(
                t.board.clone(),
                if valid {
                    Evidence::Verified
                } else {
                    Evidence::Mismatched
                },
            );
            report
                .effective
                .insert(t.board.clone(), self.adapter.effective(t));
        }
        Ok(report)
    }
    fn preflight(&self, r: &Receipt, expected: &[Option<Stamp>]) -> Result<()> {
        self.check(r, true)?;
        r.plan.body.validate_sources()?;
        let store = Store::open(self.data)?;
        for (t, stamp) in r.plan.body.targets.iter().zip(expected) {
            use std::os::unix::fs::MetadataExt;
            let folder = t.path.parent().ok_or(Error::Storage)?;
            let current = folder.metadata().map_err(|_| Error::Storage)?;
            if store.projects().iter().any(|p| {
                p.id != t.board
                    && p.local_folder
                        .metadata()
                        .is_ok_and(|m| (m.dev(), m.ino()) == (current.dev(), current.ino()))
            }) {
                return Err(Error::Conflict);
            }
            if let Some(expected) = &t.capabilities {
                let bytes = t.dir()?.read(self.adapter.filename())?.map(|p| p.1);
                let local = bytes
                    .as_deref()
                    .map(config::parse)
                    .transpose()?
                    .unwrap_or_else(|| json!({}));
                if &evidence(&self.adapter.inventory(&t.board, &local)?)? != expected {
                    return Err(Error::Stale);
                }
            }
            if t.current(self.adapter)? != *stamp {
                return Err(Error::Stale);
            }
        }
        Ok(())
    }
    pub(super) fn apply(&self, r: &Receipt) -> Result<Report> {
        self.check(r, true)?;
        let b = &r.plan.body;
        let state = self.state()?;
        state.lock()?;
        if state.id()? != b.state_id {
            return Err(Error::Stale);
        }
        if state.run(&b.nonce, false).is_ok() {
            return Err(Error::Replay);
        }
        let batch = self.build(b.action.clone(), b.expires, b.nonce.clone())?;
        if batch.plan.digest != r.plan.digest {
            return Err(Error::Stale);
        }
        let mut expected: Vec<_> = b.targets.iter().map(|t| t.before.clone()).collect();
        self.preflight(r, &expected)?;
        if r.plan.unchanged() {
            return Ok(Report::default());
        }
        let receipt = encode(r)?;
        if receipt.len() as u64 > files::LIMIT {
            return Err(Error::Storage);
        }
        let run = state.run(&b.nonce, true)?;
        run.save("receipt.json", &receipt)?;
        let mut manifest = vec![];
        for (t, bytes) in b
            .targets
            .iter()
            .zip(&batch.originals)
            .filter(|(t, _)| t.changed())
        {
            let original = if let Some(bytes) = bytes {
                let name = format!("{}.json", manifest.len());
                run.save(&name, bytes)?;
                Some(name)
            } else {
                None
            };
            manifest.push(json!({"path":t.path,"original":original}));
        }
        run.save("manifest.json", &encode(&manifest)?)?;
        let mut report = Report {
            run: b.nonce.clone(),
            ..Default::default()
        };
        for (i, (idx, t)) in b
            .targets
            .iter()
            .enumerate()
            .filter(|(_, t)| t.changed())
            .enumerate()
        {
            let result = (|| {
                let dir = t.dir()?;
                dir.lock()?;
                if let Some(before) = &t.before
                    && hash(&run.required(&format!("{i}.json"))?) != before.hash
                {
                    return Err(Error::Recovery);
                }
                let mut staged = None;
                dir.replace(
                    self.adapter.filename(),
                    &format!(".kextra-{}-{i}", b.nonce),
                    batch.outputs[idx].as_deref(),
                    t,
                    |id, check_stage| {
                        staged = id;
                        run.save(&format!("{i}.intent"), &encode(&Intent { id })?)?;
                        #[cfg(test)]
                        self.adapter.checkpoint(i, "before")?;
                        self.preflight(r, &expected)?;
                        if state.run(&b.nonce, false)?.id()? != run.id()?
                            || run.required("receipt.json")? != receipt
                            || (t.before.is_some()
                                && Some(run.required(&format!("{i}.json"))?)
                                    != batch.originals[idx])
                        {
                            return Err(Error::Recovery);
                        }
                        check_stage()?;
                        if t.current(self.adapter)? != t.before || self.adapter.now()? >= b.expires
                        {
                            return Err(Error::Stale);
                        }
                        Ok(())
                    },
                )?;
                #[cfg(test)]
                self.adapter.checkpoint(i, "after")?;
                run.save(&format!("{i}.replaced"), &encode(&Intent { id: staged })?)?;
                let (stamp, valid) = t.readback(self.adapter)?;
                if !valid || stamp.as_ref().map(|s| s.id) != staged {
                    return Err(Error::Recovery);
                }
                run.save(
                    &format!("{i}.verified"),
                    &encode(&Record {
                        stamp: stamp.clone(),
                    })?,
                )?;
                expected[idx] = stamp;
                Ok(())
            })();
            if let Err(e) = result {
                report.error = Some(e);
                break;
            }
        }
        match self.verify(&b.nonce) {
            Ok(mut readback) => {
                readback.error = report.error.or(readback.error);
                Ok(readback)
            }
            Err(e) => {
                report.error = Some(e);
                report.uncertain = b.targets.iter().map(|t| t.board.clone()).collect();
                Ok(report)
            }
        }
    }
}
