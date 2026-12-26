# 0131: Personal tokens for the git accounts, replaced only on request

**Context.** The session of the site expires and asks for a second factor each time. OAuth would need Portopus registered in every
self-hosted server. A GitLab token expires, and can replace itself through the API; doing it revokes the old one everywhere, and
trying to replace with one already revoked also revokes the new one.

**Decision.** An account is a synced record that points to a secret with a personal token. The user can sync it like any other
secret. A token is only replaced when the user asks: the app syncs first, gives up if that fails, saves the new token before
anything else and syncs again. A refused token is never used to replace itself: the app looks for a newer one in the sync.

**Consequences.** The token gives what its scopes give, which in GitLab means the whole API. Another device keeps failing until it
syncs, and without sync the new token has to be typed there. Two devices replacing at the same moment can revoke both.
