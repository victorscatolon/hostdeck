use super::super::tests::{changes, me, ok, serve};
use super::*;

fn issue() -> IssueRef {
    IssueRef {
        project: "shop/web".into(),
        number: 5,
    }
}

fn node() -> Value {
    json!({"number": 5, "title": "Slow page", "html_url": "u", "state": "closed", "body": "Text",
        "repository": {"full_name": "shop/web"}, "user": {"login": "carlos"},
        "assignees": [{"login": "ana", "full_name": "Ana"}, {"login": "bia"}],
        "labels": [{"id": 1, "name": "bug", "color": "ff0000"}], "comments": 2, "pull_request": null})
}

#[tokio::test]
async fn projects_come_once_with_the_starred_ones() {
    let repo = |path: &str, archived: bool, day: u8| {
        json!({"full_name": path, "name": path, "archived": archived, "default_branch": "main",
            "updated_at": format!("2026-12-0{day}T10:00:00Z")})
    };
    let (server, forge) = serve([
        ok(
            "GET /api/v1/user/starred",
            json!([
                repo("shop/web", false, 1),
                repo("other/web", true, 1),
                repo("other/docs", false, 1)
            ]),
        ),
        me(),
        ok(
            "GET /api/v1/repos/search?uid=3",
            json!({"ok": true, "data": [repo("shop/Web-api", false, 3), repo("shop/web", false, 1)]}),
        ),
    ])
    .await;
    let found = forge.projects(" Web ").await.unwrap();
    let seen: Vec<_> = found.iter().map(|p| (p.path.as_str(), p.starred)).collect();
    assert_eq!(seen, [("shop/Web-api", false), ("shop/web", true)]);
    let asked = |r: &str| server.requests().iter().any(|q| q.target.contains(r));
    assert!(asked("q=web"));
}

#[tokio::test]
async fn a_project_has_the_labels_of_the_organization_and_a_template() {
    let (_server, forge) = serve([
        ok(
            "GET /api/v1/repos/shop/web/labels",
            json!([{"id": 1, "name": "bug", "color": "ff0000"}, {"id": 2, "name": "old", "is_archived": true}]),
        ),
        ok(
            "GET /api/v1/orgs/shop/labels",
            json!([{"id": 9, "name": "urgent", "color": "#00ff00"}]),
        ),
        (
            "GET /api/v1/repos/shop/web/raw/.gitea/pull_request_template.md",
            200,
            "## What".into(),
        ),
        ("GET /api/v1/repos/shop/web/raw/", 404, "{}".into()),
        ok(
            "GET /api/v1/repos/shop/web",
            json!({"full_name": "shop/web", "default_branch": "main", "empty": true, "default_delete_branch_after_merge": true}),
        ),
    ])
    .await;
    let found = forge.project("shop/web").await.unwrap();
    assert_eq!(found.template, "## What");
    let labels: Vec<_> = found.labels.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(labels, ["bug", "urgent"]);
    assert_eq!(found.labels[1].color.as_deref(), Some("#00ff00"));
    assert!(found.remove_branch && found.project.default_branch.is_empty());
}

#[tokio::test]
async fn branches_tell_the_ones_of_the_user_and_the_ones_in_use() {
    let branch = |name: &str, email: &str, day: u8| {
        json!({"name": name, "commit": {"timestamp": format!("2026-12-0{day}T10:00:00Z"),
            "author": {"name": "Someone", "email": email, "username": ""}}})
    };
    let (_server, forge) = serve([
        me(),
        ok(
            "GET /api/v1/repos/shop/web/branches",
            json!([
                branch("feat/a b", "Ana@example.com", 1),
                branch("feat/c", "c@example.com", 2),
                branch("main", "", 3)
            ]),
        ),
        ok(
            "GET /api/v1/repos/shop/web/pulls?state=open",
            json!([{"head": {"ref": "feat/c", "repo_id": 1}, "base": {"repo_id": 1}},
                {"head": {"ref": "feat/a b", "repo_id": 2}, "base": {"repo_id": 1}}]),
        ),
    ])
    .await;
    let found = forge.branches("shop/web", "FEAT").await.unwrap();
    let seen: Vec<_> = found
        .iter()
        .map(|b| (b.name.as_str(), b.mine, b.has_pull))
        .collect();
    assert_eq!(seen, [("feat/c", false, true), ("feat/a b", true, false)]);
    assert!(found[1].url.ends_with("/shop/web/src/branch/feat/a%20b"));
}

#[tokio::test]
async fn the_pipelines_come_from_what_the_server_has() {
    let run = |sha: &str, status: &str| json!({"head_sha": sha, "head_branch": "main", "status": status, "created_at": "2026-12-01T10:00:00Z"});
    // The runs of Forgejo do not have the commit by this name.
    let (_server, forge) = serve([
        ok(
            "GET /api/v1/repos/shop/web/actions/runs",
            json!({"workflow_runs": [{"commit_sha": "a"}]}),
        ),
        ok(
            "GET /api/v1/repos/shop/web/actions/tasks",
            json!({"workflow_runs": [run("a", "success"), run("b", "running"), run("a", "failure")]}),
        ),
    ])
    .await;
    let found = forge.pipelines("shop/web").await.unwrap();
    let seen: Vec<_> = found.iter().map(|p| (p.sha.as_str(), p.state)).collect();
    assert_eq!(seen, [("a", RunState::Failed), ("b", RunState::Running)]);

    let (_server, forge) = serve([]).await;
    assert!(forge.pipelines("shop/web").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_new_pull_exists_even_without_the_reviewers() {
    let (server, forge) = serve([
        (
            "POST /api/v1/repos/shop/web/pulls/8/requested_reviewers",
            422,
            "{}".into(),
        ),
        (
            "POST /api/v1/repos/shop/web/pulls",
            201,
            r#"{"number": 8}"#.into(),
        ),
    ])
    .await;
    let pull = NewPull {
        project: "shop/web".into(),
        source_branch: "feat/a".into(),
        target_branch: "main".into(),
        title: "Add search".into(),
        reviewers: vec!["bia".into()],
        draft: true,
        ..NewPull::default()
    };
    let made = forge.create_pull(&pull).await.unwrap();
    assert!(made.reviewers_missing && made.reference.number == 8);
    let sent = changes(&server);
    assert_eq!(
        sent[0].1,
        json!({"title": "WIP: Add search", "head": "feat/a", "base": "main", "body": ""})
    );
    assert_eq!(sent[1].1, json!({"reviewers": ["bia"]}));
}

#[tokio::test]
async fn issues_are_asked_for_by_relation() {
    let (server, forge) = serve([
        me(),
        ok("GET /api/v1/repos/shop/web/issues", json!([node()])),
        ok("GET /api/v1/repos/issues/search", json!([])),
    ])
    .await;
    let mut filter = IssueFilter {
        role: IssueRole::Author,
        closed: true,
        project: Some("shop/web".into()),
        ..IssueFilter::default()
    };
    let page = forge.issues(&filter).await.unwrap();
    assert!(page.items[0].closed && page.next.is_none());
    assert_eq!(page.items[0].assignees[0].user.name, "Ana");
    filter.project = None;
    forge.issues(&filter).await.unwrap();
    let asked: Vec<String> = server.requests().into_iter().map(|r| r.target).collect();
    assert!(
        asked
            .iter()
            .any(|t| t.contains("state=closed&created_by=ana"))
    );
    assert!(
        asked
            .iter()
            .any(|t| t.contains("state=closed&created=true"))
    );
    filter.role = IssueRole::Any;
    let error = forge.issues(&filter).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidInput);
}

#[tokio::test]
async fn labels_go_by_number_and_people_by_name() {
    let (server, forge) = serve([
        ok(
            "GET /api/v1/repos/shop/web/labels",
            json!([{"id": 1, "name": "bug"}, {"id": 2, "name": "slow"}]),
        ),
        ok("GET /api/v1/repos/shop/web/issues/5", node()),
        (
            "DELETE /api/v1/repos/shop/web/issues/5/labels/1",
            204,
            String::new(),
        ),
        ok("POST /api/v1/repos/shop/web/issues/5/labels", json!([])),
        ("PATCH /api/v1/repos/shop/web/issues/5", 201, "{}".into()),
        (
            "POST /api/v1/repos/shop/web/issues",
            201,
            r#"{"number": 6}"#.into(),
        ),
    ])
    .await;
    let labels = IssueAction::Labels {
        add: vec!["slow".into()],
        // The second is not there.
        remove: vec!["bug".into(), "other".into()],
    };
    forge.act_on_issue(&issue(), &labels).await.unwrap();
    let people = IssueAction::Assignees {
        add: vec!["carlos".into()],
        remove: vec!["ana".into()],
    };
    forge.act_on_issue(&issue(), &people).await.unwrap();
    let mut new = NewIssue {
        project: "shop/web".into(),
        title: "One".into(),
        labels: vec!["bug".into()],
        ..NewIssue::default()
    };
    assert_eq!(forge.create_issue(&new).await.unwrap().number, 6);
    let sent = changes(&server);
    assert_eq!(sent[0].0, "DELETE repos/shop/web/issues/5/labels/1");
    assert_eq!(sent[1].1, json!({"labels": [2]}));
    assert_eq!(sent[2].1, json!({"assignees": ["bia", "carlos"]}));
    assert_eq!(sent[3].1["labels"], json!([1]));

    // Nothing is created without a label that someone deleted.
    new.labels = vec!["gone".into()];
    let error = forge.create_issue(&new).await.unwrap_err();
    assert_eq!(
        (error.code, changes(&server).len()),
        (ErrorCode::Conflict, 4)
    );
}
