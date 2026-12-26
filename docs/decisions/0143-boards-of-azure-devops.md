# 0143: Boards of Azure DevOps, where a move is a single change

**Context.** In Azure DevOps the column of a card is a field of the board of a team, and each column stands for a state that depends on
the type of the card. A column can be divided in two halves, and a board can have lanes. The text of the cards is HTML.

**Decision.** The state, the column, the half, the lane and the position go in the same request, so a move either happens or does not.
There is no path to look for, as in Jira: the tool accepts any column, and at most asks for a field, which becomes the same question.

- Each half is a column of ours. A column has one status, which is the column itself, because there is nothing to choose.
- The position is a number between the ones of the neighbours, written in the order field of the process. The reorder API was left out:
  it takes the parent of the card along, and a wrong one would move the card in the hierarchy.
- The board has every sprint, as on the site, and of what is finished only the last 30 days.
- HTML is read into the tree of the text of Jira, so the rule of [0142](0142-rich-text-of-jira.md) serves both. Colours and underlines
  make a text read-only. Fonts and sizes do not: the editor writes them by itself.
- The descriptions are saved only if the revision is the one that was read.

**Consequences.** The limit of a divided column is not shown, because it counts both halves. Someone who is not in the team can have
cards, but is not offered as an assignee.
