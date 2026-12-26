//! Projects and issues of Gitea.
use super::{
    Gitea, MY_PAGES, action_state, branch_path, id, key_of, label, labels, repo, unexpected, user,
    without_draft,
};
use crate::service::{ForgeWork, stage_state};
use crate::value::{count, flag, list, some_text, text, time};
use async_trait::async_trait;
use futures::{StreamExt, TryStreamExt, stream};
use http::Method;
use portopus_core::forge::*;
use portopus_core::{Error, ErrorCode, Result};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Of 50 projects, branches or labels: when there are more, not all are looked through.
const LOOKED: usize = 10;

/// Where the text of a new pull may be, in the order the site looks for it.
const TEMPLATES: [&str; 9] = [
    "PULL_REQUEST_TEMPLATE.md",
    "pull_request_template.md",
    ".forgejo/PULL_REQUEST_TEMPLATE.md",
    ".forgejo/pull_request_template.md",
    ".gitea/PULL_REQUEST_TEMPLATE.md",
    ".gitea/pull_request_template.md",
    ".github/PULL_REQUEST_TEMPLATE.md",
    ".github/pull_request_template.md",
    "docs/pull_request_template.md",
];

impl Gitea {
    async fn template(&self, repo: &str) -> Result<String> {
        let mut found = stream::iter(TEMPLATES.map(|name| format!("api/v1/{repo}/raw/{name}")))
            .map(|path| async move {
                match self.http.get_answer(&path, &[]).await {
                    Ok(answer) => Ok(Some(String::from_utf8_lossy(&answer.body).into_owned())),
                    // An empty repository has nothing to look in.
                    Err(e) if e.code == ErrorCode::NotFound => Ok(None),
                    Err(e) => Err(e),
                }
            })
            .buffered(super::PARALLEL);
        while let Some(one) = found.try_next().await? {
            if let Some(text) = one {
                return Ok(text);
            }
        }
        Ok(String::new())
    }

    /// Also the ones of the organization, which work in all of its projects.
    async fn labels_of(&self, project: &str) -> Result<Vec<Value>> {
        let own = format!("{}/labels", repo(project)?);
        let owner = project.split('/').next().unwrap_or_default();
        let shared = format!("orgs/{}/labels", portopus_client::segment(owner));
        let (own, shared) = futures::try_join!(self.pages(&own, &[], LOOKED), async {
            match self.pages(&shared, &[], LOOKED).await {
                // Of a person, or out of the reach of the token.
                Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::PermissionDenied) => {
                    Ok((Vec::new(), false))
                }
                r => r,
            }
        })?;
        let mut out = own.0;
        out.extend(shared.0);
        out.retain(|l| !flag(l, "is_archived"));
        Ok(out)
    }

    /// Labels are only taken by number.
    async fn label_ids(&self, project: &str, names: &[String]) -> Result<Vec<Value>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let known = self.labels_of(project).await?;
        names
            .iter()
            .map(|name| {
                known
                    .iter()
                    .find(|l| l["name"] == name.as_str())
                    .map(|l| l["id"].clone())
                    .ok_or_else(|| Error::new(ErrorCode::Conflict, "a label no longer exists"))
            })
            .collect()
    }
}

fn issue_path(issue: &IssueRef) -> Result<String> {
    Ok(format!("{}/issues/{}", repo(&issue.project)?, issue.number))
}

fn project(v: &Value, starred: bool) -> ForgeProject {
    ForgeProject {
        path: text(v, "full_name"),
        name: text(v, "name"),
        url: text(v, "html_url"),
        default_branch: if flag(v, "empty") {
            String::new()
        } else {
            text(v, "default_branch")
        },
        starred,
        updated_at: time(v, "updated_at").unwrap_or_default(),
    }
}

fn person(v: &Value) -> ForgePerson {
    ForgePerson {
        id: text(v, "login"),
        user: user(v),
    }
}

fn issue_summary(v: &Value) -> IssueSummary {
    let (project, number) = key_of(v);
    IssueSummary {
        reference: IssueRef { project, number },
        title: text(v, "title"),
        url: text(v, "html_url"),
        closed: v["state"] == "closed",
        author: user(&v["user"]),
        assignees: list(v, "assignees").map(person).collect(),
        labels: labels(v),
        comments: count(v, "comments"),
        created_at: time(v, "created_at").unwrap_or_default(),
        updated_at: time(v, "updated_at").unwrap_or_default(),
    }
}

/// One per commit, as in the pulls: each workflow has a run of its own.
fn pipelines(runs: &[Value], project: &str, page: impl Fn(&str) -> String) -> Vec<PipelineSummary> {
    let mut out: Vec<(PipelineSummary, Vec<PipelineJob>)> = Vec::new();
    for v in runs {
        let run = PipelineJob {
            state: action_state(v),
            ..PipelineJob::default()
        };
        let sha = text(v, "head_sha");
        if let Some((_, known)) = out.iter_mut().find(|(p, _)| p.sha == sha) {
            known.push(run);
            continue;
        }
        let pipeline = PipelineSummary {
            reference: PipelineRef {
                project: project.to_owned(),
                id: sha.clone(),
            },
            title: text(v, "display_title"),
            branch: text(v, "head_branch"),
            url: page(&format!("{project}/commit/{sha}")),
            created_at: ["created_at", "started_at", "run_started_at"]
                .iter()
                .find_map(|key| super::started(v, key))
                .unwrap_or_default(),
            sha,
            ..PipelineSummary::default()
        };
        out.push((pipeline, vec![run]));
    }
    out.into_iter()
        .map(|(pipeline, runs)| PipelineSummary {
            state: stage_state(&runs),
            ..pipeline
        })
        .collect()
}

#[async_trait]
impl ForgeWork for Gitea {
    async fn projects(&self, text: &str) -> Result<Vec<ForgeProject>> {
        let me = self.me().await?;
        let wanted = text.trim().to_lowercase();
        let mut query = vec![
            ("uid", me.id.as_str()),
            ("sort", "updated"),
            ("order", "desc"),
            ("archived", "false"),
        ];
        if !wanted.is_empty() {
            query.push(("q", &wanted));
        }
        let (starred, member) = futures::try_join!(
            self.pages("user/starred", &[], MY_PAGES),
            self.pages("repos/search", &query, MY_PAGES),
        )?;
        let mut out: Vec<ForgeProject> = Vec::new();
        for (v, is_starred) in starred
            .0
            .iter()
            .map(|v| (v, true))
            .chain(member.0.iter().map(|v| (v, false)))
        {
            let found = project(v, is_starred);
            if !flag(v, "archived")
                && (!is_starred || found.path.to_lowercase().contains(&wanted))
                && !out.iter().any(|p| p.path == found.path)
            {
                out.push(found);
            }
        }
        out.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
        Ok(out)
    }

    async fn project(&self, path: &str) -> Result<ProjectDetail> {
        let place = repo(path)?;
        let (v, template, labels) = futures::try_join!(
            self.get(&place, &[]),
            self.template(&place),
            self.labels_of(path),
        )?;
        Ok(ProjectDetail {
            project: project(&v, false),
            template,
            labels: labels.iter().map(label).collect(),
            remove_branch: flag(&v, "default_delete_branch_after_merge"),
        })
    }

    async fn branches(&self, project: &str, text: &str) -> Result<Vec<ForgeBranch>> {
        let place = repo(project)?;
        let (path, open) = (format!("{place}/branches"), format!("{place}/pulls"));
        let me = self.me().await?;
        let ((found, _), (pulls, _)) = futures::try_join!(
            self.pages(&path, &[], LOOKED),
            self.pages(&open, &[("state", "open")], MY_PAGES),
        )?;
        let used: HashSet<&str> = pulls
            .iter()
            .filter(|p| p["head"]["repo_id"] == p["base"]["repo_id"])
            .filter_map(|p| p["head"]["ref"].as_str())
            .collect();
        // Older servers do not filter them.
        let wanted = text.trim().to_lowercase();
        let mut out: Vec<ForgeBranch> = found
            .iter()
            .map(|v| {
                let (name, commit) = (crate::value::text(v, "name"), &v["commit"]);
                let author = &commit["author"];
                ForgeBranch {
                    url: self.address(&format!("{project}/src/branch/{}", branch_path(&name))),
                    updated_at: time(commit, "timestamp").unwrap_or_default(),
                    author: crate::value::text(author, "name"),
                    mine: author["username"] == me.username.as_str()
                        || some_text(author, "email")
                            .is_some_and(|e| e.eq_ignore_ascii_case(&me.email)),
                    has_pull: used.contains(name.as_str()),
                    name,
                }
            })
            .filter(|b| b.name.to_lowercase().contains(&wanted))
            .collect();
        out.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
        Ok(out)
    }

    async fn people(&self, project: &str, text: &str) -> Result<Vec<ForgePerson>> {
        let found = self
            .get(&format!("{}/assignees", repo(project)?), &[])
            .await?;
        let wanted = text.trim().to_lowercase();
        let fits = |p: &ForgePerson| {
            p.id.to_lowercase().contains(&wanted) || p.user.name.to_lowercase().contains(&wanted)
        };
        Ok(found
            .as_array()
            .into_iter()
            .flatten()
            .map(person)
            .filter(fits)
            .collect())
    }

    async fn pipelines(&self, project: &str) -> Result<Vec<PipelineSummary>> {
        let place = repo(project)?;
        // The second has one item for each job, but is in older servers and in Forgejo, whose runs do
        // not tell the commit in the same way.
        for list in ["runs", "tasks"] {
            match self.page(&format!("{place}/actions/{list}"), &[], 1).await {
                Ok((runs, _)) if runs.iter().all(|v| some_text(v, "head_sha").is_some()) => {
                    return Ok(pipelines(&runs, project, |path| self.address(path)));
                }
                Ok(_) => {}
                // Too old, or without Actions.
                Err(e) if e.code == ErrorCode::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Vec::new())
    }

    async fn create_pull(&self, pull: &NewPull) -> Result<CreatedPull> {
        let path = format!("{}/pulls", repo(&pull.project)?);
        let title = pull.title.trim();
        let body = json!({
            "title": if pull.draft && without_draft(title).is_none() {
                format!("WIP: {title}")
            } else {
                title.to_owned()
            },
            "head": pull.source_branch,
            "base": pull.target_branch,
            "body": pull.body,
        });
        let made = self.change(Method::POST, &path, &body).await?;
        let number = made["number"].as_u64().ok_or_else(unexpected)?;
        let mut reviewers_missing = false;
        if !pull.reviewers.is_empty() {
            let path = format!("{path}/{number}/requested_reviewers");
            let body = json!({ "reviewers": pull.reviewers });
            // Not a failure of the pull, which exists: trying again would be refused.
            reviewers_missing = self.change(Method::POST, &path, &body).await.is_err();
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
        let state = if filter.closed { "closed" } else { "open" };
        let typed = filter.text.trim();
        let mut query = vec![("type", "issues"), ("state", state)];
        if !typed.is_empty() {
            query.push(("q", typed));
        }
        let project = filter.project.as_deref().map(str::trim);
        let me = self.me().await?;
        let path = match project.filter(|p| !p.is_empty()) {
            Some(project) => {
                match filter.role {
                    IssueRole::Assignee => query.push(("assigned_by", &me.username)),
                    IssueRole::Author => query.push(("created_by", &me.username)),
                    IssueRole::Any => {}
                }
                format!("{}/issues", repo(project)?)
            }
            None => {
                query.push(match filter.role {
                    IssueRole::Assignee => ("assigned", "true"),
                    IssueRole::Author => ("created", "true"),
                    // It would be everything that is public.
                    IssueRole::Any => return Err(Error::invalid("choose a project")),
                });
                "repos/issues/search".to_owned()
            }
        };
        let (found, next) = self
            .filtered(&path, &query, filter.cursor.as_deref(), |_| true)
            .await?;
        Ok(IssuePage {
            items: found.iter().map(issue_summary).collect(),
            next,
        })
    }

    async fn issue(&self, issue: &IssueRef) -> Result<IssueDetail> {
        let v = self.get(&issue_path(issue)?, &[]).await?;
        // A pull is also an issue there.
        if v["pull_request"].is_object() {
            return Err(Error::not_found(&issue.project));
        }
        Ok(IssueDetail {
            summary: issue_summary(&v),
            body: text(&v, "body"),
        })
    }

    async fn issue_threads(&self, issue: &IssueRef) -> Result<Vec<PullThread>> {
        let path = format!("{}/comments", issue_path(issue)?);
        let found = self.get(&path, &[]).await?;
        Ok(found
            .as_array()
            .into_iter()
            .flatten()
            .map(super::single)
            .collect())
    }

    async fn act_on_issue(&self, issue: &IssueRef, action: &IssueAction) -> Result<()> {
        let place = issue_path(issue)?;
        match action {
            IssueAction::Comment { body } => {
                let path = format!("{place}/comments");
                self.change(Method::POST, &path, &json!({ "body": body }))
                    .await?;
            }
            IssueAction::Reply { .. } => {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "Gitea has no answers in place in an issue",
                ));
            }
            IssueAction::SetOpen { open } => {
                let state = if *open { "open" } else { "closed" };
                let body = json!({ "state": state });
                self.change(Method::PATCH, &place, &body).await?;
            }
            IssueAction::Labels { add, remove } => {
                let path = format!("{place}/labels");
                let added = self.label_ids(&issue.project, add).await?;
                if !remove.is_empty() {
                    // The ones in the issue: one that was archived can still be removed.
                    let now = self.get(&place, &[]).await?;
                    for label in list(&now, "labels") {
                        if remove.iter().any(|name| label["name"] == name.as_str()) {
                            let path = format!("api/v1/{path}/{}", id(&label["id"]));
                            match self.http.delete(&path).await {
                                // Someone removed it in between.
                                Err(e) if e.code == ErrorCode::NotFound => {}
                                r => r?,
                            }
                        }
                    }
                }
                if !added.is_empty() {
                    self.change(Method::POST, &path, &json!({ "labels": added }))
                        .await?;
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
                self.change(Method::PATCH, &place, &body).await?;
            }
        }
        Ok(())
    }

    async fn create_issue(&self, issue: &NewIssue) -> Result<IssueRef> {
        let labels = self.label_ids(&issue.project, &issue.labels).await?;
        let path = format!("{}/issues", repo(&issue.project)?);
        let body = json!({
            "title": issue.title,
            "body": issue.body,
            "labels": labels,
            "assignees": issue.assignees,
        });
        let made = self.change(Method::POST, &path, &body).await?;
        Ok(IssueRef {
            project: issue.project.clone(),
            number: made["number"].as_u64().ok_or_else(unexpected)?,
        })
    }
}

#[cfg(test)]
#[path = "work_tests.rs"]
mod tests;
