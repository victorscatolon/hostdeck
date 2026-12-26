# 0135: Gitea and Forgejo by what each server has

**Context.** Gitea servers are kept by their owners and are often old. Forgejo separated from Gitea around 1.21 and keeps most of its API. The jobs of Gitea Actions came to the API in 1.25, and resolving a conversation or running a job again in 1.26.

**Decision.**

- One implementation for both, on what has been there since 1.21. For the rest, the app asks and accepts the 404 or 405, or looks at the version. Forgejo tells in its own version which Gitea it follows.
- Without the jobs, a pipeline is made of the statuses of the commit, which have the name, the result and the page of each job, but no log.
- The API has comments and no conversations. As in the pages of the site, the ones on the same line of a file are one conversation, whose id has the comment, the line and the path. Where there is no route to answer, the answer is a new comment on that line.
- A list has pulls as issues, without branches, reviews nor pipeline. Only the first page asks for each pull, because it needs them.
- Unread notifications do not tell their reason. They are matched with the search of what mentions the user or is assigned to them.
- The patches come from the diff of the whole pull, split by file in `crates/forge/src/text.rs`.
- Before a field of 1.27 or later, only the history of a pull tells that it waits for the checks to be merged.
- The integration tests run on a real Gitea and a real Forgejo, and also passed on Gitea 1.21, 1.24 and 1.25. They found what the description of the API does not tell: a missing route may answer 405, the reviewers asked for include who already reviewed, and a merge is refused for a moment while the server checks the pull. The app tries it again.
- The address of the next page is not followed. It has the address the server was configured with, which through an SSH host is another one.

**Consequences.** While the server is still checking a pull, the API answers as if it had conflicts. The app reads it again for about a second, and a check that takes longer looks like a conflict until the next reading. Whether requested changes stop the merge is only known to administrators: the app lets the user try, and shows the answer. In an older server a conversation is resolved in the site. Where the API has only the tasks (Gitea 1.23 and 1.24, and Forgejo 11), the list of pipelines leaves out what no runner took yet.
