//! Written from the schema and the REST reference of GitHub; names and texts are made up.
use super::*;
use crate::{AccountConfig, connect};
use hostdeck_client::testing::Server;
use std::sync::Arc;

pub(super) type Route = (&'static str, u16, String);

pub(super) const GRAPHQL: &str = "POST /api/graphql";

pub(super) async fn open(
    route: &'static str,
    status: u16,
    body: Value,
) -> (Server, Arc<dyn Forge>) {
    serve([(route, status, body.to_string())]).await
}

pub(super) async fn serve<const N: usize>(routes: [Route; N]) -> (Server, Arc<dyn Forge>) {
    let routes =
        std::array::from_fn::<_, N, _>(|i| (routes[i].0, routes[i].1, routes[i].2.as_str()));
    let server = Server::start(routes).await;
    let config = AccountConfig {
        account: ForgeAccount {
            kind: ForgeKind::Github,
            url: server.url(),
            ..ForgeAccount::default()
        },
        token: Some(Secret::new("test-token")),
        channels: None,
    };
    (server, connect(config).unwrap())
}

/// The body of the last request that `route` answered.
pub(super) fn sent_to(server: &Server, route: &str) -> Value {
    let requests = server.requests();
    let found = requests
        .iter()
        .rfind(|r| format!("{} {}", r.method, r.target) == route)
        .unwrap();
    serde_json::from_str(&found.body).unwrap()
}

fn target() -> PullRef {
    PullRef {
        project: "shop/web".into(),
        number: 7,
    }
}

fn node() -> Value {
    json!({
        "id": "PR_1", "number": 7, "title": "Add search", "url": "https://github.example/shop/web/pull/7",
        "state": "OPEN", "isDraft": false, "createdAt": "2026-12-01T10:00:00Z", "updatedAt": "2026-12-02T10:00:00Z",
        "headRefName": "feature/search", "baseRefName": "main", "headRefOid": "abc", "mergeable": "MERGEABLE",
        "mergeStateStatus": "CLEAN", "reviewDecision": null, "viewerDidAuthor": false,
        "comments": {"totalCount": 3}, "author": {"login": "carlos", "name": "Carlos"},
        "repository": {"nameWithOwner": "shop/web", "viewerPermission": "WRITE", "isArchived": false,
            "viewerDefaultMergeMethod": "SQUASH", "deleteBranchOnMerge": false,
            "squashMergeAllowed": true, "mergeCommitAllowed": false, "rebaseMergeAllowed": true},
        "labels": {"nodes": [{"name": "backend", "color": "428bca"}]},
        "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]},
        "reviewRequests": {"nodes": []},
        "latestReviews": {"nodes": [{"state": "APPROVED", "author": {"login": "ana", "name": "Ana"}},
            {"state": "COMMENTED", "author": {"login": "carlos"}}]},
        "latestOpinionatedReviews": {"nodes": [{"id": "R_1", "state": "APPROVED", "author": {"login": "ana", "name": "Ana"}, "commit": {"oid": "abc"}}]},
        "viewerLatestReview": {"state": "APPROVED", "commit": {"oid": "abc"}},
        "reviewThreads": {"nodes": [{"isResolved": false, "comments": {"nodes": [{"author": {"login": "carlos"}}]}}]},
        "body": "Text", "changedFiles": 4, "assignees": {"nodes": []}, "autoMergeRequest": null,
        "baseRef": {"refUpdateRule": {"requiredApprovingReviewCount": 1}}
    })
}

#[test]
fn a_summary_tells_the_review_and_what_waits_for_a_reply() {
    let pull = summary(&node(), "ana");
    assert_eq!(pull.my_review, Some(ReviewState::Approved));
    assert!(pull.approved && pull.mergeable && pull.waiting_reply && !pull.outdated_review);
    assert_eq!(pull.pipeline, Some(RunState::Success));
    assert_eq!(pull.labels[0].color.as_deref(), Some("#428bca"));
    // What the author says there is not a review.
    assert_eq!(pull.reviewers.len(), 1);

    let mut moved = node();
    moved["headRefOid"] = "def".into();
    assert!(summary(&moved, "ana").outdated_review);

    // Asked again: the old approval no longer counts.
    moved["reviewRequests"] =
        json!({"nodes": [{"requestedReviewer": {"login": "ana"}}, {"requestedReviewer": null}]});
    let again = summary(&moved, "ana");
    assert_eq!(again.my_review, Some(ReviewState::Pending));
    assert!(!again.outdated_review && again.reviewers.len() == 1);
}

#[test]
fn what_blocks_the_merge_is_worked_out() {
    let blocked = |change: Value| {
        let mut v = node();
        v["mergeStateStatus"] = "BLOCKED".into();
        v["reviewThreads"] = json!({"nodes": []});
        for (key, value) in change.as_object().unwrap() {
            v[key] = value.clone();
        }
        let pull = summary(&v, "ana");
        blockers(&v, &pull)
    };
    assert_eq!(blocked(json!({"mergeStateStatus": "UNSTABLE"})), []);
    assert_eq!(blocked(json!({})), [MergeBlocker::Other]);
    assert_eq!(
        blocked(json!({"reviewDecision": "REVIEW_REQUIRED"})),
        [MergeBlocker::Approvals]
    );
    assert_eq!(
        blocked(json!({"mergeStateStatus": "DIRTY", "mergeable": "CONFLICTING"})),
        [MergeBlocker::Conflicts]
    );
    assert_eq!(blocked(json!({"state": "MERGED"})), [MergeBlocker::NotOpen]);
}

#[tokio::test]
async fn a_search_never_goes_beyond_what_involves_the_user() {
    let answer = json!({"data": {"viewer": {"login": "ana"}, "search": {
        "pageInfo": {"hasNextPage": true, "endCursor": "c2"}, "nodes": [node(), {}, null]}}});
    let (server, forge) = open(GRAPHQL, 200, answer).await;
    let filter = PullFilter {
        role: PullRole::Any,
        text: "a\" repo:x".into(),
        ..PullFilter::default()
    };
    let page = forge.pulls(&filter).await.unwrap();
    assert_eq!((page.items.len(), page.next.as_deref()), (1, Some("c2")));
    let body: Value = serde_json::from_str(&server.requests()[0].body).unwrap();
    assert_eq!(
        body["variables"]["words"],
        "is:pr is:open involves:@me in:title \"a  repo:x\" sort:updated-desc"
    );
}

#[tokio::test]
async fn a_token_that_cannot_see_the_checks_still_sees_the_pull() {
    let mut pull = node();
    pull["commits"] = Value::Null;
    let answer = json!({"data": {"viewer": {"login": "ana"}, "repository": {"pullRequest": pull}},
        "errors": [{"type": "FORBIDDEN", "message": "Resource not accessible by personal access token"}]});
    let (_server, forge) = open(GRAPHQL, 200, answer).await;
    let detail = forge.pull(&target()).await.unwrap();
    assert!(detail.pipeline.is_some() && detail.summary.pipeline.is_none());
    assert!(detail.can_merge && detail.can_approve && detail.i_approved && detail.squash);
    assert_eq!((detail.approvals_required, detail.approvals_left), (1, 0));

    // With nothing left it is a failure.
    let answer =
        json!({"data": {"repository": null}, "errors": [{"type": "NOT_FOUND", "message": "x"}]});
    let (_server, forge) = open(GRAPHQL, 200, answer).await;
    let error = forge.pull(&target()).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn only_the_conversations_in_the_code_take_answers() {
    let note = |id: &str, body: &str, day: u8| {
        json!({"id": id, "body": body, "createdAt": format!("2026-12-0{day}T10:00:00Z"),
        "lastEditedAt": null, "author": {"login": "carlos"}})
    };
    let v = json!({"id": "T_1", "isResolved": true, "path": "src/a.rs", "line": null, "originalLine": 8,
        "diffSide": "LEFT", "comments": {"nodes": [note("c", "Why?", 2)]}});
    let found = thread(&v);
    assert!(found.can_reply && found.resolved);
    let place = found.place.unwrap();
    assert_eq!((place.old_line, place.new_line), (Some(8), None));
    let plain = single(&note("d", "Nice", 1));
    assert!(!plain.can_reply && !plain.resolvable);
}

#[tokio::test]
async fn approving_an_old_commit_is_refused_before_sending() {
    let answer = json!({"data": {"repository": {"pullRequest": node()}}});
    let (server, forge) = open(GRAPHQL, 200, answer).await;
    let old = PullAction::Approve {
        head_sha: "old".into(),
    };
    let error = forge.act(&target(), &old, None).await.unwrap_err();
    assert_eq!(
        (error.code, server.requests().len()),
        (ErrorCode::Conflict, 1)
    );

    let now = PullAction::Approve {
        head_sha: "abc".into(),
    };
    forge.act(&target(), &now, None).await.unwrap();
    let body: Value = serde_json::from_str(&server.requests()[2].body).unwrap();
    assert!(
        body["query"]
            .as_str()
            .unwrap()
            .contains("$input: AddPullRequestReviewInput!")
    );
    assert_eq!(
        body["variables"]["input"],
        json!({"pullRequestId": "PR_1", "event": "APPROVE", "commitOID": "abc"})
    );
}

#[tokio::test]
async fn a_merge_sends_the_commit_and_then_deletes_the_branch() {
    let answer = json!({"data": {"repository": {"pullRequest": node()}}}).to_string();
    let branch = "DELETE /api/v3/repos/shop/web/git/refs/heads/feature/search";
    let (server, forge) = serve([(GRAPHQL, 200, answer), (branch, 204, String::new())]).await;
    let action = PullAction::Merge {
        head_sha: "abc".into(),
        squash: false,
        remove_branch: true,
        when_ready: false,
    };
    forge.act(&target(), &action, None).await.unwrap();
    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    let body: Value = serde_json::from_str(&requests[1].body).unwrap();
    assert_eq!(
        body["variables"]["input"],
        json!({"pullRequestId": "PR_1", "expectedHeadOid": "abc", "mergeMethod": "REBASE"})
    );
}

#[tokio::test]
async fn a_mutation_with_any_error_was_not_done() {
    let answer = json!({"data": {"repository": {"pullRequest": node()}, "mergePullRequest": null},
        "errors": [{"type": "UNPROCESSABLE", "message": "Head branch was modified. Review and try the merge again."}]});
    let (_server, forge) = open(GRAPHQL, 200, answer).await;
    let action = PullAction::Resolve {
        thread: "T_1".into(),
        resolved: true,
    };
    let error = forge.act(&target(), &action, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
}

#[test]
fn checks_are_grouped_by_workflow() {
    let run = |name: &str, conclusion: &str, workflow: Value| {
        json!({"__typename": "CheckRun", "databaseId": 5, "name": name,
        "status": "COMPLETED", "conclusion": conclusion, "startedAt": "2026-12-01T10:00:00Z", "completedAt": "2026-12-01T10:01:00Z",
        "url": "", "checkSuite": {"app": {"name": "Scanner"}, "workflowRun": workflow}})
    };
    let ci = json!({"workflow": {"name": "CI"}});
    let found = stages(&[
        run("unit", "SUCCESS", ci.clone()),
        run("lint", "FAILURE", ci),
        run("scan", "NEUTRAL", Value::Null),
        json!({"__typename": "StatusContext", "context": "deploy", "state": "PENDING", "targetUrl": null}),
    ]);
    let names: Vec<_> = found.iter().map(|s| (s.name.as_str(), s.state)).collect();
    assert_eq!(
        names,
        [
            ("CI", RunState::Failed),
            ("Scanner", RunState::Success),
            ("Status", RunState::Pending)
        ]
    );
    assert_eq!(
        (found[0].jobs[0].id.as_str(), found[0].jobs[0].duration_secs),
        ("5", Some(60.0))
    );
    // Only the ones of GitHub Actions have a log.
    assert_eq!(found[1].jobs[0].id, "check:5");
}

#[tokio::test]
async fn notifications_become_mentions_with_the_address_of_the_page() {
    let one = |reason: &str, kind: &str| {
        json!({"id": "9", "reason": reason, "updated_at": "2026-12-01T10:00:00Z",
        "subject": {"title": "Slow", "type": kind, "url": "https://api.github.example/repos/shop/web/issues/77"},
        "repository": {"full_name": "shop/web"}})
    };
    let answer = json!([
        one("mention", "PullRequest"),
        one("assign", "Issue"),
        one("author", "Issue"),
        one("mention", "Release")
    ]);
    let (server, forge) = open("GET /api/v3/notifications", 200, answer).await;
    let found = forge.mentions().await.unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(
        found[0].url,
        format!("{}/shop/web/pull/77", server.url().trim_end_matches('/'))
    );
}

#[tokio::test]
async fn a_token_without_notifications_shows_the_assigned_issues() {
    let answer = json!({"data": {"search": {"nodes": [{"id": "I_1", "number": 3, "title": "Slow",
        "url": "u", "createdAt": "2026-12-01T10:00:00Z", "repository": {"nameWithOwner": "shop/web"}, "author": {"login": "bia"}}]}}});
    let refused =
        json!({"message": "Resource not accessible by personal access token"}).to_string();
    let routes = [
        ("GET /api/v3/notifications", 403, refused),
        (GRAPHQL, 200, answer.to_string()),
    ];
    let (_server, forge) = serve(routes).await;
    let found = forge.mentions().await.unwrap();
    assert_eq!(
        (found[0].number, found[0].author.username.as_str()),
        (Some(3), "bia")
    );
}

#[tokio::test]
async fn the_site_and_the_server_of_a_company_have_their_own_addresses() {
    let build = |url: &str| {
        Github::new(AccountConfig {
            account: ForgeAccount {
                url: url.into(),
                ..ForgeAccount::default()
            },
            token: Some(Secret::new("t")),
            channels: None,
        })
        .unwrap()
    };
    let site = build("https://github.com");
    assert_eq!(site.http.base().as_str(), "https://api.github.com/");
    assert_eq!(site.repo("shop/web").unwrap(), "repos/shop/web");
    assert_eq!(site.page("shop/web"), "https://github.com/shop/web");
    let company = build("https://git.example");
    assert_eq!(company.repo("shop/web").unwrap(), "api/v3/repos/shop/web");
    assert!(company.repo("web").is_err());
}

#[tokio::test]
async fn a_job_runs_again_but_is_not_canceled_alone() {
    let (server, forge) = open(
        "POST /api/v3/repos/shop/web/actions/jobs/5/rerun",
        201,
        json!({}),
    )
    .await;
    forge
        .run_job("shop/web", "5", JobAction::Retry)
        .await
        .unwrap();
    let error = forge
        .run_job("shop/web", "5", JobAction::Cancel)
        .await
        .unwrap_err();
    assert_eq!(
        (error.code, server.requests().len()),
        (ErrorCode::Unsupported, 1)
    );
    // The log of another service is in its own page.
    assert_eq!(
        forge.job_log("shop/web", "check:5").await.unwrap(),
        JobLog::default()
    );
}

#[tokio::test]
async fn a_comment_on_a_removed_line_goes_to_the_old_side() {
    let answer = json!({"data": {"repository": {"pullRequest": node()}}});
    let (server, forge) = open(GRAPHQL, 200, answer).await;
    let action = PullAction::CommentLine {
        body: "Why?".into(),
        path: "a.rs".into(),
        old_path: "a.rs".into(),
        old_line: Some(3),
        new_line: None,
        base_sha: "b".into(),
        start_sha: "b".into(),
        head_sha: "h".into(),
    };
    forge.act(&target(), &action, None).await.unwrap();
    let body: Value = serde_json::from_str(&server.requests()[1].body).unwrap();
    assert_eq!(
        body["variables"]["input"],
        json!({"pullRequestId": "PR_1", "event": "COMMENT", "commitOID": "h",
            "threads": [{"path": "a.rs", "line": 3, "side": "LEFT", "body": "Why?"}]})
    );
}

#[test]
fn a_file_without_a_patch_is_not_the_same_as_one_only_renamed() {
    let moved =
        json!({"filename": "b.rs", "previous_filename": "a.rs", "status": "renamed", "changes": 0});
    let moved = file(&moved);
    assert_eq!(
        (moved.old_path.as_str(), moved.patch.as_deref()),
        ("a.rs", Some(""))
    );
    let picture = file(&json!({"filename": "a.png", "status": "modified", "changes": 0}));
    assert_eq!((picture.old_path.as_str(), picture.patch), ("a.png", None));
}

/// Ana approves, and then answers in the code.
fn answered() -> Value {
    let mut v = node();
    v["latestReviews"]["nodes"][0]["state"] = "COMMENTED".into();
    v["viewerLatestReview"]["state"] = "COMMENTED".into();
    v
}

#[test]
fn an_answer_after_an_approval_does_not_take_it_back() {
    let pull = summary(&answered(), "ana");
    assert_eq!(pull.my_review, Some(ReviewState::Approved));
    assert!(pull.approved && !pull.outdated_review);
    assert_eq!(pull.reviewers.len(), 1);

    // Dismissed: only the comment is left.
    let mut v = answered();
    v["latestOpinionatedReviews"]["nodes"][0]["state"] = "DISMISSED".into();
    let pull = summary(&v, "ana");
    assert_eq!(pull.my_review, Some(ReviewState::Commented));
    assert!(!pull.approved && pull.reviewers[0].state == ReviewState::Commented);
}

#[tokio::test]
async fn taking_an_approval_back_dismisses_the_approval_and_not_the_answer() {
    let answer =
        json!({"data": {"viewer": {"login": "ana"}, "repository": {"pullRequest": answered()}}});
    let (server, forge) = open(GRAPHQL, 200, answer).await;
    forge
        .act(&target(), &PullAction::Unapprove, None)
        .await
        .unwrap();
    let last = server.requests().pop().unwrap();
    let body: Value = serde_json::from_str(&last.body).unwrap();
    assert_eq!(body["variables"]["input"]["pullRequestReviewId"], "R_1");
}

#[test]
fn the_squash_is_only_a_choice_when_the_repository_gives_one() {
    let rule = |squash: bool, merge: bool, rebase: bool| {
        squash_rule(
            &json!({"squashMergeAllowed": squash, "mergeCommitAllowed": merge, "rebaseMergeAllowed": rebase}),
        )
    };
    assert_eq!(rule(true, false, false), SquashRule::Always);
    assert_eq!(rule(false, true, false), SquashRule::Never);
    assert_eq!(rule(true, false, true), SquashRule::Optional);
}
