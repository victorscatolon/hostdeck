//! Written from the description of the API of each version of Gitea; names and texts are made up.
use super::*;
use crate::{AccountConfig, connect};
use portopus_client::testing::Server;
use std::sync::Arc;

pub(super) type Route = (&'static str, u16, String);

pub(super) async fn serve<const N: usize>(routes: [Route; N]) -> (Server, Arc<dyn Forge>) {
    let routes =
        std::array::from_fn::<_, N, _>(|i| (routes[i].0, routes[i].1, routes[i].2.as_str()));
    let server = Server::start(routes).await;
    let config = AccountConfig {
        account: ForgeAccount {
            kind: ForgeKind::Gitea,
            url: server.url(),
            ..ForgeAccount::default()
        },
        token: Some(Secret::new("test-token")),
        channels: None,
    };
    (server, connect(config).unwrap())
}

/// A route with an answer of status 200.
pub(super) fn ok(route: &'static str, body: Value) -> Route {
    (route, 200, body.to_string())
}

/// Method, path and body of what was changed.
pub(super) fn changes(server: &Server) -> Vec<(String, Value)> {
    let requests = server.requests();
    requests
        .iter()
        .filter(|r| r.method != "GET")
        .map(|r| {
            let target = r.target.trim_start_matches("/api/v1/");
            let body = serde_json::from_str(&r.body).unwrap_or(Value::Null);
            (format!("{} {target}", r.method), body)
        })
        .collect()
}

pub(super) fn me() -> Route {
    ok(
        "GET /api/v1/user",
        json!({"id": 3, "login": "ana", "full_name": "Ana", "email": "ana@example.com"}),
    )
}

pub(super) fn server_version(version: &str) -> Route {
    ok("GET /api/v1/version", json!({ "version": version }))
}

fn target() -> PullRef {
    PullRef {
        project: "shop/web".into(),
        number: 7,
    }
}

fn node() -> Value {
    json!({
        "id": 70, "number": 7, "title": "Add search", "html_url": "https://git.example/shop/web/pulls/7",
        "state": "open", "merged": false, "mergeable": true, "comments": 3, "body": "Text",
        "created_at": "2026-12-01T10:00:00+03:00", "updated_at": "2026-12-02T10:00:00Z",
        "user": {"login": "carlos", "full_name": "Carlos"}, "merge_base": "m1",
        "labels": [{"id": 1, "name": "backend", "color": "428bca"}],
        "requested_reviewers": [{"login": "bia"}, {"login": "carlos"}],
        "head": {"ref": "feature/search", "sha": "abc", "repo_id": 1},
        "base": {"ref": "main", "sha": "b1", "repo_id": 1, "repo": {"full_name": "shop/web",
            "permissions": {"push": true}, "allow_merge_commits": true, "allow_rebase": true,
            "allow_squash_merge": true, "default_merge_style": "rebase", "default_delete_branch_after_merge": true}}
    })
}

fn review(id: u64, who: &str, state: &str) -> Value {
    json!({"id": id, "user": {"login": who}, "state": state, "official": true, "body": "",
        "submitted_at": "2026-12-01T11:00:00Z", "comments_count": 0})
}

fn check(context: &str, state: &str) -> Value {
    json!({"context": context, "status": state, "created_at": "2026-12-01T10:00:00Z",
        "target_url": "/shop/web/actions/runs/1/jobs/0"})
}

fn issue(number: u64, project: &str) -> Value {
    json!({"id": number, "number": number, "title": "One", "state": "open", "user": {"login": "carlos"},
        "repository": {"full_name": project}, "html_url": "u", "created_at": "2026-12-01T10:00:00Z",
        "pull_request": {"merged": false}})
}

#[test]
fn forgejo_tells_the_gitea_it_follows() {
    for (text, expected) in [
        ("1.26.0", (1, 26)),
        ("1.25.0+dev-12-gabc", (1, 25)),
        ("11.0.1+gitea-1.22.0", (1, 22)),
        ("v1.21-rc1", (1, 21)),
        ("", (0, 0)),
    ] {
        assert_eq!(version(text), expected, "{text}");
    }
}

#[test]
fn the_last_word_of_each_person_counts() {
    let mut reviews = vec![
        review(1, "ana", "APPROVED"),
        // Neither an answer in the code nor what was not sent changes it.
        review(2, "ana", "COMMENT"),
        review(3, "ana", "PENDING"),
        // What the author says is not a review.
        review(4, "carlos", "COMMENT"),
        json!({"id": 5, "user": null, "team": {"name": "core"}, "state": "REQUEST_REVIEW"}),
    ];
    let read = |reviews: &[Value]| summary(&node(), reviews, &[], &Value::Null, "ana");
    let pull = read(&reviews);
    let states: Vec<_> = pull
        .reviewers
        .iter()
        .map(|r| (r.user.username.as_str(), r.state))
        .collect();
    assert_eq!(
        states,
        [
            ("ana", ReviewState::Approved),
            ("core", ReviewState::Pending),
            ("bia", ReviewState::Pending)
        ]
    );
    assert_eq!(pull.my_review, Some(ReviewState::Approved));
    assert!(pull.approved && pull.mergeable && !pull.outdated_review);
    assert_eq!(pull.labels[0].color.as_deref(), Some("#428bca"));

    reviews[0]["stale"] = true.into();
    assert!(read(&reviews).outdated_review);

    reviews.push(review(6, "ana", "REQUEST_REVIEW"));
    let again = read(&reviews);
    assert_eq!(again.my_review, Some(ReviewState::Pending));
    assert!(!again.outdated_review && !again.approved);

    reviews.truncate(1);
    reviews[0]["dismissed"] = true.into();
    assert!(!read(&reviews).approved);
}

#[test]
fn what_blocks_the_merge_is_worked_out() {
    let blocked = |change: Value, reviews: &[Value], statuses: &[Value], rules: Value| {
        let mut v = node();
        for (key, value) in change.as_object().unwrap() {
            v[key] = value.clone();
        }
        let pull = summary(&v, reviews, statuses, &rules, "ana");
        let found = blockers(&pull, reviews, statuses, &rules);
        assert_eq!(pull.mergeable, found.is_empty());
        found
    };
    let none = json!({});
    assert_eq!(blocked(none.clone(), &[], &[], Value::Null), []);
    // A draft is never mergeable, which says nothing about conflicts.
    let draft = json!({"title": "[wip] Add search", "mergeable": false});
    assert_eq!(blocked(draft, &[], &[], Value::Null), [MergeBlocker::Draft]);
    assert_eq!(
        blocked(json!({"mergeable": false}), &[], &[], Value::Null),
        [MergeBlocker::Conflicts]
    );
    assert_eq!(
        blocked(
            json!({"merged": true, "state": "closed"}),
            &[],
            &[],
            Value::Null
        ),
        [MergeBlocker::NotOpen]
    );

    let rules = json!({"required_approvals": 1});
    let mut outsider = review(1, "ana", "APPROVED");
    assert_eq!(
        blocked(none.clone(), &[outsider.clone()], &[], rules.clone()),
        []
    );
    // Of someone whose approval the rules do not count.
    outsider["official"] = false.into();
    assert_eq!(
        blocked(none.clone(), &[outsider], &[], rules),
        [MergeBlocker::Approvals]
    );

    let rules = json!({"enable_status_check": true, "status_check_contexts": ["ci / *"]});
    let statuses = [
        check("ci / test (push)", "success"),
        check("lint", "failure"),
    ];
    assert_eq!(blocked(none.clone(), &[], &statuses, rules.clone()), []);
    // It did not start yet.
    assert_eq!(
        blocked(none.clone(), &[], &statuses[1..], rules.clone()),
        [MergeBlocker::PipelineRunning]
    );
    let statuses = [check("ci / test (push)", "failure")];
    assert_eq!(
        blocked(none, &[], &statuses, rules),
        [MergeBlocker::PipelineFailed]
    );
}

#[test]
fn a_pattern_of_checks_takes_any_text() {
    assert!(fits("ci / *", "ci / tést (push)") && fits("*", "") && fits("a*c*e", "abcde"));
    assert!(!fits("ci / *", "cd / test") && !fits("a*c", "abcd") && !fits("a", "ab"));
}

#[test]
fn the_merge_follows_the_repository() {
    let repository = &node()["base"]["repo"];
    assert_eq!(merge_style(repository, false), "rebase");
    assert_eq!(merge_style(repository, true), "squash");
    assert_eq!(squash_rule(repository), SquashRule::Optional);
    let only = json!({"allow_squash_merge": true, "default_merge_style": "squash"});
    assert_eq!(squash_rule(&only), SquashRule::Always);
    // The preferred one may no longer be allowed.
    let other = json!({"allow_fast_forward_only_merge": true, "default_merge_style": "merge"});
    assert_eq!(merge_style(&other, false), "fast-forward-only");
    assert_eq!(squash_rule(&other), SquashRule::Never);
}

#[tokio::test]
async fn the_test_tells_the_scopes_that_are_missing() {
    let (server, forge) = serve([
        me(),
        server_version("1.24.0"),
        ok("GET /api/v1/repos/search", json!({"ok": true, "data": []})),
        ok("GET /api/v1/repos/issues/search", json!([])),
        ("GET /api/v1/notifications", 403, "{}".into()),
    ])
    .await;
    let found = forge.test().await.unwrap();
    assert_eq!(found.user.name, "Ana");
    assert_eq!(found.version.as_deref(), Some("1.24.0"));
    assert_eq!(found.missing_scopes, ["read:notification"]);
    assert_eq!(
        server.requests()[0].header("authorization"),
        Some("Bearer test-token")
    );
}

#[tokio::test]
async fn a_page_without_what_was_asked_is_skipped() {
    let mut merged = issue(8, "shop/web");
    merged["state"] = "closed".into();
    merged["pull_request"]["merged"] = true.into();
    let mut closed = merged.clone();
    closed["pull_request"]["merged"] = false.into();
    let next = [(
        "link",
        // The address the server thinks it has.
        "<https://other.example/api/v1/repos/issues/search?page=2>; rel=\"next\"",
    )];
    let (first, second) = (json!([closed]).to_string(), json!([merged]).to_string());
    let user = me().2;
    let server = Server::with_headers([
        ("GET /api/v1/user", 200, &[], user.as_str()),
        (
            "GET /api/v1/repos/issues/search?type=pulls&state=closed&created=true&page=1",
            200,
            &next,
            first.as_str(),
        ),
        ("GET /api/v1/repos/issues/search", 200, &[], second.as_str()),
    ])
    .await;
    let forge = connect(AccountConfig {
        account: ForgeAccount {
            kind: ForgeKind::Gitea,
            url: server.url(),
            ..ForgeAccount::default()
        },
        token: Some(Secret::new("test-token")),
        channels: None,
    })
    .unwrap();
    let filter = PullFilter {
        state: PullState::Merged,
        ..PullFilter::default()
    };
    let page = forge.pulls(&filter).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!((page.items[0].reference.number, page.next), (8, None));
    assert_eq!(page.items[0].state, PullState::Merged);
}

#[tokio::test]
async fn what_waits_for_the_reviewer_in_a_project_comes_from_the_general_search() {
    let (server, forge) = serve([
        me(),
        ok(
            "GET /api/v1/repos/issues/search",
            json!([issue(7, "shop/web"), issue(9, "shop/api")]),
        ),
    ])
    .await;
    let filter = PullFilter {
        role: PullRole::Reviewer,
        project: Some("Shop/Web".into()),
        text: "sea".into(),
        ..PullFilter::default()
    };
    let page = forge.pulls(&filter).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].my_review, Some(ReviewState::Pending));
    let asked = server.requests().pop().unwrap().target;
    assert!(asked.contains("review_requested=true&owner=Shop") && asked.contains("q=sea"));
}

fn code_comment(id: u64, who: &str, line: Value) -> Value {
    let mut v = json!({"id": id, "user": {"login": who}, "body": "Hi", "path": "src/a:b.rs",
        "position": 0, "original_position": 0, "resolver": null,
        "created_at": format!("2026-12-01T10:0{id}:00Z"), "updated_at": format!("2026-12-01T10:0{id}:00Z")});
    for (key, value) in line.as_object().unwrap() {
        v[key] = value.clone();
    }
    v
}

#[tokio::test]
async fn comments_of_the_same_line_are_one_conversation() {
    let mut said = review(1, "bia", "REQUEST_CHANGES");
    said["body"] = "Needs work".into();
    said["comments_count"] = 2.into();
    let mut answer = review(2, "carlos", "COMMENT");
    answer["comments_count"] = 1.into();
    let (server, forge) = serve([
        me(),
        server_version("1.26.0"),
        ok(
            "GET /api/v1/repos/shop/web/pulls/7/reviews/1/comments",
            json!([
                code_comment(1, "bia", json!({"position": 4})),
                code_comment(
                    3,
                    "bia",
                    json!({"original_position": 4, "resolver": {"login": "carlos"}})
                )
            ]),
        ),
        ok(
            "GET /api/v1/repos/shop/web/pulls/7/reviews/2/comments",
            json!([code_comment(2, "carlos", json!({"position": 4}))]),
        ),
        ok(
            "GET /api/v1/repos/shop/web/pulls/7/reviews",
            json!([said, answer]),
        ),
        ok(
            "GET /api/v1/repos/shop/web/issues/7/comments",
            json!([{"id": 1, "user": {"login": "ana"}, "body": "Nice",
                "created_at": "2026-12-01T09:00:00Z", "updated_at": "2026-12-01T09:30:00Z"}]),
        ),
        // Only the newest servers have it.
        (
            "POST /api/v1/repos/shop/web/pulls/7/comments/1/replies",
            405,
            "{}".into(),
        ),
        (
            "POST /api/v1/repos/shop/web/pulls/7/reviews",
            200,
            "{}".into(),
        ),
        (
            "POST /api/v1/repos/shop/web/pulls/comments/1/resolve",
            204,
            String::new(),
        ),
    ])
    .await;
    let found = forge.threads(&target()).await.unwrap();
    assert_eq!(found.len(), 4);
    let ids: Vec<&str> = found.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["1", "1:4:src/a:b.rs", "3:-4:src/a:b.rs", "review-1"]);
    assert!(found[0].comments[0].edited && !found[0].can_reply && !found[0].resolvable);
    let talk = &found[1];
    assert!(talk.can_reply && talk.resolvable && !talk.resolved);
    assert_eq!(talk.comments.len(), 2);
    assert_eq!(talk.comments[1].author.username, "carlos");
    assert!(found[2].resolved);
    assert_eq!(found[2].place.as_ref().unwrap().old_line, Some(4));

    let thread = talk.id.clone();
    let reply = PullAction::Reply {
        thread: thread.clone(),
        body: "Done".into(),
    };
    forge.act(&target(), &reply, None).await.unwrap();
    let resolve = PullAction::Resolve {
        thread,
        resolved: true,
    };
    forge.act(&target(), &resolve, None).await.unwrap();
    let sent = changes(&server);
    let comment = json!({"path": "src/a:b.rs", "body": "Done", "new_position": 4});
    assert_eq!(
        sent[1..],
        [
            (
                "POST repos/shop/web/pulls/7/reviews".to_owned(),
                json!({"event": "COMMENT", "comments": [comment]})
            ),
            (
                "POST repos/shop/web/pulls/comments/1/resolve".to_owned(),
                json!({})
            ),
        ]
    );
}

#[tokio::test]
async fn the_first_page_tells_what_waits_for_the_user() {
    let mut mine = node();
    mine["user"]["login"] = "ana".into();
    let mut said = review(1, "bia", "COMMENT");
    said["comments_count"] = 1.into();
    let (_server, forge) = serve([
        me(),
        server_version("1.22.0"),
        ok(
            "GET /api/v1/repos/issues/search?type=pulls&state=open&created=true",
            json!([issue(7, "shop/web"), issue(9, "shop/gone")]),
        ),
        ok(
            "GET /api/v1/repos/issues/search",
            json!([issue(7, "shop/web")]),
        ),
        ok(
            "GET /api/v1/repos/shop/web/pulls/7/reviews/1/comments",
            json!([code_comment(1, "bia", json!({"position": 4}))]),
        ),
        ok("GET /api/v1/repos/shop/web/pulls/7/reviews", json!([said])),
        ok("GET /api/v1/repos/shop/web/pulls/7", mine),
        ok(
            "GET /api/v1/repos/shop/web/commits/abc/status",
            json!({"state": "failure", "statuses": [check("ci / test", "failure")]}),
        ),
    ])
    .await;
    let found = forge.my_pulls(PullRole::Author).await.unwrap();
    assert_eq!(found.len(), 2);
    assert!(found[0].waiting_reply && found[0].open_threads == 1);
    assert_eq!(found[0].pipeline, Some(RunState::Failed));
    assert_eq!(found[0].source_branch, "feature/search");
    // It can no longer be read, but does not take the others down.
    assert_eq!(found[1].reference.project, "shop/gone");
}

#[tokio::test]
async fn an_unread_notification_counts_when_it_is_for_the_user() {
    let unread = |number: u64, kind: &str| {
        json!({"id": 100 + number, "repository": {"full_name": "shop/web"}, "updated_at": "2026-12-05T08:00:00+03:00",
            "subject": {"type": kind, "title": "One", "url": format!("https://x/api/v1/repos/shop/web/issues/{number}")}})
    };
    let mut assigned = issue(5, "shop/web");
    assigned.as_object_mut().unwrap().remove("pull_request");
    let (server, forge) = serve([
        ok(
            "GET /api/v1/notifications",
            json!([unread(5, "Issue"), unread(7, "Pull"), unread(8, "Pull"),
                {"id": 1, "subject": {"type": "Commit", "url": "https://x/abc"}}]),
        ),
        ok(
            "GET /api/v1/repos/issues/search?state=all&mentioned=true",
            json!([issue(7, "shop/web")]),
        ),
        ok("GET /api/v1/repos/issues/search", json!([assigned])),
    ])
    .await;
    let found = forge.mentions().await.unwrap();
    let seen: Vec<_> = found
        .iter()
        .map(|m| (m.id.as_str(), m.target, m.number))
        .collect();
    assert_eq!(
        seen,
        [
            ("105", MentionTarget::Issue, Some(5)),
            ("107", MentionTarget::Pull, Some(7))
        ]
    );
    assert_eq!(found[1].url, format!("{}/shop/web/pulls/7", server.url()));
    let since = "since=2026-12-05T00%3A00%3A00%2B03%3A00";
    assert_eq!(
        server
            .requests()
            .iter()
            .filter(|r| r.target.contains(since))
            .count(),
        2
    );

    // Without the scope, at least what is assigned.
    let (_server, forge) = serve([
        ("GET /api/v1/notifications", 403, "{}".into()),
        ok(
            "GET /api/v1/repos/issues/search?state=all",
            json!([issue(7, "shop/web")]),
        ),
        ok(
            "GET /api/v1/repos/issues/search",
            json!([issue(5, "shop/web")]),
        ),
    ])
    .await;
    let found = forge.mentions().await.unwrap();
    assert_eq!(
        found.iter().map(|m| m.number).collect::<Vec<_>>(),
        [Some(5)]
    );
}

#[tokio::test]
async fn the_page_of_a_pull_joins_its_rules() {
    let (_server, forge) = serve([
        me(),
        ok(
            "GET /api/v1/repos/shop/web/pulls/7/reviews",
            json!([review(1, "bia", "APPROVED")]),
        ),
        ok("GET /api/v1/repos/shop/web/pulls/7", node()),
        ok(
            "GET /api/v1/repos/shop/web/commits/abc/status",
            json!({"state": "", "statuses": null}),
        ),
        ok(
            "GET /api/v1/repos/shop/web/branches/main",
            json!({"required_approvals": 2, "user_can_merge": false}),
        ),
    ])
    .await;
    let found = forge.pull(&target()).await.unwrap();
    assert_eq!((found.approvals_required, found.approvals_left), (2, 1));
    assert_eq!(found.approved_by[0].username, "bia");
    assert!(found.can_approve && !found.can_merge && found.remove_branch && !found.squash);
    assert_eq!(found.blockers, [MergeBlocker::Approvals]);
    assert_eq!(found.pipeline, None);
}

#[tokio::test]
async fn the_diff_joins_the_files_and_their_patches() {
    let diff = "diff --git a/old.rs b/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to new.rs\n\
                diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n";
    let (_server, forge) = serve([
        ok(
            "GET /api/v1/repos/shop/web/pulls/7/files",
            json!([
                {"filename": "new.rs", "status": "renamed", "changes": 0},
                {"filename": "a.rs", "status": "changed", "additions": 1, "deletions": 1, "changes": 2},
                {"filename": "logo.png", "status": "added"}
            ]),
        ),
        ("GET /api/v1/repos/shop/web/pulls/7.diff", 200, diff.into()),
        ok("GET /api/v1/repos/shop/web/pulls/7", node()),
    ])
    .await;
    let found = forge.diff(&target()).await.unwrap();
    assert_eq!(
        (found.base_sha.as_str(), found.head_sha.as_str()),
        ("m1", "abc")
    );
    let patches: Vec<_> = found.files.iter().map(|f| f.patch.as_deref()).collect();
    assert_eq!(patches, [Some(""), Some("@@ -1 +1 @@\n-a\n+b"), None]);
    assert_eq!(found.files[0].old_path, "old.rs");
    assert_eq!(found.files[1].change, FileChange::Modified);
}

fn commit() -> PipelineRef {
    PipelineRef {
        project: "shop/web".into(),
        id: "abc".into(),
    }
}

#[tokio::test]
async fn the_jobs_come_from_actions_when_the_server_has_them() {
    let mut other = check("deploy", "success");
    other["target_url"] = "https://ci.example/1".into();
    let routes = |version: &str| {
        [
            server_version(version),
            ok(
                "GET /api/v1/repos/shop/web/commits/abc/status",
                json!({"statuses": [check("ci.yml / test (push)", "failure"), other]}),
            ),
            ok(
                "GET /api/v1/repos/shop/web/actions/runs/12/jobs",
                json!({"jobs": [{"id": 34, "name": "test", "status": "completed", "conclusion": "failure",
                    "started_at": "2026-12-01T10:00:00Z", "completed_at": "2026-12-01T10:01:30Z"},
                    {"id": 35, "name": "publish", "status": "queued", "started_at": "1970-01-01T00:00:00Z"}]}),
            ),
            ok(
                "GET /api/v1/repos/shop/web/actions/runs?head_sha=abc",
                json!({"workflow_runs": [{"id": 12, "path": "ci.yml@refs/heads/main", "head_sha": "abc"}]}),
            ),
            (
                "POST /api/v1/repos/shop/web/actions/runs/12/jobs/34/rerun",
                201,
                String::new(),
            ),
            (
                "GET /api/v1/repos/shop/web/actions/jobs/34/logs",
                200,
                "\u{1b}[31mfailed\u{1b}[0m".into(),
            ),
        ]
    };
    let (server, forge) = serve(routes("1.26.1")).await;
    let found = forge.pipeline(&commit()).await.unwrap();
    let names: Vec<&str> = found.stages.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["ci.yml", "Status"]);
    let jobs = &found.stages[0].jobs;
    assert_eq!(
        (jobs[0].id.as_str(), jobs[0].state),
        ("12-34", RunState::Failed)
    );
    assert_eq!(jobs[0].duration_secs, Some(90.0));
    assert_eq!(
        (jobs[1].started_at, jobs[1].state),
        (None, RunState::Pending)
    );
    assert_eq!(found.stages[1].jobs[0].url, "https://ci.example/1");
    let log = forge.job_log("shop/web", "12-34").await.unwrap();
    assert_eq!(log.text, "failed");
    let retry = forge.run_job("shop/web", "12-34", JobAction::Retry);
    retry.await.unwrap();
    assert_eq!(
        changes(&server)[0].0,
        "POST repos/shop/web/actions/runs/12/jobs/34/rerun"
    );
    let cancel = forge.run_job("shop/web", "12-34", JobAction::Cancel);
    assert_eq!(cancel.await.unwrap_err().code, ErrorCode::Unsupported);

    // It has the log, but cannot run it again.
    let (_server, forge) = serve(routes("1.25.0")).await;
    let found = forge.pipeline(&commit()).await.unwrap();
    assert_eq!(found.stages[0].jobs[0].id, "12:34");
    let log = forge.job_log("shop/web", "12:34").await.unwrap();
    assert_eq!(log.text, "failed");
}

#[tokio::test]
async fn an_older_server_has_only_the_statuses() {
    let (server, forge) = serve([ok(
        "GET /api/v1/repos/shop/web/commits/abc/status",
        json!({"statuses": [check("ci.yml / test (push)", "success"), check("ci.yml / lint (push)", "warning")]}),
    )])
    .await;
    let found = forge.pipeline(&commit()).await.unwrap();
    assert_eq!((found.stages.len(), found.state), (1, RunState::Success));
    let job = &found.stages[0].jobs[0];
    assert_eq!(job.name, "test (push)");
    assert_eq!(
        job.url,
        format!("{}/shop/web/actions/runs/1/jobs/0", server.url())
    );
    let before = server.requests().len();
    let log = forge.job_log("shop/web", &job.id).await.unwrap();
    assert_eq!((log, server.requests().len()), (JobLog::default(), before));
}

#[tokio::test]
async fn a_merge_sends_the_commit_on_the_screen() {
    for (version, key) in [("1.25.0", "Do"), ("1.26.0", "do")] {
        let (server, forge) = serve([
            server_version(version),
            ok("GET /api/v1/repos/shop/web/pulls/7", node()),
            // Without a body.
            (
                "POST /api/v1/repos/shop/web/pulls/7/merge",
                200,
                String::new(),
            ),
        ])
        .await;
        let merge = |head_sha: &str| PullAction::Merge {
            head_sha: head_sha.into(),
            squash: false,
            remove_branch: true,
            when_ready: true,
        };
        forge.act(&target(), &merge("abc"), None).await.unwrap();
        let mut expected = json!({"head_commit_id": "abc", "delete_branch_after_merge": true, "merge_when_checks_succeed": true});
        expected[key] = "rebase".into();
        assert_eq!(changes(&server)[0].1, expected);
        let error = forge.act(&target(), &merge(""), None).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
    }
}

#[tokio::test]
async fn a_merge_waits_for_the_server_to_check_the_pull() {
    let (server, forge) = serve([
        server_version("1.26.0"),
        ok("GET /api/v1/repos/shop/web/pulls/7", node()),
        (
            "POST /api/v1/repos/shop/web/pulls/7/merge",
            405,
            r#"{"message": "Please try again later"}"#.into(),
        ),
    ])
    .await;
    let merge = PullAction::Merge {
        head_sha: "abc".into(),
        squash: false,
        remove_branch: false,
        when_ready: false,
    };
    let (pull, wait) = (target(), CHECK[1] * 2);
    let tried = tokio::time::timeout(wait, forge.act(&pull, &merge, None)).await;
    assert!(tried.is_err() && changes(&server).len() == 2);
}

#[test]
fn a_status_of_a_workflow_without_a_name_has_only_the_job() {
    let shown = |context: &str| {
        let (group, job) = status(&check(context, "success"), None);
        (group, job.name)
    };
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(shown("/ test (push)"), pair("Status", "test (push)"));
    assert_eq!(shown("CI / test (push)"), pair("CI", "test (push)"));
    assert_eq!(shown("ci/test"), pair("Status", "ci/test"));
}

#[tokio::test]
async fn the_history_tells_what_waits_to_be_merged() {
    for (last, waits) in [
        ("pull_scheduled_merge", true),
        ("pull_cancel_scheduled_merge", false),
    ] {
        let (_server, forge) = serve([
            me(),
            ok(
                "GET /api/v1/repos/shop/web/issues/7/timeline",
                json!([{"type": "pull_scheduled_merge"}, {"type": last}, {"type": "comment"}]),
            ),
            ok("GET /api/v1/repos/shop/web/pulls/7/reviews", json!([])),
            ok("GET /api/v1/repos/shop/web/pulls/7", node()),
            ok(
                "GET /api/v1/repos/shop/web/commits/abc/status",
                json!({"statuses": []}),
            ),
        ])
        .await;
        assert_eq!(forge.pull(&target()).await.unwrap().auto_merge, waits);
    }
}

#[tokio::test]
async fn an_approval_is_of_the_last_commit_and_can_be_taken_back() {
    let (server, forge) = serve([
        me(),
        ok(
            "GET /api/v1/repos/shop/web/pulls/7/reviews",
            json!([review(4, "ana", "APPROVED"), review(5, "ana", "COMMENT")]),
        ),
        ok("GET /api/v1/repos/shop/web/pulls/7", node()),
        (
            "DELETE /api/v1/repos/shop/web/pulls/7/reviews/4",
            204,
            String::new(),
        ),
        (
            "POST /api/v1/repos/shop/web/pulls/7/reviews",
            200,
            "{}".into(),
        ),
    ])
    .await;
    let approve = |sha: &str| PullAction::Approve {
        head_sha: sha.into(),
    };
    let error = forge.act(&target(), &approve("old"), None).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::Conflict);
    assert!(changes(&server).is_empty());
    forge.act(&target(), &approve("abc"), None).await.unwrap();
    forge
        .act(&target(), &PullAction::Unapprove, None)
        .await
        .unwrap();
    let sent = changes(&server);
    assert_eq!(
        sent[0].1,
        json!({"event": "APPROVED", "body": "", "commit_id": "abc"})
    );
    assert_eq!(sent[1].0, "DELETE repos/shop/web/pulls/7/reviews/4");
}

#[tokio::test]
async fn a_draft_is_in_the_title() {
    for (title, draft, sent) in [
        ("Add search", true, Some("WIP: Add search")),
        ("wip:Add search", false, Some("Add search")),
        ("[WIP] Add search", true, None),
        ("Add search", false, None),
    ] {
        let mut v = node();
        v["title"] = title.into();
        let (server, forge) = serve([
            ok("GET /api/v1/repos/shop/web/pulls/7", v),
            ("PATCH /api/v1/repos/shop/web/pulls/7", 201, "{}".into()),
        ])
        .await;
        let action = PullAction::SetDraft { draft };
        forge.act(&target(), &action, None).await.unwrap();
        let titles: Vec<Value> = changes(&server).into_iter().map(|c| c.1).collect();
        let expected: Vec<Value> = sent.iter().map(|t| json!({ "title": t })).collect();
        assert_eq!(titles, expected, "{title}");
    }
}
