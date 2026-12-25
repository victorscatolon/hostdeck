//! API client: saved records and what crosses the boundary with the UI.
//!
//! A value the user types into a secret field travels once, from the UI to the core, in `value`. On
//! saving, the core moves it to a `Secret` record, clears `value` and fills `secret_id`.
use crate::error::Error;
use crate::model::{CredentialRef, Environment};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use ts_rs::TS;

/// Fields of the original file that have no equivalent here, by format id ("postman2", "postman3",
/// "openapi"...). They are written back when exporting to the same format.
pub type ApiExtra = Map<String, Value>;

macro_rules! record {
    ($(#[$m:meta])* $name:ident { $($body:tt)* }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
        #[serde(rename_all = "camelCase", default)]
        #[ts(export)]
        pub struct $name { $($body)* }
    };
}
macro_rules! choice {
    ($(#[$m:meta])* $name:ident { $($body:tt)* }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub enum $name { $($body)* }
    };
}
macro_rules! message {
    ($(#[$m:meta])* $name:ident { $($body:tt)* }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Serialize, Deserialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($body)* }
    };
}

// ---------------------------------------------------------------------------------------------
// Saved records
// ---------------------------------------------------------------------------------------------

record! {
    /// Value of a secret kept in the vault, or plain text. Precedence: `credential`, `secret_id`,
    /// `value`.
    ApiValue {
        pub value: String,
        pub secret_id: Option<String>,
        pub credential: Option<CredentialRef>,
    }
}

impl ApiValue {
    pub fn plain(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            ..Self::default()
        }
    }
}

record! {
    ApiVariable {
        pub key: String,
        pub value: ApiValue,
        /// Kept in the vault, masked in the UI and left out of exports.
        pub secret: bool,
        pub enabled: bool,
        pub description: String,
    }
}

record! {
    /// Query parameter, path variable, header or URL-encoded field.
    ApiParam {
        pub key: String,
        pub value: String,
        pub enabled: bool,
        pub description: String,
    }
}

record! {
    /// Field of a multipart form. With `file`, `files` has local paths and `value` is unused.
    ApiFormField {
        pub key: String,
        pub value: String,
        pub file: bool,
        pub files: Vec<String>,
        pub content_type: Option<String>,
        pub enabled: bool,
        pub description: String,
    }
}

choice! {
    ApiBodyMode {
        #[default]
        None,
        Raw,
        UrlEncoded,
        FormData,
        File,
        Graphql,
    }
}

choice! {
    /// Highlighting, and the default `Content-Type` of a raw body.
    ApiLanguage {
        #[default]
        Text,
        Json,
        Xml,
        Html,
        Javascript,
    }
}

record! {
    /// Every mode keeps its content, so changing the mode loses nothing.
    ApiBody {
        pub mode: ApiBodyMode,
        pub raw: String,
        pub language: ApiLanguage,
        pub url_encoded: Vec<ApiParam>,
        pub form: Vec<ApiFormField>,
        pub file_path: Option<String>,
        pub graphql_query: String,
        pub graphql_variables: String,
        pub graphql_operation: String,
    }
}

choice! {
    ApiAuthKind {
        /// From the folder, then from the collection.
        #[default]
        Inherit,
        None,
        Basic,
        Bearer,
        ApiKey,
        Digest,
        Oauth1,
        Oauth2,
        AwsV4,
        Hawk,
        Ntlm,
        Jwt,
        /// Read from a file and not supported: kept in `extra`, and the request is not sent.
        Unsupported,
    }
}

record! {
    /// Parameters use the names of the Postman format ("username", "password", "token", "key",
    /// "value", "in", "accessTokenUrl"...). See [`secret_auth_param`].
    ApiAuth {
        pub kind: ApiAuthKind,
        pub params: BTreeMap<String, ApiValue>,
        #[ts(type = "Record<string, unknown>")]
        pub extra: ApiExtra,
    }
}

/// Parameters of an authentication that are secrets.
pub fn secret_auth_param(name: &str) -> bool {
    matches!(
        name,
        "password"
            | "token"
            | "value"
            | "clientSecret"
            | "accessToken"
            | "refreshToken"
            | "secretKey"
            | "sessionToken"
            | "authKey"
            | "consumerSecret"
            | "tokenSecret"
            | "privateKey"
            | "secret"
            | "passphrase"
            | "clientToken"
    )
}

record! {
    ApiScripts {
        pub pre_request: String,
        /// Runs after the response.
        pub test: String,
    }
}

choice! {
    ApiHttpVersion {
        #[default]
        Auto,
        Http1,
        Http2,
    }
}

record! {
    /// `None` inherits: request, folder, collection, default.
    ApiSettings {
        /// Default: true.
        pub follow_redirects: Option<bool>,
        /// Default: 10.
        pub max_redirects: Option<u32>,
        /// Keeps method and body in a 301, 302 or 303. Default: false.
        pub keep_method: Option<bool>,
        /// 0 has no limit. Default: 30 s.
        pub timeout_ms: Option<u32>,
        pub http_version: Option<ApiHttpVersion>,
        /// Sends and stores cookies. Default: true.
        pub cookies: Option<bool>,
        /// Percent-encodes what is not valid in the address. Default: true.
        pub encode_url: Option<bool>,
    }
}

record! {
    /// Client certificate, chosen by the server it is sent to.
    ApiClientCert {
        /// "api.example.com", "*.example.com" or with a port.
        pub host: String,
        /// PEM files on this computer; `pfx_path` replaces both.
        pub cert_path: Option<String>,
        pub key_path: Option<String>,
        pub pfx_path: Option<String>,
        pub passphrase: ApiValue,
    }
}

record! {
    /// Collection linked to a folder on disk: the files are the only source.
    ApiLink {
        pub path: String,
        /// Filled when the folder cannot be read.
        pub error: Option<Error>,
    }
}

record! {
    ApiCollection {
        pub id: String,
        pub name: String,
        /// Markdown.
        pub description: String,
        pub group_id: Option<String>,
        /// Order chosen by hand within the group. 0 is none: after the others, by name.
        pub sort: f64,
        pub color: Option<String>,
        pub favorite: bool,
        /// Production marks the whole collection, whatever the environment chosen.
        pub environment: Environment,
        /// SSH host requests go through.
        pub host_id: Option<String>,
        pub variables: Vec<ApiVariable>,
        pub auth: ApiAuth,
        pub scripts: ApiScripts,
        pub settings: ApiSettings,
        /// Proxy of its own ("http://…", "socks5://…"); empty uses the system's.
        pub proxy: String,
        /// Extra certificate authorities, PEM text.
        pub ca_certs: String,
        pub client_certs: Vec<ApiClientCert>,
        #[ts(type = "Record<string, unknown>")]
        pub extra: ApiExtra,
        /// Filled by the core, never saved.
        pub link: Option<ApiLink>,
    }
}

record! {
    ApiFolder {
        pub id: String,
        pub collection_id: String,
        pub parent_id: Option<String>,
        pub name: String,
        pub description: String,
        pub sort: f64,
        pub variables: Vec<ApiVariable>,
        pub auth: ApiAuth,
        pub scripts: ApiScripts,
        pub settings: ApiSettings,
        #[ts(type = "Record<string, unknown>")]
        pub extra: ApiExtra,
    }
}

choice! {
    ApiRequestKind {
        /// Also GraphQL and server-sent events.
        #[default]
        Http,
        WebSocket,
        Grpc,
    }
}

record! {
    ApiGrpc {
        /// "package.Service"
        pub service: String,
        pub method: String,
        /// Asks the server for its description. Otherwise, uses `proto_paths`.
        pub reflection: bool,
        pub proto_paths: Vec<String>,
        pub include_paths: Vec<String>,
        /// JSON. Several messages of a client stream are separate, consecutive objects.
        pub message: String,
        pub tls: bool,
    }
}

record! {
    ApiRequest {
        pub id: String,
        pub collection_id: String,
        pub folder_id: Option<String>,
        pub name: String,
        pub description: String,
        pub sort: f64,
        pub kind: ApiRequestKind,
        /// Any valid token; empty is GET.
        pub method: String,
        /// As typed: with variables, `:path` variables and without the query, which is in `query`.
        pub url: String,
        pub query: Vec<ApiParam>,
        pub path_vars: Vec<ApiParam>,
        pub headers: Vec<ApiParam>,
        pub body: ApiBody,
        pub auth: ApiAuth,
        pub scripts: ApiScripts,
        pub settings: ApiSettings,
        pub grpc: ApiGrpc,
        #[ts(type = "Record<string, unknown>")]
        pub extra: ApiExtra,
    }
}

record! {
    /// Saved response.
    ApiExample {
        pub id: String,
        pub collection_id: String,
        pub request_id: String,
        pub name: String,
        pub sort: f64,
        pub status: u16,
        pub status_text: String,
        pub headers: Vec<ApiParam>,
        pub body: String,
        pub language: ApiLanguage,
        #[ts(type = "Record<string, unknown>")]
        pub extra: ApiExtra,
    }
}

record! {
    ApiEnvironment {
        pub id: String,
        pub name: String,
        /// `None` is available to every collection.
        pub collection_id: Option<String>,
        /// The globals: a single record, with the id "globals", always in effect.
        pub global: bool,
        pub environment: Environment,
        pub color: Option<String>,
        pub sort: f64,
        pub variables: Vec<ApiVariable>,
        #[ts(type = "Record<string, unknown>")]
        pub extra: ApiExtra,
    }
}
pub const GLOBALS_ID: &str = "globals";

record! {
    /// Operation as an older specification gave it, because the user did not apply its change yet.
    ApiSpecLeft {
        /// `None`: a new operation that was not added.
        pub request: Option<ApiRequest>,
        /// Names of its folders, from the root.
        pub folder: Vec<String>,
    }
}

record! {
    /// Specification a collection was created from, to compare with a newer one.
    ApiSpec {
        /// Id of the collection.
        pub id: String,
        /// Where it was read from: path or address.
        pub source: String,
        pub text: String,
        /// Operation key ("GET /pets") to the id of the request created from it.
        pub operations: BTreeMap<String, String>,
        /// Changes not applied yet, by operation key of the newest specification.
        pub left: BTreeMap<String, ApiSpecLeft>,
    }
}

record! {
    /// What the files of a linked collection do not have. Used only by the core.
    ApiLinkLocal {
        /// Only its host, proxy, certificates, settings, colour, environment, favourite and order.
        pub collection: ApiCollection,
        /// Folder id to its settings.
        pub settings: BTreeMap<String, ApiSettings>,
        /// Path of a file or folder to the id of its record, when it is not the one made from the
        /// path.
        pub ids: BTreeMap<String, String>,
        /// Reference in the files to the value it stands for.
        pub secrets: BTreeMap<String, ApiValue>,
        /// Local files chosen on this computer. Another one named in the files of the collection is not
        /// sent.
        pub files: Vec<String>,
    }
}

record! {
    /// Local, never syncs. One per collection, with the id of the collection.
    ApiLocal {
        pub id: String,
        /// Active environment.
        pub environment_id: Option<String>,
        /// Values of this computer, which hide the shared ones: scope ("collection", "globals" or the
        /// id of an environment), then name.
        pub values: BTreeMap<String, BTreeMap<String, ApiValue>>,
        /// SHA-256 of the scripts the user allowed. `None`: not asked yet. Empty: refused.
        pub allowed_scripts: Option<String>,
        /// Folder of a linked collection, its name and its group.
        pub link_path: Option<String>,
        pub link_group_id: Option<String>,
        pub link: Option<ApiLinkLocal>,
        /// Request id to the unsaved edit.
        pub drafts: BTreeMap<String, ApiRequest>,
        /// Certificates approved by fingerprint: "address:port" to "SHA256:...".
        pub trusted_certs: BTreeMap<String, String>,
    }
}

// ---------------------------------------------------------------------------------------------
// Tree
// ---------------------------------------------------------------------------------------------

message! {
    /// What the tree shows, without bodies or scripts.
    ApiRequestMeta {
        pub id: String,
        pub folder_id: Option<String>,
        pub name: String,
        pub sort: f64,
        pub kind: ApiRequestKind,
        pub method: String,
        pub url: String,
        pub examples: u32,
        /// There is an unsaved edit.
        pub draft: bool,
    }
}

message! {
    ApiTree {
        pub folders: Vec<ApiFolder>,
        pub requests: Vec<ApiRequestMeta>,
        /// Files of a linked folder that could not be read.
        pub problems: Vec<ApiFileProblem>,
        pub scripts: ApiScriptAccess,
    }
}

message! {
    ApiFileProblem {
        /// Relative to the linked folder.
        pub path: String,
        pub message: String,
        pub line: Option<u32>,
    }
}

choice! {
    ApiScriptAccess {
        /// There are no scripts, or they were written here.
        #[default]
        Allowed,
        /// They came from outside, or changed there: ask before the first run.
        Ask,
        Refused,
    }
}

message! {
    /// `revision` identifies the content read, to detect a save over a change that was not seen.
    ApiRequestDoc {
        pub request: ApiRequest,
        pub revision: String,
        pub draft: Option<ApiRequest>,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type", content = "id")]
#[ts(export)]
pub enum ApiItemRef {
    Folder(String),
    Request(String),
}

message! {
    /// With both empty, reload everything.
    #[derive(Default)]
    ApiChanged {
        pub collections: Vec<String>,
        pub environments: bool,
    }
}

// ---------------------------------------------------------------------------------------------
// Sending
// ---------------------------------------------------------------------------------------------

message! {
    /// The request as it is on the screen, saved or not.
    ApiCall {
        pub request: ApiRequest,
        pub environment_id: Option<String>,
        /// Replaces the host of the collection. An empty text sends from this computer.
        pub host_id: Option<String>,
    }
}

choice! {
    ApiPhase {
        #[default]
        Preparing,
        PreRequest,
        /// Connecting to the SSH host.
        Tunnel,
        Dns,
        Connect,
        Tls,
        Waiting,
        Download,
        Tests,
    }
}

record! {
    /// Milliseconds of each step; `None` when it did not happen, as in a reused connection.
    ApiTimings {
        pub tunnel: Option<f64>,
        pub dns: Option<f64>,
        pub connect: Option<f64>,
        pub tls: Option<f64>,
        /// From the last byte sent to the first received.
        pub waiting: Option<f64>,
        pub download: Option<f64>,
        /// Without the scripts.
        pub total: f64,
    }
}

record! {
    ApiCertificate {
        pub subject: String,
        pub issuer: String,
        pub names: Vec<String>,
        /// Milliseconds since 1970.
        pub not_before: i64,
        pub not_after: i64,
        /// "SHA256:..."
        pub fingerprint: String,
    }
}

record! {
    ApiTls {
        pub protocol: String,
        pub cipher: String,
        /// The server's first.
        pub chain: Vec<ApiCertificate>,
        /// Accepted by the fingerprint the user approved.
        pub pinned: bool,
    }
}

record! {
    ApiHeader {
        pub name: String,
        pub value: String,
    }
}

record! {
    ApiCookie {
        pub name: String,
        pub value: String,
        pub domain: String,
        pub path: String,
        /// Milliseconds since 1970; `None` is a session cookie.
        pub expires: Option<i64>,
        pub secure: bool,
        pub http_only: bool,
        pub same_site: Option<String>,
        /// Without a `Domain` attribute: only sent to that exact host.
        pub host_only: bool,
    }
}

record! {
    ApiHop {
        pub method: String,
        pub url: String,
        pub status: u16,
        pub location: String,
    }
}

record! {
    /// What went on the wire, with the secrets replaced by `***`.
    ApiSent {
        pub method: String,
        pub url: String,
        pub headers: Vec<ApiHeader>,
        /// Only text, cut.
        pub body: Option<String>,
        pub body_size: u64,
    }
}

record! {
    ApiResponse {
        /// For the commands that read the body, kept in memory by the core.
        pub id: String,
        pub status: u16,
        pub status_text: String,
        /// "HTTP/1.1", "HTTP/2"
        pub protocol: String,
        pub url: String,
        pub headers: Vec<ApiHeader>,
        pub cookies: Vec<ApiCookie>,
        pub content_type: String,
        /// Decompressed.
        pub size: u64,
        /// On the wire.
        pub transferred: u64,
        /// Beginning of the body, if it is text. `text_truncated` says there is more.
        pub text: Option<String>,
        pub text_truncated: bool,
        /// The body went over the limit kept in memory and is incomplete.
        pub truncated: bool,
        pub language: ApiLanguage,
        pub remote_address: Option<String>,
        pub reused: bool,
        pub tls: Option<ApiTls>,
        pub timings: ApiTimings,
        pub redirects: Vec<ApiHop>,
    }
}

choice! {
    ApiTestStatus {
        #[default]
        Passed,
        Failed,
        Skipped,
    }
}

record! {
    ApiTest {
        pub name: String,
        pub status: ApiTestStatus,
        pub message: Option<String>,
    }
}

choice! {
    ApiLogLevel {
        Debug,
        #[default]
        Log,
        Info,
        Warn,
        Error,
    }
}

choice! {
    ApiScriptStage {
        #[default]
        PreRequest,
        Test,
    }
}

record! {
    ApiLog {
        pub level: ApiLogLevel,
        pub text: String,
        pub at: u64,
        /// Request made by the script, in place of a text.
        pub request: Option<ApiSent>,
        pub status: Option<u16>,
    }
}

record! {
    ApiScriptError {
        pub stage: ApiScriptStage,
        /// "collection", or the name of the folder or request.
        pub origin: String,
        pub message: String,
        /// From 1, in the script as the user wrote it.
        pub line: Option<u32>,
        pub column: Option<u32>,
    }
}

record! {
    ApiFailure {
        pub phase: ApiPhase,
        pub error: Option<Error>,
        /// Certificate that was refused, to approve by fingerprint.
        pub certificate: Option<ApiCertificate>,
        /// "address:port" it belongs to.
        pub address: Option<String>,
    }
}

record! {
    /// A send that failed on the network is still a result: it has logs and the request sent.
    ApiResult {
        pub sent: ApiSent,
        pub response: Option<ApiResponse>,
        pub failure: Option<ApiFailure>,
        pub tests: Vec<ApiTest>,
        pub logs: Vec<ApiLog>,
        pub script_errors: Vec<ApiScriptError>,
        /// The pre-request script asked not to send.
        pub skipped: bool,
        /// Scripts exist and did not run, for lack of permission.
        pub scripts_blocked: bool,
        /// `pm.visualizer` was used: `api_preview_open` shows it.
        pub visualizer: bool,
        /// Names of the variables without a value.
        pub unresolved: Vec<String>,
    }
}

// Lives only until it is sent to the UI.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum ApiSendEvent {
    Phase {
        phase: ApiPhase,
    },
    Progress {
        received: u64,
        total: Option<u64>,
    },
    /// The response is a stream of events: what arrives comes in `Event` until the end.
    Streaming {
        response: ApiResponse,
    },
    Event {
        event: ApiServerEvent,
    },
}

record! {
    /// Server-sent event.
    ApiServerEvent {
        pub at: u64,
        pub id: Option<String>,
        pub event: String,
        pub data: String,
    }
}

// Conversations: WebSocket and gRPC.

choice! {
    ApiDirection {
        #[default]
        Sent,
        Received,
    }
}

// Lives only until it is sent to the UI.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum ApiStreamEvent {
    /// `response` has the headers of the handshake.
    Open {
        response: ApiResponse,
    },
    Message {
        message: ApiStreamMessage,
    },
    /// WebSocket: close code. gRPC: status code, with 0 for success.
    Closed {
        code: u32,
        reason: String,
        headers: Vec<ApiHeader>,
    },
    Failed {
        failure: ApiFailure,
    },
}

record! {
    ApiStreamMessage {
        pub direction: ApiDirection,
        pub at: u64,
        /// JSON in gRPC. Binary goes as base64, with `binary`.
        pub data: String,
        pub binary: bool,
        pub size: u64,
    }
}

record! {
    ApiGrpcService {
        pub name: String,
        pub methods: Vec<ApiGrpcMethod>,
    }
}

record! {
    ApiGrpcMethod {
        pub name: String,
        pub client_streaming: bool,
        pub server_streaming: bool,
        /// Message with every field and a default value, JSON.
        pub template: String,
    }
}

// ---------------------------------------------------------------------------------------------
// Variables, history
// ---------------------------------------------------------------------------------------------

choice! {
    /// In order of precedence.
    ApiScope {
        /// Set by a script, for one send.
        Local,
        /// Row of the data file of a run.
        Data,
        Environment,
        Folder,
        #[default]
        Collection,
        Global,
    }
}

record! {
    /// For completion and the hover. A secret has no value.
    ApiVisibleVariable {
        pub key: String,
        pub value: String,
        pub secret: bool,
        pub scope: ApiScope,
        /// Name of the environment, folder or collection.
        pub origin: String,
        /// The value is the one of this computer.
        pub local: bool,
        /// Generated on sending, such as `$guid`.
        pub dynamic: bool,
    }
}

record! {
    ApiHistoryItem {
        pub id: String,
        pub collection_id: String,
        pub request_id: Option<String>,
        pub name: String,
        pub method: String,
        /// With the variables replaced; secrets as `***`.
        pub url: String,
        pub status: Option<u16>,
        pub error: Option<String>,
        pub elapsed_ms: u64,
        pub size: u64,
        pub at: u64,
        pub environment: String,
    }
}

record! {
    ApiHistoryEntry {
        pub item: ApiHistoryItem,
        /// As it was on the screen, with secret literals removed: sending again resolves them anew.
        pub request: ApiRequest,
        pub result: ApiResult,
    }
}

// ---------------------------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------------------------

choice! {
    ApiFormat {
        #[default]
        Postman21,
        Postman20,
        Postman3,
        PostmanEnvironment,
        PostmanGlobals,
        Openapi30,
        Openapi31,
        Openapi32,
        Swagger20,
        Curl,
        Har,
        Insomnia4,
        Insomnia5,
        OpenCollection,
        Bruno,
        HttpFile,
        /// These have only environments.
        Hoppscotch,
        ThunderClient,
        /// `http-client.env.json`, of the clients of JetBrains and VS Code.
        HttpEnvironment,
        Dotenv,
    }
}

choice! {
    ApiNoteLevel {
        #[default]
        Info,
        /// Something was converted with a loss.
        Lossy,
        /// Something was left out.
        Skipped,
    }
}

record! {
    /// What the user needs to know about a conversion. `code` is translated by the UI.
    ApiConversionNote {
        pub level: ApiNoteLevel,
        pub code: ApiNoteCode,
        /// Path in the tree: "Orders / Create".
        pub place: String,
        /// Name of the field, header, scheme... Never a secret.
        pub detail: String,
    }
}

choice! {
    ApiNoteCode {
        #[default]
        UnsupportedField,
        UnsupportedAuth,
        UnsupportedBody,
        UnsupportedRequest,
        /// Scripts of another program: kept as a comment, not run.
        ForeignScript,
        /// A file the request refers to has to be chosen again.
        LocalFile,
        /// The collection turns off the certificate check. Not brought in.
        TlsCheckOff,
        /// Looks like a token in an ordinary field.
        SecretInPlainField,
        ExternalRef,
        InferredSchema,
        BodyTooLarge,
        SecretLeftOut,
        DuplicateName,
        InvalidPart,
        Renamed,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type", content = "value")]
#[ts(export)]
pub enum ApiImportSource {
    /// Files, or one folder.
    Paths(Vec<String>),
    /// Pasted, such as a cURL command.
    Text(String),
    /// Address of a specification. Read by the core only on an explicit request.
    Url(String),
}

record! {
    ApiImportOptions {
        /// OpenAPI: a folder per tag; otherwise, per path.
        pub group_by_path: bool,
        /// Reads external `$ref`s, from files next to the document or the same address.
        pub external_refs: bool,
        /// Adds to an existing collection instead of creating one.
        pub collection_id: Option<String>,
        pub group_id: Option<String>,
        pub host_id: Option<String>,
    }
}

record! {
    ApiImportPreview {
        pub items: Vec<ApiImportItem>,
    }
}

record! {
    ApiImportItem {
        /// To choose what to import.
        pub id: String,
        pub format: ApiFormat,
        pub name: String,
        pub source: String,
        pub folders: u32,
        pub requests: u32,
        pub examples: u32,
        pub variables: u32,
        pub environments: u32,
        pub scripts: u32,
        pub secrets: u32,
        /// First requests, to recognise it: "GET /pets".
        pub sample: Vec<String>,
        pub notes: Vec<ApiConversionNote>,
        /// The file was recognised, but could not be read.
        pub error: Option<Error>,
    }
}

record! {
    ApiImportSummary {
        pub collection_ids: Vec<String>,
        pub environment_ids: Vec<String>,
        pub requests: u32,
        pub notes: Vec<ApiConversionNote>,
    }
}

record! {
    ApiExportOptions {
        pub format: ApiFormat,
        /// Environments to write next to it.
        pub environment_ids: Vec<String>,
        /// Writes the values of the secrets, in plain text.
        pub secrets: bool,
        pub examples: bool,
    }
}

record! {
    ApiExportSummary {
        pub files: Vec<String>,
        pub notes: Vec<ApiConversionNote>,
    }
}

choice! {
    ApiSpecChangeKind {
        #[default]
        Added,
        Changed,
        Removed,
    }
}

record! {
    ApiSpecChange {
        /// "GET /pets"
        pub operation: String,
        pub name: String,
        pub kind: ApiSpecChangeKind,
        pub request_id: Option<String>,
        /// Fields that differ: "query.limit", "body", "auth"...
        pub fields: Vec<String>,
        /// Fields the user also edited; they are kept unless this change is forced.
        pub edited: Vec<String>,
    }
}

record! {
    ApiSpecChoice {
        pub operation: String,
        /// Replaces the fields the user edited too.
        pub force: bool,
    }
}

// ---------------------------------------------------------------------------------------------
// Runner
// ---------------------------------------------------------------------------------------------

record! {
    ApiRunOptions {
        pub collection_id: String,
        /// Empty runs everything, in the order of the tree.
        pub items: Vec<ApiRunItem>,
        pub environment_id: Option<String>,
        pub host_id: Option<String>,
        pub iterations: u32,
        pub delay_ms: u32,
        pub stop_on_failure: bool,
        /// CSV or JSON with a row per iteration.
        pub data_path: Option<String>,
        /// Keeps the changes scripts make to variables.
        pub keep_variables: bool,
    }
}

record! {
    ApiRunItem {
        pub id: String,
        pub folder: bool,
    }
}

record! {
    ApiRunStep {
        pub iteration: u32,
        pub request_id: String,
        pub name: String,
        /// "Folder / Subfolder"
        pub folder: String,
        pub method: String,
        pub result: ApiResult,
    }
}

record! {
    ApiRunSummary {
        pub id: String,
        pub iterations: u32,
        pub requests: u32,
        /// Without a response, or with a script error.
        pub failed_requests: u32,
        pub passed: u32,
        pub failed: u32,
        pub skipped: u32,
        pub elapsed_ms: u64,
        pub average_ms: f64,
        pub cancelled: bool,
    }
}

// Lives only until it is sent to the UI.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum ApiRunEvent {
    /// `total` is unknown when a script can change the order.
    Started {
        total: u32,
        iterations: u32,
    },
    Running {
        iteration: u32,
        request_id: String,
        name: String,
    },
    Step {
        step: ApiRunStep,
    },
    Finished {
        summary: ApiRunSummary,
    },
}

choice! {
    ApiReportFormat {
        #[default]
        Json,
        Junit,
    }
}

message! {
    ApiSearchHit {
        pub collection_id: String,
        pub collection: String,
        /// "Folder / Subfolder"
        pub folder: String,
        pub request: ApiRequestMeta,
    }
}

record! {
    ApiScriptText {
        /// "Folder / Request"; empty in the collection.
        pub place: String,
        pub stage: ApiScriptStage,
        pub source: String,
    }
}

record! {
    ApiBodyText {
        pub text: String,
        pub language: ApiLanguage,
        /// Cut at the limit asked for.
        pub truncated: bool,
    }
}

record! {
    /// Language and library for "copy as code".
    ApiCodeTarget {
        /// "curl", "javascript-fetch"...
        pub id: String,
        pub name: String,
        /// CodeMirror language.
        pub language: String,
    }
}
