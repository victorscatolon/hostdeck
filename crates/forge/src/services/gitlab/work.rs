//! Projects and issues of GitLab, all in REST.
use super::{Gitlab, PAGE, run_state, unexpected};
use crate::service::ForgeWork;
use crate::value::{count, flag, id, list, some_text, text, time};
use async_trait::async_trait;
use hostdeck_client::segment;
use hostdeck_core::forge::*;
use hostdeck_core::{Error, ErrorCode, Result};
use serde_json::{Value, json};
use std::collections::HashSet;

impl Gitlab {
    async fn rest_list(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<Value>> {
        match self.rest(path, query).await? {
            Value::Array(items) => Ok(items),
            _ => Err(unexpected()),
        }
    }

    fn person(&self, v: &Value) -> ForgePerson {
        ForgePerson {
            id: id(&v["id"]),
            user: self.user(v),
        }
    }

    fn issue_summary(&self, v: &Value) -> IssueSummary {
        let url = text(v, "web_url");
        IssueSummary {
            reference: IssueRef {
                project: self
                    .project_of(&url)
                    .unwrap_or_else(|| id(&v["project_id"])),
                number: v["iid"].as_u64().unwrap_or_default(),
            },
            title: text(v, "title"),
            url,
            closed: v["state"] == "closed",
            author: self.user(&v["author"]),
            assignees: list(v, "assignees").map(|a| self.person(a)).collect(),
            labels: list(v, "labels").map(label).collect(),
            comments: count(v, "user_notes_count"),
            created_at: time(v, "created_at").unwrap_or_default(),
            updated_at: time(v, "updated_at").unwrap_or_default(),
        }
    }

    async fn apply_to_issue(&self, issue: &IssueRef, action: &IssueAction) -> Result<()> {
        let place = place(issue);
        let post = async |path: &str, body: &str| {
            let path = format!("api/v4/{place}/{path}");
            let body = json!({ "body": body });
            self.http.post(&path, &body).await.map(drop)
        };
        let change = match action {
            IssueAction::Comment { body } => return post("notes", body).await,
            IssueAction::Reply { thread, body } => {
                return post(&format!("discussions/{}/notes", segment(thread)), body).await;
            }
            IssueAction::SetOpen { open } => {
                json!({ "state_event": if *open { "reopen" } else { "close" } })
            }
            IssueAction::Labels { add, remove } => {
                json!({ "add_labels": add.join(","), "remove_labels": remove.join(",") })
            }
            IssueAction::Assignees { add, remove } => {
                let now = self.rest(&place, &[]).await?;
                // The new ones first: a plan that takes only one person keeps the first.
                let mut ids = numbers(add)?;
                for person in list(&now, "assignees") {
                    if let Some(number) = person["id"].as_u64()
                        && !remove.contains(&number.to_string())
                        && !ids.contains(&number)
                    {
                        ids.push(number);
                    }
                }
                if ids.is_empty() {
                    // What it takes as nobody.
                    ids.push(0);
                }
                json!({ "assignee_ids": ids })
            }
        };
        let path = format!("api/v4/{place}");
        self.http.put(&path, &change).await.map(drop)
    }
}

fn root(project: &str) -> String {
    format!("projects/{}", segment(project))
}

fn place(issue: &IssueRef) -> String {
    format!("{}/issues/{}", root(&issue.project), issue.number)
}

/// Only its name where the details were not asked for.
fn label(v: &Value) -> ForgeLabel {
    ForgeLabel {
        name: v.as_str().map_or_else(|| text(v, "name"), Into::into),
        color: some_text(v, "color"),
    }
}

fn project(v: &Value) -> ForgeProject {
    ForgeProject {
        path: text(v, "path_with_namespace"),
        name: text(v, "name"),
        url: text(v, "web_url"),
        default_branch: text(v, "default_branch"),
        starred: false,
        updated_at: time(v, "last_activity_at").unwrap_or_default(),
    }
}

fn numbers(ids: &[String]) -> Result<Vec<u64>> {
    ids.iter()
        .map(|id| id.parse().map_err(|_| Error::invalid("invalid person")))
        .collect()
}

#[async_trait]
impl ForgeWork for Gitlab {
    async fn projects(&self, text: &str) -> Result<Vec<ForgeProject>> {
        let words = text.trim();
        let query = |which| {
            let mut query = vec![
                (which, "true"),
                ("archived", "false"),
                ("simple", "true"),
                ("order_by", "last_activity_at"),
                ("per_page", "50"),
            ];
            if !words.is_empty() {
                query.extend([("search", words), ("search_namespaces", "true")]);
            }
            query
        };
        let (starred, member) = (query("starred"), query("membership"));
        let (starred, member) = futures::try_join!(
            self.rest_list("projects", &starred),
            self.rest_list("projects", &member),
        )?;
        let mut out: Vec<ForgeProject> = starred.iter().map(project).collect();
        for found in &mut out {
            found.starred = true;
        }
        for found in member.iter().map(project) {
            if !out.iter().any(|p| p.path == found.path) {
                out.push(found);
            }
        }
        out.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
        Ok(out)
    }

    async fn project(&self, path: &str) -> Result<ProjectDetail> {
        let root = root(path);
        let (labels, template) = (
            format!("{root}/labels"),
            format!("{root}/templates/merge_requests/Default"),
        );
        let (v, labels, template) = futures::try_join!(
            self.rest(&root, &[]),
            async {
                match self.all(&labels).await {
                    // Without them an issue can still be opened.
                    Err(e)
                        if matches!(e.code, ErrorCode::NotFound | ErrorCode::PermissionDenied) =>
                    {
                        Ok(Vec::new())
                    }
                    r => r,
                }
            },
            self.optional(&template),
        )?;
        Ok(ProjectDetail {
            project: project(&v),
            template: some_text(&v, "merge_requests_template")
                .or_else(|| some_text(&template?, "content"))
                .unwrap_or_default(),
            labels: labels.iter().map(label).collect(),
            remove_branch: flag(&v, "remove_source_branch_after_merge"),
        })
    }

    async fn branches(&self, project: &str, text: &str) -> Result<Vec<ForgeBranch>> {
        let root = root(project);
        let (branches, pulls) = (
            format!("{root}/repository/branches"),
            format!("{root}/merge_requests"),
        );
        let query = [
            ("sort", "updated_desc"),
            ("search", text.trim()),
            ("per_page", "100"),
        ];
        let (found, open, me) = futures::try_join!(
            self.rest_list(&branches, &query),
            self.rest_list(&pulls, &[("state", "opened"), ("per_page", "100")]),
            self.myself(),
        )?;
        let taken: HashSet<&str> = open
            .iter()
            // One of a fork may have the same name.
            .filter(|v| v["source_project_id"] == v["target_project_id"])
            .filter_map(|v| v["source_branch"].as_str())
            .collect();
        let mut out: Vec<ForgeBranch> = found
            .iter()
            .map(|v| {
                let commit = &v["commit"];
                let signed = |key| {
                    some_text(commit, key)
                        .is_some_and(|s| me.signatures.iter().any(|m| m.eq_ignore_ascii_case(&s)))
                };
                let name = crate::value::text(v, "name");
                ForgeBranch {
                    has_pull: taken.contains(name.as_str()),
                    name,
                    url: crate::value::text(v, "web_url"),
                    updated_at: time(commit, "committed_date").unwrap_or_default(),
                    author: crate::value::text(commit, "author_name"),
                    mine: signed("author_name") || signed("author_email"),
                }
            })
            .collect();
        // An older server sends them by name.
        out.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
        Ok(out)
    }

    async fn people(&self, project: &str, text: &str) -> Result<Vec<ForgePerson>> {
        let path = format!("{}/users", root(project));
        let query = [("search", text.trim()), ("per_page", "30")];
        let found = self.rest_list(&path, &query).await?;
        Ok(found
            .iter()
            .filter(|v| v["state"].as_str().is_none_or(|s| s == "active"))
            .map(|v| self.person(v))
            .collect())
    }

    async fn pipelines(&self, project: &str) -> Result<Vec<PipelineSummary>> {
        let path = format!("{}/pipelines", root(project));
        let found = self.rest_list(&path, &[("per_page", "30")]).await?;
        Ok(found
            .iter()
            .map(|v| PipelineSummary {
                reference: PipelineRef {
                    project: project.to_owned(),
                    id: id(&v["id"]),
                },
                state: v["status"].as_str().map(run_state).unwrap_or_default(),
                title: text(v, "name"),
                branch: text(v, "ref"),
                sha: text(v, "sha"),
                url: text(v, "web_url"),
                created_at: time(v, "created_at").unwrap_or_default(),
            })
            .collect())
    }

    async fn create_pull(&self, pull: &NewPull) -> Result<CreatedPull> {
        let reviewers = numbers(&pull.reviewers)?;
        let title = if pull.draft {
            format!("Draft: {}", pull.title)
        } else {
            pull.title.clone()
        };
        let body = json!({
            "source_branch": pull.source_branch,
            "target_branch": pull.target_branch,
            "title": title,
            "description": pull.body,
            "reviewer_ids": reviewers,
            "remove_source_branch": pull.remove_branch,
        });
        let path = format!("api/v4/{}/merge_requests", root(&pull.project));
        let made = match self.http.post(&path, &body).await {
            Ok(made) => made,
            Err(e) => return Err(self.refused(e).await),
        };
        Ok(CreatedPull {
            reference: PullRef {
                project: pull.project.clone(),
                number: made["iid"].as_u64().ok_or_else(unexpected)?,
            },
            // A plan may take only one, and leaves the others out without a word.
            reviewers_missing: list(&made, "reviewers").count() < reviewers.len(),
        })
    }

    async fn issues(&self, filter: &IssueFilter) -> Result<IssuePage> {
        let page: u32 = match &filter.cursor {
            Some(cursor) => cursor
                .parse()
                .map_err(|_| Error::invalid("invalid cursor"))?,
            None => 1,
        };
        let project = filter.project.as_deref().filter(|p| !p.is_empty());
        let path = match project {
            Some(project) => format!("{}/issues", root(project)),
            // GitLab.com refuses to list everything there is.
            None if filter.role == IssueRole::Any => {
                return Err(Error::invalid("choose a project"));
            }
            None => "issues".to_owned(),
        };
        let (size, number) = (PAGE.to_string(), page.to_string());
        let mut query = vec![
            (
                "scope",
                match filter.role {
                    IssueRole::Assignee => "assigned_to_me",
                    IssueRole::Author => "created_by_me",
                    IssueRole::Any => "all",
                },
            ),
            ("state", if filter.closed { "closed" } else { "opened" }),
            ("order_by", "updated_at"),
            ("with_labels_details", "true"),
            ("per_page", size.as_str()),
            ("page", number.as_str()),
        ];
        let words = filter.text.trim();
        if !words.is_empty() {
            query.extend([("search", words), ("in", "title")]);
        }
        let found = self.rest_list(&path, &query).await?;
        Ok(IssuePage {
            next: (found.len() == PAGE as usize).then(|| (page + 1).to_string()),
            items: found.iter().map(|v| self.issue_summary(v)).collect(),
        })
    }

    async fn issue(&self, issue: &IssueRef) -> Result<IssueDetail> {
        let v = self.rest(&place(issue), &[]).await?;
        Ok(IssueDetail {
            summary: self.issue_summary(&v),
            body: text(&v, "description"),
        })
    }

    async fn issue_threads(&self, issue: &IssueRef) -> Result<Vec<PullThread>> {
        self.discussions(&place(issue)).await
    }

    async fn act_on_issue(&self, issue: &IssueRef, action: &IssueAction) -> Result<()> {
        match self.apply_to_issue(issue, action).await {
            Ok(()) => Ok(()),
            Err(e) => Err(self.refused(e).await),
        }
    }

    async fn create_issue(&self, issue: &NewIssue) -> Result<IssueRef> {
        let body = json!({
            "title": issue.title,
            "description": issue.body,
            "labels": issue.labels.join(","),
            "assignee_ids": numbers(&issue.assignees)?,
        });
        let path = format!("api/v4/{}/issues", root(&issue.project));
        match self.http.post(&path, &body).await {
            Ok(made) => Ok(IssueRef {
                project: issue.project.clone(),
                number: made["iid"].as_u64().ok_or_else(unexpected)?,
            }),
            Err(e) => Err(self.refused(e).await),
        }
    }
}

#[cfg(test)]
#[path = "work_tests.rs"]
mod tests;
