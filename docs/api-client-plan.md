# API client: plan

> **Status:** phases 0 to 4 are implemented, on Windows. The decisions are in ADRs [0090](decisions/0090-scripts-in-a-separate-process.md) to
> [0094](decisions/0094-collections-in-a-folder.md), which prevail where this plan differs. The app with it has not been built or
> tested on macOS and Linux yet. This document stays as the record of the scope.

## Goal

Create, organise, send and test HTTP requests inside Portopus, opening the files people already have: Postman collections and
environments, OpenAPI and Swagger, and the other common formats. Postman scripts run, and what goes in can come out again.

What Portopus adds to a Postman-like client is what it already has:

- a request can leave **from a saved host**, so an API that only listens on the server's `localhost` needs no public port and
  no tunnel to set up;
- tokens come from the saved keys, encrypted, instead of sitting in an exported file;
- production is marked as it is on hosts and databases;
- it works offline and without an account.

### Out of scope

- Mock servers, scheduled monitors, published documentation, team workspaces and comments.
- Connecting to a Postman account or its API. Exchange is by file.
- Designing an API: OpenAPI is imported, updated and exported, not edited visually.
- Load testing.

## Decisions

The product questions were settled on 2026-12-24. The technical ones (sending, HTTP library, engine, format of the records) are
confirmed by the ADRs of phase 0.

| Question | Decision |
|---|---|
| What is announced as the first version | phases 1 to 3 together: client, scripts, OpenAPI, Swagger, Postman v3 and linked folders |
| Collections in a git folder | phase 3. The folder is the only source; those collections do not go through the app's sync |
| Production | visual marks only. Sending never asks for confirmation, whatever the method |
| Scripts of an imported collection | ask once per collection, and again only if they change from outside the app |
| History | request and response, with a size limit; encrypted, local, never with authentication values |
| After the first version | remaining authentication first, then other formats, WebSocket and SSE, and gRPC |
| Where requests are sent from | Rust, never the WebView. The CSP does not change |
| HTTP library | `hyper` with `rustls`, already in `Cargo.lock`, over a stream the app opens itself |
| JavaScript engine | QuickJS-NG through `rquickjs`, in a separate process |
| Internal format | our own records, close to Postman v2.1, keeping the fields we do not understand |
| Main export format | Postman v2.1, which Newman and most other tools read |
| Where secrets live | `Secret` and `Credential` records, never inside the request |

## Compatibility

"Compatible" is a claim to be tested, so each row has a level. **Full** means a round trip loses nothing that the format can
hold. **Converted** means that the import report lists what had no equivalent.

| Format | Import | Export | Phase |
|---|---|---|---|
| Postman collection v2.1 | full | full | 1 |
| Postman collection v2.0 | converted | — | 1 |
| Postman environment and globals (JSON) | full | full | 1 |
| cURL command (paste into the address field) | converted | yes | 1 |
| OpenAPI 3.0 and 3.1, JSON and YAML | converted | 3.1 | 3 |
| OpenAPI 3.2 | converted | — | 3 |
| Swagger 2.0 | converted | — | 3 |
| Postman collection v3 (folder of YAML files) | full | full | 3 |
| HAR 1.2 | converted | yes | 4 |
| Insomnia v4 (JSON) and v5 (YAML) | converted | — | 4 |
| OpenCollection (YAML) and Bruno `.bru` | converted | OpenCollection | 4 |
| `.http` and `.rest` files | converted | yes | 4 |
| Postman collection v1, WSDL, RAML | — | — | on demand |

Notes from the research:

- **Postman now has two formats.** Version 3 is a folder with one `*.request.yaml` per request and has a
  [public schema](https://schema.postman.com/collection/v3.0.0/collection.json). The
  [documentation](https://learning.postman.com/docs/use/use-collections/collections-schemas) says that Newman does not run it.
  Supporting only v2.1 would leave out folders created by the current app; supporting only v3 would leave out everything else.
  The schema found covers collections and folders; environments in v3 have to be learned from real files.
- **OpenAPI 3.2** adds the `QUERY` method, other custom methods and streamed media types. The method field therefore accepts
  any valid token, not a fixed list.
- **Bruno** made OpenCollection its default, with `.bru` supported until January 2028. Its scripts use `bru`, not `pm`: they
  are imported as text and marked as not runnable.
- The file is recognised by its content, not by its extension.

### Rules for every import

1. A preview comes first: folders, requests, variables, scripts, whether there are secrets (never their values) and what will not
   be converted.
2. Unknown fields are kept and written back when exporting to the same format.
3. Values of secret fields become `Secret` records. A literal token in an ordinary header is pointed out, with an offer to move it.
4. Nothing is sent or executed by importing, and external `$ref`s are only read after the user allows it.

### OpenAPI and Swagger

- Each operation becomes a request, grouped by tag or by path. Servers become variables, security schemes become the
  authentication, and examples or schemas fill the parameters and the body.
- The original document is kept as an attachment. **Update from specification** compares it with the new one and shows what was
  added, changed and removed. Edits, scripts and values made by the user are never overwritten without asking.
- Exporting a collection writes OpenAPI 3.1. A collection does not describe schemas, so they are inferred from the examples,
  and the export says so.

### Collections linked to a folder

A collection can live in a folder on disk, to be versioned with git next to the code. It uses the Postman v3 layout, so
Postman opens the same files.

- **The folder is the only source.** The app reads and writes the files, and keeps no second copy in the vault. The vault has
  only the link (path, name, group), which is local, because the path differs on each computer.
- **It does not go through the app's sync.** Git takes it to other computers. The interface says so on the collection.
- **Secrets never go into the files.** A secret variable or authentication field is written as a reference, and its value stays in
  the vault. After cloning, the app lists the values to fill in. Local values, cookies, drafts and history also stay out.
- **Changes from outside are followed.** A `git pull` or an editor updates the open tree. If the request has unsaved edits, the
  app shows both versions and asks; it never overwrites either one silently.
- **Files stay reviewable.** Only the file that changed is written, with a stable order of keys and unknown fields kept. Writes go
  to a partial file that is then renamed, as in [ADR 0031](decisions/0031-safe-writes.md).
- A file with a conflict marker or invalid YAML shows the error on that request only. A missing folder keeps the link, with an
  option to locate it.
- Portopus does not run git commands. An existing collection can be moved to a folder, and back to the vault.

## Features

**Request.** Any method; parameters, path variables, headers; body as form, multipart, URL-encoded, raw with highlighting,
binary file and GraphQL with variables; description. A setting per request for redirects, timeout, HTTP version and cookies.

**Authentication.** None, inherited, basic, bearer, API key, digest, OAuth 1.0, OAuth 2.0 (authorization code with PKCE, client
credentials, device code, refresh), AWS Signature v4, Hawk, JWT, NTLM and client certificate. Collections and folders define it for
what is inside them. Phase 1 has inherited, basic, bearer, API key, digest and OAuth 2.0. The rest comes first in phase 4; until
then it is kept, shown and marked as not supported, and the request is not sent without authentication.

**Variables.** `{{name}}` in every field, with completion, the value on hover and a mark when it does not exist. The order follows
Postman: local to the script, iteration data, environment, collection, global. Dynamic ones (`{{$guid}}`, `{{$timestamp}}`,
`{{$randomEmail}}`) are included. Each variable has a shared value and a local one that never syncs. `{{vault:name}}` maps to a
saved key.

**Response.** Status, time, size and protocol; formatted, raw and preview views; search and JSON or XPath filter; headers,
cookies, tests; the time of each step (tunnel, DNS, TCP, TLS, waiting, download); the certificate. It can be saved to a file or as
an example of the request. Large integers are shown as they came, never converted to `number`.

**Around it.** History with search and "save as request"; cookie manager; copy as code (cURL, `fetch`, Python, Go, Rust, PHP,
C#, Java, PowerShell); a console with everything that was sent, secrets masked.

**Runner.** Runs a collection or a folder with iterations, CSV or JSON data, delay and stop on error; shows each test and exports
the report as JSON or JUnit.

**Later.** Server-sent events, WebSocket and gRPC (phase 4).

## User experience

It follows the database pane, which has the same shape: something saved on the left, tabs with an editor on top and the result below.

```
┌──┬──────────────────┬───────────────────────────────────────────────────────────────┐
│  │ Search         + │ Deck │ ⇄ Shop API × │ +                            Workspaces ▾ │
│  ├──────────────────┼───────────────────────────────────────────────────────────────┤
│  │ Hosts          9 │ Shop API   [Production ▾] PROD   via web-01 ▾            ◫ ⊟ × │
│  │ Databases      5 │▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨▨│
│  │ APIs           3 ├───────────────────┬───────────────────────────────────────────┤
│  │   Shop API  PROD │ Requests  History │ GET List orders × │ POST Create ● │ +       │
│  │   Payments       │ Filter…           ├───────────────────────────────────────────┤
│  │   Internal       │ ▾ Orders          │ GET ▾ {{base}}/orders?status=paid  [Send ▾]│
│  │                  │    GET  List      ├───────────────────────────────────────────┤
│  │                  │    POST Create    │ Params 1  Auth  Headers 4  Body  Scripts  │
│  │                  │    DEL  Cancel    │ ☑ status      paid          only paid     │
│  │                  │ ▸ Customers       ├───────────────────────────────────────────┤
│  │                  │ ▸ Login           │ 200 OK · 182 ms · 4.1 KB   Tests 3/3      │
│  │                  │                   │ Body  Headers 12  Cookies  Tests  Timing  │
│  │                  │                   │ 1 { "orders": [ …                         │
└──┴──────────────────┴───────────────────┴───────────────────────────────────────────┘
```

- **An "APIs" section in the sidebar**, next to Hosts and Databases, with groups of its own. The navigation rail gets a page
  with the collections, the environments and the import.
- **A collection opens as a pane**, so it sits beside the logs of the host, or the database, and is saved in a workspace.
- **Send** is the only button in `accent`. `Mod+Enter` sends, as it runs a query, and `Mod+S` saves. The palette finds requests.
- **Methods are told apart by their text**, in fixed-width mono, with a colour from the existing tokens only as support. Red stays
  for danger, so `DELETE` is the only method that may use it, and amber stays for production.
- **Production**: the band, the badge and the status bar appear when the environment is production or the request leaves
  through a production host. They do not interrupt: no method asks for confirmation, in a single request or in the runner.
- **Unsaved changes** show a dot on the tab, survive a crash as an encrypted draft and are never saved on their own.
- **Every state is designed**: before the first send, sending (with cancel), no connection, TLS refused, empty body, body too
  large and script failure. An error says at which step it happened: tunnel, DNS, TCP, TLS or HTTP.
- Below a minimum width the tree becomes a menu, and the response can go to the side instead of below.
- Text in English and Portuguese, full keyboard use, and AA contrast in every theme, as in the rest of the app.

**Links with the other modules.** Open an API from the menu of a host; fill a variable from a saved key; copy as cURL into a
terminal; an `http` block in a note, which runs like the shell and SQL ones.

## Architecture

| Piece | Responsibility | Depends on |
|---|---|---|
| `crates/api` | variables, authentication, HTTP engine, cookies, runner, code generation | core |
| `crates/script` | the JavaScript process, the `pm` object, limits | core |
| `crates/import` (exists) | reads and writes the external formats | core, store |
| `src-tauri` | commands; joins the vault, SSH, engine and scripts | all |

`crates/api` reaches hosts through the `SshChannels` trait, as `db` and `transfer` do. The
[observability plan](observability-plan.md) also needs HTTP through a tunnel: whichever is built first puts the transport where
the other can use it.

### Sending a request

1. The frontend sends the request being edited, its collection and environment ids, and an `opId` for cancelling.
2. Rust resolves variables, inheritance and secrets, and runs the pre-request scripts: collection, folder, request.
3. It opens the stream, direct, through a proxy or with `open_tcp` on the host, then TLS, then HTTP/1.1 or HTTP/2.
4. Progress and the body go through a channel, with a limit on what is sent to the interface. The rest stays in Rust.
5. The test scripts run in the same order, and the history gets one entry.

`reqwest`, used by the sync, is simpler but does not accept a stream opened by the app nor report the time of each step. With `hyper`
we have to write redirects, proxies, decompression and connection reuse ourselves; that is the price.

Through a host, the name is resolved **on the server**, and TLS still checks the original name.

### Saved records

| Record | Main fields | Syncs |
|---|---|---|
| `ApiCollection` | name, group, variables, authentication, scripts, default host, origin | yes |
| `ApiFolder` | collection, parent, position, authentication, scripts | yes |
| `ApiRequest` | collection, folder, position, method, address, headers, body, authentication, scripts | yes |
| `ApiExample` | request, status, headers, body (an attachment when large) | yes |
| `ApiEnvironment` | name, collection or all, variables, production mark | yes |
| `ApiLocal` | local values, cookies, drafts, script permission, link to a folder | never |

- One record per request, because merge is per top-level field: two devices editing different requests both keep their work.
- Folder cycles and orphans created by a merge are handled when drawing, as `buildForest` does for groups.
- These records need commands of their own, like notes: the generic ones reload every record of a kind after each change, and
  one import may bring thousands.
- Collections, folders, requests and examples come from one of two places, the vault or a linked folder, behind the same trait. The
  rest of the module does not know which.
- The history is an encrypted local table with a limit of items and of total size, like the query history. It keeps the request
  and the response, so an old answer can be opened and compared. Bodies above the limit are cut, and the entry says so.
  Authentication values, cookies and secret variables are masked; sending again resolves them anew. It can be turned off
  and cleared.

## Scripts

The WebView cannot run them: the CSP forbids `eval`, and a script there would be next to the interface that can ask for secrets.
Postman's own `postman-sandbox` targets Node and browsers, neither of which exists in the core. So we use an embedded engine and
write the `pm` object.

**Engine.** `rquickjs` is MIT, ships bindings for the platforms we build and is small. Its table marks Windows as "experimental"
upstream, so phase 0 has to prove it there. `boa` is pure Rust, but calls itself experimental; it is the fallback. V8 would exceed
the installer's target.

**Separate process.** The engine is C code running text that came from a file. The app starts its own executable again, in a mode
that only runs scripts and answers through standard input and output. A crash or an endless loop ends that process, not the
terminals, and the vault key is never in its memory. It gets no file, network or process access from us: `pm.sendRequest` asks
the core, and a secret is delivered only when the script reads it. This isolates memory and failures; it is not an operating system
sandbox, and the documentation must say so.

**API.**

| Phase | Included |
|---|---|
| 2 | `pm.test`, `pm.expect`, `pm.request`, `pm.response`, `pm.info`, all variable scopes, `pm.iterationData`, `pm.cookies`, `pm.sendRequest`, `pm.execution` (`setNextRequest`, `skipRequest`, `location`), `console`, timers, promises and `await` |
| 2 | the older `postman.*`, `tests[...]`, `responseBody` and `responseCode`, common in old collections |
| 2 | `require` of `chai`, `lodash`, `moment`, `ajv`, `uuid`, `cheerio`, `csv-parse/lib/sync`, `xml2js`, `postman-collection`; also `crypto-js`, `tv4`, `atob` and `btoa`, which Postman dropped but old collections use |
| 2 | the Node modules Postman offers (`buffer`, `url`, `util`, `querystring`…) and the part of Web Crypto needed for signatures |
| 4 | `pm.vault` with permission per collection, `pm.execution.runRequest`, `pm.visualizer` |
| not planned | `pm.require` of remote packages, which would run code downloaded at that moment; `pm.mock`, `pm.datasets`, `pm.state` |

An unsupported call fails with a message naming it. It never returns `undefined` silently, because a test would then pass or
fail for the wrong reason.

**Editor.** CodeMirror with completion for `pm`, ready snippets, and errors on the right line.

## Security

- An imported collection is untrusted. On the first send that would run its scripts, the app asks once, per collection, with a
  way to read them. Refusing sends without scripts and leaves a notice on the collection. Scripts written in the app run
  without asking.
- The permission is local and tied to the content of the scripts. It is asked again when they change from outside the app: an
  import, a specification update, or a linked folder after a `git pull`. Changes synced from the user's own devices are trusted,
  as in the rest of the app.
- A script can read the variables of its collection and send them anywhere: that is how Postman scripts work. The permission
  dialog says it, and the console shows every request a script makes.
- Limits on time, memory, output and number of requests per script, and on size, depth and YAML aliases per imported file.
- TLS certificates are always verified. A private CA can be given, and a self-signed certificate can be approved by its
  fingerprint, as in FTPS. A collection that asks for no verification gets that flow, not a silent exception.
- Authorization and cookies are not sent to another origin on a redirect.
- Response HTML never runs in the main window. The preview and the visualizer need an isolated window without access to IPC and
  network. The app's own commands must check which window called, because `capabilities/main.json` restricts plugins and core permissions,
  and `build.rs` declares no permissions for our commands.
- Files referred to by an imported request, such as a multipart attachment, have to be chosen again: a collection must not be
  able to send a local file by its path.
- A linked folder is untrusted input: paths and symbolic links cannot lead out of it.
- Exporting leaves out secrets unless the user asks for them, with a warning, because the file is not encrypted. The console, the
  errors and "copy as code" mask them.
- Locking hides the module and stops a run before its next request.
- `security.md` has to list the module: servers contacted, scripts and exports.

## Phases

### 0. Decisions and prototypes

- [x] ADR: script engine and process, with a prototype on the three systems: a real collection with `chai` and `lodash`, an endless loop, a memory bomb, installer size
- [x] ADR: HTTP engine, with a prototype through SSH with TLS and the time of each step
- [x] ADR: records, order, preserved fields and history
- [x] ADR: isolated window for HTML
- [x] ADR: linked folders, how a secret is referred to in a file that Postman also opens, and conflicts
- [x] A set of real collections and specifications, with licences that allow keeping them in the repository
- [x] YAML library: `serde_yaml` is unmaintained. Compare `yaml_serde` and `serde-saphyr` on alias limits and order of keys

### 1. Client

- [x] Records, commands, sidebar section, collections page and pane
- [x] Sending: bodies, authentication of this phase, cookies, proxy, cancelling, HTTP/2, through a host
- [x] Variables, environments, production and saved keys
- [x] Response, examples, history and console
- [x] Postman v2.0 and v2.1, environments and cURL; copy as code
- [x] Simulator data, screenshots and smoke flows

**Done when** a real Postman collection opens, sends through a host to a service on its `localhost`, and comes out again without
losing anything, scripts included, even though they do not run yet.

### 2. Scripts and runner

- [x] Script process, limits and permission
- [x] `pm`, older API and libraries, with their notices
- [x] Editor, tests and console
- [x] Runner with data files and reports

**Done when** the reference collections give the same test results as Newman, and a hostile script cannot stop the app.

### 3. OpenAPI, Swagger, Postman v3 and linked folders

- [x] Swagger 2.0, OpenAPI 3.0, 3.1 and 3.2, with `$ref` across files
- [x] Update from specification
- [x] Export to OpenAPI 3.1
- [x] Postman v3 folders, in and out
- [x] Collections linked to a folder: watching, conflicts, secrets in the vault, moving in and out

**Done when** the reference specifications import without errors, an updated one keeps the user's edits, and v3 folders
pass `postman collection lint`, and a linked collection survives a `git pull` with unsaved edits open without losing either version.
The module is announced here.

### 4. Beyond Postman's files

In this order, each one released on its own:

- [x] Remaining authentication: AWS Signature v4, OAuth 1.0, NTLM, Hawk, JWT, client certificate
- [x] Insomnia, OpenCollection, Bruno, HAR and `.http`
- [x] WebSocket and server-sent events
- [x] gRPC, from `.proto` files or server reflection

On demand:

- [x] Preview of HTML, visualizer, `pm.vault` and `runRequest`
- [x] Checking a response against its OpenAPI schema

## Tests

- **Formats:** import, export and compare, for every reference file; property tests on variables and addresses; fuzzing of the readers.
- **Engine:** a service in `docker/compose.yml` that echoes requests, with redirects, slow and broken answers, compression, digest, OAuth,
  a private CA and client certificates; also reached only from inside SSH.
- **Linked folders:** changes from outside during an edit, a merge conflict, a deleted folder, links leading out; no secret in any file.
- **Scripts:** the same collections in Newman and in Portopus, comparing each test. Newman is a development tool and is not shipped.
- **Interface:** store and variable tests, smoke flows and the end-to-end run on Windows.
- **Targets**, to be recorded in [performance.md](performance.md): a collection with 5 thousand requests opens without blocking the
  interface; a 50 MB response does not freeze it; the installer has 27.7 MB, above the target of 20 MB, which was accepted.

## Risks

| Risk | Response |
|---|---|
| "Compatible with Postman" has no end | published table of what works, clear errors, comparison with Newman |
| QuickJS fails on some system | prototype in phase 0, engine behind a small trait, `boa` as fallback |
| Installer near its limit: 16.4 MB with notes | measure in phase 0; libraries compressed and loaded only when required |
| Our own HTTP code has faults | tests against a real service, `hyper` for the protocol itself, no protocol code of ours |
| Imported secrets end up in ordinary fields | detection on import, warning on export |
| A request changes production by accident | the marks are always visible, on the pane, the tab and the status bar; no confirmation, by decision |
| A secret is committed to git | values never written to a linked folder, checked by a test; literal tokens pointed out before moving a collection there |
| Large collections make sync slow | one record per request, large bodies as attachments, measure with 5 thousand |
| The Postman v3 format changes | schema version checked on import, one module per format |
| Scope grows towards a full platform | the out of scope list, and phase 4 by demand |

## Open questions

None. What is left is technical and is decided by the prototypes and ADRs of phase 0.
