# 0141: Finding the way through a Jira workflow

**Context.** Dropping a card on a column should work even when the workflow demands statuses in between. The API only tells the next
steps of a card from where it is. The whole workflow can only be read by an administrator.

**Decision.** The steps from each status are read from cards of the same project and type that are already there, which changes
nothing. With that map, `workflow.rs` picks the way with the fewest conclusions, then the fewest steps, then the fewest required
fields. The map is only a guide: before each step the card itself is asked again, and its answer corrects the map.

The card stops, and says why, when the way is unknown, when a step needs a field, when it would pass through a conclusion without the
user having agreed, and when the tool refuses. After an error the status is read again, because the step may have been taken and only
the answer lost.

**Consequences.** Each step in between stays in the history of the card and may notify people or start automations. A status without
any card leaves a hole in the map, and then the user chooses the next step. Conditions that depend on the card are only found on the
way.
