use super::super::tests::{ok, open, sent_to};
use super::*;

const PROJECT: &str = "GET /api/v4/projects/group%2Fapp";

fn issue() -> IssueRef {
    IssueRef {
        project: "group/app".into(),
        number: 5,
    }
}

fn node(assignees: Value) -> Value {
    json!({"iid": 5, "project_id": 3, "title": "Slow page", "state": "opened", "description": "Text",
        "web_url": "https://git.example/group/app/-/issues/5", "user_notes_count": 2,
        "author": {"id": 9, "username": "carlos", "name": "Carlos"}, "assignees": assignees,
        "labels": ["bug"], "created_at": "2026-12-01T10:00:00Z", "updated_at": "2026-12-02T10:00:00Z"})
}

/// What was sent to `route`, the first change of the test.
async fn sent(action: IssueAction, route: &'static str) -> Value {
    let read = "GET /api/v4/projects/group%2Fapp/issues/5";
    let now = json!([{"id": 7, "username": "ana"}, {"id": 8, "username": "bia"}]);
    let (server, forge) = open(vec![ok(read, node(now)), ok(route, json!({}))]).await;
    forge.act_on_issue(&issue(), &action).await.unwrap();
    sent_to(&server, route)
}

#[tokio::test]
async fn the_description_comes_from_the_project_or_from_the_file() {
    let labels = "GET /api/v4/projects/group%2Fapp/labels";
    let file = "GET /api/v4/projects/group%2Fapp/templates/merge_requests/Default";
    let project = json!({"path_with_namespace": "group/app", "name": "app", "default_branch": "main",
        "remove_source_branch_after_merge": true, "merge_requests_template": null});
    let (_server, forge) = open(vec![
        ok(labels, json!([{"name": "bug", "color": "#ff0000"}])),
        ok(file, json!({"content": "## What"})),
        ok(PROJECT, &project),
    ])
    .await;
    let found = forge.project("group/app").await.unwrap();
    assert_eq!(found.template, "## What");
    assert_eq!(found.labels[0].color.as_deref(), Some("#ff0000"));
    assert!(found.remove_branch);

    // Neither the file nor the labels exist for this one.
    let (_server, forge) = open(vec![
        (labels, 403, "{}".into()),
        (file, 404, "{}".into()),
        ok(PROJECT, project),
    ])
    .await;
    let found = forge.project("group/app").await.unwrap();
    assert!(found.template.is_empty() && found.labels.is_empty());
}

#[tokio::test]
async fn branches_tell_whose_they_are_and_if_they_have_a_pull() {
    let branch = |name: &str, author: &str, date: &str| {
        json!({"name": name, "web_url": "x", "commit":
            {"author_name": author, "author_email": "x@example.com", "committed_date": date}})
    };
    let (_server, forge) = open(vec![
        ok(
            "GET /api/v4/projects/group%2Fapp/repository/branches",
            json!([
                branch("a", "Ana Lima", "2026-12-01T10:00:00Z"),
                branch("b", "Carlos", "2026-12-02T10:00:00Z"),
            ]),
        ),
        ok(
            "GET /api/v4/projects/group%2Fapp/merge_requests",
            json!([
                {"source_branch": "b", "source_project_id": 3, "target_project_id": 3},
                {"source_branch": "a", "source_project_id": 4, "target_project_id": 3},
            ]),
        ),
    ])
    .await;
    let found = forge.branches("group/app", "").await.unwrap();
    let seen: Vec<_> = found
        .iter()
        .map(|b| (b.name.as_str(), b.mine, b.has_pull))
        .collect();
    assert_eq!(seen, [("b", false, true), ("a", true, false)]);
}

#[tokio::test]
async fn a_pull_is_created_and_tells_who_was_left_out() {
    let route = "POST /api/v4/projects/group%2Fapp/merge_requests";
    let made = json!({"iid": 12, "reviewers": [{"id": 8}]});
    let (server, forge) = open(vec![ok(route, made)]).await;
    let mut pull = NewPull {
        project: "group/app".into(),
        source_branch: "search".into(),
        target_branch: "main".into(),
        title: "Add search".into(),
        reviewers: vec!["8".into(), "9".into()],
        draft: true,
        ..NewPull::default()
    };
    let created = forge.create_pull(&pull).await.unwrap();
    assert_eq!(created.reference.number, 12);
    assert!(created.reviewers_missing);
    let body = sent_to(&server, route);
    assert_eq!(body["title"], "Draft: Add search");
    assert_eq!(body["reviewer_ids"], json!([8, 9]));

    pull.reviewers = vec!["ana".into()];
    let refused = forge.create_pull(&pull).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidInput);
}

#[tokio::test]
async fn issues_are_listed_and_everything_needs_a_project() {
    let mut detailed = node(json!([]));
    detailed["labels"] = json!([{"name": "bug", "color": "#ff0000"}]);
    let (_server, forge) = open(vec![ok("GET /api/v4/issues", json!([detailed]))]).await;
    let mut filter = IssueFilter::default();
    let page = forge.issues(&filter).await.unwrap();
    assert_eq!(page.items[0].reference, issue());
    assert_eq!(page.items[0].labels[0].name, "bug");
    assert_eq!(page.next, None);

    filter.role = IssueRole::Any;
    let refused = forge.issues(&filter).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidInput);
}

#[tokio::test]
async fn people_are_replaced_keeping_the_others() {
    let put = "PUT /api/v4/projects/group%2Fapp/issues/5";
    let change = |add: &[&str], remove: &[&str]| IssueAction::Assignees {
        add: add.iter().map(ToString::to_string).collect(),
        remove: remove.iter().map(ToString::to_string).collect(),
    };
    let body = sent(change(&["9"], &["7"]), put).await;
    assert_eq!(body["assignee_ids"], json!([9, 8]));
    let body = sent(change(&[], &["7", "8"]), put).await;
    assert_eq!(body["assignee_ids"], json!([0]));
}

#[tokio::test]
async fn an_issue_is_changed() {
    let put = "PUT /api/v4/projects/group%2Fapp/issues/5";
    let labels = IssueAction::Labels {
        add: vec!["a".into(), "b".into()],
        remove: vec!["c".into()],
    };
    let body = sent(labels, put).await;
    assert_eq!(body, json!({"add_labels": "a,b", "remove_labels": "c"}));
    let body = sent(IssueAction::SetOpen { open: false }, put).await;
    assert_eq!(body, json!({"state_event": "close"}));
    let reply = IssueAction::Reply {
        thread: "t1".into(),
        body: "Yes".into(),
    };
    let route = "POST /api/v4/projects/group%2Fapp/issues/5/discussions/t1/notes";
    assert_eq!(sent(reply, route).await, json!({"body": "Yes"}));
}
