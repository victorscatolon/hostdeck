# 0070: Notes as encrypted records, with the index in memory

**Context.** The notes module follows Obsidian, which keeps a folder of `.md` files. Everything else in Hostdeck is encrypted
and synced. Links, tags and search need an index, and an index on disk would expose the text.

**Decision.** A note is a record of the vault holding the original text, byte for byte; Markdown, JSON Canvas and Bases differ
only in a format field. A notebook corresponds to an Obsidian vault and is the scope of its links. Folders are records with an
id, so renaming one does not rewrite its notes. The index is built on unlocking, kept only in memory and dropped on locking.
Search scans the text in memory; FTS5 is available, but would need a second copy of the content. Notes have their own commands,
because the generic entity ones reload every record of the kind after each change.

**Consequences.** Other programs cannot open the notes directly: import and export cover that. In a prototype with 10 thousand
synthetic notes (44 MB, Ryzen 7 9800X3D, one thread), decrypting took about 0.16 s, indexing 0.64 to 0.77 s and a full scan 5 to
18 ms. Reading from SQLite is not included, so the real start has to be measured. The index must be built in the background.
