# 0092: API collections as records, one per item

**Context.** A collection may have thousands of requests, edited on several devices. The merge is per top-level field
(ADR 0011), and an import has to give back what it does not understand.

**Decision.** Collections, folders, requests, examples, environments and specifications are records of their own, with an index
in memory and commands of their own, as in the notes. The position is a fraction between the neighbours, so moving one item
changes one record. Fields without an equivalent are kept in `extra` and return on export. JSON objects keep the order of
their keys in the whole program, and for that reason the tie-break of the sync compares them with sorted keys.

- What belongs to this computer is in one `ApiLocal` per collection, which never syncs: local values, drafts, the permission of
  the scripts, approved certificates and the link to a folder. Its secrets have ids that start with `local-`, and the store
  refuses to send or to receive them.
- The history is a local table, up to 2,000 items or 128 MB. Authentication, cookies and secret variables are masked before
  they are written. Sending again resolves them anew.
- The bodies of examples, cut at 2 MB, and the text of a specification stay in their records. Attachments (ADR 0071) were the
  plan, but they would need a new kind of owner to save little: these texts are small in practice.

**Consequences.** Editing different requests never conflicts. The merge can leave a folder inside itself or without a parent, so
the tree is repaired when it is read. Literal secrets typed in a body or in an address cannot be recognised with certainty and
stay as typed; the import points out the ones that look like one.
