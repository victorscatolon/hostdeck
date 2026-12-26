use super::super::tests::{GRAPHQL, open, sent_to, serve};
use super::*;

fn issue() -> IssueRef {
    IssueRef {
        project: "shop/web".into(),
        number: 5,
    }
}

fn node() -> Value {
    json!({"number": 5, "title": "Slow page", "url": "u", "state": "CLOSED", "body": "Text",
        "repository": {"nameWithOwner": "shop/web"}, "author": {"login": "carlos"},
        "assignees": {"nodes": [{"login": "ana", "name": "Ana"}, {"login": "bia"}]},
        "labels": {"nodes": [{"name": "bug", "color": "ff0000"}]}, "comments": {"totalCount": 2}})
}

#[tokio::test]
async fn projects_come_once_and_are_filtered_here() {
    let repo = |path: &str, starred: bool, archived: bool, date: &str| {
        json!({"nameWithOwner": path, "name": path, "viewerHasStarred": starred, "isArchived": archived,
            "pushedAt": date, "defaultBranchRef": {"name": "main"}})
    };
    let nodes = json!([
        repo("shop/web", true, false, "2026-12-01T10:00:00Z"),
        repo("shop/old", false, true, "2026-12-01T10:00:00Z"),
        repo("shop/Web-api", false, false, "2026-12-03T10:00:00Z"),
        repo("shop/docs", false, false, "2026-12-02T10:00:00Z"),
        null,
    ]);
    // The same answer for both lists.
    let answer = json!({"data": {"viewer": {"items": {"nodes": nodes}}}});
    let (_server, forge) = open(GRAPHQL, 200, answer).await;
    let paths = |found: Vec<ForgeProject>| found.into_iter().map(|p| p.path).collect::<Vec<_>>();
    assert_eq!(
        paths(forge.projects("").await.unwrap()),
        ["shop/Web-api", "shop/docs", "shop/web"]
    );
    assert_eq!(
        paths(forge.projects(" web ").await.unwrap()),
        ["shop/Web-api", "shop/web"]
    );
}

#[test]
fn the_template_of_the_repository_is_preferred() {
    let one = |name: &str| json!({"filename": name, "body": name});
    let many = json!({"pullRequestTemplates": [one("fix.md"), one("Pull_Request_Template.md")]});
    assert_eq!(template(&many), "Pull_Request_Template.md");
    assert_eq!(
        template(&json!({"pullRequestTemplates": [one("fix.md")]})),
        "fix.md"
    );
    assert_eq!(template(&json!({"pullRequestTemplates": []})), "");
}

#[tokio::test]
async fn the_runs_of_a_commit_are_one_pipeline() {
    let run = |sha: &str, conclusion: &str| {
        json!({"head_sha": sha, "head_branch": "main", "status": "completed",
            "conclusion": conclusion, "display_title": "Add search", "created_at": "2026-12-01T10:00:00Z"})
    };
    let runs =
        json!({"workflow_runs": [run("b", "success"), run("a", "success"), run("b", "failure")]});
    let (_server, forge) = open("GET /api/v3/repos/shop/web/actions/runs", 200, runs).await;
    let found = forge.pipelines("shop/web").await.unwrap();
    let seen: Vec<_> = found
        .iter()
        .map(|p| (p.reference.id.as_str(), p.state))
        .collect();
    assert_eq!(seen, [("b", RunState::Failed), ("a", RunState::Success)]);
}

#[tokio::test]
async fn a_pull_without_its_reviewers_was_still_created() {
    let (server, forge) = serve([
        (
            "POST /api/v3/repos/shop/web/pulls/9/requested_reviewers",
            422,
            "{}".into(),
        ),
        (
            "POST /api/v3/repos/shop/web/pulls",
            201,
            r#"{"number": 9}"#.into(),
        ),
    ])
    .await;
    let pull = NewPull {
        project: "shop/web".into(),
        source_branch: "search".into(),
        target_branch: "main".into(),
        title: "Add search".into(),
        reviewers: vec!["ana".into()],
        ..NewPull::default()
    };
    let created = forge.create_pull(&pull).await.unwrap();
    assert_eq!(created.reference.number, 9);
    assert!(created.reviewers_missing);
    let body = sent_to(&server, "POST /api/v3/repos/shop/web/pulls");
    assert_eq!(
        (&body["head"], &body["base"]),
        (&"search".into(), &"main".into())
    );
}

#[tokio::test]
async fn a_search_of_issues_says_what_is_wanted() {
    let answer = json!({"data": {"search": {"nodes": [node(), {}],
        "pageInfo": {"hasNextPage": true, "endCursor": "c2"}}}});
    let (server, forge) = open(GRAPHQL, 200, answer).await;
    let filter = IssueFilter {
        role: IssueRole::Any,
        project: Some("shop/web".into()),
        text: "a \"b".into(),
        ..IssueFilter::default()
    };
    let page = forge.issues(&filter).await.unwrap();
    assert_eq!(page.next.as_deref(), Some("c2"));
    assert_eq!(page.items.len(), 1);
    assert!(page.items[0].closed);
    assert_eq!(
        sent_to(&server, GRAPHQL)["variables"]["words"],
        "is:issue is:open repo:\"shop/web\" in:title \"a  b\" sort:updated-desc"
    );
    let everything = IssueFilter {
        role: IssueRole::Any,
        ..IssueFilter::default()
    };
    let refused = forge.issues(&everything).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidInput);
}

#[tokio::test]
async fn people_and_labels_of_an_issue_change() {
    let read = json!({"data": {"repository": {"issue": node()}}}).to_string();
    let patch = "PATCH /api/v3/repos/shop/web/issues/5";
    let (server, forge) = serve([
        (GRAPHQL, 200, read),
        (patch, 200, "{}".into()),
        (
            "POST /api/v3/repos/shop/web/issues/5/labels",
            200,
            "[]".into(),
        ),
        (
            "DELETE /api/v3/repos/shop/web/issues/5/labels/old%20one",
            404,
            "{}".into(),
        ),
    ])
    .await;
    let people = IssueAction::Assignees {
        add: vec!["carlos".into(), "bia".into()],
        remove: vec!["ana".into()],
    };
    forge.act_on_issue(&issue(), &people).await.unwrap();
    assert_eq!(
        sent_to(&server, patch),
        json!({"assignees": ["bia", "carlos"]})
    );
    let labels = IssueAction::Labels {
        add: vec!["new".into()],
        remove: vec!["old one".into()],
    };
    forge.act_on_issue(&issue(), &labels).await.unwrap();
    assert!(
        server
            .requests()
            .iter()
            .any(|r| r.method == "DELETE" && r.target.ends_with("/labels/old%20one"))
    );
}
