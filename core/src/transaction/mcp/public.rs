//! Project only engine vocabulary and typed settings. Never serialize a private
//! plan, receipt, target path, prompt, identifier or profile into a tool result.
use super::*;

pub(super) fn preview(p: &Preview) -> Value {
    let stage = |id: &str| {
        p.stages
            .iter()
            .find(|(_, v)| v.as_str() == id)
            .map(|(k, _)| k.as_str())
    };
    let ids: BTreeSet<_> = p
        .changes
        .iter()
        .chain(&p.matched)
        .map(|c| c.target.as_str())
        .collect();
    let columns: BTreeMap<_, _> = ids.into_iter().zip(1..).collect();
    let change = |c: &preview::Change| {
        let proposed = match c.field.as_str() {
            "next" | "changes" => json!(c.proposed.as_str().and_then(stage)),
            "autoSpawn" | "handoffContext" | "maxAgents"
                if c.proposed.is_boolean() || c.proposed.is_u64() =>
            {
                c.proposed.clone()
            }
            "wait" | "mode" | "agent" | "model"
                if matches!(
                    c.proposed.as_str(),
                    Some("native" | "none" | "plannotator" | "plan" | "codex" | "gpt-6.3-astra")
                ) =>
            {
                c.proposed.clone()
            }
            _ => Value::Null,
        };
        let source = match c.source.as_str() {
            ASTRA => ASTRA,
            LAYER => LAYER,
            "exception" => "exception",
            "remove-layer" => "remove-layer",
            s if s.starts_with("profile/") => "profile",
            _ => "template",
        };
        let field = match c.field.as_str() {
            s if SURFACES.contains(&s) => s,
            s @ ("next" | "changes" | "autoSpawn" | "handoffContext" | "maxAgents" | "wait"
            | "mode" | "agent" | "model" | "ruleOrder") => s,
            _ => "other",
        };
        json!({"column":columns[c.target.as_str()],"stage":stage(&c.target),"field":field,"source":source,"proposed":proposed,
            "overrides_base":c.base_value.is_some(),"delete":c.delete})
    };
    // Policy diagnostics include private column IDs. Workflow blockers use
    // only fixed stage, surface and capability names from the engine.
    let blockers: Vec<_> = p
        .blockers
        .iter()
        .map(|b| {
            if b.starts_with("policy violation ") {
                "policy violation"
            } else {
                b.as_str()
            }
        })
        .collect();
    let risks: Vec<_> = p
        .risks
        .iter()
        .map(|r| {
            if r.starts_with("automatic start ") {
                "automatic start"
            } else {
                "policy drift"
            }
        })
        .collect();
    json!({"approvals":approvals(),"stages":STAGES.iter().filter(|s|p.stages.contains_key(**s)).collect::<Vec<_>>(),
        "changes":p.changes.iter().map(change).collect::<Vec<_>>(),
        "matched":p.matched.iter().map(change).collect::<Vec<_>>(),
        "blockers":blockers,"risks":risks,"prerequisites":p.prerequisites,
        "skipped":p.skipped.len(),"confirmation_required":p.confirmation_required})
}

pub(super) fn plan(plan: &Plan) -> Result<Value> {
    let mut reports = vec![];
    for target in &plan.body.targets {
        if !matches!(plan.body.action, Action::Rollback(_)) {
            let p = serde_json::from_value(target.preview.clone()).map_err(|_| Error::Invalid)?;
            reports.push(preview(&p));
        }
    }
    Ok(
        json!({"unchanged":plan.unchanged(),"expires":plan.body.expires,
        "targets":plan.body.targets.len(),"preview":reports,"prompt_revision":PROMPT_REVISION,
        "requires_independent_approval":true}),
    )
}

pub(super) fn report(r: Report) -> Value {
    json!({"run":r.run,"failed":r.failed(),"completed":r.completed.len(),"untouched":r.untouched.len(),
        "uncertain":r.uncertain.len(),"persisted":r.persisted.values().collect::<Vec<_>>(),
        "effective":r.effective.values().collect::<Vec<_>>()})
}

pub(super) fn approvals() -> Value {
    json!({"configuration":"signed_transaction","Planning":"proposal_revision","PR Review":"pr_head_and_base"})
}

// The output schema describes the redacted wire format only. Keep private
// transaction types out of schema generation as well as response rendering.
fn object(properties: Value) -> Value {
    let required: Vec<_> = properties.as_object().unwrap().keys().collect();
    json!({"type":"object","required":required,"properties":properties,"additionalProperties":false})
}

pub(super) fn schema(name: &str) -> Value {
    let strings = json!({"type":"array","items":{"type":"string"}});
    let count = json!({"type":"integer","minimum":0});
    let flag = json!({"type":"boolean"});
    let mut fields = match name {
        "health" | "health_poll" => {
            json!({"health":{"type":"object","required":["summary","coverage","partial","findings","critical_path","decisions"]},"transition":{"enum":["single","baseline","changed","changed_incomplete","unchanged"]}})
        }
        "discover" | "schema" => json!({
            "preset":{"const":ASTRA},"layer":{"const":LAYER},"prompt_revision":{"const":PROMPT_REVISION},
            "stages":{"const":STAGES},"events":{"const":SURFACES},"writes":flag,"workflow_apply":flag,
            "approvals":{"const":approvals()}
        }),
        "preview" | "drift" | "plan" | "plan_remove_layer" | "plan_rollback" => {
            let change = object(json!({
                "column":count,"stage":{"type":["string","null"]},"field":{"type":"string"},
                "source":{"type":"string"},"proposed":{"type":["null","string","integer","boolean"]},
                "overrides_base":flag,"delete":flag
            }));
            let changes = json!({"type":"array","items":change});
            let report = object(json!({
                "stages":strings,"changes":changes,"matched":changes,"blockers":strings,"risks":strings,
                "skipped":count,"prerequisites":strings,"confirmation_required":flag,"approvals":{"const":approvals()}
            }));
            let mut fields = if name.starts_with("plan") {
                json!({"targets":count,"expires":count,"unchanged":flag,"requires_independent_approval":{"const":true}})
            } else {
                json!({})
            };
            fields["preview"] = json!({"type":"array","items":report});
            fields["prompt_revision"] = json!({"const":PROMPT_REVISION});
            fields
        }
        _ => json!({"run":{"type":"string","pattern":"^[0-9a-f]{64}$"},"failed":flag,
            "completed":count,"untouched":count,"uncertain":count,"persisted":strings,"effective":strings}),
    };
    if name == "schema" {
        fields["tools"] = json!({"type":"array","items":{"type":"object"}});
        fields["preset_schema"] = json!({"type":"object"});
    }
    fields["version"] = json!({"const":1});
    let failure = object(json!({"version":{"const":1},"error":{"type":"string"}}));
    json!({"type":"object","oneOf":[object(fields),failure]})
}
