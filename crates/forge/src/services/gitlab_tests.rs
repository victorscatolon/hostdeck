//! The shape of the answers was taken from public projects of gitlab.com; names and texts are made up.
use super::*;
use crate::{AccountConfig, connect, health};
use hostdeck_client::testing::Server;
use hostdeck_core::Secret;
use std::sync::Arc;

const USER: &str = r#"{"id":7,"username":"ana","name":"Ana Lima","avatar_url":null}"#;

pub(super) type Route = (&'static str, u16, String);

pub(super) fn ok(route: &'static str, body: impl ToString) -> Route {
    (route, 200, body.to_string())
}

async fn serve(routes: Vec<Route>) -> Server {
    // The server takes a list of a fixed size.
    let unused = ("UNUSED", 404, "");
    let all: [_; 12] = std::array::from_fn(|i| {
        routes.get(i).map_or(unused, |(route, status, body)| {
            (*route, *status, body.as_str())
        })
    });
    assert!(routes.len() <= all.len());
    Server::start(all).await
}

fn config(url: String) -> AccountConfig {
    AccountConfig {
        account: ForgeAccount {
            url,
            ..ForgeAccount::default()
        },
        token: Some(Secret::new("test-token")),
        channels: None,
    }
}

pub(super) async fn open(mut routes: Vec<Route>) -> (Server, Arc<dyn Forge>) {
    routes.push(ok("GET /api/v4/user", USER));
    let server = serve(routes).await;
    let forge = connect(config(server.url())).unwrap();
    (server, forge)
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
        project: "group/app".into(),
        number: 12,
    }
}

fn node(iid: &str, review: &str, open_threads: u32) -> Value {
    json!({
        "iid": iid, "title": "Add search", "webUrl": "https://git.example/group/app/-/merge_requests/12",
        "state": "opened", "draft": false, "createdAt": "2026-12-01T10:00:00Z",
        "updatedAt": "2026-12-02T10:00:00.500Z", "sourceBranch": "search", "targetBranch": "main",
        "diffHeadSha": "abc123", "conflicts": false, "approved": true, "mergeable": true,
        "userNotesCount": 4, "resolvableDiscussionsCount": 3,
        "resolvedDiscussionsCount": 3 - open_threads, "targetProject": {"fullPath": "group/app"},
        "author": {"username": "carlos", "name": "Carlos", "avatarUrl": "/uploads/a.png"},
        "labels": {"nodes": [{"title": "backend", "color": "#428bca"}]},
        "headPipeline": {"status": "SUCCESS"},
        "reviewers": {"nodes": [{"username": "ana", "name": "Ana Lima", "avatarUrl": null,
            "mergeRequestInteraction": {"approved": false, "reviewed": false, "reviewState": review}}]}
    })
}

fn page(nodes: Vec<Value>, next: Option<&str>) -> Value {
    json!({"data": {"holder": {"pulls": {
        "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next}, "nodes": nodes}}}})
}

fn note(id: u32, user: &str, resolved: bool) -> Value {
    json!({"id": id, "author": {"username": user, "name": user}, "body": "Why?", "system": false,
        "created_at": "2026-12-02T10:00:00Z", "resolvable": true, "resolved": resolved,
        "position": {"new_path": "src/a.rs", "old_path": "src/a.rs", "new_line": 8, "old_line": null}})
}

#[tokio::test]
async fn a_list_is_read_with_its_next_page() {
    let answer = page(vec![node("12", "REQUESTED_CHANGES", 1)], Some("c2"));
    let (server, forge) = open(vec![ok("POST /api/graphql", answer)]).await;
    let filter = PullFilter {
        role: PullRole::Reviewer,
        text: " search ".into(),
        ..PullFilter::default()
    };
    let page = forge.pulls(&filter).await.unwrap();
    assert_eq!(page.next.as_deref(), Some("c2"));
    let pull = &page.items[0];
    assert_eq!(pull.reference, target());
    assert_eq!(pull.updated_at - pull.created_at, 86_400_500);
    assert_eq!(pull.my_review, Some(ReviewState::ChangesRequested));
    assert_eq!(pull.pipeline, Some(RunState::Success));
    assert_eq!((pull.open_threads, pull.head_sha.as_str()), (1, "abc123"));
    let avatar = pull.author.avatar_url.as_deref().unwrap();
    assert!(avatar.starts_with("http://127.0.0.1") && avatar.ends_with("/uploads/a.png"));

    let seen = &server.requests()[0];
    assert!(seen.body.contains("reviewRequestedMergeRequests"));
    assert!(seen.body.contains(r#""text":"search""#));
    assert_eq!(seen.header("authorization"), Some("Bearer test-token"));
}

#[tokio::test]
async fn an_old_server_is_asked_only_for_what_it_knows() {
    let refusal = json!({"errors": [{"message": "Field 'reviewState' doesn't exist on type 'X'"}]});
    let mut item = node("12", "", 0);
    item["reviewers"]["nodes"][0]["mergeRequestInteraction"] =
        json!({"approved": true, "reviewed": true});
    let (server, forge) = open(vec![
        ok("POST /api/graphql | reviewState", refusal),
        ok("POST /api/graphql", page(vec![item], None)),
    ])
    .await;
    for _ in 0..2 {
        let page = forge.pulls(&PullFilter::default()).await.unwrap();
        assert_eq!(page.items[0].my_review, Some(ReviewState::Approved));
    }
    let refused = server
        .requests()
        .iter()
        .filter(|r| r.body.contains("reviewState"))
        .count();
    assert_eq!(refused, 1);
}

#[tokio::test]
async fn the_inbox_separates_new_reviews_replies_and_mentions() {
    let mut done = node("20", "APPROVED", 0);
    done["targetProject"]["fullPath"] = "group/done".into();
    let reviewed = json!({"data": {"project": {"mergeRequest": {"reviewers": {"nodes": [
        {"username": "ana", "mergeRequestInteraction": {"updatedAt": "2026-12-03T00:00:00Z"}}]}}}}});
    let mut mine = node("30", "UNREVIEWED", 1);
    mine["reviewers"]["nodes"] = json!([]);
    let discussions =
        json!([{"id": "d1", "notes": [note(1, "ana", false), note(2, "carlos", false)]}]);
    let todos = json!([
        {"id": 1, "action_name": "mentioned", "target_type": "Issue", "target": {"iid": 5, "title": "Slow"},
         "target_url": "https://git.example/i/5", "project": {"path_with_namespace": "group/app"},
         "author": {"username": "carlos"}, "created_at": "2026-12-02T10:00:00Z"},
        {"id": 2, "action_name": "build_failed", "target_type": "MergeRequest"},
        {"id": 3, "action_name": "assigned", "target_type": "MergeRequest"}]);
    let (_server, forge) = open(vec![
        ok("POST /api/graphql | updatedAt } } }", reviewed),
        ok(
            "POST /api/graphql | reviewRequested",
            page(
                vec![node("12", "UNREVIEWED", 0), node("13", "APPROVED", 0), done],
                None,
            ),
        ),
        ok(
            "POST /api/graphql | authored",
            page(vec![mine.clone()], None),
        ),
        ok("POST /api/graphql | assigned", page(vec![mine], None)),
        // Pushed before the review in one, after it in the other.
        ok(
            "GET /api/v4/projects/group%2Fdone/merge_requests/20/versions",
            r#"[{"created_at":"2026-12-02T00:00:00Z"}]"#,
        ),
        ok(
            "GET /api/v4/projects/group%2Fapp/merge_requests/13/versions",
            r#"[{"created_at":"2026-12-04T00:00:00Z"}]"#,
        ),
        ok(
            "GET /api/v4/projects/group%2Fapp/merge_requests/30/discussions",
            discussions,
        ),
        ok("GET /api/v4/todos", todos),
    ])
    .await;
    let inbox = forge.inbox().await.unwrap();
    let found: Vec<_> = inbox
        .items
        .iter()
        .map(|i| (i.group, i.pull.reference.number))
        .collect();
    assert_eq!(
        found,
        [
            (AttentionGroup::Review, 12),
            (AttentionGroup::Review, 13),
            (AttentionGroup::Reply, 30)
        ]
    );
    assert_eq!(inbox.me, "ana");
    assert!(inbox.mine.iter().any(|p| p.reference.number == 30));
    assert_eq!(inbox.mentions.len(), 1);
    assert_eq!(inbox.mentions[0].target, MentionTarget::Issue);
}

#[tokio::test]
async fn the_detail_joins_approvals_and_reviewers_and_finds_the_pipeline_of_a_fork() {
    let answer = json!({"iid": 12, "project_id": 3, "title": "Add search", "description": "Body",
        "state": "opened", "draft": true, "sha": "abc123",
        "web_url": "https://git.example/group/app/-/merge_requests/12",
        "created_at": "2026-12-01T10:00:00Z", "updated_at": "2026-12-01T10:00:00Z",
        "author": {"username": "carlos"}, "assignees": [], "reviewers": [{"username": "ana"}],
        "labels": ["backend"], "detailed_merge_status": "draft_status", "has_conflicts": true,
        "blocking_discussions_resolved": false, "changes_count": "1000+", "user": {"can_merge": true},
        "head_pipeline": {"id": 99, "project_id": 44, "status": "running"}});
    let approvals = json!({"approved": false, "approvals_required": 2, "approvals_left": 1,
        "approved_by": [{"user": {"username": "bia"}}], "user_can_approve": true,
        "require_password_to_approve": true});
    let (_server, forge) = open(vec![
        ok(
            "GET /api/v4/projects/group%2Fapp/merge_requests/12/approvals",
            approvals,
        ),
        ok(
            "GET /api/v4/projects/group%2Fapp/merge_requests/12/reviewers",
            r#"[{"user":{"username":"ana"},"state":"reviewed"}]"#,
        ),
        ok("GET /api/v4/projects/group%2Fapp/merge_requests/12", answer),
    ])
    .await;
    let detail = forge.pull(&target()).await.unwrap();
    assert_eq!(detail.summary.my_review, Some(ReviewState::Commented));
    assert_eq!(
        detail.pipeline.unwrap(),
        PipelineRef {
            project: "44".into(),
            id: "99".into()
        }
    );
    assert_eq!(
        detail.blockers,
        [
            MergeBlocker::Draft,
            MergeBlocker::Conflicts,
            MergeBlocker::Approvals,
            MergeBlocker::OpenThreads
        ]
    );
    assert!(detail.can_approve && detail.password_to_approve && !detail.summary.mergeable);
    assert_eq!(detail.changed_files, Some(1000));
    assert_eq!(detail.approved_by[0].username, "bia");
}

#[tokio::test]
async fn threads_tell_their_place_and_whether_they_are_resolved() {
    let body = json!([
        {"id": "a", "notes": [note(1, "ana", true), note(2, "carlos", true)]},
        {"id": "b", "notes": [{"id": 3, "body": "added 1 commit", "system": true, "resolvable": false,
            "author": {"username": "carlos"}, "created_at": "2026-12-02T10:00:00Z"}]}]);
    let (_server, forge) = open(vec![ok(
        "GET /api/v4/projects/group%2Fapp/merge_requests/12/discussions",
        body,
    )])
    .await;
    let threads = forge.threads(&target()).await.unwrap();
    assert!(threads[0].resolvable && threads[0].resolved);
    let place = threads[0].place.as_ref().unwrap();
    assert_eq!((place.new_line, place.old_line), (Some(8), None));
    assert!(!threads[1].resolvable && threads[1].place.is_none());
    assert!(threads[1].comments[0].system);
}

#[tokio::test]
async fn a_pipeline_groups_the_jobs_and_follows_a_child() {
    let job = |id: u32, stage: &str, status: &str, allowed: bool| json!({"id": id, "name": format!("job-{id}"), "stage": stage, "status": status, "allow_failure": allowed});
    let mut bridge = job(5, "deploy", "success", false);
    bridge["downstream_pipeline"] = json!({"id": 100, "project_id": 45, "status": "running"});
    let (_server, forge) = open(vec![
        // Newest first, as the service sends.
        ok(
            "GET /api/v4/projects/44/pipelines/99/jobs",
            json!([
                job(4, "test", "failed", false),
                job(3, "test", "success", false),
                job(1, "build", "failed", true),
                job(2, "build", "success", false)
            ]),
        ),
        ok(
            "GET /api/v4/projects/44/pipelines/99/bridges",
            json!([bridge]),
        ),
        ok(
            "GET /api/v4/projects/44/pipelines/99",
            r#"{"id":99,"status":"failed","ref":"search","sha":"abc123","duration":12}"#,
        ),
    ])
    .await;
    let reference = PipelineRef {
        project: "44".into(),
        id: "99".into(),
    };
    let pipeline = forge.pipeline(&reference).await.unwrap();
    let stages: Vec<_> = pipeline
        .stages
        .iter()
        .map(|s| (s.name.as_str(), s.state))
        .collect();
    assert_eq!(
        stages,
        [
            ("build", RunState::Success),
            ("test", RunState::Failed),
            ("deploy", RunState::Success)
        ]
    );
    let child = pipeline.stages[2].jobs[0].child.as_ref().unwrap();
    assert_eq!((child.project.as_str(), child.id.as_str()), ("45", "100"));
}

#[tokio::test]
async fn a_log_comes_as_plain_text() {
    let (_server, forge) = open(vec![ok(
        "GET /api/v4/projects/44/jobs/4/trace",
        "\u{1b}[31mfailed\u{1b}[0m\n",
    )])
    .await;
    assert_eq!(forge.job_log("44", "4").await.unwrap().text, "failed\n");
}

#[tokio::test]
async fn the_test_tells_the_expiry_and_a_scope_that_falls_short() {
    let (_server, forge) = open(vec![
        ok(
            "GET /api/v4/personal_access_tokens/self",
            r#"{"scopes":["read_api"],"expires_at":"2027-01-31"}"#,
        ),
        ok("GET /api/v4/metadata", r#"{"version":"17.5.1-ee"}"#),
    ])
    .await;
    let test = forge.test().await.unwrap();
    assert_eq!(test.user.username, "ana");
    assert_eq!(test.version.as_deref(), Some("17.5.1-ee"));
    assert_eq!(test.token_expires_on.as_deref(), Some("2027-01-31"));
    assert_eq!(test.missing_scopes, ["api"]);
}

#[tokio::test]
async fn an_old_server_that_does_not_tell_is_not_a_failure() {
    let (_server, forge) = open(Vec::new()).await;
    let test = forge.test().await.unwrap();
    assert!(test.version.is_none() && test.scopes.is_empty() && test.missing_scopes.is_empty());
}

#[tokio::test]
async fn no_answer_is_not_the_same_as_a_refused_token() {
    let refused = serve(vec![(
        "GET /",
        401,
        r#"{"message":"401 Unauthorized"}"#.into(),
    )])
    .await;
    let forge = connect(config(refused.url())).unwrap();
    assert_eq!(
        health(&forge.test().await.unwrap_err()),
        ForgeHealth::Refused
    );

    // Nobody listens here any more.
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let forge = connect(config(format!("http://127.0.0.1:{port}"))).unwrap();
    assert_eq!(
        health(&forge.test().await.unwrap_err()),
        ForgeHealth::Offline
    );
}

#[tokio::test]
async fn a_site_below_a_path_keeps_the_path_out_of_the_project() {
    let list = r#"[{"iid":1,"project_id":3,"state":"opened","web_url":"https://git.example/git/group/sub/app/-/merge_requests/1"}]"#;
    let server = serve(vec![
        ok("GET /git/api/v4/user", USER),
        ok("GET /git/api/v4/merge_requests?scope=all", list),
    ])
    .await;
    let forge = connect(config(server.url() + "/git")).unwrap();
    let filter = PullFilter {
        role: PullRole::Any,
        ..PullFilter::default()
    };
    let page = forge.pulls(&filter).await.unwrap();
    assert_eq!(page.items[0].reference.project, "group/sub/app");
    assert_eq!(page.next, None);
}

#[tokio::test]
async fn the_project_is_filtered_by_the_server_and_not_after_the_page() {
    let (server, forge) = open(vec![ok("POST /api/graphql", page(vec![], None))]).await;
    let filter = PullFilter {
        project: Some("group/app".into()),
        ..PullFilter::default()
    };
    forge.pulls(&filter).await.unwrap();
    let body = &server.requests()[0].body;
    assert!(body.contains("projectPath: $path") && body.contains(r#""path":"group/app""#));
}

#[tokio::test]
async fn without_mentions_the_inbox_still_comes_but_not_with_a_refused_token() {
    let routes = |status| {
        vec![
            ok(
                "POST /api/graphql | reviewRequested",
                page(vec![node("12", "UNREVIEWED", 0)], None),
            ),
            ok("POST /api/graphql", page(vec![], None)),
            ("GET /api/v4/todos", status, "{}".to_owned()),
        ]
    };
    let (_server, forge) = open(routes(403)).await;
    let inbox = forge.inbox().await.unwrap();
    assert_eq!(inbox.items.len(), 1);
    assert_eq!(
        inbox.mentions_error.unwrap().code,
        ErrorCode::PermissionDenied
    );
    for status in [401, 503] {
        let (_server, forge) = open(routes(status)).await;
        assert!(forge.inbox().await.is_err());
    }
}

#[tokio::test]
async fn a_token_is_replaced_always_with_a_date() {
    let route = "POST /api/v4/personal_access_tokens/self/rotate";
    let made = json!({"token": "new-token", "expires_at": "2027-12-01"});
    let (server, forge) = open(vec![ok(route, made)]).await;
    let new = forge.renew_token("2027-12-01").await.unwrap();
    assert_eq!(new.token.expose(), "new-token");
    assert_eq!(new.expires_on.as_deref(), Some("2027-12-01"));
    assert_eq!(sent_to(&server, route), json!({"expires_at": "2027-12-01"}));
}

#[tokio::test]
async fn an_avatar_of_another_server_is_left_out() {
    let mut item = node("12", "UNREVIEWED", 0);
    item["author"]["avatarUrl"] = "https://secure.gravatar.com/avatar/1".into();
    let (_server, forge) = open(vec![ok("POST /api/graphql", page(vec![item], None))]).await;
    let page = forge.pulls(&PullFilter::default()).await.unwrap();
    assert_eq!(page.items[0].author.avatar_url, None);
}

/// Prints the queries, to check them by hand against the schema of a real server.
#[test]
#[ignore = "only prints"]
fn print_queries() {
    for old in [false, true] {
        println!(
            "Q {}",
            query(&Owner::Me("authoredMergeRequests", None), old)
        );
        println!(
            "Q {}",
            query(&Owner::Me("authoredMergeRequests", Some("p")), old)
        );
        println!("Q {}", query(&Owner::Project("p"), old));
    }
    println!("Q {REVIEWED_AT}");
}

const PULL: &str = "/api/v4/projects/group%2Fapp/merge_requests/12";

/// What was sent by one action, given the answer to it.
async fn sent(action: PullAction, route: &'static str, answer: Value) -> (String, Value) {
    let (server, forge) = open(vec![ok(route, answer)]).await;
    forge.act(&target(), &action, None).await.unwrap();
    let request = server.requests().remove(0);
    let body = serde_json::from_str(&request.body).unwrap();
    (request.target, body)
}

#[tokio::test]
async fn comments_and_threads_are_written_where_they_belong() {
    let body = "Done".to_owned();
    let route = "POST /api/v4/projects/group%2Fapp/merge_requests/12/notes";
    let (path, seen) = sent(PullAction::Comment { body: body.clone() }, route, json!({})).await;
    assert_eq!(
        (path.as_str(), seen),
        (&*format!("{PULL}/notes"), json!({"body": "Done"}))
    );

    let thread = "ab/c".to_owned();
    let reply = PullAction::Reply {
        thread: "abc".into(),
        body,
    };
    let route = "POST /api/v4/projects/group%2Fapp/merge_requests/12/discussions/abc/notes";
    assert_eq!(
        sent(reply, route, json!({})).await.1,
        json!({"body": "Done"})
    );

    let route = "PUT /api/v4/projects/group%2Fapp/merge_requests/12/discussions/ab%2Fc";
    let resolve = PullAction::Resolve {
        thread,
        resolved: true,
    };
    assert_eq!(
        sent(resolve, route, json!({})).await.1,
        json!({"resolved": true})
    );
}

#[tokio::test]
async fn approving_and_merging_send_the_commit_on_the_screen() {
    let approve = "POST /api/v4/projects/group%2Fapp/merge_requests/12/approve";
    let (server, forge) = open(vec![ok(approve, json!({}))]).await;
    let action = PullAction::Approve {
        head_sha: "abc".into(),
    };
    let password = Secret::new("hunter2");
    forge
        .act(&target(), &action, Some(&password))
        .await
        .unwrap();
    let body: Value = serde_json::from_str(&server.requests()[0].body).unwrap();
    assert_eq!(body, json!({"sha": "abc", "approval_password": "hunter2"}));

    let merge = |when_ready| PullAction::Merge {
        head_sha: "abc".into(),
        squash: true,
        remove_branch: false,
        when_ready,
    };
    let route = "PUT /api/v4/projects/group%2Fapp/merge_requests/12/merge";
    let now = json!({"sha": "abc", "squash": true, "should_remove_source_branch": false});
    assert_eq!(sent(merge(false), route, json!({})).await.1, now);
    let later = sent(merge(true), route, json!({})).await.1;
    assert_eq!(later["auto_merge"], true);
    assert_eq!(later["merge_when_pipeline_succeeds"], true);

    // Without the commit nothing is sent.
    let (server, forge) = open(vec![]).await;
    let blind = PullAction::Approve {
        head_sha: String::new(),
    };
    let error = forge.act(&target(), &blind, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidInput);
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn a_commit_that_arrived_meanwhile_is_a_conflict() {
    let route = "PUT /api/v4/projects/group%2Fapp/merge_requests/12/merge";
    let answer = json!({"message": "SHA does not match HEAD of source branch"});
    let (_server, forge) = open(vec![(route, 409, answer.to_string())]).await;
    let action = PullAction::Merge {
        head_sha: "abc".into(),
        squash: false,
        remove_branch: true,
        when_ready: false,
    };
    let error = forge.act(&target(), &action, None).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
}

#[tokio::test]
async fn not_being_allowed_is_not_a_refused_token() {
    let route = "POST /api/v4/projects/group%2Fapp/merge_requests/12/unapprove";
    let answer = || (route, 401, r#"{"message":"401 Unauthorized"}"#.to_owned());
    let (_server, forge) = open(vec![answer()]).await;
    let error = forge
        .act(&target(), &PullAction::Unapprove, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PermissionDenied);

    let refused = ("GET /api/v4/user", 401, "{}".to_owned());
    let server = serve(vec![answer(), refused]).await;
    let forge = connect(config(server.url())).unwrap();
    let error = forge
        .act(&target(), &PullAction::Unapprove, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::AuthFailed);
}

#[tokio::test]
async fn a_mutation_tells_its_own_failure() {
    let done = json!({"data": {"done": {"errors": []}}});
    let draft = PullAction::SetDraft { draft: true };
    let (_, body) = sent(draft, "POST /api/graphql", done).await;
    assert_eq!(
        body["variables"],
        json!({"path": "group/app", "iid": "12", "value": true})
    );
    assert!(
        body["query"]
            .as_str()
            .unwrap()
            .contains("mergeRequestSetDraft")
    );

    let failed = json!({"data": {"done": {"errors": ["You are not a reviewer"]}}});
    let (_server, forge) = open(vec![ok("POST /api/graphql", failed)]).await;
    let error = forge
        .act(
            &target(),
            &PullAction::RequestChanges {
                body: "Tests".into(),
            },
            None,
        )
        .await
        .unwrap_err();
    assert!(error.message.contains("not a reviewer"));
}

#[tokio::test]
async fn a_job_is_started_again() {
    let route = "POST /api/v4/projects/9/jobs/33/retry";
    let (server, forge) = open(vec![ok(route, json!({"id": 34}))]).await;
    forge.run_job("9", "33", JobAction::Retry).await.unwrap();
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn the_changes_come_with_the_commits_a_comment_needs() {
    let mr = json!({"diff_refs": {"base_sha": "b", "start_sha": "s", "head_sha": "h"}});
    let one = |path: &str, diff: &str, renamed: bool, large: bool| {
        json!({"old_path": "a.rs", "new_path": path,
        "diff": diff, "new_file": false, "deleted_file": false, "renamed_file": renamed, "too_large": large})
    };
    let files = json!([
        one("a.rs", "@@ -1,2 +1,2 @@\n-x\n+y\n z\n", false, false),
        one("b.rs", "", true, false),
        one("big.rs", "", false, true),
    ]);
    let (_server, forge) = open(vec![
        ok(
            "GET /api/v4/projects/group%2Fapp/merge_requests/12/diffs",
            files.clone(),
        ),
        ok(
            "GET /api/v4/projects/group%2Fapp/merge_requests/12",
            mr.clone(),
        ),
    ])
    .await;
    let diff = forge.diff(&target()).await.unwrap();
    assert_eq!(
        (
            diff.base_sha.as_str(),
            diff.start_sha.as_str(),
            diff.head_sha.as_str()
        ),
        ("b", "s", "h")
    );
    assert_eq!((diff.files[0].additions, diff.files[0].deletions), (1, 1));
    assert_eq!(
        (diff.files[1].change, diff.files[1].patch.as_deref()),
        (FileChange::Renamed, Some(""))
    );
    assert_eq!(diff.files[2].patch, None);

    // An old server has them all in one answer.
    let (_server, forge) = open(vec![
        (
            "GET /api/v4/projects/group%2Fapp/merge_requests/12/diffs",
            404,
            "{}".into(),
        ),
        ok(
            "GET /api/v4/projects/group%2Fapp/merge_requests/12/changes",
            json!({"changes": files, "overflow": true}),
        ),
        ok("GET /api/v4/projects/group%2Fapp/merge_requests/12", mr),
    ])
    .await;
    let diff = forge.diff(&target()).await.unwrap();
    assert!(diff.truncated && diff.files.len() == 3);
}

#[tokio::test]
async fn a_comment_on_a_line_tells_the_three_commits() {
    let action = PullAction::CommentLine {
        body: "Why?".into(),
        path: "b.rs".into(),
        old_path: "a.rs".into(),
        old_line: Some(3),
        new_line: Some(4),
        base_sha: "b".into(),
        start_sha: "s".into(),
        head_sha: "h".into(),
    };
    let route = "POST /api/v4/projects/group%2Fapp/merge_requests/12/discussions";
    let (_, body) = sent(action, route, json!({})).await;
    assert_eq!(
        body["position"],
        json!({"position_type": "text", "base_sha": "b", "start_sha": "s", "head_sha": "h",
            "old_path": "a.rs", "new_path": "b.rs", "old_line": 3, "new_line": 4})
    );
}
