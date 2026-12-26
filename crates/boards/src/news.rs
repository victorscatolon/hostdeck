//! What other people did in the cards of the owner of the token, by comparing two readings.
use crate::provider::{Activity, BoardProvider, Found};
use futures::StreamExt;
use hostdeck_core::boards::*;
use hostdeck_core::{ErrorCode, Result};
use std::collections::{BTreeMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

/// Cards read at each time. The others wait for the next one.
const MAX_READ: usize = 12;
const PARALLEL: usize = 3;
/// How late a change can appear in the search of the tool.
const LATE_MS: u64 = 10 * 60 * 1000;

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Whether the text calls this person. The part of the mention with the id counts, since the name can change.
fn calls(me: &BoardUser, text: &str) -> bool {
    let text = text.to_lowercase();
    let mention = me.mention.to_lowercase();
    if let Some(at) = mention.find("(mention:") {
        return text.contains(&mention[at..]);
    }
    !mention.is_empty()
        && text.match_indices(&mention).any(|(at, found)| {
            let next = text[at + found.len()..].chars().next();
            !next.is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
}

fn read(
    me: &BoardUser,
    card: &FoundCard,
    mine: bool,
    since: u64,
    activity: &Activity,
) -> Vec<CardNews> {
    let news = |id: &str, kind, author: &BoardUser, at_ms, status: &str| CardNews {
        id: format!("{}:{id}", card.card.id),
        kind,
        card: card.clone(),
        author: author.clone(),
        at_ms,
        status: status.to_owned(),
    };
    let new = |at: Option<u64>| at.is_some_and(|at| at > since);
    let mut found = Vec::new();
    for comment in activity.comments.iter().filter(|c| !c.mine) {
        if !new(comment.created_ms) {
            continue;
        }
        let kind = if calls(me, &comment.text.markdown) {
            CardNewsKind::Mentioned
        } else if mine {
            CardNewsKind::Commented
        } else {
            continue;
        };
        let (author, at) = (&comment.author, comment.created_ms);
        found.push(news(&comment.id, kind, author, at, ""));
    }
    if !mine {
        return found;
    }
    // Of each kind only the last matters: it says how the card is now.
    let last = |matches: &dyn Fn(&CardFieldChange) -> bool| {
        let changes = activity.events.iter().filter(|e| new(e.at_ms));
        let changes = changes.flat_map(|e| e.changes.iter().map(move |c| (e, c)));
        changes
            .filter(|(_, change)| matches(change))
            .max_by_key(|(event, _)| event.at_ms)
            .filter(|(event, _)| event.author.id != me.id)
    };
    let to_me = |c: &CardFieldChange| match c.kind {
        CardEventKind::Assignee => !me.name.is_empty() && c.to.contains(&me.name),
        // Created already with this person.
        CardEventKind::Created => true,
        _ => false,
    };
    if let Some((event, _)) = last(&to_me) {
        let (author, at) = (&event.author, event.at_ms);
        found.push(news(&event.id, CardNewsKind::Assigned, author, at, ""));
    }
    if let Some((event, change)) = last(&|c| c.kind == CardEventKind::Status) {
        let (author, at) = (&event.author, event.at_ms);
        let id = format!("{}:status", event.id);
        found.push(news(&id, CardNewsKind::Moved, author, at, &change.to));
    }
    found
}

/// Failures that say nothing about a single card.
fn stops(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::AuthFailed
            | ErrorCode::Network
            | ErrorCode::Timeout
            | ErrorCode::RateLimited
            | ErrorCode::Cancelled
    )
}

/// Without a mark there are no news, only the starting point.
pub async fn inbox(provider: &dyn BoardProvider, mark: Option<InboxMark>) -> Result<BoardInbox> {
    let started = now();
    let Found { cards, truncated } = provider.mine().await?;
    let mentions = match provider.mentions().await {
        Ok(found) => found,
        Err(e) if stops(e.code) => return Err(e),
        // Some companies do not allow everything: the rest still works.
        Err(_) => Vec::new(),
    };
    let ids: HashSet<&str> = cards.iter().map(|c| c.card.id.as_str()).collect();
    let others = mentions
        .iter()
        .filter(|c| !ids.contains(c.card.id.as_str()));
    let all: Vec<_> = cards
        .iter()
        .map(|c| (c, true))
        .chain(others.map(|c| (c, false)))
        .collect();
    let changed_at = |card: &FoundCard| card.card.updated_ms.unwrap_or_default();
    let mut next: BTreeMap<String, u64> = all
        .iter()
        .map(|(c, _)| (c.card.id.clone(), changed_at(c)))
        .collect();
    let mut at_ms = started;
    let mut news = Vec::new();
    if let Some(mark) = mark {
        let known = |card: &FoundCard| mark.cards.get(&card.card.id).copied();
        let late = mark.at_ms.saturating_sub(LATE_MS);
        let mut changed: Vec<_> = all
            .iter()
            .filter(|(c, _)| changed_at(c) > known(c).unwrap_or(late))
            .copied()
            .collect();
        changed.sort_by_key(|(c, _)| changed_at(c));
        for (card, _) in changed.iter().skip(MAX_READ) {
            match known(card) {
                Some(before) => next.insert(card.card.id.clone(), before),
                None => {
                    at_ms = mark.at_ms;
                    next.remove(&card.card.id)
                }
            };
        }
        changed.truncate(MAX_READ);
        let me = provider.owner().await?;
        let read = changed.into_iter().map(|(card, mine)| {
            let (me, since) = (&me, known(card).unwrap_or(late));
            async move {
                match provider.activity(card).await {
                    Ok(activity) => Ok(read(me, card, mine, since, &activity)),
                    Err(e) if stops(e.code) => Err(e),
                    Err(_) => Ok(Vec::new()),
                }
            }
        });
        let read: Vec<_> = read.collect();
        let mut read = futures::stream::iter(read).buffered(PARALLEL);
        while let Some(found) = read.next().await {
            news.extend(found?);
        }
        news.sort_by_key(|n| std::cmp::Reverse(n.at_ms));
    }
    Ok(BoardInbox {
        cards,
        truncated,
        news,
        mark: InboxMark { cards: next, at_ms },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, name: &str) -> BoardUser {
        BoardUser {
            id: id.into(),
            name: name.into(),
            mention: format!("[@{name}](mention:{id})"),
            ..BoardUser::default()
        }
    }

    fn event(id: &str, author: &str, at: u64, kind: CardEventKind, to: &str) -> CardEvent {
        CardEvent {
            id: id.into(),
            author: person(author, author),
            at_ms: Some(at),
            changes: vec![CardFieldChange {
                kind,
                to: to.into(),
                ..CardFieldChange::default()
            }],
        }
    }

    fn comment(id: &str, mine: bool, at: u64, text: &str) -> CardComment {
        CardComment {
            id: id.into(),
            mine,
            created_ms: Some(at),
            text: CardText {
                markdown: text.into(),
                editable: true,
            },
            ..CardComment::default()
        }
    }

    fn kinds(activity: &Activity, mine: bool) -> Vec<(CardNewsKind, String)> {
        let me = person("u1", "Ana");
        let found = read(&me, &FoundCard::default(), mine, 100, activity);
        found.into_iter().map(|n| (n.kind, n.status)).collect()
    }

    #[test]
    fn tells_only_what_others_did_after_the_mark() {
        use CardEventKind::{Assignee, Status, Title};
        use CardNewsKind::{Assigned, Commented, Mentioned, Moved};
        let activity = Activity {
            events: vec![
                event("1", "u2", 90, Assignee, "Ana"),
                event("2", "u2", 110, Status, "Doing"),
                event("3", "u2", 120, Status, "Test"),
                event("4", "u2", 130, Assignee, "Ana"),
                event("5", "u2", 140, Title, "x"),
            ],
            comments: vec![
                comment("a", false, 50, "old"),
                comment("b", true, 150, "mine"),
                comment("c", false, 150, "hi"),
                comment("d", false, 160, "hi [@Ana Maria](mention:U1)"),
            ],
        };
        let none = String::new;
        assert_eq!(
            kinds(&activity, true),
            [
                (Commented, none()),
                (Mentioned, none()),
                (Assigned, none()),
                (Moved, "Test".into())
            ]
        );
        assert_eq!(kinds(&activity, false), [(Mentioned, none())]);
    }

    #[test]
    fn what_i_did_last_silences_what_came_before() {
        let activity = Activity {
            events: vec![
                event("1", "u2", 110, CardEventKind::Status, "Doing"),
                event("2", "u1", 120, CardEventKind::Status, "Done"),
            ],
            comments: Vec::new(),
        };
        assert_eq!(kinds(&activity, true), []);
    }

    #[test]
    fn a_card_created_for_me_is_assigned() {
        let created = |author| Activity {
            events: vec![event("1", author, 110, CardEventKind::Created, "New")],
            comments: Vec::new(),
        };
        assert_eq!(kinds(&created("u2"), true).len(), 1);
        assert_eq!(kinds(&created("u1"), true).len(), 0);
    }

    #[test]
    fn a_user_name_is_not_the_start_of_another() {
        let me = BoardUser {
            mention: "@ana".into(),
            ..BoardUser::default()
        };
        assert!(calls(&me, "see @Ana, please"));
        assert!(calls(&me, "@anabel @ana"));
        assert!(!calls(&me, "@anabel"));
        assert!(!calls(&BoardUser::default(), "@ana"));
    }
}
