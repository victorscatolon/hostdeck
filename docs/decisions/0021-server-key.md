# 0021: A mismatching server key is always blocked

**Context.** A server usually has several keys. Silently accepting one of another algorithm would allow changing the
identity of a host that is already known.

**Decision.** The delegate is only asked when there is no saved key for the address. The algorithms of the saved keys are
negotiated first, so that the server presents the one we can verify. Any other produces `HostKeyChanged`, with both
fingerprints in `detail`. An unreadable saved key fails instead of counting as absent. The rule applies to every jump.

**Consequence.** Whoever changes the server key on purpose has to forget the old one in the app.
