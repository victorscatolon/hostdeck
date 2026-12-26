//! Against recorded answers, written from the documentation of Azure DevOps.
use super::*;
use hostdeck_client::testing::Server;
use hostdeck_core::Secret;

type Route<'a> = (&'a str, u16, &'a str);

const ID: &str = "p1/t1/b1";
const BOARD: Route = (
    "GET /p1/t1/_apis/work/boards/b1?",
    200,
    r#"{"id":"b1","name":"Stories","columns":[
      {"id":"c1","name":"New","itemLimit":0,"columnType":"incoming","stateMappings":{"Bug":"New","User Story":"New"}},
      {"id":"c2","name":"Work","itemLimit":5,"isSplit":true,"columnType":"inProgress","stateMappings":{"Bug":"Active","User Story":"Active"}},
      {"id":"c3","name":"Test","itemLimit":3,"isSplit":false,"columnType":"inProgress","stateMappings":{"Bug":"Resolved","User Story":"Active"}},
      {"id":"c4","name":"Closed","itemLimit":0,"columnType":"outgoing","stateMappings":{"Bug":"Closed","User Story":"Closed"}}],
     "rows":[{"id":"r0","name":null},{"id":"r1","name":"Expedite"}],
     "fields":{"columnField":{"referenceName":"WEF_1_Kanban.Column"},"doneField":{"referenceName":"WEF_1_Kanban.Column.Done"},"rowField":{"referenceName":"WEF_1_Kanban.Lane"}}}"#,
);
const BACKLOG: Route = (
    "GET /p1/t1/_apis/work/backlogconfiguration?",
    200,
    r#"{"backlogFields":{"typeFields":{"Order":"Microsoft.VSTS.Common.StackRank"}},
     "portfolioBacklogs":[{"defaultWorkItemType":{"name":"Feature"}}],"requirementBacklog":{"defaultWorkItemType":{"name":"User Story"}},"taskBacklog":{"defaultWorkItemType":{"name":"Task"}},
     "workItemTypeMappedStates":[{"workItemTypeName":"User Story","states":{"New":"Proposed","Active":"InProgress","Closed":"Completed"}}]}"#,
);
const AREAS: Route = (
    "GET /p1/t1/_apis/work/teamsettings/teamfieldvalues?",
    200,
    r#"{"field":{"referenceName":"System.AreaPath"},"defaultValue":"Shop\\O'Neil","values":[{"value":"Shop\\O'Neil","includeChildren":true}]}"#,
);
const ITERATIONS: Route = (
    "GET /p1/t1/_apis/work/teamsettings/iterations?",
    200,
    r#"{"value":[{"id":"i1","name":"S1","path":"Shop\\S1","attributes":{"timeFrame":"past"}},
      {"id":"i2","name":"S2","path":"Shop\\S2","attributes":{"startDate":"2026-01-05T00:00:00Z","finishDate":"2026-01-16T00:00:00Z","timeFrame":"current"}}]}"#,
);
const SETTINGS: Route = (
    "GET /p1/t1/_apis/work/teamsettings?",
    200,
    r#"{"backlogIteration":{"id":"i0","name":"Shop","path":"Shop"}}"#,
);
const TEAM: Route = (
    "GET /_apis/projects/p1/teams/t1?",
    200,
    r#"{"id":"t1","name":"Web team","projectName":"Shop"}"#,
);
const FIELDS: Route = (
    "GET /p1/_apis/wit/fields?",
    200,
    r#"{"value":[{"referenceName":"Microsoft.VSTS.Common.Priority","type":"integer"},{"referenceName":"Microsoft.VSTS.Scheduling.DueDate","type":"dateTime"},
      {"referenceName":"Custom.Cause","type":"string"},{"referenceName":"Custom.Hours","type":"integer"}]}"#,
);
const STORY_FIELDS: Route = (
    "GET /p1/_apis/wit/workitemtypes/User%20Story/fields?",
    200,
    r#"{"value":[{"referenceName":"System.Title","name":"Title","alwaysRequired":true},{"referenceName":"System.Description","name":"Description"},
      {"referenceName":"System.AreaPath","name":"Area Path"},{"referenceName":"System.State","name":"State"},{"referenceName":"Custom.Team","name":"Squad","alwaysRequired":true,"defaultValue":"A"},
      {"referenceName":"Microsoft.VSTS.Common.Priority","name":"Priority","allowedValues":["1","2"],"defaultValue":"2","alwaysRequired":true},
      {"referenceName":"Microsoft.VSTS.Scheduling.DueDate","name":"Due"},
      {"referenceName":"Custom.Hours","name":"Hours","alwaysRequired":true,"allowedValues":[]},
      {"referenceName":"Custom.Cause","name":"Cause","allowedValues":["Code","Plan"]}]}"#,
);
const ITEM: &str = r#"{"id":12,"rev":7,"fields":{"System.Title":"Pay by card","System.WorkItemType":"User Story","System.State":"Active","System.Tags":"web; bloqueado",
  "System.AssignedTo":{"displayName":"Ana","uniqueName":"Ana@Shop.test","id":"g1"},"System.IterationPath":"Shop\\S2","System.Parent":3,"System.ChangedDate":"2026-01-06T10:00:00.5Z",
  "Microsoft.VSTS.Common.Priority":2,"Microsoft.VSTS.Common.StackRank":100.5,"WEF_1_Kanban.Column":"Work","WEF_1_Kanban.Column.Done":true,"WEF_1_Kanban.Lane":"Expedite",
  "System.Description":"<div>Every <b>card</b></div>","System.CreatedDate":"2026-01-01T00:00:00Z"}}"#;
const READ: Route = ("GET /p1/_apis/wit/workitems/12?", 200, ITEM);
const PARENT: Route = (
    r#"POST /p1/_apis/wit/workitemsbatch | "ids":[3]"#,
    200,
    r#"{"value":[{"id":3,"fields":{"System.Title":"Payments"}}]}"#,
);
const WRITTEN: Route = ("PATCH /p1/_apis/wit/workitems/12?", 200, ITEM);

macro_rules! server {
    ($($route:expr),* $(,)?) => {
        Server::start([$($route,)* BOARD, BACKLOG, AREAS, ITERATIONS, SETTINGS, TEAM, FIELDS, STORY_FIELDS, PARENT]).await
    };
}

fn azure(server: &Server) -> Azure {
    Azure::new(&AccountConfig {
        account: BoardAccount {
            tool: BoardTool::AzureDevops,
            url: server.url(),
            ..BoardAccount::default()
        },
        token: Secret::new("pat1"),
        blocked_label: "Blocked".into(),
    })
    .unwrap()
}

fn bodies(server: &Server, method: &str, path: &str) -> Vec<Value> {
    server
        .requests()
        .iter()
        .filter(|r| r.method == method && r.target.starts_with(path))
        .map(|r| serde_json::from_str(&r.body).unwrap_or_default())
        .collect()
}

/// What a JSON Patch writes, by field.
fn written(patch: &Value) -> HashMap<String, Value> {
    list(patch)
        .map(|op| {
            let path = text(&op["path"]);
            (path.replace("/fields/", ""), op["value"].clone())
        })
        .collect()
}

fn to(column: &str) -> MoveRequest {
    MoveRequest {
        card_id: "12".into(),
        target: CardTarget {
            column_id: column.into(),
            ..CardTarget::default()
        },
        ..MoveRequest::default()
    }
}

#[tokio::test]
async fn reads_a_board_and_its_cards() {
    let second = ITEM
        .replace("\"id\":12", "\"id\":9")
        .replace("WEF_1", "WEF_other")
        .replace("System.Parent", "Other");
    let batch = format!(r#"{{"value":[{second},{ITEM}]}}"#);
    let server = server!(
        (
            "POST /p1/t1/_apis/wit/wiql?",
            200,
            r#"{"workItems":[{"id":12},{"id":9},{"id":77}]}"#
        ),
        (
            r#"POST /p1/_apis/wit/workitemsbatch | "ids":[12,9,77]"#,
            200,
            batch.as_str()
        ),
    );
    let azure = azure(&server);
    let board = azure.board(ID).await.unwrap();
    assert_eq!(
        (board.info.name.as_str(), board.info.place.as_str()),
        ("Web team – Stories", "Shop")
    );
    assert!(
        board
            .info
            .url
            .unwrap()
            .ends_with("/Shop/_boards/board/t/Web%20team/Stories")
    );
    let columns: Vec<_> = board
        .columns
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.max))
        .collect();
    assert_eq!(
        columns,
        [
            ("c1", "New", None),
            ("c2", "Work · Doing", None),
            ("c2:done", "Work · Done", None),
            ("c3", "Test", Some(3)),
            ("c4", "Closed", None)
        ]
    );
    assert_eq!(board.lanes[1].name, "Expedite");
    let sprints: Vec<_> = board.sprints.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(sprints, ["i2"]);

    let page = azure.cards(ID, &CardScope::Board).await.unwrap();
    let card = &page.cards[0];
    assert_eq!((page.cards.len(), card.key.as_str()), (2, "#12"));
    assert_eq!(card.column_id.as_deref(), Some("c2:done"));
    assert_eq!(card.lane_id.as_deref(), Some("r1"));
    assert_eq!(card.sprint_id.as_deref(), Some("i2"));
    assert_eq!(
        (card.assignees[0].id.as_str(), card.flagged),
        ("ana@shop.test", true)
    );
    assert_eq!(card.parent.as_ref().unwrap().name, "Payments");
    assert_eq!(card.status.category, StatusCategory::Doing);
    // One that has never been on the board goes by its state.
    assert_eq!(page.cards[1].column_id.as_deref(), Some("c2"));
    assert_eq!(page.cards[1].lane_id.as_deref(), Some("r0"));

    let query = text(&bodies(&server, "POST", "/p1/t1/_apis/wit/wiql")[0]["query"]);
    assert!(
        query.contains(r"[System.AreaPath] UNDER 'Shop\O''Neil'"),
        "{query}"
    );
    assert!(
        query.contains(
            "[System.State] IN ('Active', 'New', 'Resolved') OR ([System.State] IN ('Closed') AND"
        ),
        "{query}"
    );
    assert!(query.ends_with("ORDER BY [Microsoft.VSTS.Common.StackRank] ASC, [System.Id] ASC"));
    let asked = &bodies(&server, "POST", "/p1/_apis/wit/workitemsbatch")[0]["fields"];
    assert!(asked.to_string().contains("DueDate") && !asked.to_string().contains("TargetDate"));
}

#[tokio::test]
async fn a_move_is_a_single_change() {
    let rank = |id: u32, n: f64| {
        format!(r#"{{"value":[{{"id":{id},"fields":{{"Microsoft.VSTS.Common.StackRank":{n}}}}}]}}"#)
    };
    let (at, beyond) = (rank(20, 40.0), rank(21, 30.0));
    let server = server!(
        READ,
        WRITTEN,
        (
            r#"POST /p1/_apis/wit/workitemsbatch | "ids":[20]"#,
            200,
            at.as_str()
        ),
        (
            r#"POST /p1/_apis/wit/workitemsbatch | "ids":[21]"#,
            200,
            beyond.as_str()
        ),
        (
            "POST /p1/t1/_apis/wit/wiql?",
            200,
            r#"{"workItems":[{"id":21}]}"#
        ),
    );
    let mut request = to("c4");
    request.target.before_id = Some("20".into());
    request.target.lane_id = Some("r0".into());
    let moved = azure(&server).move_card(ID, &request).await.unwrap();
    assert!(moved.stop.is_none() && moved.card.is_some());
    assert_eq!(moved.steps[0].to.category, StatusCategory::Done);
    let sent = bodies(&server, "PATCH", "/p1/_apis/wit/workitems/12");
    assert_eq!(sent.len(), 1);
    let set = written(&sent[0]);
    assert_eq!(set["System.State"], "Closed");
    assert_eq!(set["WEF_1_Kanban.Column"], "Closed");
    assert_eq!(set["WEF_1_Kanban.Lane"], "");
    assert_eq!(set["Microsoft.VSTS.Common.StackRank"], 35.0);
    let requests = server.requests();
    let patch = requests.iter().find(|r| r.method == "PATCH").unwrap();
    assert_eq!(
        patch.header("content-type"),
        Some("application/json-patch+json")
    );

    // The state is the same in this column, so it is not written.
    let moved = azure(&server).move_card(ID, &to("c2")).await.unwrap();
    assert!(moved.steps.is_empty());
    let set = written(&bodies(&server, "PATCH", "/p1/_apis/wit/workitems/12")[1]);
    assert_eq!(set.len(), 2);
    assert_eq!(set["WEF_1_Kanban.Column.Done"], false);
}

#[tokio::test]
async fn stops_for_the_fields_a_state_requires() {
    let refused = r#"{"message":"TF401320: Rule Error for field Cause.","customProperties":{"RuleValidationErrors":[
      {"fieldReferenceName":"Custom.Cause","fieldStatusFlags":"required, hasValues, limitedToValues, invalidEmpty"}]}}"#;
    let server = server!(
        READ,
        ("PATCH /p1/_apis/wit/workitems/12? | Code", 200, ITEM),
        ("PATCH /p1/_apis/wit/workitems/12?", 400, refused),
    );
    let azure = azure(&server);
    let mut request = to("c4");
    let stopped = azure.move_card(ID, &request).await.unwrap();
    let Some(MoveStop::Fields { transition }) = stopped.stop else {
        panic!("{stopped:?}")
    };
    assert_eq!(transition.name, "Closed");
    assert_eq!(transition.fields[0].kind, CardFieldKind::Option);
    let value = CardFieldValue::Option { id: "Code".into() };
    request.fields.insert("Custom.Cause".into(), value);
    assert!(azure.move_card(ID, &request).await.unwrap().stop.is_none());
}

#[test]
fn only_a_missing_value_can_be_filled_in() {
    let said = |flags: &[&str]| {
        let errors: Vec<_> = flags
            .iter()
            .map(|f| json!({ "fieldReferenceName": "A", "fieldStatusFlags": f }))
            .collect();
        missing_fields(&json!({ "customProperties": { "RuleValidationErrors": errors } })).len()
    };
    assert_eq!(said(&["required, invalidEmpty"]), 1);
    assert_eq!(said(&["required", "invalidListValue"]), 0);
    assert_eq!(missing_fields(&Value::Null).len(), 0);
}

#[tokio::test]
async fn edits_without_undoing_what_others_did() {
    let server = server!(READ, WRITTEN);
    let azure = azure(&server);
    let edit = async |change: CardChange| azure.edit(ID, "12", &change).await;
    let labels = CardChange::Labels {
        add: vec!["Web".into(), "new".into()],
        remove: vec!["gone".into()],
    };
    edit(labels).await.unwrap();
    edit(CardChange::Flag { on: true }).await.unwrap();
    edit(CardChange::Flag { on: false }).await.unwrap();
    let describe = |before: &str| CardChange::Description {
        markdown: "**new**".into(),
        before: before.into(),
    };
    let old = edit(describe("other")).await.unwrap_err();
    assert_eq!(old.code, ErrorCode::RemoteChanged);
    edit(describe("Every **card**")).await.unwrap();
    edit(CardChange::Sprint { id: None }).await.unwrap();
    edit(CardChange::Assignees {
        add: vec![],
        remove: vec!["ana@shop.test".into()],
    })
    .await
    .unwrap();
    edit(CardChange::Due { date: None }).await.unwrap();
    let sent = bodies(&server, "PATCH", "/p1/_apis/wit/workitems/12");
    let sets: Vec<_> = sent.iter().map(written).collect();
    // It was already flagged, under the name in another language.
    assert_eq!(sets.len(), 6);
    assert_eq!(
        sent[0][0],
        json!({ "op": "test", "path": "/rev", "value": 7 })
    );
    assert_eq!(sets[0][TAGS], "web; bloqueado; new");
    assert_eq!(sets[1][TAGS], "web");
    assert_eq!(sets[2][DESCRIPTION], "<p><strong>new</strong></p>");
    assert_eq!(sets[3][ITERATION], "Shop");
    assert_eq!(sets[4][ASSIGNED], "");
    assert_eq!(sets[5][DUE[0]], Value::Null);
}

#[tokio::test]
async fn gives_up_when_the_card_keeps_changing() {
    let server = server!(READ, ("PATCH /p1/_apis/wit/workitems/12?", 412, "{}"));
    let e = azure(&server)
        .edit(ID, "12", &CardChange::Flag { on: false })
        .await;
    assert_eq!(e.unwrap_err().code, ErrorCode::RemoteChanged);
    assert_eq!(bodies(&server, "PATCH", "/p1/").len(), 2);
}

#[tokio::test]
async fn opens_a_card_and_comments() {
    let said = r#"{"id":2,"version":1,"text":"<div>Second</div>","createdBy":{"displayName":"Bea","uniqueName":"bea@shop.test"},"createdDate":"2026-01-03T00:00:00Z"}"#;
    let comments = format!(
        r#"{{"totalCount":2,"comments":[{said},{{"id":1,"version":2,"text":"First, in *Markdown*","format":"markdown","createdBy":{{"displayName":"Ana","uniqueName":"ANA@shop.test"}},"createdDate":"2026-01-02T00:00:00Z"}}]}}"#
    );
    let server = server!(
        READ,
        (
            "GET /p1/_apis/wit/workItems/12/comments?",
            200,
            comments.as_str()
        ),
        ("POST /Shop/_apis/wit/workItems/12/comments?", 200, said),
        (
            "GET /_apis/wit/workitems/12?",
            200,
            r#"{"id":12,"fields":{"System.TeamProject":"Shop"}}"#
        ),
        (
            "GET /_apis/connectionData?",
            200,
            r#"{"authenticatedUser":{"id":"g1","providerDisplayName":"Ana","properties":{"Account":{"$type":"System.String","$value":"Ana@shop.test"}}}}"#
        ),
    );
    let azure = azure(&server);
    let card = azure.card(ID, "12").await.unwrap();
    assert_eq!(card.description.markdown, "Every **card**");
    let texts: Vec<_> = card
        .comments
        .iter()
        .map(|c| (c.text.markdown.as_str(), c.mine, c.edited))
        .collect();
    assert_eq!(
        texts,
        [
            ("First, in *Markdown*", true, true),
            ("Second", false, false)
        ]
    );
    assert!(azure.comment("12", "a < b").await.unwrap().mine);
    let sent = bodies(&server, "POST", "/Shop/_apis/wit/workItems/12/comments");
    assert_eq!(sent, [json!({ "text": "<p>a &lt; b</p>" })]);
}

#[tokio::test]
async fn creates_in_the_sprint_and_then_moves() {
    let made = ITEM
        .replace("\"Active\"", "\"New\"")
        .replace("WEF_1", "WEF_other");
    let server = server!(
        (
            "POST /p1/_apis/wit/workitems/$User%20Story?",
            200,
            made.as_str()
        ),
        WRITTEN
    );
    let azure = azure(&server);
    let types = azure.card_types(ID).await.unwrap();
    assert_eq!(types[0].card_type.name, "User Story");
    let fields = azure.new_card_fields("p1", "User Story").await.unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(
        (fields[0].id.as_str(), fields[0].kind),
        ("Custom.Hours", CardFieldKind::Number)
    );
    let new = |column: &str| NewCard {
        type_id: "User Story".into(),
        title: "Pay by card".into(),
        sprint_id: Some("i2".into()),
        target: to(column).target,
        fields: CardFieldValues::from([(
            "Custom.Hours".into(),
            CardFieldValue::Number { value: 3.0 },
        )]),
        ..NewCard::default()
    };
    azure.create(ID, &new("c1")).await.unwrap();
    assert!(bodies(&server, "PATCH", "/p1/").is_empty());
    let created = azure.create(ID, &new("c3")).await.unwrap();
    assert!(created.stop.is_none());
    assert_eq!(created.card.status.name, "Active");
    let set = written(&bodies(&server, "POST", "/p1/_apis/wit/workitems/$")[0]);
    assert_eq!(set[ITERATION], r"Shop\S2");
    assert_eq!(set[AREA], r"Shop\O'Neil");
    assert_eq!(set["Custom.Hours"], "3");
    assert_eq!(
        written(&bodies(&server, "PATCH", "/p1/")[0])["WEF_1_Kanban.Column"],
        "Test"
    );
}

#[tokio::test]
async fn lists_the_boards_of_every_team_in_reach() {
    let teams = r#"{"value":[{"id":"t1","name":"Web","projectId":"p1","projectName":"Shop"},{"id":"t2","name":"New","projectId":"p2","projectName":"Lab"},
      {"id":"t3","name":"Ops","projectId":"p3","projectName":"Shop"}]}"#;
    let start = async |status: u16| {
        Server::start([
            ("GET /_apis/teams?", 200, teams),
            (
                "GET /p1/t1/_apis/work/boards?",
                200,
                r#"{"value":[{"id":"b1","name":"Stories"},{"id":"b2","name":"Epics"}]}"#,
            ),
            (
                "GET /p2/",
                status,
                r#"{"message":"TF400499: You have not set your team field."}"#,
            ),
            (
                "GET /p3/t3/_apis/work/boards?",
                200,
                r#"{"value":[{"id":"b3","name":"Tasks"}]}"#,
            ),
        ])
        .await
    };
    for of_the_team in [400, 403, 404, 409] {
        let server = start(of_the_team).await;
        let boards = azure(&server).boards().await.unwrap();
        let names: Vec<_> = boards
            .iter()
            .map(|b| (b.id.as_str(), b.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("p3/t3/b3", "Ops – Tasks"),
                ("p1/t1/b2", "Web – Epics"),
                ("p1/t1/b1", "Web – Stories")
            ]
        );
        assert_eq!(
            server.requests()[0].header("authorization"),
            Some("Basic OnBhdDE=")
        );
    }
    for (of_all, code) in [
        (401, ErrorCode::AuthFailed),
        (429, ErrorCode::RateLimited),
        (503, ErrorCode::Network),
    ] {
        let server = start(of_all).await;
        assert_eq!(azure(&server).boards().await.unwrap_err().code, code);
    }
}

#[tokio::test]
async fn the_page_to_sign_in_means_a_bad_token() {
    for status in [203, 302, 401] {
        let server = Server::start([("GET /", status, "<html></html>")]).await;
        let e = azure(&server).me().await.unwrap_err();
        assert_eq!(e.code, ErrorCode::AuthFailed, "{status}");
    }
}

#[test]
fn the_address_of_any_page_gives_the_organization() {
    let of = |url: &str| organization(url).ok();
    let shop = Some("https://dev.azure.com/shop".to_owned());
    assert_eq!(of("https://dev.azure.com/shop/Web%20App/_boards?x=1"), shop);
    assert_eq!(of(" HTTPS://dev.azure.com/shop "), shop);
    assert_eq!(of("https://dev.azure.com/"), None);
    assert_eq!(
        of("https://shop.visualstudio.com").as_deref(),
        Some("https://shop.visualstudio.com")
    );
    assert!(parts("a/b").is_err() && parts("a/b/c/d").is_err());
}

#[tokio::test]
async fn files_children_and_history() {
    let relations = r#""relations":[
      {"rel":"System.LinkTypes.Hierarchy-Forward","url":"https://dev.azure.test/o/_apis/wit/workItems/30"},
      {"rel":"System.LinkTypes.Related","url":"https://dev.azure.test/o/_apis/wit/workItems/31"},
      {"rel":"AttachedFile","url":"https://dev.azure.test/o/_apis/wit/attachments/f-1","attributes":{"name":"a b.png","resourceSize":4,"resourceCreatedDate":"2026-01-02T00:00:00Z"}}],"fields""#;
    let whole = ITEM.replacen("\"fields\"", relations, 1);
    let child = r#"{"id":30,"fields":{"System.Title":"Read the card","System.WorkItemType":"Task","System.State":"Closed"}}"#;
    let updates = r#"{"value":[
      {"id":1,"rev":1,"revisedBy":{"displayName":"Ana","uniqueName":"ana@shop.test"},"fields":{"System.State":{"newValue":"New"},"System.ChangedDate":{"newValue":"2026-01-01T00:00:00Z"}}},
      {"id":2,"rev":2,"revisedBy":{"displayName":"Bea"},"fields":{"System.Watermark":{"oldValue":1,"newValue":2}}},
      {"id":3,"rev":3,"revisedBy":{"displayName":"Bea","uniqueName":"bea@shop.test"},"revisedDate":"9999-01-01T00:00:00Z","fields":{
        "System.AssignedTo":{"newValue":{"displayName":"Ana"}},"System.IterationPath":{"oldValue":"Shop","newValue":"Shop\\S2"},"System.Description":{"newValue":"<p>x</p>"}},
        "relations":{"added":[{"rel":"AttachedFile","attributes":{"name":"a.png"}}]}}]}"#;
    let children = format!(r#"{{"value":[{child}]}}"#);
    let server = server!(
        (
            "GET /p1/_apis/wit/workitems/12?%24expand=relations",
            200,
            whole.as_str()
        ),
        READ,
        (
            "PATCH /p1/_apis/wit/workitems/12?%24expand=relations",
            200,
            whole.as_str()
        ),
        (
            r#"POST /p1/_apis/wit/workitemsbatch | "ids":[30]"#,
            200,
            children.as_str()
        ),
        ("POST /p1/_apis/wit/workitems/$Task?", 200, child),
        (
            "GET /p1/_apis/wit/workItems/12/comments?",
            200,
            r#"{"comments":[]}"#
        ),
        ("GET /p1/_apis/wit/workItems/12/updates?", 200, updates),
        ("GET /p1/_apis/wit/attachments/f-1?", 200, "data"),
        (
            "POST /p1/_apis/wit/attachments?",
            201,
            r#"{"id":"f-1","url":"https://dev.azure.test/o/_apis/wit/attachments/f-1"}"#
        ),
        (
            "GET /_apis/connectionData?",
            200,
            r#"{"authenticatedUser":{"id":"g1","providerDisplayName":"Ana"}}"#
        ),
    );
    let azure = azure(&server);
    let card = azure.card(ID, "12").await.unwrap();
    assert_eq!(
        (card.children.len(), card.children[0].key.as_str()),
        (1, "#30")
    );
    let file = &card.attachments[0];
    assert_eq!(
        (file.id.as_str(), file.name.as_str(), file.size),
        ("f-1", "a b.png", Some(4))
    );
    assert_eq!(azure.attachment(ID, "12", "f-1").await.unwrap(), b"data");

    let new = NewFile {
        name: "a b.png",
        mime: "image/png",
        bytes: b"data",
    };
    assert_eq!(azure.attach(ID, "12", new).await.unwrap().id, "f-1");
    let requests = server.requests();
    let sent = requests
        .iter()
        .find(|r| r.target.starts_with("/p1/_apis/wit/attachments?"))
        .unwrap();
    assert!(sent.target.contains("fileName=a+b.png") && sent.body == "data");

    azure.add_child(ID, "12", "Read the card").await.unwrap();
    let sent = &bodies(&server, "POST", "/p1/_apis/wit/workitems/$Task")[0];
    let link = &sent[3]["value"];
    assert_eq!(link["rel"], "System.LinkTypes.Hierarchy-Reverse");
    assert!(
        link["url"]
            .as_str()
            .unwrap()
            .ends_with("/p1/_apis/wit/workitems/12")
    );
    assert_eq!(written(sent)[ITERATION], r"Shop\S2");

    let history = azure.history(ID, "12").await.unwrap();
    assert_eq!((history.events.len(), history.more), (2, false));
    let kinds: Vec<_> = history.events[0]
        .changes
        .iter()
        .map(|c| (c.kind, c.to.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            (CardEventKind::Description, ""),
            (CardEventKind::Assignee, "Ana"),
            (CardEventKind::Sprint, "S2"),
            (CardEventKind::Attachment, "a.png")
        ]
    );
    assert_eq!(history.events[1].changes[0].kind, CardEventKind::Created);
}

const FOUND_FIELDS: Route = (
    "GET /_apis/wit/fields?",
    200,
    r#"{"value":[{"referenceName":"Microsoft.VSTS.Common.Priority","type":"integer"}]}"#,
);
const FOUND_STATES: Route = (
    "GET /My%20Shop/_apis/wit/workitemtypes/User%20Story/states?",
    200,
    r#"{"value":[{"name":"Active","category":"InProgress"},{"name":"Shipped","category":"Completed"}]}"#,
);

#[tokio::test]
async fn finds_cards_of_any_project() {
    let project = r#""fields":{"System.TeamProject":"My Shop","#;
    let item = ITEM.replacen(r#""fields":{"#, project, 1);
    let shipped = item
        .replace("\"id\":12", "\"id\":13")
        .replace("\"Active\"", "\"Shipped\"");
    let server = Server::start([
        FOUND_FIELDS,
        FOUND_STATES,
        ("GET /_apis/connectionData", 200, r#"{"authenticatedUser":{"id":"G1","providerDisplayName":"Ana O'Neil","properties":{"Account":{"$value":"ana@shop.test"}}}}"#),
        ("POST /_apis/wit/wiql", 200, r#"{"workItems":[{"id":12},{"id":13}]}"#),
        ("POST /_apis/wit/workitemsbatch", 200, &format!(r#"{{"value":[{item},{shipped}]}}"#)),
    ])
    .await;
    let azure = azure(&server);
    let mine = azure.mine().await.unwrap();
    let states: Vec<_> = mine.cards.iter().map(|c| c.card.status.category).collect();
    assert_eq!(states, [StatusCategory::Doing, StatusCategory::Done]);
    let first = &mine.cards[0];
    assert_eq!(first.place, "My Shop");
    assert!(
        first
            .card
            .url
            .as_deref()
            .unwrap()
            .ends_with("/My%20Shop/_workitems/edit/12")
    );
    azure.find("#12").await.unwrap();
    azure.find("it's").await.unwrap();
    azure.mentions().await.unwrap();
    let queries = bodies(&server, "POST", "/_apis/wit/wiql");
    let asked =
        |i: usize, part: &str| assert!(queries[i]["query"].as_str().unwrap().contains(part));
    asked(0, "[System.AssignedTo] = @Me");
    asked(1, "[System.Id] = 12");
    asked(2, "[System.Title] CONTAINS 'it''s'");
    asked(3, "CONTAINS WORDS 'Ana O''Neil'");
    // The field of the date does not exist in this organization.
    let batch = &bodies(&server, "POST", "/_apis/wit/workitemsbatch")[0]["fields"];
    assert!(!batch.to_string().contains("DueDate"));
}

#[tokio::test]
async fn a_card_found_opens_in_a_board_of_its_team() {
    let project = r#""fields":{"System.TeamProject":"Shop","System.AreaPath":"Shop\\O'Neil\\Web","#;
    let item = ITEM.replacen(r#""fields":{"#, project, 1);
    let task = item
        .replace("User Story", "Task")
        .replace("O'Neil", "Other");
    let server = server!(
        ("GET /_apis/wit/workitems/12?", 200, &item),
        ("GET /_apis/wit/workitems/13?", 200, &task),
        (
            "GET /_apis/projects/Shop?",
            200,
            r#"{"id":"p1","defaultTeam":{"id":"t1"}}"#
        ),
        (
            "GET /p1/t1/_apis/work/boards?",
            200,
            r#"{"value":[{"id":"b1"}]}"#
        ),
    );
    let azure = azure(&server);
    assert_eq!(
        azure
            .locate("12", &["p9/t9/b9".into(), ID.into()])
            .await
            .unwrap(),
        ID
    );
    assert!(
        !server
            .requests()
            .iter()
            .any(|r| r.target.starts_with("/_apis/projects/Shop?"))
    );
    assert_eq!(azure.locate("13", &[ID.into()]).await.unwrap(), ID);
}

#[tokio::test]
async fn a_card_is_only_of_the_boards_of_its_team() {
    let area = |name: &str| {
        let fields = format!(r#""fields":{{"System.AreaPath":"{name}","#);
        ITEM.replacen(r#""fields":{"#, &fields, 1)
    };
    let (ours, theirs) = (area(r"Shop\\O'Neil\\Web"), area(r"Shop\\Other"));
    let server = server!(
        ("GET /p1/_apis/wit/workitems/12?", 200, &ours),
        ("GET /p1/_apis/wit/workitems/13?", 200, &theirs),
    );
    let azure = azure(&server);
    assert!(azure.holds(ID, "12").await.unwrap());
    assert!(!azure.holds(ID, "13").await.unwrap());
    assert!(!azure.holds(ID, "14").await.unwrap());
    assert!(!azure.holds(ID, "../12").await.unwrap());
}

#[tokio::test]
async fn a_field_never_takes_the_card_to_another_place() {
    let server = server!(
        READ,
        WRITTEN,
        ("POST /p1/_apis/wit/workitems/$User%20Story?", 200, ITEM),
    );
    let azure = azure(&server);
    let with = |name: &str, value: &str| {
        let value = CardFieldValue::Text {
            value: value.into(),
        };
        CardFieldValues::from([(name.to_owned(), value)])
    };
    let new = |fields: CardFieldValues| NewCard {
        type_id: "User Story".into(),
        title: "Pay".into(),
        target: to("c2").target,
        fields,
        ..NewCard::default()
    };
    for name in [
        "System.AreaPath",
        "system.areapath",
        "Area Path",
        " AREA path ",
        "System.AreaId",
        "System.State",
        "state",
        "System.IterationPath",
        "WEF_1_Kanban.Column",
        "wef_other_Kanban.Lane",
        "microsoft.vsts.common.stackrank",
        "Custom.Unknown",
    ] {
        let fields = with(name, "Shop\\\\Other");
        let refused = [
            azure.accepts(ID, "User Story", &fields).await.err(),
            azure.create(ID, &new(fields.clone())).await.err(),
            azure
                .move_card(ID, &MoveRequest { fields, ..to("c4") })
                .await
                .err(),
        ];
        for error in refused {
            assert_eq!(error.expect(name).code, ErrorCode::InvalidInput, "{name}");
        }
    }
    let writes = |r: &hostdeck_client::testing::Request| {
        r.method == "PATCH" || r.target.contains("/workitems/$")
    };
    assert!(!server.requests().iter().any(writes));

    // A field of the type still goes, by the name the tool knows it by.
    for name in ["Custom.Cause", "cause"] {
        azure.create(ID, &new(with(name, "Code"))).await.unwrap();
        let fields = with(name, "Code");
        let request = MoveRequest { fields, ..to("c4") };
        azure.move_card(ID, &request).await.unwrap();
    }
    for sent in bodies(&server, "PATCH", "/p1/_apis/wit/workitems/12") {
        let set = written(&sent);
        assert!(!set.contains_key("cause"));
        assert!(!set.contains_key(AREA));
    }
    let sent = bodies(&server, "POST", "/p1/_apis/wit/workitems/$");
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|s| written(s)["Custom.Cause"] == "Code"));
}

#[tokio::test]
async fn the_field_of_the_team_can_be_another_one() {
    let areas = (
        "GET /p1/t1/_apis/work/teamsettings/teamfieldvalues?",
        200,
        r#"{"field":{"referenceName":"Custom.Team"},"defaultValue":"A","values":[{"value":"A","includeChildren":false}]}"#,
    );
    let server = server!(READ, areas);
    let azure = azure(&server);
    for name in ["Custom.Team", "custom.team", "Squad"] {
        let value = CardFieldValue::Text { value: "B".into() };
        let request = MoveRequest {
            fields: CardFieldValues::from([(name.to_owned(), value)]),
            ..to("c4")
        };
        assert!(azure.move_card(ID, &request).await.is_err(), "{name}");
    }
    assert!(bodies(&server, "PATCH", "/p1/").is_empty());
}
