//! Trello. A list is a column with a single status, and any card goes to any list.
#[cfg(test)]
mod tests;

use super::day;
use crate::provider::{AccountConfig, Activity, BoardProvider, Found, MAX_FILE, NewFile, there};
use async_trait::async_trait;
use hostdeck_client::{Auth, Http, HttpOptions, Upload, segment};
use hostdeck_core::boards::*;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};
use std::sync::{Mutex, PoisonError};

/// Public key that identifies the app to Trello, from <https://trello.com/power-ups/admin>. It is not a
/// secret: it goes in the address the user opens to authorize. Empty until the app is registered.
const APP_KEY: &str = "";
const API: &str = "https://api.trello.com";
const CARD: &str =
    "name,idShort,shortUrl,idList,pos,due,dueComplete,labels,idLabels,dateLastActivity";
/// The most Trello answers at once.
const MAX_CARDS: usize = 1000;
const COMMENTS: usize = 50;
/// Names, in the languages of the app, that mark a blocked card.
const BLOCKED: [&str; 2] = ["Bloqueado", "Blocked"];

pub fn app_key<'a>() -> Option<&'a str> {
    Some(APP_KEY).filter(|key| !key.is_empty())
}

pub struct Trello {
    http: Http,
    blocked_label: String,
    me: Mutex<Option<BoardUser>>,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn user(value: &Value) -> BoardUser {
    BoardUser {
        id: text(&value["id"]),
        name: Some(text(&value["fullName"]))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| text(&value["username"])),
        avatar_url: None,
        mention: value["username"]
            .as_str()
            .map(|name| format!("@{name}"))
            .unwrap_or_default(),
    }
}

fn label(value: &Value) -> CardLabel {
    let color = value["color"].as_str().map(str::to_owned);
    CardLabel {
        id: text(&value["id"]),
        // Many teams only use the colours.
        name: Some(text(&value["name"]))
            .filter(|name| !name.is_empty())
            .or_else(|| color.clone())
            .unwrap_or_default(),
        color,
    }
}

fn is_blocked(label: &CardLabel) -> bool {
    BLOCKED.iter().any(|name| {
        let found = label.name.trim();
        found.to_lowercase() == name.to_lowercase()
    })
}

/// The list as the status. The conclusion is a mark of the card, and not of the list.
fn status(id: String, name: String, done: bool) -> CardStatus {
    CardStatus {
        id,
        name,
        category: if done {
            StatusCategory::Done
        } else {
            StatusCategory::Doing
        },
    }
}

fn card(value: &Value, lists: &[CardStatus]) -> CardSummary {
    let list_id = text(&value["idList"]);
    let name = lists.iter().find(|l| l.id == list_id);
    let name = name.map(|l| l.name.clone()).unwrap_or_default();
    let labels: Vec<_> = list(&value["labels"]).map(label).collect();
    CardSummary {
        id: text(&value["id"]),
        key: value["idShort"]
            .as_u64()
            .map(|n| format!("#{n}"))
            .unwrap_or_default(),
        title: text(&value["name"]),
        url: value["shortUrl"].as_str().map(str::to_owned),
        column_id: Some(list_id.clone()),
        status: status(list_id, name, value["dueComplete"] == true),
        assignees: list(&value["members"]).map(user).collect(),
        flagged: labels.iter().any(is_blocked),
        labels,
        due: value["due"]
            .as_str()
            .and_then(|due| day::of(due, TimeZone::system())),
        updated_ms: value["dateLastActivity"].as_str().and_then(day::millis),
        ..CardSummary::default()
    }
}

fn comment(value: &Value, me: &str) -> CardComment {
    let author = user(&value["memberCreator"]);
    CardComment {
        id: text(&value["id"]),
        mine: !me.is_empty() && author.id == me,
        author,
        text: CardText {
            markdown: text(&value["data"]["text"]),
            editable: true,
        },
        created_ms: value["date"].as_str().and_then(day::millis),
        edited: value["data"]["dateLastEdited"].is_string(),
    }
}

fn checklists(value: &Value) -> Vec<Checklist> {
    let pos = |v: &Value| v["pos"].as_f64().unwrap_or_default();
    let sorted = |value: &Value| {
        let mut items: Vec<_> = list(value).cloned().collect();
        items.sort_by(|a, b| pos(a).total_cmp(&pos(b)));
        items
    };
    sorted(value)
        .iter()
        .map(|c| Checklist {
            id: text(&c["id"]),
            name: text(&c["name"]),
            items: sorted(&c["checkItems"])
                .iter()
                .map(|item| ChecklistItem {
                    id: text(&item["id"]),
                    name: text(&item["name"]),
                    done: item["state"] == "complete",
                })
                .collect(),
        })
        .collect()
}

fn attachment(value: &Value) -> CardAttachment {
    let is_file = value["isUpload"] == true;
    CardAttachment {
        id: text(&value["id"]),
        name: text(&value["name"]),
        mime: text(&value["mimeType"]),
        size: value["bytes"].as_u64(),
        created_ms: value["date"].as_str().and_then(day::millis),
        link: (!is_file).then(|| text(&value["url"])),
    }
}

/// `None` for what says nothing, such as a card that only changed its position.
fn event(value: &Value) -> Option<CardEvent> {
    let data = &value["data"];
    let change = |kind, from: &Value, to: &Value| CardFieldChange {
        kind,
        name: String::new(),
        from: text(from),
        to: text(to),
    };
    let none = &Value::Null;
    let member = &data["member"]["name"];
    let changes = match value["type"].as_str()? {
        "createCard" | "copyCard" | "convertToCardFromCheckItem" => {
            vec![change(CardEventKind::Created, none, &data["list"]["name"])]
        }
        "addMemberToCard" => vec![change(CardEventKind::Assignee, none, member)],
        "removeMemberFromCard" => vec![change(CardEventKind::Assignee, member, none)],
        "addAttachmentToCard" => {
            vec![change(
                CardEventKind::Attachment,
                none,
                &data["attachment"]["name"],
            )]
        }
        "deleteAttachmentFromCard" => {
            vec![change(
                CardEventKind::Attachment,
                &data["attachment"]["name"],
                none,
            )]
        }
        "addChecklistToCard" => {
            vec![change(
                CardEventKind::Checklist,
                none,
                &data["checklist"]["name"],
            )]
        }
        "updateCheckItemStateOnCard" => {
            let item = &data["checkItem"];
            let done = item["state"] == "complete";
            let (from, to) = if done {
                (none, &item["name"])
            } else {
                (&item["name"], none)
            };
            vec![change(CardEventKind::Checklist, from, to)]
        }
        "updateCard" => data["old"]
            .as_object()?
            .iter()
            .filter_map(|(field, old)| {
                let new = &data["card"][field];
                let day =
                    |v: &Value| json!(v.as_str().and_then(|v| day::of(v, TimeZone::system())));
                Some(match field.as_str() {
                    "idList" => change(
                        CardEventKind::Status,
                        &data["listBefore"]["name"],
                        &data["listAfter"]["name"],
                    ),
                    "name" => change(CardEventKind::Title, old, new),
                    "desc" => change(CardEventKind::Description, none, none),
                    "due" => change(CardEventKind::Due, &day(old), &day(new)),
                    _ => return None,
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    (!changes.is_empty()).then(|| CardEvent {
        id: text(&value["id"]),
        author: user(&value["memberCreator"]),
        at_ms: value["date"].as_str().and_then(day::millis),
        changes,
    })
}

/// The first eight digits of an id are the moment it was created.
fn created(id: &str) -> Option<u64> {
    let seconds = u64::from_str_radix(id.get(..8)?, 16).ok()?;
    Some(seconds * 1000)
}

fn due(day: &str) -> Result<String> {
    day::noon(day, TimeZone::system()).map_err(|_| Error::invalid("the date is not valid"))
}

fn unsupported() -> Error {
    Error::new(ErrorCode::Unsupported, "Trello does not have this field")
}

impl Trello {
    pub fn new(config: &AccountConfig) -> Result<Self> {
        Self::at(API, config)
    }

    fn at(base: &str, config: &AccountConfig) -> Result<Self> {
        let own = Some(config.account.api_key.trim()).filter(|key| !key.is_empty());
        let key = own
            .or_else(app_key)
            .ok_or_else(|| Error::invalid("the Trello API key is missing"))?;
        // Both go inside a quoted text of the header.
        let is_code = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric());
        let token = config.token.expose().trim();
        if token.is_empty() || !is_code(token) || !is_code(key) {
            return Err(Error::new(
                ErrorCode::AuthFailed,
                "the key and the token of Trello only have letters and digits",
            ));
        }
        let header = format!("OAuth oauth_consumer_key=\"{key}\", oauth_token=\"{token}\"");
        let auth = Auth::Header("authorization", Secret::new(header));
        let http = Http::new(HttpOptions::new(base, auth))?.hiding(Secret::new(token));
        Ok(Self {
            http,
            blocked_label: config.blocked_label.clone(),
            me: Mutex::default(),
        })
    }

    /// Trello answers 401 both to a token it does not accept and to someone who only may look at the
    /// board. If the token still says who the user is, there is nothing wrong with it.
    async fn told<T>(&self, result: Result<T>) -> Result<T> {
        match result {
            Err(e) if e.code == ErrorCode::AuthFailed => {
                let me = self.http.get("1/members/me", &[("fields", "id")]).await;
                Err(match me {
                    Ok(_) => Error::new(ErrorCode::PermissionDenied, e.message),
                    Err(_) => e,
                })
            }
            result => result,
        }
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.told(self.http.get(path, query).await).await
    }

    async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        self.told(self.http.post(path, body).await).await
    }

    async fn put(&self, path: &str, body: &Value) -> Result<Value> {
        self.told(self.http.put(path, body).await).await
    }

    async fn delete(&self, path: &str) -> Result<()> {
        self.told(self.http.delete(path).await).await
    }

    async fn my_id(&self) -> Result<String> {
        Ok(self.owner().await?.id)
    }

    /// The newest ones, from the oldest.
    async fn comments(&self, card_id: &str, me: &str) -> Result<Vec<CardComment>> {
        let path = format!("1/cards/{}/actions", segment(card_id));
        let found = self.get(&path, &[("filter", "commentCard")]).await?;
        let mut comments: Vec<_> = list(&found).map(|c| comment(c, me)).collect();
        comments.reverse();
        Ok(comments)
    }

    async fn lists(&self, board_id: &str) -> Result<Vec<BoardColumn>> {
        let path = format!("1/boards/{}/lists", segment(board_id));
        let query = [("filter", "open"), ("fields", "name,softLimit")];
        let found = self.get(&path, &query).await?;
        // A number in practice and a text in the documentation.
        let limit = |v: &Value| match v {
            Value::String(text) => text.parse().ok(),
            other => other.as_u64().and_then(|n| u32::try_from(n).ok()),
        };
        Ok(list(&found)
            .map(|l| {
                let (id, name) = (text(&l["id"]), text(&l["name"]));
                BoardColumn {
                    statuses: vec![status(id.clone(), name.clone(), false)],
                    id,
                    name,
                    min: None,
                    max: limit(&l["softLimit"]),
                }
            })
            .collect())
    }

    async fn statuses(&self, board_id: &str) -> Result<Vec<CardStatus>> {
        let lists = self.lists(board_id).await?;
        Ok(lists.into_iter().flat_map(|l| l.statuses).collect())
    }

    async fn read(&self, card_id: &str, more: &str) -> Result<Value> {
        let path = format!("1/cards/{}", segment(card_id));
        let fields = format!("{CARD}{more}");
        let query = [
            ("fields", fields.as_str()),
            ("members", "true"),
            ("member_fields", "fullName,username"),
        ];
        self.get(&path, &query).await
    }

    async fn summary(&self, board_id: &str, card_id: &str) -> Result<CardSummary> {
        let (found, lists) = futures::try_join!(self.read(card_id, ""), self.statuses(board_id))?;
        Ok(card(&found, &lists))
    }

    async fn set(&self, card_id: &str, body: &Value) -> Result<()> {
        let path = format!("1/cards/{}", segment(card_id));
        self.put(&path, body).await.map(drop)
    }

    /// The list as it is now in Trello with only this difference: what others did stays.
    async fn alter(
        &self,
        card_id: &str,
        field: &str,
        add: &[String],
        remove: &[String],
    ) -> Result<()> {
        let now = self.read(card_id, ",idMembers").await?;
        let mut ids: Vec<_> = list(&now[field]).map(text).collect();
        ids.retain(|id| !remove.contains(id));
        let new = add.iter().filter(|id| !ids.contains(id)).cloned();
        let new: Vec<_> = new.collect();
        ids.extend(new);
        self.set(card_id, &json!({ field: ids })).await
    }

    async fn board_labels(&self, board_id: &str) -> Result<Vec<CardLabel>> {
        let path = format!("1/boards/{}/labels", segment(board_id));
        let query = [("fields", "name,color"), ("limit", "1000")];
        Ok(list(&self.get(&path, &query).await?).map(label).collect())
    }

    /// The label is of the board, so the whole team sees it. Other labels are left alone.
    async fn flag(&self, board_id: &str, card_id: &str, on: bool) -> Result<()> {
        let now = self.read(card_id, "").await?;
        let labels: Vec<_> = list(&now["labels"]).map(label).collect();
        let path = format!("1/cards/{}/idLabels", segment(card_id));
        if !on {
            for label in labels.iter().filter(|l| is_blocked(l)) {
                let path = format!("{path}/{}", segment(&label.id));
                self.delete(&path).await?;
            }
            return Ok(());
        }
        if labels.iter().any(is_blocked) {
            return Ok(());
        }
        let known = self.board_labels(board_id).await?;
        let id = match known.into_iter().find(is_blocked) {
            Some(label) => label.id,
            None => {
                let body = json!({ "name": self.blocked_label, "color": "red" });
                let path = format!("1/boards/{}/labels", segment(board_id));
                text(&self.post(&path, &body).await?["id"])
            }
        };
        self.post(&path, &json!({ "value": id })).await.map(drop)
    }

    /// Position between the neighbours, which are cards of the list.
    async fn position(&self, card_id: &str, target: &CardTarget) -> Result<Value> {
        let (neighbour, after) = match (&target.before_id, &target.after_id) {
            (Some(id), _) => (id, false),
            (None, Some(id)) => (id, true),
            (None, None) => return Ok(json!("bottom")),
        };
        let path = format!("1/lists/{}/cards", segment(&target.column_id));
        let found = self.get(&path, &[("fields", "pos")]).await?;
        let mut cards: Vec<_> = list(&found)
            .filter(|c| c["id"] != card_id)
            .filter_map(|c| Some((text(&c["id"]), c["pos"].as_f64()?)))
            .collect();
        cards.sort_by(|a, b| a.1.total_cmp(&b.1));
        let Some(at) = cards.iter().position(|(id, _)| id == neighbour) else {
            // It left the list meanwhile.
            return Ok(json!("bottom"));
        };
        let at = if after { at + 1 } else { at };
        let next = cards.get(at).map(|(_, pos)| *pos);
        let previous = at
            .checked_sub(1)
            .and_then(|i| cards.get(i))
            .map(|(_, p)| *p);
        Ok(match (previous, next) {
            (Some(previous), Some(next)) => json!(f64::midpoint(previous, next)),
            (None, Some(_)) => json!("top"),
            _ => json!("bottom"),
        })
    }
}

#[async_trait]
impl BoardProvider for Trello {
    async fn me(&self) -> Result<BoardUser> {
        let query = [("fields", "fullName,username")];
        let me = user(&self.http.get("1/members/me", &query).await?);
        let mut known = self.me.lock().unwrap_or_else(PoisonError::into_inner);
        *known = Some(me.clone());
        Ok(me)
    }

    async fn owner(&self) -> Result<BoardUser> {
        let known = {
            let me = self.me.lock().unwrap_or_else(PoisonError::into_inner);
            me.clone()
        };
        match known {
            Some(me) => Ok(me),
            None => self.me().await,
        }
    }

    async fn boards(&self) -> Result<Vec<BoardInfo>> {
        let query = [
            ("filter", "open"),
            ("fields", "name,url"),
            ("organization", "true"),
            ("organization_fields", "displayName"),
        ];
        let found = self.get("1/members/me/boards", &query).await?;
        let mut boards: Vec<_> = list(&found).map(info).collect();
        boards.sort_by_key(|b| b.name.to_lowercase());
        Ok(boards)
    }

    async fn board(&self, board_id: &str) -> Result<Board> {
        let path = format!("1/boards/{}", segment(board_id));
        let query = [("fields", "name,url")];
        let (found, columns) = futures::try_join!(self.get(&path, &query), self.lists(board_id))?;
        Ok(Board {
            info: info(&found),
            columns,
            can_rank: true,
            ..Board::default()
        })
    }

    async fn cards(&self, board_id: &str, scope: &CardScope) -> Result<CardPage> {
        if *scope != CardScope::Board {
            return Err(unsupported());
        }
        // Visible: not archived, and neither is the list.
        let path = format!("1/boards/{}/cards/visible", segment(board_id));
        let query = [
            ("fields", CARD),
            ("members", "true"),
            ("member_fields", "fullName,username"),
        ];
        let (found, lists) = futures::try_join!(self.get(&path, &query), self.statuses(board_id))?;
        let mut found: Vec<_> = list(&found).collect();
        found.sort_by(|a, b| {
            let pos = |c: &Value| c["pos"].as_f64().unwrap_or_default();
            pos(a).total_cmp(&pos(b))
        });
        Ok(CardPage {
            truncated: found.len() >= MAX_CARDS,
            cards: found.into_iter().map(|c| card(c, &lists)).collect(),
        })
    }

    async fn card(&self, board_id: &str, card_id: &str) -> Result<Card> {
        let inside = [
            ("fields", "id"),
            ("checklists", "all"),
            ("attachments", "true"),
            ("attachment_fields", "name,mimeType,bytes,date,isUpload,url"),
        ];
        let whole = format!("1/cards/{}", segment(card_id));
        let me = self.my_id().await?;
        let (found, inside, comments, lists) = futures::try_join!(
            self.read(card_id, ",desc"),
            self.get(&whole, &inside),
            self.comments(card_id, &me),
            self.statuses(board_id)
        )?;
        let summary = card(&found, &lists);
        Ok(Card {
            created_ms: created(&summary.id),
            summary,
            description: CardText {
                markdown: text(&found["desc"]),
                editable: true,
            },
            reporter: None,
            more_comments: comments.len() >= COMMENTS,
            comments,
            checklists: checklists(&inside["checklists"]),
            children: Vec::new(),
            attachments: list(&inside["attachments"]).map(attachment).collect(),
        })
    }

    async fn checklist(&self, card_id: &str, change: &ChecklistChange) -> Result<Vec<Checklist>> {
        match change {
            ChecklistChange::Create { name } => {
                let body = json!({ "idCard": card_id, "name": name });
                self.post("1/checklists", &body).await?;
            }
            ChecklistChange::Add { checklist_id, name } => {
                let path = format!("1/checklists/{}/checkItems", segment(checklist_id));
                self.post(&path, &json!({ "name": name })).await?;
            }
            ChecklistChange::Check { item_id, done } => {
                let path = format!(
                    "1/cards/{}/checkItem/{}",
                    segment(card_id),
                    segment(item_id)
                );
                let state = if *done { "complete" } else { "incomplete" };
                self.put(&path, &json!({ "state": state })).await?;
            }
            ChecklistChange::Remove {
                checklist_id,
                item_id,
            } => {
                let path = format!(
                    "1/checklists/{}/checkItems/{}",
                    segment(checklist_id),
                    segment(item_id)
                );
                self.delete(&path).await?;
            }
        }
        let path = format!("1/cards/{}/checklists", segment(card_id));
        Ok(checklists(&self.get(&path, &[]).await?))
    }

    async fn history(&self, _board_id: &str, card_id: &str) -> Result<CardHistory> {
        let path = format!("1/cards/{}/actions", segment(card_id));
        let types = "createCard,copyCard,convertToCardFromCheckItem,updateCard,addMemberToCard,removeMemberFromCard,addAttachmentToCard,deleteAttachmentFromCard,addChecklistToCard,updateCheckItemStateOnCard";
        let query = [("filter", types), ("limit", "100")];
        let found = self.get(&path, &query).await?;
        Ok(CardHistory {
            events: list(&found).filter_map(event).collect(),
            more: list(&found).count() >= 100,
        })
    }

    async fn attach(
        &self,
        _board_id: &str,
        card_id: &str,
        file: NewFile<'_>,
    ) -> Result<CardAttachment> {
        let path = format!("1/cards/{}/attachments", segment(card_id));
        let upload = Upload {
            field: "file",
            file_name: file.name,
            content_type: file.mime,
            bytes: file.bytes,
        };
        let sent = self
            .http
            .upload(&path, &[("name", file.name)], upload)
            .await;
        Ok(attachment(&self.told(sent).await?))
    }

    async fn attachment(
        &self,
        _board_id: &str,
        card_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>> {
        let path = format!(
            "1/cards/{}/attachments/{}",
            segment(card_id),
            segment(attachment_id)
        );
        let found = self.get(&path, &[("fields", "fileName,name")]).await?;
        let name = found["fileName"].as_str().or(found["name"].as_str());
        let path = format!("{path}/download/{}", segment(name.unwrap_or("file")));
        let file = self.http.download(&path, &[], MAX_FILE).await;
        Ok(self.told(file).await?.body.to_vec())
    }

    async fn plan(&self, _board_id: &str, _request: &MoveRequest) -> Result<MovePlan> {
        Ok(MovePlan {
            complete: true,
            ..MovePlan::default()
        })
    }

    async fn move_card(&self, board_id: &str, request: &MoveRequest) -> Result<MoveResult> {
        let target = &request.target;
        let pos = self.position(&request.card_id, target).await?;
        let body = json!({ "idList": target.column_id, "pos": pos });
        self.set(&request.card_id, &body).await?;
        Ok(MoveResult {
            card: self.summary(board_id, &request.card_id).await.ok(),
            ..MoveResult::default()
        })
    }

    async fn edit(
        &self,
        board_id: &str,
        card_id: &str,
        change: &CardChange,
    ) -> Result<CardSummary> {
        match change {
            CardChange::Title { value } => self.set(card_id, &json!({ "name": value })).await?,
            CardChange::Description { markdown, before } => {
                let now = self.read(card_id, ",desc").await?;
                if now["desc"].as_str().unwrap_or_default() != before {
                    return Err(Error::new(
                        ErrorCode::RemoteChanged,
                        "the card was changed in Trello",
                    ));
                }
                self.set(card_id, &json!({ "desc": markdown })).await?;
            }
            CardChange::Assignees { add, remove } => {
                self.alter(card_id, "idMembers", add, remove).await?;
            }
            CardChange::Labels { add, remove } => {
                self.alter(card_id, "idLabels", add, remove).await?;
            }
            CardChange::Due { date } => {
                let date = date.as_deref().map(due).transpose()?;
                self.set(card_id, &json!({ "due": date })).await?;
            }
            CardChange::Flag { on } => self.flag(board_id, card_id, *on).await?,
            CardChange::Priority { .. } | CardChange::Sprint { .. } => return Err(unsupported()),
        }
        self.summary(board_id, card_id).await
    }

    async fn comment(&self, card_id: &str, markdown: &str) -> Result<CardComment> {
        let path = format!("1/cards/{}/actions/comments", segment(card_id));
        let sent = self.post(&path, &json!({ "text": markdown })).await?;
        let mut sent = comment(&sent, "");
        sent.mine = true;
        Ok(sent)
    }

    async fn mine(&self) -> Result<Found> {
        let fields = format!("{CARD},idBoard");
        let cards = [
            ("filter", "visible"),
            ("fields", fields.as_str()),
            ("members", "true"),
            ("member_fields", "fullName,username"),
        ];
        let boards = [
            ("filter", "open"),
            ("fields", "name"),
            ("lists", "open"),
            ("list_fields", "name"),
        ];
        let (cards, boards) = futures::try_join!(
            self.get("1/members/me/cards", &cards),
            self.get("1/members/me/boards", &boards)
        )?;
        let mut found: Vec<_> = list(&cards)
            .filter_map(|c| {
                // Without it, the card is of a board that was closed.
                let board = list(&boards).find(|b| b["id"] == c["idBoard"])?;
                let lists: Vec<_> = list(&board["lists"])
                    .map(|l| status(text(&l["id"]), text(&l["name"]), false))
                    .collect();
                Some(FoundCard {
                    card: card(c, &lists),
                    board_id: Some(text(&c["idBoard"])),
                    place: text(&board["name"]),
                })
            })
            .collect();
        found.sort_by_key(|c| std::cmp::Reverse(c.card.updated_ms));
        Ok(Found {
            truncated: found.len() >= MAX_CARDS,
            cards: found,
        })
    }

    async fn find(&self, search: &str) -> Result<Vec<FoundCard>> {
        let fields = format!("{CARD},idBoard");
        let query = [
            ("query", search),
            ("modelTypes", "cards"),
            ("card_fields", fields.as_str()),
            ("cards_limit", "20"),
            ("card_board", "true"),
            ("card_list", "true"),
            ("card_members", "true"),
            ("partial", "true"),
        ];
        let found = self.get("1/search", &query).await?;
        Ok(list(&found["cards"])
            .map(|c| {
                let in_list = &c["list"];
                let lists = [status(text(&in_list["id"]), text(&in_list["name"]), false)];
                FoundCard {
                    card: card(c, &lists),
                    board_id: Some(text(&c["idBoard"])),
                    place: text(&c["board"]["name"]),
                }
            })
            .collect())
    }

    async fn mentions(&self) -> Result<Vec<FoundCard>> {
        let query = [("filter", "mentionedOnCard"), ("limit", "20")];
        let found = self.get("1/members/me/notifications", &query).await?;
        let mut cards: Vec<FoundCard> = Vec::new();
        for notice in list(&found) {
            let data = &notice["data"];
            let id = text(&data["card"]["id"]);
            let known = cards.iter().any(|c| c.card.id == id);
            let at = notice["date"].as_str().and_then(day::millis);
            if id.is_empty() || known {
                continue;
            }
            cards.push(FoundCard {
                card: CardSummary {
                    id,
                    key: data["card"]["idShort"]
                        .as_u64()
                        .map(|n| format!("#{n}"))
                        .unwrap_or_default(),
                    title: text(&data["card"]["name"]),
                    updated_ms: at,
                    ..CardSummary::default()
                },
                board_id: Some(text(&data["board"]["id"])).filter(|id| !id.is_empty()),
                place: text(&data["board"]["name"]),
            });
        }
        Ok(cards)
    }

    async fn activity(&self, card: &FoundCard) -> Result<Activity> {
        let id = &card.card.id;
        let me = self.my_id().await?;
        let (history, comments) = futures::try_join!(self.history("", id), self.comments(id, &me))?;
        Ok(Activity {
            events: history.events,
            comments,
        })
    }

    async fn holds(&self, board_id: &str, card_id: &str) -> Result<bool> {
        there(self.locate(card_id, &[]).await.map(|id| id == board_id))
    }

    async fn locate(&self, card_id: &str, _preferred: &[String]) -> Result<String> {
        let path = format!("1/cards/{}", segment(card_id));
        let found = self.get(&path, &[("fields", "idBoard")]).await?;
        Ok(text(&found["idBoard"]))
    }

    async fn card_types(&self, board_id: &str) -> Result<Vec<CardTypeInfo>> {
        Ok(vec![CardTypeInfo {
            project: NamedItem {
                id: board_id.to_owned(),
                name: String::new(),
            },
            card_type: NamedItem {
                id: "card".into(),
                name: "Card".into(),
            },
        }])
    }

    async fn new_card_fields(&self, _project_id: &str, _type_id: &str) -> Result<Vec<CardField>> {
        Ok(Vec::new())
    }

    async fn create(&self, board_id: &str, new: &NewCard) -> Result<CreateResult> {
        let mut body = Map::from_iter([
            ("idList".to_owned(), json!(new.target.column_id)),
            ("name".to_owned(), json!(new.title)),
            ("desc".to_owned(), json!(new.description)),
            ("pos".to_owned(), json!("bottom")),
            ("idMembers".to_owned(), json!(new.assignee_ids)),
            ("idLabels".to_owned(), json!(new.label_ids)),
        ]);
        if let Some(date) = &new.due {
            body.insert("due".into(), json!(due(date)?));
        }
        let made = self.post("1/cards", &body.into()).await?;
        // The card exists: without the names of the people it is still better than an error.
        let read = self.summary(board_id, &text(&made["id"])).await;
        Ok(CreateResult {
            card: read.unwrap_or_else(|_| card(&made, &[])),
            ..CreateResult::default()
        })
    }

    async fn people(&self, board_id: &str, search: &str) -> Result<Vec<BoardUser>> {
        let path = format!("1/boards/{}/members", segment(board_id));
        let query = [("fields", "fullName,username")];
        let found = self.get(&path, &query).await?;
        let search = search.trim().to_lowercase();
        Ok(list(&found)
            .map(user)
            .filter(|u| u.name.to_lowercase().contains(&search))
            .collect())
    }

    async fn labels(&self, board_id: &str, search: &str) -> Result<Vec<CardLabel>> {
        let search = search.trim().to_lowercase();
        let mut labels = self.board_labels(board_id).await?;
        labels.retain(|l| l.name.to_lowercase().contains(&search));
        Ok(labels)
    }

    async fn priorities(&self, _board_id: &str) -> Result<Vec<NamedItem>> {
        Ok(Vec::new())
    }
}

fn info(value: &Value) -> BoardInfo {
    BoardInfo {
        id: text(&value["id"]),
        name: text(&value["name"]),
        place: text(&value["organization"]["displayName"]),
        url: value["url"].as_str().map(str::to_owned),
    }
}
