export default {
  none: "No Git account", noneBody: "Follow your reviews, pull requests and pipelines without signing in to the site again. All it takes is an access token, and the form shows how to get one.",
  navCount: "Git: {n} waiting for you", refresh: "Refresh", openInBrowser: "Open in the browser",
  view: { inbox: "Inbox", pulls: "Pull requests", accounts: "Accounts" },
  account: {
    add: "Add account", edit: "Edit {name}", all: "All accounts", label: "Account", service: "Service", url: "Address", urlHint: "The one you open in the browser.",
    token: "Access token", network: "Network and certificate", routeHint: "For a server that only answers inside a network.", newToken: "New token",
    deleteOf: "Delete {name}", deleteTitle: "Delete {name}?", deleteBody: "The token leaves Hostdeck, but keeps working until you revoke it on the site.",
    missing: "Account not found", missingBody: "It was deleted, or has not been synced to this computer yet.", missingScope: "Commenting, approving and merging: the token needs the {scope} scope.",
  },
  health: {
    ok: "Connected", waiting: "Connecting", offline: "No connection", refused: "Token refused", failed: "Failed",
    offlineHint: "The server does not answer. If it needs a VPN, turn it on: the account comes back by itself.", refusedHint: "It expired, was revoked or was not copied whole.", asOf: "Showing what was loaded {when}.",
  },
  tutorial: {
    gitlab: {
      open: "Open the token page and sign in as usual, with the second factor.", name: "Create a personal token named Hostdeck.", expiry: "Choose the latest expiry date allowed.",
      scope: "Select the api scope. With read_api you can read, but not comment, approve or merge.", copy: "Create it, copy it right away, since the site does not show it again, and paste it above.", test: "Select Test.",
    },
    problem: {
      refused: { when: "The token is refused", then: "Check that it was copied whole, has not expired and was not revoked." },
      scope: { when: "Something is not allowed", then: "Create another token with the api scope." },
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
  pull: { draft: "Draft", conflicts: "Conflicts", comments: "Comments", search: "Search by title", project: "group/project", none: "Nothing found", noneBody: "Try another filter.", more: "Show more" },
  run: { pending: "Waiting", running: "Running", success: "Passed", failed: "Failed", canceled: "Canceled", skipped: "Skipped", manual: "Manual" },
  review: { pending: "not reviewed", commented: "commented", approved: "approved", changesRequested: "requested changes" },
  detail: {
    parts: "Parts", talk: "Conversation", pipeline: "Pipeline", history: "Show activity", noBody: "No description.", approvalsLeft: "{n} approval missing | {n} approvals missing", approved: "Approved",
    mergeable: "Ready to merge", blocked: "Cannot be merged yet: {why}",
  },
  blocker: {
    draft: "it is a draft", conflicts: "conflicts", pipelineRunning: "the pipeline is running", pipelineFailed: "the pipeline has to pass", approvals: "approvals are missing", changesRequested: "changes were requested",
    openThreads: "there are open threads", needsRebase: "it needs a rebase", notOpen: "it is not open", checking: "the server is still checking", other: "a rule of the project",
  },
  thread: { general: "Conversation", open: "Open", resolved: "Resolved", edited: "edited" },
  pipeline: {
    jobs: "Jobs", pick: "Choose a job to see its log.", child: "another pipeline", back: "Back to the previous pipeline", stale: "Could not refresh", truncated: "Only the end of the log is shown.", log: "Log of {name}", noLog: "There is no log yet.",
  },
};
