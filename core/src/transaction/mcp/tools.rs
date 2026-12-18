use super::*;

pub(super) fn catalog(writes: bool) -> &'static [Value] {
    use std::sync::LazyLock;
    static READ: LazyLock<Vec<Value>> = LazyLock::new(|| build(false));
    static WRITE: LazyLock<Vec<Value>> = LazyLock::new(|| build(true));
    if writes { &WRITE } else { &READ }
}

fn build(writes: bool) -> Vec<Value> {
    let mut tools = vec![];
    let label =
        json!({"type":"string","minLength":1,"maxLength":128,"pattern":r"^[^/\\\u0000-\u001f]+$"});
    let id = json!({"type":"string","pattern":"^[0-9a-f]{64}$"});
    let mut add =
        |name: &str, description: &str, required: &[&str], mut properties: Value, write: bool| {
            properties["version"] = json!({"type":"integer","const":1});
            let mut keys = vec!["version"];
            keys.extend_from_slice(required);
            tools.push(json!({"name":name,"description":description,"inputSchema":{
            "type":"object","properties":properties,"required":keys,"additionalProperties":false},
            "outputSchema":public::schema(name),
            "annotations":{"readOnlyHint":!write,"openWorldHint":false}}));
        };
    add(
        "discover",
        "List supported delivery stages, events and approval scopes",
        &[],
        json!({}),
        false,
    );
    add(
        "schema",
        "Read the versioned delivery and tool schemas",
        &[],
        json!({}),
        false,
    );
    for (name, description) in [
        (
            "health",
            "Report one closed board with optional explicit comparisons",
        ),
        (
            "health_poll",
            "Compare with the previous poll in this session. A new scope resets the baseline",
        ),
    ] {
        add(
            name,
            description,
            &["board"],
            json!({"board":label,"compare":{"type":"array","items":label,"minItems":1,"maxItems":31,"uniqueItems":true}}),
            false,
        );
    }
    let edit = json!({"board":label,"template":label,"profile":label,
        "preset":{"enum":[ASTRA]},"layer":{"enum":[LAYER]}});
    for (name, description) in [
        ("preview", "Compose one board without writing"),
        (
            "drift",
            "Audit one board against the selected configuration",
        ),
    ] {
        add(name, description, &["board"], edit.clone(), false);
    }
    let mut plan = edit;
    let expires = json!({"type":"integer","minimum":1,"maximum":9007199254740991u64});
    plan["expires"] = expires.clone();
    add(
        "plan",
        "Plan configuration for private owner review",
        &["board", "expires"],
        plan,
        false,
    );
    for (name, description) in [
        ("plan_remove_layer", "Plan removal of one installed layer"),
        ("plan_rollback", "Plan restoration of one run"),
    ] {
        add(
            name,
            description,
            &["run", "expires"],
            json!({"run":id,"expires":expires}),
            false,
        )
    }
    add(
        "verify",
        "Check persisted and effective evidence for one run",
        &["run"],
        json!({"run":id}),
        false,
    );
    if writes {
        for (name, description) in [
            ("apply", "Apply a signed configuration"),
            (
                "remove_layer",
                "Remove a layer with separate signed approval",
            ),
            ("rollback", "Restore a run with separate signed approval"),
        ] {
            add(name, description, &["digest"], json!({"digest":id}), true)
        }
    }
    tools
}

// The closed, flat input vocabulary is shared with tools/list.
pub(super) fn valid(schema: &Value, args: &Value) -> bool {
    let Some(fields) = args.as_object() else {
        return false;
    };
    schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .all(|k| args.get(k.as_str().unwrap()).is_some())
        && fields.iter().all(|(key, v)| {
            let rule = &schema["properties"][key];
            if let Some(values) = rule["enum"].as_array() {
                return values.contains(v);
            }
            match rule["type"].as_str() {
                Some("integer") if rule.get("const").is_some() => v == &rule["const"],
                Some("integer") => v.as_u64().is_some_and(|n| n > 0 && n <= 9007199254740991),
                Some("string") if rule.get("maxLength").is_none() => {
                    v.as_str().is_some_and(|s| validate_id(s).is_ok())
                }
                Some("array") => v.as_array().is_some_and(|a| {
                    (1..=31).contains(&a.len())
                        && a.iter().all(label_valid)
                        && a.iter()
                            .filter_map(Value::as_str)
                            .collect::<BTreeSet<_>>()
                            .len()
                            == a.len()
                }),
                Some("string") => label_valid(v),
                _ => false,
            }
        })
}
fn label_valid(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        !s.trim().is_empty()
            && s.chars().count() <= 128
            && !s.contains(['/', '\\'])
            && !s.contains(char::is_control)
            && !matches!(s, "." | "..")
    })
}

fn canonical(path: &Path) -> Result<()> {
    if path.parent().is_none()
        || path.canonicalize().map_err(|_| Error::Storage)?.as_os_str() != path.as_os_str()
    {
        return Err(Error::Storage);
    }
    Ok(())
}
impl Server<'_> {
    fn scoped(&self, body: &Body) -> Result<()> {
        if body.targets.len() != 1
            || body
                .targets
                .iter()
                .any(|t| !t.path.starts_with(self.root) || t.path.starts_with(self.engine.state))
        {
            return Err(Error::Storage);
        }
        if let Action::Apply(e) = &body.action
            && (e.map.is_some()
                || e.config.as_deref() != self.config
                || !matches!(&e.scope,Scope::Boards(names) if names.len()==1)
                || !matches!(&e.operation, Operation::Configure(o) if o.directory.is_none() && crate::workflow::validate(o).is_ok()))
        {
            return Err(Error::Approval);
        }
        Ok(())
    }
    fn prior(&self, run: &str) -> Result<()> {
        let (_, receipt) = self.engine.load(run)?;
        self.scoped(&receipt.plan.body)
    }
    pub(super) fn call(
        &self,
        name: &str,
        a: &Value,
        monitor: &mut crate::health::Monitor,
    ) -> Result<Value> {
        let e = &self.engine;
        if matches!(name, "discover" | "schema") {
            let mut v = json!({"preset":ASTRA,"layer":LAYER,"prompt_revision":PROMPT_REVISION,
                "stages":STAGES,"events":SURFACES,"writes":self.writes,"workflow_apply":e.adapter.workflow(),
                "approvals":public::approvals()});
            if name == "schema" {
                v["preset_schema"] =
                    config::parse(include_bytes!("../../../presets/v1.schema.json"))?;
                v["tools"] = json!(catalog(self.writes));
            }
            return Ok(v);
        }
        canonical(e.data)?;
        canonical(self.root)?;
        e.state()?;
        if let Some(path) = self.config {
            canonical(path)?;
        }
        let store = Store::open(e.data)?;
        for p in store.projects() {
            let dir = &p.local_folder;
            if !dir.starts_with(self.root)
                || dir == self.root
                || dir.starts_with(e.state)
                || e.state.starts_with(dir)
            {
                return Err(Error::Storage);
            }
            canonical(dir)?;
        }
        if matches!(name, "health" | "health_poll") {
            let names = std::iter::once(&a["board"])
                .chain(a["compare"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .map(String::from)
                .collect::<Vec<_>>();
            let report = store.health(&names, e.adapter.now()?)?;
            let transition = if name == "health_poll" {
                monitor.poll(&report)
            } else {
                "single"
            };
            return Ok(json!({"health":report,"transition":transition}));
        }
        let run = a["run"].as_str().unwrap_or_default();
        let action = match name {
            "verify" => {
                self.prior(run)?;
                return Ok(public::report(e.verify(run)?));
            }
            "apply" | "remove_layer" | "rollback" if self.writes => {
                let r: Receipt = config::parse(
                    &e.state()?
                        .required("approved.json")
                        .map_err(|_| Error::Approval)?,
                )
                .map_err(|_| Error::Approval)?;
                if a["digest"] != r.plan.digest {
                    return Err(Error::Approval);
                }
                e.check(&r, true)?;
                self.scoped(&r.plan.body)?;
                if r.plan.unchanged() {
                    return Err(Error::Blocked);
                }
                match (&r.plan.body.action, name) {
                    (Action::Apply(_), "apply") => (),
                    (Action::RemoveLayer(id), "remove_layer")
                    | (Action::Rollback(id), "rollback") => self.prior(id)?,
                    _ => return Err(Error::Approval),
                }
                return Ok(public::report(e.apply(&r)?));
            }
            "plan_remove_layer" | "plan_rollback" => {
                self.prior(run)?;
                if name == "plan_rollback" {
                    Action::Rollback(run.into())
                } else {
                    Action::RemoveLayer(run.into())
                }
            }
            "preview" | "drift" | "plan" => {
                let string = |k: &str| a[k].as_str().map(str::to_owned);
                let boards = vec![string("board").ok_or(Error::Usage)?];
                let options = preview::Configure {
                    directory: None,
                    template: string("template"),
                    profile: string("profile"),
                    preset: string("preset"),
                    layers: string("layer").into_iter().collect(),
                };
                if options.preset.is_some() && options.profile.is_some() {
                    return Err(Error::Usage);
                }
                let operation = Operation::Configure(options);
                if name != "plan" {
                    let request = preview::Request {
                        selection: Selection::Boards(boards),
                        operation,
                        config: self
                            .config
                            .map(config::read)
                            .transpose()?
                            .unwrap_or_default(),
                    };
                    let reports = preview::preview(&store, &request)?;
                    return Ok(
                        json!({"prompt_revision":PROMPT_REVISION,"preview":reports.iter().map(public::preview).collect::<Vec<_>>()}),
                    );
                }
                Action::Apply(Edit {
                    scope: Scope::Boards(boards),
                    operation,
                    config: self.config.map(Path::to_owned),
                    map: None,
                })
            }
            _ => return Err(Error::Usage),
        };
        let plan = e.plan(action, a["expires"].as_u64().ok_or(Error::Usage)?)?;
        self.scoped(&plan.body)?;
        public::plan(&plan)
    }
}
