# 0080: Credentials as records of their own

**Context.** Tokens, API keys and passwords that belong to no host also need a safe place, divided by project and with search.
"Workspace" already means a saved set of tabs, which never syncs.

**Decision.** `Credential` is an ordinary record, and each of its values is a `Secret` record referenced by id, as in hosts.
Projects are groups with a scope of their own, so they have colour, nesting and sync without a new kind. A credential has a
main value and any number of extra secret fields, because that is how other password managers store them. Search uses only
what is not secret and never the values. Deleting a credential deletes its values in the same transaction. One-time codes
(RFC 6238) are computed in the core, and the UI gets only the code.

**Consequences.** Names, users, addresses and notes sync even with the option to sync secrets turned off. The other device
then shows a credential whose value is missing, and has to say why. Notes are searchable, so they are not a place for
secrets: the import puts notes from password managers in a secret field.
