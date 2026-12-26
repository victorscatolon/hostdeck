//! Against recorded answers, written from the documentation of Atlassian.
use super::*;
use portopus_client::testing::{Request, Server};
use portopus_core::Secret;

const FIELDS: &str = r#"[
  {"id":"customfield_10021","name":"Flagged","schema":{"type":"array","items":"option","custom":"com.atlassian.jira.plugin.system.customfieldtypes:multicheckboxes"}},
  {"id":"customfield_10020","name":"Sprint","schema":{"type":"array","items":"json","custom":"com.pyxis.greenhopper.jira:gh-sprint"}}]"#;
const CONFIG: &str = r#"{"id":7,"name":"Team","type":"scrum","location":{"type":"project","id":"100","key":"AB","name":"App"},
  "columnConfig":{"columns":[{"name":"To Do","statuses":[{"id":"1"}]},{"name":"Doing","max":4,"statuses":[{"id":"2"},{"id":"3"}]},
    {"name":"Test","statuses":[{"id":"4"}]},{"name":"Empty","statuses":[]}]},"ranking":{"rankCustomFieldId":10019}}"#;
const STATUSES: &str = r#"[{"id":"1","name":"To Do","statusCategory":{"key":"new"}},{"id":"2","name":"In Progress","statusCategory":{"key":"indeterminate"}},
  {"id":"3","name":"Review","statusCategory":{"key":"indeterminate"}},{"id":"4","name":"Test","statusCategory":{"key":"done"}}]"#;
const CARD: &str = r#"{"id":"10","key":"AB-1","fields":{"summary":"Slow page","status":{"id":"1","name":"To Do","statusCategory":{"key":"new"}},
  "issuetype":{"id":"3","name":"Task"},"project":{"id":"100"},"assignee":{"accountId":"u1","displayName":"Ana"},"labels":["web"],
  "priority":{"id":"2","name":"High"},"duedate":"2026-02-01","updated":"2026-01-01T03:00:00.000+0300","customfield_10021":[{"id":"5","value":"Impediment"}],
  "customfield_10020":[{"id":36,"state":"closed"},{"id":37,"state":"active"}],"description":null}}"#;
const MYSELF: (&str, u16, &str) = (
    "GET /rest/api/3/myself",
    200,
    r#"{"accountId":"u1","displayName":"Ana"}"#,
);
const FIELD: (&str, u16, &str) = ("GET /rest/api/3/field", 200, FIELDS);
const LAYOUT: (&str, u16, &str) = ("GET /rest/agile/1.0/board/7/configuration", 200, CONFIG);
const STATUS: (&str, u16, &str) = ("GET /rest/api/3/status", 200, STATUSES);

fn jira(server: &Server) -> Jira {
    let account = BoardAccount {
        url: server.url(),
        username: "ana@example.com".into(),
        ..BoardAccount::default()
    };
    Jira::new(&AccountConfig {
        account,
        token: Secret::new("test-token"),
        blocked_label: String::new(),
    })
    .unwrap()
}

fn sent(server: &Server, method: &str, path: &str) -> Vec<Value> {
    let matches = |r: &&Request| r.method == method && r.target.starts_with(path);
    let requests = server.requests();
    let bodies = requests.iter().filter(matches);
    bodies
        .map(|r| serde_json::from_str(&r.body).unwrap_or_default())
        .collect()
}

fn to(column: &str) -> MoveRequest {
    MoveRequest {
        card_id: "10".into(),
        target: CardTarget {
            column_id: column.into(),
            ..CardTarget::default()
        },
        ..MoveRequest::default()
    }
}

#[tokio::test]
async fn reads_the_board() {
    let sprints = r#"{"isLast":true,"values":[{"id":37,"state":"active","name":"Sprint 2","startDate":"2026-01-01T00:00:00.000Z"}]}"#;
    let server = Server::start([
        MYSELF,
        LAYOUT,
        STATUS,
        ("GET /rest/agile/1.0/board/7/sprint", 200, sprints),
    ])
    .await;
    let jira = jira(&server);
    assert_eq!(jira.me().await.unwrap().name, "Ana");
    let board = jira.board("7").await.unwrap();
    let columns: Vec<_> = board
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.statuses.len(), c.max))
        .collect();
    assert_eq!(
        columns,
        [
            ("To Do", 1, None),
            ("Doing", 2, Some(4)),
            ("Test", 1, None),
            ("Empty", 0, None)
        ]
    );
    assert_eq!(board.columns[1].statuses[1].name, "Review");
    assert_eq!(board.sprints[0].start_ms, Some(1_767_225_600_000));
    assert!(board.can_rank);
    let auth = server.requests()[0]
        .header("authorization")
        .map(str::to_owned);
    assert!(auth.unwrap().starts_with("Basic "));
}

#[tokio::test]
async fn a_board_without_sprints_is_not_an_error() {
    let refused = r#"{"errorMessages":["The board does not support sprints"]}"#;
    let server = Server::start([
        LAYOUT,
        STATUS,
        ("GET /rest/agile/1.0/board/7/sprint", 400, refused),
    ])
    .await;
    assert!(jira(&server).board("7").await.unwrap().sprints.is_empty());
}

#[tokio::test]
async fn reads_every_page_of_cards() {
    let first = format!(r#"{{"isLast":false,"nextPageToken":"n2","issues":[{CARD}]}}"#);
    let second = r#"{"isLast":true,"issues":[{"id":"11","key":"AB-2","fields":{"summary":"b","flagged":false,"sprint":{"id":37},"status":{"id":"9","name":"Other"}}}]}"#;
    let server = Server::start([
        FIELD,
        LAYOUT,
        STATUS,
        ("GET /rest/software/1.0/board/7/issue?fields=summary%2Cstatus%2Cissuetype%2Cproject%2Cassignee%2Clabels%2Cpriority%2Cduedate%2Cparent%2Cupdated%2Cflagged%2Csprint%2Ccustomfield_10021%2Ccustomfield_10020&maxResults=100&jql=sprint+in+openSprints%28%29&nextPageToken=n2", 200, second),
        ("GET /rest/software/1.0/board/7/issue", 200, &first),
    ])
    .await;
    let page = jira(&server).cards("7", &CardScope::Board).await.unwrap();
    assert_eq!(page.cards.len(), 2);
    let card = &page.cards[0];
    assert_eq!(
        (card.key.as_str(), card.column_id.as_deref()),
        ("AB-1", Some("0"))
    );
    assert_eq!(card.sprint_id.as_deref(), Some("37"));
    assert_eq!(card.url, Some(format!("{}/browse/AB-1", server.url())));
    assert_eq!(card.updated_ms, Some(1_767_225_600_000));
    assert!(card.flagged && !page.cards[1].flagged && !page.truncated);
    assert_eq!(page.cards[1].column_id, None);
}

#[tokio::test]
async fn plans_through_statuses_learned_from_other_cards() {
    let steps = |to: &str, category: &str| {
        format!(
            r#"{{"transitions":[{{"id":"t{to}","name":"go","to":{{"id":"{to}","name":"{to}","statusCategory":{{"key":"{category}"}}}},
            "fields":{{"resolution":{{"name":"Resolution","required":true,"schema":{{"type":"resolution"}},"allowedValues":[{{"id":"1","name":"Done"}}]}},
            "comment":{{"name":"Comment","required":false,"schema":{{"type":"comments-page"}}}}}}}}]}}"#
        )
    };
    let found = |id: &str, status: &str| {
        format!(
            r#"{{"isLast":true,"issues":[{{"id":"{id}","fields":{{"status":{{"id":"{status}"}}}}}}]}}"#
        )
    };
    let (one, two, three) = (
        steps("2", "indeterminate"),
        steps("3", "indeterminate"),
        steps("4", "done"),
    );
    let (in_two, in_three) = (found("22", "2"), found("33", "3"));
    let statuses = r#"[{"id":"3","statuses":[{"id":"1"},{"id":"2"},{"id":"3"},{"id":"4"}]},{"id":"8","statuses":[{"id":"77"}]}]"#;
    let search = "GET /rest/api/3/search/jql?jql=project+%3D+%22100%22+AND+issuetype+%3D+%223%22+AND+status+%3D+%22";
    let (search_two, search_three) = (format!("{search}2"), format!("{search}3"));
    let server = Server::start([
        LAYOUT,
        STATUS,
        ("GET /rest/api/3/issue/10/transitions", 200, &one),
        ("GET /rest/api/3/issue/22/transitions", 200, &two),
        ("GET /rest/api/3/issue/33/transitions", 200, &three),
        ("GET /rest/api/3/issue/10", 200, CARD),
        ("GET /rest/api/3/project/100/statuses", 200, statuses),
        (&search_two, 200, &in_two),
        (&search_three, 200, &in_three),
        ("GET /rest/api/3/search/jql", 200, r#"{"issues":[]}"#),
    ])
    .await;
    let jira = jira(&server);
    let plan = jira.plan("7", &to("2")).await.unwrap();
    let path: Vec<_> = plan.steps.iter().map(|s| s.to.id.as_str()).collect();
    assert_eq!(path, ["2", "3", "4"]);
    assert!(plan.complete && !plan.through_done);
    assert_eq!(plan.steps[0].fields.len(), 1);
    assert_eq!(plan.steps[0].fields[0].kind, CardFieldKind::Option);
    // Nothing was written, and the second time the map is ready.
    let count = server.requests().len();
    assert!(server.requests().iter().all(|r| r.method == "GET"));
    jira.plan("7", &to("2")).await.unwrap();
    assert_eq!(server.requests().len(), count + 2);
    assert_eq!(
        jira.plan("7", &to("3")).await.unwrap_err().code,
        ErrorCode::InvalidInput
    );
}

#[tokio::test]
async fn reorders_without_changing_the_status() {
    let steps = r#"{"transitions":[]}"#;
    let failed = r#"{"entries":[{"issueId":10,"status":503,"errors":["try again later"]}]}"#;
    let server = Server::start([
        FIELD,
        LAYOUT,
        STATUS,
        ("GET /rest/api/3/issue/10/transitions", 200, steps),
        ("GET /rest/api/3/issue/10", 200, CARD),
        (
            "PUT /rest/agile/1.0/issue/rank | \"rankBeforeIssue\":\"11\"",
            204,
            "",
        ),
        ("PUT /rest/agile/1.0/issue/rank", 207, failed),
    ])
    .await;
    let jira = jira(&server);
    let mut request = to("0");
    request.target.before_id = Some("11".into());
    let moved = jira.move_card("7", &request).await.unwrap();
    assert!(moved.steps.is_empty() && moved.stop.is_none());
    request.target.before_id = Some("12".into());
    let e = jira.move_card("7", &request).await.unwrap_err();
    assert!(e.message.contains("try again later"));
}

#[tokio::test]
async fn a_card_that_cannot_go_on_is_still_created() {
    let steps =
        r#"{"transitions":[{"id":"t2","name":"Start","to":{"id":"2","name":"In Progress"}}]}"#;
    let meta = r#"{"total":2,"fields":[{"fieldId":"customfield_1","name":"Notes","required":true,"schema":{"type":"string","custom":"x:textarea"}},
      {"fieldId":"summary","name":"Summary","required":true,"schema":{"type":"string"}}]}"#;
    let server = Server::start([
        FIELD,
        LAYOUT,
        STATUS,
        (
            "GET /rest/api/3/issue/createmeta/100/issuetypes/3",
            200,
            meta,
        ),
        ("GET /rest/api/3/issue/10/transitions", 200, steps),
        (
            "POST /rest/api/3/issue/10/transitions",
            400,
            r#"{"errorMessages":["Not allowed"]}"#,
        ),
        ("GET /rest/api/3/issue/10", 200, CARD),
        ("POST /rest/api/3/issue", 201, r#"{"id":"10","key":"AB-1"}"#),
        (
            "POST /rest/agile/1.0/sprint/37/issue",
            403,
            r#"{"errorMessages":["No"]}"#,
        ),
    ])
    .await;
    let note = CardFieldValue::Text {
        value: "**why**".into(),
    };
    let card = NewCard {
        project_id: "100".into(),
        type_id: "3".into(),
        title: "Slow page".into(),
        assignee_ids: vec!["u1".into()],
        sprint_id: Some("37".into()),
        target: to("1").target,
        fields: CardFieldValues::from([("customfield_1".into(), note)]),
        ..NewCard::default()
    };
    let result = jira(&server).create("7", &card).await.unwrap();
    assert_eq!(result.card.key, "AB-1");
    assert_eq!(
        result.sprint_error.unwrap().code,
        ErrorCode::PermissionDenied
    );
    assert!(
        matches!(result.stop, Some(MoveStop::Failed { error }) if error.message.contains("Not allowed"))
    );
    let created: Vec<_> = sent(&server, "POST", "/rest/api/3/issue")
        .into_iter()
        .filter(|b| b["fields"].is_object())
        .collect();
    assert_eq!(created.len(), 1);
    let fields = &created[0]["fields"];
    assert_eq!(fields["assignee"]["accountId"], "u1");
    assert_eq!(fields["customfield_1"]["type"], "doc");
    assert!(fields.get("description").is_none());
}

#[tokio::test]
async fn edits_one_field_at_a_time() {
    let meta =
        r#"{"fields":{"customfield_10021":{"allowedValues":[{"id":"5","value":"Impediment"}]}}}"#;
    let server = Server::start([
        FIELD,
        LAYOUT,
        STATUS,
        ("GET /rest/api/3/issue/10/editmeta", 200, meta),
        ("GET /rest/api/3/issue/10", 200, CARD),
        ("PUT /rest/api/3/issue/10", 204, ""),
        ("POST /rest/agile/1.0/backlog/issue", 204, ""),
    ])
    .await;
    let jira = jira(&server);
    let edit = async |change: CardChange| jira.edit("7", "10", &change).await.map(|_| ());
    edit(CardChange::Flag { on: true }).await.unwrap();
    edit(CardChange::Flag { on: false }).await.unwrap();
    edit(CardChange::Assignees {
        add: vec![],
        remove: vec!["u1".into()],
    })
    .await
    .unwrap();
    edit(CardChange::Labels {
        add: vec!["a".into()],
        remove: vec!["b".into()],
    })
    .await
    .unwrap();
    edit(CardChange::Sprint { id: None }).await.unwrap();
    let text = |before: &str| CardChange::Description {
        markdown: "hi".into(),
        before: before.into(),
    };
    let old = edit(text("someone else had written this")).await;
    assert_eq!(old.unwrap_err().code, ErrorCode::RemoteChanged);
    edit(text("")).await.unwrap();
    let sent = sent(&server, "PUT", "/rest/api/3/issue/10");
    assert_eq!(sent.len(), 5);
    assert_eq!(
        sent[0]["fields"]["customfield_10021"],
        json!([{ "id": "5" }])
    );
    assert_eq!(sent[1]["fields"], json!({ "customfield_10021": null }));
    assert_eq!(sent[2]["fields"], json!({ "assignee": null }));
    assert_eq!(
        sent[3]["update"]["labels"],
        json!([{ "add": "a" }, { "remove": "b" }])
    );
    assert_eq!(sent[4]["fields"]["description"]["type"], "doc");
}

#[tokio::test]
async fn reads_a_card_and_comments_on_it() {
    let comment = |id: u8, author: &str| {
        format!(
            r#"{{"id":"{id}","author":{{"accountId":"{author}","displayName":"x"}},"body":{{"type":"doc","version":1,"content":[]}},
          "created":"2026-01-01T00:00:00.000+0000","updated":"2026-01-01T00:00:00.000+0000"}}"#
        )
    };
    let comments = format!(
        r#"{{"total":60,"comments":[{},{}]}}"#,
        comment(2, "u1"),
        comment(1, "u2")
    );
    let made = comment(3, "u1");
    let server = Server::start([
        MYSELF,
        FIELD,
        LAYOUT,
        STATUS,
        ("GET /rest/api/3/issue/10/comment", 200, &comments),
        ("POST /rest/api/3/issue/10/comment", 201, &made),
        ("GET /rest/api/3/issue/10", 200, CARD),
    ])
    .await;
    let jira = jira(&server);
    let card = jira.card("7", "10").await.unwrap();
    let ids: Vec<_> = card
        .comments
        .iter()
        .map(|c| (c.id.as_str(), c.mine))
        .collect();
    assert_eq!(ids, [("1", false), ("2", true)]);
    assert!(card.more_comments && card.description.editable);
    assert!(!card.comments[0].edited);
    assert!(
        jira.comment("10", "ok [@Bia](mention:u2)")
            .await
            .unwrap()
            .mine
    );
    let body = &sent(&server, "POST", "/rest/api/3/issue/10/comment")[0]["body"];
    assert_eq!(body["content"][0]["content"][1]["attrs"]["id"], "u2");
}

#[tokio::test]
async fn a_refused_token_is_not_shown() {
    let server = Server::start([(
        "GET /rest/api/3/myself",
        401,
        r#"{"message":"bad test-token"}"#,
    )])
    .await;
    let e = jira(&server).me().await.unwrap_err();
    assert_eq!(e.code, ErrorCode::AuthFailed);
    assert!(!e.message.contains("test-token"), "{}", e.message);
}

#[tokio::test]
async fn an_address_of_something_else_is_not_a_network_error() {
    let server = Server::start([("GET /", 200, r#"{"hello":"world"}"#)]).await;
    let e = jira(&server).me().await.unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidInput);
}

#[tokio::test]
async fn a_question_to_the_user_keeps_the_workflow_already_read() {
    const STEPS: &str = r#"{"transitions":[{"id":"9","name":"Finish","isAvailable":true,"to":{"id":"4","name":"Test","statusCategory":{"key":"done"}},
      "fields":{"resolution":{"name":"Resolution","required":true,"hasDefaultValue":false,"schema":{"type":"resolution"},"allowedValues":[{"id":"1","name":"Done"}]}}}]}"#;
    let server = Server::start([
        LAYOUT,
        STATUS,
        FIELD,
        ("GET /rest/api/3/issue/10/transitions", 200, STEPS),
        ("GET /rest/api/3/issue/10", 200, CARD),
    ])
    .await;
    let jira = jira(&server);
    let column = jira.layout("7").await.unwrap().columns[2].id.clone();
    let moved = jira.move_card("7", &to(&column)).await.unwrap();
    assert!(matches!(moved.stop, Some(MoveStop::Fields { .. })));
    let kept = lock(&jira.workflows).values().any(|w| w.knows("1"));
    assert!(kept);
}

#[tokio::test]
async fn a_team_managed_board_with_sprints_only_shows_the_active_one() {
    let config = CONFIG.replace("\"scrum\"", "\"simple\"");
    let sprints = r#"{"isLast":true,"values":[{"id":37,"state":"active","name":"Sprint 2"},{"id":38,"state":"future","name":"Sprint 3"}]}"#;
    let server = Server::start([
        FIELD,
        ("GET /rest/agile/1.0/board/7/configuration", 200, &config),
        STATUS,
        ("GET /rest/agile/1.0/board/7/sprint", 200, sprints),
        (
            "GET /rest/software/1.0/board/7/issue?",
            200,
            r#"{"issues":[],"isLast":true}"#,
        ),
    ])
    .await;
    let jira = jira(&server);
    assert!(jira.board("7").await.unwrap().active_only);
    jira.cards("7", &CardScope::Board).await.unwrap();
    let requests = server.requests();
    let asked = &requests.last().unwrap().target;
    assert!(asked.contains("jql=sprint+in+openSprints%28%29"), "{asked}");

    let server = Server::start([
        ("GET /rest/agile/1.0/board/7/configuration", 200, &config),
        STATUS,
        (
            "GET /rest/agile/1.0/board/7/sprint",
            200,
            r#"{"isLast":true,"values":[]}"#,
        ),
    ])
    .await;
    assert!(!self::jira(&server).board("7").await.unwrap().active_only);
}

#[tokio::test]
async fn files_subtasks_and_history() {
    let whole = CARD.replace(
        "\"description\":null",
        r#""description":null,"subtasks":[{"id":"11","key":"AB-2","fields":{"summary":"Measure","status":{"id":"4","name":"Test","statusCategory":{"key":"done"}}}}],
        "attachment":[{"id":"900","filename":"a.png","mimeType":"image/png","size":4,"created":"2026-01-01T00:00:00.000+0000"}]"#,
    );
    let change = |id: u32, items: &str| {
        format!(
            r#"{{"id":"{id}","author":{{"accountId":"u1","displayName":"Ana"}},"created":"2026-01-01T00:00:00.000+0000","items":[{items}]}}"#
        )
    };
    let status = change(
        2,
        r#"{"field":"status","from":"1","fromString":"To Do","to":"2","toString":"Doing"},{"field":"Rank","toString":"Ranked higher"}"#,
    );
    let rank = change(3, r#"{"field":"Rank","toString":"Ranked higher"}"#);
    let last = format!(
        r#"{{"total":230,"values":[{},{status},{rank}]}}"#,
        change(
            1,
            r#"{"field":"Team size","fromString":null,"toString":"3"}"#
        )
    );
    let server = Server::start([
        MYSELF,
        FIELD,
        LAYOUT,
        STATUS,
        (
            "GET /rest/api/3/issue/10/comment",
            200,
            r#"{"comments":[],"total":0}"#,
        ),
        (
            "GET /rest/api/3/issue/10/changelog?startAt=130&",
            200,
            &last,
        ),
        (
            "GET /rest/api/3/issue/10/changelog?",
            200,
            r#"{"total":230,"values":[]}"#,
        ),
        (
            "GET /rest/api/3/issue/createmeta/100/issuetypes",
            200,
            r#"{"total":2,"issueTypes":[{"id":"3","subtask":false},{"id":"9","subtask":true}]}"#,
        ),
        ("GET /rest/api/3/issue/10", 200, &whole),
        (
            "POST /rest/api/3/issue/10/attachments",
            200,
            r#"[{"id":"901","filename":"b.txt","mimeType":"text/plain","size":2}]"#,
        ),
        ("POST /rest/api/3/issue", 201, r#"{"id":"12","key":"AB-3"}"#),
        ("GET /rest/api/3/attachment/content/900", 200, "data"),
    ])
    .await;
    let jira = jira(&server);
    let card = jira.card("7", "10").await.unwrap();
    assert_eq!(
        (
            card.children[0].key.as_str(),
            card.children[0].status.category
        ),
        ("AB-2", StatusCategory::Done)
    );
    assert_eq!(
        (card.attachments[0].mime.as_str(), card.attachments[0].size),
        ("image/png", Some(4))
    );
    assert_eq!(jira.attachment("7", "10", "900").await.unwrap(), b"data");
    let file = NewFile {
        name: "b.txt",
        mime: "text/plain",
        bytes: b"hi",
    };
    assert_eq!(jira.attach("7", "10", file).await.unwrap().id, "901");
    let requests = server.requests();
    let sent = requests
        .iter()
        .find(|r| r.target.ends_with("/attachments"))
        .unwrap();
    assert_eq!(sent.header("x-atlassian-token"), Some("no-check"));

    // It cannot be read back here, and is still a card.
    let child = jira.add_child("7", "10", "Measure again").await.unwrap();
    assert_eq!(
        (child.key.as_str(), child.title.as_str()),
        ("AB-3", "Measure again")
    );

    let history = jira.history("7", "10").await.unwrap();
    assert!(history.more);
    let kinds: Vec<_> = history
        .events
        .iter()
        .map(|e| (e.id.as_str(), e.changes[0].kind, e.changes.len()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("2", CardEventKind::Status, 1),
            ("1", CardEventKind::Other, 1)
        ]
    );
    assert_eq!(history.events[0].changes[0].to, "Doing");
}

#[tokio::test]
async fn finds_cards_of_any_board() {
    let card = CARD.replace(
        r#""project":{"id":"100"}"#,
        r#""project":{"id":"100","name":"App"}"#,
    );
    let found = format!(r#"{{"isLast":true,"issues":[{card}]}}"#);
    let server = Server::start([
        FIELD,
        (
            "GET /rest/api/3/search/jql?jql=assignee+%3D+currentUser%28%29",
            200,
            &found,
        ),
        (
            "GET /rest/api/3/search/jql?jql=key+%3D+%22zz-9%22",
            400,
            r#"{"errorMessages":["does not exist"]}"#,
        ),
        (
            "GET /rest/api/3/search/jql?jql=summary+%7E+%22a+b+OR+c*%22",
            200,
            &found,
        ),
        (
            "GET /rest/api/3/search/jql?jql=comment+%7E+currentUser%28%29",
            200,
            &found,
        ),
    ])
    .await;
    let jira = jira(&server);
    let mine = jira.mine().await.unwrap();
    assert!(!mine.truncated);
    let card = &mine.cards[0];
    assert_eq!(
        (card.card.key.as_str(), card.place.as_str()),
        ("AB-1", "App")
    );
    assert_eq!(card.board_id, None);
    assert!(jira.find("zz-9").await.unwrap().is_empty());
    // Nothing typed can become an operator.
    assert_eq!(jira.find("a\" b\\ OR c~").await.unwrap().len(), 1);
    assert!(jira.find("\"*").await.unwrap().is_empty());
    assert_eq!(jira.mentions().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_card_found_opens_in_a_known_board() {
    let boards = r#"{"isLast":true,"values":[{"id":3},{"id":7}]}"#;
    let server = Server::start([
        (
            "GET /rest/api/3/issue/10?fields=project",
            200,
            r#"{"fields":{"project":{"key":"AB"}}}"#,
        ),
        ("GET /rest/agile/1.0/board?projectKeyOrId=AB", 200, boards),
    ])
    .await;
    let jira = jira(&server);
    assert_eq!(jira.locate("10", &["7".into()]).await.unwrap(), "7");
    assert_eq!(jira.locate("10", &["9".into()]).await.unwrap(), "3");
}

#[tokio::test]
async fn tells_the_news_since_the_mark() {
    let found = format!(r#"{{"isLast":true,"issues":[{CARD}]}}"#);
    let changes = r#"{"total":1,"values":[{"id":"70","author":{"accountId":"u2","displayName":"Bea"},"created":"2026-01-01T00:00:00.000+0000",
      "items":[{"field":"status","fieldId":"status","fromString":"To Do","toString":"Doing"}]}]}"#;
    let server = Server::start([
        MYSELF,
        FIELD,
        ("GET /rest/api/3/search/jql?jql=assignee", 200, &found),
        ("GET /rest/api/3/search/jql?jql=comment", 403, "{}"),
        ("GET /rest/api/3/issue/10/changelog", 200, changes),
        ("GET /rest/api/3/issue/10/comment", 200, r#"{"total":0,"comments":[]}"#),
        ("GET /rest/api/3/issue/10?fields=creator", 200, r#"{"fields":{"creator":{"accountId":"u2","displayName":"Bea"},"created":"2025-01-01T00:00:00.000+0000"}}"#),
    ])
    .await;
    let jira = jira(&server);
    let first = crate::news::inbox(&jira, None).await.unwrap();
    assert_eq!((first.cards.len(), first.news.len()), (1, 0));
    // Nothing changed: the card is not read again.
    let same = crate::news::inbox(&jira, Some(first.mark.clone()))
        .await
        .unwrap();
    assert!(same.news.is_empty());
    assert!(
        !server
            .requests()
            .iter()
            .any(|r| r.target.contains("changelog"))
    );
    let mut mark = first.mark;
    mark.cards.insert("10".into(), 1);
    let next = crate::news::inbox(&jira, Some(mark)).await.unwrap();
    let news: Vec<_> = next
        .news
        .iter()
        .map(|n| (n.kind, n.author.name.as_str(), n.status.as_str()))
        .collect();
    assert_eq!(
        news,
        [
            (CardNewsKind::Moved, "Bea", "Doing"),
            (CardNewsKind::Assigned, "Bea", "")
        ]
    );
}

#[tokio::test]
async fn a_card_is_only_of_the_boards_that_have_it() {
    let server = Server::start([
        (
            "GET /rest/software/1.0/board/7/issue?",
            200,
            r#"{"issues":[{"id":"10"}]}"#,
        ),
        (
            "GET /rest/software/1.0/board/8/issue?",
            200,
            r#"{"issues":[]}"#,
        ),
        (
            "GET /rest/software/1.0/board/9/issue?",
            400,
            r#"{"errorMessages":["no such issue"]}"#,
        ),
        ("GET /rest/software/1.0/board/5/issue?", 401, "{}"),
    ])
    .await;
    let jira = jira(&server);
    assert!(jira.holds("7", "AB-1").await.unwrap());
    assert!(jira.holds("7", "10").await.unwrap());
    assert!(!jira.holds("8", "AB-1").await.unwrap());
    assert!(!jira.holds("9", "AB-1").await.unwrap());
    // What is not an id never becomes part of the query.
    let before = server.requests().len();
    assert!(!jira.holds("7", "\" OR key != \"").await.unwrap());
    assert_eq!(server.requests().len(), before);
    assert!(jira.holds("5", "AB-1").await.is_err());
}
