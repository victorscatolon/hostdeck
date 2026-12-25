# 0111: Finding the container engines

**Context.** The page and its icon only make sense for who has Docker or Podman. Asking a WSL distribution anything turns it on,
and asking a host needs a connection.

**Decision.** The app looks in the background, when it opens and when its window regains focus, with a minimum interval, and in
each host when it connects. It never turns on a distribution nor connects to a host just to look: what was found the last time is
kept in a file on this computer, outside the sync, and shown as asleep until the user opens it. A look that fails changes nothing;
only one that works and finds nothing makes the engine go away.

**Consequences.** An engine in a distribution that is off, or in a host never connected, only appears after the first time it is
seen on. The file holds names of distributions and ids of hosts, without encryption.
