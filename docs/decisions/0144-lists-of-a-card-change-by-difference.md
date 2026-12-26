# 0144: Labels and people of a card change by difference

**Context.** The panel of a card can stay open for a long time. Sending the whole list of labels when the user adds one would undo what
somebody else did meanwhile. Trello and Azure DevOps also have no mark for a blocked card.

**Decision.** A change of labels or of people says what to add and what to remove. Jira takes it as it is. For Trello and Azure DevOps
the list is read again right before it is written, and in Azure DevOps the write only happens if the card is still at that revision.

A blocked card gets a label the whole team can see, "Blocked" or "Bloqueado" according to the language of the app. Both names are
recognized, whoever wrote them, and removing the mark removes both.

Trello answers 401 to a refused token and also to someone who may only look at the board. When that happens we ask who the user is: if
the token still answers, the error is a missing permission.

**Consequences.** Between reading and writing the list in Trello there is still a moment in which a change of somebody else can be lost.
