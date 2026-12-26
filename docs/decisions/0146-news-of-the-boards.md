# 0146: News of the boards by comparing two readings

**Context.** The user wants to know when somebody comments, mentions them or moves their cards. The tools offer webhooks, which need a
public address, and Hostdeck has no server.

**Decision.** While the vault is unlocked, the core reads the open cards of the user in each account, every minute with the page on
screen and every three minutes otherwise. It compares them with the previous reading by the time each card changed, and reads the
activity only of those that changed, 12 at most each time. The first reading gives no news. What the user did is never news. The mark of
the previous reading stays in memory, so nothing about the cards is written to the disk, and what happened while Hostdeck was closed is
not announced.

The title of a notification is ours. The title of a card was written by other people, so it follows the same preference as the other
notifications.

A card can be seen without its board: in the list of the user's cards, in the search and in a tab. As some changes need a board, the core
looks for one where the card is, trying first the boards the user follows. A card without any opens in the browser.

The branch of a card is created with the git of the computer, by arguments and never through a shell, with the name reduced to letters,
numbers and hyphens. With uncommitted changes nothing is done. The folder of each project is remembered only on this computer.

**Consequences.** News arrive with a delay of up to three minutes. When more than 12 cards change at once, the remaining ones wait for
the next reading. Adding a tool means saying how it lists the cards of a person, their mentions and their activity.
