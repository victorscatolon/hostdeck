# 0133: Projects, issues and creating pull requests

**Context.** The Git page also lists projects, branches, pipelines and issues, and creates pull requests and issues. The services differ in what they list, in who can be chosen and in how a change to a list of people or labels is sent.

**Decision.**

- These calls are in a trait of their own, `ForgeWork`, that every service also implements. An issue reuses the conversation type of a pull.
- Listing every issue asks for a project. Without one, it would be everything the site has, and GitLab.com refuses it.
- Labels and people are sent as what was added and removed. Where the API only takes the whole list, it is read right before writing.
- A pull is created between two branches of the same project. Forks are opened in the browser.
- When the pull is created and the reviewers are refused, the answer is a success with a warning: an error would invite a second attempt, which the service refuses as a duplicate.
- After a timeout or a lost connection, the dialog stays open and says that it may have been created. Nothing is repeated by itself.
- The branches of the user come first in the new pull. In GitLab they are known by the name or e-mail of the last commit, since the API does not tell who pushed.

**Consequences.** A label removed by someone else at the same time stays removed, but the lists of people that are read and written whole may still lose a change made in between. On GitHub, a project with more than 500 branches needs a search to reach the others.
