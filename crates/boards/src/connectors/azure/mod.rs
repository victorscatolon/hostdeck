//! Azure DevOps Services. The columns are of the board of a team, and each one stands for a state that
//! depends on the type of the card. The tool itself accepts going from any column to any other.
mod parse;
#[cfg(test)]
mod tests;

use super::day;
use crate::adf::html;
use crate::provider::{AccountConfig, Activity, BoardProvider, Found, MAX_FILE, NewFile, there};
use async_trait::async_trait;
use futures::StreamExt;
use hostdeck_client::{Answer, Auth, Http, HttpOptions, segment};
use hostdeck_core::boards::*;
use hostdeck_core::{Error, ErrorCode, Result};
use http::header::CONTENT_TYPE;
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use jiff::tz::TimeZone;
use parse::{
    AREA, ASSIGNED, CHANGED, DESCRIPTION, DUE, ITERATION, Layout, PRIORITY, STATE, STEPS, Set,
    TAGS, TITLE, TYPE, list, text,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const VERSION: (&str, &str) = ("api-version", "7.1");
const TEAMS_VERSION: (&str, &str) = ("api-version", "7.1-preview.3");
const COMMENTS_VERSION: (&str, &str) = ("api-version", "7.1-preview.4");
const PREVIEW: (&str, &str) = ("api-version", "7.1-preview.1");
const JSON: &str = "application/json";
const PATCH: &str = "application/json-patch+json";
const MAX_TEAMS: &str = "200";
const MAX_CARDS: usize = 1000;
/// The most the tool reads at once.
const BATCH: usize = 200;
const COMMENTS: &str = "50";
const MAX_MINE: usize = 200;
const MAX_FOUND: usize = 20;
const PARALLEL: usize = 6;
/// The last column keeps everything ever finished, and the site also hides what is old.
const DONE_DAYS: u32 = 30;
/// Distance to the last card when there is no other to stay between.
const RANK_STEP: f64 = 1000.0;
const PROJECT: &str = "System.TeamProject";
/// What the app fills in by itself, or the tool does.
const OWN: [&str; 11] = [
    TITLE,
    TYPE,
    STATE,
    AREA,
    ITERATION,
    TAGS,
    PRIORITY,
    "System.Reason",
    "System.AreaId",
    "System.IterationId",
    "System.TeamProject",
];

type TypeFields = HashMap<(String, String), Arc<Vec<Value>>>;

pub struct Azure {
    http: Http,
    base: String,
    blocked_label: String,
    me: Mutex<Option<BoardUser>>,
    layouts: Mutex<HashMap<String, Arc<Layout>>>,
    /// Fields of each project, by reference name.
    fields: Mutex<HashMap<String, Arc<HashMap<String, Value>>>>,
    type_fields: Mutex<TypeFields>,
    /// Meaning of the states of each type of card, by project and type.
    states: Mutex<HashMap<(String, String), States>>,
}

type States = Arc<HashMap<String, StatusCategory>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The address of the organization, even if it was copied from one of its pages.
fn organization(url: &str) -> Result<String> {
    let url = url.trim();
    let start = "https://dev.azure.com/";
    let Some(rest) = url
        .get(..start.len())
        .filter(|s| s.eq_ignore_ascii_case(start))
        .and_then(|_| url.get(start.len()..))
    else {
        return Ok(url.to_owned());
    };
    match rest.split(['/', '?', '#']).next() {
        Some(name) if !name.is_empty() => Ok(format!("{start}{name}")),
        _ => Err(Error::invalid("the address has no organization")),
    }
}

/// `{project}/{team}/{board}`.
fn parts(board_id: &str) -> Result<(&str, &str, &str)> {
    let mut parts = board_id.split('/');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(project), Some(team), Some(board), None) => Ok((project, team, board)),
        _ => Err(Error::invalid("the board is not of Azure DevOps")),
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn quoted_list(items: &[&str]) -> String {
    let items: Vec<_> = items.iter().map(|item| quoted(item)).collect();
    items.join(", ")
}

fn operations(set: &Set) -> Vec<Value> {
    set.iter()
        .map(|(name, value)| {
            json!({ "op": "add", "path": format!("/fields/{name}"), "value": value })
        })
        .collect()
}

fn moment(day: &str) -> Result<String> {
    day::noon(day, TimeZone::system()).map_err(|_| Error::invalid("the date is not valid"))
}

fn work_item(project: &str, card_id: &str) -> String {
    format!(
        "{}/_apis/wit/workitems/{}",
        segment(project),
        segment(card_id)
    )
}

/// Without a project, in the whole organization.
fn within(project: &str, path: &str) -> String {
    if project.is_empty() {
        path.to_owned()
    } else {
        format!("{}/{path}", segment(project))
    }
}

fn refused() -> Error {
    Error::new(
        ErrorCode::AuthFailed,
        "Azure DevOps did not accept the token",
    )
}

fn changed() -> Error {
    Error::new(
        ErrorCode::RemoteChanged,
        "the card was changed in Azure DevOps",
    )
}

/// What came back from a change: the card, or the fields that were missing for it.
enum Saved {
    Item(Value),
    Missing(Vec<CardField>),
}

impl Azure {
    pub fn new(config: &AccountConfig) -> Result<Self> {
        let auth = Auth::Basic {
            username: String::new(),
            password: config.token.clone(),
        };
        let http = Http::new(HttpOptions::new(organization(&config.account.url)?, auth))?;
        Ok(Self {
            base: http.base().to_string(),
            http,
            blocked_label: config.blocked_label.clone(),
            me: Mutex::default(),
            layouts: Mutex::default(),
            fields: Mutex::default(),
            type_fields: Mutex::default(),
            states: Mutex::default(),
        })
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<(&Value, &'static str)>,
    ) -> Result<Answer> {
        let mut headers = HeaderMap::new();
        let mut bytes = Vec::new();
        if let Some((value, kind)) = body {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            bytes = serde_json::to_vec(value)?;
        }
        let answer = self.http.send(method, path, query, headers, bytes).await?;
        // A token that is not valid gets the page to sign in instead of an error.
        let page = answer.status == StatusCode::NON_AUTHORITATIVE_INFORMATION
            || answer.status == StatusCode::FOUND;
        if page {
            return Err(refused());
        }
        Ok(answer)
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<(&Value, &'static str)>,
    ) -> Result<Value> {
        let answer = self.send(method, path, query, body).await?;
        if answer.status.is_success() {
            answer.json()
        } else {
            Err(self.http.failure(&answer))
        }
    }

    async fn get(&self, path: &str) -> Result<Value> {
        self.call(Method::GET, path, &[VERSION], None).await
    }

    async fn my_id(&self) -> Result<String> {
        Ok(self.owner().await?.id)
    }

    async fn states(&self, project: &str, card_type: &str) -> Result<States> {
        let key = (project.to_owned(), card_type.to_owned());
        if let Some(states) = lock(&self.states).get(&key) {
            return Ok(states.clone());
        }
        let path = format!(
            "{}/_apis/wit/workitemtypes/{}/states",
            segment(project),
            segment(card_type)
        );
        let found = self.get(&path).await?;
        let states = list(&found["value"]).map(|state| {
            let meaning = state["category"].as_str().unwrap_or_default();
            (text(&state["name"]), parse::category(meaning))
        });
        let states = Arc::new(states.collect());
        lock(&self.states).insert(key, States::clone(&states));
        Ok(states)
    }

    /// Cards of any project of the organization, in the order of the query.
    async fn search(&self, conditions: &str, most: usize) -> Result<Found> {
        let query = format!(
            "SELECT [System.Id] FROM WorkItems WHERE {conditions} ORDER BY [{CHANGED}] DESC"
        );
        let top = (most + 1).to_string();
        let top = [("$top", top.as_str()), VERSION];
        let body = json!({ "query": query });
        let (known, found) = futures::try_join!(
            self.fields(""),
            self.call(Method::POST, "_apis/wit/wiql", &top, Some((&body, JSON)),)
        )?;
        let mut ids: Vec<_> = list(&found["workItems"])
            .filter_map(|item| item["id"].as_u64())
            .collect();
        let truncated = ids.len() > most;
        ids.truncate(most);
        let plain = Layout::default();
        let mut fields = plain.fields();
        fields.push(PROJECT);
        let more = [PRIORITY].into_iter().chain(DUE);
        fields.extend(more.filter(|name| known.contains_key(*name)));
        let items = self.items("", &ids, &fields).await?;
        let mut layouts: HashMap<(String, String), Layout> = HashMap::new();
        let mut cards = Vec::new();
        for item in &items {
            let of = |name: &str| text(&item["fields"][name]);
            let (project, card_type) = (of(PROJECT), of(TYPE));
            let key = (project.clone(), card_type.clone());
            if !layouts.contains_key(&key) {
                let states = self.states(&project, &card_type).await?;
                let states = states
                    .iter()
                    .map(|(state, meaning)| ((card_type.clone(), state.clone()), *meaning));
                let layout = Layout::outside(&project, states.collect());
                layouts.insert(key.clone(), layout);
            }
            if let Some(layout) = layouts.get(&key) {
                cards.push(FoundCard {
                    card: layout.card(item, &self.base),
                    board_id: None,
                    place: project,
                });
            }
        }
        Ok(Found { cards, truncated })
    }

    /// The newest ones, from the oldest, and whether there are others.
    async fn comments(
        &self,
        project: &str,
        card_id: &str,
        me: &str,
    ) -> Result<(Vec<CardComment>, bool)> {
        let path = format!(
            "{}/_apis/wit/workItems/{}/comments",
            segment(project),
            segment(card_id)
        );
        let query = [("$top", COMMENTS), ("order", "desc"), COMMENTS_VERSION];
        let found = self.call(Method::GET, &path, &query, None).await?;
        let mut comments: Vec<_> = list(&found["comments"])
            .filter(|c| c["isDeleted"] != true)
            .map(|c| parse::comment(c, me))
            .collect();
        comments.sort_by_key(|c| c.created_ms);
        Ok((comments, found["continuationToken"].is_string()))
    }

    async fn updates(&self, project: &str, card_id: &str) -> Result<CardHistory> {
        let item = self.item(project, card_id).await?;
        // From the oldest to the newest. There is at least one update for each revision.
        let skip = item["rev"].as_u64().unwrap_or_default().saturating_sub(100);
        let path = format!(
            "{}/_apis/wit/workItems/{}/updates",
            segment(project),
            segment(card_id)
        );
        let start = skip.to_string();
        let query = [("$top", "200"), ("$skip", start.as_str()), VERSION];
        let found = self.call(Method::GET, &path, &query, None).await?;
        let mut events: Vec<_> = list(&found["value"]).filter_map(parse::event).collect();
        events.reverse();
        Ok(CardHistory {
            events,
            more: skip > 0,
        })
    }

    async fn fields(&self, project: &str) -> Result<Arc<HashMap<String, Value>>> {
        if let Some(fields) = lock(&self.fields).get(project) {
            return Ok(fields.clone());
        }
        let path = within(project, "_apis/wit/fields");
        let found = self.get(&path).await?;
        let fields: HashMap<_, _> = list(&found["value"])
            .map(|f| (text(&f["referenceName"]), f.clone()))
            .collect();
        let fields = Arc::new(fields);
        lock(&self.fields).insert(project.to_owned(), fields.clone());
        Ok(fields)
    }

    /// Fields of a type of card, with their rules.
    async fn type_fields(&self, project: &str, card_type: &str) -> Result<Arc<Vec<Value>>> {
        let key = (project.to_owned(), card_type.to_owned());
        if let Some(fields) = lock(&self.type_fields).get(&key) {
            return Ok(fields.clone());
        }
        let path = format!(
            "{}/_apis/wit/workitemtypes/{}/fields",
            segment(project),
            segment(card_type)
        );
        let query = [("$expand", "All"), VERSION];
        let found = self.call(Method::GET, &path, &query, None).await?;
        let fields = Arc::new(list(&found["value"]).cloned().collect::<Vec<_>>());
        lock(&self.type_fields).insert(key, fields.clone());
        Ok(fields)
    }

    /// The first of `names` that the type of card has.
    async fn field_of<'a>(
        &self,
        project: &str,
        card_type: &str,
        names: &[&'a str],
    ) -> Result<Option<&'a str>> {
        let fields = self.type_fields(project, card_type).await?;
        let has = |name: &&&str| fields.iter().any(|f| f["referenceName"] == **name);
        Ok(names.iter().find(has).copied())
    }

    async fn text_field(&self, project: &str, card_type: &str) -> Result<&'static str> {
        let found = self
            .field_of(project, card_type, &[STEPS, DESCRIPTION])
            .await?;
        Ok(found.unwrap_or(DESCRIPTION))
    }

    async fn read_layout(&self, board_id: &str) -> Result<Arc<Layout>> {
        let (project, team, board) = parts(board_id)?;
        let work = format!("{}/{}/_apis/work", segment(project), segment(team));
        let settings = format!("{work}/teamsettings");
        let paths = (
            format!("{work}/boards/{}", segment(board)),
            format!("{work}/backlogconfiguration"),
            format!("{settings}/teamfieldvalues"),
            format!("{settings}/iterations"),
            format!(
                "_apis/projects/{}/teams/{}",
                segment(project),
                segment(team)
            ),
        );
        let (board, backlog, settings, areas, iterations, team) = futures::try_join!(
            self.get(&paths.0),
            self.get(&paths.1),
            self.get(&settings),
            self.get(&paths.2),
            self.get(&paths.3),
            self.get(&paths.4),
        )?;
        let mut layout = Layout::new(&parse::Parts {
            project,
            board: &board,
            backlog: &backlog,
            settings: &settings,
            areas: &areas,
            iterations: &iterations,
            team: &team,
        });
        layout.info.id = board_id.to_owned();
        layout.info.url = Some(format!(
            "{}{}/_boards/board/t/{}/{}",
            self.base,
            segment(&layout.project_name),
            segment(&text(&team["name"])),
            segment(&text(&board["name"]))
        ));
        let layout = Arc::new(layout);
        lock(&self.layouts).insert(board_id.to_owned(), layout.clone());
        Ok(layout)
    }

    async fn layout(&self, board_id: &str) -> Result<Arc<Layout>> {
        if let Some(layout) = lock(&self.layouts).get(board_id) {
            return Ok(layout.clone());
        }
        self.read_layout(board_id).await
    }

    /// The cards of the team and of the types of the board.
    fn conditions(layout: &Layout) -> Vec<String> {
        let types: Vec<_> = layout.types.iter().map(String::as_str).collect();
        let team: Vec<_> = layout
            .team_values
            .iter()
            .map(|(value, below)| {
                let operator = if *below { "UNDER" } else { "=" };
                format!("[{}] {operator} {}", layout.team_field, quoted(value))
            })
            .collect();
        let mut all = vec![
            "[System.TeamProject] = @project".to_owned(),
            format!("[{TYPE}] IN ({})", quoted_list(&types)),
        ];
        if !team.is_empty() {
            all.push(format!("({})", team.join(" OR ")));
        }
        all
    }

    fn query(layout: &Layout, scope: &CardScope) -> Result<String> {
        let (open, done) = layout.states();
        let open = format!("[{STATE}] IN ({})", quoted_list(&open));
        let done = format!("[{STATE}] IN ({})", quoted_list(&done));
        let mut all = Self::conditions(layout);
        match scope {
            CardScope::Board => {
                all.push(format!(
                    "[{ITERATION}] UNDER {}",
                    quoted(&layout.backlog_path)
                ));
                all.push(format!(
                    "({open} OR ({done} AND [System.ChangedDate] >= @today - {DONE_DAYS}))"
                ));
            }
            CardScope::Sprint { sprint_id } => {
                let path = layout
                    .path_of(Some(sprint_id))
                    .ok_or_else(|| Error::not_found("sprint"))?;
                all.push(format!("[{ITERATION}] = {}", quoted(&path)));
                all.push(format!("({open} OR {done})"));
            }
            CardScope::Backlog => {
                all.push(format!("[{ITERATION}] = {}", quoted(&layout.backlog_path)));
                all.push(open);
            }
        }
        let order = match &layout.order_field {
            Some(field) => format!("[{field}] ASC, "),
            None => String::new(),
        };
        Ok(format!(
            "SELECT [System.Id] FROM WorkItems WHERE {} ORDER BY {order}[System.Id] ASC",
            all.join(" AND ")
        ))
    }

    async fn ids(&self, board_id: &str, query: &str, most: usize) -> Result<Vec<u64>> {
        let (project, team, _) = parts(board_id)?;
        let path = format!("{}/{}/_apis/wit/wiql", segment(project), segment(team));
        let most = most.to_string();
        let found = self
            .call(
                Method::POST,
                &path,
                &[("$top", &most), VERSION],
                Some((&json!({ "query": query }), JSON)),
            )
            .await?;
        Ok(list(&found["workItems"])
            .filter_map(|item| item["id"].as_u64())
            .collect())
    }

    /// In the order of `ids`. What cannot be read is left out.
    async fn items(&self, project: &str, ids: &[u64], fields: &[&str]) -> Result<Vec<Value>> {
        let path = within(project, "_apis/wit/workitemsbatch");
        let bodies: Vec<_> = ids
            .chunks(BATCH)
            .map(|ids| json!({ "ids": ids, "fields": fields, "errorPolicy": "omit" }))
            .collect();
        let batches = bodies.into_iter().map(|body| {
            let path = path.clone();
            async move {
                self.call(Method::POST, &path, &[VERSION], Some((&body, JSON)))
                    .await
            }
        });
        let mut batches = futures::stream::iter(batches).buffered(PARALLEL);
        let mut found = HashMap::new();
        while let Some(batch) = batches.next().await {
            for item in list(&batch?["value"]) {
                if let Some(id) = item["id"].as_u64() {
                    found.insert(id, item.clone());
                }
            }
        }
        Ok(ids.iter().filter_map(|id| found.remove(id)).collect())
    }

    /// A card only knows the number of its parent. Without the name it is still worth showing.
    async fn name_parents(&self, project: &str, cards: &mut [CardSummary]) {
        let mut ids: Vec<u64> = cards
            .iter()
            .filter_map(|c| c.parent.as_ref()?.id.parse().ok())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let found = self.items(project, &ids, &["System.Id", TITLE]).await;
        let found = found.unwrap_or_default();
        let names: HashMap<_, _> = found
            .iter()
            .map(|item| (text(&item["id"]), text(&item["fields"][TITLE])))
            .collect();
        for parent in cards.iter_mut().filter_map(|c| c.parent.as_mut()) {
            parent.name = match names.get(&parent.id) {
                Some(name) => name.clone(),
                None => format!("#{}", parent.id),
            };
        }
    }

    async fn item(&self, project: &str, card_id: &str) -> Result<Value> {
        self.get(&work_item(project, card_id)).await
    }

    async fn on_board(&self, layout: &Layout, item: &Value) -> CardSummary {
        let mut card = layout.card(item, &self.base);
        self.name_parents(&layout.project, std::slice::from_mut(&mut card))
            .await;
        card
    }

    fn child(&self, layout: &Layout, item: &Value) -> CardChild {
        let card = layout.card(item, &self.base);
        CardChild {
            id: card.id,
            key: card.key,
            title: card.title,
            status: card.status,
            url: card.url,
        }
    }

    /// Sends the operations, telling apart the fields that the type requires.
    async fn save(
        &self,
        layout: &Layout,
        method: Method,
        path: &str,
        card_type: &str,
        operations: Vec<Value>,
    ) -> Result<Saved> {
        let body = Value::Array(operations);
        let answer = self
            .send(method, path, &[VERSION], Some((&body, PATCH)))
            .await?;
        if answer.status.is_success() {
            return answer.json().map(Saved::Item);
        }
        let failure = self.http.failure(&answer);
        if failure.code == ErrorCode::Conflict {
            return Err(changed());
        }
        let missing = answer
            .json()
            .map(|said| missing_fields(&said))
            .unwrap_or_default();
        if missing.is_empty() {
            return Err(failure);
        }
        let project = &layout.project;
        let (of_type, general) =
            futures::try_join!(self.type_fields(project, card_type), self.fields(project))?;
        let fields = missing.iter().filter_map(|name| {
            let field = of_type.iter().find(|f| f["referenceName"] == **name)?;
            let general = general.get(name).unwrap_or(&Value::Null);
            let mut field = parse::field(field, general, true);
            if layout.controls(name) {
                field.kind = CardFieldKind::Unsupported;
                field.options.clear();
            }
            Some(field)
        });
        let fields: Vec<_> = fields.collect();
        if fields.len() < missing.len() {
            return Err(failure);
        }
        Ok(Saved::Missing(fields))
    }

    /// With `rev`, only if nobody changed the card since it was read.
    async fn change(
        &self,
        project: &str,
        card_id: &str,
        rev: Option<&Value>,
        set: &Set,
    ) -> Result<Value> {
        let mut operations = operations(set);
        if let Some(rev) = rev {
            operations.insert(0, json!({ "op": "test", "path": "/rev", "value": rev }));
        }
        let path = work_item(project, card_id);
        let body = Value::Array(operations);
        let sent = self.call(Method::PATCH, &path, &[VERSION], Some((&body, PATCH)));
        sent.await.map_err(|e| {
            if e.code == ErrorCode::Conflict {
                changed()
            } else {
                e
            }
        })
    }

    /// What a form fills in. Creating and moving go through here, so this is where a field that is not of
    /// the type, or that only the app writes, is refused.
    async fn values(
        &self,
        layout: &Layout,
        card_type: &str,
        values: &CardFieldValues,
    ) -> Result<Set> {
        if values.is_empty() {
            return Ok(Set::new());
        }
        let project = &layout.project;
        let (of_type, fields) =
            futures::try_join!(self.type_fields(project, card_type), self.fields(project))?;
        let kind = |id: &str| fields.get(id).and_then(|f| f["type"].as_str());
        let mut set = Set::new();
        for (wanted, value) in values {
            let lower = wanted.trim().to_lowercase();
            // The tool also accepts the name on the screen, in any case.
            let same: Vec<_> = of_type
                .iter()
                .filter(|f| {
                    [&f["referenceName"], &f["name"]]
                        .iter()
                        .any(|name| text(name).to_lowercase() == lower)
                })
                .map(|f| text(&f["referenceName"]))
                .collect();
            if layout.controls(&lower) || same.iter().any(|id| layout.controls(id)) {
                return Err(Error::invalid(format!(
                    "the field {wanted} cannot be filled in here: it says where the card is"
                )));
            }
            let [id] = same.as_slice() else {
                return Err(Error::invalid(format!(
                    "{card_type} has no field {wanted}, or has more than one with this name"
                )));
            };
            let value = match value {
                CardFieldValue::Text { value } if kind(id) == Some("html") => {
                    json!(html::to_html(value))
                }
                CardFieldValue::Text { value } => json!(value),
                CardFieldValue::Number { value } if kind(id) != Some("double") => {
                    // A whole number with a decimal point is refused by the ones without it.
                    json!(format!("{value}"))
                }
                CardFieldValue::Number { value } => json!(value),
                CardFieldValue::Date { value } => json!(moment(value)?),
                CardFieldValue::Option { id: chosen } if kind(id) == Some("boolean") => {
                    json!(chosen == "true")
                }
                CardFieldValue::Option { id } | CardFieldValue::User { id } => json!(id),
                CardFieldValue::Options { ids } => json!(ids.join(";")),
            };
            set.push((id.clone(), value));
        }
        Ok(set)
    }

    /// Value of the field of order that puts the card next to its neighbour.
    async fn rank(
        &self,
        board_id: &str,
        layout: &Layout,
        card_id: &str,
        target: &CardTarget,
    ) -> Result<Option<(String, Value)>> {
        let (neighbour, after) = match (&target.before_id, &target.after_id) {
            (Some(id), _) => (id, false),
            (None, Some(id)) => (id, true),
            (None, None) => return Ok(None),
        };
        let (Some(field), Ok(neighbour), Ok(card)) = (
            &layout.order_field,
            neighbour.parse::<u64>(),
            card_id.parse::<u64>(),
        ) else {
            return Ok(None);
        };
        let project = &layout.project;
        let order = |items: Vec<Value>| items.first().and_then(|i| i["fields"][field].as_f64());
        let Some(at) = order(self.items(project, &[neighbour], &[field]).await?) else {
            // Nobody has ever ordered it, so there is no place next to it.
            return Ok(None);
        };
        let mut all = Self::conditions(layout);
        let (operator, direction) = if after { (">", "ASC") } else { ("<", "DESC") };
        all.push(format!("[{field}] {operator} {at}"));
        all.push(format!("[System.Id] <> {card}"));
        let query = format!(
            "SELECT [System.Id] FROM WorkItems WHERE {} ORDER BY [{field}] {direction}",
            all.join(" AND ")
        );
        let beyond = self.ids(board_id, &query, 1).await?;
        let beyond = order(self.items(project, &beyond, &[field]).await?);
        let value = match beyond {
            Some(other) => f64::midpoint(at, other),
            None if after => at + RANK_STEP,
            None => at - RANK_STEP,
        };
        Ok(Some((field.clone(), json!(value))))
    }

    /// State, column, lane and position in a single change: either all of it happens or nothing.
    async fn put_in(
        &self,
        board_id: &str,
        layout: &Layout,
        item: &Value,
        request: &MoveRequest,
    ) -> Result<MoveResult> {
        let fields = &item["fields"];
        let (card_type, state) = (text(&fields[TYPE]), text(&fields[STATE]));
        let (mut set, next) = layout
            .place(&request.target, &card_type, &state)
            .ok_or_else(|| Error::invalid("the column does not take this type of card"))?;
        let (values, rank) = futures::try_join!(
            self.values(layout, &card_type, &request.fields),
            self.rank(board_id, layout, &request.card_id, &request.target)
        )?;
        set.extend(values);
        set.extend(rank);
        let path = work_item(&layout.project, &request.card_id);
        let to = layout.status(&card_type, next.as_deref().unwrap_or(&state));
        let step = |fields| CardTransition {
            id: to.id.clone(),
            name: to.name.clone(),
            to: to.clone(),
            fields,
        };
        let saved = self
            .save(layout, Method::PATCH, &path, &card_type, operations(&set))
            .await?;
        Ok(match saved {
            Saved::Item(item) => MoveResult {
                card: Some(self.on_board(layout, &item).await),
                steps: next.iter().map(|_| step(Vec::new())).collect(),
                stop: None,
            },
            Saved::Missing(fields) => MoveResult {
                stop: Some(MoveStop::Fields {
                    transition: step(fields),
                }),
                ..MoveResult::default()
            },
        })
    }

    /// Reads and writes the tags, once more if someone else changed the card in between. All the names of
    /// the tag for a blocked card are the same tag.
    async fn tag(
        &self,
        project: &str,
        card_id: &str,
        add: &[String],
        remove: &[String],
    ) -> Result<Value> {
        let same = |a: &str, b: &str| {
            a.to_lowercase() == b.to_lowercase() || (parse::is_blocked(a) && parse::is_blocked(b))
        };
        let mut again = true;
        loop {
            let item = self.item(project, card_id).await?;
            let before = parse::tags(&item["fields"][TAGS]);
            let mut tags = before.clone();
            tags.retain(|tag| !remove.iter().any(|r| same(r, tag)));
            for tag in add {
                if !tags.iter().any(|t| same(t, tag)) {
                    tags.push(tag.clone());
                }
            }
            if tags == before {
                return Ok(item);
            }
            let set = vec![(TAGS.to_owned(), json!(tags.join("; ")))];
            match self
                .change(project, card_id, Some(&item["rev"]), &set)
                .await
            {
                Err(e) if e.code == ErrorCode::RemoteChanged && again => again = false,
                result => return result,
            }
        }
    }

    async fn describe(
        &self,
        project: &str,
        card_id: &str,
        markdown: &str,
        before: &str,
    ) -> Result<Value> {
        let item = self.item(project, card_id).await?;
        let field = self
            .text_field(project, &text(&item["fields"][TYPE]))
            .await?;
        let now = parse::body(&item, field);
        if now.markdown != before {
            return Err(changed());
        }
        if !now.editable {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "the description has formatting that would be lost",
            ));
        }
        let value = if parse::is_markdown(&item, field) {
            markdown.to_owned()
        } else {
            html::to_html(markdown)
        };
        let set = vec![(field.to_owned(), json!(value))];
        self.change(project, card_id, Some(&item["rev"]), &set)
            .await
    }

    async fn due(
        &self,
        project: &str,
        card_type: &str,
        date: Option<&str>,
    ) -> Result<(String, Value)> {
        let field = self.field_of(project, card_type, &DUE).await?;
        let field = field.ok_or_else(|| {
            Error::new(
                ErrorCode::Unsupported,
                "this type of card has no date to finish",
            )
        })?;
        Ok((field.to_owned(), json!(date.map(moment).transpose()?)))
    }
}

/// `customProperties.RuleValidationErrors` of an answer. Empty when some of them is not a field left
/// without a value, because then filling in the fields would not be enough.
fn missing_fields(said: &Value) -> Vec<String> {
    let errors: Vec<_> = list(&said["customProperties"]["RuleValidationErrors"]).collect();
    let missing = |e: &&Value| {
        let flags = e["fieldStatusFlags"].as_str().unwrap_or_default();
        flags.to_lowercase().contains("required")
    };
    if !errors.iter().all(missing) {
        return Vec::new();
    }
    errors
        .iter()
        .map(|e| text(&e["fieldReferenceName"]))
        .collect()
}

#[async_trait]
impl BoardProvider for Azure {
    async fn me(&self) -> Result<BoardUser> {
        let found = self
            .call(Method::GET, "_apis/connectionData", &[PREVIEW], None)
            .await?;
        let user = &found["authenticatedUser"];
        let email = text(&user["properties"]["Account"]["$value"]);
        let id = if email.is_empty() {
            text(&user["id"])
        } else {
            email
        };
        // Without a token the tool still answers, as an anonymous user.
        if id.is_empty() || user["providerDisplayName"] == "Anonymous" {
            return Err(refused());
        }
        let me = BoardUser {
            id: id.to_lowercase(),
            name: text(&user["providerDisplayName"]),
            mention: user["id"]
                .as_str()
                .map(|id| crate::adf::mention(id, &text(&user["providerDisplayName"])))
                .unwrap_or_default(),
            avatar_url: None,
        };
        *lock(&self.me) = Some(me.clone());
        Ok(me)
    }

    async fn owner(&self) -> Result<BoardUser> {
        let known = lock(&self.me).clone();
        match known {
            Some(me) => Ok(me),
            None => self.me().await,
        }
    }

    async fn boards(&self) -> Result<Vec<BoardInfo>> {
        let teams = |mine: &'static str| async move {
            let query = [("$mine", mine), ("$top", MAX_TEAMS), TEAMS_VERSION];
            let found = self.call(Method::GET, "_apis/teams", &query, None).await?;
            Ok::<_, Error>(list(&found["value"]).cloned().collect::<Vec<_>>())
        };
        let mut found = teams("false").await?;
        if found.len().to_string() == MAX_TEAMS {
            // A large organization: the ones of the user cannot be left out.
            let mine = teams("true").await?;
            found.retain(|team| !mine.iter().any(|m| m["id"] == team["id"]));
            found.splice(0..0, mine);
        }
        let boards = found.into_iter().map(|team| async move {
            let (project, id) = (text(&team["projectId"]), text(&team["id"]));
            let path = format!("{}/{}/_apis/work/boards", segment(&project), segment(&id));
            let found = self.get(&path).await?;
            let (project_name, name) = (text(&team["projectName"]), text(&team["name"]));
            let boards = list(&found["value"]).map(|board| BoardInfo {
                id: format!("{project}/{id}/{}", text(&board["id"])),
                name: format!("{name} – {}", text(&board["name"])),
                place: project_name.clone(),
                url: None,
            });
            Ok::<_, Error>(boards.collect::<Vec<_>>())
        });
        let mut boards = futures::stream::iter(boards).buffered(PARALLEL);
        let (mut all, mut refused) = (Vec::new(), None);
        while let Some(found) = boards.next().await {
            match found {
                Ok(found) => all.extend(found),
                Err(e)
                    if matches!(
                        e.code,
                        ErrorCode::AuthFailed
                            | ErrorCode::Network
                            | ErrorCode::Timeout
                            | ErrorCode::RateLimited
                            | ErrorCode::Cancelled
                    ) =>
                {
                    return Err(e);
                }
                // A team out of reach, or not set up yet, does not hide the others.
                Err(e) => refused = Some(e),
            }
        }
        match refused {
            Some(e) if all.is_empty() => Err(e),
            _ => {
                all.sort_by_key(|b| (b.place.to_lowercase(), b.name.to_lowercase()));
                Ok(all)
            }
        }
    }

    async fn board(&self, board_id: &str) -> Result<Board> {
        let layout = self.read_layout(board_id).await?;
        let mut sprints: Vec<_> = layout
            .iterations
            .iter()
            .map(|i| i.sprint.clone())
            .filter(|s| s.state != SprintState::Closed)
            .collect();
        sprints.sort_by_key(|s| s.state != SprintState::Active);
        Ok(Board {
            info: layout.info.clone(),
            columns: layout.columns.iter().map(|c| c.info.clone()).collect(),
            lanes: if layout.lanes.len() > 1 {
                layout.lanes.clone()
            } else {
                Vec::new()
            },
            sprints,
            can_rank: layout.order_field.is_some(),
            active_only: false,
        })
    }

    async fn cards(&self, board_id: &str, scope: &CardScope) -> Result<CardPage> {
        let layout = self.layout(board_id).await?;
        let query = Self::query(&layout, scope)?;
        let (known, mut ids) = futures::try_join!(
            self.fields(&layout.project),
            self.ids(board_id, &query, MAX_CARDS + 1)
        )?;
        let truncated = ids.len() > MAX_CARDS;
        ids.truncate(MAX_CARDS);
        let mut fields = layout.fields();
        // Asking for a field that does not exist refuses the whole request.
        let more = [PRIORITY].into_iter().chain(DUE);
        fields.extend(more.filter(|name| known.contains_key(*name)));
        let items = self.items(&layout.project, &ids, &fields).await?;
        let mut cards: Vec<_> = items.iter().map(|i| layout.card(i, &self.base)).collect();
        self.name_parents(&layout.project, &mut cards).await;
        Ok(CardPage { cards, truncated })
    }

    async fn card(&self, board_id: &str, card_id: &str) -> Result<Card> {
        let layout = self.layout(board_id).await?;
        let whole = work_item(&layout.project, card_id);
        let me = self.my_id().await?;
        let (item, (comments, more_comments)) = futures::try_join!(
            self.call(
                Method::GET,
                &whole,
                &[("$expand", "relations"), VERSION],
                None
            ),
            self.comments(&layout.project, card_id, &me)
        )?;
        let fields = &item["fields"];
        let ids = parse::children(&item);
        let (summary, field, children) = futures::join!(
            self.on_board(&layout, &item),
            self.text_field(&layout.project, fields[TYPE].as_str().unwrap_or("")),
            self.items(&layout.project, &ids, &["System.Id", TITLE, TYPE, STATE])
        );
        Ok(Card {
            summary,
            description: parse::body(&item, field?),
            reporter: parse::user(&fields["System.CreatedBy"]),
            created_ms: fields["System.CreatedDate"].as_str().and_then(day::millis),
            comments,
            more_comments,
            checklists: Vec::new(),
            children: children?.iter().map(|c| self.child(&layout, c)).collect(),
            attachments: parse::attachments(&item),
        })
    }

    async fn add_child(&self, board_id: &str, card_id: &str, title: &str) -> Result<CardChild> {
        let layout = self.layout(board_id).await?;
        let project = &layout.project;
        let Some(card_type) = &layout.child_type else {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "the cards of this board have no smaller type",
            ));
        };
        let parent = self.item(project, card_id).await?;
        let fields = &parent["fields"];
        // In the same place as the parent, as the site does.
        let mut body = operations(&vec![
            (TITLE.to_owned(), json!(title)),
            (AREA.to_owned(), fields[AREA].clone()),
            (ITERATION.to_owned(), fields[ITERATION].clone()),
        ]);
        body.push(json!({ "op": "add", "path": "/relations/-", "value": {
            "rel": "System.LinkTypes.Hierarchy-Reverse",
            "url": format!("{}{}", self.base, work_item(project, card_id)),
        } }));
        let path = format!(
            "{}/_apis/wit/workitems/${}",
            segment(project),
            segment(card_type)
        );
        let body = Value::Array(body);
        let made = self
            .call(Method::POST, &path, &[VERSION], Some((&body, PATCH)))
            .await?;
        Ok(self.child(&layout, &made))
    }

    async fn history(&self, board_id: &str, card_id: &str) -> Result<CardHistory> {
        self.updates(parts(board_id)?.0, card_id).await
    }

    async fn attach(
        &self,
        board_id: &str,
        card_id: &str,
        file: NewFile<'_>,
    ) -> Result<CardAttachment> {
        let (project, _, _) = parts(board_id)?;
        let path = format!("{}/_apis/wit/attachments", segment(project));
        let headers = HeaderMap::from_iter([(
            CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        )]);
        let query = [("fileName", file.name), VERSION];
        let sent = self
            .http
            .send(Method::POST, &path, &query, headers, file.bytes.to_vec())
            .await?;
        if !sent.status.is_success() {
            return Err(self.http.failure(&sent));
        }
        // Until it is linked to a card, nobody sees the file.
        let link = json!([{ "op": "add", "path": "/relations/-", "value": {
            "rel": "AttachedFile",
            "url": sent.json()?["url"],
            "attributes": { "name": file.name },
        } }]);
        let path = work_item(project, card_id);
        let query = [("$expand", "relations"), VERSION];
        let item = self
            .call(Method::PATCH, &path, &query, Some((&link, PATCH)))
            .await?;
        let mut files = parse::attachments(&item);
        files.sort_by_key(|f| f.created_ms);
        let sent = files.into_iter().rfind(|f| f.name == file.name);
        sent.ok_or_else(|| Error::not_found("attachment"))
    }

    async fn attachment(
        &self,
        board_id: &str,
        _card_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>> {
        let (project, _, _) = parts(board_id)?;
        let path = format!(
            "{}/_apis/wit/attachments/{}",
            segment(project),
            segment(attachment_id)
        );
        let query = [("download", "true"), VERSION];
        let file = self.http.download(&path, &query, MAX_FILE).await?;
        if file.status == StatusCode::NON_AUTHORITATIVE_INFORMATION {
            return Err(refused());
        }
        Ok(file.body.to_vec())
    }

    async fn plan(&self, _board_id: &str, _request: &MoveRequest) -> Result<MovePlan> {
        Ok(MovePlan {
            complete: true,
            ..MovePlan::default()
        })
    }

    async fn move_card(&self, board_id: &str, request: &MoveRequest) -> Result<MoveResult> {
        let layout = self.layout(board_id).await?;
        let item = self.item(&layout.project, &request.card_id).await?;
        self.put_in(board_id, &layout, &item, request).await
    }

    async fn edit(
        &self,
        board_id: &str,
        card_id: &str,
        change: &CardChange,
    ) -> Result<CardSummary> {
        let layout = self.layout(board_id).await?;
        let project = &layout.project;
        let set = match change {
            CardChange::Title { value } => (TITLE.to_owned(), json!(value)),
            // Only one person at a time: without another, the card is left with nobody.
            CardChange::Assignees { add, .. } => {
                let id = add.first().cloned().unwrap_or_default();
                (ASSIGNED.to_owned(), json!(id))
            }
            CardChange::Labels { add, remove } => {
                let item = self.tag(project, card_id, add, remove).await?;
                return Ok(self.on_board(&layout, &item).await);
            }
            CardChange::Priority { id } => (PRIORITY.to_owned(), json!(id)),
            CardChange::Sprint { id } => {
                let path = layout.path_of(id.as_deref());
                let path = path.ok_or_else(|| Error::not_found("sprint"))?;
                (ITERATION.to_owned(), json!(path))
            }
            CardChange::Due { date } => {
                let item = self.item(project, card_id).await?;
                let card_type = text(&item["fields"][TYPE]);
                self.due(project, &card_type, date.as_deref()).await?
            }
            CardChange::Description { markdown, before } => {
                let item = self.describe(project, card_id, markdown, before).await?;
                return Ok(self.on_board(&layout, &item).await);
            }
            CardChange::Flag { on } => {
                let blocked = [self.blocked_label.clone()];
                let item = if *on {
                    self.tag(project, card_id, &blocked, &[]).await?
                } else {
                    self.tag(project, card_id, &[], &blocked).await?
                };
                return Ok(self.on_board(&layout, &item).await);
            }
        };
        let item = self.change(project, card_id, None, &vec![set]).await?;
        Ok(self.on_board(&layout, &item).await)
    }

    async fn comment(&self, card_id: &str, markdown: &str) -> Result<CardComment> {
        // The comments are the only part that asks for the project along with the number.
        let path = format!("_apis/wit/workitems/{}", segment(card_id));
        let query = [("fields", "System.TeamProject"), VERSION];
        let item = self.call(Method::GET, &path, &query, None).await?;
        let path = format!(
            "{}/_apis/wit/workItems/{}/comments",
            segment(&text(&item["fields"]["System.TeamProject"])),
            segment(card_id)
        );
        let body = json!({ "text": html::to_html(markdown) });
        let sent = self
            .call(
                Method::POST,
                &path,
                &[COMMENTS_VERSION],
                Some((&body, JSON)),
            )
            .await?;
        let mut sent = parse::comment(&sent, "");
        sent.mine = true;
        Ok(sent)
    }

    async fn mine(&self) -> Result<Found> {
        // The meaning of a state is not part of the query language. These are the usual names of the last
        // one, and the cards with another name are told apart after being read.
        let conditions = format!(
            "[{ASSIGNED}] = @Me AND ([{STATE}] NOT IN ('Closed', 'Done', 'Completed', 'Removed') \
             OR [{CHANGED}] >= @today - 7)"
        );
        self.search(&conditions, MAX_MINE).await
    }

    async fn find(&self, search: &str) -> Result<Vec<FoundCard>> {
        let search = search.trim();
        let number = search.strip_prefix('#').unwrap_or(search);
        let conditions = match number.parse::<u32>() {
            Ok(id) => format!("[System.Id] = {id}"),
            Err(_) => format!("[{TITLE}] CONTAINS {}", quoted(search)),
        };
        Ok(self.search(&conditions, MAX_FOUND).await?.cards)
    }

    async fn mentions(&self) -> Result<Vec<FoundCard>> {
        // The macro for this only exists in the site. Here the name is enough to find the candidates.
        let me = self.owner().await?;
        if me.name.is_empty() {
            return Ok(Vec::new());
        }
        let conditions = format!(
            "[System.History] CONTAINS WORDS {} AND [{CHANGED}] >= @today - 1",
            quoted(&me.name)
        );
        Ok(self.search(&conditions, MAX_FOUND).await?.cards)
    }

    async fn activity(&self, card: &FoundCard) -> Result<Activity> {
        let (project, id) = (&card.place, &card.card.id);
        let me = self.my_id().await?;
        let (history, (comments, _)) =
            futures::try_join!(self.updates(project, id), self.comments(project, id, &me))?;
        Ok(Activity {
            events: history.events,
            comments,
        })
    }

    async fn holds(&self, board_id: &str, card_id: &str) -> Result<bool> {
        if card_id.is_empty() || !card_id.chars().all(|c| c.is_ascii_digit()) {
            return Ok(false);
        }
        let layout = self.layout(board_id).await?;
        let item = self.item(&layout.project, card_id).await;
        there(item.map(|i| layout.is_of_team(&i["fields"])))
    }

    async fn locate(&self, card_id: &str, preferred: &[String]) -> Result<String> {
        let path = format!("_apis/wit/workitems/{}", segment(card_id));
        let item = self.get(&path).await?;
        let fields = &item["fields"];
        let (name, card_type) = (text(&fields[PROJECT]), text(&fields[TYPE]));
        let mut near = None;
        for id in preferred {
            // A board that no longer opens does not get in the way of the others.
            let Ok(layout) = self.layout(id).await else {
                continue;
            };
            if layout.project_name != name || !layout.is_of_team(fields) {
                continue;
            }
            if layout.has_type(&card_type) {
                return Ok(id.clone());
            }
            near.get_or_insert_with(|| id.clone());
        }
        if let Some(near) = near {
            return Ok(near);
        }
        let path = format!("_apis/projects/{}", segment(&name));
        let project = self.get(&path).await?;
        let (project_id, team) = (text(&project["id"]), text(&project["defaultTeam"]["id"]));
        let path = format!(
            "{}/{}/_apis/work/boards",
            segment(&project_id),
            segment(&team)
        );
        let boards = self.get(&path).await?;
        let ids: Vec<_> = list(&boards["value"])
            .map(|b| format!("{project_id}/{team}/{}", text(&b["id"])))
            .collect();
        for id in &ids {
            if self.layout(id).await?.has_type(&card_type) {
                return Ok(id.clone());
            }
        }
        // A task is on no board, but any of the project can read it.
        ids.into_iter()
            .next()
            .ok_or_else(|| Error::not_found("board"))
    }

    async fn card_types(&self, board_id: &str) -> Result<Vec<CardTypeInfo>> {
        let layout = self.layout(board_id).await?;
        Ok(layout
            .types
            .iter()
            .map(|name| CardTypeInfo {
                project: NamedItem {
                    id: layout.project.clone(),
                    name: layout.project_name.clone(),
                },
                card_type: NamedItem {
                    id: name.clone(),
                    name: name.clone(),
                },
            })
            .collect())
    }

    async fn new_card_fields(&self, project_id: &str, type_id: &str) -> Result<Vec<CardField>> {
        let (of_type, general) = futures::try_join!(
            self.type_fields(project_id, type_id),
            self.fields(project_id)
        )?;
        // Filled in with the one of the team.
        let teams: Vec<_> = lock(&self.layouts)
            .values()
            .filter(|l| l.project == project_id)
            .map(|l| l.team_field.clone())
            .collect();
        Ok(of_type
            .iter()
            .filter(|f| f["alwaysRequired"] == true && f["defaultValue"].is_null())
            .filter(|f| !teams.contains(&text(&f["referenceName"])))
            .filter(|f| !OWN.contains(&f["referenceName"].as_str().unwrap_or_default()))
            .map(|f| {
                let name = text(&f["referenceName"]);
                parse::field(f, general.get(&name).unwrap_or(&Value::Null), true)
            })
            .collect())
    }

    async fn accepts(
        &self,
        board_id: &str,
        card_type: &str,
        values: &CardFieldValues,
    ) -> Result<()> {
        let layout = self.layout(board_id).await?;
        self.values(&layout, card_type, values).await.map(drop)
    }

    async fn create(&self, board_id: &str, new: &NewCard) -> Result<CreateResult> {
        let layout = self.layout(board_id).await?;
        let (project, card_type) = (&layout.project, &new.type_id);
        let path = layout.path_of(new.sprint_id.as_deref());
        let path = path.ok_or_else(|| Error::not_found("sprint"))?;
        let mut set = vec![
            (TITLE.to_owned(), json!(new.title)),
            (ITERATION.to_owned(), json!(path)),
        ];
        if !layout.team_default.is_empty() {
            set.push((layout.team_field.clone(), json!(layout.team_default)));
        }
        if !new.description.trim().is_empty() {
            let field = self.text_field(project, card_type).await?;
            set.push((field.to_owned(), json!(html::to_html(&new.description))));
        }
        if let Some(id) = new.assignee_ids.first() {
            set.push((ASSIGNED.to_owned(), json!(id)));
        }
        if !new.label_ids.is_empty() {
            set.push((TAGS.to_owned(), json!(new.label_ids.join("; "))));
        }
        if let Some(id) = &new.priority_id {
            set.push((PRIORITY.to_owned(), json!(id)));
        }
        if let Some(date) = &new.due {
            set.push(self.due(project, card_type, Some(date)).await?);
        }
        set.extend(self.values(&layout, card_type, &new.fields).await?);
        let path = format!(
            "{}/_apis/wit/workitems/${}",
            segment(project),
            segment(card_type)
        );
        let body = Value::Array(operations(&set));
        let item = self
            .call(Method::POST, &path, &[VERSION], Some((&body, PATCH)))
            .await?;
        // From here on the card exists.
        let card = self.on_board(&layout, &item).await;
        let target = &new.target;
        let there = card.column_id.as_ref() == Some(&target.column_id)
            && (target.lane_id.is_none() || target.lane_id == card.lane_id);
        if there || target.column_id.is_empty() {
            return Ok(CreateResult {
                card,
                ..CreateResult::default()
            });
        }
        let request = MoveRequest {
            card_id: card.id.clone(),
            target: target.clone(),
            ..MoveRequest::default()
        };
        let moved = self.put_in(board_id, &layout, &item, &request).await;
        let (moved, stop) = match moved {
            Ok(result) => (result.card, result.stop),
            Err(error) => (None, Some(MoveStop::Failed { error })),
        };
        Ok(CreateResult {
            card: moved.unwrap_or(card),
            sprint_error: None,
            stop,
        })
    }

    async fn people(&self, board_id: &str, search: &str) -> Result<Vec<BoardUser>> {
        let (project, team, _) = parts(board_id)?;
        let path = format!(
            "_apis/projects/{}/teams/{}/members",
            segment(project),
            segment(team)
        );
        let query = [("$top", "500"), VERSION];
        let found = self.call(Method::GET, &path, &query, None).await?;
        let search = search.trim().to_lowercase();
        let mut people: Vec<_> = list(&found["value"])
            // A group can be a member too, but not receive a card.
            .filter(|m| m["identity"]["isContainer"] != true)
            .filter_map(|m| parse::user(&m["identity"]))
            .filter(|u| u.name.to_lowercase().contains(&search) || u.id.contains(&search))
            .collect();
        people.sort_by_key(|u| u.name.to_lowercase());
        Ok(people)
    }

    async fn labels(&self, board_id: &str, search: &str) -> Result<Vec<CardLabel>> {
        let (project, _, _) = parts(board_id)?;
        let path = format!("{}/_apis/wit/tags", segment(project));
        let found = self.call(Method::GET, &path, &[PREVIEW], None).await?;
        let search = search.trim().to_lowercase();
        let mut labels: Vec<_> = list(&found["value"])
            .map(|tag| parse::label(text(&tag["name"])))
            .filter(|l| l.name.to_lowercase().contains(&search))
            .collect();
        labels.sort_by_key(|l| l.name.to_lowercase());
        Ok(labels)
    }

    async fn priorities(&self, board_id: &str) -> Result<Vec<NamedItem>> {
        let layout = self.layout(board_id).await?;
        let Some(card_type) = layout.types.first() else {
            return Ok(Vec::new());
        };
        let fields = self.type_fields(&layout.project, card_type).await?;
        let field = fields.iter().find(|f| f["referenceName"] == PRIORITY);
        let values = field.into_iter().flat_map(|f| list(&f["allowedValues"]));
        Ok(values
            .map(|value| NamedItem {
                id: text(value),
                name: text(value),
            })
            .collect())
    }
}
