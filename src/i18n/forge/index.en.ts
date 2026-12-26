export default {
  none: "No Git account", noneBody: "Follow your reviews, pull requests and pipelines without signing in to the site again. All it takes is an access token, and the form shows how to get one.",
  navCount: "Git: {n} waiting for you", refresh: "Refresh", openInBrowser: "Open in the browser",
  view: { inbox: "Inbox", pulls: "Pull requests", issues: "Issues", projects: "Projects", accounts: "Accounts" },
  account: {
    add: "Add account", edit: "Edit {name}", all: "All accounts", label: "Account", service: "Service", url: "Address", urlHint: "The one you open in the browser.",
    token: "Access token", network: "Network and certificate", routeHint: "For a server that only answers inside a network.", newToken: "New token",
    deleteOf: "Delete {name}", deleteTitle: "Delete {name}?", deleteBody: "The token leaves Portopus, but keeps working until you revoke it on the site.",
    missing: "Account not found", missingBody: "It was deleted, or has not been synced to this computer yet.", missingScope: "Commenting, approving and merging: the token needs the {scope} scope.", missingOrg: "Seeing teams and organizations: the token needs the {scope} scope.", missingMentions: "Seeing mentions: the token needs the {scope} scope.",
  },
  notice: { review: "Your review was requested", pipelineFailed: "The pipeline failed", pipelinePassed: "The pipeline passed", comment: "New comment", mention: "You were mentioned", issue: "An issue for you", many: "{n} news in Git" },
  notify: { title: "Notifications", reviews: "My review is requested", pipelines: "The pipeline of my pull request ends", comments: "Comments on my pull requests and mentions", hint: "Only while Portopus is open and unlocked. They may take up to 3 minutes." },
  renew: {
    open: "Renew", of: "Token of {name}", title: "Renew the token of {name}", until: "Valid until", hint: "Many servers accept at most one year.", go: "Renew token", body: "The server creates a new token and revokes the current one. Portopus saves the new one, and the page of the site is not needed.",
    alone: "The other computers will need the new token", aloneBody: "The sync of passwords is off. After renewing, the account stops working on them until you type a new token there.", done: "Token renewed.", notSynced: "Token renewed, but only on this computer", notSyncedBody: "The other ones get it when the sync works again.",
    unsure: "It may have been renewed. If the account shows a refused token, create a new one on the site.", lostTitle: "The new token could not be saved", lost: "The token was replaced, but the new one could not be saved. Create another one on the site and type it in the account.",
  },
  health: {
    ok: "Connected", waiting: "Connecting", offline: "No connection", refused: "Token refused", failed: "Failed",
    offlineHint: "The server does not answer. If it needs a VPN, turn it on: the account comes back by itself.", refusedHint: "It expired, was revoked or was not copied whole.", asOf: "Showing what was loaded {when}.",
  },
  tutorial: {
    gitlab: {
      open: "Open the token page and sign in as usual, with the second factor.", name: "Create a personal token named Portopus.", expiry: "Choose the latest expiry date allowed.",
      scope: "Select the api scope. With read_api you can read, but not comment, approve or merge.", copy: "Create it, copy it right away, since the site does not show it again, and paste it above.", test: "Select \"{button}\".",
    },
    classic: {
      label: "Classic token", open: "Open the token page and sign in as usual, with the second factor. The name and the scopes are already filled in.", expiry: "Choose how long it is valid.",
      scope: "Check that repo and read:org are selected.", copy: "Generate it, copy it right away, since the site does not show it again, and paste it above.",
      sso: "If the organization uses single sign-on: in the list of tokens, select Configure SSO and authorize the organization.", test: "Select \"{button}\".",
    },
    granular: {
      label: "Fine-grained token", open: "For organizations that block the classic one. Open the token page and sign in as usual.", owner: "In Resource owner, choose the organization. The token only works for one.",
      repos: "Choose the repositories.", permissions: "Check the permissions: read and write in Contents, Pull requests, Issues and Actions, and read in Commit statuses.", copy: "Generate it, copy it right away and paste it above.",
      approval: "If the organization has to approve it, nothing of it shows up until an administrator does.", test: "Select \"{button}\".",
    },
    gitea: {
      open: "Open the page of applications and sign in as usual, with the second factor. In Forgejo it is the same.", name: "Under the tokens, type Portopus as the name of a new one.",
      scope: "Open the permissions. Choose Read and write in repository and issue, and Read in user, notification and organization.", access: "If it asks which repositories, choose all, and not only the public ones.",
      copy: "Generate it, copy it right away, since the site does not show it again, and paste it above. It does not expire.", test: "Select \"{button}\".",
    },
    problem: {
      sso: { when: "An organization is missing or denies access", then: "Authorize the token in the single sign-on of the organization, or ask an administrator to approve it." },
      refused: { when: "The token is refused", then: "Check that it was copied whole, has not expired and was not revoked." },
      scope: { when: "Something is not allowed", then: "Create another token with the {scope} scope." },
      disabled: { when: "The page does not let you create a token", then: "The company may have turned it off. Ask whoever manages the server." },
      silent: { when: "The server does not answer", then: "Check the address and the VPN, or go through an SSH host in Network and certificate." },
    },
  },
  inbox: { clear: "Nothing needs you now", clearBody: "Reviews, problems and mentions show up here.", noMentions: "The mentions of {name} could not be read. The rest is complete." },
  group: {
    review: "Waiting for your review", reviewBody: "You have not reviewed them, or there are new commits since you did.", problem: "Yours, with a problem", problemBody: "The pipeline failed, there are conflicts, or changes were requested.",
    reply: "Yours, waiting for your reply", replyBody: "Someone else had the last word in an open thread.", ready: "Yours, ready to merge", readyBody: "Approved, without conflicts and with nothing failing.",
    mentions: "Mentions and issues", mentionsBody: "They leave the list once marked as done on the site.",
  },
  role: { label: "Relation with me", author: "Written by me", reviewer: "For me to review", assignee: "Assigned to me", any: "All" },
  state: { label: "State", open: "Open", merged: "Merged", closed: "Closed" },
  is: { open: "Open", merged: "Merged", closed: "Closed" },
  pull: { draft: "Draft", conflicts: "Conflicts", comments: "Comments", search: "Search by title", project: "group/project", none: "Nothing found", noneBody: "Try another filter.", more: "Show more" },
  run: { pending: "Waiting", running: "Running", success: "Passed", failed: "Failed", canceled: "Canceled", skipped: "Skipped", manual: "Manual" },
  review: { pending: "not reviewed", commented: "commented", approved: "approved", changesRequested: "requested changes" },
  detail: {
    parts: "Parts", talk: "Conversation", changes: "Changes", pipeline: "Pipeline", history: "Show activity", noBody: "No description.", discard: "Discard the text you did not send?", discardConfirm: "Discard", approvalsLeft: "{n} approval missing | {n} approvals missing", approved: "Approved",
    mergeable: "Ready to merge", blocked: "Cannot be merged yet: {why}",
  },
  blocker: {
    draft: "it is a draft", conflicts: "conflicts", pipelineRunning: "the pipeline is running", pipelineFailed: "the pipeline has to pass", approvals: "approvals are missing", changesRequested: "changes were requested",
    openThreads: "there are open threads", needsRebase: "it needs a rebase", notOpen: "it is not open", checking: "the server is still checking", other: "a rule of the project",
  },
  thread: {
    general: "Conversation", open: "Open", resolved: "Resolved", edited: "edited", replyTo: "Write a reply", reply: "Reply", resolve: "Resolve", reopen: "Reopen conversation", newComment: "Write a comment", comment: "Comment",
    markdown: "Markdown works. Ctrl+Enter sends.",
  },
  act: {
    approve: "Approve", unapprove: "Remove my approval", requestChanges: "Request changes", changesTitle: "Request changes", changesLabel: "What has to change", merge: "Merge", mergeLater: "Merge when ready", scheduled: "It will be merged once everything is ready.", cancelAutoMerge: "Cancel automatic merge",
    draft: "Mark as draft", ready: "Mark as ready", close: "Close without merging", closeTitle: "Close {number} without merging?", closeBody: "It can be reopened later.", reopen: "Reopen", more: "More actions",
    password: "Confirm the approval", passwordLabel: "Password of the site", passwordHint: "This project asks for it on every approval. Portopus does not keep it. If your company signs in with SAML, approve in the browser.",
  },
  merge: {
    title: "Merge {number}", into: "Into", approvals: "Approvals", noApprovals: "None", noPipeline: "None", later: "Still missing: {why}. The service will merge it by itself once that is solved.", wait: "Wait for the pipeline to pass",
    squash: "Join the commits into one (squash)", squashAlways: "Join the commits into one (squash), as the project requires", removeBranch: "Delete the branch {branch}", now: "Merge now", schedule: "Merge when ready",
  },
  failed: {
    changed: { title: "It changed meanwhile", action: "Nothing was done. What is on the screen is already the new version: look at it before trying again." },
    unsure: { title: "The server did not confirm", action: "It may have been done. The page was read again: check it before repeating." },
    unsureNew: { title: "The server did not confirm", action: "It may have been created. Look for it in the list before trying again." },
    denied: { title: "You are not allowed to do this", action: "The project does not let you, or the token falls short. If a password was asked for, check it." },
    rejected: { title: "The service did not accept it", action: "Nothing was done. The reason is below." },
  },
  issueRole: { assignee: "Assigned to me", author: "Written by me", any: "All" },
  issueState: { open: "Open", closed: "Closed" },
  issue: { open: "Open", closed: "Closed", close: "Close issue", reopen: "Reopen issue", assignees: "Assignees", nobody: "Nobody", labels: "Labels", noLabels: "None" },
  project: {
    search: "Search projects", none: "No project with this name among the ones you follow or take part in.", starred: "Starred", back: "Back to the projects", parts: "Parts of the project", pulls: "Pull requests", issues: "Issues", pipelines: "Pipelines", branches: "Branches",
    allPipelines: "All pipelines", noPipelines: "This project has not run a pipeline yet.",
  },
  branch: { search: "Search branches", mine: "Only mine", hasPull: "Has a pull request", newPullOf: "New pull request from {name}" },
  newPull: {
    open: "New pull request", title: "New pull request", project: "Project", source: "From the branch", target: "Into the branch", same: "Choose another branch.", name: "Title", body: "Description", markdown: "Markdown works.", reviewers: "Reviewers",
    draft: "Create as draft", removeBranch: "Delete the branch after the merge", create: "Create pull request", reviewersMissing: "The pull request was created, but not all the reviewers could be added.",
  },
  newIssue: { open: "New issue", title: "New issue", create: "Create issue" },
  diff: {
    files: "Changed files", progress: "{done} of {total} viewed", viewed: "Viewed", none: "No changes.", empty: "Only the name changed.", noPatch: "It is not text, or it is too big for the service to send. Open it in the browser.",
    added: "New", removed: "Deleted", renamed: "Renamed", commentNew: "Comment on line {line}", commentOld: "Comment on removed line {line}", lost: "You were writing about lines that changed. These comments were not sent.", copied: "Comment copied.", newCommits: "There are new commits.", loose: "About lines that are no longer in the changes:",
    truncated: "There are more files. See the rest in the browser.",
  },
  pipeline: {
    jobs: "Jobs", pick: "Choose a job to see its log.", child: "another pipeline", back: "Back to the previous pipeline", stale: "Could not refresh", truncated: "Only the end of the log is shown.", retry: "Run again", start: "Start", cancel: "Cancel job", startTitle: "Start {name}?", startBody: "Manual jobs often publish to an environment.", retryTitle: "Run {name} again?", retryBody: "It has already passed. If it publishes to an environment, it will publish again.", cancelTitle: "Cancel {name}?", cancelBody: "If it publishes to an environment, it may stop halfway.", log: "Log of {name}", noLog: "There is no log yet.",
  },
};
