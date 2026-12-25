# lodash 3.10.1, with its security flaws fixed

Copy of [`lodash` 3.10.1](https://www.npmjs.com/package/lodash/v/3.10.1) (MIT), only the file with everything. Old Postman
scripts use it as the global `_`, with functions that version 4 removed, such as `_.contains` and `_.pluck`. The 3.x line gets
no more fixes. `dev/script-libs` bundles it.

**What changed.** The changes are marked with `Hostdeck:` in `index.js`:

- `merge`, `defaultsDeep` and `set` never write into a prototype (CVE-2018-3721, CVE-2018-16487, CVE-2019-10744, CVE-2020-8203).
- `template` refuses a `variable` that is not a name (CVE-2021-23337), and a line break in `sourceURL` does not start code.

The test `old_libraries_without_their_flaws`, in `crates/script`, covers them.

**When to delete it.** When the scripts no longer offer the global `_` of version 3.
