# 0135: Gitea and Forgejo by what each server has

**Context.** Gitea servers are kept by their owners and are often old. Forgejo separated from Gitea around 1.21 and keeps most of its API. The jobs of Gitea Actions came to the API in 1.25, and resolving a conversation or running a job again in 1.26.

**Decision.**

- One implementation for both, on what has been there since 1.21. For the rest, the app asks and accepts the 404, or looks at the version. Forgejo tells in its own version which Gitea it follows.
- Without the jobs, a pipeline is made of the statuses of the commit, which have the name, the result and the page of each job, but no log.
- The API has comments and no conversations. As in the pages of the site, the ones on the same line of a file are one conversation, whose id has the comment, the line and the path. Where there is no route to answer, the answer is a new comment on that line.
- A list has pulls as issues, without branches, reviews nor pipeline. Only the first page asks for each pull, because it needs them.
- Unread notifications do not tell their reason. They are matched with the search of what mentions the user or is assigned to them.
- The patches come from the diff of the whole pull, split by file in `crates/forge/src/text.rs`.
- The address of the next page is not followed. It has the address the server was configured with, which through an SSH host is another one.

**Consequences.** While the server is still checking a pull, it looks like it has conflicts, because the API does not tell the two apart. Whether requested changes stop the merge is only known to administrators: the app lets the user try, and shows the answer. In an older server a conversation is resolved in the site.
