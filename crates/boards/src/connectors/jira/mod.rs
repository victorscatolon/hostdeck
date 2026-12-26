//! Jira Cloud. The boards come from the software API and the cards from the platform one (v3).
mod parse;
#[cfg(test)]
mod tests;

use crate::provider::{AccountConfig, Activity, BoardProvider, Found, MAX_FILE, NewFile, there};
use crate::workflow::{Walker, Workflow, walk};
use crate::{adf, workflow};
use async_trait::async_trait;
use futures::StreamExt;
use parse::{FieldIds, list, text};
use portopus_client::{Auth, Http, HttpOptions, Upload, segment};
use portopus_core::boards::*;
use portopus_core::{Error, ErrorCode, Result};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const PAGE: usize = 100;
const MAX_CARDS: usize = 1000;
const MAX_ITEMS: usize = 1000;
const COMMENTS: &str = "50";
const MAX_MINE: usize = 200;
const MAX_FOUND: usize = 20;
/// Requests at the same time while the workflow is being read.
const PARALLEL: usize = 4;
const MAX_STATUSES: usize = 40;

/// What does not change while a board is open. Read again by `board`.
#[derive(Clone)]
struct Layout {
    columns: Vec<BoardColumn>,
    scrum: bool,
    /// Filter a Kanban board applies to its cards, such as hiding the ones already released.
    sub_query: String,
    project: Option<String>,
    can_rank: bool,
}

type WorkflowKey = (String, String);

pub struct Jira {
    http: Http,
    site: Option<String>,
    me: Mutex<Option<BoardUser>>,
    fields: Mutex<Option<FieldIds>>,
    layouts: Mutex<HashMap<String, Arc<Layout>>>,
    workflows: Mutex<HashMap<WorkflowKey, Workflow>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `ABC-123`.
fn is_key(text: &str) -> bool {
    text.split_once('-').is_some_and(|(project, number)| {
        project.starts_with(|c: char| c.is_ascii_alphabetic())
            && project
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
    })
}

/// What was typed as words for the text search, the last one possibly unfinished. Everything else in it
/// would be an operator of the search.
fn words(typed: &str) -> String {
    let clean = typed.replace(|c: char| !c.is_alphanumeric(), " ");
    let words: Vec<_> = clean.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }
    format!("{}*", words.join(" "))
}

fn issue(id: &str) -> String {
    format!("rest/api/3/issue/{}", segment(id))
}

impl Jira {
    pub fn new(config: &AccountConfig) -> Result<Self> {
        let account = &config.account;
        if account.username.trim().is_empty() {
            return Err(Error::invalid("the e-mail of the Jira account is missing"));
        }
        let auth = Auth::Basic {
            username: account.username.trim().to_owned(),
            password: config.token.clone(),
        };
        let http = Http::new(HttpOptions::new(account.url.trim(), auth))?
            // Without it, Jira refuses a file, as if it had come from a form of another site.
            .with_header("x-atlassian-token", "no-check")?;
        // Tokens with scopes only work at this address, which has no pages.
        let gateway = http.base().host_str() == Some("api.atlassian.com");
        let site = http.base().origin().ascii_serialization();
        Ok(Self {
            http,
            site: (!gateway).then_some(site),
            me: Mutex::default(),
            fields: Mutex::default(),
            layouts: Mutex::default(),
            workflows: Mutex::default(),
        })
    }

    /// For what answers without a body.
    async fn act(&self, path: &str, body: &Value) -> Result<()> {
        let answer = self.http.write(http::Method::POST, path, &[], Some(body));
        answer.await.map(drop)
    }

    async fn field_ids(&self) -> Result<FieldIds> {
        if let Some(ids) = lock(&self.fields).clone() {
            return Ok(ids);
        }
        let ids = FieldIds::find(&self.http.get("rest/api/3/field", &[]).await?);
        *lock(&self.fields) = Some(ids.clone());
        Ok(ids)
    }

    async fn my_id(&self) -> Result<String> {
        Ok(self.owner().await?.id)
    }

    /// Cards of any board, up to `most`.
    async fn search(&self, jql: &str, most: usize) -> Result<Found> {
        let ids = self.field_ids().await?;
        let (fields, size) = (ids.summary(), most.min(PAGE).to_string());
        let mut found = Found::default();
        let mut token = String::new();
        loop {
            let mut query = vec![("jql", jql), ("fields", &fields), ("maxResults", &size)];
            if !token.is_empty() {
                query.push(("nextPageToken", &token));
            }
            let page = self.http.get("rest/api/3/search/jql", &query).await?;
            let cards = list(&page["issues"]).map(|issue| FoundCard {
                card: parse::card(issue, &ids, self.site.as_deref()),
                board_id: None,
                place: text(&issue["fields"]["project"]["name"]),
            });
            found.cards.extend(cards);
            let next = text(&page["nextPageToken"]);
            if page["isLast"] == true || next.is_empty() || next == token {
                return Ok(found);
            }
            if found.cards.len() >= most {
                found.truncated = true;
                return Ok(found);
            }
            token = next;
        }
    }

    async fn comments(&self, card_id: &str, me: &str) -> Result<(Vec<CardComment>, bool)> {
        let path = format!("{}/comment", issue(card_id));
        let newest = [("orderBy", "-created"), ("maxResults", COMMENTS)];
        let found = self.http.get(&path, &newest).await?;
        let mut comments: Vec<_> = list(&found["comments"])
            .map(|c| parse::comment(c, me))
            .collect();
        comments.reverse();
        let more = found["total"].as_u64() > u64::try_from(comments.len()).ok();
        Ok((comments, more))
    }

    /// Pages by position, with the items in `key`.
    async fn paged(&self, path: &str, query: &[(&str, &str)], key: &str) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        while items.len() < MAX_ITEMS {
            let start = items.len().to_string();
            let mut query = query.to_vec();
            query.extend([("startAt", start.as_str()), ("maxResults", "50")]);
            let mut page = self.http.get(path, &query).await?;
            let last = page["isLast"] == true;
            let total = page["total"].as_u64().and_then(|t| usize::try_from(t).ok());
            let Some(found) = page[key].as_array_mut().filter(|f| !f.is_empty()) else {
                break;
            };
            items.append(found);
            if last || total.is_some_and(|total| items.len() >= total) {
                break;
            }
        }
        Ok(items)
    }

    async fn read_layout(&self, board_id: &str) -> Result<(Arc<Layout>, Value)> {
        let path = format!("rest/agile/1.0/board/{}/configuration", segment(board_id));
        let (config, statuses) = futures::try_join!(
            self.http.get(&path, &[]),
            self.http.get("rest/api/3/status", &[])
        )?;
        let statuses: Vec<_> = list(&statuses).map(parse::status).collect();
        let location = &config["location"];
        let project = Some(text(&location["id"]))
            .filter(|id| !id.is_empty() && location["type"] == "project");
        let layout = Arc::new(Layout {
            columns: parse::columns(&config, &statuses),
            // `simple` is the board of a team-managed project, which may or may not have sprints.
            scrum: config["type"] == "scrum",
            sub_query: text(&config["subQuery"]["query"]),
            can_rank: config["ranking"]["rankCustomFieldId"].is_number(),
            project,
        });
        lock(&self.layouts).insert(board_id.to_owned(), layout.clone());
        Ok((layout, config))
    }

    async fn layout(&self, board_id: &str) -> Result<Arc<Layout>> {
        if let Some(layout) = lock(&self.layouts).get(board_id) {
            return Ok(layout.clone());
        }
        Ok(self.read_layout(board_id).await?.0)
    }

    async fn sprints(&self, board_id: &str) -> Result<Vec<Sprint>> {
        let path = format!("rest/agile/1.0/board/{}/sprint", segment(board_id));
        match self
            .paged(&path, &[("state", "active,future")], "values")
            .await
        {
            Ok(found) => Ok(found.iter().filter_map(parse::sprint).collect()),
            // "The board does not support sprints."
            Err(e) if e.code == ErrorCode::InvalidInput => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    fn on_board(&self, issue: &Value, ids: &FieldIds, layout: &Layout) -> CardSummary {
        let mut card = parse::card(issue, ids, self.site.as_deref());
        card.column_id = layout
            .columns
            .iter()
            .find(|c| c.statuses.iter().any(|s| s.id == card.status.id))
            .map(|c| c.id.clone());
        card
    }

    async fn issue(&self, card_id: &str, ids: &FieldIds, more: &str) -> Result<Value> {
        let fields = format!("{}{more}", ids.summary());
        self.http.get(&issue(card_id), &[("fields", &fields)]).await
    }

    async fn summary(&self, board_id: &str, card_id: &str) -> Result<CardSummary> {
        let (ids, layout) = futures::try_join!(self.field_ids(), self.layout(board_id))?;
        let issue = self.issue(card_id, &ids, "").await?;
        Ok(self.on_board(&issue, &ids, &layout))
    }

    async fn transitions(&self, card_id: &str) -> Result<Vec<CardTransition>> {
        let path = format!("{}/transitions", issue(card_id));
        let found = self
            .http
            .get(&path, &[("expand", "transitions.fields")])
            .await?;
        Ok(list(&found["transitions"])
            .filter(|t| t["isAvailable"] != false)
            .map(parse::transition)
            .collect())
    }

    /// Reads the steps from every status of the type, asking about any card that is there.
    async fn learn(&self, (project, card_type): &WorkflowKey, map: &mut Workflow) -> Result<()> {
        let path = format!("rest/api/3/project/{}/statuses", segment(project));
        let types = self.http.get(&path, &[]).await?;
        let statuses: Vec<String> = list(&types)
            .filter(|t| text(&t["id"]) == *card_type)
            .flat_map(|t| list(&t["statuses"]))
            .map(|s| text(&s["id"]))
            .filter(|id| !map.knows(id))
            .take(MAX_STATUSES)
            .collect();
        let steps = statuses.into_iter().map(|status| async move {
            let jql = format!(
                "project = \"{project}\" AND issuetype = \"{card_type}\" AND status = \"{status}\" ORDER BY updated DESC"
            );
            let query = [("jql", jql.as_str()), ("maxResults", "1"), ("fields", "status")];
            let found = self.http.get("rest/api/3/search/jql", &query).await?;
            let Some(card) = list(&found["issues"]).next() else {
                return Ok(None);
            };
            // The index of the search can be behind.
            if text(&card["fields"]["status"]["id"]) != status {
                return Ok(None);
            }
            Ok::<_, Error>(Some((status, self.transitions(&text(&card["id"])).await?)))
        });
        let mut steps = futures::stream::iter(steps).buffer_unordered(PARALLEL);
        while let Some(found) = steps.next().await {
            if let Some((status, steps)) = found? {
                map.learn(&status, steps);
            }
        }
        Ok(())
    }

    fn targets(layout: &Layout, target: &CardTarget) -> Result<Vec<String>> {
        let column = layout
            .columns
            .iter()
            .find(|c| c.id == target.column_id)
            .ok_or_else(|| Error::not_found("column"))?;
        let ids: Vec<_> = column.statuses.iter().map(|s| s.id.clone()).collect();
        match &target.status_id {
            Some(id) if ids.contains(id) => Ok(vec![id.clone()]),
            Some(_) => Err(Error::invalid("the status is not of this column")),
            None if ids.is_empty() => Err(Error::invalid("the column has no status")),
            None => Ok(ids),
        }
    }

    /// Map of the workflow of the card, with what is needed to get to the targets if possible.
    async fn workflow(
        &self,
        card_id: &str,
        targets: &[String],
    ) -> Result<(WorkflowKey, CardStatus, Workflow)> {
        let query = [("fields", "status,project,issuetype")];
        let path = issue(card_id);
        let (issue, steps) =
            futures::try_join!(self.http.get(&path, &query), self.transitions(card_id))?;
        let fields = &issue["fields"];
        let key = (
            text(&fields["project"]["id"]),
            text(&fields["issuetype"]["id"]),
        );
        let status = parse::status(&fields["status"]);
        let mut map = lock(&self.workflows).get(&key).cloned().unwrap_or_default();
        map.learn(&status.id, steps);
        if map.path(&status.id, targets).is_none() {
            // Without the map the user still chooses each step.
            if let Err(e) = self.learn(&key, &mut map).await
                && e.code != ErrorCode::PermissionDenied
                && e.code != ErrorCode::NotFound
                && e.code != ErrorCode::InvalidInput
            {
                return Err(e);
            }
        }
        lock(&self.workflows).insert(key.clone(), map.clone());
        Ok((key, status, map))
    }

    async fn take_to(&self, layout: &Layout, request: &MoveRequest) -> Result<workflow::Walked> {
        let targets = Self::targets(layout, &request.target)?;
        let (key, _, mut map) = self.workflow(&request.card_id, &targets).await?;
        let card = Moving {
            jira: self,
            id: &request.card_id,
        };
        let walked = walk(&card, &mut map, &targets, request).await;
        let failed = match &walked {
            Ok(walked) => matches!(walked.stop, Some(MoveStop::Failed { .. })),
            Err(_) => true,
        };
        if failed {
            // The workflow may have changed: the next time it is read from the start.
            lock(&self.workflows).remove(&key);
        } else {
            lock(&self.workflows).insert(key, map);
        }
        walked
    }

    async fn rank(&self, card_id: &str, target: &CardTarget) -> Result<()> {
        let (place, neighbour) = match (&target.before_id, &target.after_id) {
            (Some(id), _) => ("rankBeforeIssue", id),
            (None, Some(id)) => ("rankAfterIssue", id),
            (None, None) => return Ok(()),
        };
        let body = json!({ "issues": [card_id], place: neighbour });
        let answer = self.http.put("rest/agile/1.0/issue/rank", &body).await?;
        // 207: the request was accepted and the card may still have been refused.
        match list(&answer["entries"])
            .flat_map(|e| list(&e["errors"]))
            .next()
        {
            Some(error) => Err(Error::new(
                ErrorCode::Conflict,
                self.http.redact(&text(error)),
            )),
            None => Ok(()),
        }
    }

    /// The rest of a move or of a creation: status first, then the position in the column.
    async fn settle(
        &self,
        layout: &Layout,
        request: &MoveRequest,
    ) -> Result<(Vec<CardTransition>, Option<MoveStop>)> {
        let walked = self.take_to(layout, request).await?;
        if walked.stop.is_some() || !layout.can_rank {
            return Ok((walked.steps, walked.stop));
        }
        match self.rank(&request.card_id, &request.target).await {
            Ok(()) => Ok((walked.steps, None)),
            Err(error) if walked.steps.is_empty() => Err(error),
            Err(error) => Ok((walked.steps, Some(MoveStop::Failed { error }))),
        }
    }

    async fn to_sprint(&self, card_id: &str, sprint: Option<&str>) -> Result<()> {
        let path = match sprint {
            Some(id) => format!("rest/agile/1.0/sprint/{}/issue", segment(id)),
            None => "rest/agile/1.0/backlog/issue".to_owned(),
        };
        self.act(&path, &json!({ "issues": [card_id] })).await
    }

    async fn set(&self, card_id: &str, field: &str, value: Value) -> Result<()> {
        let fields = Map::from_iter([(field.to_owned(), value)]);
        self.http
            .put(&issue(card_id), &json!({ "fields": fields }))
            .await
            .map(drop)
    }

    async fn describe(&self, card_id: &str, markdown: &str, before: &str) -> Result<()> {
        let query = [("fields", "description")];
        let now = self.http.get(&issue(card_id), &query).await?;
        let now = adf::read(&now["fields"]["description"]);
        // Jira does not refuse an old version, so this is the closest there is.
        if now.markdown != before {
            return Err(Error::new(
                ErrorCode::RemoteChanged,
                "the card was changed in Jira",
            ));
        }
        if !now.editable {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "the description has formatting that would be lost",
            ));
        }
        self.set(card_id, "description", adf::from_markdown(markdown))
            .await
    }

    async fn flag(&self, card_id: &str, on: bool) -> Result<()> {
        let unsupported = || Error::new(ErrorCode::Unsupported, "this card cannot be flagged");
        let id = self.field_ids().await?.flag.ok_or_else(unsupported)?;
        if !on {
            return self.set(card_id, &id, Value::Null).await;
        }
        // The only option is "Impediment", but an administrator can rename it.
        let path = format!("{}/editmeta", issue(card_id));
        let meta = self.http.get(&path, &[]).await?;
        let option = list(&meta["fields"][id.as_str()]["allowedValues"]).next();
        let option = option.map(|o| text(&o["id"])).filter(|o| !o.is_empty());
        let option = option.ok_or_else(unsupported)?;
        self.set(card_id, &id, json!([{ "id": option }])).await
    }

    async fn create_fields(&self, project_id: &str, type_id: &str) -> Result<Vec<CardField>> {
        let path = format!(
            "rest/api/3/issue/createmeta/{}/issuetypes/{}",
            segment(project_id),
            segment(type_id)
        );
        let (ids, found) = futures::try_join!(self.field_ids(), self.paged(&path, &[], "fields"))?;
        Ok(found
            .iter()
            .map(|f| parse::field(&text(&f["fieldId"]), f))
            .filter(|f| {
                let own = ["summary", "project", "issuetype", "reporter"];
                f.required && !own.contains(&f.id.as_str()) && !ids.is_known(&f.id)
            })
            .collect())
    }
}

struct Moving<'a> {
    jira: &'a Jira,
    id: &'a str,
}

#[async_trait]
impl Walker for Moving<'_> {
    async fn status(&self) -> Result<CardStatus> {
        let found = self
            .jira
            .http
            .get(&issue(self.id), &[("fields", "status")])
            .await?;
        Ok(parse::status(&found["fields"]["status"]))
    }

    async fn steps(&self) -> Result<Vec<CardTransition>> {
        self.jira.transitions(self.id).await
    }

    async fn take(&self, step: &CardTransition, values: &CardFieldValues) -> Result<()> {
        // Only what this step asks for: Jira refuses a field that is not on its screen.
        let fields: Map<_, _> = step
            .fields
            .iter()
            .filter_map(|f| Some((f.id.clone(), parse::field_value(f.kind, values.get(&f.id)?))))
            .collect();
        let mut body = json!({ "transition": { "id": step.id } });
        if !fields.is_empty() {
            body["fields"] = fields.into();
        }
        let path = format!("{}/transitions", issue(self.id));
        self.jira.act(&path, &body).await
    }
}

#[async_trait]
impl BoardProvider for Jira {
    async fn me(&self) -> Result<BoardUser> {
        let found = self.http.get("rest/api/3/myself", &[]).await?;
        let me = parse::user(&found)
            .ok_or_else(|| Error::invalid("the address does not seem to be of Jira"))?;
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
        let found = self
            .paged("rest/agile/1.0/board", &[("orderBy", "name")], "values")
            .await?;
        Ok(found
            .iter()
            .map(|b| BoardInfo {
                id: text(&b["id"]),
                name: text(&b["name"]),
                place: text(&b["location"]["displayName"]),
                url: None,
            })
            .collect())
    }

    async fn board(&self, board_id: &str) -> Result<Board> {
        let ((mut layout, config), sprints) =
            futures::try_join!(self.read_layout(board_id), self.sprints(board_id))?;
        if !layout.scrum && !sprints.is_empty() {
            // A team-managed project only shows on the board what is in the active sprint.
            layout = Arc::new(Layout {
                scrum: true,
                ..Layout::clone(&layout)
            });
            lock(&self.layouts).insert(board_id.to_owned(), layout.clone());
        }
        let key = text(&config["location"]["key"]);
        let url = self
            .site
            .as_ref()
            .filter(|_| !key.is_empty())
            .map(|site| format!("{site}/jira/software/projects/{key}/boards/{board_id}"));
        Ok(Board {
            info: BoardInfo {
                id: board_id.to_owned(),
                name: text(&config["name"]),
                place: text(&config["location"]["name"]),
                url,
            },
            columns: layout.columns.clone(),
            lanes: Vec::new(),
            sprints,
            can_rank: layout.can_rank,
            active_only: layout.scrum,
        })
    }

    async fn cards(&self, board_id: &str, scope: &CardScope) -> Result<CardPage> {
        let (ids, layout) = futures::try_join!(self.field_ids(), self.layout(board_id))?;
        let base = format!("rest/software/1.0/board/{}", segment(board_id));
        let (path, jql) = match scope {
            CardScope::Board if layout.scrum => (
                format!("{base}/issue"),
                "sprint in openSprints()".to_owned(),
            ),
            CardScope::Board => (format!("{base}/issue"), layout.sub_query.clone()),
            CardScope::Sprint { sprint_id } => (
                format!("{base}/sprint/{}/issue", segment(sprint_id)),
                String::new(),
            ),
            CardScope::Backlog => (format!("{base}/backlog"), String::new()),
        };
        let (fields, size) = (ids.summary(), PAGE.to_string());
        let mut page = CardPage::default();
        let mut token = String::new();
        loop {
            let mut query = vec![("fields", fields.as_str()), ("maxResults", size.as_str())];
            query.extend([("jql", jql.as_str()), ("nextPageToken", &token)]);
            query.retain(|(_, value)| !value.is_empty());
            let found = self.http.get(&path, &query).await?;
            page.cards
                .extend(list(&found["issues"]).map(|i| self.on_board(i, &ids, &layout)));
            let next = text(&found["nextPageToken"]);
            if found["isLast"] == true || next.is_empty() || next == token {
                return Ok(page);
            }
            if page.cards.len() >= MAX_CARDS {
                page.truncated = true;
                return Ok(page);
            }
            token = next;
        }
    }

    async fn card(&self, board_id: &str, card_id: &str) -> Result<Card> {
        let (ids, layout, me) =
            futures::try_join!(self.field_ids(), self.layout(board_id), self.my_id())?;
        let (issue, (comments, more_comments)) = futures::try_join!(
            self.issue(
                card_id,
                &ids,
                ",description,reporter,created,subtasks,attachment"
            ),
            self.comments(card_id, &me)
        )?;
        let fields = &issue["fields"];
        Ok(Card {
            summary: self.on_board(&issue, &ids, &layout),
            description: adf::read(&fields["description"]),
            reporter: parse::user(&fields["reporter"]),
            created_ms: parse::moment(&fields["created"]),
            more_comments,
            comments,
            checklists: Vec::new(),
            children: list(&fields["subtasks"])
                .map(|s| parse::child(s, self.site.as_deref()))
                .collect(),
            attachments: list(&fields["attachment"]).map(parse::attachment).collect(),
        })
    }

    async fn plan(&self, board_id: &str, request: &MoveRequest) -> Result<MovePlan> {
        let layout = self.layout(board_id).await?;
        let targets = Self::targets(&layout, &request.target)?;
        let (_, status, map) = self.workflow(&request.card_id, &targets).await?;
        Ok(map.plan(&status.id, &targets))
    }

    async fn move_card(&self, board_id: &str, request: &MoveRequest) -> Result<MoveResult> {
        let layout = self.layout(board_id).await?;
        let (steps, stop) = self.settle(&layout, request).await?;
        Ok(MoveResult {
            card: self.summary(board_id, &request.card_id).await.ok(),
            steps,
            stop,
        })
    }

    async fn edit(
        &self,
        board_id: &str,
        card_id: &str,
        change: &CardChange,
    ) -> Result<CardSummary> {
        match change {
            CardChange::Title { value } => self.set(card_id, "summary", json!(value)).await,
            CardChange::Description { markdown, before } => {
                self.describe(card_id, markdown, before).await
            }
            CardChange::Assignees { add, .. } => {
                let user = add.first().map(|id| json!({ "accountId": id }));
                self.set(card_id, "assignee", user.unwrap_or_default())
                    .await
            }
            CardChange::Labels { add, remove } => {
                let add = add.iter().map(|label| json!({ "add": label }));
                let remove = remove.iter().map(|label| json!({ "remove": label }));
                let labels: Vec<_> = add.chain(remove).collect();
                let body = json!({ "update": { "labels": labels } });
                self.http.put(&issue(card_id), &body).await.map(drop)
            }
            CardChange::Priority { id } => self.set(card_id, "priority", json!({ "id": id })).await,
            CardChange::Due { date } => self.set(card_id, "duedate", json!(date)).await,
            CardChange::Flag { on } => self.flag(card_id, *on).await,
            CardChange::Sprint { id } => self.to_sprint(card_id, id.as_deref()).await,
        }?;
        self.summary(board_id, card_id).await
    }

    async fn comment(&self, card_id: &str, markdown: &str) -> Result<CardComment> {
        let me = self.my_id().await?;
        let path = format!("{}/comment", issue(card_id));
        let body = json!({ "body": adf::from_markdown(markdown) });
        Ok(parse::comment(&self.http.post(&path, &body).await?, &me))
    }

    async fn add_child(&self, _board_id: &str, card_id: &str, title: &str) -> Result<CardChild> {
        let parent = self
            .http
            .get(&issue(card_id), &[("fields", "project")])
            .await?;
        let project = text(&parent["fields"]["project"]["id"]);
        let path = format!(
            "rest/api/3/issue/createmeta/{}/issuetypes",
            segment(&project)
        );
        let types = self.paged(&path, &[], "issueTypes").await?;
        let subtask = types.iter().find(|t| t["subtask"] == true);
        let subtask = subtask.ok_or_else(|| {
            Error::new(ErrorCode::Unsupported, "the project does not have subtasks")
        })?;
        let body = json!({ "fields": {
            "project": { "id": project },
            "parent": { "id": text(&parent["id"]) },
            "issuetype": { "id": subtask["id"] },
            "summary": title,
        } });
        let made = self.http.post("rest/api/3/issue", &body).await?;
        let id = text(&made["id"]);
        let query = [("fields", "summary,status")];
        // It exists, whatever happens to this reading.
        let read = self.http.get(&issue(&id), &query).await;
        let read = read.unwrap_or_else(
            |_| json!({ "id": id, "key": made["key"], "fields": { "summary": title } }),
        );
        Ok(parse::child(&read, self.site.as_deref()))
    }

    async fn history(&self, _board_id: &str, card_id: &str) -> Result<CardHistory> {
        // From the oldest to the newest, and only the end matters here.
        let path = format!("{}/changelog", issue(card_id));
        let size = PAGE.to_string();
        let mut page = self.http.get(&path, &[("maxResults", &size)]).await?;
        let shown = u64::try_from(PAGE).unwrap_or_default();
        let total = page["total"].as_u64().unwrap_or_default();
        if total > shown {
            let start = (total - shown).to_string();
            let query = [("startAt", start.as_str()), ("maxResults", &size)];
            page = self.http.get(&path, &query).await?;
        }
        let mut events: Vec<_> = list(&page["values"]).map(parse::event).collect();
        events.retain(|e| !e.changes.is_empty());
        events.reverse();
        Ok(CardHistory {
            events,
            more: total > shown,
        })
    }

    async fn attach(
        &self,
        _board_id: &str,
        card_id: &str,
        file: NewFile<'_>,
    ) -> Result<CardAttachment> {
        let path = format!("{}/attachments", issue(card_id));
        let upload = Upload {
            field: "file",
            file_name: file.name,
            content_type: file.mime,
            bytes: file.bytes,
        };
        let sent = self.http.upload(&path, &[], upload).await?;
        Ok(parse::attachment(&sent[0]))
    }

    async fn attachment(
        &self,
        _board_id: &str,
        _card_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>> {
        let path = format!("rest/api/3/attachment/content/{}", segment(attachment_id));
        Ok(self
            .http
            .download(&path, &[], MAX_FILE)
            .await?
            .body
            .to_vec())
    }

    async fn mine(&self) -> Result<Found> {
        let jql = "assignee = currentUser() AND (statusCategory != Done OR updated >= -7d) ORDER BY updated DESC";
        self.search(jql, MAX_MINE).await
    }

    async fn find(&self, search: &str) -> Result<Vec<FoundCard>> {
        let jql = if is_key(search) {
            format!("key = \"{search}\"")
        } else {
            let words = words(search);
            if words.is_empty() {
                return Ok(Vec::new());
            }
            format!("summary ~ \"{words}\" ORDER BY updated DESC")
        };
        match self.search(&jql, MAX_FOUND).await {
            Ok(found) => Ok(found.cards),
            // A key that does not exist is refused, instead of finding nothing.
            Err(e) if e.code == ErrorCode::InvalidInput && is_key(search) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    async fn mentions(&self) -> Result<Vec<FoundCard>> {
        let jql = "comment ~ currentUser() AND updated >= -1d ORDER BY updated DESC";
        Ok(self.search(jql, MAX_FOUND).await?.cards)
    }

    async fn activity(&self, card: &FoundCard) -> Result<Activity> {
        let id = &card.card.id;
        let me = self.my_id().await?;
        let path = issue(id);
        let query = [("fields", "creator,created")];
        let (history, (comments, _), born) = futures::try_join!(
            self.history("", id),
            self.comments(id, &me),
            self.http.get(&path, &query)
        )?;
        let mut events = history.events;
        // The history only starts at the first change.
        events.push(CardEvent {
            id: "created".into(),
            author: parse::user(&born["fields"]["creator"]).unwrap_or_default(),
            at_ms: parse::moment(&born["fields"]["created"]),
            changes: vec![CardFieldChange {
                kind: CardEventKind::Created,
                ..CardFieldChange::default()
            }],
        });
        Ok(Activity { events, comments })
    }

    async fn holds(&self, board_id: &str, card_id: &str) -> Result<bool> {
        if !is_key(card_id) && !card_id.chars().all(|c| c.is_ascii_digit()) {
            return Ok(false);
        }
        let path = format!("rest/software/1.0/board/{}/issue", segment(board_id));
        let jql = format!("issue = \"{card_id}\"");
        let query = [
            ("jql", jql.as_str()),
            ("maxResults", "1"),
            ("fields", "status"),
        ];
        let found = self.http.get(&path, &query).await;
        there(found.map(|f| list(&f["issues"]).next().is_some()))
    }

    async fn locate(&self, card_id: &str, preferred: &[String]) -> Result<String> {
        let query = [("fields", "project")];
        let found = self.http.get(&issue(card_id), &query).await?;
        let project = text(&found["fields"]["project"]["key"]);
        let query = [("projectKeyOrId", project.as_str())];
        let boards = self.paged("rest/agile/1.0/board", &query, "values").await?;
        let boards: Vec<_> = boards.iter().map(|b| text(&b["id"])).collect();
        let chosen = preferred.iter().find(|id| boards.contains(id));
        chosen
            .or(boards.first())
            .cloned()
            .ok_or_else(|| Error::not_found("board"))
    }

    async fn card_types(&self, board_id: &str) -> Result<Vec<CardTypeInfo>> {
        let path = format!("rest/agile/1.0/board/{}/project", segment(board_id));
        let projects = self.paged(&path, &[], "values").await?;
        let mut found = Vec::new();
        for project in projects.iter().filter_map(parse::named) {
            let path = format!(
                "rest/api/3/issue/createmeta/{}/issuetypes",
                segment(&project.id)
            );
            match self.paged(&path, &[], "issueTypes").await {
                Ok(types) => found.extend(
                    types
                        .iter()
                        // A subtask needs a parent, and an epic does not go on a board.
                        .filter(|t| t["subtask"] != true && t["hierarchyLevel"].as_i64() < Some(1))
                        .filter_map(parse::named)
                        .map(|card_type| CardTypeInfo {
                            project: project.clone(),
                            card_type,
                        }),
                ),
                // The board can have projects where this user does not create cards.
                Err(e) if matches!(e.code, ErrorCode::PermissionDenied | ErrorCode::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(found)
    }

    async fn new_card_fields(&self, project_id: &str, type_id: &str) -> Result<Vec<CardField>> {
        self.create_fields(project_id, type_id).await
    }

    async fn create(&self, board_id: &str, card: &NewCard) -> Result<CreateResult> {
        let layout = self.layout(board_id).await?;
        // Checked before creating anything.
        Self::targets(&layout, &card.target)?;
        let mut fields = Map::new();
        if !card.fields.is_empty() {
            for field in self.create_fields(&card.project_id, &card.type_id).await? {
                if let Some(value) = card.fields.get(&field.id) {
                    fields.insert(field.id, parse::field_value(field.kind, value));
                }
            }
        }
        let mut put = |name: &str, value: Value| fields.insert(name.to_owned(), value);
        put("project", json!({ "id": card.project_id }));
        put("issuetype", json!({ "id": card.type_id }));
        put("summary", json!(card.title));
        if !card.description.trim().is_empty() {
            put("description", adf::from_markdown(&card.description));
        }
        if let Some(id) = card.assignee_ids.first() {
            put("assignee", json!({ "accountId": id }));
        }
        if !card.label_ids.is_empty() {
            put("labels", json!(card.label_ids));
        }
        if let Some(id) = &card.priority_id {
            put("priority", json!({ "id": id }));
        }
        if let Some(date) = &card.due {
            put("duedate", json!(date));
        }
        let created = self
            .http
            .post("rest/api/3/issue", &json!({ "fields": fields }))
            .await?;
        let (id, key) = (text(&created["id"]), text(&created["key"]));

        // From here on the card exists, so nothing is an error of the creation.
        let sprint_error = match &card.sprint_id {
            Some(sprint) => self.to_sprint(&id, Some(sprint)).await.err(),
            None => None,
        };
        let request = MoveRequest {
            card_id: id.clone(),
            target: card.target.clone(),
            fields: card.fields.clone(),
            allow_done: card.allow_done,
            next_id: None,
        };
        let stop = match self.settle(&layout, &request).await {
            Ok((_, stop)) => stop,
            Err(error) => Some(MoveStop::Failed { error }),
        };
        let summary = self
            .summary(board_id, &id)
            .await
            .unwrap_or_else(|_| CardSummary {
                url: self
                    .site
                    .as_ref()
                    .map(|site| format!("{site}/browse/{key}")),
                id,
                key,
                title: card.title.clone(),
                ..CardSummary::default()
            });
        Ok(CreateResult {
            card: summary,
            sprint_error,
            stop,
        })
    }

    async fn people(&self, board_id: &str, search: &str) -> Result<Vec<BoardUser>> {
        let path = format!("rest/agile/1.0/board/{}/project", segment(board_id));
        let projects = self.paged(&path, &[], "values").await?;
        let keys: Vec<_> = projects.iter().map(|p| text(&p["key"])).collect();
        let query = [
            ("projectKeys", keys.join(",")),
            ("query", search.trim().to_owned()),
        ];
        let query = query
            .each_ref()
            .map(|(name, value)| (*name, value.as_str()));
        let found = self
            .http
            .get("rest/api/3/user/assignable/multiProjectSearch", &query)
            .await?;
        Ok(list(&found)
            .filter(|u| u["active"] != false)
            .filter_map(parse::user)
            .collect())
    }

    async fn labels(&self, _board_id: &str, search: &str) -> Result<Vec<CardLabel>> {
        let query = [("query", search.trim()), ("maxResults", "50")];
        let found = self.http.get("rest/api/3/label", &query).await?;
        Ok(list(&found["values"])
            .map(|l| CardLabel {
                id: text(l),
                name: text(l),
                color: None,
            })
            .collect())
    }

    async fn priorities(&self, board_id: &str) -> Result<Vec<NamedItem>> {
        let layout = self.layout(board_id).await?;
        let query: Vec<_> = layout
            .project
            .iter()
            .map(|p| ("projectId", p.as_str()))
            .collect();
        let found = self
            .paged("rest/api/3/priority/search", &query, "values")
            .await?;
        Ok(found.iter().filter_map(parse::named).collect())
    }
}
