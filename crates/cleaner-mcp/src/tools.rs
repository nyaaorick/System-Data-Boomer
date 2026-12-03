use cleaner_core::{
    Candidate, CandidateId, CleanerSession, CleanupMode, CleanupResult, Confirmation, PreviewId,
};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub enum Error {
    Arguments(String),
    Cleaner(String),
}

pub fn list() -> Value {
    let id = json!({"type":"string","pattern":"^(0|[1-9][0-9]*)$"});
    json!([
        {"name":"scan","description":"Measure all candidates. A new scan expires previous IDs and previews.",
         "inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"preview","description":"Review the exact candidates, removal mode and required confirmations.",
         "inputSchema":{"type":"object","properties":{
             "ids":{"type":"array","items":id,"minItems":1,"uniqueItems":true},
             "mode":{"type":"string","enum":["trash","permanent"],"default":"trash"}},
             "required":["ids"],"additionalProperties":false}},
        {"name":"execute","description":"Apply a single-use preview only after the user approves its exact targets and mode. Supply each required acknowledgment or user-entered name.",
         "inputSchema":{"type":"object","properties":{
             "previewId":id,"confirmed":{"type":"boolean","const":true},
             "confirmations":{"type":"object","propertyNames":id,
                 "additionalProperties":{"oneOf":[{"const":true},{"type":"string"}]}}},
             "required":["previewId","confirmed","confirmations"],"additionalProperties":false}}
    ])
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    #[default]
    Trash,
    Permanent,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    ids: Vec<String>,
    #[serde(default)]
    mode: Mode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Execute {
    preview_id: String,
    confirmed: bool,
    confirmations: BTreeMap<String, Value>,
}

fn args<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|e| Error::Arguments(e.to_string()))
}

fn id(raw: &str) -> Result<u64, Error> {
    raw.parse::<u64>()
        .ok()
        .filter(|n| n.to_string() == raw)
        .ok_or_else(|| Error::Arguments("Expected a decimal ID from this session".into()))
}

fn candidate(c: &Candidate) -> Value {
    json!({"id":c.id.value().to_string(), "kind":format!("{:?}",c.kind), "catalogId":c.catalog_id,
        "parent":c.parent.map(|p| p.value().to_string()), "displayPath":c.display_path.to_string_lossy(),
        "risk":format!("{:?}",c.risk), "eligibility":format!("{:?}",c.eligibility),
        "reason":c.reason, "estimatedBytes":c.estimated_bytes, "access":format!("{:?}",c.access)})
}

fn preview(session: &mut CleanerSession, args: Preview) -> Result<Value, Error> {
    let ids = args
        .ids
        .iter()
        .map(|s| id(s).map(CandidateId::from_value))
        .collect::<Result<Vec<_>, _>>()?;
    let mode = match args.mode {
        Mode::Trash => CleanupMode::Trash,
        Mode::Permanent => CleanupMode::Permanent,
    };
    let review = session.preview(&ids, mode).map_err(Error::Cleaner)?;
    let approval = session.approval(review).expect("new preview");
    let required: BTreeMap<_, _> = approval
        .required
        .iter()
        .map(|(target, confirmation)| {
            let response = match confirmation {
                Confirmation::Acknowledge => json!(true),
                Confirmation::TypedName(name) => json!(name),
            };
            (target.value().to_string(), response)
        })
        .collect();
    let targets: Vec<_> = approval
        .targets
        .iter()
        .map(|id| candidate(session.candidate(*id).expect("reviewed candidate")))
        .collect();
    Ok(
        json!({"previewId":review.value().to_string(),"mode":match approval.mode {
        CleanupMode::Trash => "trash", CleanupMode::Permanent => "permanent"
    },"targets":targets,"requiredConfirmations":required}),
    )
}

fn execute(session: &mut CleanerSession, args: Execute) -> Result<(Value, bool), Error> {
    if !args.confirmed {
        return Err(Error::Arguments("Explicit approval is required".into()));
    }
    let preview = PreviewId::from_value(id(&args.preview_id)?);
    let mut confirmations = BTreeMap::new();
    for (target, response) in args.confirmations {
        let confirmation = match response {
            Value::Bool(true) => Confirmation::Acknowledge,
            Value::String(name) => Confirmation::TypedName(name),
            _ => return Err(Error::Arguments("Expected true or a typed name".into())),
        };
        confirmations.insert(CandidateId::from_value(id(&target)?), confirmation);
    }
    let mut incomplete = false;
    let mut outcomes = Vec::new();
    for outcome in session
        .execute(preview, &confirmations)
        .map_err(Error::Cleaner)?
    {
        incomplete |= outcome.log_error.is_some()
            || !matches!(outcome.result, CleanupResult::Completed { .. });
        let mut entry = match outcome.result {
            CleanupResult::Completed { processed_bytes } => {
                json!({"status":"completed","processedBytes":processed_bytes})
            }
            CleanupResult::Partial {
                processed_bytes,
                skipped,
                reason,
            } => {
                json!({"status":"partial","processedBytes":processed_bytes,"skipped":skipped,"reason":reason})
            }
            CleanupResult::Failed { reason } => json!({"status":"failed","reason":reason}),
            CleanupResult::Refused { reason } => json!({"status":"refused","reason":reason}),
        };
        entry["id"] = json!(outcome.target.value().to_string());
        entry["logError"] = json!(outcome.log_error);
        outcomes.push(entry);
    }
    Ok((json!({"outcomes":outcomes}), incomplete))
}

pub fn call(session: &mut CleanerSession, name: &str, arguments: Value) -> Result<Value, Error> {
    if !arguments.is_object() {
        return Err(Error::Arguments(
            "Expected tool arguments to be an object".into(),
        ));
    }
    let (data, is_error) = match name {
        "scan" => {
            if arguments != json!({}) {
                return Err(Error::Arguments("scan takes no arguments".into()));
            }
            session.scan();
            (
                json!({"candidates":session.candidates().map(candidate).collect::<Vec<_>>()}),
                false,
            )
        }
        "preview" => (preview(session, args(arguments)?)?, false),
        "execute" => execute(session, args(arguments)?)?,
        _ => return Err(Error::Arguments("Unknown tool".into())),
    };
    Ok(
        json!({"isError":is_error,"structuredContent":data,"content":[{"type":"text","text":data.to_string()}]}),
    )
}
