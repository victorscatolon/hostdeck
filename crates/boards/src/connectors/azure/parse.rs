//! Answers of Azure DevOps into the common format.
use super::super::day;
use crate::adf::html;
use jiff::tz::TimeZone;
use portopus_core::boards::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub const TITLE: &str = "System.Title";
pub const TYPE: &str = "System.WorkItemType";
pub const STATE: &str = "System.State";
pub const TAGS: &str = "System.Tags";
pub const ASSIGNED: &str = "System.AssignedTo";
pub const ITERATION: &str = "System.IterationPath";
pub const AREA: &str = "System.AreaPath";
pub const PARENT: &str = "System.Parent";
pub const CHANGED: &str = "System.ChangedDate";
pub const DESCRIPTION: &str = "System.Description";
/// Where bugs have their text: the description is not even on their form.
pub const STEPS: &str = "Microsoft.VSTS.TCM.ReproSteps";
pub const PRIORITY: &str = "Microsoft.VSTS.Common.Priority";
pub const DUE: [&str; 2] = [
    "Microsoft.VSTS.Scheduling.DueDate",
    "Microsoft.VSTS.Scheduling.TargetDate",
];
/// Names, in the languages of the app, that mark a blocked card.
const BLOCKED: [&str; 2] = ["Bloqueado", "Blocked"];

/// Fields to write, by reference name.
pub type Set = Vec<(String, Value)>;

pub fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

pub fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// The e-mail, which is what a work item accepts back. The id is for the accounts without one.
pub fn user(value: &Value) -> Option<BoardUser> {
    let id = ["uniqueName", "id"]
        .iter()
        .find_map(|key| value[key].as_str().filter(|id| !id.is_empty()))?;
    let name = text(&value["displayName"]);
    Some(BoardUser {
        id: id.to_lowercase(),
        // A comment only takes the id, and not the e-mail.
        mention: value["id"]
            .as_str()
            .map(|id| crate::adf::mention(id, &name))
            .unwrap_or_default(),
        name,
        avatar_url: None,
    })
}

pub fn tags(value: &Value) -> Vec<String> {
    let tags = value.as_str().unwrap_or_default().split(';');
    tags.map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect()
}

pub fn is_blocked(tag: &str) -> bool {
    BLOCKED
        .iter()
        .any(|name| tag.to_lowercase() == name.to_lowercase())
}

pub fn label(name: String) -> CardLabel {
    CardLabel {
        id: name.clone(),
        name,
        color: None,
    }
}

pub struct Column {
    pub info: BoardColumn,
    name: String,
    /// Half of a column divided into doing and done.
    done: Option<bool>,
    /// State a card of each type has here.
    states: BTreeMap<String, String>,
}

pub struct Iteration {
    pub sprint: Sprint,
    pub path: String,
}

/// What does not change while a board is open.
#[derive(Default)]
pub struct Layout {
    pub info: BoardInfo,
    pub project: String,
    pub project_name: String,
    pub columns: Vec<Column>,
    pub lanes: Vec<BoardLane>,
    column_field: String,
    done_field: String,
    lane_field: String,
    /// Types of card of the board, with the one of the tool first.
    pub types: Vec<String>,
    /// Type of the cards that are part of the ones of this board.
    pub child_type: Option<String>,
    categories: HashMap<(String, String), StatusCategory>,
    pub order_field: Option<String>,
    pub iterations: Vec<Iteration>,
    pub backlog_path: String,
    /// Field that tells the teams apart, the values of this one, and whether what is below counts.
    pub team_field: String,
    pub team_values: Vec<(String, bool)>,
    pub team_default: String,
}

/// The answers a `Layout` is made of.
pub struct Parts<'a> {
    pub project: &'a str,
    pub board: &'a Value,
    pub backlog: &'a Value,
    pub settings: &'a Value,
    pub areas: &'a Value,
    pub iterations: &'a Value,
    pub team: &'a Value,
}

pub fn category(name: &str) -> StatusCategory {
    match name {
        "Completed" | "Removed" => StatusCategory::Done,
        "InProgress" | "Resolved" => StatusCategory::Doing,
        _ => StatusCategory::ToDo,
    }
}

fn columns(board: &Value) -> Vec<Column> {
    let mut out = Vec::new();
    for column in list(&board["columns"]) {
        let (id, name) = (text(&column["id"]), text(&column["name"]));
        let category = match column["columnType"].as_str().unwrap_or_default() {
            "incoming" => StatusCategory::ToDo,
            "outgoing" => StatusCategory::Done,
            _ => StatusCategory::Doing,
        };
        let states: BTreeMap<_, _> = column["stateMappings"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(card_type, state)| (card_type.clone(), text(state)))
            .collect();
        let limit = column["itemLimit"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0);
        let split = column["isSplit"] == true;
        let halves: &[Option<bool>] = if split {
            &[Some(false), Some(true)]
        } else {
            &[None]
        };
        for done in halves {
            // The names are the ones the tool shows above each half.
            let (id, title) = match done {
                None => (id.clone(), name.clone()),
                Some(false) => (id.clone(), format!("{name} · Doing")),
                Some(true) => (format!("{id}:done"), format!("{name} · Done")),
            };
            out.push(Column {
                info: BoardColumn {
                    // The state depends on the type of the card, so there is nothing to choose.
                    statuses: vec![CardStatus {
                        id: id.clone(),
                        name: title.clone(),
                        category,
                    }],
                    id,
                    name: title,
                    min: None,
                    // The limit counts both halves together.
                    max: limit.filter(|_| !split),
                },
                name: name.clone(),
                done: *done,
                states: states.clone(),
            });
        }
    }
    out
}

pub fn iteration(value: &Value) -> Iteration {
    let attributes = &value["attributes"];
    let moment = |key: &str| attributes[key].as_str().and_then(day::millis);
    Iteration {
        sprint: Sprint {
            id: text(&value["id"]),
            name: text(&value["name"]),
            state: match attributes["timeFrame"].as_str().unwrap_or_default() {
                "current" => SprintState::Active,
                "past" => SprintState::Closed,
                _ => SprintState::Future,
            },
            start_ms: moment("startDate"),
            end_ms: moment("finishDate"),
        },
        path: text(&value["path"]),
    }
}

impl Layout {
    pub fn new(parts: &Parts) -> Self {
        let board = parts.board;
        let field = |name: &str| text(&board["fields"][name]["referenceName"]);
        let columns = columns(board);
        let mut types: Vec<String> = columns
            .iter()
            .flat_map(|c| c.states.keys().cloned())
            .collect();
        types.sort();
        types.dedup();
        let backlog = parts.backlog;
        let levels = list(&backlog["portfolioBacklogs"]).chain([&backlog["requirementBacklog"]]);
        let first = levels
            .map(|level| text(&level["defaultWorkItemType"]["name"]))
            .find(|name| types.contains(name));
        if let Some(first) = first {
            types.sort_by_key(|name| *name != first);
        }
        let of_level = |level: &Value| text(&level["defaultWorkItemType"]["name"]);
        // From the largest to the smallest.
        let mut portfolio: Vec<_> = list(&backlog["portfolioBacklogs"]).collect();
        portfolio.sort_by_key(|level| std::cmp::Reverse(level["rank"].as_i64()));
        let all = portfolio
            .into_iter()
            .chain([&backlog["requirementBacklog"], &backlog["taskBacklog"]])
            .map(of_level);
        let child_type = all
            .skip_while(|name| !types.contains(name))
            .nth(1)
            .filter(|name| !name.is_empty());
        let categories = list(&backlog["workItemTypeMappedStates"])
            .flat_map(|of| {
                let card_type = text(&of["workItemTypeName"]);
                let states = of["states"].as_object().into_iter().flatten();
                states.map(move |(state, value)| {
                    let category = category(value.as_str().unwrap_or_default());
                    ((card_type.clone(), state.clone()), category)
                })
            })
            .collect();
        let lanes: Vec<_> = list(&board["rows"])
            .map(|row| BoardLane {
                id: text(&row["id"]),
                name: text(&row["name"]),
            })
            .collect();
        let team = text(&parts.team["name"]);
        let board_name = text(&board["name"]);
        Self {
            info: BoardInfo {
                id: String::new(),
                name: format!("{team} – {board_name}"),
                place: text(&parts.team["projectName"]),
                url: None,
            },
            project: parts.project.to_owned(),
            project_name: text(&parts.team["projectName"]),
            columns,
            lanes,
            column_field: field("columnField"),
            done_field: field("doneField"),
            lane_field: field("rowField"),
            types,
            child_type,
            categories,
            order_field: Some(text(&backlog["backlogFields"]["typeFields"]["Order"]))
                .filter(|name| !name.is_empty()),
            iterations: list(&parts.iterations["value"]).map(iteration).collect(),
            backlog_path: text(&parts.settings["backlogIteration"]["path"]),
            team_field: Some(text(&parts.areas["field"]["referenceName"]))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| AREA.into()),
            team_values: list(&parts.areas["values"])
                .map(|v| (text(&v["value"]), v["includeChildren"] == true))
                .collect(),
            team_default: text(&parts.areas["defaultValue"]),
        }
    }

    /// For a card read without its board: only its type and its project are known.
    pub fn outside(project: &str, categories: HashMap<(String, String), StatusCategory>) -> Self {
        Self {
            project: portopus_client::segment(project),
            project_name: project.to_owned(),
            categories,
            ..Self::default()
        }
    }

    pub fn has_type(&self, card_type: &str) -> bool {
        self.types.iter().any(|name| name == card_type)
    }

    /// Whether a card of this area is of the team.
    pub fn is_of_team(&self, fields: &Value) -> bool {
        let area = text(&fields[&self.team_field]);
        self.team_values.iter().any(|(value, below)| {
            area == *value || (*below && area.starts_with(&format!("{value}\\")))
        })
    }

    /// Fields that say where the card is, which only the app writes: in the values of a form they would take
    /// the card to another team or state.
    pub fn controls(&self, name: &str) -> bool {
        let own = [
            &self.column_field,
            &self.done_field,
            &self.lane_field,
            &self.team_field,
        ];
        let lower = name.to_lowercase();
        lower.starts_with("wef_")
            || lower.starts_with("system.")
                // A rule of the state can ask for these, and they do not move the card.
                && ![ASSIGNED, DESCRIPTION]
                    .iter()
                    .any(|free| lower == free.to_lowercase())
            || own
                .into_iter()
                .chain(&self.order_field)
                .any(|field| lower == field.to_lowercase())
    }

    pub fn status(&self, card_type: &str, state: &str) -> CardStatus {
        let key = (card_type.to_owned(), state.to_owned());
        CardStatus {
            id: state.to_owned(),
            name: state.to_owned(),
            category: self.categories.get(&key).copied().unwrap_or_default(),
        }
    }

    /// The fields to ask for, besides the ones that not every organization has.
    pub fn fields(&self) -> Vec<&str> {
        let own = [&self.column_field, &self.done_field, &self.lane_field];
        [
            "System.Id",
            TITLE,
            TYPE,
            STATE,
            TAGS,
            ASSIGNED,
            ITERATION,
            PARENT,
            CHANGED,
        ]
        .into_iter()
        .chain(own.into_iter().map(String::as_str))
        .filter(|name| !name.is_empty())
        .collect()
    }

    fn column_of(&self, fields: &Value) -> Option<&Column> {
        let name = fields[&self.column_field].as_str().unwrap_or_default();
        let done = fields[&self.done_field] == true;
        let here = |c: &&Column| c.name == name && c.done.is_none_or(|half| half == done);
        self.columns.iter().find(here).or_else(|| {
            // The board only writes its fields in a card after it has been on it.
            let (card_type, state) = (text(&fields[TYPE]), text(&fields[STATE]));
            self.columns
                .iter()
                .find(|c| c.states.get(&card_type) == Some(&state))
        })
    }

    pub fn card(&self, item: &Value, base: &str) -> CardSummary {
        let fields = &item["fields"];
        let id = text(&item["id"]);
        let card_type = text(&fields[TYPE]);
        let tags = tags(&fields[TAGS]);
        let lane = fields[&self.lane_field].as_str().unwrap_or_default();
        let path = text(&fields[ITERATION]);
        let priority = text(&fields[PRIORITY]);
        let parent = text(&fields[PARENT]);
        CardSummary {
            key: format!("#{id}"),
            title: text(&fields[TITLE]),
            url: Some(format!("{base}{}/_workitems/edit/{id}", self.project)),
            card_type: Some(NamedItem {
                id: card_type.clone(),
                name: card_type.clone(),
            }),
            column_id: self.column_of(fields).map(|c| c.info.id.clone()),
            lane_id: self
                .lanes
                .iter()
                .find(|l| l.name == lane)
                .map(|l| l.id.clone()),
            status: self.status(&card_type, &text(&fields[STATE])),
            assignees: user(&fields[ASSIGNED]).into_iter().collect(),
            flagged: tags.iter().any(|tag| is_blocked(tag)),
            labels: tags.into_iter().map(label).collect(),
            priority: (!priority.is_empty()).then(|| NamedItem {
                id: priority.clone(),
                name: priority,
            }),
            due: DUE
                .iter()
                .find_map(|name| day::of(fields[name].as_str()?, TimeZone::system())),
            sprint_id: self
                .iterations
                .iter()
                .find(|i| i.path == path && path != self.backlog_path)
                .map(|i| i.sprint.id.clone()),
            parent: (!parent.is_empty()).then(|| NamedItem {
                id: parent,
                name: String::new(),
            }),
            updated_ms: fields[CHANGED].as_str().and_then(day::millis),
            id,
        }
    }

    /// Fields that put a card of this type in the column, and its new state when it is another.
    pub fn place(
        &self,
        target: &CardTarget,
        card_type: &str,
        state: &str,
    ) -> Option<(Set, Option<String>)> {
        let column = self
            .columns
            .iter()
            .find(|c| c.info.id == target.column_id)?;
        let next = column.states.get(card_type)?;
        let mut set = Vec::new();
        let next = (next != state).then(|| next.clone());
        if let Some(next) = &next {
            set.push((STATE.to_owned(), json!(next)));
        }
        set.push((self.column_field.clone(), json!(column.name)));
        if let Some(done) = column.done {
            set.push((self.done_field.clone(), json!(done)));
        }
        if let Some(lane) = &target.lane_id {
            let lane = self.lanes.iter().find(|l| l.id == *lane)?;
            set.push((self.lane_field.clone(), json!(lane.name)));
        }
        set.retain(|(name, _)| !name.is_empty());
        Some((set, next))
    }

    pub fn path_of(&self, sprint: Option<&str>) -> Option<String> {
        let Some(id) = sprint else {
            return Some(self.backlog_path.clone());
        };
        let found = self.iterations.iter().find(|i| i.sprint.id == id)?;
        Some(found.path.clone())
    }

    /// Names of the states of the board, still open and already finished.
    pub fn states(&self) -> (Vec<&str>, Vec<&str>) {
        let of = |done: bool| {
            let columns = self.columns.iter().filter(move |c| {
                let first = c.info.statuses.first();
                first.is_some_and(|s| (s.category == StatusCategory::Done) == done)
            });
            let mut states: Vec<_> = columns
                .flat_map(|c| c.states.values().map(String::as_str))
                .collect();
            states.sort_unstable();
            states.dedup();
            states
        };
        (of(false), of(true))
    }
}

pub fn body(item: &Value, field: &str) -> CardText {
    let value = text(&item["fields"][field]);
    if is_markdown(item, field) {
        return CardText {
            markdown: value,
            editable: true,
        };
    }
    html::from_html(&value)
}

/// Large texts can be kept as HTML, the usual, or as Markdown.
pub fn is_markdown(item: &Value, field: &str) -> bool {
    let format = item["multilineFieldsFormat"][field].as_str();
    format.is_some_and(|f| f.eq_ignore_ascii_case("markdown"))
}

pub fn comment(value: &Value, me: &str) -> CardComment {
    let author = user(&value["createdBy"]).unwrap_or_default();
    let markdown = value["format"]
        .as_str()
        .is_some_and(|f| f.eq_ignore_ascii_case("markdown"));
    let written = text(&value["text"]);
    let moment = |key: &str| value[key].as_str().and_then(day::millis);
    CardComment {
        id: text(&value["id"]),
        mine: !me.is_empty() && author.id == me,
        author,
        text: if markdown {
            CardText {
                markdown: written,
                editable: true,
            }
        } else {
            html::from_html(&written)
        },
        created_ms: moment("createdDate"),
        edited: value["version"].as_u64().is_some_and(|v| v > 1),
    }
}

/// Ids of the cards that are part of this one.
pub fn children(item: &Value) -> Vec<u64> {
    list(&item["relations"])
        .filter(|r| r["rel"] == "System.LinkTypes.Hierarchy-Forward")
        .filter_map(|r| r["url"].as_str()?.rsplit('/').next()?.parse().ok())
        .collect()
}

pub fn attachments(item: &Value) -> Vec<CardAttachment> {
    list(&item["relations"])
        .filter(|r| r["rel"] == "AttachedFile")
        .map(|r| {
            let attributes = &r["attributes"];
            let address = r["url"].as_str().unwrap_or_default();
            let last = address.rsplit('/').next().unwrap_or_default();
            CardAttachment {
                id: last.split('?').next().unwrap_or(last).to_owned(),
                name: text(&attributes["name"]),
                mime: String::new(),
                size: attributes["resourceSize"].as_u64(),
                created_ms: attributes["resourceCreatedDate"]
                    .as_str()
                    .and_then(day::millis),
                link: None,
            }
        })
        .collect()
}

pub fn event(update: &Value) -> Option<CardEvent> {
    let fields = &update["fields"];
    let shown = |value: &Value| match value {
        Value::Object(_) => text(&value["displayName"]),
        value => text(value),
    };
    let day = |value: &Value| {
        let day = value.as_str().and_then(|v| day::of(v, TimeZone::system()));
        day.unwrap_or_default()
    };
    // The last name of the path is the sprint.
    let last = |value: &Value| {
        let path = text(value);
        path.rsplit('\\').next().unwrap_or_default().to_owned()
    };
    let known = [
        (STATE, CardEventKind::Status),
        (TITLE, CardEventKind::Title),
        (DESCRIPTION, CardEventKind::Description),
        (STEPS, CardEventKind::Description),
        (ASSIGNED, CardEventKind::Assignee),
        (TAGS, CardEventKind::Labels),
        (PRIORITY, CardEventKind::Priority),
        (DUE[0], CardEventKind::Due),
        (DUE[1], CardEventKind::Due),
        (ITERATION, CardEventKind::Sprint),
    ];
    let created = update["rev"] == 1;
    let mut changes = Vec::new();
    if created {
        changes.push(CardFieldChange {
            kind: CardEventKind::Created,
            to: text(&fields[STATE]["newValue"]),
            ..CardFieldChange::default()
        });
    }
    for (name, kind) in known.into_iter().filter(|_| !created) {
        let Some(change) = fields[name].as_object() else {
            continue;
        };
        let value = |key: &str| {
            let value = change.get(key).unwrap_or(&Value::Null);
            match kind {
                CardEventKind::Description => String::new(),
                CardEventKind::Due => day(value),
                CardEventKind::Sprint => last(value),
                _ => shown(value),
            }
        };
        changes.push(CardFieldChange {
            kind,
            name: name.to_owned(),
            from: value("oldValue"),
            to: value("newValue"),
        });
    }
    let files = [("added", false), ("removed", true)];
    for (key, gone) in files {
        for file in list(&update["relations"][key]).filter(|r| r["rel"] == "AttachedFile") {
            let name = text(&file["attributes"]["name"]);
            let (from, to) = if gone {
                (name, String::new())
            } else {
                (String::new(), name)
            };
            changes.push(CardFieldChange {
                kind: CardEventKind::Attachment,
                name: String::new(),
                from,
                to,
            });
        }
    }
    (!changes.is_empty()).then(|| CardEvent {
        id: text(&update["id"]),
        author: user(&update["revisedBy"]).unwrap_or_default(),
        // `revisedDate` is when this version stopped being the last one.
        at_ms: fields[CHANGED]["newValue"].as_str().and_then(day::millis),
        changes,
    })
}

/// `of_type` is the field as the type of card uses it, and `general` as the organization has it.
pub fn field(of_type: &Value, general: &Value, required: bool) -> CardField {
    let named = |value: &Value| NamedItem {
        id: text(value),
        name: text(value),
    };
    let mut options: Vec<_> = list(&of_type["allowedValues"])
        .filter(|v| v.is_string() || v.is_number())
        .map(named)
        .collect();
    let kind = match general["type"].as_str().unwrap_or("string") {
        _ if general["isIdentity"] == true => CardFieldKind::User,
        "identity" => CardFieldKind::User,
        "boolean" => {
            options = ["true", "false"].map(|v| named(&json!(v))).into();
            CardFieldKind::Option
        }
        _ if !options.is_empty() => CardFieldKind::Option,
        "string" | "picklistString" => CardFieldKind::Text,
        "integer" | "double" | "picklistInteger" | "picklistDouble" => CardFieldKind::Number,
        "dateTime" => CardFieldKind::Date,
        "html" | "plainText" => CardFieldKind::LongText,
        _ => CardFieldKind::Unsupported,
    };
    if kind != CardFieldKind::Option {
        options.clear();
    }
    CardField {
        id: text(&of_type["referenceName"]),
        name: text(&of_type["name"]),
        kind,
        required,
        options,
    }
}
