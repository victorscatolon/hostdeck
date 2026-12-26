# 0132: An action on a pull is sent once, with the commit on the screen

**Context.** Approving and merging cannot be taken back with a click, and the pull may change between reading and acting. The server
may also do what was asked without its answer arriving, more so behind a VPN.

**Decision.** Approving and merging send the commit that was on the screen, and are refused without it. GitHub accepts a review of an
old commit, so the core reads the last one before. Nothing is repeated by itself: done or not, the pull is read again, and a missing
answer is shown as "it may have been done". Merging, starting or canceling a job, and running again one that had passed are always
confirmed, as no service tells which jobs are deploys. "Merge when ready" goes to GitLab with the old and the new name of the option:
a server ignores the one it does not know, and with neither would merge at once. GitLab answers 401 both to a refused token and to a
lack of permission, so the core asks who the user is before blaming the token. GitHub may answer only part of a question: reading
keeps that part, and a change with any error counts as not done.

**Consequences.** Approving on GitHub costs one more request, and a commit that arrives between the two goes unnoticed, though the
review names the one that was read. On GitHub a job cannot be canceled alone, and the branch is only deleted by a merge done at once.
