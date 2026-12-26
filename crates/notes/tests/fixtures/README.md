Texts that both parsers (this crate and the editor of the interface) must read the same way.

Each `x.md` has an `x.json` with what is in it, in the order of the text:

- `links`: internal links outside the properties. `raw` is the text of the link, `target` is decoded, `line` starts at 1.
- `propertyLinks`: the same for `[[links]]` in the properties.
- `tags`: every use in the text, without `#`; `propertyTags`, the ones of the properties.
- `headings` (text as written, without the marks), `blocks` (ids without `^`), `tasks` (whether each is done), `aliases`.

After changing a text, `UPDATE_FIXTURES=1 cargo test -p portopus-notes --test fixtures` writes the expected values again:
review the difference before committing.
