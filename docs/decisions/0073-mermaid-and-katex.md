# 0073: Mermaid and KaTeX, loaded on demand

**Context.** Diagrams and formulas are common in Obsidian notes. Mermaid is large, and the app forbids `eval` and freezes the
prototype (ADR 0054). A note may come from someone else.

**Decision.** Use both, imported only when a note needs them. Mermaid runs with `securityLevel: "strict"` and KaTeX with
`trust: false`. The CSP does not change.

**Consequences.** A prototype under the production CSP, with the prototype frozen, drew nine types of diagram and a formula in
Chrome, without violations; HTML and a `javascript:` link inside a diagram did not run. The bundle check found no `eval`. The
prototype, which also includes the editor, has 1.2 MB of compressed JavaScript in 202 files, so the installer has to be
measured against its 20 MB target. WebView2, WKWebView and WebKitGTK were not tested.
