//! Answers of Jira into the common format.
use hostdeck_core::boards::*;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::format_description;

pub fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn some_text(value: &Value) -> Option<String> {
    Some(text(value)).filter(|t| !t.is_empty())
}

pub fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// `2021-01-17T12:34:00.000+0000`: almost RFC 3339.
pub fn moment(value: &Value) -> Option<u64> {
    let plain = format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond][offset_hour sign:mandatory][offset_minute]"
    );
    let text = value.as_str()?;
    let at = OffsetDateTime::parse(text, &plain)
        .or_else(|_| OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339))
        .ok()?;
    u64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

pub fn user(value: &Value) -> Option<BoardUser> {
    let id = some_text(&value["accountId"])?;
    let name = text(&value["displayName"]);
    Some(BoardUser {
        mention: crate::adf::mention(&id, &name),
        id,
        name,
        avatar_url: some_text(&value["avatarUrls"]["48x48"]),
    })
}

pub fn named(value: &Value) -> Option<NamedItem> {
    Some(NamedItem {
        id: some_text(&value["id"])?,
        name: text(&value["name"]),
    })
}

pub fn status(value: &Value) -> CardStatus {
    // `new`, `indeterminate` and `done`; the examples of the documentation use other names.
    let category = match value["statusCategory"]["key"].as_str().unwrap_or_default() {
        "done" | "completed" => StatusCategory::Done,
        "indeterminate" | "in-flight" => StatusCategory::Doing,
        _ => StatusCategory::ToDo,
    };
    CardStatus {
        id: text(&value["id"]),
        name: text(&value["name"]),
        category,
    }
}

pub fn sprint(value: &Value) -> Option<Sprint> {
    Some(Sprint {
        id: some_text(&value["id"])?,
        name: text(&value["name"]),
        state: match value["state"].as_str().unwrap_or_default() {
            "active" => SprintState::Active,
            "future" => SprintState::Future,
            _ => SprintState::Closed,
        },
        start_ms: moment(&value["startDate"]),
        end_ms: moment(&value["endDate"]),
    })
}

/// Ids of the custom fields, which differ in each site.
#[derive(Debug, Clone, Default)]
pub struct FieldIds {
    pub flag: Option<String>,
    pub sprint: Option<String>,
}

impl FieldIds {
    pub fn find(fields: &Value) -> Self {
        let find = |test: &dyn Fn(&Value) -> bool| {
            list(fields)
                .find(|f| test(f))
                .and_then(|f| some_text(&f["id"]))
        };
        let custom = |f: &Value| text(&f["schema"]["custom"]);
        Self {
            flag: find(&|f| {
                let name = f["name"].as_str().unwrap_or_default();
                name.eq_ignore_ascii_case("flagged") && custom(f).ends_with(":multicheckboxes")
            }),
            sprint: find(&|f| custom(f).ends_with(":gh-sprint")),
        }
    }

    pub fn is_known(&self, id: &str) -> bool {
        [&self.flag, &self.sprint]
            .into_iter()
            .flatten()
            .any(|known| known == id)
    }

    /// `fields` parameter for a card in a list.
    pub fn summary(&self) -> String {
        let mut fields = "summary,status,issuetype,project,assignee,labels,priority,duedate,parent,updated,flagged,sprint".to_owned();
        for id in [&self.flag, &self.sprint].into_iter().flatten() {
            fields.push(',');
            fields.push_str(id);
        }
        fields
    }
}

/// `site` is the address of the pages, if known. The column is filled in by whoever has the board.
pub fn card(issue: &Value, ids: &FieldIds, site: Option<&str>) -> CardSummary {
    let fields = &issue["fields"];
    let custom = |id: &Option<String>| id.as_ref().map_or(&Value::Null, |id| &fields[id.as_str()]);
    // The boards API has names of its own for these two; the platform API only has the custom fields.
    let flagged = fields["flagged"] == true || list(custom(&ids.flag)).next().is_some();
    let open = |s: &&Value| s["state"] != "closed";
    let sprint = Some(&fields["sprint"])
        .filter(|s| s.is_object())
        .or_else(|| list(custom(&ids.sprint)).filter(open).last());
    let key = text(&issue["key"]);
    CardSummary {
        id: text(&issue["id"]),
        url: site.map(|site| format!("{site}/browse/{key}")),
        title: text(&fields["summary"]),
        card_type: named(&fields["issuetype"]),
        column_id: None,
        lane_id: None,
        status: status(&fields["status"]),
        assignees: user(&fields["assignee"]).into_iter().collect(),
        labels: list(&fields["labels"])
            .map(|l| CardLabel {
                id: text(l),
                name: text(l),
                color: None,
            })
            .collect(),
        priority: named(&fields["priority"]),
        due: some_text(&fields["duedate"]),
        flagged,
        sprint_id: sprint.and_then(|s| some_text(&s["id"])),
        parent: some_text(&fields["parent"]["key"]).map(|id| NamedItem {
            id,
            name: text(&fields["parent"]["fields"]["summary"]),
        }),
        updated_ms: moment(&fields["updated"]),
        key,
    }
}

pub fn columns(config: &Value, statuses: &[CardStatus]) -> Vec<BoardColumn> {
    let limit = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    list(&config["columnConfig"]["columns"])
        .enumerate()
        .map(|(i, column)| BoardColumn {
            // Columns have no id, and two can have the same name.
            id: i.to_string(),
            name: text(&column["name"]),
            statuses: list(&column["statuses"])
                .map(|s| {
                    let id = text(&s["id"]);
                    let known = statuses.iter().find(|k| k.id == id).cloned();
                    known.unwrap_or(CardStatus {
                        id,
                        ..CardStatus::default()
                    })
                })
                .collect(),
            min: limit(&column["min"]),
            max: limit(&column["max"]),
        })
        .collect()
}

pub fn comment(value: &Value, me: &str) -> CardComment {
    let author = user(&value["author"]).unwrap_or_default();
    CardComment {
        id: text(&value["id"]),
        mine: !me.is_empty() && author.id == me,
        author,
        text: crate::adf::read(&value["body"]),
        created_ms: moment(&value["created"]),
        edited: value["updated"] != value["created"],
    }
}

pub fn child(issue: &Value, site: Option<&str>) -> CardChild {
    let key = text(&issue["key"]);
    CardChild {
        id: text(&issue["id"]),
        url: site.map(|site| format!("{site}/browse/{key}")),
        title: text(&issue["fields"]["summary"]),
        status: status(&issue["fields"]["status"]),
        key,
    }
}

pub fn attachment(value: &Value) -> CardAttachment {
    CardAttachment {
        id: text(&value["id"]),
        name: text(&value["filename"]),
        mime: text(&value["mimeType"]),
        size: value["size"].as_u64(),
        created_ms: moment(&value["created"]),
        link: None,
    }
}

pub fn event(value: &Value) -> CardEvent {
    let changes = list(&value["items"]).filter(|item| {
        // The position of the card changes all the time and says nothing.
        item["field"] != "Rank" && item["field"] != "RemoteIssueLink"
    });
    CardEvent {
        id: text(&value["id"]),
        author: user(&value["author"]).unwrap_or_default(),
        at_ms: moment(&value["created"]),
        changes: changes
            .map(|item| {
                let kind = match item["field"].as_str().unwrap_or_default() {
                    "status" => CardEventKind::Status,
                    "summary" => CardEventKind::Title,
                    "description" => CardEventKind::Description,
                    "assignee" => CardEventKind::Assignee,
                    "labels" => CardEventKind::Labels,
                    "priority" => CardEventKind::Priority,
                    "duedate" => CardEventKind::Due,
                    "Sprint" => CardEventKind::Sprint,
                    "Parent" | "IssueParentAssociation" => CardEventKind::Parent,
                    "Attachment" => CardEventKind::Attachment,
                    _ => CardEventKind::Other,
                };
                // The description comes in the old format of Jira, and can be long.
                let shown = |key: &str| {
                    if kind == CardEventKind::Description {
                        String::new()
                    } else {
                        text(&item[key])
                    }
                };
                CardFieldChange {
                    kind,
                    name: text(&item["field"]),
                    from: shown("fromString"),
                    to: shown("toString"),
                }
            })
            .collect(),
    }
}

pub fn field(id: &str, value: &Value) -> CardField {
    let schema = &value["schema"];
    let custom = schema["custom"].as_str().unwrap_or_default();
    let options: Vec<_> = list(&value["allowedValues"])
        .filter_map(|option| {
            let id = some_text(&option["id"])?;
            let name = some_text(&option["name"]).or_else(|| some_text(&option["value"]));
            Some(NamedItem {
                name: name.unwrap_or_else(|| id.clone()),
                id,
            })
        })
        .collect();
    let kind = match schema["type"].as_str().unwrap_or_default() {
        "string" if custom.ends_with(":textarea") || id == "description" || id == "environment" => {
            CardFieldKind::LongText
        }
        "string" => CardFieldKind::Text,
        "number" => CardFieldKind::Number,
        "date" => CardFieldKind::Date,
        "user" => CardFieldKind::User,
        "array" if !options.is_empty() => CardFieldKind::Options,
        // A cascading list needs a value for each level.
        "option-with-child" => CardFieldKind::Unsupported,
        _ if !options.is_empty() => CardFieldKind::Option,
        _ => CardFieldKind::Unsupported,
    };
    CardField {
        id: id.to_owned(),
        name: text(&value["name"]),
        kind,
        required: value["required"] == true && value["hasDefaultValue"] != true,
        options,
    }
}

pub fn transition(value: &Value) -> CardTransition {
    CardTransition {
        id: text(&value["id"]),
        name: text(&value["name"]),
        to: status(&value["to"]),
        fields: value["fields"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(id, f)| field(id, f))
            .filter(|f| f.required)
            .collect(),
    }
}

/// Value in the format Jira expects for a field of this kind.
pub fn field_value(kind: CardFieldKind, value: &CardFieldValue) -> Value {
    match value {
        CardFieldValue::Text { value } if kind == CardFieldKind::LongText => {
            crate::adf::from_markdown(value)
        }
        CardFieldValue::Text { value } | CardFieldValue::Date { value } => json!(value),
        CardFieldValue::Number { value } => json!(value),
        CardFieldValue::Option { id } => json!({ "id": id }),
        CardFieldValue::Options { ids } => ids.iter().map(|id| json!({ "id": id })).collect(),
        CardFieldValue::User { id } => json!({ "accountId": id }),
    }
}
