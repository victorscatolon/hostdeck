//! Projects and issues of GitHub: reads through GraphQL and changes through REST, which takes names
//! where GraphQL asks for internal ids.
use super::{COMMENT, Github, PAGE, check_state, names, next_page, plain, single, user};
use crate::service::{ForgeWork, stage_state};
use crate::value::{count, flag, list, some_text, text, time};
use async_trait::async_trait;
use hostdeck_client::segment;
use hostdeck_core::forge::*;
use hostdeck_core::{Error, ErrorCode, Result};
use serde_json::{Value, json};

/// Of 100 projects or branches: when there are more, not all are looked through.
const LOOKED: usize = 5;

const PROJECT: &str = "nameWithOwner name url pushedAt viewerHasStarred defaultBranchRef { name }";

const STARRED: &str = "query($after: String) { viewer { items: starredRepositories(first: 100, \
    after: $after, orderBy: { field: STARRED_AT, direction: DESC }) { \
    pageInfo { hasNextPage endCursor } nodes { isArchived PROJECT } } } }";

const MEMBER: &str = "query($after: String) { viewer { items: repositories(first: 100, after: $after, \
    affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], \
    ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], \
    orderBy: { field: PUSHED_AT, direction: DESC }) { \
    pageInfo { hasNextPage endCursor } nodes { isArchived PROJECT } } } }";

const DETAIL: &str = "query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { \
    PROJECT deleteBranchOnMerge pullRequestTemplates { filename body } \
    labels(first: 100, orderBy: { field: NAME, direction: ASC }) { nodes { name color } } } }";

const BRANCHES: &str = "query($owner: String!, $name: String!, $text: String, $after: String) { \
    repository(owner: $owner, name: $name) { items: refs(refPrefix: \"refs/heads/\", first: 100, \
    query: $text, after: $after) { pageInfo { hasNextPage endCursor } nodes { name \
    associatedPullRequests(states: OPEN, first: 1) { totalCount } \
    target { ... on Commit { committedDate author { name user { login } } } } } } } }";

const PEOPLE: &str = "query($owner: String!, $name: String!, $text: String) { \
    repository(owner: $owner, name: $name) { \
    assignableUsers(first: 30, query: $text) { nodes { login name } } } }";

const ISSUE: &str = "number title url state createdAt updatedAt repository { nameWithOwner } \
    author { login ... on User { name } } assignees(first: 20) { nodes { login name } } \
    labels(first: 20) { nodes { name color } } comments { totalCount }";

impl Github {
    /// Every page of `items`, inside `holder`.
    async fn look(&self, query: &str, holder: &str, mut variables: Value) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        for _ in 0..LOOKED {
            let mut data = self.ask(query, variables.clone()).await?.value;
            if data[holder].is_null() {
                return Err(Error::not_found(holder));
            }
            let found = &mut data[holder]["items"];
            let next = next_page(found);
            if let Value::Array(nodes) = found["nodes"].take() {
                out.extend(nodes.into_iter().filter(|n| !n.is_null()));
            }
            if next.is_none() {
                break;
            }
            variables["after"] = next.into();
        }
        Ok(out)
    }

    async fn repository(&self, project: &str, query: &str, text: &str) -> Result<Value> {
        let (owner, name) = names(project)?;
        let variables = json!({ "owner": owner, "name": name, "text": words(text) });
        let mut data = self.ask(query, variables).await?.value;
        match data["repository"].take() {
            Value::Null => Err(Error::not_found(project)),
            repository => Ok(repository),
        }
    }

    fn issue_path(&self, issue: &IssueRef) -> Result<String> {
        Ok(format!(
            "{}/issues/{}",
            self.repo(&issue.project)?,
            issue.number
        ))
    }
}

fn words(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|t| !t.is_empty())
}

fn project(v: &Value) -> ForgeProject {
    ForgeProject {
        path: text(v, "nameWithOwner"),
        name: text(v, "name"),
        url: text(v, "url"),
        default_branch: text(&v["defaultBranchRef"], "name"),
        starred: flag(v, "viewerHasStarred"),
        updated_at: time(v, "pushedAt").unwrap_or_default(),
    }
}

fn labels(v: &Value) -> Vec<ForgeLabel> {
    list(&v["labels"], "nodes")
        .map(|l| ForgeLabel {
            name: text(l, "name"),
            color: some_text(l, "color").map(|c| format!("#{c}")),
        })
        .collect()
}

fn person(v: &Value) -> ForgePerson {
    ForgePerson {
        id: text(v, "login"),
        user: user(v),
    }
}

fn issue_summary(v: &Value) -> IssueSummary {
    IssueSummary {
        reference: IssueRef {
            project: text(&v["repository"], "nameWithOwner"),
            number: v["number"].as_u64().unwrap_or_default(),
        },
        title: text(v, "title"),
        url: text(v, "url"),
        closed: v["state"] == "CLOSED",
        author: user(&v["author"]),
        assignees: list(&v["assignees"], "nodes").map(person).collect(),
        labels: labels(v),
        comments: count(&v["comments"], "totalCount"),
        created_at: time(v, "createdAt").unwrap_or_default(),
        updated_at: time(v, "updatedAt").unwrap_or_default(),
    }
}

/// There may be one for each kind of change: the one of the whole repository comes first.
fn template(v: &Value) -> String {
    let main = list(v, "pullRequestTemplates").find(|t| {
        t["filename"].as_str().is_some_and(|name| {
            let file = name.rsplit('/').next().unwrap_or(name);
            file.to_ascii_lowercase()
                .starts_with("pull_request_template")
        })
    });
    text(main.unwrap_or(&v["pullRequestTemplates"][0]), "body")
}

#[async_trait]
impl ForgeWork for Github {
    async fn projects(&self, text: &str) -> Result<Vec<ForgeProject>> {
        let (starred, member) = (
            STARRED.replace("PROJECT", PROJECT),
            MEMBER.replace("PROJECT", PROJECT),
        );
        let (starred, member) = futures::try_join!(
            self.look(&starred, "viewer", json!({})),
            self.look(&member, "viewer", json!({})),
        )?;
        // The search of GitHub cannot be limited to these.
        let wanted = text.trim().to_lowercase();
        let mut out: Vec<ForgeProject> = Vec::new();
        for v in starred.iter().chain(&member) {
            let found = project(v);
            if !flag(v, "isArchived")
                && found.path.to_lowercase().contains(&wanted)
                && !out.iter().any(|p| p.path == found.path)
            {
                out.push(found);
            }
        }
        out.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
        Ok(out)
    }

    async fn project(&self, path: &str) -> Result<ProjectDetail> {
        let query = DETAIL.replace("PROJECT", PROJECT);
        let v = self.repository(path, &query, "").await?;
        Ok(ProjectDetail {
            project: project(&v),
            template: template(&v),
            labels: labels(&v),
            remove_branch: flag(&v, "deleteBranchOnMerge"),
        })
    }

    async fn branches(&self, project: &str, text: &str) -> Result<Vec<ForgeBranch>> {
        let (owner, name) = names(project)?;
        let variables = json!({ "owner": owner, "name": name, "text": words(text) });
        let (found, me) =
            futures::try_join!(self.look(BRANCHES, "repository", variables), self.me())?;
        let mut out: Vec<ForgeBranch> = found
            .iter()
            .map(|v| {
                let (name, author) = (crate::value::text(v, "name"), &v["target"]["author"]);
                let address: Vec<_> = name.split('/').map(segment).collect();
                ForgeBranch {
                    url: self.page(&format!("{project}/tree/{}", address.join("/"))),
                    updated_at: time(&v["target"], "committedDate").unwrap_or_default(),
                    author: crate::value::text(author, "name"),
                    mine: author["user"]["login"] == me,
                    has_pull: count(&v["associatedPullRequests"], "totalCount") > 0,
                    name,
                }
            })
            .collect();
        // They come by name.
        out.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
        Ok(out)
    }

    async fn people(&self, project: &str, text: &str) -> Result<Vec<ForgePerson>> {
        let v = self.repository(project, PEOPLE, text).await?;
        Ok(list(&v["assignableUsers"], "nodes").map(person).collect())
    }

    async fn pipelines(&self, project: &str) -> Result<Vec<PipelineSummary>> {
        let path = format!("{}/actions/runs", self.repo(project)?);
        let answer = self.http.get(&path, &[("per_page", "100")]).await?;
        // One per commit, as in the pulls: each workflow has a run of its own.
        let mut out: Vec<(PipelineSummary, Vec<PipelineJob>)> = Vec::new();
        for v in list(&answer, "workflow_runs") {
            let run = PipelineJob {
                state: check_state(v),
                ..PipelineJob::default()
            };
            let sha = text(v, "head_sha");
            if let Some((_, runs)) = out.iter_mut().find(|(p, _)| p.sha == sha) {
                runs.push(run);
                continue;
            }
            let pipeline = PipelineSummary {
                reference: PipelineRef {
                    project: project.to_owned(),
                    id: sha.clone(),
                },
                title: text(v, "display_title"),
                branch: text(v, "head_branch"),
                url: self.page(&format!("{project}/commit/{sha}/checks")),
                created_at: time(v, "created_at").unwrap_or_default(),
                sha,
                ..PipelineSummary::default()
            };
            out.push((pipeline, vec![run]));
        }
        Ok(out
            .into_iter()
            .map(|(pipeline, runs)| PipelineSummary {
                state: stage_state(&runs),
                ..pipeline
            })
            .collect())
    }

    async fn create_pull(&self, pull: &NewPull) -> Result<CreatedPull> {
        let path = format!("{}/pulls", self.repo(&pull.project)?);
        let body = json!({
            "title": pull.title,
            "head": pull.source_branch,
            "base": pull.target_branch,
            "body": pull.body,
            "draft": pull.draft,
        });
        let made = self.http.post(&path, &body).await?;
        let number = made["number"].as_u64().ok_or_else(unexpected)?;
        let mut reviewers_missing = false;
        if !pull.reviewers.is_empty() {
            let path = format!("{path}/{number}/requested_reviewers");
            let body = json!({ "reviewers": pull.reviewers });
            // Not a failure of the pull, which exists: trying again would be refused.
            reviewers_missing = self.http.post(&path, &body).await.is_err();
        }
        Ok(CreatedPull {
            reference: PullRef {
                project: pull.project.clone(),
                number,
            },
            reviewers_missing,
        })
    }

    async fn issues(&self, filter: &IssueFilter) -> Result<IssuePage> {
        let state = if filter.closed {
            "is:closed"
        } else {
            "is:open"
        };
        let mut wanted = vec!["is:issue".to_owned(), state.to_owned()];
        match filter.project.as_deref().and_then(words) {
            Some(project) => {
                let (owner, name) = names(project)?;
                wanted.push(format!("repo:\"{}/{}\"", plain(owner), plain(name)));
            }
            // It would be everything that is public.
            None if filter.role == IssueRole::Any => {
                return Err(Error::invalid("choose a project"));
            }
            None => wanted.push("archived:false".into()),
        }
        match filter.role {
            IssueRole::Assignee => wanted.push("assignee:@me".into()),
            IssueRole::Author => wanted.push("author:@me".into()),
            IssueRole::Any => {}
        }
        let typed = plain(filter.text.trim());
        if !typed.is_empty() {
            wanted.push(format!("in:title \"{typed}\""));
        }
        wanted.push("sort:updated-desc".into());
        let query = format!(
            "query($words: String!, $after: String) {{ \
             search(type: ISSUE, query: $words, first: {PAGE}, after: $after) {{ \
             pageInfo {{ hasNextPage endCursor }} nodes {{ ... on Issue {{ {ISSUE} }} }} }} }}"
        );
        let variables = json!({ "words": wanted.join(" "), "after": filter.cursor });
        let data = self.ask(&query, variables).await?.value;
        let found = &data["search"];
        Ok(IssuePage {
            items: list(found, "nodes")
                .filter(|v| v["number"].is_u64())
                .map(issue_summary)
                .collect(),
            next: next_page(found),
        })
    }

    async fn issue(&self, issue: &IssueRef) -> Result<IssueDetail> {
        let (owner, name) = names(&issue.project)?;
        let query = format!(
            "query($owner: String!, $name: String!, $number: Int!) {{ \
             repository(owner: $owner, name: $name) {{ issue(number: $number) {{ {ISSUE} body }} }} }}"
        );
        let variables = json!({ "owner": owner, "name": name, "number": issue.number });
        let data = self.ask(&query, variables).await?.value;
        let v = &data["repository"]["issue"];
        if v.is_null() {
            return Err(Error::not_found(&issue.project));
        }
        Ok(IssueDetail {
            summary: issue_summary(v),
            body: text(v, "body"),
        })
    }

    async fn issue_threads(&self, issue: &IssueRef) -> Result<Vec<PullThread>> {
        let found = self
            .all_of(&issue.project, "issue", issue.number, "comments", COMMENT)
            .await?;
        Ok(found.iter().map(single).collect())
    }

    async fn act_on_issue(&self, issue: &IssueRef, action: &IssueAction) -> Result<()> {
        let place = self.issue_path(issue)?;
        match action {
            IssueAction::Comment { body } => {
                let path = format!("{place}/comments");
                self.http.post(&path, &json!({ "body": body })).await?;
            }
            IssueAction::Reply { .. } => {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "GitHub has no answers in place in an issue",
                ));
            }
            IssueAction::SetOpen { open } => {
                let state = if *open { "open" } else { "closed" };
                self.http.patch(&place, &json!({ "state": state })).await?;
            }
            IssueAction::Labels { add, remove } => {
                if !add.is_empty() {
                    let path = format!("{place}/labels");
                    self.http.post(&path, &json!({ "labels": add })).await?;
                }
                for label in remove {
                    let path = format!("{place}/labels/{}", segment(label));
                    match self.http.delete(&path).await {
                        // Someone removed it before.
                        Err(e) if e.code == ErrorCode::NotFound => {}
                        r => r?,
                    }
                }
            }
            IssueAction::Assignees { add, remove } => {
                let now = self.issue(issue).await?.summary.assignees;
                let mut logins: Vec<&String> = now
                    .iter()
                    .map(|p| &p.id)
                    .filter(|id| !remove.contains(id))
                    .collect();
                logins.extend(add.iter().filter(|id| !now.iter().any(|p| p.id == **id)));
                let body = json!({ "assignees": logins });
                self.http.patch(&place, &body).await?;
            }
        }
        Ok(())
    }

    async fn create_issue(&self, issue: &NewIssue) -> Result<IssueRef> {
        let path = format!("{}/issues", self.repo(&issue.project)?);
        let body = json!({
            "title": issue.title,
            "body": issue.body,
            "labels": issue.labels,
            "assignees": issue.assignees,
        });
        let made = self.http.post(&path, &body).await?;
        Ok(IssueRef {
            project: issue.project.clone(),
            number: made["number"].as_u64().ok_or_else(unexpected)?,
        })
    }
}

fn unexpected() -> Error {
    Error::new(ErrorCode::Unsupported, "unexpected answer from the server")
}

#[cfg(test)]
#[path = "work_tests.rs"]
mod tests;
