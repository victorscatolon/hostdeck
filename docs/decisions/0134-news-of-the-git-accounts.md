# 0134: What the git accounts announce is worked out from the inbox

**Context.** The user wants to know about a review asked for, a pipeline that ended, and a comment or mention. Webhooks need a server that the services can reach, and the notifications of GitHub only accept classic tokens.

**Decision.**

- The app already reads the inbox every 1 to 3 minutes. The news are the difference between two readings, worked out in `src/lib/forge/notices.ts`. For that, the inbox also brings every open pull of the user.
- The first reading after unlocking is never announced: the number in the side bar already tells what is waiting. After a time without connection there is a difference to tell, and more than three news become one with the total (ADR 0126).
- A pipeline that starts and ends between two readings is noticed by its commit.
- When a pull of the user changes, its conversations are read to know who wrote. What the user or the service wrote is not announced, and neither is a comment that is already a mention.
- Each kind can be turned off per account. The preference of ADR 0126 turns all of them off.
- `crates/forge/src/renew.rs` has the order for replacing a token (ADR 0131), tested with two devices. After a refusal the app asks the sync once for a newer token, and only then says that it was refused.

**Consequences.** News may take up to 3 minutes and only exist while the app is open and unlocked. Those that happened before the first reading are not announced.
