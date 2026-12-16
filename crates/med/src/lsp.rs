//! Language server management: which servers speak which language
//! (`lsp_config`), starting them on demand, document sync, and collected
//! diagnostics.
//!
//! A file can have several servers (tsserver and tailwind). Every one of
//! them is told of its text and gives diagnostics, code actions,
//! completions, hover and lenses; anything else asked about the file goes
//! to the first that says it can answer.

use crate::env::{EnvCell, ProjectEnv};
use crate::lsp_config::{self, ServerConfig};
use crate::lsp_watch::{self, Change, Watched};
use crate::syntax::LangInfo;
use futures::StreamExt;
use gpui::{AppContext as _, Context, EventEmitter, Subscription, Task};
use lsp_types as lsp;
use med_lsp::{Client, Incoming, RpcError};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// A server, by the name it is configured under.
pub type ServerName = Arc<str>;

pub fn path_to_uri(path: &Path) -> Option<lsp::Uri> {
    let mut out = String::from("file://");
    for byte in path.to_str()?.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out.parse().ok()
}

/// The file an address is of. What comes after the path, a place in the
/// file as `#L12` or a question, is no part of its name: a `#` or a `?`
/// of the name itself is written `%23` or `%3F`.
pub fn uri_to_path(uri: &lsp::Uri) -> Option<PathBuf> {
    let rest = uri.as_str().strip_prefix("file://")?;
    let rest = rest.split(['#', '?']).next()?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = rest
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

/// A message waiting for its server to finish initializing. The flag is
/// whether that server takes incremental changes.
type Queued = Box<dyn FnOnce(&Client, bool)>;

struct Server {
    client: Arc<Client>,
    /// What it was started with, and is to be told.
    config: ServerConfig,
    /// What it said it can do, once it is ready.
    caps: lsp::ServerCapabilities,
    ready: bool,
    incremental: bool,
    /// Messages held back until the server has been initialized.
    queued: Vec<Queued>,
    triggers: Vec<char>,
    /// The characters after which the server has a signature to show.
    signature_triggers: Vec<char>,
    /// The characters that are a reason to ask again once it is shown.
    signature_retriggers: Vec<char>,
    /// Whether the server says what it knows inline, as inlay hints.
    inlay_hints: bool,
    /// Whether it can say what a type is made from, and what is made
    /// from it. lsp-types does not keep that of what a server can do.
    type_hierarchy: bool,
    /// What it says it is, in small letters: `rust-analyzer`, `clangd`.
    says_it_is: Option<String>,
    /// What it says is wrong with it, when anything is
    /// (`experimental/serverStatus`).
    health: Option<String>,
    /// The characters after which it would set the text just typed
    /// right, when it does that.
    on_type: Vec<char>,
    /// What it can say of the tokens of a file, when it can tell them
    /// apart at all.
    semantic: Option<TokenCaps>,
    /// The files it asked to be told of when they change on disk.
    watched: Vec<Watched>,
    /// How it is asked for the diagnostics of a file, when it gives them
    /// only when asked.
    pull: Option<Pull>,
    status: Option<String>,
    _reader: Task<()>,
}

pub enum LspEvent {
    /// Diagnostics for this file changed.
    Diagnostics(PathBuf),
    /// A server wants files edited: what a command it was asked to run
    /// comes to.
    ApplyEdit(lsp::WorkspaceEdit),
    /// A server started, stopped, or reported progress.
    Status,
    /// A server has other inlay hints to give, for any of its files.
    InlayHintsRefresh,
    /// A server sees the tokens of its files otherwise now.
    SemanticTokensRefresh,
    /// A server has other lenses to give, for any of its files.
    CodeLensRefresh,
    /// A server has something to say to who is at the keys.
    Message(String),
    /// A server asks something of who is at the keys, and waits for one
    /// of its answers: see [`LspStore::reply`].
    Asked(Question),
    /// A server wants a file shown, at `selection` when it gives one, or
    /// with `external` something opened by another program.
    ShowDocument {
        uri: lsp::Uri,
        external: bool,
        selection: Option<lsp::Range>,
    },
}

/// What a server asks of who is at the keys (`window/showMessageRequest`),
/// until it is answered.
#[derive(Clone, Debug)]
pub struct Question {
    /// Which of the questions it is.
    pub id: u64,
    pub server: ServerName,
    pub message: String,
    /// The answers the server offers, as it sent them: the one chosen is
    /// sent back whole.
    actions: Vec<Value>,
    /// What the server calls its request.
    request: Value,
}

impl Question {
    /// What the answers on offer are called.
    pub fn answers(&self) -> impl Iterator<Item = &str> {
        let titles = self.actions.iter();
        titles.map(|action| action["title"].as_str().unwrap_or_default())
    }
}

/// A server that gives the diagnostics of a file when asked for them
/// (`textDocument/diagnostic`), not, or not only, by itself.
struct Pull {
    /// What it calls these diagnostics, to be told when they are asked for.
    identifier: Option<String>,
    /// Whether a change to one file may change what it says of another.
    inter_file: bool,
}

/// What a server said of a file when asked.
#[derive(Default)]
struct Pulled {
    /// What it calls that answer: told the next time, it can say that
    /// nothing changed.
    result_id: Option<String>,
    items: Vec<lsp::Diagnostic>,
    /// How many times in a row it said to ask again.
    again: u8,
    /// Waits for its answer. One asked again before that is taken back.
    _task: Option<Task<()>>,
}

/// How long the text is still before a server is asked for diagnostics.
const PULL_DELAY: Duration = Duration::from_millis(200);

/// How many times in a row a server that says to ask again is asked.
const PULL_RETRIES: u8 = 3;

/// The errors of a request for diagnostics that are no failure: the
/// server gave it up and says whether to ask again, it was taken back, or
/// the text changed under it.
const SERVER_CANCELLED: i64 = -32802;
const REQUEST_CANCELLED: i64 = -32800;
const CONTENT_MODIFIED: i64 = -32801;

/// How many lines of what the servers said are kept.
const LOG_LINES: usize = 2000;

/// How long changes on disk are gathered before servers are told of them.
const WATCH_DELAY: Duration = Duration::from_millis(100);

/// How long med waits, when it quits, for its servers to end as the
/// protocol says. GPUI gives less: what is left of them ends with med.
const QUIT_WAIT: Duration = Duration::from_secs(1);

pub struct LspStore {
    root: PathBuf,
    /// When false no server is ever started.
    enabled: bool,
    servers: HashMap<ServerName, Server>,
    /// Servers that crashed or failed to start; not retried.
    failed: HashSet<ServerName>,
    /// The environment servers are started in.
    env: Arc<EnvCell>,
    /// Files opened while the environment was still being worked out,
    /// with their language and latest text.
    waiting: HashMap<PathBuf, (&'static LangInfo, String)>,
    /// The servers of each open file, the one asked first first.
    docs: HashMap<PathBuf, Vec<ServerName>>,
    /// What each server said of each file, by itself.
    published: HashMap<PathBuf, Vec<(ServerName, Vec<lsp::Diagnostic>)>>,
    /// What each server said of each file when asked.
    pulled: HashMap<PathBuf, HashMap<ServerName, Pulled>>,
    /// What the servers asked and were not answered yet, the oldest first.
    questions: Vec<Question>,
    next_question: u64,
    /// The files to ask servers about once the text has been still.
    pull_due: HashSet<(PathBuf, ServerName)>,
    _pull_timer: Option<Task<()>>,
    /// All of those, file by file.
    diagnostics: HashMap<PathBuf, Vec<lsp::Diagnostic>>,
    /// What the servers said: their messages, and what they wrote to
    /// stderr, the oldest line first.
    log: VecDeque<String>,
    /// The watch on the project's files, once a server asked for one.
    watcher: Option<lsp_watch::Watcher>,
    _watch_task: Option<Task<()>>,
    /// Stops the servers when med quits, once one was started.
    _quit: Option<Subscription>,
}

/// Whether a server offers something it may also have turned off.
fn offers<T>(capability: &Option<lsp::OneOf<bool, T>>) -> bool {
    !matches!(capability, None | Some(lsp::OneOf::Left(false)))
}

fn has_code_actions(caps: &lsp::ServerCapabilities) -> bool {
    caps.code_action_provider
        .as_ref()
        .is_some_and(|c| !matches!(c, lsp::CodeActionProviderCapability::Simple(false)))
}

impl EventEmitter<LspEvent> for LspStore {}

/// Commands servers ask the client to run, which med runs itself.
pub const CLIENT_COMMANDS: &[&str] = &[
    "rust-analyzer.runSingle",
    "rust-analyzer.showReferences",
    "rust-analyzer.gotoLocation",
    "editor.action.showReferences",
];

fn client_capabilities() -> lsp::ClientCapabilities {
    serde_json::from_value(json!({
        "general": { "positionEncodings": ["utf-16"] },
        // The commands of lenses med runs itself; rust-analyzer offers
        // those lenses only to a client that says so.
        // And what rust-analyzer says is wrong with it is shown: it then
        // says so as its status, not as a message.
        "experimental": {
            "commands": { "commands": CLIENT_COMMANDS },
            "serverStatusNotification": true,
        },
        "window": {
            "workDoneProgress": true,
            // The answer chosen goes back as the server sent it.
            "showMessage": {
                "messageActionItem": { "additionalPropertiesSupport": true },
            },
            "showDocument": { "support": true },
        },
        "workspace": {
            "configuration": true,
            // Asked for by a server once it runs; see `lsp_watch.rs`.
            "didChangeWatchedFiles": {
                "dynamicRegistration": true,
                "relativePatternSupport": true,
            },
            "workspaceFolders": true,
            "applyEdit": true,
            // An edit may make files and move them, between its changes
            // to text, and stops at the first of those that cannot be
            // done. It may not delete files.
            "workspaceEdit": {
                "documentChanges": true,
                "resourceOperations": ["create", "rename"],
                "failureHandling": "abort",
            },
            // Told of a file or a directory moved in med: before, to say
            // what else is to change, and after.
            "fileOperations": { "willRename": true, "didRename": true },
            "inlayHint": { "refreshSupport": true },
            "semanticTokens": { "refreshSupport": true },
            "codeLens": { "refreshSupport": true },
            // As lsp-types has it; the protocol's name for it is put in
            // beside it when `initialize` is sent.
            "diagnostic": { "refreshSupport": true },
            "symbol": {},
        },
        "textDocument": text_document_capabilities(),
    }))
    .unwrap_or_default()
}

/// What med can do with the text of a file. Apart from the rest, as all
/// of it at once is more than `json!` takes.
fn text_document_capabilities() -> Value {
    json!({
        // Asked first what would be renamed, to start from its name.
        // A server that only says to go on means the word there.
        "rename": { "prepareSupport": true, "prepareSupportDefaultBehavior": 1 },
        "formatting": {},
        // A part of a file, when text is selected.
        "rangeFormatting": {},
        // What was just typed, set right by its server.
        "onTypeFormatting": {},
        // What is around a place, each part in the next, to select.
        "selectionRange": {},
        "typeHierarchy": {},
        "documentLink": { "tooltipSupport": false },
        // Whole lines are folded, never a part of one.
        "foldingRange": { "lineFoldingOnly": true },
        "colorProvider": {},
        "linkedEditingRange": {},
        // A hint may come without these, which are asked for when
        // they are wanted: what it would write into the text, and
        // the places its parts name.
        "inlayHint": {
            "resolveSupport": { "properties": ["textEdits", "label.location"] },
        },
        "codeAction": {
            "codeActionLiteralSupport": {
                "codeActionKind": { "valueSet": [
                    "", "quickfix", "refactor", "refactor.extract",
                    "refactor.inline", "refactor.rewrite", "source",
                    "source.organizeImports", "source.fixAll",
                ] },
            },
            "isPreferredSupport": true,
            // An action may come without its edit, which is asked for
            // when the action is chosen, with what the server put in
            // the action to know it by.
            "dataSupport": true,
            "resolveSupport": { "properties": ["edit"] },
        },
        "signatureHelp": {
            "signatureInformation": {
                "documentationFormat": ["plaintext", "markdown"],
                "parameterInformation": { "labelOffsetSupport": true },
                "activeParameterSupport": true,
            },
            // Told why it is asked, and what it said last.
            "contextSupport": true,
        },
        "synchronization": { "didSave": true },
        // Diagnostics a server gives when asked. What it would say of
        // other files in the same answer is not taken.
        "diagnostic": {
            "dynamicRegistration": false,
            "relatedDocumentSupport": false,
        },
        "publishDiagnostics": {
            "relatedInformation": true,
            "tagSupport": { "valueSet": [1, 2] },
            "codeDescriptionSupport": true,
            "dataSupport": true,
        },
        "hover": { "contentFormat": ["markdown", "plaintext"] },
        "definition": { "linkSupport": false },
        "declaration": { "linkSupport": false },
        "typeDefinition": { "linkSupport": false },
        "implementation": { "linkSupport": false },
        "references": {},
        "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
        "documentHighlight": {},
        "callHierarchy": {},
        "codeLens": {},
        "semanticTokens": {
            "requests": { "full": { "delta": true }, "range": true },
            "tokenTypes": [
                "namespace", "type", "class", "enum", "interface", "struct",
                "typeParameter", "parameter", "variable", "property",
                "enumMember", "event", "function", "method", "macro",
                "keyword", "modifier", "comment", "string", "number",
                "regexp", "operator", "decorator", "label",
            ],
            "tokenModifiers": [
                "declaration", "definition", "readonly", "static",
                "deprecated", "abstract", "async", "modification",
                "documentation", "defaultLibrary",
            ],
            "formats": ["relative"],
            "overlappingTokenSupport": false,
            "multilineTokenSupport": false,
            "augmentsSyntaxTokens": true,
        },
        "completion": {
            "contextSupport": true,
            "completionItem": {
                "snippetSupport": true,
                "documentationFormat": ["plaintext", "markdown"],
                "insertReplaceSupport": false,
                "labelDetailsSupport": true,
                // Asked for when an item is put in: what else goes
                // with it, as the import of what it names; and when
                // it is the one chosen in the list: what it says of
                // itself at length, shown beside the list.
                "resolveSupport": {
                    "properties": ["additionalTextEdits", "documentation"],
                },
                // One that is no longer to be used is struck through.
                "deprecatedSupport": true,
                "tagSupport": { "valueSet": [1] },
            },
        },
    })
}

impl LspStore {
    /// Servers start in med's own environment.
    pub fn new(root: PathBuf, enabled: bool) -> Self {
        Self::with_env(root, enabled, EnvCell::ready(ProjectEnv::inherited()))
    }

    /// Servers start in `env`, and files opened before it is there wait.
    pub fn with_env(root: PathBuf, enabled: bool, env: Arc<EnvCell>) -> Self {
        Self {
            root,
            enabled,
            servers: HashMap::new(),
            failed: HashSet::new(),
            env,
            waiting: HashMap::new(),
            docs: HashMap::new(),
            published: HashMap::new(),
            pulled: HashMap::new(),
            questions: Vec::new(),
            next_question: 0,
            pull_due: HashSet::new(),
            _pull_timer: None,
            diagnostics: HashMap::new(),
            log: VecDeque::new(),
            watcher: None,
            _watch_task: None,
            _quit: None,
        }
    }

    /// Keep what a server said, a line of the log for each line of it.
    fn log(&mut self, server: &str, kind: &str, text: &str) {
        for line in text.lines() {
            if self.log.len() == LOG_LINES {
                self.log.pop_front();
            }
            self.log.push_back(format!("{server} [{kind}] {line}"));
        }
    }

    /// What the servers said since med started: what they asked to have
    /// shown or logged, and what they wrote to stderr.
    pub fn log_text(&self) -> String {
        let mut text = String::new();
        for line in &self.log {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// The environment is there: open the files that waited for it.
    pub fn env_ready(&mut self, cx: &mut Context<Self>) {
        for (path, (lang, text)) in std::mem::take(&mut self.waiting) {
            self.open(&path, lang, text, cx);
        }
        cx.emit(LspEvent::Status);
    }

    /// Stop every server and forget which failed, as when the environment
    /// changes; the files are to be opened again.
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        self.servers.clear();
        self.failed.clear();
        self.docs.clear();
        self.waiting.clear();
        self.published.clear();
        self.pulled.clear();
        self.pull_due.clear();
        self.questions.clear();
        for (path, _) in std::mem::take(&mut self.diagnostics) {
            cx.emit(LspEvent::Diagnostics(path));
        }
        cx.emit(LspEvent::Status);
    }

    fn start(&mut self, env: &ProjectEnv, config: ServerConfig, cx: &mut Context<Self>) -> bool {
        let program: ServerName = config.name.clone();
        let mut command = env.command(&config.command);
        command.args(&config.args).current_dir(&self.root);
        let (client, mut incoming) = match Client::spawn_command(&program, command) {
            Ok(started) => started,
            Err(error) => {
                self.log(&program, "med", &format!("cannot be started: {error}"));
                self.failed.insert(program);
                return false;
            }
        };
        // Servers are told to end before med does.
        if self._quit.is_none() {
            self._quit = Some(cx.on_app_quit(|this, cx| {
                this.servers.clear();
                cx.background_spawn(async {
                    med_lsp::wait_for_stops(QUIT_WAIT);
                })
            }));
        }
        let client = Arc::new(client);
        let root_uri = path_to_uri(&self.root);
        let folder_name = self
            .root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        #[allow(deprecated)]
        let params = lsp::InitializeParams {
            process_id: Some(std::process::id()),
            root_uri: root_uri.clone(),
            capabilities: client_capabilities(),
            workspace_folders: root_uri.map(|uri| {
                vec![lsp::WorkspaceFolder {
                    uri,
                    name: folder_name,
                }]
            }),
            client_info: Some(lsp::ClientInfo {
                name: "med".into(),
                version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            initialization_options: config.init_options.clone(),
            ..Default::default()
        };
        // Sent as it is, and so never taken back: nothing else may be
        // sent before its answer. The protocol calls `diagnostics` what
        // lsp-types calls `diagnostic`, and a server reads the one or the
        // other: both are there.
        let init = serde_json::to_value(params).map(|mut params| {
            params["capabilities"]["workspace"]["diagnostics"] = json!({ "refreshSupport": true });
            client.request_raw("initialize", params)
        });
        let name = program.clone();
        let reader = cx.spawn(async move |this, cx| {
            let program = name;
            let result: anyhow::Result<(lsp::InitializeResult, bool)> = async {
                let answer = init?.await;
                let answer = answer.map_err(|_| anyhow::anyhow!("language server exited"))??;
                let types = &answer["capabilities"]["typeHierarchyProvider"];
                let types = !matches!(types, Value::Null | Value::Bool(false));
                Ok((serde_json::from_value(answer)?, types))
            }
            .await;
            if let Err(error) = &result {
                eprintln!("med: {program} failed to initialize: {error:#}");
            }
            let ok = this
                .update(cx, |this, cx| {
                    if let Err(error) = &result {
                        this.log(&program, "med", &format!("failed to initialize: {error:#}"));
                    }
                    this.on_initialized(&program, result.ok(), cx)
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
            while let Some(message) = incoming.next().await {
                let exited = matches!(message, Incoming::Exited);
                if this
                    .update(cx, |this, cx| this.on_incoming(&program, message, cx))
                    .is_err()
                    || exited
                {
                    break;
                }
            }
        });
        self.servers.insert(
            program,
            Server {
                client,
                config,
                caps: lsp::ServerCapabilities::default(),
                ready: false,
                incremental: false,
                queued: Vec::new(),
                triggers: Vec::new(),
                signature_triggers: Vec::new(),
                signature_retriggers: Vec::new(),
                inlay_hints: false,
                type_hierarchy: false,
                says_it_is: None,
                health: None,
                on_type: Vec::new(),
                semantic: None,
                watched: Vec::new(),
                pull: None,
                status: Some("starting".into()),
                _reader: reader,
            },
        );
        cx.emit(LspEvent::Status);
        true
    }

    fn on_initialized(
        &mut self,
        program: &str,
        result: Option<(lsp::InitializeResult, bool)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((result, type_hierarchy)) = result else {
            self.servers.remove(program);
            self.failed.insert(program.into());
            cx.emit(LspEvent::Status);
            return false;
        };
        let Some(server) = self.servers.get_mut(program) else {
            return false;
        };
        let caps = &result.capabilities;
        let change = match &caps.text_document_sync {
            Some(lsp::TextDocumentSyncCapability::Kind(kind)) => Some(*kind),
            Some(lsp::TextDocumentSyncCapability::Options(options)) => options.change,
            None => None,
        };
        server.incremental = change == Some(lsp::TextDocumentSyncKind::INCREMENTAL);
        server.triggers = caps
            .completion_provider
            .as_ref()
            .and_then(|c| c.trigger_characters.as_ref())
            .map(|chars| chars.iter().filter_map(|s| s.chars().next()).collect())
            .unwrap_or_default();
        server.signature_triggers = caps
            .signature_help_provider
            .as_ref()
            .and_then(|c| c.trigger_characters.as_ref())
            .map(|chars| chars.iter().filter_map(|s| s.chars().next()).collect())
            .unwrap_or_default();
        server.signature_retriggers = caps
            .signature_help_provider
            .as_ref()
            .and_then(|c| c.retrigger_characters.as_ref())
            .map(|chars| chars.iter().filter_map(|s| s.chars().next()).collect())
            .unwrap_or_default();
        server.inlay_hints = offers(&caps.inlay_hint_provider);
        server.type_hierarchy = type_hierarchy;
        server.says_it_is = result
            .server_info
            .as_ref()
            .map(|info| info.name.to_lowercase());
        server.on_type = caps
            .document_on_type_formatting_provider
            .as_ref()
            .map(|options| {
                let more = options.more_trigger_character.iter().flatten();
                std::iter::once(&options.first_trigger_character)
                    .chain(more)
                    .filter_map(|s| s.chars().next())
                    .collect()
            })
            .unwrap_or_default();
        server.semantic = semantic_caps(caps);
        server.pull = caps.diagnostic_provider.as_ref().map(|provider| {
            let options = match provider {
                lsp::DiagnosticServerCapabilities::Options(options) => options,
                lsp::DiagnosticServerCapabilities::RegistrationOptions(options) => {
                    &options.diagnostic_options
                }
            };
            Pull {
                identifier: options.identifier.clone(),
                inter_file: options.inter_file_dependencies,
            }
        });
        server.caps = result.capabilities;
        server.ready = true;
        server.status = None;
        server
            .client
            .notify::<lsp::notification::Initialized>(lsp::InitializedParams {});
        // As well as answering for them, as lspconfig does: some servers
        // only read what they are sent.
        if server
            .config
            .settings
            .as_object()
            .is_some_and(|s| !s.is_empty())
        {
            server
                .client
                .notify::<lsp::notification::DidChangeConfiguration>(
                    lsp::DidChangeConfigurationParams {
                        settings: server.config.settings.clone(),
                    },
                );
        }
        for message in std::mem::take(&mut server.queued) {
            message(&server.client, server.incremental);
        }
        // It knows its files now, and can be asked what it says of them.
        if server.pull.is_some() {
            let due = self.docs_of(program);
            self.pull_soon(due, cx);
        }
        cx.emit(LspEvent::Status);
        true
    }

    fn on_incoming(&mut self, program: &str, message: Incoming, cx: &mut Context<Self>) {
        match message {
            Incoming::Notification { method, params } => match method.as_str() {
                "textDocument/publishDiagnostics" => {
                    let Ok(params) =
                        serde_json::from_value::<lsp::PublishDiagnosticsParams>(params)
                    else {
                        return;
                    };
                    if let Some(path) = uri_to_path(&params.uri) {
                        self.publish(program, path.clone(), params.diagnostics);
                        cx.emit(LspEvent::Diagnostics(path));
                    }
                }
                "$/progress" => {
                    let value = &params["value"];
                    let status = match value["kind"].as_str() {
                        Some("end") | None => None,
                        Some(_) => {
                            let mut text = value["title"].as_str().unwrap_or_default().to_string();
                            if let Some(message) = value["message"].as_str() {
                                if !text.is_empty() {
                                    text.push(' ');
                                }
                                text.push_str(message);
                            }
                            if let Some(percent) = value["percentage"].as_u64() {
                                text.push_str(&format!(" {percent}%"));
                            }
                            Some(text)
                        }
                    };
                    if let Some(server) = self.servers.get_mut(program) {
                        // `report` messages often omit the title; keep the
                        // previous text rather than flashing an empty one.
                        if status.as_deref() != Some("") {
                            server.status = status;
                            cx.emit(LspEvent::Status);
                        }
                    }
                }
                // How rust-analyzer is: what is wrong, when anything is,
                // stays in the status line until it is right again, and
                // is logged. An error is shown as a message too.
                "experimental/serverStatus" => {
                    let health = params["health"].as_str().unwrap_or("ok");
                    let message = params["message"].as_str().map(str::trim);
                    let message = message.filter(|message| !message.is_empty());
                    let wrong = (health != "ok").then(|| message.unwrap_or(health).to_string());
                    let Some(server) = self.servers.get_mut(program) else {
                        return;
                    };
                    if server.health == wrong {
                        return;
                    }
                    server.health = wrong.clone();
                    if let Some(wrong) = wrong {
                        self.log(program, health, &wrong);
                        if health == "error" {
                            let line = wrong.lines().next().unwrap_or_default();
                            cx.emit(LspEvent::Message(format!("{program}: {line}")));
                        }
                    }
                    cx.emit(LspEvent::Status);
                }
                // Logged, and shown too unless it is only for the log.
                "window/showMessage" => self.said(program, &params, true, cx),
                "window/logMessage" => self.said(program, &params, false, cx),
                // It waits no more for an answer to what it asked.
                "$/cancelRequest" => {
                    let asked = |q: &Question| &*q.server == program && q.request == params["id"];
                    self.questions.retain(|question| !asked(question));
                }
                _ => {}
            },
            Incoming::Request { id, method, params } => {
                if !self.servers.contains_key(program) {
                    return;
                }
                // Answered once one of its answers is chosen.
                if method == "window/showMessageRequest" && self.ask(program, &id, &params, cx) {
                    return;
                }
                let result = self.answer(program, &method, params, cx);
                if let Some(server) = self.servers.get(program) {
                    server.client.respond(id, result);
                }
            }
            Incoming::Stderr(line) => self.log(program, "stderr", &line),
            Incoming::Exited => {
                self.log(program, "med", "ended by itself, and is not started again");
                self.servers.remove(program);
                self.questions
                    .retain(|question| &*question.server != program);
                self.failed.insert(program.into());
                cx.emit(LspEvent::Status);
            }
        }
    }

    /// A server's message (`window/showMessage`, `window/logMessage`):
    /// kept in the log, and shown when `show` and it is not, by its type,
    /// one for the log only.
    fn said(&mut self, program: &str, params: &Value, show: bool, cx: &mut Context<Self>) {
        let Some(message) = params["message"].as_str() else {
            return;
        };
        let (kind, shown) = match params["type"].as_u64() {
            Some(1) => ("error", true),
            Some(2) => ("warning", true),
            Some(3) => ("info", true),
            Some(5) => ("debug", false),
            _ => ("log", false),
        };
        self.log(program, kind, message);
        if show && shown {
            let line = message.lines().next().unwrap_or_default();
            cx.emit(LspEvent::Message(format!("{program}: {line}")));
        }
    }

    /// Keep what a server asks of who is at the keys
    /// (`window/showMessageRequest`) until one of its answers is chosen.
    /// False if it offers no answers: there is nothing to wait for.
    pub(crate) fn ask(
        &mut self,
        program: &str,
        request: &Value,
        params: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let titled = |action: &&Value| action["title"].is_string();
        let actions = params["actions"].as_array().into_iter().flatten();
        let actions: Vec<Value> = actions.filter(titled).cloned().collect();
        let (Some(message), false) = (params["message"].as_str(), actions.is_empty()) else {
            return false;
        };
        self.said(program, params, false, cx);
        let question = Question {
            id: self.next_question,
            server: program.into(),
            message: message.to_string(),
            actions,
            request: request.clone(),
        };
        self.next_question += 1;
        let offered: Vec<&str> = question.answers().collect();
        self.log(program, "med", &format!("asks: {}", offered.join(", ")));
        self.questions.push(question.clone());
        // One at a time: the next is shown when this one is answered.
        if self.questions.len() == 1 {
            cx.emit(LspEvent::Asked(question));
        }
        true
    }

    /// What the servers asked and were not answered yet, the oldest first.
    pub fn questions(&self) -> &[Question] {
        &self.questions
    }

    /// Answer what a server asked with one of the answers it offered, or
    /// with `None`: none of them. False if nothing waits for the answer
    /// any more.
    pub fn reply(&mut self, question: u64, answer: Option<usize>, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.questions.iter().position(|q| q.id == question) else {
            return false;
        };
        let question = self.questions.remove(at);
        let chosen = answer.and_then(|answer| question.actions.get(answer));
        let said = match chosen.and_then(|action| action["title"].as_str()) {
            Some(title) => format!("answered: {title}"),
            None => "answered: none of what it offered".to_string(),
        };
        self.log(&question.server, "med", &said);
        if let Some(server) = self.servers.get(&question.server) {
            let chosen = chosen.cloned().unwrap_or(Value::Null);
            server.client.respond(question.request, Ok(chosen));
        }
        if let Some(next) = self.questions.first() {
            cx.emit(LspEvent::Asked(next.clone()));
        }
        true
    }

    /// The answer to what a server asked of med.
    fn answer(
        &mut self,
        program: &str,
        method: &str,
        params: Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, RpcError> {
        match method {
            "workspace/configuration" => {
                let settings = self.servers.get(program).map(|s| &s.config.settings);
                Ok(configuration(settings.unwrap_or(&Value::Null), &params))
            }
            "window/workDoneProgress/create" => Ok(Value::Null),
            "client/registerCapability" => {
                let registrations = serde_json::from_value::<lsp::RegistrationParams>(params)
                    .map(|params| params.registrations)
                    .unwrap_or_default();
                self.register(program, registrations, cx)
            }
            "client/unregisterCapability" => {
                let gone = serde_json::from_value::<lsp::UnregistrationParams>(params)
                    .map(|params| params.unregisterations)
                    .unwrap_or_default();
                if let Some(server) = self.servers.get_mut(program) {
                    server
                        .watched
                        .retain(|watched| !gone.iter().any(|g| g.id == watched.id));
                }
                Ok(Value::Null)
            }
            "workspace/applyEdit" => {
                let params = serde_json::from_value::<lsp::ApplyWorkspaceEditParams>(params);
                let applied = params.is_ok();
                if let Ok(params) = params {
                    cx.emit(LspEvent::ApplyEdit(params.edit));
                }
                Ok(json!({ "applied": applied }))
            }
            "workspace/inlayHint/refresh" => {
                cx.emit(LspEvent::InlayHintsRefresh);
                Ok(Value::Null)
            }
            "workspace/semanticTokens/refresh" => {
                cx.emit(LspEvent::SemanticTokensRefresh);
                Ok(Value::Null)
            }
            "workspace/codeLens/refresh" => {
                cx.emit(LspEvent::CodeLensRefresh);
                Ok(Value::Null)
            }
            // What it said of its files when asked may be otherwise now.
            "workspace/diagnostic/refresh" => {
                let due = self.docs_of(program);
                self.pull_soon(due, cx);
                Ok(Value::Null)
            }
            "workspace/workspaceFolders" => Ok(json!([{
                "uri": path_to_uri(&self.root).map(|u| u.as_str().to_string()),
                "name": self.root.file_name().map(|n| n.to_string_lossy().into_owned()),
            }])),
            // One with no answers to choose from (see `ask` for the
            // others): it is only shown.
            "window/showMessageRequest" => {
                self.said(program, &params, true, cx);
                Ok(Value::Null)
            }
            "window/showDocument" => {
                let Ok(params) = serde_json::from_value::<lsp::ShowDocumentParams>(params) else {
                    return Ok(json!({ "success": false }));
                };
                let external = params.external == Some(true);
                let success = shows(&params.uri, external);
                if success {
                    cx.emit(LspEvent::ShowDocument {
                        uri: params.uri,
                        external,
                        selection: params.selection,
                    });
                }
                Ok(json!({ "success": success }))
            }
            _ => Err(RpcError::new(
                -32601,
                format!("unsupported request {method}"),
            )),
        }
    }

    /// What a server asks to do from now on. Of that, med knows the files
    /// to tell it of when they change on disk; the rest is taken as said.
    fn register(
        &mut self,
        program: &str,
        registrations: Vec<lsp::Registration>,
        cx: &mut Context<Self>,
    ) -> Result<Value, RpcError> {
        for registration in registrations {
            if registration.method != "workspace/didChangeWatchedFiles" {
                continue;
            }
            let options = registration.register_options.and_then(|options| {
                serde_json::from_value::<lsp::DidChangeWatchedFilesRegistrationOptions>(options)
                    .ok()
            });
            let Some(options) = options else {
                continue;
            };
            if let Err(problem) = self.watch_files(cx) {
                let message = format!("cannot watch {}: {problem}", self.root.display());
                self.log(program, "med", &message);
                return Err(RpcError::new(-32603, message));
            }
            if let Some(server) = self.servers.get_mut(program) {
                server.watched.retain(|w| w.id != registration.id);
                server.watched.push(Watched::new(registration.id, options));
            }
        }
        Ok(Value::Null)
    }

    /// Start to watch the project's files, if that is not done yet.
    fn watch_files(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.watcher.is_some() {
            return Ok(());
        }
        let (watcher, mut changes) = lsp_watch::watch(&self.root)?;
        self.watcher = Some(watcher);
        self._watch_task = Some(cx.spawn(async move |this, cx| {
            while let Some(first) = changes.next().await {
                // What else happens in a moment goes with it.
                cx.background_executor().timer(WATCH_DELAY).await;
                let mut batch = vec![first];
                while let Ok(more) = changes.try_recv() {
                    batch.push(more);
                }
                if this
                    .update(cx, |this, _| this.files_changed(batch))
                    .is_err()
                {
                    break;
                }
            }
        }));
        Ok(())
    }

    /// Files changed on disk: each server that asked is told of the ones
    /// it asked about, once for a file, in the order they changed first.
    pub fn files_changed(&mut self, changes: Vec<(PathBuf, Change)>) {
        let mut files: Vec<(PathBuf, Change)> = Vec::new();
        let mut places: HashMap<PathBuf, usize> = HashMap::new();
        for (path, change) in changes {
            match places.get(&path) {
                Some(&at) => files[at].1 = files[at].1.then(change),
                None => {
                    places.insert(path.clone(), files.len());
                    files.push((path, change));
                }
            }
        }
        for server in self.servers.values() {
            if !server.ready || server.watched.is_empty() {
                continue;
            }
            let changes: Vec<lsp::FileEvent> = files
                .iter()
                .filter(|(path, change)| {
                    let wants = |w: &Watched| w.wants(&self.root, path, *change);
                    server.watched.iter().any(wants)
                })
                .filter_map(|(path, change)| {
                    Some(lsp::FileEvent {
                        uri: path_to_uri(path)?,
                        typ: change.file_change_type(),
                    })
                })
                .collect();
            if !changes.is_empty() {
                server
                    .client
                    .notify::<lsp::notification::DidChangeWatchedFiles>(
                        lsp::DidChangeWatchedFilesParams { changes },
                    );
            }
        }
    }

    /// The servers of `path` that are ready, the one asked first first.
    fn ready_servers<'a>(&'a self, path: &Path) -> impl Iterator<Item = &'a Server> + 'a {
        self.docs
            .get(path)
            .into_iter()
            .flatten()
            .filter_map(|name| self.servers.get(name))
            .filter(|server| server.ready)
    }

    /// Whether every server of `path` that is running is ready.
    fn all_ready(&self, path: &Path) -> bool {
        self.docs
            .get(path)
            .into_iter()
            .flatten()
            .filter_map(|name| self.servers.get(name))
            .all(|server| server.ready)
    }

    /// The first ready server of `path` that says it can do what `can`
    /// asks. Failing that, once all are ready, the first, which may know
    /// more than it said; while one is starting it may be the one to ask.
    fn ready_server(
        &self,
        path: &Path,
        can: impl Fn(&lsp::ServerCapabilities) -> bool,
    ) -> Option<&Server> {
        self.ready_servers(path)
            .find(|server| can(&server.caps))
            .or_else(|| {
                self.all_ready(path)
                    .then(|| self.ready_servers(path).next())
                    .flatten()
            })
    }

    /// Every ready server of `path` that says it can do what `can` asks,
    /// the one asked first first. Failing that, once all are ready, the
    /// first, as with [`Self::ready_server`].
    fn offering_servers(
        &self,
        path: &Path,
        can: impl Fn(&lsp::ServerCapabilities) -> bool,
    ) -> Vec<&Server> {
        let mut servers: Vec<&Server> = self
            .ready_servers(path)
            .filter(|server| can(&server.caps))
            .collect();
        if servers.is_empty() && self.all_ready(path) {
            servers.extend(self.ready_servers(path).next());
        }
        servers
    }

    /// Send to one server now, or once it is initialized.
    fn send_to(&mut self, name: &str, message: Queued) {
        let Some(server) = self.servers.get_mut(name) else {
            return;
        };
        if server.ready {
            message(&server.client, server.incremental);
        } else {
            server.queued.push(message);
        }
    }

    /// Send to every server of the document, each its own message.
    fn send(&mut self, path: &Path, message: impl Fn() -> Queued) {
        for name in self.docs.get(path).cloned().unwrap_or_default() {
            self.send_to(&name, message());
        }
    }

    /// As if a server said this of a file.
    #[cfg(test)]
    pub(crate) fn say_diagnostics(
        &mut self,
        path: &Path,
        diagnostics: Vec<lsp::Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        self.publish("test", path.to_path_buf(), diagnostics);
        cx.emit(LspEvent::Diagnostics(path.to_path_buf()));
    }

    /// What a server said of a file, in place of what it said before.
    fn publish(&mut self, server: &str, path: PathBuf, diagnostics: Vec<lsp::Diagnostic>) {
        let published = self.published.entry(path.clone()).or_default();
        match published.iter_mut().find(|(name, _)| &**name == server) {
            Some((_, known)) => *known = diagnostics,
            None => published.push((server.into(), diagnostics)),
        }
        self.merge(&path);
    }

    /// Work out all that is said of a file: what each server said by
    /// itself, and then what each said when asked, the servers in the
    /// order they are asked in.
    fn merge(&mut self, path: &Path) {
        let pushed = self.published.get(path).into_iter().flatten();
        let mut all: Vec<lsp::Diagnostic> = pushed.flat_map(|(_, d)| d.iter().cloned()).collect();
        if let Some(pulled) = self.pulled.get(path) {
            for name in self.docs.get(path).into_iter().flatten() {
                all.extend(
                    pulled
                        .get(name)
                        .into_iter()
                        .flat_map(|p| p.items.iter().cloned()),
                );
            }
        }
        self.diagnostics.insert(path.to_path_buf(), all);
    }

    /// What one server said of a file, by itself and when asked.
    fn said_by<'a>(
        &'a self,
        path: &Path,
        server: &'a str,
    ) -> impl Iterator<Item = &'a lsp::Diagnostic> + 'a {
        let pushed = self.published.get(path).into_iter().flatten();
        let pushed = pushed.filter(move |(name, _)| &**name == server);
        let pulled = self.pulled.get(path).and_then(|of| of.get(server));
        pushed
            .flat_map(|(_, d)| d.iter())
            .chain(pulled.into_iter().flat_map(|p| p.items.iter()))
    }

    // ---- diagnostics a server gives when asked ---------------------------

    /// Every open file of a server, with the server.
    fn docs_of(&self, server: &str) -> Vec<(PathBuf, ServerName)> {
        let has = |names: &Vec<ServerName>| names.iter().find(|name| &***name == server).cloned();
        self.docs
            .iter()
            .filter_map(|(path, names)| Some((path.clone(), has(names)?)))
            .collect()
    }

    /// What to ask again after `path` changed: each of its servers that
    /// gives diagnostics when asked, about that file, or about all of its
    /// files if what it says of one may depend on another.
    fn pulls_after(&self, path: &Path) -> Vec<(PathBuf, ServerName)> {
        let mut due = Vec::new();
        for name in self.docs.get(path).into_iter().flatten() {
            let Some(pull) = self.servers.get(name).and_then(|s| s.pull.as_ref()) else {
                continue;
            };
            match pull.inter_file {
                true => due.extend(self.docs_of(name)),
                false => due.push((path.to_path_buf(), name.clone())),
            }
        }
        due
    }

    /// Ask for these diagnostics in a moment, with whatever else is to be
    /// asked by then: each time the text changes the moment starts again.
    fn pull_soon(&mut self, due: Vec<(PathBuf, ServerName)>, cx: &mut Context<Self>) {
        if due.is_empty() {
            return;
        }
        self.pull_due.extend(due);
        self._pull_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PULL_DELAY).await;
            this.update(cx, |this, cx| {
                for (path, name) in std::mem::take(&mut this.pull_due) {
                    this.pull(&path, &name, cx);
                }
            })
            .ok();
        }));
    }

    /// Ask a server what it says of a file, if it is one that says so
    /// when asked and is ready to be. It is told what it called its last
    /// answer, so that it can say nothing changed.
    fn pull(&mut self, path: &Path, name: &ServerName, cx: &mut Context<Self>) {
        let serves = |names: &Vec<ServerName>| names.contains(name);
        if !self.docs.get(path).is_some_and(serves) {
            return;
        }
        let Some(server) = self.servers.get(name).filter(|server| server.ready) else {
            return;
        };
        let (Some(pull), Some(uri)) = (&server.pull, path_to_uri(path)) else {
            return;
        };
        let state = self.pulled.entry(path.to_path_buf()).or_default();
        let state = state.entry(name.clone()).or_default();
        let request = server
            .client
            .request::<lsp::request::DocumentDiagnosticRequest>(lsp::DocumentDiagnosticParams {
                text_document: lsp::TextDocumentIdentifier { uri },
                identifier: pull.identifier.clone(),
                previous_result_id: state.result_id.clone(),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        let (path, name) = (path.to_path_buf(), name.clone());
        state._task = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            this.update(cx, |this, cx| this.pulled(&path, &name, answer, cx))
                .ok();
        }));
    }

    /// A server's answer to being asked what it says of a file.
    fn pulled(
        &mut self,
        path: &Path,
        name: &ServerName,
        answer: anyhow::Result<lsp::DocumentDiagnosticReportResult>,
        cx: &mut Context<Self>,
    ) {
        // Closed since, or its servers started again.
        let Some(state) = self.pulled.get_mut(path).and_then(|of| of.get_mut(name)) else {
            return;
        };
        use lsp::{DocumentDiagnosticReport as Report, DocumentDiagnosticReportResult as Answer};
        match answer {
            Ok(Answer::Report(Report::Full(report))) => {
                let report = report.full_document_diagnostic_report;
                (state.result_id, state.items, state.again) = (report.result_id, report.items, 0);
                self.merge(path);
                cx.emit(LspEvent::Diagnostics(path.to_path_buf()));
            }
            // What it said before still holds.
            Ok(Answer::Report(Report::Unchanged(report))) => {
                let report = report.unchanged_document_diagnostic_report;
                (state.result_id, state.again) = (Some(report.result_id), 0);
            }
            // Only of other files, which are not asked for.
            Ok(Answer::Partial(_)) => {}
            Err(error) => {
                let code = error.downcast_ref::<RpcError>().map(|error| error.code);
                match code {
                    // It gave up, and says whether to ask again: yes,
                    // unless it says otherwise.
                    Some(SERVER_CANCELLED) => {
                        let data = error
                            .downcast_ref::<RpcError>()
                            .and_then(|e| e.data.as_ref());
                        let again = data
                            .and_then(|data| data["retriggerRequest"].as_bool())
                            .unwrap_or(true);
                        if again && state.again < PULL_RETRIES {
                            state.again += 1;
                            self.pull_soon(vec![(path.to_path_buf(), name.clone())], cx);
                        }
                    }
                    // It will be asked again when the text is still.
                    Some(REQUEST_CANCELLED | CONTENT_MODIFIED) => {}
                    _ => {
                        let problem = format!("no diagnostics of {}: {error:#}", path.display());
                        self.log(name, "med", &problem);
                    }
                }
            }
        }
    }

    // ---- document lifecycle --------------------------------------------

    /// Announce an opened file, starting its language servers if needed.
    pub fn open(
        &mut self,
        path: &Path,
        lang: &'static LangInfo,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        let Some(uri) = path_to_uri(path) else {
            return;
        };
        let Some(env) = self.env.get() else {
            self.waiting.insert(path.to_path_buf(), (lang, text));
            cx.emit(LspEvent::Status);
            return;
        };
        // Of each group, one: the one running, or else the first that starts.
        let configs = lsp_config::servers_for(lang.name, cx);
        let mut groups: Vec<Vec<ServerConfig>> = Vec::new();
        for config in configs {
            match groups.iter_mut().find(|g| g[0].group == config.group) {
                Some(group) => group.push(config),
                None => groups.push(vec![config]),
            }
        }
        let mut names = Vec::new();
        for group in groups {
            if let Some(running) = group.iter().find(|c| self.servers.contains_key(&c.name)) {
                names.push(running.name.clone());
                continue;
            }
            for config in group {
                let name = config.name.clone();
                if !self.failed.contains(&name)
                    && env.find_program(&config.command).is_some()
                    && self.start(&env, config, cx)
                {
                    names.push(name);
                    break;
                }
            }
        }
        if names.is_empty() {
            return;
        }
        self.docs.insert(path.to_path_buf(), names);
        let language_id = lang.lsp_id.to_string();
        self.send(path, || {
            let (uri, language_id, text) = (uri.clone(), language_id.clone(), text.clone());
            Box::new(move |client, _| {
                client.notify::<lsp::notification::DidOpenTextDocument>(
                    lsp::DidOpenTextDocumentParams {
                        text_document: lsp::TextDocumentItem {
                            uri,
                            language_id,
                            version: 0,
                            text,
                        },
                    },
                );
            })
        });
        // A server not ready yet is asked once it is.
        let due = self.pulls_after(path);
        self.pull_soon(due, cx);
    }

    /// Report edits. `full_text` is only called if some server cannot take
    /// incremental changes (or is not initialized yet).
    pub fn change(
        &mut self,
        path: &Path,
        version: i32,
        changes: Vec<lsp::TextDocumentContentChangeEvent>,
        full_text: impl FnOnce() -> String,
        cx: &mut Context<Self>,
    ) {
        let Some(uri) = path_to_uri(path) else {
            return;
        };
        if let Some((_, text)) = self.waiting.get_mut(path) {
            *text = full_text();
            return;
        }
        let Some(names) = self.docs.get(path) else {
            return;
        };
        let wants_full = names
            .iter()
            .filter_map(|name| self.servers.get(name))
            .any(|server| !(server.ready && server.incremental));
        let full = wants_full.then(full_text);
        self.send(path, || {
            let (uri, changes, full) = (uri.clone(), changes.clone(), full.clone());
            Box::new(move |client, incremental| {
                let content_changes = match full {
                    Some(text) if !incremental => vec![lsp::TextDocumentContentChangeEvent {
                        range: None,
                        range_length: None,
                        text,
                    }],
                    _ => changes,
                };
                client.notify::<lsp::notification::DidChangeTextDocument>(
                    lsp::DidChangeTextDocumentParams {
                        text_document: lsp::VersionedTextDocumentIdentifier { uri, version },
                        content_changes,
                    },
                );
            })
        });
        // Asked once the text is still: see `pull_soon`.
        let due = self.pulls_after(path);
        self.pull_soon(due, cx);
    }

    pub fn save(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(uri) = path_to_uri(path) else {
            return;
        };
        self.send(path, || {
            let uri = uri.clone();
            Box::new(move |client, _| {
                client.notify::<lsp::notification::DidSaveTextDocument>(
                    lsp::DidSaveTextDocumentParams {
                        text_document: lsp::TextDocumentIdentifier { uri },
                        text: None,
                    },
                );
            })
        });
        // Some servers look at a file again only once it is written.
        let due = self.pulls_after(path);
        self.pull_soon(due, cx);
    }

    pub fn close(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(uri) = path_to_uri(path) {
            self.send(path, || {
                let uri = uri.clone();
                Box::new(move |client, _| {
                    client.notify::<lsp::notification::DidCloseTextDocument>(
                        lsp::DidCloseTextDocumentParams {
                            text_document: lsp::TextDocumentIdentifier { uri },
                        },
                    );
                })
            });
        }
        self.docs.remove(path);
        self.waiting.remove(path);
        self.published.remove(path);
        self.pulled.remove(path);
        if self.diagnostics.remove(path).is_some() {
            cx.emit(LspEvent::Diagnostics(path.to_path_buf()));
        }
    }

    // ---- queries -------------------------------------------------------

    pub fn diagnostics(&self, path: &Path) -> &[lsp::Diagnostic] {
        self.diagnostics.get(path).map_or(&[], Vec::as_slice)
    }

    /// The diagnostics of every file that has any.
    pub fn all_diagnostics(&self) -> impl Iterator<Item = (&PathBuf, &Vec<lsp::Diagnostic>)> {
        self.diagnostics
            .iter()
            .filter(|(_, diagnostics)| !diagnostics.is_empty())
    }

    /// (errors, warnings) across every file with diagnostics.
    pub fn diagnostic_counts(&self) -> (usize, usize) {
        let mut counts = (0, 0);
        for diagnostic in self.diagnostics.values().flatten() {
            match diagnostic.severity {
                Some(lsp::DiagnosticSeverity::ERROR) => counts.0 += 1,
                Some(lsp::DiagnosticSeverity::WARNING) => counts.1 += 1,
                _ => {}
            }
        }
        counts
    }

    /// Status-bar text for the servers attached to `path`.
    pub fn status(&self, path: &Path) -> Option<String> {
        if self.waiting.contains_key(path) {
            return Some("loading the environment".into());
        }
        let parts: Vec<String> = self
            .docs
            .get(path)?
            .iter()
            .filter_map(|name| {
                let server = self.servers.get(name)?;
                // What it is doing, before what is wrong with it: the
                // first line of that, and not all of a long one.
                let wrong = server.health.as_deref().map(|wrong| {
                    let line = wrong.lines().next().unwrap_or_default();
                    match line.char_indices().nth(60) {
                        Some((cut, _)) => format!("{}…", &line[..cut]),
                        None => line.to_string(),
                    }
                });
                Some(match (&server.status, wrong) {
                    (Some(status), _) => format!("{name}: {status}"),
                    (None, Some(wrong)) => format!("{name}: {wrong}"),
                    (None, None) => name.to_string(),
                })
            })
            .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// Characters after which to ask for the signature of what is called.
    pub fn signature_triggers(&self, path: &Path) -> &[char] {
        self.ready_server(path, |c| c.signature_help_provider.is_some())
            .map_or(&[], |s| s.signature_triggers.as_slice())
    }

    /// Characters that are a reason to ask for it again while it is shown.
    pub fn signature_retriggers(&self, path: &Path) -> &[char] {
        self.ready_server(path, |c| c.signature_help_provider.is_some())
            .map_or(&[], |s| s.signature_retriggers.as_slice())
    }

    fn position_params(
        path: &Path,
        position: lsp::Position,
    ) -> Option<lsp::TextDocumentPositionParams> {
        Some(lsp::TextDocumentPositionParams {
            text_document: lsp::TextDocumentIdentifier {
                uri: path_to_uri(path)?,
            },
            position,
        })
    }

    /// What is said of the symbol at `position`, by every server of
    /// `path` that says anything, the one asked first first.
    pub fn hover(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = Vec<lsp::Hover>> + use<>> {
        let servers = self.offering_servers(path, |c| {
            c.hover_provider
                .as_ref()
                .is_some_and(|h| !matches!(h, lsp::HoverProviderCapability::Simple(false)))
        });
        if servers.is_empty() {
            return None;
        }
        let params = lsp::HoverParams {
            text_document_position_params: Self::position_params(path, position)?,
            work_done_progress_params: Default::default(),
        };
        let requests: Vec<_> = servers
            .into_iter()
            .map(|server| {
                let request = server
                    .client
                    .request::<lsp::request::HoverRequest>(params.clone());
                // One that fails hides nothing the others have.
                async move { request.await.ok().flatten() }
            })
            .collect();
        Some(async move {
            futures::future::join_all(requests)
                .await
                .into_iter()
                .flatten()
                .collect()
        })
    }

    /// Ask the first server of `path` that says it can, by `can`, where
    /// something of the symbol at `position` is: its definition, its type…
    fn locate<R>(
        &self,
        path: &Path,
        position: lsp::Position,
        can: fn(&lsp::ServerCapabilities) -> bool,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::GotoDefinitionResponse>>> + use<R>>
    where
        R: lsp::request::Request<
                Params = lsp::GotoDefinitionParams,
                Result = Option<lsp::GotoDefinitionResponse>,
            >,
    {
        let server = self.ready_server(path, can)?;
        Some(server.client.request::<R>(lsp::GotoDefinitionParams {
            text_document_position_params: Self::position_params(path, position)?,
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        }))
    }

    pub fn definition(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::GotoDefinitionResponse>>> + use<>>
    {
        self.locate::<lsp::request::GotoDefinition>(path, position, |c| {
            offers(&c.definition_provider)
        })
    }

    pub fn declaration(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::GotoDefinitionResponse>>> + use<>>
    {
        self.locate::<lsp::request::GotoDeclaration>(path, position, |c| {
            !matches!(
                c.declaration_provider,
                None | Some(lsp::DeclarationCapability::Simple(false))
            )
        })
    }

    /// Where the type of the symbol at `position` is defined.
    pub fn type_definition(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::GotoDefinitionResponse>>> + use<>>
    {
        self.locate::<lsp::request::GotoTypeDefinition>(path, position, |c| {
            !matches!(
                c.type_definition_provider,
                None | Some(lsp::TypeDefinitionProviderCapability::Simple(false))
            )
        })
    }

    /// Where what is at `position` is implemented: the bodies of a trait's
    /// or an interface's methods, the types that implement it.
    pub fn implementation(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::GotoDefinitionResponse>>> + use<>>
    {
        self.locate::<lsp::request::GotoImplementation>(path, position, |c| {
            !matches!(
                c.implementation_provider,
                None | Some(lsp::ImplementationProviderCapability::Simple(false))
            )
        })
    }

    /// The other places in `path` of the symbol at `position`, each with
    /// whether it is read or written there.
    pub fn document_highlight(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<Vec<lsp::DocumentHighlight>>>> + use<>>
    {
        // Only one that says so: a server asked anyway may answer each
        // move of the cursor with an error.
        let server = self
            .ready_servers(path)
            .find(|server| offers(&server.caps.document_highlight_provider))?;
        Some(
            server
                .client
                .request::<lsp::request::DocumentHighlightRequest>(lsp::DocumentHighlightParams {
                    text_document_position_params: Self::position_params(path, position)?,
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                }),
        )
    }

    /// What calls the function at `position` (`incoming`), or what it
    /// calls: each a place to go, called by its kind and name. One server
    /// is asked both what is at `position` and then what calls it, as the
    /// second question is about its answer to the first.
    pub fn calls(
        &self,
        path: &Path,
        position: lsp::Position,
        incoming: bool,
    ) -> Option<impl Future<Output = anyhow::Result<Vec<Place>>> + use<>> {
        let server = self.ready_server(path, |c| {
            !matches!(
                c.call_hierarchy_provider,
                None | Some(lsp::CallHierarchyServerCapability::Simple(false))
            )
        })?;
        let client = server.client.clone();
        let prepare =
            client.request::<lsp::request::CallHierarchyPrepare>(lsp::CallHierarchyPrepareParams {
                text_document_position_params: Self::position_params(path, position)?,
                work_done_progress_params: Default::default(),
            });
        Some(async move {
            let Some(item) = prepare.await?.unwrap_or_default().into_iter().next() else {
                return Ok(Vec::new());
            };
            let places = if incoming {
                let calls = client
                    .request::<lsp::request::CallHierarchyIncomingCalls>(
                        lsp::CallHierarchyIncomingCallsParams {
                            item,
                            work_done_progress_params: Default::default(),
                            partial_result_params: Default::default(),
                        },
                    )
                    .await?
                    .unwrap_or_default();
                incoming_places(calls)
            } else {
                let calls = client
                    .request::<lsp::request::CallHierarchyOutgoingCalls>(
                        lsp::CallHierarchyOutgoingCallsParams {
                            item,
                            work_done_progress_params: Default::default(),
                            partial_result_params: Default::default(),
                        },
                    )
                    .await?
                    .unwrap_or_default();
                outgoing_places(calls)
            };
            Ok(places)
        })
    }

    /// The symbols of `path`, as the first server of it that has them
    /// gives them: a tree, or a list.
    pub fn document_symbols(
        &self,
        path: &Path,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::DocumentSymbolResponse>>> + use<>>
    {
        let server = self.ready_server(path, |c| offers(&c.document_symbol_provider))?;
        Some(
            server
                .client
                .request::<lsp::request::DocumentSymbolRequest>(lsp::DocumentSymbolParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: path_to_uri(path)?,
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                }),
        )
    }

    pub fn references(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<Vec<lsp::Location>>>> + use<>> {
        let server = self.ready_server(path, |c| offers(&c.references_provider))?;
        Some(
            server
                .client
                .request::<lsp::request::References>(lsp::ReferenceParams {
                    text_document_position: Self::position_params(path, position)?,
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: lsp::ReferenceContext {
                        include_declaration: true,
                    },
                }),
        )
    }

    /// The servers of `path` to ask for completions after `trigger`, or
    /// when asked or a word is typed (`None`).
    fn completion_servers(&self, path: &Path, trigger: Option<char>) -> Vec<&Server> {
        let servers: Vec<&Server> = self.ready_servers(path).collect();
        let offers: Vec<(bool, &[char])> = servers
            .iter()
            .map(|s| (s.caps.completion_provider.is_some(), s.triggers.as_slice()))
            .collect();
        completion_askees(&offers, trigger, self.all_ready(path))
            .into_iter()
            .map(|i| servers[i])
            .collect()
    }

    /// Whether typing `c` in `path` asks for completions: whether a server
    /// of it said so.
    pub fn triggers_completion(&self, path: &Path, c: char) -> bool {
        !self.completion_servers(path, Some(c)).is_empty()
    }

    /// What may be typed at `position`, from every server of `path` that
    /// has any.
    pub fn completion(
        &self,
        path: &Path,
        position: lsp::Position,
        trigger: Option<char>,
    ) -> Option<impl Future<Output = Completions> + use<>> {
        let servers = self.completion_servers(path, trigger);
        if servers.is_empty() {
            return None;
        }
        let asked: Vec<ServerName> = servers.iter().map(|s| s.config.name.clone()).collect();
        let context = match trigger {
            Some(c) => lsp::CompletionContext {
                trigger_kind: lsp::CompletionTriggerKind::TRIGGER_CHARACTER,
                trigger_character: Some(c.to_string()),
            },
            None => lsp::CompletionContext {
                trigger_kind: lsp::CompletionTriggerKind::INVOKED,
                trigger_character: None,
            },
        };
        let params = lsp::CompletionParams {
            text_document_position: Self::position_params(path, position)?,
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
            context: Some(context),
        };
        let requests: Vec<_> = servers
            .into_iter()
            .map(|server| {
                let request = server
                    .client
                    .request::<lsp::request::Completion>(params.clone());
                // One that fails hides nothing the others have.
                async move { request.await.ok().flatten() }
            })
            .collect();
        Some(async move {
            Completions {
                servers: asked,
                items: completion_items(futures::future::join_all(requests).await),
            }
        })
    }

    /// `item` with what `server`, which gave it, held back of it: what
    /// else is to change when it is put in. Asked only of a server that
    /// says it holds some of an item back.
    pub fn resolve_completion(
        &self,
        server: &ServerName,
        item: lsp::CompletionItem,
    ) -> Option<impl Future<Output = Option<lsp::CompletionItem>> + use<>> {
        let server = self.servers.get(server).filter(|server| server.ready)?;
        let resolves = server.caps.completion_provider.as_ref()?.resolve_provider;
        if resolves != Some(true) {
            return None;
        }
        let request = server
            .client
            .request::<lsp::request::ResolveCompletionItem>(item);
        Some(async move { request.await.ok() })
    }
}

/// What the servers of a file have for what is being typed.
pub struct Completions {
    /// The servers asked, the one asked first first.
    pub servers: Vec<ServerName>,
    /// Their items, each with the place of its server among those.
    pub items: Vec<(usize, lsp::CompletionItem)>,
}

/// Of a file's servers, each as whether it offers completions and the
/// characters it said trigger them, the ones to ask after `trigger`, or
/// when asked or a word is typed (`None`): every one that offers them and
/// registered the trigger. With none offering them, once all are ready,
/// the first, which may know more than it said.
fn completion_askees(
    servers: &[(bool, &[char])],
    trigger: Option<char>,
    all_ready: bool,
) -> Vec<usize> {
    let mut askees: Vec<usize> = (0..servers.len()).filter(|&i| servers[i].0).collect();
    if askees.is_empty() && all_ready && !servers.is_empty() {
        askees.push(0);
    }
    if let Some(c) = trigger {
        askees.retain(|&i| servers[i].1.contains(&c));
    }
    askees
}

/// The items of each server's answer, in the order the servers were
/// asked, each with the place of its server.
fn completion_items(
    answers: Vec<Option<lsp::CompletionResponse>>,
) -> Vec<(usize, lsp::CompletionItem)> {
    answers
        .into_iter()
        .enumerate()
        .flat_map(|(rank, answer)| {
            let items = match answer {
                Some(lsp::CompletionResponse::Array(items)) => items,
                Some(lsp::CompletionResponse::List(list)) => list.items,
                None => Vec::new(),
            };
            items.into_iter().map(move |item| (rank, item))
        })
        .collect()
}

impl LspStore {
    /// The signature of what is called at `position`. The server is told
    /// in `context` why it is asked, and what it answered last if that is
    /// still shown.
    pub fn signature_help(
        &self,
        path: &Path,
        position: lsp::Position,
        context: lsp::SignatureHelpContext,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::SignatureHelp>>> + use<>> {
        let server = self.ready_server(path, |c| c.signature_help_provider.is_some())?;
        Some(server.client.request::<lsp::request::SignatureHelpRequest>(
            lsp::SignatureHelpParams {
                context: Some(context),
                text_document_position_params: Self::position_params(path, position)?,
                work_done_progress_params: Default::default(),
            },
        ))
    }

    /// What would be renamed at `position`: where it is, by what name to
    /// start from, or only that the word there can be. `Ok(None)`, or an
    /// error that says why, if nothing there can be renamed. A server
    /// that cannot be asked this first is taken to say the word can be.
    pub fn prepare_rename(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::PrepareRenameResponse>>> + use<>>
    {
        let server = self.ready_server(path, |c| offers(&c.rename_provider))?;
        let prepares = match &server.caps.rename_provider {
            Some(lsp::OneOf::Right(options)) => options.prepare_provider == Some(true),
            _ => false,
        };
        let request = match prepares {
            true => Some(server.client.request::<lsp::request::PrepareRenameRequest>(
                Self::position_params(path, position)?,
            )),
            false => None,
        };
        Some(async move {
            match request {
                Some(request) => request.await,
                None => Ok(Some(lsp::PrepareRenameResponse::DefaultBehavior {
                    default_behavior: true,
                })),
            }
        })
    }

    pub fn rename(
        &self,
        path: &Path,
        position: lsp::Position,
        new_name: String,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::WorkspaceEdit>>> + use<>> {
        let server = self.ready_server(path, |c| offers(&c.rename_provider))?;
        Some(
            server
                .client
                .request::<lsp::request::Rename>(lsp::RenameParams {
                    text_document_position: Self::position_params(path, position)?,
                    new_name,
                    work_done_progress_params: Default::default(),
                }),
        )
    }

    /// Whether a ready server of `path` says it has code actions. Only
    /// then are they asked for before the file is written, which waits
    /// for the answer: a server asked what it does not do may never give
    /// one.
    pub fn has_code_actions(&self, path: &Path) -> bool {
        self.ready_servers(path)
            .any(|server| has_code_actions(&server.caps))
    }

    /// What can be done about `range`: fixes for the diagnostics in it,
    /// and refactorings, from every server of the file that has any, each
    /// with the server it came from. With `only`, the actions of those
    /// kinds and no others, as `quickfix`, or `source.organizeImports`.
    pub fn code_actions(
        &self,
        path: &Path,
        range: lsp::Range,
        only: Option<Vec<lsp::CodeActionKind>>,
    ) -> Option<impl Future<Output = Vec<(ServerName, lsp::CodeActionOrCommand)>> + use<>> {
        let uri = path_to_uri(path)?;
        let servers = self.offering_servers(path, has_code_actions);
        if servers.is_empty() {
            return None;
        }
        let touches =
            |d: &&lsp::Diagnostic| d.range.start <= range.end && d.range.end >= range.start;
        let requests: Vec<_> = servers
            .into_iter()
            .map(|server| {
                // A server is told of its own diagnostics only.
                let own = self.said_by(path, &server.config.name);
                let diagnostics = own.filter(touches).cloned().collect();
                let name = server.config.name.clone();
                let request = server.client.request::<lsp::request::CodeActionRequest>(
                    lsp::CodeActionParams {
                        text_document: lsp::TextDocumentIdentifier { uri: uri.clone() },
                        range,
                        context: lsp::CodeActionContext {
                            diagnostics,
                            only: only.clone(),
                            trigger_kind: Some(lsp::CodeActionTriggerKind::INVOKED),
                        },
                        work_done_progress_params: Default::default(),
                        partial_result_params: Default::default(),
                    },
                );
                let only = only.clone();
                async move {
                    let actions = request.await.ok().flatten().unwrap_or_default();
                    // A server may answer with more than it was asked for.
                    let asked_for = move |action: &lsp::CodeActionOrCommand| match &only {
                        Some(only) => of_kinds(action, only),
                        None => true,
                    };
                    let actions = actions.into_iter().filter(asked_for);
                    actions.map(move |a| (name.clone(), a))
                }
            })
            .collect();
        Some(async move {
            futures::future::join_all(requests)
                .await
                .into_iter()
                .flatten()
                .collect()
        })
    }

    /// `action` with what `server`, which offered it, held back of it:
    /// the edit it makes. Asked only of a server that says it holds some
    /// of an action back.
    pub fn resolve_code_action(
        &self,
        server: &str,
        action: lsp::CodeAction,
    ) -> Option<impl Future<Output = Option<lsp::CodeAction>> + use<>> {
        let server = self.servers.get(server).filter(|server| server.ready)?;
        let resolves = match server.caps.code_action_provider.as_ref()? {
            lsp::CodeActionProviderCapability::Options(options) => options.resolve_provider,
            lsp::CodeActionProviderCapability::Simple(_) => None,
        };
        if resolves != Some(true) {
            return None;
        }
        let request = server
            .client
            .request::<lsp::request::CodeActionResolveRequest>(action);
        Some(async move { request.await.ok() })
    }

    /// The lenses of `path`, from every server of it that has any, each
    /// with the server that gave it, from the top of the file down. A
    /// lens is asked for its command when it came without one; one that
    /// still has none is left out.
    pub fn code_lenses(
        &self,
        path: &Path,
    ) -> Option<impl Future<Output = Vec<(ServerName, lsp::CodeLens)>> + use<>> {
        let uri = path_to_uri(path)?;
        let servers: Vec<&Server> = self
            .ready_servers(path)
            .filter(|server| server.caps.code_lens_provider.is_some())
            .collect();
        if servers.is_empty() {
            return None;
        }
        let requests: Vec<_> = servers
            .into_iter()
            .map(|server| {
                let client = server.client.clone();
                let name = server.config.name.clone();
                let resolves = server
                    .caps
                    .code_lens_provider
                    .as_ref()
                    .and_then(|c| c.resolve_provider)
                    .unwrap_or(false);
                let request =
                    client.request::<lsp::request::CodeLensRequest>(lsp::CodeLensParams {
                        text_document: lsp::TextDocumentIdentifier { uri: uri.clone() },
                        work_done_progress_params: Default::default(),
                        partial_result_params: Default::default(),
                    });
                async move {
                    let lenses = request.await.ok().flatten().unwrap_or_default();
                    let resolved = lenses.into_iter().map(|lens| {
                        let client = client.clone();
                        async move {
                            if lens.command.is_some() || !resolves {
                                return lens;
                            }
                            let request =
                                client.request::<lsp::request::CodeLensResolve>(lens.clone());
                            request.await.unwrap_or(lens)
                        }
                    });
                    futures::future::join_all(resolved)
                        .await
                        .into_iter()
                        .filter(|lens| lens.command.is_some())
                        .map(|lens| (name.clone(), lens))
                        .collect::<Vec<_>>()
                }
            })
            .collect();
        Some(async move {
            let mut lenses: Vec<_> = futures::future::join_all(requests)
                .await
                .into_iter()
                .flatten()
                .collect();
            lenses.sort_by_key(|(_, lens)| (lens.range.start.line, lens.range.start.character));
            lenses
        })
    }

    /// Have a server of `path` run one of its commands: `server`, the one
    /// that offered it, or else the first. What that edits comes back as
    /// [`LspEvent::ApplyEdit`].
    pub fn execute_command(&self, path: &Path, server: Option<&str>, command: lsp::Command) {
        let server = match server {
            Some(name) => self.ready_servers(path).find(|s| &*s.config.name == name),
            None => self.ready_server(path, |c| c.execute_command_provider.is_some()),
        };
        let Some(server) = server else {
            return;
        };
        let request =
            server
                .client
                .request_kept::<lsp::request::ExecuteCommand>(lsp::ExecuteCommandParams {
                    command: command.command,
                    arguments: command.arguments.unwrap_or_default(),
                    work_done_progress_params: Default::default(),
                });
        // It is on its way already, and nothing waits for the answer.
        drop(request);
    }

    /// The symbols of the project whose names match `query`, from every
    /// running server that can look for them, in the order of their names.
    pub fn workspace_symbols(
        &self,
        query: &str,
    ) -> Option<impl Future<Output = Vec<Place>> + use<>> {
        let mut servers: Vec<&Server> = self
            .servers
            .values()
            .filter(|server| server.ready && offers(&server.caps.workspace_symbol_provider))
            .collect();
        if servers.is_empty() {
            return None;
        }
        servers.sort_by(|a, b| a.config.name.cmp(&b.config.name));
        let params = lsp::WorkspaceSymbolParams {
            query: query.to_string(),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        let requests: Vec<_> = servers
            .into_iter()
            .map(|server| {
                let request = server
                    .client
                    .request::<lsp::request::WorkspaceSymbolRequest>(params.clone());
                // One that fails hides nothing the others have.
                async move { request.await.ok().flatten() }
            })
            .collect();
        Some(async move {
            futures::future::join_all(requests)
                .await
                .into_iter()
                .flatten()
                .flat_map(workspace_symbol_places)
                .collect()
        })
    }

    /// The tokens of `path` as the first server of it that can tell them
    /// sees them: only what changed since `previous`, the answer it gave
    /// last, when that server can say so, or else all of them. Those of
    /// `part` alone from a server that can tell only those of a part, and
    /// from any that can when not `all` are wanted: in a long file, the
    /// lines on screen.
    pub fn semantic_tokens(
        &self,
        path: &Path,
        previous: Option<(&str, &str)>,
        part: lsp::Range,
        all: bool,
    ) -> Option<impl Future<Output = anyhow::Result<SemanticAnswer>> + use<>> {
        let server = self
            .ready_servers(path)
            .find(|server| server.semantic.is_some())?;
        let caps = server.semantic.clone()?;
        let (legend, delta) = (caps.legend, caps.delta);
        let in_part = caps.range && !(all && caps.full);
        let text_document = lsp::TextDocumentIdentifier {
            uri: path_to_uri(path)?,
        };
        let name = server.config.name.clone();
        let since = previous
            .filter(|(of, _)| delta && *of == &*name)
            .map(|(_, result_id)| result_id.to_string());
        let client = server.client.clone();
        Some(async move {
            let tokens = match since {
                _ if in_part => {
                    let answer = client
                        .request::<lsp::request::SemanticTokensRangeRequest>(
                            lsp::SemanticTokensRangeParams {
                                text_document,
                                range: part,
                                work_done_progress_params: Default::default(),
                                partial_result_params: Default::default(),
                            },
                        )
                        .await?;
                    use lsp::SemanticTokensRangeResult as Ranged;
                    match answer {
                        Some(Ranged::Tokens(tokens)) => SemanticTokens::Part {
                            data: flatten_tokens(&tokens.data),
                        },
                        Some(Ranged::Partial(tokens)) => SemanticTokens::Part {
                            data: flatten_tokens(&tokens.data),
                        },
                        None => SemanticTokens::None,
                    }
                }
                Some(previous_result_id) => {
                    let answer = client
                        .request::<lsp::request::SemanticTokensFullDeltaRequest>(
                            lsp::SemanticTokensDeltaParams {
                                text_document,
                                previous_result_id,
                                work_done_progress_params: Default::default(),
                                partial_result_params: Default::default(),
                            },
                        )
                        .await?;
                    match answer {
                        Some(lsp::SemanticTokensFullDeltaResult::Tokens(tokens)) => {
                            SemanticTokens::All {
                                result_id: tokens.result_id,
                                data: flatten_tokens(&tokens.data),
                            }
                        }
                        Some(lsp::SemanticTokensFullDeltaResult::TokensDelta(delta)) => {
                            SemanticTokens::Changes {
                                result_id: delta.result_id,
                                edits: delta.edits,
                            }
                        }
                        _ => SemanticTokens::None,
                    }
                }
                None => {
                    let answer = client
                        .request::<lsp::request::SemanticTokensFullRequest>(
                            lsp::SemanticTokensParams {
                                text_document,
                                work_done_progress_params: Default::default(),
                                partial_result_params: Default::default(),
                            },
                        )
                        .await?;
                    match answer {
                        Some(lsp::SemanticTokensResult::Tokens(tokens)) => SemanticTokens::All {
                            result_id: tokens.result_id,
                            data: flatten_tokens(&tokens.data),
                        },
                        _ => SemanticTokens::None,
                    }
                }
            };
            Ok(SemanticAnswer {
                server: name,
                legend,
                tokens,
            })
        })
    }

    /// What the server says inline of the text in `range`.
    pub fn inlay_hints(
        &self,
        path: &Path,
        range: lsp::Range,
    ) -> Option<impl Future<Output = anyhow::Result<Option<Vec<lsp::InlayHint>>>> + use<>> {
        let server = self.ready_servers(path).find(|server| server.inlay_hints)?;
        Some(
            server
                .client
                .request::<lsp::request::InlayHintRequest>(lsp::InlayHintParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: path_to_uri(path)?,
                    },
                    range,
                    work_done_progress_params: Default::default(),
                }),
        )
    }

    /// The running servers that asked to be told of `path` when files
    /// are moved: before (`will`), or after.
    fn told_of_renames(&self, path: &Path, dir: bool, will: bool) -> Vec<&Server> {
        let asked = |server: &&Server| {
            let files = server.caps.workspace.as_ref()?.file_operations.as_ref()?;
            let options = match will {
                true => files.will_rename.as_ref()?,
                false => files.did_rename.as_ref()?,
            };
            Some(file_filtered(&options.filters, path, dir))
        };
        let ready = self.servers.values().filter(|server| server.ready);
        let mut servers: Vec<&Server> = ready.filter(|s| asked(s) == Some(true)).collect();
        servers.sort_by(|a, b| a.config.name.cmp(&b.config.name));
        servers
    }

    /// Before `from`, a file or a directory, is moved to `to`: what the
    /// servers that asked say is to change with it, as the places that
    /// import it (`workspace/willRenameFiles`). `None` if none asked.
    pub fn will_rename_files(
        &self,
        from: &Path,
        to: &Path,
    ) -> Option<impl Future<Output = Vec<lsp::WorkspaceEdit>> + use<>> {
        let servers = self.told_of_renames(from, from.is_dir(), true);
        let (old_uri, new_uri) = (path_to_uri(from)?, path_to_uri(to)?);
        if servers.is_empty() {
            return None;
        }
        let requests: Vec<_> = servers
            .into_iter()
            .map(|server| {
                let files = vec![lsp::FileRename {
                    old_uri: old_uri.as_str().to_string(),
                    new_uri: new_uri.as_str().to_string(),
                }];
                let params = lsp::RenameFilesParams { files };
                server
                    .client
                    .request::<lsp::request::WillRenameFiles>(params)
            })
            .collect();
        Some(async move {
            let answers = futures::future::join_all(requests).await;
            answers
                .into_iter()
                .filter_map(|a| a.ok().flatten())
                .collect()
        })
    }

    /// Tell the servers that asked that `from`, a directory or not, is
    /// at `to` now (`workspace/didRenameFiles`).
    pub fn did_rename_files(&self, from: &Path, to: &Path, dir: bool) {
        let (Some(old_uri), Some(new_uri)) = (path_to_uri(from), path_to_uri(to)) else {
            return;
        };
        for server in self.told_of_renames(from, dir, false) {
            let files = vec![lsp::FileRename {
                old_uri: old_uri.as_str().to_string(),
                new_uri: new_uri.as_str().to_string(),
            }];
            let params = lsp::RenameFilesParams { files };
            server
                .client
                .notify::<lsp::notification::DidRenameFiles>(params);
        }
    }

    /// `hint`, which the server of [`Self::inlay_hints`] gave, with what
    /// it held back of it. Asked only of a server that says it holds some
    /// of a hint back.
    pub fn resolve_inlay_hint(
        &self,
        path: &Path,
        hint: lsp::InlayHint,
    ) -> Option<impl Future<Output = Option<lsp::InlayHint>> + use<>> {
        let server = self.ready_servers(path).find(|server| server.inlay_hints)?;
        use lsp::InlayHintServerCapabilities as Hints;
        let resolves = match server.caps.inlay_hint_provider.as_ref()? {
            lsp::OneOf::Right(Hints::Options(options)) => options.resolve_provider,
            lsp::OneOf::Right(Hints::RegistrationOptions(options)) => {
                options.inlay_hint_options.resolve_provider
            }
            lsp::OneOf::Left(_) => None,
        };
        if resolves != Some(true) {
            return None;
        }
        let request = server
            .client
            .request::<lsp::request::InlayHintResolveRequest>(hint);
        Some(async move { request.await.ok() })
    }

    pub fn formatting(
        &self,
        path: &Path,
        tab_size: u32,
        insert_spaces: bool,
    ) -> Option<impl Future<Output = anyhow::Result<Option<Vec<lsp::TextEdit>>>> + use<>> {
        // Only a server that says it formats: `:w` waits for the answer,
        // and a server asked what it does not do may never give one
        // (slang-server does not).
        let server = self
            .ready_servers(path)
            .find(|server| offers(&server.caps.document_formatting_provider))?;
        Some(
            server
                .client
                .request::<lsp::request::Formatting>(lsp::DocumentFormattingParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: path_to_uri(path)?,
                    },
                    options: lsp::FormattingOptions {
                        tab_size,
                        insert_spaces,
                        ..Default::default()
                    },
                    work_done_progress_params: Default::default(),
                }),
        )
    }

    /// Whether a server of `path` can format a part of it.
    pub fn formats_ranges(&self, path: &Path) -> bool {
        self.ready_servers(path)
            .any(|server| offers(&server.caps.document_range_formatting_provider))
    }

    /// The edits that format `range` of `path`, by the first server of
    /// it that can format a part of a file.
    pub fn range_formatting(
        &self,
        path: &Path,
        range: lsp::Range,
        tab_size: u32,
        insert_spaces: bool,
    ) -> Option<impl Future<Output = anyhow::Result<Option<Vec<lsp::TextEdit>>>> + use<>> {
        let server = self
            .ready_servers(path)
            .find(|server| offers(&server.caps.document_range_formatting_provider))?;
        Some(server.client.request::<lsp::request::RangeFormatting>(
            lsp::DocumentRangeFormattingParams {
                text_document: lsp::TextDocumentIdentifier {
                    uri: path_to_uri(path)?,
                },
                range,
                options: lsp::FormattingOptions {
                    tab_size,
                    insert_spaces,
                    ..Default::default()
                },
                work_done_progress_params: Default::default(),
            },
        ))
    }

    /// Whether a server of `path` sets the text right after `c` is typed.
    pub fn formats_after(&self, path: &Path, c: char) -> bool {
        self.ready_servers(path)
            .any(|server| server.on_type.contains(&c))
    }

    /// The edits that set right what was typed, `c` last, the cursor now
    /// at `position`: by the first server of `path` that asked to be
    /// asked after `c`.
    pub fn on_type_formatting(
        &self,
        path: &Path,
        position: lsp::Position,
        c: char,
        tab_size: u32,
        insert_spaces: bool,
    ) -> Option<impl Future<Output = anyhow::Result<Option<Vec<lsp::TextEdit>>>> + use<>> {
        let server = self
            .ready_servers(path)
            .find(|server| server.on_type.contains(&c))?;
        Some(server.client.request::<lsp::request::OnTypeFormatting>(
            lsp::DocumentOnTypeFormattingParams {
                text_document_position: Self::position_params(path, position)?,
                ch: c.to_string(),
                options: lsp::FormattingOptions {
                    tab_size,
                    insert_spaces,
                    ..Default::default()
                },
            },
        ))
    }

    /// What is around `position`, the smallest part first and each in
    /// the next, as the first server of `path` that can say sees the
    /// text: a name, the call it is in, the statement, the function.
    pub fn selection_ranges(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Vec<lsp::Range>>> + use<>> {
        use lsp::SelectionRangeProviderCapability as Selects;
        let server = self.ready_servers(path).find(|server| {
            !matches!(
                server.caps.selection_range_provider,
                None | Some(Selects::Simple(false))
            )
        })?;
        let request = server
            .client
            .request::<lsp::request::SelectionRangeRequest>(lsp::SelectionRangeParams {
                text_document: lsp::TextDocumentIdentifier {
                    uri: path_to_uri(path)?,
                },
                positions: vec![position],
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        Some(async move {
            let mut ranges = Vec::new();
            let mut next = request.await?.unwrap_or_default().into_iter().next();
            while let Some(part) = next {
                ranges.push(part.range);
                next = part.parent.map(|parent| *parent);
            }
            Ok(ranges)
        })
    }

    /// What the type at `position` is made from (`supertypes`), or what
    /// is made from it: each a place to go, called by its kind and name.
    /// One server is asked both what is at `position` and then about it,
    /// as with [`Self::calls`]. What it said of the type goes back to it
    /// as it sent it.
    pub fn types(
        &self,
        path: &Path,
        position: lsp::Position,
        supertypes: bool,
    ) -> Option<impl Future<Output = anyhow::Result<Vec<Place>>> + use<>> {
        let server = self
            .ready_servers(path)
            .find(|server| server.type_hierarchy)?;
        let client = server.client.clone();
        let prepare = client.request::<PrepareTypes>(lsp::TypeHierarchyPrepareParams {
            text_document_position_params: Self::position_params(path, position)?,
            work_done_progress_params: Default::default(),
        });
        Some(async move {
            let Some(item) = prepare.await?.unwrap_or_default().into_iter().next() else {
                return Ok(Vec::new());
            };
            let params = json!({ "item": item });
            let found = match supertypes {
                true => client.request::<Supertypes>(params).await?,
                false => client.request::<Subtypes>(params).await?,
            };
            Ok(type_places(&found.unwrap_or_default()))
        })
    }

    /// The parts of `path` that lead somewhere, as the first server of
    /// it that finds them says: the name of a file, an address.
    pub fn document_links(
        &self,
        path: &Path,
    ) -> Option<impl Future<Output = anyhow::Result<Option<Vec<lsp::DocumentLink>>>> + use<>> {
        let server = self
            .ready_servers(path)
            .find(|server| server.caps.document_link_provider.is_some())?;
        Some(
            server
                .client
                .request::<lsp::request::DocumentLinkRequest>(lsp::DocumentLinkParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: path_to_uri(path)?,
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                }),
        )
    }

    /// `link` with where it leads, asked of the server that gave it
    /// without: `None` if that server does not say more of a link.
    pub fn resolve_document_link(
        &self,
        path: &Path,
        link: lsp::DocumentLink,
    ) -> Option<impl Future<Output = anyhow::Result<lsp::DocumentLink>> + use<>> {
        let server = self.ready_servers(path).find(|server| {
            let links = server.caps.document_link_provider.as_ref();
            links.is_some_and(|links| links.resolve_provider == Some(true))
        })?;
        Some(
            server
                .client
                .request::<lsp::request::DocumentLinkResolve>(link),
        )
    }

    /// Whether a server of `path` says what can be folded of it.
    pub fn folds(&self, path: &Path) -> bool {
        self.folding_server(path).is_some()
    }

    fn folding_server(&self, path: &Path) -> Option<&Server> {
        use lsp::FoldingRangeProviderCapability as Folds;
        self.ready_servers(path).find(|server| {
            !matches!(
                server.caps.folding_range_provider,
                None | Some(Folds::Simple(false))
            )
        })
    }

    /// What can be folded of `path`, as first and last lines.
    pub fn folding_ranges(
        &self,
        path: &Path,
    ) -> Option<impl Future<Output = anyhow::Result<Vec<(u32, u32)>>> + use<>> {
        let server = self.folding_server(path)?;
        let request =
            server
                .client
                .request::<lsp::request::FoldingRangeRequest>(lsp::FoldingRangeParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: path_to_uri(path)?,
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                });
        Some(async move {
            let ranges = request.await?.unwrap_or_default();
            Ok(ranges
                .iter()
                .map(|range| (range.start_line, range.end_line))
                .filter(|(first, last)| first < last)
                .collect())
        })
    }

    /// Whether a server of `path` finds the colors written in it.
    pub fn finds_colors(&self, path: &Path) -> bool {
        self.color_server(path).is_some()
    }

    fn color_server(&self, path: &Path) -> Option<&Server> {
        use lsp::ColorProviderCapability as Colors;
        self.ready_servers(path).find(|server| {
            !matches!(
                server.caps.color_provider,
                None | Some(Colors::Simple(false))
            )
        })
    }

    /// The colors written in `path`, each with where it is written, as
    /// the first server of it that finds them says.
    pub fn document_colors(
        &self,
        path: &Path,
    ) -> Option<impl Future<Output = anyhow::Result<Vec<lsp::ColorInformation>>> + use<>> {
        let server = self.color_server(path)?;
        Some(
            server
                .client
                .request::<lsp::request::DocumentColor>(lsp::DocumentColorParams {
                    text_document: lsp::TextDocumentIdentifier {
                        uri: path_to_uri(path)?,
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                }),
        )
    }

    /// The parts of `path` that are to hold the same text as the one at
    /// `position`, that one among them: the two tags of an element.
    pub fn linked_editing_ranges(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::LinkedEditingRanges>>> + use<>>
    {
        use lsp::LinkedEditingRangeServerCapabilities as Linked;
        let server = self.ready_servers(path).find(|server| {
            !matches!(
                server.caps.linked_editing_range_provider,
                None | Some(Linked::Simple(false))
            )
        })?;
        Some(server.client.request::<lsp::request::LinkedEditingRange>(
            lsp::LinkedEditingRangeParams {
                text_document_position_params: Self::position_params(path, position)?,
                work_done_progress_params: Default::default(),
            },
        ))
    }
}

// ---- what one server alone can be asked ---------------------------------
//
// Questions that are not of the protocol, each asked of the server that
// takes it, known by what it says it is, or by its program or its name
// here: rust-analyzer's, and clangd's.

/// A question by the name its server knows it by.
macro_rules! question {
    ($name:ident, $method:literal, $params:ty, $result:ty) => {
        enum $name {}

        impl lsp::request::Request for $name {
            type Params = $params;
            type Result = $result;
            const METHOD: &'static str = $method;
        }
    };
}

type At = lsp::TextDocumentPositionParams;
question!(ExpandMacro, "rust-analyzer/expandMacro", At, Option<Value>);
question!(ExternalDocs, "experimental/externalDocs", At, Value);
question!(
    ParentModule,
    "experimental/parentModule",
    At,
    Option<lsp::GotoDefinitionResponse>
);
question!(
    OpenCargoToml,
    "experimental/openCargoToml",
    Value,
    Option<lsp::Location>
);
question!(
    Runnables,
    "experimental/runnables",
    Value,
    Option<Vec<Value>>
);
question!(ReloadWorkspace, "rust-analyzer/reloadWorkspace", (), Value);
question!(Ssr, "experimental/ssr", Value, Option<lsp::WorkspaceEdit>);
question!(
    RebuildProcMacros,
    "rust-analyzer/rebuildProcMacros",
    (),
    Value
);
question!(
    SwitchSourceHeader,
    "textDocument/switchSourceHeader",
    lsp::TextDocumentIdentifier,
    Option<String>
);

/// The name rust-analyzer goes by, and clangd.
const RUST_ANALYZER: &str = "rust-analyzer";
const CLANGD: &str = "clangd";

impl LspStore {
    /// The ready server of `path` that is a `kind`: it says so, or its
    /// program or its name here does.
    fn server_called(&self, path: &Path, kind: &str) -> Option<&Server> {
        self.ready_servers(path).find(|server| {
            let said = server.says_it_is.as_deref();
            let program = Path::new(&server.config.command).file_name();
            let program = program.map(|name| name.to_string_lossy().to_lowercase());
            said.is_some_and(|said| said.contains(kind))
                || program.is_some_and(|program| program.contains(kind))
                || server.config.name.to_lowercase().contains(kind)
        })
    }

    /// What the macro used at `position` comes to, by rust-analyzer: the
    /// name of the macro, and the code it makes.
    pub fn expand_macro(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<(String, String)>>> + use<>> {
        let server = self.server_called(path, RUST_ANALYZER)?;
        let request = server
            .client
            .request::<ExpandMacro>(Self::position_params(path, position)?);
        Some(async move {
            let Some(expanded) = request.await? else {
                return Ok(None);
            };
            let text = |key: &str| expanded[key].as_str().map(String::from);
            Ok(text("expansion").map(|code| (text("name").unwrap_or_default(), code)))
        })
    }

    /// The page of the web that tells of what is at `position`, by
    /// rust-analyzer: its documentation, as on docs.rs.
    pub fn external_docs(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Option<String>>> + use<>> {
        let server = self.server_called(path, RUST_ANALYZER)?;
        let request = server
            .client
            .request::<ExternalDocs>(Self::position_params(path, position)?);
        Some(async move {
            // The address, or the address with another beside it.
            let answer = request.await?;
            let page = answer.as_str().or(answer["web"].as_str());
            Ok(page.filter(|page| !page.is_empty()).map(String::from))
        })
    }

    /// Where the module `position` is in is declared, by rust-analyzer.
    pub fn parent_module(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Vec<lsp::Location>>> + use<>> {
        let server = self.server_called(path, RUST_ANALYZER)?;
        let request = server
            .client
            .request::<ParentModule>(Self::position_params(path, position)?);
        Some(async move { Ok(request.await?.map(locations).unwrap_or_default()) })
    }

    /// The `Cargo.toml` of the crate `path` is of, by rust-analyzer.
    pub fn cargo_toml(
        &self,
        path: &Path,
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::Location>>> + use<>> {
        let server = self.server_called(path, RUST_ANALYZER)?;
        let params = json!({ "textDocument": { "uri": path_to_uri(path)? } });
        Some(server.client.request::<OpenCargoToml>(params))
    }

    /// What can be run at `position`, by rust-analyzer: a test, the
    /// tests of a module, a program. Each as the command med runs itself
    /// when a lens asks for it, called what rust-analyzer calls it.
    pub fn runnables(
        &self,
        path: &Path,
        position: lsp::Position,
    ) -> Option<impl Future<Output = anyhow::Result<Vec<(ServerName, lsp::Command)>>> + use<>> {
        let server = self.server_called(path, RUST_ANALYZER)?;
        let params = json!({
            "textDocument": { "uri": path_to_uri(path)? },
            "position": position,
        });
        let request = server.client.request::<Runnables>(params);
        let name = server.config.name.clone();
        Some(async move {
            let found = request.await?.unwrap_or_default();
            Ok(found
                .into_iter()
                .filter_map(|runnable| {
                    let command = lsp::Command {
                        title: runnable["label"].as_str()?.to_string(),
                        command: "rust-analyzer.runSingle".into(),
                        arguments: Some(vec![runnable]),
                    };
                    Some((name.clone(), command))
                })
                .collect())
        })
    }

    /// What is to change for `rule` to be done, by rust-analyzer: code
    /// of one shape made into code of another wherever it is in the
    /// project, or only in `within` when that is not empty. The rule is
    /// rust-analyzer's own, `search ==>> replace`, and its names are
    /// those that can be used at `position`.
    pub fn ssr(
        &self,
        path: &Path,
        position: lsp::Position,
        rule: &str,
        within: &[lsp::Range],
    ) -> Option<impl Future<Output = anyhow::Result<Option<lsp::WorkspaceEdit>>> + use<>> {
        let server = self.server_called(path, RUST_ANALYZER)?;
        let params = json!({
            "query": rule,
            "parseOnly": false,
            "textDocument": { "uri": path_to_uri(path)? },
            "position": position,
            "selections": within,
        });
        Some(server.client.request::<Ssr>(params))
    }

    /// Have rust-analyzer read the project again, as after a change to
    /// a `Cargo.toml` it did not see; or (`macros`) build its procedural
    /// macros again. Whether there was a rust-analyzer to ask.
    pub fn reload_rust(&self, path: &Path, macros: bool) -> bool {
        let Some(server) = self.server_called(path, RUST_ANALYZER) else {
            return false;
        };
        // On its way, and nothing waits for the answer.
        match macros {
            true => drop(server.client.request_kept::<RebuildProcMacros>(())),
            false => drop(server.client.request_kept::<ReloadWorkspace>(())),
        }
        true
    }

    /// The file that goes with `path`, by clangd: the header of a
    /// source file, or the source file of a header. `None` when clangd
    /// knows of none.
    pub fn source_or_header(
        &self,
        path: &Path,
    ) -> Option<impl Future<Output = anyhow::Result<Option<PathBuf>>> + use<>> {
        let server = self.server_called(path, CLANGD)?;
        let request = server
            .client
            .request::<SwitchSourceHeader>(lsp::TextDocumentIdentifier {
                uri: path_to_uri(path)?,
            });
        Some(async move {
            let other = request.await?.filter(|uri| !uri.is_empty());
            Ok(other
                .and_then(|uri| uri.parse::<lsp::Uri>().ok())
                .and_then(|uri| uri_to_path(&uri)))
        })
    }
}

// The questions about a type. What a server says of one goes back to it
// as it came: lsp-types reads less of it than a server may send.

enum PrepareTypes {}

impl lsp::request::Request for PrepareTypes {
    type Params = lsp::TypeHierarchyPrepareParams;
    type Result = Option<Vec<Value>>;
    const METHOD: &'static str = "textDocument/prepareTypeHierarchy";
}

enum Supertypes {}

impl lsp::request::Request for Supertypes {
    type Params = Value;
    type Result = Option<Vec<Value>>;
    const METHOD: &'static str = "typeHierarchy/supertypes";
}

enum Subtypes {}

impl lsp::request::Request for Subtypes {
    type Params = Value;
    type Result = Option<Vec<Value>>;
    const METHOD: &'static str = "typeHierarchy/subtypes";
}

/// The types a server named, each at its name. One that does not say
/// where it is is left out.
pub fn type_places(items: &[Value]) -> Vec<Place> {
    items
        .iter()
        .filter_map(|item| {
            let kind = serde_json::from_value(item["kind"].clone()).ok()?;
            let range = match &item["selectionRange"] {
                Value::Null => &item["range"],
                range => range,
            };
            Some(Place {
                label: Some(symbol_label(kind, item["name"].as_str()?, None)),
                location: lsp::Location {
                    uri: serde_json::from_value(item["uri"].clone()).ok()?,
                    range: serde_json::from_value(range.clone()).ok()?,
                },
            })
        })
        .collect()
}

/// Whether an action is of one of `kinds`, or of a kind under one: a
/// `source.organizeImports.go` is a `source.organizeImports`. A bare
/// command has no kind, and is of none.
fn of_kinds(action: &lsp::CodeActionOrCommand, kinds: &[lsp::CodeActionKind]) -> bool {
    let lsp::CodeActionOrCommand::CodeAction(action) = action else {
        return false;
    };
    let Some(kind) = action.kind.as_ref().map(lsp::CodeActionKind::as_str) else {
        return false;
    };
    kinds.iter().any(|wanted| {
        let wanted = wanted.as_str();
        wanted.is_empty()
            || kind
                .strip_prefix(wanted)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })
}

/// Whether med can show what a server asks to have shown: a file of this
/// machine in a tab, or a page of the web in the browser.
fn shows(uri: &lsp::Uri, external: bool) -> bool {
    let scheme = uri
        .scheme()
        .map(|scheme| scheme.as_str().to_ascii_lowercase());
    match scheme.as_deref() {
        Some("file") => !external && uri_to_path(uri).is_some_and(|path| path.is_file()),
        Some("http" | "https") => true,
        _ => false,
    }
}

/// The answer to `workspace/configuration`: for each item, the part of the
/// settings at its section, or all of them for an item with none.
fn configuration(settings: &Value, params: &Value) -> Value {
    let items = params["items"].as_array().map_or(&[][..], Vec::as_slice);
    Value::Array(
        items
            .iter()
            .map(|item| lsp_config::section(settings, item["section"].as_str()))
            .collect(),
    )
}

// ---- commands med runs itself -------------------------------------------

/// What a command a server asks the client to run comes to.
#[derive(Debug, PartialEq)]
pub enum ClientCommand {
    /// Ask for completions where the cursor is.
    Complete,
    /// Show the signature of what is called where the cursor is.
    Signature,
    /// Places to choose among.
    Locations(Vec<lsp::Location>),
    /// A program to run in a terminal, from a directory.
    Run {
        command: String,
        cwd: Option<PathBuf>,
    },
}

/// A word as a shell reads it.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// What `command` comes to, if it is one med runs itself rather than ask
/// a server to: `None` for the rest. A command med knows but cannot make
/// sense of is an error.
pub fn client_command(command: &lsp::Command) -> Option<Result<ClientCommand, String>> {
    let arguments = command.arguments.as_deref().unwrap_or_default();
    match command.command.as_str() {
        // The uri and position of the name, and its places.
        "rust-analyzer.showReferences" | "editor.action.showReferences" => {
            let locations = arguments
                .get(2)
                .cloned()
                .and_then(|value| serde_json::from_value::<Vec<lsp::Location>>(value).ok());
            Some(
                locations
                    .map(ClientCommand::Locations)
                    .ok_or_else(|| format!("{}: no places to show", command.command)),
            )
        }
        // rust-analyzer's runnable: cargo with its arguments, or a program
        // of its own, from where it says.
        "rust-analyzer.runSingle" => Some(
            runnable(arguments.first())
                .ok_or_else(|| format!("{}: nothing to run", command.command)),
        ),
        // What a completion asks for once it is put in, by the names
        // servers use for it whatever the editor.
        // One place, as a link to it or as the place itself.
        "rust-analyzer.gotoLocation" => {
            let place = arguments.first().and_then(|value| {
                let link = serde_json::from_value::<lsp::LocationLink>(value.clone());
                let link = link.map(|link| lsp::Location {
                    uri: link.target_uri,
                    range: link.target_selection_range,
                });
                link.or_else(|_| serde_json::from_value(value.clone())).ok()
            });
            Some(
                place
                    .map(|place| ClientCommand::Locations(vec![place]))
                    .ok_or_else(|| format!("{}: no place to go to", command.command)),
            )
        }
        "editor.action.triggerSuggest" => Some(Ok(ClientCommand::Complete)),
        "editor.action.triggerParameterHints" => Some(Ok(ClientCommand::Signature)),
        _ => None,
    }
}

fn runnable(runnable: Option<&Value>) -> Option<ClientCommand> {
    let args = &runnable?["args"];
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut words: Vec<String> = Vec::new();
    if let Some(env) = args["environment"].as_object() {
        for (name, value) in env {
            if let Some(value) = value.as_str() {
                words.push(format!("{name}={}", shell_word(value)));
            }
        }
    }
    let program_words: Vec<String> = match runnable?["kind"].as_str()? {
        "cargo" => {
            let mut all = vec![
                args["overrideCargo"]
                    .as_str()
                    .unwrap_or("cargo")
                    .to_string(),
            ];
            all.extend(strings(&args["cargoArgs"]));
            let executable = strings(&args["executableArgs"]);
            if !executable.is_empty() {
                all.push("--".into());
                all.extend(executable);
            }
            all
        }
        "shell" => {
            let mut all = vec![args["program"].as_str()?.to_string()];
            all.extend(strings(&args["args"]));
            all
        }
        _ => return None,
    };
    words.extend(program_words.iter().map(|w| shell_word(w)));
    let cwd = args["cwd"]
        .as_str()
        .or(args["workspaceRoot"].as_str())
        .map(PathBuf::from);
    Some(ClientCommand::Run {
        command: words.join(" "),
        cwd,
    })
}

// ---- semantic tokens ---------------------------------------------------

/// What a server can say of the tokens of a file.
#[derive(Clone, Debug, PartialEq)]
struct TokenCaps {
    /// What it calls the kinds of token it can tell apart.
    legend: Arc<lsp::SemanticTokensLegend>,
    /// Those of all of a file; then, only what changed of them since it
    /// was last asked (`delta`).
    full: bool,
    delta: bool,
    /// Those of a part of a file.
    range: bool,
}

fn semantic_caps(caps: &lsp::ServerCapabilities) -> Option<TokenCaps> {
    let options = match caps.semantic_tokens_provider.as_ref()? {
        lsp::SemanticTokensServerCapabilities::SemanticTokensOptions(options) => options,
        lsp::SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(options) => {
            &options.semantic_tokens_options
        }
    };
    let (full, delta) = match options.full.as_ref() {
        None | Some(lsp::SemanticTokensFullOptions::Bool(false)) => (false, false),
        Some(lsp::SemanticTokensFullOptions::Bool(true)) => (true, false),
        Some(lsp::SemanticTokensFullOptions::Delta { delta }) => (true, delta.unwrap_or(false)),
    };
    let range = options.range == Some(true);
    (full || range).then(|| TokenCaps {
        legend: Arc::new(options.legend.clone()),
        full,
        delta,
        range,
    })
}

/// A server's answer about the tokens of a file.
pub struct SemanticAnswer {
    pub server: ServerName,
    pub legend: Arc<lsp::SemanticTokensLegend>,
    pub tokens: SemanticTokens,
}

pub enum SemanticTokens {
    /// All of them, five numbers each, as the server sends them.
    All {
        result_id: Option<String>,
        data: Vec<u32>,
    },
    /// What changed since the answer asked about.
    Changes {
        result_id: Option<String>,
        edits: Vec<lsp::SemanticTokensEdit>,
    },
    /// Those of the part of the file asked about, and no others.
    Part { data: Vec<u32> },
    /// Nothing that can be used: they are to be asked for again.
    None,
}

fn flatten_tokens(tokens: &[lsp::SemanticToken]) -> Vec<u32> {
    tokens
        .iter()
        .flat_map(|t| {
            [
                t.delta_line,
                t.delta_start,
                t.length,
                t.token_type,
                t.token_modifiers_bitset,
            ]
        })
        .collect()
}

/// Make what changed of the numbers a server sent: each edit is of the
/// numbers as they were, so the last is made first.
pub fn apply_token_edits(data: &mut Vec<u32>, edits: &[lsp::SemanticTokensEdit]) {
    let mut edits: Vec<&lsp::SemanticTokensEdit> = edits.iter().collect();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.start));
    for edit in edits {
        let start = (edit.start as usize).min(data.len());
        let end = (start + edit.delete_count as usize).min(data.len());
        let inserted = edit.data.as_deref().map(flatten_tokens).unwrap_or_default();
        data.splice(start..end, inserted);
    }
}

/// One token, where it is: its line, the UTF-16 column it starts at, and
/// how long it is in UTF-16 units; its kind and modifiers as numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub line: u32,
    pub start: u32,
    pub length: u32,
    pub kind: u32,
    pub modifiers: u32,
}

/// The tokens the numbers a server sent stand for, each placed relative
/// to the one before it.
pub fn decode_tokens(data: &[u32]) -> Vec<Token> {
    let (mut line, mut start) = (0u32, 0u32);
    data.as_chunks::<5>()
        .0
        .iter()
        .map(|t| {
            if t[0] > 0 {
                line += t[0];
                start = t[1];
            } else {
                start += t[1];
            }
            Token {
                line,
                start,
                length: t[2],
                kind: t[3],
                modifiers: t[4],
            }
        })
        .collect()
}

/// The highlight a kind of token is drawn as, by the names the theme
/// knows tree-sitter's captures by; none for what is better left to the
/// syntax tree.
pub fn token_highlight(legend: &lsp::SemanticTokensLegend, token: &Token) -> Option<&'static str> {
    let kind = legend.token_types.get(token.kind as usize)?.as_str();
    let has =
        |modifier: &str| {
            legend.token_modifiers.iter().enumerate().any(|(bit, m)| {
                m.as_str() == modifier && bit < 32 && token.modifiers & (1 << bit) != 0
            })
        };
    Some(match kind {
        "type" | "class" | "interface" | "struct" | "typeParameter" | "typeAlias" | "union"
        | "trait" | "builtinType" | "selfTypeKeyword" => "type",
        "enum" => "enum",
        "enumMember" => "variant",
        "parameter" | "variable" if has("readonly") && has("static") => "constant",
        "parameter" | "variable" | "constParameter" => "variable",
        "selfKeyword" => "variable.special",
        "property" | "event" => "property",
        "function" | "method" | "macro" => "function",
        "keyword" | "modifier" => "keyword",
        "comment" if has("documentation") => "comment.doc",
        "comment" => "comment",
        "string" => "string",
        "number" => "number",
        "boolean" => "boolean",
        "regexp" => "string.regex",
        "escapeSequence" | "formatSpecifier" => "string.escape",
        "operator" => "operator",
        "decorator" | "attribute" | "builtinAttribute" | "derive" => "attribute",
        "label" | "lifetime" => "label",
        _ => return None,
    })
}

/// A place to choose among others, and what to call it in the list:
/// `None` for the line it is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub location: lsp::Location,
    pub label: Option<String>,
}

/// Every place an answer to "where is it" names, in its order, each once.
pub fn locations(response: lsp::GotoDefinitionResponse) -> Vec<lsp::Location> {
    let all = match response {
        lsp::GotoDefinitionResponse::Scalar(location) => vec![location],
        lsp::GotoDefinitionResponse::Array(locations) => locations,
        lsp::GotoDefinitionResponse::Link(links) => links
            .into_iter()
            .map(|link| lsp::Location {
                uri: link.target_uri,
                range: link.target_selection_range,
            })
            .collect(),
    };
    let mut seen = Vec::with_capacity(all.len());
    for location in all {
        if !seen.contains(&location) {
            seen.push(location);
        }
    }
    seen
}

/// What a kind of symbol is called.
fn symbol_kind_name(kind: lsp::SymbolKind) -> &'static str {
    match kind {
        lsp::SymbolKind::FILE => "file",
        lsp::SymbolKind::MODULE => "module",
        lsp::SymbolKind::NAMESPACE => "namespace",
        lsp::SymbolKind::PACKAGE => "package",
        lsp::SymbolKind::CLASS => "class",
        lsp::SymbolKind::METHOD => "method",
        lsp::SymbolKind::PROPERTY => "property",
        lsp::SymbolKind::FIELD => "field",
        lsp::SymbolKind::CONSTRUCTOR => "constructor",
        lsp::SymbolKind::ENUM => "enum",
        lsp::SymbolKind::INTERFACE => "interface",
        lsp::SymbolKind::FUNCTION => "function",
        lsp::SymbolKind::VARIABLE => "variable",
        lsp::SymbolKind::CONSTANT => "constant",
        lsp::SymbolKind::STRING => "string",
        lsp::SymbolKind::NUMBER => "number",
        lsp::SymbolKind::BOOLEAN => "boolean",
        lsp::SymbolKind::ARRAY => "array",
        lsp::SymbolKind::OBJECT => "object",
        lsp::SymbolKind::KEY => "key",
        lsp::SymbolKind::NULL => "null",
        lsp::SymbolKind::ENUM_MEMBER => "variant",
        lsp::SymbolKind::STRUCT => "struct",
        lsp::SymbolKind::EVENT => "event",
        lsp::SymbolKind::OPERATOR => "operator",
        lsp::SymbolKind::TYPE_PARAMETER => "type parameter",
        _ => "symbol",
    }
}

/// A symbol as a list calls it: its kind, and its name, after the name of
/// what it is in when there is one.
fn symbol_label(kind: lsp::SymbolKind, name: &str, container: Option<&str>) -> String {
    match container {
        Some(container) if !container.is_empty() => {
            format!("{} {container}.{name}", symbol_kind_name(kind))
        }
        _ => format!("{} {name}", symbol_kind_name(kind)),
    }
}

/// The symbols a server found in the project, each at its name; one it
/// gave no range for, at the top of its file.
pub fn workspace_symbol_places(response: lsp::WorkspaceSymbolResponse) -> Vec<Place> {
    match response {
        lsp::WorkspaceSymbolResponse::Flat(symbols) => symbols
            .into_iter()
            .map(|symbol| Place {
                label: Some(symbol_label(
                    symbol.kind,
                    &symbol.name,
                    symbol.container_name.as_deref(),
                )),
                location: symbol.location,
            })
            .collect(),
        lsp::WorkspaceSymbolResponse::Nested(symbols) => symbols
            .into_iter()
            .map(|symbol| Place {
                label: Some(symbol_label(
                    symbol.kind,
                    &symbol.name,
                    symbol.container_name.as_deref(),
                )),
                location: match symbol.location {
                    lsp::OneOf::Left(location) => location,
                    lsp::OneOf::Right(file) => lsp::Location {
                        uri: file.uri,
                        range: lsp::Range::default(),
                    },
                },
            })
            .collect(),
    }
}

/// What calls a function, each where it calls it.
pub fn incoming_places(calls: Vec<lsp::CallHierarchyIncomingCall>) -> Vec<Place> {
    calls
        .into_iter()
        .map(|call| Place {
            label: Some(symbol_label(call.from.kind, &call.from.name, None)),
            location: lsp::Location {
                range: call
                    .from_ranges
                    .first()
                    .copied()
                    .unwrap_or(call.from.selection_range),
                uri: call.from.uri,
            },
        })
        .collect()
}

/// What a function calls, each where it is defined.
pub fn outgoing_places(calls: Vec<lsp::CallHierarchyOutgoingCall>) -> Vec<Place> {
    calls
        .into_iter()
        .map(|call| Place {
            label: Some(symbol_label(call.to.kind, &call.to.name, None)),
            location: lsp::Location {
                uri: call.to.uri,
                range: call.to.selection_range,
            },
        })
        .collect()
}

/// The symbols of the file at `uri`, from the top of it down, each called
/// by its kind and name; one inside another is indented under it.
pub fn symbol_places(response: lsp::DocumentSymbolResponse, uri: &lsp::Uri) -> Vec<Place> {
    fn walk(
        symbols: &mut [lsp::DocumentSymbol],
        depth: usize,
        uri: &lsp::Uri,
        out: &mut Vec<Place>,
    ) {
        symbols.sort_by_key(|s| (s.range.start.line, s.range.start.character));
        for symbol in symbols {
            out.push(Place {
                location: lsp::Location {
                    uri: uri.clone(),
                    range: symbol.selection_range,
                },
                label: Some(format!(
                    "{}{} {}",
                    "  ".repeat(depth),
                    symbol_kind_name(symbol.kind),
                    symbol.name
                )),
            });
            if let Some(children) = &mut symbol.children {
                walk(children, depth + 1, uri, out);
            }
        }
    }
    let mut out = Vec::new();
    match response {
        lsp::DocumentSymbolResponse::Nested(mut symbols) => walk(&mut symbols, 0, uri, &mut out),
        lsp::DocumentSymbolResponse::Flat(mut symbols) => {
            symbols.sort_by_key(|s| {
                let start = s.location.range.start;
                (start.line, start.character)
            });
            out.extend(symbols.into_iter().map(|symbol| Place {
                label: Some(symbol_label(
                    symbol.kind,
                    &symbol.name,
                    symbol.container_name.as_deref(),
                )),
                location: symbol.location,
            }));
        }
    }
    out
}

/// One step of an edit a server asked for.
#[derive(Debug, PartialEq)]
pub enum EditStep {
    /// Change the text of a file.
    Text(PathBuf, Vec<lsp::TextEdit>),
    /// Make an empty file. If something is there, `keep` is to leave it
    /// and go on, `overwrite` to put the empty file in its place.
    Create {
        path: PathBuf,
        overwrite: bool,
        keep: bool,
    },
    /// Move a file or a directory, with the same for what is at `to`.
    Rename {
        from: PathBuf,
        to: PathBuf,
        overwrite: bool,
        keep: bool,
    },
    /// Delete what is there: asked for, but never done.
    Delete(PathBuf),
}

/// The steps of an edit a server asked for, in the order they are to be
/// made: with files made or moved between the changes to text, the order
/// is the server's; otherwise the changes of each file are one step.
pub fn edit_steps(edit: lsp::WorkspaceEdit) -> Vec<EditStep> {
    let operations = match edit.document_changes {
        Some(lsp::DocumentChanges::Operations(operations)) => operations,
        _ => {
            let files = edits_by_file(edit).into_iter();
            return files
                .map(|(path, edits)| EditStep::Text(path, edits))
                .collect();
        }
    };
    let plain = |edit: lsp::OneOf<lsp::TextEdit, lsp::AnnotatedTextEdit>| match edit {
        lsp::OneOf::Left(edit) => edit,
        lsp::OneOf::Right(annotated) => annotated.text_edit,
    };
    let step = |operation: lsp::DocumentChangeOperation| -> Option<EditStep> {
        use lsp::{DocumentChangeOperation as Operation, ResourceOp};
        Some(match operation {
            Operation::Edit(document) => {
                let path = uri_to_path(&document.text_document.uri)?;
                EditStep::Text(path, document.edits.into_iter().map(plain).collect())
            }
            Operation::Op(ResourceOp::Create(create)) => {
                let options = create.options.as_ref();
                EditStep::Create {
                    path: uri_to_path(&create.uri)?,
                    overwrite: options.and_then(|o| o.overwrite) == Some(true),
                    keep: options.and_then(|o| o.ignore_if_exists) == Some(true),
                }
            }
            Operation::Op(ResourceOp::Rename(rename)) => {
                let options = rename.options.as_ref();
                EditStep::Rename {
                    from: uri_to_path(&rename.old_uri)?,
                    to: uri_to_path(&rename.new_uri)?,
                    overwrite: options.and_then(|o| o.overwrite) == Some(true),
                    keep: options.and_then(|o| o.ignore_if_exists) == Some(true),
                }
            }
            Operation::Op(ResourceOp::Delete(delete)) => {
                EditStep::Delete(uri_to_path(&delete.uri)?)
            }
        })
    };
    operations.into_iter().filter_map(step).collect()
}

/// Whether one of `filters`, which a server gave for the files it is to
/// be told of, is for `path`, a directory or not.
fn file_filtered(filters: &[lsp::FileOperationFilter], path: &Path, dir: bool) -> bool {
    filters.iter().any(|filter| {
        let pattern = &filter.pattern;
        let kind = match pattern.matches {
            Some(lsp::FileOperationPatternKind::File) => !dir,
            Some(lsp::FileOperationPatternKind::Folder) => dir,
            None => true,
        };
        let any_case = pattern.options.as_ref().and_then(|o| o.ignore_case) == Some(true);
        let glob = globset::GlobBuilder::new(&pattern.glob)
            .literal_separator(true)
            .case_insensitive(any_case)
            .build();
        kind && filter
            .scheme
            .as_deref()
            .is_none_or(|scheme| scheme == "file")
            && glob.is_ok_and(|glob| glob.compile_matcher().is_match(path))
    })
}

/// The changes to text a server asked for, file by file. Files made,
/// moved or deleted between them are left out: see [`edit_steps`].
pub fn edits_by_file(edit: lsp::WorkspaceEdit) -> Vec<(PathBuf, Vec<lsp::TextEdit>)> {
    let mut files: Vec<(PathBuf, Vec<lsp::TextEdit>)> = Vec::new();
    let mut add = |uri: &lsp::Uri, edits: Vec<lsp::TextEdit>| {
        let Some(path) = uri_to_path(uri) else {
            return;
        };
        match files.iter_mut().find(|(known, _)| *known == path) {
            Some((_, known)) => known.extend(edits),
            None => files.push((path, edits)),
        }
    };
    let plain = |edit: lsp::OneOf<lsp::TextEdit, lsp::AnnotatedTextEdit>| match edit {
        lsp::OneOf::Left(edit) => edit,
        lsp::OneOf::Right(annotated) => annotated.text_edit,
    };
    match edit.document_changes {
        Some(lsp::DocumentChanges::Edits(documents)) => {
            for document in documents {
                let edits = document.edits.into_iter().map(plain).collect();
                add(&document.text_document.uri, edits);
            }
        }
        Some(lsp::DocumentChanges::Operations(operations)) => {
            for operation in operations {
                if let lsp::DocumentChangeOperation::Edit(document) = operation {
                    let edits = document.edits.into_iter().map(plain).collect();
                    add(&document.text_document.uri, edits);
                }
            }
        }
        None => {
            for (uri, edits) in edit.changes.into_iter().flatten() {
                add(&uri, edits);
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_roundtrip() {
        let path = Path::new("/tmp/my dir/檔案 #1.rs");
        let uri = path_to_uri(path).unwrap();
        assert_eq!(
            uri.as_str(),
            "file:///tmp/my%20dir/%E6%AA%94%E6%A1%88%20%231.rs"
        );
        assert_eq!(uri_to_path(&uri).unwrap(), path);
    }

    /// A file opened before the environment is there waits for it, keeps
    /// its latest text, and gets the server found on that environment's
    /// PATH, not med's.
    #[cfg(unix)]
    #[gpui::test]
    fn servers_wait_for_the_environment(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("med-lsp-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let server = dir.join("rust-analyzer");
        std::fs::write(&server, "#!/bin/sh\nexec cat >/dev/null\n").unwrap();
        std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();
        let file = dir.join("main.rs");
        let lang = crate::syntax::lang_for_path(&file).unwrap();

        let cell = Arc::new(EnvCell::default());
        let store = cx.new(|_| LspStore::with_env(dir.clone(), true, cell.clone()));
        store.update(cx, |store, cx| {
            store.open(&file, lang, "fn main() {}".into(), cx)
        });
        store.update(cx, |store, cx| {
            store.change(&file, 1, Vec::new(), || "fn main() { 1; }".into(), cx);
        });
        store.read_with(cx, |store, _| {
            assert_eq!(
                store.status(&file).as_deref(),
                Some("loading the environment")
            );
            assert_eq!(store.waiting[&file].1, "fn main() { 1; }");
        });

        let path = format!("{}:/usr/bin:/bin", dir.display());
        cell.set(ProjectEnv::from_vars([("PATH", path.as_str())]));
        store.update(cx, |store, cx| store.env_ready(cx));
        store.read_with(cx, |store, _| {
            assert!(store.waiting.is_empty());
            assert_eq!(
                store.status(&file).as_deref(),
                Some("rust-analyzer: starting")
            );
        });

        store.update(cx, |store, cx| store.restart(cx));
        store.read_with(cx, |store, _| assert_eq!(store.status(&file), None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Every server that offers completions is asked, but after a trigger
    /// only those that registered it; with none offering them, the first,
    /// once all are ready.
    #[test]
    fn completions_are_asked_of_every_server() {
        let ts: &[char] = &['.', '"'];
        let tailwind: &[char] = &['"', ' ', '-'];
        let servers = [(true, ts), (false, &[][..]), (true, tailwind)];
        assert_eq!(completion_askees(&servers, None, true), [0, 2]);
        assert_eq!(completion_askees(&servers, Some('.'), true), [0]);
        assert_eq!(completion_askees(&servers, Some('-'), true), [2]);
        assert_eq!(completion_askees(&servers, Some('"'), false), [0, 2]);
        assert!(completion_askees(&servers, Some('('), true).is_empty());

        let silent = [(false, &[][..]), (false, &[][..])];
        assert_eq!(completion_askees(&silent, None, true), [0]);
        assert!(completion_askees(&silent, None, false).is_empty());
        assert!(completion_askees(&silent, Some('.'), true).is_empty());
        assert!(completion_askees(&[], None, true).is_empty());
    }

    /// Each server's items, in the order they were asked, with its place;
    /// one that gave nothing or failed leaves the others'.
    #[test]
    fn completions_of_every_server_are_merged() {
        let item = |label: &str| lsp::CompletionItem {
            label: label.into(),
            ..Default::default()
        };
        let answers = vec![
            Some(lsp::CompletionResponse::Array(vec![item("useState")])),
            None,
            Some(lsp::CompletionResponse::List(lsp::CompletionList {
                is_incomplete: true,
                items: vec![item("bg-red-500"), item("flex")],
            })),
        ];
        let merged: Vec<_> = completion_items(answers)
            .into_iter()
            .map(|(rank, item)| (rank, item.label))
            .collect();
        assert_eq!(
            merged,
            [
                (0, "useState".to_string()),
                (2, "bg-red-500".to_string()),
                (2, "flex".to_string()),
            ]
        );
    }

    fn range(line: u32, character: u32) -> lsp::Range {
        let at = lsp::Position { line, character };
        lsp::Range { start: at, end: at }
    }

    /// Every place, from any of the three shapes of answer, in its order
    /// and each once; a link goes to the name it targets.
    #[test]
    fn locations_of_every_shape() {
        let uri: lsp::Uri = "file:///p/a.rs".parse().unwrap();
        let at = |line| lsp::Location {
            uri: uri.clone(),
            range: range(line, 0),
        };
        assert_eq!(
            locations(lsp::GotoDefinitionResponse::Scalar(at(1))),
            [at(1)]
        );
        assert_eq!(
            locations(lsp::GotoDefinitionResponse::Array(vec![
                at(3),
                at(1),
                at(3)
            ])),
            [at(3), at(1)]
        );
        let link = lsp::LocationLink {
            origin_selection_range: None,
            target_uri: uri.clone(),
            target_range: range(4, 0),
            target_selection_range: range(5, 2),
        };
        assert_eq!(
            locations(lsp::GotoDefinitionResponse::Link(vec![link])),
            [lsp::Location {
                uri: uri.clone(),
                range: range(5, 2)
            }]
        );
    }

    /// A tree of symbols is listed from the top of the file down, each
    /// under the one it is in, at its name; a flat list says what each is
    /// in.
    #[test]
    fn symbols_of_a_file() {
        let uri: lsp::Uri = "file:///p/a.rs".parse().unwrap();
        #[allow(deprecated)]
        let symbol = |name: &str, kind, line, children| lsp::DocumentSymbol {
            name: name.into(),
            detail: None,
            kind,
            tags: None,
            deprecated: None,
            range: range(line, 0),
            selection_range: range(line, 4),
            children,
        };
        let tree = vec![
            symbol("main", lsp::SymbolKind::FUNCTION, 9, None),
            symbol(
                "Point",
                lsp::SymbolKind::STRUCT,
                1,
                Some(vec![
                    symbol("y", lsp::SymbolKind::FIELD, 3, None),
                    symbol("x", lsp::SymbolKind::FIELD, 2, None),
                ]),
            ),
        ];
        let places = symbol_places(lsp::DocumentSymbolResponse::Nested(tree), &uri);
        let listed: Vec<_> = places
            .iter()
            .map(|p| (p.label.as_deref().unwrap(), p.location.range.start.line))
            .collect();
        assert_eq!(
            listed,
            [
                ("struct Point", 1),
                ("  field x", 2),
                ("  field y", 3),
                ("function main", 9),
            ]
        );
        assert_eq!(places[0].location.range, range(1, 4));

        #[allow(deprecated)]
        let flat = |name: &str, container: Option<&str>, line| lsp::SymbolInformation {
            name: name.into(),
            kind: lsp::SymbolKind::METHOD,
            tags: None,
            deprecated: None,
            location: lsp::Location {
                uri: uri.clone(),
                range: range(line, 0),
            },
            container_name: container.map(Into::into),
        };
        let places = symbol_places(
            lsp::DocumentSymbolResponse::Flat(vec![
                flat("draw", Some("Shape"), 7),
                flat("new", None, 2),
            ]),
            &uri,
        );
        let labels: Vec<_> = places.iter().map(|p| p.label.clone().unwrap()).collect();
        assert_eq!(labels, ["method new", "method Shape.draw"]);
    }

    /// The symbols a server found in the project, each at its name, or at
    /// the top of its file when it gave no range.
    #[test]
    fn symbols_of_the_project() {
        let uri: lsp::Uri = "file:///p/a.rs".parse().unwrap();
        #[allow(deprecated)]
        let flat = lsp::WorkspaceSymbolResponse::Flat(vec![lsp::SymbolInformation {
            name: "draw".into(),
            kind: lsp::SymbolKind::METHOD,
            tags: None,
            deprecated: None,
            location: lsp::Location {
                uri: uri.clone(),
                range: range(7, 4),
            },
            container_name: Some("Shape".into()),
        }]);
        let places = workspace_symbol_places(flat);
        assert_eq!(places[0].label.as_deref(), Some("method Shape.draw"));
        assert_eq!(places[0].location.range, range(7, 4));

        let nested = lsp::WorkspaceSymbolResponse::Nested(vec![lsp::WorkspaceSymbol {
            name: "Point".into(),
            kind: lsp::SymbolKind::STRUCT,
            tags: None,
            container_name: None,
            location: lsp::OneOf::Right(lsp::WorkspaceLocation { uri: uri.clone() }),
            data: None,
        }]);
        let places = workspace_symbol_places(nested);
        assert_eq!(places[0].label.as_deref(), Some("struct Point"));
        assert_eq!(places[0].location.range, lsp::Range::default());
    }

    /// A caller is listed where it calls; a callee where it is defined.
    #[test]
    fn calls_are_places() {
        let item = |name: &str, file: &str, line| lsp::CallHierarchyItem {
            name: name.into(),
            kind: lsp::SymbolKind::FUNCTION,
            tags: None,
            detail: None,
            uri: file.parse().unwrap(),
            range: range(line, 0),
            selection_range: range(line, 3),
            data: None,
        };
        let incoming = incoming_places(vec![
            lsp::CallHierarchyIncomingCall {
                from: item("main", "file:///p/main.c", 4),
                from_ranges: vec![range(6, 8), range(7, 8)],
            },
            lsp::CallHierarchyIncomingCall {
                from: item("test", "file:///p/test.c", 1),
                from_ranges: Vec::new(),
            },
        ]);
        let listed: Vec<_> = incoming
            .iter()
            .map(|p| {
                (
                    p.label.as_deref().unwrap(),
                    p.location.uri.as_str(),
                    p.location.range,
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                ("function main", "file:///p/main.c", range(6, 8)),
                ("function test", "file:///p/test.c", range(1, 3)),
            ]
        );

        let outgoing = outgoing_places(vec![lsp::CallHierarchyOutgoingCall {
            to: item("add", "file:///p/add.c", 0),
            from_ranges: vec![range(6, 8)],
        }]);
        assert_eq!(outgoing[0].label.as_deref(), Some("function add"));
        assert_eq!(outgoing[0].location.uri.as_str(), "file:///p/add.c");
        assert_eq!(outgoing[0].location.range, range(0, 3));
    }

    /// Each token is placed relative to the one before it: on the same
    /// line, from its start; on a later one, from the start of the line.
    #[test]
    fn tokens_are_placed_from_the_one_before() {
        let data = [0, 4, 3, 1, 0, 0, 5, 2, 0, 1, 2, 1, 4, 2, 0];
        let placed: Vec<_> = decode_tokens(&data)
            .iter()
            .map(|t| (t.line, t.start, t.length, t.kind, t.modifiers))
            .collect();
        assert_eq!(placed, [(0, 4, 3, 1, 0), (0, 9, 2, 0, 1), (2, 1, 4, 2, 0)]);
        // A last token cut short is no token.
        assert_eq!(decode_tokens(&data[..13]).len(), 2);
    }

    /// What changed is made last first, as each edit is of the numbers
    /// as they were.
    #[test]
    fn what_changed_of_the_tokens_is_made() {
        let token = |n| lsp::SemanticToken {
            delta_line: n,
            delta_start: n,
            length: n,
            token_type: n,
            token_modifiers_bitset: n,
        };
        let mut data: Vec<u32> = (0..15).collect();
        let edits = [
            lsp::SemanticTokensEdit {
                start: 0,
                delete_count: 5,
                data: Some(vec![token(9)]),
            },
            lsp::SemanticTokensEdit {
                start: 10,
                delete_count: 5,
                data: None,
            },
        ];
        apply_token_edits(&mut data, &edits);
        assert_eq!(data, [9, 9, 9, 9, 9, 5, 6, 7, 8, 9]);
        // Past the end, an edit adds at the end.
        apply_token_edits(
            &mut data,
            &[lsp::SemanticTokensEdit {
                start: 99,
                delete_count: 5,
                data: Some(vec![token(1)]),
            }],
        );
        assert_eq!(data.len(), 15);
    }

    /// A kind of token is drawn as the capture the theme knows for it, its
    /// modifiers telling some apart; one better left to the syntax tree is
    /// not drawn at all.
    #[test]
    fn tokens_are_drawn_as_captures() {
        let legend = lsp::SemanticTokensLegend {
            token_types: ["struct", "variable", "comment", "punctuation", "method"]
                .into_iter()
                .map(lsp::SemanticTokenType::new)
                .collect(),
            token_modifiers: ["readonly", "static", "documentation"]
                .into_iter()
                .map(lsp::SemanticTokenModifier::new)
                .collect(),
        };
        let token = |kind, modifiers| Token {
            line: 0,
            start: 0,
            length: 1,
            kind,
            modifiers,
        };
        let drawn = |kind, modifiers| token_highlight(&legend, &token(kind, modifiers));
        assert_eq!(drawn(0, 0), Some("type"));
        assert_eq!(drawn(1, 0), Some("variable"));
        assert_eq!(drawn(1, 0b011), Some("constant"));
        assert_eq!(drawn(2, 0b100), Some("comment.doc"));
        assert_eq!(drawn(3, 0), None);
        assert_eq!(drawn(4, 0), Some("function"));
        assert_eq!(drawn(9, 0), None);
    }

    /// rust-analyzer's lenses: the places of a name, to choose among, and
    /// a test to run, as a shell would read it; any other command is the
    /// server's.
    #[test]
    fn commands_med_runs_itself() {
        let command = |name: &str, arguments: Value| lsp::Command {
            title: "t".into(),
            command: name.into(),
            arguments: Some(arguments.as_array().unwrap().clone()),
        };
        let place = json!({ "uri": "file:///p/a.rs", "range": {
            "start": { "line": 3, "character": 4 }, "end": { "line": 3, "character": 7 } } });
        let shown = client_command(&command(
            "rust-analyzer.showReferences",
            json!(["file:///p/a.rs", { "line": 0, "character": 0 }, [place]]),
        ));
        match shown {
            Some(Ok(ClientCommand::Locations(locations))) => {
                assert_eq!(locations.len(), 1);
                assert_eq!(locations[0].range.start.line, 3);
            }
            other => panic!("{other:?}"),
        }

        let run = client_command(&command(
            "rust-analyzer.runSingle",
            json!([{ "label": "test it", "kind": "cargo", "args": {
                "cwd": "/p",
                "cargoArgs": ["test", "--package", "med", "--lib"],
                "executableArgs": ["tests::it", "--exact", "--nocapture"],
                "environment": { "RUST_BACKTRACE": "short" },
            } }]),
        ));
        assert_eq!(
            run,
            Some(Ok(ClientCommand::Run {
                command: "RUST_BACKTRACE=short cargo test --package med --lib -- \
                          tests::it --exact --nocapture"
                    .into(),
                cwd: Some(PathBuf::from("/p")),
            }))
        );
        let shell = client_command(&command(
            "rust-analyzer.runSingle",
            json!([{ "label": "x", "kind": "shell", "args": {
                "program": "my tool", "args": ["it's"], "cwd": "/p" } }]),
        ));
        assert_eq!(
            shell,
            Some(Ok(ClientCommand::Run {
                command: "'my tool' 'it'\\''s'".into(),
                cwd: Some(PathBuf::from("/p")),
            }))
        );
        assert!(matches!(
            client_command(&command("rust-analyzer.runSingle", json!([]))),
            Some(Err(_))
        ));
        assert_eq!(client_command(&command("clangd.applyFix", json!([]))), None);

        // One place to go to, as a link to it or as the place itself.
        let range = json!({
            "start": { "line": 3, "character": 1 },
            "end": { "line": 3, "character": 4 },
        });
        let link = json!({
            "targetUri": "file:///p/a.rs",
            "targetRange": range,
            "targetSelectionRange": range,
        });
        let place = json!({ "uri": "file:///p/a.rs", "range": range });
        for argument in [link, place] {
            let goes = client_command(&command("rust-analyzer.gotoLocation", json!([argument])));
            let Some(Ok(ClientCommand::Locations(places))) = goes else {
                panic!("no place to go to: {goes:?}");
            };
            assert_eq!(places.len(), 1);
            assert_eq!(places[0].uri.as_str(), "file:///p/a.rs");
            assert_eq!(places[0].range.start, lsp::Position::new(3, 1));
        }
        assert!(matches!(
            client_command(&command("rust-analyzer.gotoLocation", json!([]))),
            Some(Err(_))
        ));
    }

    #[test]
    fn what_a_server_can_say_of_tokens() {
        let caps = |provider: Value| -> Option<TokenCaps> {
            let caps = json!({ "semanticTokensProvider": provider });
            semantic_caps(&serde_json::from_value(caps).unwrap())
        };
        let legend = json!({ "tokenTypes": ["keyword"], "tokenModifiers": [] });
        let said = |full: bool, delta: bool, range: bool| {
            Some(TokenCaps {
                legend: Arc::new(serde_json::from_value(legend.clone()).unwrap()),
                full,
                delta,
                range,
            })
        };
        let all = json!({ "legend": legend, "full": { "delta": true }, "range": true });
        assert_eq!(caps(all), said(true, true, true));
        let whole = json!({ "legend": legend, "full": true });
        assert_eq!(caps(whole), said(true, false, false));
        // One that tells only those of a part is asked for a part.
        let part = json!({ "legend": legend, "range": true });
        assert_eq!(caps(part), said(false, false, true));
        let neither = json!({ "legend": legend, "full": false });
        assert_eq!(caps(neither), None);
    }

    #[test]
    fn the_types_a_server_names() {
        let at = json!({ "start": { "line": 3, "character": 1 },
                         "end": { "line": 3, "character": 4 } });
        let whole = json!({ "start": { "line": 2, "character": 0 },
                            "end": { "line": 9, "character": 0 } });
        let places = type_places(&[
            // More tags than lsp-types reads, and its name before the
            // whole of it.
            json!({ "name": "Shape", "kind": 11, "tags": [1, 1], "uri": "file:///p/a.rs",
                    "range": whole, "selectionRange": at }),
            json!({ "name": "Circle", "kind": 23, "uri": "file:///p/b.rs", "range": whole }),
            // One that does not say where it is.
            json!({ "name": "Lost", "kind": 5 }),
        ]);
        let labels: Vec<_> = places.iter().map(|p| p.label.clone().unwrap()).collect();
        assert_eq!(labels, ["interface Shape", "struct Circle"]);
        let lines: Vec<u32> = places.iter().map(|p| p.location.range.start.line).collect();
        assert_eq!(lines, [3, 2]);
        assert_eq!(
            uri_to_path(&"file:///p/a%23b.rs#L12".parse().unwrap()),
            Some(PathBuf::from("/p/a#b.rs"))
        );
    }

    #[test]
    fn the_steps_of_an_edit_and_the_files_asked_about() {
        let edit = |value: Value| -> lsp::WorkspaceEdit { serde_json::from_value(value).unwrap() };
        let at =
            json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } });
        let insert = |text: &str| lsp::TextEdit {
            range: serde_json::from_value(at.clone()).unwrap(),
            new_text: text.to_string(),
        };
        // With files made and moved, the steps are in the server's order,
        // the changes of one file not put together.
        let steps = edit_steps(edit(json!({ "documentChanges": [
            { "kind": "create", "uri": "file:///p/new.rs", "options": { "ignoreIfExists": true } },
            { "textDocument": { "uri": "file:///p/new.rs", "version": null },
              "edits": [{ "range": at, "newText": "a" }] },
            { "kind": "rename", "oldUri": "file:///p/new.rs", "newUri": "file:///p/q/kept.rs",
              "options": { "overwrite": true } },
            { "textDocument": { "uri": "file:///p/q/kept.rs", "version": null },
              "edits": [{ "range": at, "newText": "b" }] },
            { "kind": "delete", "uri": "file:///p/old.rs" },
        ] })));
        let path = PathBuf::from;
        assert_eq!(
            steps,
            [
                EditStep::Create {
                    path: path("/p/new.rs"),
                    overwrite: false,
                    keep: true
                },
                EditStep::Text(path("/p/new.rs"), vec![insert("a")]),
                EditStep::Rename {
                    from: path("/p/new.rs"),
                    to: path("/p/q/kept.rs"),
                    overwrite: true,
                    keep: false,
                },
                EditStep::Text(path("/p/q/kept.rs"), vec![insert("b")]),
                EditStep::Delete(path("/p/old.rs")),
            ]
        );
        // Without, the changes of each file are one step.
        let steps = edit_steps(edit(json!({ "changes": {
            "file:///p/a.rs": [{ "range": at, "newText": "a" }, { "range": at, "newText": "b" }],
        } })));
        assert_eq!(
            steps,
            [EditStep::Text(
                path("/p/a.rs"),
                vec![insert("a"), insert("b")]
            )]
        );

        let filters = |value: Value| -> Vec<lsp::FileOperationFilter> {
            serde_json::from_value(value).unwrap()
        };
        let rust = filters(json!([
            { "scheme": "file", "pattern": { "glob": "**/*.rs", "matches": "file" } },
            { "pattern": { "glob": "**/SRC", "matches": "folder", "options": { "ignoreCase": true } } },
        ]));
        assert!(file_filtered(&rust, Path::new("/p/src/a.rs"), false));
        assert!(!file_filtered(&rust, Path::new("/p/src/a.rs"), true));
        assert!(!file_filtered(&rust, Path::new("/p/src/a.txt"), false));
        assert!(file_filtered(&rust, Path::new("/p/src"), true));
        assert!(!file_filtered(&rust, Path::new("/p/src"), false));
        let other = filters(json!([{ "scheme": "untitled", "pattern": { "glob": "**" } }]));
        assert!(!file_filtered(&other, Path::new("/p/a.rs"), false));
    }

    #[test]
    fn actions_of_the_kinds_asked_for() {
        let action = |kind: Option<&str>| {
            lsp::CodeActionOrCommand::CodeAction(lsp::CodeAction {
                title: "x".into(),
                kind: kind.map(|kind| lsp::CodeActionKind::from(kind.to_string())),
                ..Default::default()
            })
        };
        let kinds = |names: &[&str]| -> Vec<lsp::CodeActionKind> {
            let kind = |name: &&str| lsp::CodeActionKind::from(name.to_string());
            names.iter().map(kind).collect()
        };
        let fix = kinds(&["quickfix"]);
        assert!(of_kinds(&action(Some("quickfix")), &fix));
        assert!(of_kinds(&action(Some("quickfix.unused")), &fix));
        // Not a kind under it: only a name that starts as it does.
        assert!(!of_kinds(&action(Some("quickfixes")), &fix));
        assert!(!of_kinds(&action(Some("refactor")), &fix));
        assert!(!of_kinds(&action(None), &fix));
        let command = lsp::CodeActionOrCommand::Command(lsp::Command::default());
        assert!(!of_kinds(&command, &fix));
        let source = kinds(&["source.organizeImports", "source.fixAll"]);
        assert!(of_kinds(&action(Some("source.fixAll.eslint")), &source));
        assert!(!of_kinds(&action(Some("source")), &source));
    }

    /// Each item asked for gets its section of the settings, or all of them.
    #[test]
    fn answers_for_the_configuration() {
        let settings = json!({ "python": { "analysis": { "strict": true } }, "validate": "on" });
        let params = json!({ "items": [
            { "section": "python.analysis" },
            { "scopeUri": "file:///p/a.js" },
            { "section": "nothing" },
        ] });
        assert_eq!(
            configuration(&settings, &params),
            json!([{ "strict": true }, settings, null])
        );
    }

    /// Every server set up for a file's language serves it, one of each
    /// group of med's own, in the order they were set up; one turned off
    /// does not.
    #[cfg(unix)]
    #[gpui::test]
    fn a_file_has_every_server_of_its_language(cx: &mut gpui::TestAppContext) {
        use crate::lsp_config::LspConfig;
        use gpui::AppContext as _;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("med-lsp-many-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for program in [
            "typescript-language-server",
            "eslint-ls",
            "tailwind-ls",
            "off-ls",
        ] {
            let server = dir.join(program);
            std::fs::write(&server, "#!/bin/sh\nexec cat >/dev/null\n").unwrap();
            std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:/usr/bin:/bin", dir.display());
        let cell = EnvCell::ready(ProjectEnv::from_vars([("PATH", path.as_str())]));
        cx.update(|cx| {
            crate::script::init(cx);
            let program = r#"
                (lsp-server "eslint" :command "eslint-ls" :languages '("typescript"))
                (lsp-server "tailwind" :command "tailwind-ls" :languages '("typescript" "css"))
                (lsp-server "off" :command "off-ls" :languages '("typescript") :enabled false)
                (lsp-server "missing" :command "not-there-ls" :languages '("typescript"))
            "#;
            crate::script::eval(program, cx).unwrap();
            assert!(cx.has_global::<LspConfig>());
        });

        let file = dir.join("a.ts");
        let lang = crate::syntax::lang_for_path(&file).unwrap();
        let store = cx.new(|_| LspStore::with_env(dir.clone(), true, cell));
        store.update(cx, |store, cx| {
            store.open(&file, lang, "let a = 1".into(), cx)
        });
        store.read_with(cx, |store, _| {
            assert_eq!(
                store.status(&file).as_deref(),
                Some("typescript-language-server: starting, eslint: starting, tailwind: starting")
            );
            assert!(store.failed.is_empty());
        });

        // What each server says of a file is its own, and all are shown.
        let diagnostic = |message: &str| lsp::Diagnostic {
            message: message.into(),
            ..Default::default()
        };
        store.update(cx, |store, _| {
            store.publish("eslint", file.clone(), vec![diagnostic("unused")]);
            store.publish(
                "typescript-language-server",
                file.clone(),
                vec![diagnostic("type")],
            );
            store.publish("eslint", file.clone(), vec![diagnostic("semicolon")]);
            let messages: Vec<_> = store
                .diagnostics(&file)
                .iter()
                .map(|d| &d.message)
                .collect();
            assert_eq!(messages, ["semicolon", "type"]);
        });
        store.update(cx, |store, cx| store.restart(cx));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
