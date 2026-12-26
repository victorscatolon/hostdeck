//! Against recorded answers, written from the documentation of Trello.
use super::*;
use hostdeck_client::testing::Server;

const LISTS: (&str, u16, &str) = (
    "GET /1/boards/b1/lists?",
    200,
    r#"[{"id":"l1","name":"To do","softLimit":null},{"id":"l2","name":"Doing","softLimit":"3"}]"#,
);
const CARD_1: &str = r#"{"id":"5f000000aaaa","idShort":12,"name":"Book the truck","shortUrl":"https://trello.example/c/1","idList":"l1","pos":100,
  "due":"2026-01-10T12:00:00.000Z","dueComplete":false,"labels":[{"id":"g","name":"","color":"green"},{"id":"r","name":"bloqueado","color":"red"}],
  "members":[{"id":"u1","fullName":"Ana","username":"ana"}],"dateLastActivity":"2026-01-01T00:00:00.000Z","desc":"Before *noon*","idLabels":["g","x","r"]}"#;
const CARD_READ: (&str, u16, &str) = ("GET /1/cards/5f000000aaaa?", 200, CARD_1);

fn config(key: &str, token: &str) -> AccountConfig {
    AccountConfig {
        account: BoardAccount {
            tool: BoardTool::Trello,
            api_key: key.into(),
            ..BoardAccount::default()
        },
        token: Secret::new(token),
        blocked_label: "Blocked".into(),
    }
}

fn trello(server: &Server) -> Trello {
    Trello::at(&server.url(), &config("key1", "token1")).unwrap()
}

fn bodies(server: &Server, method: &str, path: &str) -> Vec<Value> {
    server
        .requests()
        .iter()
        .filter(|r| r.method == method && r.target == path)
        .map(|r| serde_json::from_str(&r.body).unwrap_or_default())
        .collect()
}

#[tokio::test]
async fn reads_a_board_in_the_order_of_the_lists() {
    let second = CARD_1
        .replace("5f000000aaaa", "5f000000bbbb")
        .replace("\"pos\":100", "\"pos\":50.5")
        .replace("bloqueado", "home");
    let server = Server::start([
        LISTS,
        (
            "GET /1/boards/b1/cards/visible?",
            200,
            &format!("[{CARD_1},{second}]"),
        ),
        (
            "GET /1/boards/b1?",
            200,
            r#"{"id":"b1","name":"Move","url":"https://trello.example/b/1"}"#,
        ),
    ])
    .await;
    let trello = trello(&server);
    let board = trello.board("b1").await.unwrap();
    assert_eq!(board.columns[1].max, Some(3));
    assert_eq!(board.columns[0].statuses[0].id, "l1");
    let page = trello.cards("b1", &CardScope::Board).await.unwrap();
    let ids: Vec<_> = page.cards.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["5f000000bbbb", "5f000000aaaa"]);
    let card = &page.cards[1];
    assert_eq!((card.key.as_str(), card.flagged), ("#12", true));
    assert_eq!(card.labels[0].name, "green");
    assert_eq!(card.status.name, "To do");
    assert!(!page.cards[0].flagged);
    let header = server.requests()[0]
        .header("authorization")
        .unwrap()
        .to_owned();
    assert_eq!(
        header,
        r#"OAuth oauth_consumer_key="key1", oauth_token="token1""#
    );
    assert!(
        server
            .requests()
            .iter()
            .all(|r| !r.target.contains("token1"))
    );
}

#[tokio::test]
async fn a_card_lands_between_its_neighbours() {
    let server = Server::start([
        LISTS,
        CARD_READ,
        ("PUT /1/cards/5f000000aaaa", 200, "{}"),
        (
            "GET /1/lists/l2/cards?",
            200,
            r#"[{"id":"z","pos":300},{"id":"x","pos":100},{"id":"y","pos":200}]"#,
        ),
    ])
    .await;
    let trello = trello(&server);
    for (before, after) in [
        (Some("y"), None),
        (Some("x"), None),
        (None, Some("z")),
        (None, Some("x")),
        (Some("gone"), None),
        (None, None),
    ] {
        let request = MoveRequest {
            card_id: "5f000000aaaa".into(),
            target: CardTarget {
                column_id: "l2".into(),
                before_id: before.map(str::to_owned),
                after_id: after.map(str::to_owned),
                ..CardTarget::default()
            },
            ..MoveRequest::default()
        };
        assert!(
            trello
                .move_card("b1", &request)
                .await
                .unwrap()
                .stop
                .is_none()
        );
    }
    let sent = bodies(&server, "PUT", "/1/cards/5f000000aaaa");
    let places: Vec<_> = sent.iter().map(|b| b["pos"].clone()).collect();
    let bottom = json!("bottom");
    assert_eq!(
        places,
        [
            json!(150.0),
            json!("top"),
            bottom.clone(),
            json!(150.0),
            bottom.clone(),
            bottom
        ]
    );
    assert!(sent.iter().all(|b| b["idList"] == "l2"));
}

#[tokio::test]
async fn the_flag_is_a_label_of_the_board() {
    let free = CARD_1.replace("bloqueado", "home");
    let server = Server::start([
        LISTS,
        CARD_READ,
        ("GET /1/cards/free?", 200, &free),
        (
            "GET /1/boards/b1/labels?",
            200,
            r#"[{"id":"g","name":"","color":"green"}]"#,
        ),
        ("POST /1/boards/b1/labels", 200, r#"{"id":"new"}"#),
        ("POST /1/cards/free/idLabels", 200, "[]"),
        ("DELETE /1/cards/5f000000aaaa/idLabels/r", 200, "{}"),
    ])
    .await;
    let trello = trello(&server);
    let flag = async |id: &str, on| trello.edit("b1", id, &CardChange::Flag { on }).await;
    flag("free", true).await.unwrap();
    let made = bodies(&server, "POST", "/1/boards/b1/labels");
    assert_eq!(made, [json!({ "name": "Blocked", "color": "red" })]);
    let put = bodies(&server, "POST", "/1/cards/free/idLabels");
    assert_eq!(put, [json!({ "value": "new" })]);
    // Already marked, in another language: nothing to create. Only that label comes off.
    flag("5f000000aaaa", true).await.unwrap();
    flag("5f000000aaaa", false).await.unwrap();
    let writes = server.requests();
    let writes = writes.iter().filter(|r| r.method != "GET").count();
    assert_eq!(writes, 3);
}

#[tokio::test]
async fn reads_edits_comments_and_creates() {
    let said = r#"{"id":"c1","date":"2026-01-02T00:00:00.000Z","data":{"text":"Done"},"memberCreator":{"id":"u1","fullName":"Ana"}}"#;
    let server = Server::start([
        LISTS,
        CARD_READ,
        ("GET /1/members/me", 200, r#"{"id":"u1","fullName":"Ana"}"#),
        (
            "GET /1/cards/5f000000aaaa/actions",
            200,
            &format!("[{said}]"),
        ),
        ("POST /1/cards/5f000000aaaa/actions/comments", 200, said),
        ("PUT /1/cards/5f000000aaaa", 200, "{}"),
        ("POST /1/cards", 200, CARD_1),
    ])
    .await;
    let trello = trello(&server);
    let id = "5f000000aaaa";
    let card = trello.card("b1", id).await.unwrap();
    assert_eq!(card.description.markdown, "Before *noon*");
    assert_eq!(card.created_ms, Some(0x5f00_0000 * 1000));
    assert!(card.comments[0].mine && !card.comments[0].edited);
    assert!(trello.comment(id, "Done").await.unwrap().mine);

    let describe = |before: &str| CardChange::Description {
        markdown: "New".into(),
        before: before.into(),
    };
    let e = trello.edit("b1", id, &describe("Other")).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::RemoteChanged);
    trello
        .edit("b1", id, &describe("Before *noon*"))
        .await
        .unwrap();
    trello
        .edit("b1", id, &CardChange::Due { date: None })
        .await
        .unwrap();
    let sent = bodies(&server, "PUT", "/1/cards/5f000000aaaa");
    assert_eq!(sent, [json!({ "desc": "New" }), json!({ "due": null })]);

    let new = NewCard {
        title: "Book the truck".into(),
        target: CardTarget {
            column_id: "l1".into(),
            ..CardTarget::default()
        },
        ..NewCard::default()
    };
    let made = trello.create("b1", &new).await.unwrap();
    assert_eq!(made.card.assignees[0].name, "Ana");
    let sent = bodies(&server, "POST", "/1/cards");
    assert_eq!(sent[0]["idList"], "l1");
    assert!(sent[0].get("due").is_none());
}

#[test]
fn needs_a_key_and_a_clean_token() {
    let code = |key: &str, token: &str| Trello::new(&config(key, token)).err().map(|e| e.code);
    assert_eq!(code("key", "token"), None);
    assert_eq!(code("key", "a\", x=\"b"), Some(ErrorCode::AuthFailed));
    assert_eq!(code("key", " "), Some(ErrorCode::AuthFailed));
    if app_key().is_none() {
        assert_eq!(code("", "token"), Some(ErrorCode::InvalidInput));
    }
}

#[tokio::test]
async fn only_the_difference_changes_in_a_list() {
    let server =
        Server::start([LISTS, CARD_READ, ("PUT /1/cards/5f000000aaaa", 200, CARD_1)]).await;
    let change = CardChange::Labels {
        add: vec!["n".into(), "r".into()],
        remove: vec!["g".into(), "gone".into()],
    };
    trello(&server)
        .edit("b1", "5f000000aaaa", &change)
        .await
        .unwrap();
    // Here "x" is of someone else, and the user did not see it.
    let sent = bodies(&server, "PUT", "/1/cards/5f000000aaaa");
    assert_eq!(sent, [json!({ "idLabels": ["x", "r", "n"] })]);
}

#[tokio::test]
async fn who_only_looks_is_not_told_that_the_token_is_wrong() {
    let refused = (
        "PUT /1/cards/c",
        401,
        "unauthorized card permission requested",
    );
    let change = CardChange::Title { value: "x".into() };
    let me = ("GET /1/members/me?", 200, r#"{"id":"u1"}"#);
    let server = Server::start([refused, me]).await;
    let e = trello(&server).edit("b1", "c", &change).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied);
    let gone = ("GET /1/members/me?", 401, "invalid token");
    let server = Server::start([refused, gone]).await;
    let e = trello(&server).edit("b1", "c", &change).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::AuthFailed);
}

#[tokio::test]
async fn checklists_files_and_history() {
    let lists = r#"[{"id":"k2","name":"Later","pos":2,"checkItems":[]},{"id":"k1","name":"Before","pos":1,"checkItems":[
      {"id":"i2","name":"Boxes","state":"incomplete","pos":2},{"id":"i1","name":"Tape","state":"complete","pos":1}]}]"#;
    let actions = r#"[
      {"id":"a3","type":"updateCard","date":"2026-01-03T00:00:00.000Z","memberCreator":{"id":"u1","fullName":"Ana","username":"ana"},"data":{"old":{"idList":"l1"},"card":{"idList":"l2"},"listBefore":{"name":"To do"},"listAfter":{"name":"Doing"}}},
      {"id":"a2","type":"updateCard","date":"2026-01-02T00:00:00.000Z","data":{"old":{"pos":1},"card":{"pos":2}}},
      {"id":"a1","type":"createCard","date":"2026-01-01T00:00:00.000Z","data":{"list":{"name":"To do"}}}]"#;
    let file = r#"{"id":"f1","name":"Plan","fileName":"plan 1.pdf","isUpload":true,"mimeType":"application/pdf","bytes":4}"#;
    let server = Server::start([
        ("GET /1/cards/c/checklists", 200, lists),
        ("GET /1/cards/c/actions?", 200, actions),
        (
            "GET /1/cards/c/attachments/f1/download/plan%201.pdf",
            200,
            "data",
        ),
        ("GET /1/cards/c/attachments/f1?", 200, file),
        ("POST /1/cards/c/attachments?name=plan+1.pdf", 200, file),
        ("PUT /1/cards/c/checkItem/i2", 200, "{}"),
        ("POST /1/checklists/k1/checkItems", 200, "{}"),
        ("DELETE /1/checklists/k1/checkItems/i1", 200, "{}"),
    ])
    .await;
    let trello = trello(&server);
    let check = ChecklistChange::Check {
        item_id: "i2".into(),
        done: true,
    };
    let found = trello.checklist("c", &check).await.unwrap();
    assert_eq!(
        (
            found[0].name.as_str(),
            found[0].items[0].name.as_str(),
            found[0].items[0].done
        ),
        ("Before", "Tape", true)
    );
    assert_eq!(
        bodies(&server, "PUT", "/1/cards/c/checkItem/i2"),
        [json!({ "state": "complete" })]
    );
    let add = ChecklistChange::Add {
        checklist_id: "k1".into(),
        name: "Rope".into(),
    };
    trello.checklist("c", &add).await.unwrap();
    let remove = ChecklistChange::Remove {
        checklist_id: "k1".into(),
        item_id: "i1".into(),
    };
    trello.checklist("c", &remove).await.unwrap();

    assert_eq!(trello.attachment("b1", "c", "f1").await.unwrap(), b"data");
    let new = NewFile {
        name: "plan 1.pdf",
        mime: "application/pdf",
        bytes: b"data",
    };
    let sent = trello.attach("b1", "c", new).await.unwrap();
    assert_eq!((sent.name.as_str(), sent.link), ("Plan", None));

    let history = trello.history("b1", "c").await.unwrap();
    let kinds: Vec<_> = history
        .events
        .iter()
        .map(|e| (e.id.as_str(), e.changes[0].kind, e.changes[0].to.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("a3", CardEventKind::Status, "Doing"),
            ("a1", CardEventKind::Created, "To do")
        ]
    );
    assert_eq!(history.events[0].author.mention, "@ana");
}

#[tokio::test]
async fn finds_cards_of_any_board() {
    let card = CARD_1.replacen('{', r#"{"idBoard":"b1","#, 1);
    let lost = CARD_1.replacen('{', r#"{"idBoard":"closed","#, 1);
    let inside = card.replacen(
        '{',
        r#"{"board":{"name":"Move"},"list":{"id":"l1","name":"To do"},"#,
        1,
    );
    let server = Server::start([
        ("GET /1/members/me/cards?", 200, &format!("[{card},{lost}]")),
        (
            "GET /1/members/me/boards?",
            200,
            r#"[{"id":"b1","name":"Move","lists":[{"id":"l1","name":"To do"}]}]"#,
        ),
        ("GET /1/search?query=truck", 200, &format!(r#"{{"cards":[{inside}]}}"#)),
        (
            "GET /1/members/me/notifications?filter=mentionedOnCard",
            200,
            r#"[{"date":"2026-01-02T00:00:00.000Z","data":{"card":{"id":"c9","idShort":4,"name":"Other"},"board":{"id":"b2","name":"Shop"}}},
              {"date":"2026-01-01T00:00:00.000Z","data":{"card":{"id":"c9"}}}]"#,
        ),
        ("GET /1/cards/c9?fields=idBoard", 200, r#"{"idBoard":"b2"}"#),
    ])
    .await;
    let trello = trello(&server);
    for cards in [
        trello.mine().await.unwrap().cards,
        trello.find("truck").await.unwrap(),
    ] {
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].board_id.as_deref(), Some("b1"));
        assert_eq!(cards[0].place, "Move");
        assert_eq!(cards[0].card.status.name, "To do");
    }
    let mentions = trello.mentions().await.unwrap();
    assert_eq!(mentions.len(), 1);
    assert_eq!(
        (mentions[0].card.key.as_str(), mentions[0].place.as_str()),
        ("#4", "Shop")
    );
    assert_eq!(trello.locate("c9", &[]).await.unwrap(), "b2");
}

#[tokio::test]
async fn a_card_is_only_of_its_board() {
    let server = Server::start([("GET /1/cards/c1?", 200, r#"{"id":"c1","idBoard":"b1"}"#)]).await;
    let trello = trello(&server);
    assert!(trello.holds("b1", "c1").await.unwrap());
    assert!(!trello.holds("b2", "c1").await.unwrap());
    assert!(!trello.holds("b1", "nope").await.unwrap());
}
