//! What the AI agents do in one board. A change is prepared first, with the text the user reads before
//! allowing it, and only then sent. Names are accepted in place of ids.
use crate::BoardProvider;
use hostdeck_core::boards::*;
use hostdeck_core::{Error, ErrorCode, Result};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::fmt::Write;

const MAX_LISTED: usize = 200;
const MAX_TEXT: usize = 50_000;
const MAX_COMMENT: usize = 10_000;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReadBoard {
    /// Name or id of a sprint, or `backlog`.
    pub sprint: Option<String>,
    pub column: Option<String>,
    pub text: Option<String>,
    pub mine: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Create {
    pub title: String,
    pub description: String,
    pub column: String,
    pub status: Option<String>,
    pub lane: Option<String>,
    pub project: Option<String>,
    #[serde(rename = "type")]
    pub card_type: Option<String>,
    pub sprint: Option<String>,
    pub assignees: Vec<String>,
    pub labels: Vec<String>,
    pub priority: Option<String>,
    pub due: Option<String>,
    pub fields: Map<String, Value>,
    pub through_done: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Move {
    pub card: String,
    pub column: String,
    pub status: Option<String>,
    pub lane: Option<String>,
    pub next: Option<String>,
    pub fields: Map<String, Value>,
    pub through_done: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Edit {
    pub card: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub assignees: Option<Vec<String>>,
    pub labels: Option<Vec<String>>,
    pub priority: Option<String>,
    /// Empty takes the date away.
    pub due: Option<String>,
    pub flagged: Option<bool>,
    pub sprint: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Comment {
    pub card: String,
    pub text: String,
}

enum Action {
    Create(Box<NewCard>),
    Move(Box<MoveRequest>),
    /// Each change with its name, sent one after the other.
    Edit(String, Vec<(&'static str, CardChange)>),
    Comment(String, String),
}

/// A change that was checked, but not sent.
pub struct Prepared {
    /// Everything that will be done, for the user.
    pub detail: String,
    action: Action,
}

pub struct Desk<'a> {
    pub provider: &'a dyn BoardProvider,
    pub tool: BoardTool,
    pub link: &'a BoardLink,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// By id, or by a name only one of them has. The error has the names there are.
fn pick<'a, T>(
    items: &'a [T],
    wanted: &str,
    what: &str,
    key: impl Fn(&T) -> (&str, &str),
) -> Result<&'a T> {
    if let Some(found) = items.iter().find(|i| key(i).0 == wanted.trim()) {
        return Ok(found);
    }
    let mut named = items.iter().filter(|i| same(key(i).1, wanted));
    match (named.next(), named.next()) {
        (Some(found), None) => Ok(found),
        (Some(_), Some(_)) => {
            let ids: Vec<_> = items
                .iter()
                .filter(|i| same(key(i).1, wanted))
                .map(|i| key(i).0)
                .collect();
            Err(Error::invalid(format!(
                "more than one {what} is called {wanted:?}: use one of the ids {}",
                ids.join(", ")
            )))
        }
        _ => {
            let names: Vec<_> = items.iter().take(50).map(|i| key(i).1).collect();
            Err(Error::invalid(format!(
                "there is no {what} {wanted:?}. There are: {}",
                if names.is_empty() {
                    "none".to_owned()
                } else {
                    names.join(", ")
                }
            )))
        }
    }
}

fn cut(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((at, _)) => format!("{}… [cut]", &text[..at]),
        None => text.to_owned(),
    }
}

/// Without what is empty, to spare the agent from reading it.
fn compact(value: Value) -> Value {
    match value {
        Value::Object(map) => map
            .into_iter()
            .filter(|(_, v)| match v {
                Value::Null | Value::Bool(false) => false,
                Value::String(s) => !s.is_empty(),
                Value::Array(a) => !a.is_empty(),
                _ => true,
            })
            .collect(),
        other => other,
    }
}

fn names<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    items.into_iter().collect()
}

fn brief(card: &CardSummary, board: &Board) -> Value {
    let column = board
        .columns
        .iter()
        .find(|c| Some(&c.id) == card.column_id.as_ref());
    let lane = board
        .lanes
        .iter()
        .find(|l| Some(&l.id) == card.lane_id.as_ref());
    let sprint = board
        .sprints
        .iter()
        .find(|s| Some(&s.id) == card.sprint_id.as_ref());
    compact(json!({
        "id": card.id,
        "key": card.key,
        "title": card.title,
        "url": card.url,
        "type": card.card_type.as_ref().map(|t| &t.name),
        "column": column.map(|c| &c.name),
        "status": card.status.name,
        "lane": lane.map(|l| &l.name),
        "sprint": sprint.map(|s| &s.name),
        "assignees": names(card.assignees.iter().map(|p| p.name.as_str())),
        "labels": names(card.labels.iter().map(|l| l.name.as_str())),
        "priority": card.priority.as_ref().map(|p| &p.name),
        "due": card.due,
        "flagged": card.flagged,
        "parent": card.parent.as_ref().map(|p| &p.name),
    }))
}

fn step(t: &CardTransition) -> Value {
    json!({ "id": t.id, "name": t.name, "to": t.to.name })
}

fn field(f: &CardField) -> Value {
    let options: Vec<_> = f.options.iter().take(100).map(|o| &o.name).collect();
    compact(
        json!({ "id": f.id, "name": f.name, "kind": f.kind, "required": f.required, "options": options }),
    )
}

/// Why the card stopped, and what the agent can do about it.
fn stopped(stop: &MoveStop) -> Value {
    match stop {
        MoveStop::Choose { options } => json!({
            "why": "the way to the column is not known: call move_card again with `next` set to one of the steps",
            "next": options.iter().map(step).collect::<Vec<_>>(),
        }),
        MoveStop::Fields { transition } => json!({
            "why": "the next step requires fields: ask the user for the values and call move_card again with `fields`",
            "step": step(transition),
            "fields": transition.fields.iter().map(field).collect::<Vec<_>>(),
        }),
        MoveStop::ConfirmDone { status } => json!({
            "why": "the way goes through a status that means done: ask the user, and call move_card again with `throughDone`",
            "status": status.name,
        }),
        MoveStop::Failed { error } => json!({ "why": error.message }),
    }
}

/// Without breaks, so that a value cannot look like another line of what the user reads.
fn one_line(text: &str) -> String {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    text.replace(breaks, " ").trim().to_owned()
}

fn header(card: &CardSummary) -> String {
    one_line(&format!("{} {}", card.key, card.title))
}

fn date(value: &str) -> Result<String> {
    value
        .trim()
        .parse::<jiff::civil::Date>()
        .map(|d| d.to_string())
        .map_err(|_| Error::invalid(format!("{value:?} is not a date as YYYY-MM-DD")))
}

/// Before and after of a list, and what goes in and out by id.
fn difference(
    before: &[(String, String)],
    after: &[(String, String)],
) -> (String, [Vec<String>; 2]) {
    let not_in = |a: &[(String, String)], b: &[(String, String)]| -> Vec<(String, String)> {
        a.iter()
            .filter(|(id, _)| !b.iter().any(|(other, _)| other == id))
            .cloned()
            .collect()
    };
    let (add, remove) = (not_in(after, before), not_in(before, after));
    let signed = |sign: char, items: &[(String, String)]| -> Vec<String> {
        items.iter().map(|(_, n)| format!("{sign}{n}")).collect()
    };
    let shown = [signed('+', &add), signed('-', &remove)]
        .concat()
        .join(", ");
    let ids = [add, remove].map(|list| list.into_iter().map(|(id, _)| id).collect());
    (shown, ids)
}

impl Desk<'_> {
    fn board_id(&self) -> &str {
        &self.link.board_id
    }

    async fn board(&self) -> Result<Board> {
        self.provider.board(self.board_id()).await
    }

    /// The id of a card of this board. One that is elsewhere is answered as one that does not exist.
    async fn card_id(&self, wanted: &str) -> Result<String> {
        let wanted = wanted.trim();
        let missing = || Error::not_found(format!("card {wanted} on this board"));
        let id = match wanted.strip_prefix('#') {
            // The number is not enough for Trello to find it.
            Some(_) if self.tool == BoardTool::Trello => {
                let page = self
                    .provider
                    .cards(self.board_id(), &CardScope::Board)
                    .await?;
                let found = page.cards.into_iter().find(|c| c.key == wanted);
                return found.map(|c| c.id).ok_or_else(missing);
            }
            Some(number) => number,
            None => wanted,
        };
        if id.is_empty() || !self.provider.holds(self.board_id(), id).await? {
            return Err(missing());
        }
        Ok(id.to_owned())
    }

    async fn card(&self, wanted: &str) -> Result<Card> {
        let id = self.card_id(wanted).await?;
        self.provider.card(self.board_id(), &id).await
    }

    fn sprint(board: &Board, wanted: &str) -> Result<Option<String>> {
        if same(wanted, "backlog") {
            return Ok(None);
        }
        let found = pick(&board.sprints, wanted, "sprint", |s| (&s.id, &s.name))?;
        Ok(Some(found.id.clone()))
    }

    fn target(
        board: &Board,
        column: &str,
        status: Option<&str>,
        lane: Option<&str>,
    ) -> Result<CardTarget> {
        let column = pick(&board.columns, column, "column", |c| (&c.id, &c.name))?;
        let status = status
            .map(|s| {
                pick(&column.statuses, s, "status in this column", |s| {
                    (&s.id, &s.name)
                })
            })
            .transpose()?;
        let lane = lane
            .map(|l| pick(&board.lanes, l, "lane", |l| (&l.id, &l.name)))
            .transpose()?;
        Ok(CardTarget {
            column_id: column.id.clone(),
            status_id: status.map(|s| s.id.clone()),
            lane_id: lane.map(|l| l.id.clone()),
            ..CardTarget::default()
        })
    }

    /// Id and name. `me` is the owner of the token.
    async fn person(&self, wanted: &str) -> Result<(String, String)> {
        if same(wanted, "me") {
            let me = self.provider.owner().await?;
            return Ok((me.id, me.name));
        }
        let found = self.provider.people(self.board_id(), wanted).await?;
        let one = pick(&found, wanted, "person", |p| (&p.id, &p.name))?;
        Ok((one.id.clone(), one.name.clone()))
    }

    async fn people(&self, wanted: &[String]) -> Result<Vec<(String, String)>> {
        let mut all = Vec::new();
        for name in wanted {
            all.push(self.person(name).await?);
        }
        Ok(all)
    }

    async fn labels(&self, wanted: &[String]) -> Result<Vec<(String, String)>> {
        let mut all = Vec::new();
        for name in wanted {
            let name = &one_line(name);
            let found = self.provider.labels(self.board_id(), name).await?;
            all.push(match pick(&found, name, "label", |l| (&l.id, &l.name)) {
                Ok(label) => (label.id.clone(), label.name.clone()),
                // In the others, a new label is made by using it.
                Err(_) if self.tool != BoardTool::Trello && !name.is_empty() => {
                    (name.to_owned(), name.to_owned())
                }
                Err(e) => return Err(e),
            });
        }
        Ok(all)
    }

    async fn priority(&self, wanted: &str) -> Result<NamedItem> {
        let all = self.provider.priorities(self.board_id()).await?;
        pick(&all, wanted, "priority", |p| (&p.id, &p.name)).cloned()
    }

    async fn values(
        &self,
        known: &[CardField],
        given: &Map<String, Value>,
    ) -> Result<CardFieldValues> {
        let mut values = CardFieldValues::new();
        for (name, value) in given {
            let field = known.iter().find(|f| f.id == *name || same(&f.name, name));
            let id = field.map_or(name, |f| &f.id).clone();
            values.insert(id, self.value(field, name, value).await?);
        }
        Ok(values)
    }

    async fn value(
        &self,
        field: Option<&CardField>,
        name: &str,
        value: &Value,
    ) -> Result<CardFieldValue> {
        use CardFieldKind as K;
        let wrong = || Error::invalid(format!("the value of the field {name} is not of its kind"));
        let written = || match value {
            Value::String(s) => Ok(s.clone()),
            Value::Number(n) => Ok(n.to_string()),
            Value::Bool(b) => Ok(b.to_string()),
            _ => Err(wrong()),
        };
        let Some(field) = field else {
            // The connector knows the kind.
            return Ok(match value.as_f64() {
                Some(value) => CardFieldValue::Number { value },
                None => CardFieldValue::Text { value: written()? },
            });
        };
        let option = |wanted: &str| {
            pick(&field.options, wanted, "option", |o| (&o.id, &o.name)).map(|o| o.id.clone())
        };
        Ok(match field.kind {
            K::Text | K::LongText => CardFieldValue::Text { value: written()? },
            K::Number => CardFieldValue::Number {
                value: written()?.parse().map_err(|_| wrong())?,
            },
            K::Date => CardFieldValue::Date {
                value: date(&written()?)?,
            },
            K::Option => CardFieldValue::Option {
                id: option(&written()?)?,
            },
            K::Options => {
                let many = value.as_array().cloned();
                let many = many.unwrap_or_else(|| vec![value.clone()]);
                let ids = many.iter().map(|v| option(v.as_str().ok_or_else(wrong)?));
                CardFieldValue::Options {
                    ids: ids.collect::<Result<_>>()?,
                }
            }
            K::User => CardFieldValue::User {
                id: self.person(&written()?).await?.0,
            },
            K::Unsupported => {
                return Err(Error::invalid(format!(
                    "the field {name} can only be filled in in the tool"
                )));
            }
        })
    }

    pub async fn read_board(&self, a: &ReadBoard) -> Result<Value> {
        let board = self.board().await?;
        let scope = match &a.sprint {
            None => CardScope::Board,
            Some(wanted) => match Self::sprint(&board, wanted)? {
                Some(sprint_id) => CardScope::Sprint { sprint_id },
                None => CardScope::Backlog,
            },
        };
        let column = match &a.column {
            Some(wanted) => Some(Self::target(&board, wanted, None, None)?.column_id),
            None => None,
        };
        let me = if a.mine {
            Some(self.provider.owner().await?.id)
        } else {
            None
        };
        let page = self.provider.cards(self.board_id(), &scope).await?;
        let text = a.text.as_deref().unwrap_or("").trim().to_lowercase();
        let cards: Vec<_> = page
            .cards
            .iter()
            .filter(|c| column.is_none() || c.column_id == column)
            .filter(|c| {
                me.as_ref()
                    .is_none_or(|me| c.assignees.iter().any(|p| p.id == *me))
            })
            .filter(|c| {
                let labels = c.labels.iter().map(|l| l.name.as_str());
                let all = [c.key.as_str(), c.title.as_str()].into_iter().chain(labels);
                text.is_empty() || all.into_iter().any(|t| t.to_lowercase().contains(&text))
            })
            .collect();
        let columns: Vec<_> = board
            .columns
            .iter()
            .map(|c| {
                let statuses = names(c.statuses.iter().map(|s| s.name.as_str()));
                let statuses = if c.statuses.len() > 1 {
                    statuses
                } else {
                    Vec::new()
                };
                compact(json!({ "name": c.name, "statuses": statuses, "max": c.max }))
            })
            .collect();
        let sprints = board.sprints.iter();
        let sprints: Vec<_> = sprints
            .map(|s| json!({ "name": s.name, "id": s.id, "state": s.state }))
            .collect();
        let listed = cards.iter().take(MAX_LISTED);
        Ok(json!({
            "board": board.info.name,
            "tool": self.tool,
            "columns": columns,
            "lanes": names(board.lanes.iter().map(|l| l.name.as_str())),
            "sprints": sprints,
            "total": cards.len(),
            "notAllRead": page.truncated,
            "cards": listed.map(|c| brief(c, &board)).collect::<Vec<_>>(),
        }))
    }

    pub async fn read_card(&self, wanted: &str) -> Result<Value> {
        let (board, card) = futures::try_join!(self.board(), self.card(wanted))?;
        let mut out = brief(&card.summary, &board);
        let person = |p: &BoardUser| compact(json!({ "name": p.name, "mention": p.mention }));
        let more = compact(json!({
            "description": cut(&card.description.markdown, MAX_TEXT),
            "assignees": card.summary.assignees.iter().map(person).collect::<Vec<_>>(),
            "reporter": card.reporter.as_ref().map(person),
            "comments": card.comments.iter().map(|c| json!({
                "author": person(&c.author), "atMs": c.created_ms, "text": cut(&c.text.markdown, MAX_COMMENT),
            })).collect::<Vec<_>>(),
            "olderComments": card.more_comments,
            "checklists": card.checklists.iter().map(|l| json!({
                "name": l.name,
                "items": l.items.iter().map(|i| json!({ "name": i.name, "done": i.done })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "children": card.children.iter().map(|c| json!({
                "key": c.key, "title": c.title, "status": c.status.name,
            })).collect::<Vec<_>>(),
            "attachments": names(card.attachments.iter().map(|a| a.name.as_str())),
        }));
        if let (Some(out), Value::Object(more)) = (out.as_object_mut(), more) {
            out.extend(more);
        }
        Ok(out)
    }

    pub async fn comment(&self, a: &Comment) -> Result<Prepared> {
        if a.text.trim().is_empty() {
            return Err(Error::invalid("the comment is empty"));
        }
        let card = self.card(&a.card).await?.summary;
        Ok(Prepared {
            detail: format!("{}\n\n{}", header(&card), a.text),
            action: Action::Comment(card.id, a.text.clone()),
        })
    }

    pub async fn change_place(&self, a: &Move) -> Result<Prepared> {
        let (board, card) = futures::try_join!(self.board(), self.card(&a.card))?;
        let card = card.summary;
        let (status, lane) = (a.status.as_deref(), a.lane.as_deref());
        let mut request = MoveRequest {
            card_id: card.id.clone(),
            target: Self::target(&board, &a.column, status, lane)?,
            allow_done: a.through_done,
            ..MoveRequest::default()
        };
        let plan = self.provider.plan(self.board_id(), &request).await?;
        if let Some(next) = &a.next {
            let next = pick(&plan.options, next, "next step", |t| (&t.id, &t.name))?;
            request.next_id = Some(next.id.clone());
        } else if !plan.complete && plan.steps.is_empty() {
            let options = plan.options.iter().map(step).collect::<Vec<_>>();
            return Err(Error::invalid(format!(
                "the way to the column is not known. Nothing was changed. Call it again with `next` set to one of these steps: {}",
                Value::Array(options)
            )));
        }
        if plan.through_done && !a.through_done {
            return Err(Error::invalid(format!(
                "the way to the column goes through a status that means done ({}). Nothing was changed. Ask the user, and call it again with `throughDone`",
                names(plan.steps.iter().map(|s| s.to.name.as_str())).join(" → ")
            )));
        }
        let known: Vec<_> = plan
            .steps
            .iter()
            .chain(&plan.options)
            .flat_map(|t| t.fields.clone())
            .collect();
        request.fields = self.values(&known, &a.fields).await?;
        let card_type = card.card_type.as_ref().map_or("", |t| &t.id);
        self.provider
            .accepts(self.board_id(), card_type, &request.fields)
            .await?;

        let mut detail = header(&card);
        let mut line = |name: &str, value: &str| {
            let _ = write!(detail, "\n{}: {}", one_line(name), one_line(value));
        };
        let name_of = |id: Option<&String>| {
            let found = board.columns.iter().find(|c| Some(&c.id) == id);
            found.map_or(card.status.name.as_str(), |c| c.name.as_str())
        };
        let to = name_of(Some(&request.target.column_id));
        line(
            "column",
            &format!("{} → {to}", name_of(card.column_id.as_ref())),
        );
        if !plan.steps.is_empty() {
            let steps = plan.steps.iter().map(|s| s.to.name.as_str());
            let way = std::iter::once(card.status.name.as_str()).chain(steps);
            line("steps", &names(way).join(" → "));
        }
        for (name, value) in [
            ("status", status),
            ("lane", lane),
            ("next", a.next.as_deref()),
        ] {
            if let Some(value) = value {
                line(name, value);
            }
        }
        for (name, value) in &a.fields {
            line(name, &value.to_string());
        }
        Ok(Prepared {
            detail,
            action: Action::Move(Box::new(request)),
        })
    }

    pub async fn create(&self, a: &Create) -> Result<Prepared> {
        let title = one_line(&a.title);
        if title.is_empty() {
            return Err(Error::invalid("the card has no title"));
        }
        let id = self.board_id();
        let (board, types) = futures::try_join!(self.board(), self.provider.card_types(id))?;
        let target = Self::target(&board, &a.column, a.status.as_deref(), a.lane.as_deref())?;
        let kind = self.card_type(&types, a)?;
        let (project_id, type_id) = (kind.project.id.clone(), kind.card_type.id.clone());
        let known = self.provider.new_card_fields(&project_id, &type_id).await?;
        let fields = self.values(&known, &a.fields).await?;
        self.provider.accepts(id, &type_id, &fields).await?;
        let missing: Vec<_> = known
            .iter()
            .filter(|f| f.required && !fields.contains_key(&f.id))
            .map(field)
            .collect();
        if !missing.is_empty() {
            return Err(Error::invalid(format!(
                "the card was not created: this type requires fields. Ask the user for the values and call it again with `fields`: {}",
                Value::Array(missing)
            )));
        }
        let sprint_id = match &a.sprint {
            Some(wanted) => Self::sprint(&board, wanted)?,
            // The same as the form: the last one chosen, or the active one.
            None => {
                let last = self.link.last_sprint_id.as_ref();
                let mut all = board.sprints.iter();
                let kept = all.clone().find(|s| Some(&s.id) == last);
                kept.or_else(|| all.find(|s| s.state == SprintState::Active))
                    .map(|s| s.id.clone())
            }
        };
        let people = self.people(&a.assignees).await?;
        let labels = self.labels(&a.labels).await?;
        let priority = match &a.priority {
            Some(wanted) => Some(self.priority(wanted).await?),
            None => None,
        };
        let due = a.due.as_deref().filter(|d| !d.trim().is_empty());
        let due = due.map(date).transpose()?;

        let mut detail = title.clone();
        let mut line = |name: &str, value: &str| {
            if !value.is_empty() {
                let _ = write!(detail, "\n{}: {}", one_line(name), one_line(value));
            }
        };
        let joined =
            |all: &[(String, String)]| names(all.iter().map(|(_, n)| n.as_str())).join(", ");
        line("project", &kind.project.name);
        line("type", &kind.card_type.name);
        let column = board.columns.iter().find(|c| c.id == target.column_id);
        line("column", column.map_or("", |c| &c.name));
        line("status", a.status.as_deref().unwrap_or(""));
        line("lane", a.lane.as_deref().unwrap_or(""));
        if !board.sprints.is_empty() {
            let sprint = board
                .sprints
                .iter()
                .find(|s| Some(&s.id) == sprint_id.as_ref());
            line("sprint", sprint.map_or("backlog", |s| &s.name));
        }
        line("assignees", &joined(&people));
        line("labels", &joined(&labels));
        line("priority", priority.as_ref().map_or("", |p| &p.name));
        line("due", due.as_deref().unwrap_or(""));
        for (name, value) in &a.fields {
            line(name, &value.to_string());
        }
        if !a.description.trim().is_empty() {
            let _ = write!(detail, "\n\n{}", a.description);
        }
        let ids = |all: Vec<(String, String)>| all.into_iter().map(|(id, _)| id).collect();
        Ok(Prepared {
            detail,
            action: Action::Create(Box::new(NewCard {
                project_id,
                type_id,
                title,
                description: a.description.clone(),
                assignee_ids: ids(people),
                label_ids: ids(labels),
                priority_id: priority.map(|p| p.id),
                due,
                sprint_id,
                target,
                fields,
                allow_done: a.through_done,
            })),
        })
    }

    /// Without a choice, the last one used on the board.
    fn card_type<'a>(&self, types: &'a [CardTypeInfo], a: &Create) -> Result<&'a CardTypeInfo> {
        let mut types: Vec<_> = types.iter().collect();
        if let Some(wanted) = &a.project {
            let project =
                |t: &&CardTypeInfo| t.project.id == wanted.trim() || same(&t.project.name, wanted);
            types.retain(project);
        }
        let last = |t: &&&CardTypeInfo| {
            Some(&t.project.id) == self.link.last_project_id.as_ref()
                && (a.card_type.is_some()
                    || Some(&t.card_type.id) == self.link.last_type_id.as_ref())
        };
        if let Some(wanted) = &a.card_type {
            let names: Vec<_> = types.iter().map(|t| t.card_type.name.clone()).collect();
            types.retain(|t| t.card_type.id == wanted.trim() || same(&t.card_type.name, wanted));
            if types.is_empty() {
                return Err(Error::invalid(format!(
                    "there is no type {wanted:?}. There are: {}",
                    names.join(", ")
                )));
            }
        }
        types
            .iter()
            .find(last)
            .or(types.first())
            .copied()
            .ok_or_else(|| Error::invalid("this account cannot create cards on this board"))
    }

    pub async fn edit(&self, a: &Edit) -> Result<Prepared> {
        let (board, whole) = futures::try_join!(self.board(), self.card(&a.card))?;
        let card = &whole.summary;
        let mut detail = header(card);
        let mut changes = Vec::new();
        let mut add = |name: &'static str, shown: &str, change: CardChange| {
            // The description is the last one, and the only one with lines of its own.
            let shown = match change {
                CardChange::Description { .. } => shown.to_owned(),
                _ => one_line(shown),
            };
            let _ = write!(detail, "\n{name}: {shown}");
            changes.push((name, change));
        };
        if let Some(title) = &a.title {
            let value = one_line(title);
            if value.is_empty() {
                return Err(Error::invalid("the card has no title"));
            }
            add("title", &value.clone(), CardChange::Title { value });
        }
        if let Some(wanted) = &a.assignees {
            let before = card
                .assignees
                .iter()
                .map(|p| (p.id.clone(), p.name.clone()));
            let after = self.people(wanted).await?;
            let (shown, [new, old]) = difference(&before.collect::<Vec<_>>(), &after);
            if !shown.is_empty() {
                let change = CardChange::Assignees {
                    add: new,
                    remove: old,
                };
                add("assignees", &shown, change);
            }
        }
        if let Some(wanted) = &a.labels {
            let before = card.labels.iter().map(|l| (l.id.clone(), l.name.clone()));
            let after = self.labels(wanted).await?;
            let (shown, [new, old]) = difference(&before.collect::<Vec<_>>(), &after);
            if !shown.is_empty() {
                let change = CardChange::Labels {
                    add: new,
                    remove: old,
                };
                add("labels", &shown, change);
            }
        }
        if let Some(wanted) = &a.priority {
            let NamedItem { id, name } = self.priority(wanted).await?;
            add("priority", &name, CardChange::Priority { id });
        }
        if let Some(due) = &a.due {
            let day = Some(due.trim()).filter(|d| !d.is_empty());
            let date = day.map(date).transpose()?;
            let shown = date.clone().unwrap_or_else(|| "none".into());
            add("due", &shown, CardChange::Due { date });
        }
        if let Some(on) = a.flagged {
            add("flagged", &on.to_string(), CardChange::Flag { on });
        }
        if let Some(wanted) = &a.sprint {
            let id = Self::sprint(&board, wanted)?;
            let found = board.sprints.iter().find(|s| Some(&s.id) == id.as_ref());
            let shown = found.map_or("backlog", |s| &s.name);
            add("sprint", shown, CardChange::Sprint { id });
        }
        if let Some(markdown) = &a.description {
            if !whole.description.editable {
                return Err(Error::invalid(
                    "the description has formatting that would be lost here: it can only be changed in the tool",
                ));
            }
            let change = CardChange::Description {
                markdown: markdown.clone(),
                before: whole.description.markdown.clone(),
            };
            add("description", &format!("\n{markdown}"), change);
        }
        if changes.is_empty() {
            return Err(Error::invalid("there is nothing to change in the card"));
        }
        Ok(Prepared {
            detail,
            action: Action::Edit(card.id.clone(), changes),
        })
    }

    /// Sends what was prepared.
    pub async fn run(&self, prepared: Prepared) -> Result<Value> {
        let id = self.board_id();
        match prepared.action {
            Action::Comment(card, text) => {
                self.provider.comment(&card, &text).await?;
                Ok(json!({ "commented": true }))
            }
            Action::Move(request) => {
                let result = self.provider.move_card(id, &request).await?;
                let board = self.board().await.unwrap_or_default();
                Ok(compact(json!({
                    "moved": result.stop.is_none(),
                    "card": result.card.map(|c| brief(&c, &board)),
                    "steps": result.steps.iter().map(|s| &s.to.name).collect::<Vec<_>>(),
                    "stopped": result.stop.as_ref().map(stopped),
                })))
            }
            Action::Create(card) => {
                let result = self.provider.create(id, &card).await.map_err(|e| {
                    if matches!(e.code, ErrorCode::Timeout | ErrorCode::Network) {
                        let message = format!(
                            "{}. The card may have been created: look for it on the board before trying again",
                            e.message
                        );
                        return Error::new(e.code, message);
                    }
                    e
                })?;
                let board = self.board().await.unwrap_or_default();
                Ok(compact(json!({
                    "created": brief(&result.card, &board),
                    "sprintError": result.sprint_error.map(|e| e.message),
                    "stopped": result.stop.as_ref().map(stopped),
                })))
            }
            Action::Edit(card, changes) => {
                let mut done: Vec<&str> = Vec::new();
                for (name, change) in changes {
                    if let Err(e) = self.provider.edit(id, &card, &change).await {
                        if done.is_empty() {
                            return Err(e);
                        }
                        let message = format!(
                            "{name} was not changed: {}. Already changed: {}",
                            e.message,
                            done.join(", ")
                        );
                        return Err(Error::new(e.code, message));
                    }
                    done.push(name);
                }
                Ok(json!({ "changed": done }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Activity, Found, NewFile};
    use async_trait::async_trait;
    use std::sync::Mutex;

    /// A Jira board with one card, which keeps what is sent to it.
    #[derive(Default)]
    struct Fake {
        plan: MovePlan,
        fields: Vec<CardField>,
        stop: Option<MoveStop>,
        refuses: Option<&'static str>,
        sent: Mutex<Vec<String>>,
    }

    fn status(name: &str) -> CardStatus {
        CardStatus {
            id: name.to_lowercase(),
            name: name.into(),
            ..CardStatus::default()
        }
    }

    fn named(id: &str, name: &str) -> NamedItem {
        NamedItem {
            id: id.into(),
            name: name.into(),
        }
    }

    fn person(id: &str, name: &str) -> BoardUser {
        BoardUser {
            id: id.into(),
            name: name.into(),
            ..BoardUser::default()
        }
    }

    fn to(id: &str, name: &str) -> CardTransition {
        CardTransition {
            id: id.into(),
            name: format!("Go to {name}"),
            to: status(name),
            fields: Vec::new(),
        }
    }

    fn summary() -> CardSummary {
        CardSummary {
            id: "10".into(),
            key: "AB-1".into(),
            title: "Pay".into(),
            column_id: Some("c1".into()),
            status: status("To do"),
            assignees: vec![person("u2", "Bea")],
            labels: vec![CardLabel {
                id: "web".into(),
                name: "web".into(),
                color: None,
            }],
            ..CardSummary::default()
        }
    }

    impl Fake {
        fn note(&self, what: String) {
            self.sent.lock().unwrap().push(what);
        }
        fn sent(&self) -> Vec<String> {
            self.sent.lock().unwrap().clone()
        }
    }

    fn unused<T>() -> Result<T> {
        Err(Error::internal("not used here"))
    }

    #[async_trait]
    impl BoardProvider for Fake {
        async fn me(&self) -> Result<BoardUser> {
            unused()
        }
        async fn owner(&self) -> Result<BoardUser> {
            Ok(person("u1", "Ana"))
        }
        async fn boards(&self) -> Result<Vec<BoardInfo>> {
            unused()
        }
        async fn board(&self, _: &str) -> Result<Board> {
            let column = |id: &str, name: &str, statuses: &[&str]| BoardColumn {
                id: id.into(),
                name: name.into(),
                statuses: statuses.iter().map(|s| status(s)).collect(),
                ..BoardColumn::default()
            };
            let sprint = |id: &str, name: &str, state| Sprint {
                id: id.into(),
                name: name.into(),
                state,
                ..Sprint::default()
            };
            Ok(Board {
                columns: vec![
                    column("c1", "To do", &["To do"]),
                    column("c2", "Doing", &["Doing", "Review"]),
                ],
                sprints: vec![
                    sprint("s1", "One", SprintState::Active),
                    sprint("s2", "Two", SprintState::Future),
                ],
                ..Board::default()
            })
        }
        async fn cards(&self, _: &str, scope: &CardScope) -> Result<CardPage> {
            self.note(format!("read {scope:?}"));
            Ok(CardPage {
                cards: vec![summary()],
                truncated: false,
            })
        }
        async fn card(&self, _: &str, _: &str) -> Result<Card> {
            Ok(Card {
                summary: summary(),
                description: CardText {
                    markdown: "before".into(),
                    editable: true,
                },
                ..Card::default()
            })
        }
        async fn plan(&self, _: &str, _: &MoveRequest) -> Result<MovePlan> {
            Ok(self.plan.clone())
        }
        async fn move_card(&self, _: &str, r: &MoveRequest) -> Result<MoveResult> {
            self.note(format!(
                "move {} {} {:?} {:?} {}",
                r.card_id, r.target.column_id, r.next_id, r.fields, r.allow_done
            ));
            Ok(MoveResult {
                card: Some(summary()),
                stop: self.stop.clone(),
                ..MoveResult::default()
            })
        }
        async fn edit(&self, _: &str, _: &str, change: &CardChange) -> Result<CardSummary> {
            let said = format!("{change:?}");
            if self.refuses.is_some_and(|r| said.starts_with(r)) {
                return Err(Error::new(ErrorCode::PermissionDenied, "refused"));
            }
            self.note(said);
            Ok(summary())
        }
        async fn comment(&self, card: &str, text: &str) -> Result<CardComment> {
            self.note(format!("comment {card} {text}"));
            Ok(CardComment::default())
        }
        async fn history(&self, _: &str, _: &str) -> Result<CardHistory> {
            unused()
        }
        async fn attach(&self, _: &str, _: &str, _: NewFile<'_>) -> Result<CardAttachment> {
            unused()
        }
        async fn attachment(&self, _: &str, _: &str, _: &str) -> Result<Vec<u8>> {
            unused()
        }
        async fn mine(&self) -> Result<Found> {
            unused()
        }
        async fn find(&self, _: &str) -> Result<Vec<FoundCard>> {
            unused()
        }
        async fn mentions(&self) -> Result<Vec<FoundCard>> {
            unused()
        }
        async fn activity(&self, _: &FoundCard) -> Result<Activity> {
            unused()
        }
        async fn holds(&self, board: &str, card: &str) -> Result<bool> {
            Ok(board == "7" && matches!(card, "AB-1" | "10"))
        }
        async fn locate(&self, _: &str, _: &[String]) -> Result<String> {
            unused()
        }
        async fn card_types(&self, _: &str) -> Result<Vec<CardTypeInfo>> {
            let all = [("1", "Task"), ("2", "Bug")];
            Ok(all
                .map(|(id, name)| CardTypeInfo {
                    project: named("p", "Shop"),
                    card_type: named(id, name),
                })
                .into())
        }
        async fn new_card_fields(&self, _: &str, _: &str) -> Result<Vec<CardField>> {
            Ok(self.fields.clone())
        }
        async fn accepts(&self, _: &str, _: &str, values: &CardFieldValues) -> Result<()> {
            match values.contains_key("System.State") {
                true => Err(Error::invalid("not here")),
                false => Ok(()),
            }
        }
        async fn create(&self, _: &str, card: &NewCard) -> Result<CreateResult> {
            if self.refuses == Some("create") {
                return Err(Error::new(ErrorCode::Timeout, "no answer"));
            }
            self.note(serde_json::to_string(card)?);
            Ok(CreateResult {
                card: summary(),
                stop: self.stop.clone(),
                ..CreateResult::default()
            })
        }
        async fn people(&self, _: &str, text: &str) -> Result<Vec<BoardUser>> {
            let mut all = vec![person("u2", "Bea"), person("u3", "Caio")];
            all.retain(|p| p.name.to_lowercase().contains(&text.to_lowercase()));
            Ok(all)
        }
        async fn labels(&self, _: &str, _: &str) -> Result<Vec<CardLabel>> {
            Ok(Vec::new())
        }
        async fn priorities(&self, _: &str) -> Result<Vec<NamedItem>> {
            Ok(vec![named("1", "High")])
        }
    }

    fn link(last: Option<&str>) -> BoardLink {
        BoardLink {
            board_id: "7".into(),
            last_sprint_id: last.map(Into::into),
            last_type_id: Some("2".into()),
            last_project_id: Some("p".into()),
            ..BoardLink::default()
        }
    }

    fn desk<'a>(fake: &'a Fake, link: &'a BoardLink) -> Desk<'a> {
        Desk {
            provider: fake,
            tool: BoardTool::Jira,
            link,
        }
    }

    fn arguments<T: serde::de::DeserializeOwned>(value: Value) -> T {
        serde_json::from_value(value).unwrap()
    }

    fn refused(result: Result<Prepared>) -> String {
        match result {
            Ok(prepared) => panic!("prepared: {}", prepared.detail),
            Err(e) => e.message,
        }
    }

    #[tokio::test]
    async fn reads_what_was_asked_of_a_board() {
        let (fake, link) = (Fake::default(), link(None));
        let desk = desk(&fake, &link);
        let read = async |a: Value| desk.read_board(&arguments(a)).await.unwrap();
        let all = read(json!({ "board": "x", "column": "to DO", "text": "WEB" })).await;
        assert_eq!(all["cards"][0]["column"], "To do");
        assert_eq!(all["cards"][0]["key"], "AB-1");
        assert_eq!(all["cards"][0].get("due"), None);
        assert_eq!(all["columns"][1]["statuses"], json!(["Doing", "Review"]));
        assert_eq!(read(json!({ "mine": true })).await["total"], 0);
        read(json!({ "sprint": "two" })).await;
        read(json!({ "sprint": "Backlog" })).await;
        let sent = fake.sent();
        assert!(sent[2].contains("s2") && sent[3].contains("Backlog"));
        let wrong = desk
            .read_board(&arguments(json!({ "sprint": "Nine" })))
            .await;
        assert!(wrong.unwrap_err().message.contains("One, Two"));
    }

    #[tokio::test]
    async fn a_card_of_another_board_does_not_exist() {
        let (fake, link) = (Fake::default(), link(None));
        let desk = desk(&fake, &link);
        assert_eq!(
            desk.read_card("AB-1").await.unwrap()["description"],
            "before"
        );
        for card in ["ZZ-9", "", "#"] {
            let error = desk.read_card(card).await.unwrap_err();
            assert_eq!(error.code, ErrorCode::NotFound);
            let a = json!({ "card": card, "text": "hi", "column": "Doing", "title": "x" });
            for result in [
                desk.comment(&arguments(a.clone())).await,
                desk.change_place(&arguments(a.clone())).await,
                desk.edit(&arguments(a.clone())).await,
            ] {
                assert!(refused(result).contains("on this board"));
            }
        }
        assert!(fake.sent().is_empty());
    }

    #[tokio::test]
    async fn trello_finds_a_card_by_its_number() {
        let (fake, link) = (Fake::default(), link(None));
        let mut desk = desk(&fake, &link);
        desk.tool = BoardTool::Trello;
        assert!(desk.read_card("#12").await.is_err());
        assert_eq!(fake.sent(), ["read Board"]);
        // Labels are of the board there: one that does not exist is not made up.
        let edit = json!({ "card": "10", "labels": ["new"] });
        assert!(refused(desk.edit(&arguments(edit)).await).contains("label"));
    }

    #[tokio::test]
    async fn a_move_says_the_steps_before_it_is_sent() {
        let mut fake = Fake {
            plan: MovePlan {
                steps: vec![to("5", "Ready"), to("6", "Doing")],
                complete: true,
                through_done: true,
                ..MovePlan::default()
            },
            ..Fake::default()
        };
        let link = link(None);
        let mut a = json!({ "card": "AB-1", "column": "doing", "status": "Review" });
        let error = refused(desk(&fake, &link).change_place(&arguments(a.clone())).await);
        assert!(error.contains("Ready → Doing") && error.contains("throughDone"));
        a["throughDone"] = true.into();
        let prepared = desk(&fake, &link).change_place(&arguments(a.clone())).await;
        let prepared = prepared.unwrap();
        assert_eq!(
            prepared.detail,
            "AB-1 Pay\ncolumn: To do → Doing\nsteps: To do → Ready → Doing\nstatus: Review"
        );
        assert!(fake.sent().is_empty());
        let done = desk(&fake, &link).run(prepared).await.unwrap();
        assert_eq!(done["moved"], true);
        assert_eq!(fake.sent(), ["move 10 c2 None {} true"]);

        // Without a known way, the agent chooses the next step.
        fake.plan = MovePlan {
            options: vec![to("8", "Paused")],
            ..MovePlan::default()
        };
        fake.stop = Some(MoveStop::ConfirmDone {
            status: status("Done"),
        });
        let error = refused(desk(&fake, &link).change_place(&arguments(a.clone())).await);
        assert!(error.contains("Go to Paused"), "{error}");
        a["next"] = "go to paused".into();
        a["fields"] = json!({ "points": 3 });
        let prepared = desk(&fake, &link)
            .change_place(&arguments(a))
            .await
            .unwrap();
        assert!(prepared.detail.ends_with("next: go to paused\npoints: 3"));
        let done = desk(&fake, &link).run(prepared).await.unwrap();
        assert_eq!(done["stopped"]["status"], "Done");
        assert!(fake.sent()[1].contains("Some(\"8\")"));
    }

    #[tokio::test]
    async fn a_new_card_goes_to_the_last_sprint_and_type() {
        let fake = Fake {
            fields: vec![CardField {
                id: "cf1".into(),
                name: "Team".into(),
                kind: CardFieldKind::Option,
                required: true,
                options: vec![named("o1", "Red"), named("o2", "Blue")],
            }],
            ..Fake::default()
        };
        let known = link(Some("s2"));
        let mut a = json!({ "title": " Pay ", "column": "Doing", "assignees": ["me", "caio"],
            "labels": ["new"], "priority": "high", "due": "2027-01-05", "description": "Text" });
        let error = refused(desk(&fake, &known).create(&arguments(a.clone())).await);
        assert!(error.contains("Team") && error.contains("Blue"), "{error}");
        a["fields"] = json!({ "team": "blue" });
        let prepared = desk(&fake, &known)
            .create(&arguments(a.clone()))
            .await
            .unwrap();
        assert_eq!(
            prepared.detail,
            "Pay\nproject: Shop\ntype: Bug\ncolumn: Doing\nsprint: Two\nassignees: Ana, Caio\nlabels: new\npriority: High\ndue: 2027-01-05\nteam: \"blue\"\n\nText"
        );
        desk(&fake, &known).run(prepared).await.unwrap();
        let sent: NewCard = serde_json::from_str(&fake.sent()[0]).unwrap();
        assert_eq!(
            (sent.type_id.as_str(), sent.assignee_ids),
            ("2", vec!["u1".into(), "u3".into()])
        );
        assert_eq!(sent.sprint_id.as_deref(), Some("s2"));
        assert_eq!(
            sent.fields["cf1"],
            CardFieldValue::Option { id: "o2".into() }
        );

        // The last sprint was closed: the active one.
        let old = link(Some("s0"));
        let sprint = async |a: &Value| {
            let prepared = desk(&fake, &old).create(&arguments(a.clone())).await;
            let detail = prepared.unwrap().detail;
            detail
                .lines()
                .find(|l| l.starts_with("sprint"))
                .unwrap()
                .to_owned()
        };
        assert_eq!(sprint(&a).await, "sprint: One");
        a["sprint"] = "backlog".into();
        assert_eq!(sprint(&a).await, "sprint: backlog");
        a["type"] = "Epic".into();
        assert!(
            refused(desk(&fake, &old).create(&arguments(a.clone())).await).contains("Task, Bug")
        );
        a["type"] = "task".into();
        a["due"] = "tomorrow".into();
        assert!(refused(desk(&fake, &old).create(&arguments(a)).await).contains("YYYY-MM-DD"));
    }

    #[tokio::test]
    async fn a_lost_answer_does_not_invite_a_second_card() {
        let fake = Fake {
            refuses: Some("create"),
            ..Fake::default()
        };
        let link = link(None);
        let desk = desk(&fake, &link);
        let a = arguments(json!({ "title": "Pay", "column": "To do" }));
        let prepared = desk.create(&a).await.unwrap();
        let error = desk.run(prepared).await.unwrap_err();
        assert!(error.message.contains("may have been created"));
    }

    #[tokio::test]
    async fn an_edit_sends_only_the_difference() {
        let mut fake = Fake::default();
        let link = link(None);
        let a = json!({ "card": "10", "title": "Pay now", "assignees": ["Caio"], "labels": ["web", "new"],
            "due": "", "flagged": true, "sprint": "backlog", "description": "after" });
        let prepared = desk(&fake, &link)
            .edit(&arguments(a.clone()))
            .await
            .unwrap();
        assert_eq!(
            prepared.detail,
            "AB-1 Pay\ntitle: Pay now\nassignees: +Caio, -Bea\nlabels: +new\ndue: none\nflagged: true\nsprint: backlog\ndescription: \nafter"
        );
        let done = desk(&fake, &link).run(prepared).await.unwrap();
        assert_eq!(done["changed"].as_array().unwrap().len(), 7);
        assert!(fake.sent().iter().any(|s| s.contains("before: \"before\"")));

        let nothing = json!({ "card": "10", "assignees": ["Bea"], "labels": ["WEB"] });
        // The label is not found by the search, but it is another one only for Jira.
        let prepared = desk(&fake, &link).edit(&arguments(nothing)).await.unwrap();
        assert_eq!(prepared.detail, "AB-1 Pay\nlabels: +WEB, -web");
        let nothing = json!({ "card": "10", "assignees": ["Bea"] });
        assert!(refused(desk(&fake, &link).edit(&arguments(nothing)).await).contains("nothing"));

        fake.refuses = Some("Labels");
        let prepared = desk(&fake, &link).edit(&arguments(a)).await.unwrap();
        let error = desk(&fake, &link).run(prepared).await.unwrap_err();
        assert!(error.message.contains("Already changed: title, assignees"));
    }

    #[tokio::test]
    async fn what_the_connector_refuses_is_never_shown_for_approval() {
        let fake = Fake {
            plan: MovePlan {
                complete: true,
                ..MovePlan::default()
            },
            ..Fake::default()
        };
        let link = link(None);
        let a = json!({ "card": "10", "title": "x", "column": "Doing", "fields": { "System.State": "Closed" } });
        let desk = desk(&fake, &link);
        assert_eq!(
            refused(desk.create(&arguments(a.clone())).await),
            "not here"
        );
        assert_eq!(refused(desk.change_place(&arguments(a)).await), "not here");
        assert!(fake.sent().is_empty());
    }

    #[tokio::test]
    async fn no_value_looks_like_another_line() {
        let fake = Fake {
            plan: MovePlan {
                complete: true,
                ..MovePlan::default()
            },
            ..Fake::default()
        };
        let link = link(None);
        let desk = desk(&fake, &link);
        let title = "Pay\r\ncolumn: To do\u{2028}x\u{0}";
        let a = json!({ "card": "10", "title": title, "column": "Doing", "labels": ["a\nsprint: One"],
            "fields": { "x\nlane: y": "1\n2" } });
        let new = desk.create(&arguments(a.clone())).await.unwrap();
        assert_eq!(new.detail.lines().count(), 7, "{}", new.detail);
        assert!(new.detail.starts_with("Pay  column: To do x\n"));
        desk.run(new).await.unwrap();
        let sent: NewCard = serde_json::from_str(&fake.sent()[0]).unwrap();
        assert_eq!(sent.title, "Pay  column: To do x");
        let edit = desk.edit(&arguments(a.clone())).await.unwrap();
        assert_eq!(edit.detail.lines().count(), 3, "{}", edit.detail);
        let moved = desk.change_place(&arguments(a)).await.unwrap();
        assert_eq!(moved.detail.lines().count(), 3, "{}", moved.detail);
    }
}
