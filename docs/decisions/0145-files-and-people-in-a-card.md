# 0145: Files and mentions of a card go through the core

**Context.** The files of a card are behind the token of the account, and each tool writes a mention in its own way: a node in Jira, a
tag with an identity in Azure DevOps and only the user name in Trello.

**Decision.** The interface never receives the address of a file that needs the token. It asks the core for a file by the card and the
identifier, and the core reads the address from the tool again. A file goes from the disk to the tool, and back, without passing
through the interface. Only a picture is given to it, when the user asks, and never an SVG. The limit is 50 MB for each file.

Each person comes from the core with the text of their mention. The interface only inserts it, and the connector turns it into what the
tool expects. A mention we read becomes the same text, so editing a description does not lose it.

The history is read only when it is opened, with the most recent changes. The fields every tool has are translated, and the others keep
the name given by the tool.

**Consequences.** Adding a tool means saying how it writes a mention. A file larger than the limit has to be sent in the browser.
