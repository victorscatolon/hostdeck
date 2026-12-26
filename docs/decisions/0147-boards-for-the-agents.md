# 0147: The AI agents work in one saved board at a time

**Context.** The token of an account usually reaches every project of a company. What is written in the cards comes from many people,
and an agent that reads them can be led to act on what they say.

**Decision.** Permission is given by saved board, not by account. The tools always ask for the board, and the core checks with the tool
that the card is on it before reading or changing it. A card that is elsewhere is answered as one that does not exist, so there is no
search across the account for the agents.

A change is prepared first: names become ids, the way through the workflow is read and required fields are checked. The user then sees
the card, the steps and every value, and only after that something is sent. Going through a status that means done needs a parameter of
its own. Extra fields are only those of the type of the card, and the connector refuses the ones that say where it is, such as the
area or the state. A value never breaks the line in what the user reads. There is no tool to delete, and nothing the agents do is
hidden: it appears in the tool in the name of the user.

The logic is in `crates/boards/src/agent.rs`, and `src-tauri/src/mcp` only checks the permission and asks for approval.

**Consequences.** Each call costs one more request, to check the card. An agent cannot find a card without knowing on which board it is.
