//! Two people on a real Gitea and a real Forgejo. Start them with
//! `docker compose -f docker/compose.yml up -d gitea forgejo`. `PORTOPUS_TEST_GITEA` is the address of
//! another one, to try an older version.
#![allow(clippy::unwrap_used, clippy::panic)]
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::Method;
use portopus_client::{Auth, Http, HttpOptions};
use portopus_core::forge::*;
use portopus_core::{ErrorCode, Result, Secret};
use portopus_forge::{AccountConfig, Forge, connect};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const PASSWORD: &str = "deck-test-2026";

/// The permissions that the tutorial asks for.
const SCOPES: [&str; 5] = [
    "write:repository",
    "write:issue",
    "read:user",
    "read:notification",
    "read:organization",
];

fn servers() -> Vec<String> {
    match std::env::var("PORTOPUS_TEST_GITEA") {
        Ok(address) => vec![address],
        Err(_) => vec![
            "http://127.0.0.1:43080".into(),
            "http://127.0.0.1:43081".into(),
        ],
    }
}

/// An organization with a private project: `author` owns it, and `reviewer` can write in it.
struct World {
    address: String,
    admin: Http,
    owner: Http,
    org: String,
    author_name: String,
    reviewer_name: String,
    project: String,
    author: Arc<dyn Forge>,
    reviewer: Arc<dyn Forge>,
}

impl World {
    async fn new(address: &str) -> Self {
        let id = portopus_core::new_id().replace('-', "");
        let id = &id[id.len() - 12..];
        let admin = http(
            address,
            Auth::from_source("deck", Some(Secret::new("deck-test"))),
        );
        let (author_name, reviewer_name) = (format!("ana{id}"), format!("bia{id}"));
        for user in [&author_name, &reviewer_name] {
            let body = json!({"username": user, "email": format!("{user}@example.com"),
                "password": PASSWORD, "must_change_password": false});
            write(&admin, Method::POST, "admin/users", body).await;
        }
        let owner = token(address, &author_name, "owner", &["all"]).await;
        let org = format!("shop{id}");
        let this = Self {
            owner: http(address, Auth::Bearer(owner)),
            author: account(address, token(address, &author_name, "app", &SCOPES).await),
            reviewer: account(
                address,
                token(address, &reviewer_name, "app", &SCOPES).await,
            ),
            address: address.to_owned(),
            project: format!("{org}/web"),
            admin,
            org,
            author_name,
            reviewer_name,
        };
        write(
            &this.owner,
            Method::POST,
            "orgs",
            json!({ "username": this.org }),
        )
        .await;
        let body =
            json!({"name": "web", "auto_init": true, "default_branch": "main", "private": true});
        let path = format!("orgs/{}/repos", this.org);
        write(&this.owner, Method::POST, &path, body).await;
        let person = format!("collaborators/{}", this.reviewer_name);
        this.set(Method::PUT, &person, json!({"permission": "write"}))
            .await;
        this
    }

    /// Changes something in the project, out of the app.
    async fn set(&self, method: Method, path: &str, body: Value) -> Value {
        let path = format!("repos/{}/{path}", self.project);
        write(&self.owner, method, &path, body).await
    }

    /// `branch` is where the file goes, and `new_branch` a branch to create from there.
    async fn file(&self, path: &str, content: &[u8], branch: &str, new_branch: Option<&str>) {
        let mut body = json!({"message": format!("Add {path}"), "content": STANDARD.encode(content), "branch": branch});
        if let Some(name) = new_branch {
            body["new_branch"] = name.into();
        }
        self.set(Method::POST, &format!("contents/{}", encoded(path)), body)
            .await;
    }

    async fn sha_of(&self, path: &str, branch: &str) -> Value {
        let path = format!("api/v1/repos/{}/contents/{}", self.project, encoded(path));
        self.owner.get(&path, &[("ref", branch)]).await.unwrap()["sha"].take()
    }

    async fn pull(&self, branch: &str, title: &str) -> PullRef {
        // The branches of a new commit may take a moment to show up.
        eventually(
            || self.author.branches(&self.project, ""),
            |b| b.iter().any(|b| b.name == branch),
        )
        .await;
        let pull = NewPull {
            project: self.project.clone(),
            source_branch: branch.into(),
            target_branch: "main".into(),
            title: title.into(),
            reviewers: vec![self.reviewer_name.clone()],
            ..NewPull::default()
        };
        let made = self.author.create_pull(&pull).await.unwrap();
        assert!(!made.reviewers_missing);
        made.reference
    }

    /// Without this, the project stays for whoever looks into a failure.
    async fn remove(self) {
        for path in [
            format!("repos/{}", self.project),
            format!("orgs/{}", self.org),
            format!("admin/users/{}", self.author_name),
            format!("admin/users/{}", self.reviewer_name),
        ] {
            self.admin.delete(&format!("api/v1/{path}")).await.unwrap();
        }
    }
}

fn encoded(path: &str) -> String {
    let parts: Vec<_> = path.split('/').map(portopus_client::segment).collect();
    parts.join("/")
}

fn http(address: &str, auth: Auth) -> Http {
    Http::new(HttpOptions::new(address, auth)).unwrap()
}

async fn write(http: &Http, method: Method, path: &str, body: Value) -> Value {
    let path = format!("api/v1/{path}");
    http.write(method, &path, &[], Some(&body)).await.unwrap()
}

async fn token(address: &str, user: &str, name: &str, scopes: &[&str]) -> Secret {
    let user_http = http(
        address,
        Auth::from_source(user, Some(Secret::new(PASSWORD))),
    );
    let body = json!({ "name": name, "scopes": scopes });
    let path = format!("users/{user}/tokens");
    let made = write(&user_http, Method::POST, &path, body).await;
    Secret::new(made["sha1"].as_str().unwrap())
}

fn account(address: &str, token: Secret) -> Arc<dyn Forge> {
    connect(AccountConfig {
        account: ForgeAccount {
            kind: ForgeKind::Gitea,
            url: address.into(),
            ..ForgeAccount::default()
        },
        token: Some(token),
        channels: None,
    })
    .unwrap()
}

/// Some of it is worked out by the server after the answer.
async fn eventually<T: std::fmt::Debug, F: Future<Output = Result<T>>>(
    ask: impl Fn() -> F,
    enough: impl Fn(&T) -> bool,
) -> T {
    let mut last = None;
    for _ in 0..60 {
        let found = ask().await.unwrap();
        if enough(&found) {
            return found;
        }
        last = Some(found);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("it did not happen in time: {last:?}");
}

async fn act(who: &Arc<dyn Forge>, pull: &PullRef, action: PullAction) {
    who.act(pull, &action, None).await.unwrap();
}

/// No pull here has conflicts, but one that is still being checked looks like it has.
async fn read(who: &Arc<dyn Forge>, pull: &PullRef) -> PullDetail {
    eventually(|| who.pull(pull), |d| !d.summary.conflicts).await
}

async fn refused(who: &Arc<dyn Forge>, pull: &PullRef, action: PullAction) -> ErrorCode {
    who.act(pull, &action, None).await.unwrap_err().code
}

fn approve(head_sha: &str) -> PullAction {
    PullAction::Approve {
        head_sha: head_sha.into(),
    }
}

fn merge(head_sha: &str, squash: bool, when_ready: bool) -> PullAction {
    PullAction::Merge {
        head_sha: head_sha.into(),
        squash,
        remove_branch: squash,
        when_ready,
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn an_account_sees_its_projects_and_pulls() {
    for address in servers() {
        let w = World::new(&address).await;
        let tested = w.author.test().await.unwrap();
        assert_eq!(tested.user.username, w.author_name);
        assert!(tested.missing_scopes.is_empty(), "{tested:?}");
        println!("{address}: {:?}", tested.version);
        let scopes = ["read:user", "read:repository"];
        let poor = token(&w.address, &w.author_name, "poor", &scopes).await;
        let missing = account(&w.address, poor)
            .test()
            .await
            .unwrap()
            .missing_scopes;
        assert_eq!(missing, ["write:issue", "read:notification"]);
        let wrong = account(&w.address, Secret::new("0".repeat(40)));
        assert_eq!(wrong.test().await.unwrap_err().code, ErrorCode::AuthFailed);

        for (path, name) in [
            (format!("repos/{}/labels", w.project), "bug"),
            (format!("orgs/{}/labels", w.org), "urgent"),
        ] {
            let body = json!({"name": name, "color": "#ff0000"});
            write(&w.owner, Method::POST, &path, body).await;
        }
        w.file(".gitea/pull_request_template.md", b"## What", "main", None)
            .await;
        w.file("a.txt", b"one\n", "main", Some("feat/search")).await;

        let projects = w.author.projects("WEB").await.unwrap();
        assert!(projects.iter().any(|p| p.path == w.project), "{projects:?}");
        let detail = w.author.project(&w.project).await.unwrap();
        assert_eq!(detail.template.trim(), "## What");
        let labels: Vec<_> = detail.labels.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(labels, ["bug", "urgent"]);
        assert_eq!(detail.labels[0].color.as_deref(), Some("#ff0000"));
        let people = w.author.people(&w.project, "BIA").await.unwrap();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].id, w.reviewer_name);

        let pull = w.pull("feat/search", "Add search").await;
        let branches = w.author.branches(&w.project, "search").await.unwrap();
        assert_eq!(branches.len(), 1);
        assert!(branches[0].mine && branches[0].has_pull, "{branches:?}");
        for (who, role, count) in [
            (&w.author, PullRole::Author, 1),
            (&w.author, PullRole::Reviewer, 0),
            (&w.reviewer, PullRole::Reviewer, 1),
            (&w.reviewer, PullRole::Author, 0),
            (&w.reviewer, PullRole::Any, 1),
        ] {
            for project in [None, Some(w.project.clone())] {
                let filter = PullFilter {
                    role,
                    project,
                    ..PullFilter::default()
                };
                let page = eventually(|| who.pulls(&filter), |p| p.items.len() == count).await;
                assert!(page.items.iter().all(|p| p.reference == pull), "{filter:?}");
            }
        }

        let detail = read(&w.author, &pull).await;
        assert!(!detail.can_approve && detail.can_merge && !detail.summary.draft);
        act(&w.author, &pull, PullAction::SetDraft { draft: true }).await;
        let detail = read(&w.author, &pull).await;
        assert_eq!(detail.blockers, [MergeBlocker::Draft]);
        assert_eq!(detail.summary.title, "WIP: Add search");
        act(&w.author, &pull, PullAction::SetDraft { draft: false }).await;
        for (open, state) in [(false, PullState::Closed), (true, PullState::Open)] {
            act(&w.author, &pull, PullAction::SetOpen { open }).await;
            assert_eq!(read(&w.author, &pull).await.summary.state, state);
        }
        w.remove().await;
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn the_changes_are_read_and_commented() {
    for address in servers() {
        let w = World::new(&address).await;
        let text = b"one\ntwo\nthree\nfour\n";
        for path in ["changed.txt", "old name.txt"] {
            w.file(path, text, "main", None).await;
        }
        // Different, or it could be the one that was renamed.
        w.file("gone.txt", b"1\n2\n", "main", None).await;
        w.file(
            "docs/a\u{e7}\u{e3}o \"nova\".txt",
            b"one\ntwo\n",
            "main",
            Some("feat/a"),
        )
        .await;
        w.file(
            "logo.png",
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0",
            "feat/a",
            None,
        )
        .await;
        let changed = json!({"message": "Change", "branch": "feat/a", "sha": w.sha_of("changed.txt", "feat/a").await,
            "content": STANDARD.encode("one\nthree\nfour\nfive\n")});
        w.set(Method::PUT, "contents/changed.txt", changed).await;
        let moved = json!({"message": "Move", "branch": "feat/a", "sha": w.sha_of("old name.txt", "feat/a").await,
            "content": STANDARD.encode(text), "from_path": "old name.txt"});
        w.set(Method::PUT, "contents/new%20name.txt", moved).await;
        let gone = json!({"message": "Delete", "branch": "feat/a", "sha": w.sha_of("gone.txt", "feat/a").await});
        w.set(Method::DELETE, "contents/gone.txt", gone).await;

        let pull = w.pull("feat/a", "Many changes").await;
        let diff = w.reviewer.diff(&pull).await.unwrap();
        let mut seen: Vec<_> = diff
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.change, f.patch.as_deref()))
            .collect();
        seen.sort_by_key(|f| f.0);
        assert_eq!(
            seen,
            [
                (
                    "changed.txt",
                    FileChange::Modified,
                    Some("@@ -1,4 +1,4 @@\n one\n-two\n three\n four\n+five")
                ),
                (
                    "docs/a\u{e7}\u{e3}o \"nova\".txt",
                    FileChange::Added,
                    Some("@@ -0,0 +1,2 @@\n+one\n+two")
                ),
                (
                    "gone.txt",
                    FileChange::Removed,
                    Some("@@ -1,2 +0,0 @@\n-1\n-2")
                ),
                ("logo.png", FileChange::Added, None),
                ("new name.txt", FileChange::Renamed, Some("")),
            ]
        );
        let moved = diff.files.iter().find(|f| f.path == "new name.txt");
        assert_eq!(moved.unwrap().old_path, "old name.txt");

        let line = |path: &str, old_line, new_line| PullAction::CommentLine {
            body: "Why?".into(),
            path: path.into(),
            old_path: path.into(),
            old_line,
            new_line,
            base_sha: diff.base_sha.clone(),
            start_sha: diff.start_sha.clone(),
            head_sha: diff.head_sha.clone(),
        };
        let accented = "docs/a\u{e7}\u{e3}o \"nova\".txt";
        let places = [
            ("changed.txt", Some(2), None),
            ("changed.txt", None, Some(4)),
            // Did not change.
            ("changed.txt", Some(4), Some(3)),
            (accented, None, Some(2)),
        ];
        for (path, old, new) in places {
            act(&w.reviewer, &pull, line(path, old, new)).await;
        }
        let threads = w.author.threads(&pull).await.unwrap();
        let mut found: Vec<_> = threads
            .iter()
            .map(|t| t.place.clone().unwrap())
            .map(|p| (p.path, p.old_line, p.new_line))
            .collect();
        found.sort();
        let expected = [
            ("changed.txt", None, Some(3)),
            ("changed.txt", None, Some(4)),
            ("changed.txt", Some(2), None),
            (accented, None, Some(2)),
        ];
        assert_eq!(found, expected.map(|(p, o, n)| (p.to_owned(), o, n)));
        let mine = w.author.my_pulls(PullRole::Author).await.unwrap();
        assert_eq!((mine[0].open_threads, mine[0].waiting_reply), (4, true));

        for thread in &threads {
            let reply = PullAction::Reply {
                thread: thread.id.clone(),
                body: "Because".into(),
            };
            act(&w.author, &pull, reply).await;
        }
        let threads = w.author.threads(&pull).await.unwrap();
        assert_eq!(threads.len(), 4, "{threads:?}");
        for thread in &threads {
            let who: Vec<_> = thread.comments.iter().map(|c| &c.author.username).collect();
            assert_eq!(who, [&w.reviewer_name, &w.author_name]);
        }
        let mine = w.author.my_pulls(PullRole::Author).await.unwrap();
        assert!(!mine[0].waiting_reply);
        println!("{address}: resolves: {}", threads[0].resolvable);
        if threads[0].resolvable {
            for resolved in [true, false, true] {
                let thread = threads[0].id.clone();
                act(&w.author, &pull, PullAction::Resolve { thread, resolved }).await;
                let now = w.author.threads(&pull).await.unwrap();
                let one = now.iter().find(|t| t.id == threads[0].id).unwrap();
                assert_eq!(one.resolved, resolved);
            }
        }
        let body = "In general".to_owned();
        act(&w.reviewer, &pull, PullAction::Comment { body }).await;
        let threads = w.author.threads(&pull).await.unwrap();
        assert_eq!(threads.iter().filter(|t| t.place.is_none()).count(), 1);
        w.remove().await;
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn an_approval_is_only_for_the_commit_on_the_screen() {
    for address in servers() {
        let w = World::new(&address).await;
        let rules = json!({"branch_name": "main", "rule_name": "main", "required_approvals": 1});
        w.set(Method::POST, "branch_protections", rules).await;
        w.file("a.txt", b"one\n", "main", Some("feat/a")).await;
        let pull = w.pull("feat/a", "Add a").await;
        let inbox = eventually(|| w.reviewer.inbox(), |i| !i.items.is_empty()).await;
        assert_eq!(inbox.items[0].group, AttentionGroup::Review);

        let detail = read(&w.author, &pull).await;
        assert_eq!(detail.blockers, [MergeBlocker::Approvals]);
        assert_eq!((detail.approvals_required, detail.approvals_left), (1, 1));
        let first = detail.summary.head_sha;
        // The rules are the ones of the server, not only of the screen.
        refused(&w.author, &pull, merge(&first, false, false)).await;

        act(&w.reviewer, &pull, approve(&first)).await;
        let detail = read(&w.reviewer, &pull).await;
        assert!(detail.i_approved && detail.summary.mergeable, "{detail:?}");
        assert_eq!(detail.approved_by[0].username, w.reviewer_name);
        assert!(w.reviewer.inbox().await.unwrap().items.is_empty());
        let ready = |i: &ForgeInbox| i.items.iter().any(|i| i.group == AttentionGroup::Ready);
        eventually(|| w.author.inbox(), ready).await;

        act(&w.reviewer, &pull, PullAction::Unapprove).await;
        let detail = read(&w.reviewer, &pull).await;
        assert!(
            !detail.i_approved && detail.approvals_left == 1,
            "{detail:?}"
        );

        let body = "Needs a test".to_owned();
        act(&w.reviewer, &pull, PullAction::RequestChanges { body }).await;
        let mine = w.author.inbox().await.unwrap();
        assert_eq!(mine.items[0].group, AttentionGroup::Problem);
        let said = w.author.threads(&pull).await.unwrap();
        assert_eq!(said[0].comments[0].body, "Needs a test");

        act(&w.reviewer, &pull, approve(&first)).await;
        w.file("b.txt", b"x\n", "feat/a", None).await;
        let detail = eventually(|| w.reviewer.pull(&pull), |d| d.summary.outdated_review).await;
        let second = detail.summary.head_sha;
        assert_ne!(first, second);
        let inbox = w.reviewer.inbox().await.unwrap();
        assert_eq!(inbox.items[0].group, AttentionGroup::Review);
        let code = refused(&w.reviewer, &pull, approve(&first)).await;
        assert_eq!(code, ErrorCode::Conflict);
        act(&w.reviewer, &pull, approve(&second)).await;
        let code = refused(&w.author, &pull, merge(&first, false, false)).await;
        assert_eq!(code, ErrorCode::Conflict);
        act(&w.author, &pull, merge(&second, false, false)).await;
        w.remove().await;
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn a_merge_is_done_now_or_when_the_checks_pass() {
    for address in servers() {
        let w = World::new(&address).await;
        let names = async || {
            let found = w.author.branches(&w.project, "").await.unwrap();
            let mut names: Vec<_> = found.into_iter().map(|b| b.name).collect();
            names.sort();
            names
        };
        for (branch, squash) in [("feat/kept", false), ("feat/gone", true)] {
            w.file(&format!("{branch}.txt"), b"x\n", "main", Some(branch))
                .await;
            w.file(&format!("{branch}.md"), b"x\n", branch, None).await;
            let pull = w.pull(branch, "Now").await;
            let head = read(&w.author, &pull).await.summary.head_sha;
            act(&w.author, &pull, merge(&head, squash, false)).await;
            let detail = read(&w.author, &pull).await;
            assert_eq!(detail.summary.state, PullState::Merged);
            assert_eq!(detail.blockers, [MergeBlocker::NotOpen]);
        }
        let left = eventually(
            || async { Ok(names().await) },
            |n| !n.contains(&"feat/gone".to_owned()),
        )
        .await;
        assert_eq!(left, ["feat/kept", "main"]);
        let filter = PullFilter {
            state: PullState::Merged,
            ..PullFilter::default()
        };
        eventually(|| w.author.pulls(&filter), |p| p.items.len() == 2).await;

        let rules = json!({"branch_name": "main", "rule_name": "main", "enable_status_check": true, "status_check_contexts": ["ci/*"]});
        w.set(Method::POST, "branch_protections", rules).await;
        w.file("later.txt", b"x\n", "main", Some("feat/later"))
            .await;
        let pull = w.pull("feat/later", "Later").await;
        let detail = read(&w.author, &pull).await;
        assert_eq!(detail.blockers, [MergeBlocker::PipelineRunning]);
        assert!(!detail.auto_merge && detail.pipeline.is_none());
        let head = detail.summary.head_sha;
        let say = async |state: &str| {
            let body =
                json!({"context": "ci/test", "state": state, "target_url": "https://ci.example/1"});
            w.set(Method::POST, &format!("statuses/{head}"), body).await
        };
        say("failure").await;
        let detail = read(&w.author, &pull).await;
        assert_eq!(detail.blockers, [MergeBlocker::PipelineFailed]);
        let pipeline = w.author.pipeline(&detail.pipeline.unwrap()).await.unwrap();
        assert_eq!(pipeline.state, RunState::Failed);
        assert_eq!(pipeline.stages[0].jobs[0].url, "https://ci.example/1");
        say("pending").await;

        act(&w.author, &pull, merge(&head, true, true)).await;
        assert!(read(&w.author, &pull).await.auto_merge);
        act(&w.author, &pull, PullAction::CancelAutoMerge).await;
        let detail = read(&w.author, &pull).await;
        assert!(!detail.auto_merge && detail.summary.state == PullState::Open);
        act(&w.author, &pull, merge(&head, true, true)).await;
        say("success").await;
        eventually(
            || w.author.pull(&pull),
            |d| d.summary.state == PullState::Merged,
        )
        .await;
        w.remove().await;
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn the_jobs_of_a_commit_are_listed() {
    for address in servers() {
        let w = World::new(&address).await;
        // Older servers have it off in a new project.
        let project = format!("repos/{}", w.project);
        write(
            &w.owner,
            Method::PATCH,
            &project,
            json!({"has_actions": true}),
        )
        .await;
        // Nobody runs it, so it waits.
        let workflow =
            b"on: [push]\njobs:\n  test:\n    runs-on: nowhere\n    steps:\n      - run: 'true'\n";
        w.file(".gitea/workflows/ci.yml", workflow, "main", None)
            .await;
        let found = eventually(
            || w.author.branches(&w.project, "main"),
            |b| b[0].updated_at > 0,
        );
        assert_eq!(found.await[0].name, "main");
        let path = format!("api/v1/repos/{}/branches/main", w.project);
        let head = w.owner.get(&path, &[]).await.unwrap();
        let place = PipelineRef {
            project: w.project.clone(),
            id: head["commit"]["id"].as_str().unwrap().to_owned(),
        };
        let found = eventually(|| w.author.pipeline(&place), |p| !p.stages.is_empty()).await;
        println!("{address}: {:?}", found.stages);
        assert_eq!((found.stages.len(), found.state), (1, RunState::Pending));
        let job = &found.stages[0].jobs[0];
        assert!(job.name.starts_with("test") && job.url.starts_with("http"));
        let log = w.author.job_log(&w.project, &job.id).await.unwrap();
        assert_eq!(log.text, "");
        let list = w.author.pipelines(&w.project).await.unwrap();
        println!("{address}: {} in the list", list.len());
        assert!(list.iter().all(|p| p.sha == place.id && p.branch == "main"));
        w.remove().await;
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn an_issue_goes_from_open_to_closed_and_back() {
    for address in servers() {
        let w = World::new(&address).await;
        for name in ["bug", "slow"] {
            w.set(
                Method::POST,
                "labels",
                json!({"name": name, "color": "#ff0000"}),
            )
            .await;
        }
        let issue = NewIssue {
            project: w.project.clone(),
            title: "Slow page".into(),
            body: format!("@{} look", w.reviewer_name),
            labels: vec!["bug".into()],
            assignees: Vec::new(),
        };
        let issue = w.author.create_issue(&issue).await.unwrap();
        let mentions = eventually(|| w.reviewer.mentions(), |m| !m.is_empty()).await;
        assert_eq!(mentions[0].target, MentionTarget::Issue);
        assert_eq!(mentions[0].number, Some(issue.number));
        assert_eq!(mentions[0].author.username, w.author_name);

        let (add, remove) = (vec!["slow".to_owned()], vec!["bug".to_owned()]);
        let person = vec![w.reviewer_name.clone()];
        for action in [
            IssueAction::Labels { add, remove },
            IssueAction::Assignees {
                add: person.clone(),
                remove: Vec::new(),
            },
            IssueAction::Comment {
                body: "On it".into(),
            },
        ] {
            w.author.act_on_issue(&issue, &action).await.unwrap();
        }
        let found = w.author.issue(&issue).await.unwrap().summary;
        let labels: Vec<_> = found.labels.iter().map(|l| l.name.as_str()).collect();
        assert_eq!((labels, found.comments), (vec!["slow"], 1));
        assert_eq!(found.assignees[0].id, w.reviewer_name);
        let said = w.author.issue_threads(&issue).await.unwrap();
        assert_eq!(said[0].comments[0].body, "On it");
        let filter = IssueFilter::default();
        let assigned = eventually(|| w.reviewer.issues(&filter), |p| !p.items.is_empty()).await;
        assert_eq!(assigned.items[0].reference, issue);
        let everyone = IssueAction::Assignees {
            add: Vec::new(),
            remove: person,
        };
        w.author.act_on_issue(&issue, &everyone).await.unwrap();

        for closed in [true, false] {
            let action = IssueAction::SetOpen { open: !closed };
            w.author.act_on_issue(&issue, &action).await.unwrap();
            let found = w.author.issue(&issue).await.unwrap().summary;
            assert!(found.closed == closed && found.assignees.is_empty());
            let filter = IssueFilter {
                role: IssueRole::Any,
                project: Some(w.project.clone()),
                closed,
                ..IssueFilter::default()
            };
            eventually(|| w.author.issues(&filter), |p| p.items.len() == 1).await;
        }
        w.remove().await;
    }
}
