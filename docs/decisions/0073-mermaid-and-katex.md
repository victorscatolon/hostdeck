# 0073: Mermaid and KaTeX, loaded on demand

**Context.** Diagrams and formulas are common in Obsidian notes. Mermaid is large, and the app forbids `eval` and freezes the
prototype (ADR 0054). A note may come from someone else.

**Decision.** Use both, imported only when a note needs them. Mermaid runs with `securityLevel: "strict"` and KaTeX with
`trust: false`. The CSP does not change.

**Consequences.** A prototype under the production CSP, with the prototype frozen, drew nine types of diagram and a formula in
Chrome, without violations; HTML and a `javascript:` link inside a diagram did not run. The bundle check found no `eval`. The
installer with the whole notes module has 16.4 MB (12.6 MB before), within its 20 MB target. A flowchart and a formula are also checked
in WebView2, by `dev/e2e-notes.mjs`. WKWebView and WebKitGTK were not tested.
