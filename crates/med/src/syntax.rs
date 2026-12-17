//! Languages and tree-sitter highlighting.
//!
//! Grammars and highlight queries come from gpui-component's language
//! registry (plus a few of our own); parsing and querying run directly
//! against the editor's rope.

use gpui::component::highlighter::LanguageRegistry;
use med_core::{Buffer, Edit};
use ropey::Rope;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use tree_sitter::{InputEdit, Node, Parser, Point, Query, QueryCursor, StreamingIterator, Tree};

pub struct LangInfo {
    /// Shown in the status bar, and given by `buffer-language`.
    pub name: &'static str,
    /// The grammar it is parsed and highlighted with, by its name in
    /// [`load_grammar`]: the language's own name, or another's that reads
    /// it as well (Verilog as SystemVerilog).
    pub grammar: &'static str,
    /// LSP `languageId`.
    pub lsp_id: &'static str,
    pub extensions: &'static [&'static str],
    pub filenames: &'static [&'static str],
    pub line_comment: Option<&'static str>,
    pub tab_width: usize,
    pub expand_tab: bool,
}

const fn lang(
    name: &'static str,
    lsp_id: &'static str,
    extensions: &'static [&'static str],
    line_comment: Option<&'static str>,
    tab_width: usize,
) -> LangInfo {
    LangInfo {
        name,
        grammar: name,
        lsp_id,
        extensions,
        filenames: &[],
        line_comment,
        tab_width,
        expand_tab: true,
    }
}

static LANGS: &[LangInfo] = &[
    lang("rust", "rust", &["rs"], Some("//"), 4),
    LangInfo {
        filenames: &["Cargo.lock", "uv.lock"],
        ..lang("toml", "toml", &["toml"], Some("#"), 2)
    },
    lang("json", "json", &["json", "jsonc", "json5"], None, 2),
    lang("markdown", "markdown", &["md", "markdown", "mdx"], None, 2),
    lang("python", "python", &["py", "pyi"], Some("#"), 4),
    lang(
        "javascript",
        "javascript",
        &["js", "mjs", "cjs", "jsx"],
        Some("//"),
        2,
    ),
    lang(
        "typescript",
        "typescript",
        &["ts", "mts", "cts"],
        Some("//"),
        2,
    ),
    lang("tsx", "typescriptreact", &["tsx"], Some("//"), 2),
    LangInfo {
        expand_tab: false,
        ..lang("go", "go", &["go"], Some("//"), 4)
    },
    lang("c", "c", &["c", "h"], Some("//"), 4),
    lang(
        "cpp",
        "cpp",
        &["cpp", "cc", "cxx", "hpp", "hh", "hxx", "mm"],
        Some("//"),
        4,
    ),
    LangInfo {
        filenames: &[".bashrc", ".zshrc", ".profile", ".envrc"],
        ..lang("bash", "shellscript", &["sh", "bash", "zsh"], Some("#"), 2)
    },
    lang("html", "html", &["html", "htm"], None, 2),
    lang("css", "css", &["css", "scss"], None, 2),
    lang("yaml", "yaml", &["yaml", "yml"], Some("#"), 2),
    lang("lua", "lua", &["lua"], Some("--"), 2),
    lang("mlisp", "mlisp", &["mlisp"], Some(";"), 2),
    lang("zig", "zig", &["zig"], Some("//"), 4),
    LangInfo {
        filenames: &["flake.lock"],
        ..lang("nix", "nix", &["nix"], Some("#"), 2)
    },
    lang("swift", "swift", &["swift"], Some("//"), 4),
    lang("java", "java", &["java"], Some("//"), 4),
    lang("kotlin", "kotlin", &["kt", "kts"], Some("//"), 4),
    lang("ruby", "ruby", &["rb"], Some("#"), 2),
    lang("php", "php", &["php"], Some("//"), 4),
    lang("sql", "sql", &["sql"], Some("--"), 2),
    lang("csharp", "csharp", &["cs"], Some("//"), 4),
    lang("scala", "scala", &["scala", "sc"], Some("//"), 2),
    lang("elixir", "elixir", &["ex", "exs"], Some("#"), 2),
    lang("proto", "proto", &["proto"], Some("//"), 2),
    lang("graphql", "graphql", &["graphql", "gql"], Some("#"), 2),
    lang("svelte", "svelte", &["svelte"], None, 2),
    lang("astro", "astro", &["astro"], None, 2),
    lang("diff", "diff", &["diff", "patch"], None, 4),
    LangInfo {
        filenames: &["CMakeLists.txt"],
        ..lang("cmake", "cmake", &["cmake"], Some("#"), 2)
    },
    LangInfo {
        filenames: &["Makefile", "makefile", "GNUmakefile"],
        expand_tab: false,
        ..lang("make", "makefile", &["mk"], Some("#"), 4)
    },
    // SystemVerilog is a superset of Verilog: one grammar reads both.
    LangInfo {
        grammar: "systemverilog",
        ..lang("verilog", "verilog", &["v", "vh"], Some("//"), 2)
    },
    lang(
        "systemverilog",
        "systemverilog",
        &["sv", "svh"],
        Some("//"),
        2,
    ),
    lang("vhdl", "vhdl", &["vhd", "vhdl"], Some("--"), 2),
    lang("haskell", "haskell", &["hs"], Some("--"), 2),
    lang("ocaml", "ocaml", &["ml"], None, 2),
    lang("ocaml-interface", "ocaml.interface", &["mli"], None, 2),
    LangInfo {
        filenames: &["Dockerfile", "Containerfile"],
        ..lang(
            "dockerfile",
            "dockerfile",
            &["dockerfile", "containerfile"],
            Some("#"),
            4,
        )
    },
    lang(
        "xml",
        "xml",
        &["xml", "svg", "xsd", "xsl", "xslt", "plist"],
        None,
        2,
    ),
    lang("dart", "dart", &["dart"], Some("//"), 2),
    lang("erlang", "erlang", &["erl", "hrl"], Some("%"), 4),
    lang("r", "r", &["r"], Some("#"), 2),
    lang("elm", "elm", &["elm"], Some("--"), 4),
    lang("gleam", "gleam", &["gleam"], Some("//"), 2),
    LangInfo {
        filenames: &[".editorconfig", ".gitconfig"],
        ..lang("ini", "ini", &["ini", "cfg"], Some(";"), 4)
    },
    lang(
        "glsl",
        "glsl",
        &["glsl", "vert", "frag", "geom", "comp", "tesc", "tese"],
        Some("//"),
        4,
    ),
    lang(
        "powershell",
        "powershell",
        &["ps1", "psm1", "psd1"],
        Some("#"),
        4,
    ),
];

/// Grammars of med's own, not gpui-component's: each with its highlight
/// query, by the name a [`LangInfo::grammar`] gives.
fn own_grammar(name: &str) -> Option<(tree_sitter::Language, &'static str)> {
    use tree_sitter::Language;
    Some(match name {
        "nix" => (
            Language::from(tree_sitter_nix::LANGUAGE),
            tree_sitter_nix::HIGHLIGHTS_QUERY,
        ),
        // med-lisp reads as Scheme; the query is ours, for its own forms.
        "mlisp" => (
            Language::from(tree_sitter_scheme::LANGUAGE),
            include_str!("mlisp-highlights.scm"),
        ),
        "systemverilog" => (
            Language::from(tree_sitter_systemverilog::LANGUAGE),
            // Shipped with the crate, but not exported.
            include_str!("systemverilog-highlights.scm"),
        ),
        "vhdl" => (
            Language::from(tree_sitter_vhdl::LANGUAGE),
            tree_sitter_vhdl::HIGHLIGHTS_QUERY,
        ),
        "haskell" => (
            Language::from(tree_sitter_haskell::LANGUAGE),
            tree_sitter_haskell::HIGHLIGHTS_QUERY,
        ),
        "ocaml" => (
            Language::from(tree_sitter_ocaml::LANGUAGE_OCAML),
            tree_sitter_ocaml::HIGHLIGHTS_QUERY,
        ),
        "ocaml-interface" => (
            Language::from(tree_sitter_ocaml::LANGUAGE_OCAML_INTERFACE),
            tree_sitter_ocaml::HIGHLIGHTS_QUERY,
        ),
        "dockerfile" => (
            Language::from(tree_sitter_containerfile::LANGUAGE),
            tree_sitter_containerfile::HIGHLIGHTS_QUERY,
        ),
        "xml" => (
            Language::from(tree_sitter_xml::LANGUAGE_XML),
            tree_sitter_xml::XML_HIGHLIGHT_QUERY,
        ),
        "dart" => (
            Language::from(tree_sitter_dart::LANGUAGE),
            tree_sitter_dart::HIGHLIGHTS_QUERY,
        ),
        "erlang" => (
            Language::from(tree_sitter_erlang::LANGUAGE),
            tree_sitter_erlang::HIGHLIGHTS_QUERY,
        ),
        "r" => (
            Language::from(tree_sitter_r::LANGUAGE),
            tree_sitter_r::HIGHLIGHTS_QUERY,
        ),
        "elm" => (
            Language::from(tree_sitter_elm::LANGUAGE),
            tree_sitter_elm::HIGHLIGHTS_QUERY,
        ),
        "gleam" => (
            Language::from(tree_sitter_gleam::LANGUAGE),
            tree_sitter_gleam::HIGHLIGHT_QUERY,
        ),
        "ini" => (
            Language::from(tree_sitter_ini::LANGUAGE),
            tree_sitter_ini::HIGHLIGHTS_QUERY,
        ),
        "glsl" => (
            Language::from(tree_sitter_glsl::LANGUAGE_GLSL),
            tree_sitter_glsl::HIGHLIGHTS_QUERY,
        ),
        "powershell" => (
            Language::from(tree_sitter_powershell::LANGUAGE),
            tree_sitter_powershell::HIGHLIGHTS_QUERY,
        ),
        _ => return None,
    })
}

/// The grammar `deflanguage :grammar` means by `name`: that of one of
/// med's languages, by the language's name or the grammar's. `None` if
/// there is none, or it does not load.
pub fn grammar_for(name: &str) -> Option<&'static str> {
    let lang = (LANGS.iter().find(|lang| lang.name == name))
        .or_else(|| LANGS.iter().find(|lang| lang.grammar == name))?;
    grammar(lang.grammar).map(|_| lang.grammar)
}

/// One of med's own languages, by name.
pub fn lang_named(name: &str) -> Option<&'static LangInfo> {
    LANGS.iter().find(|l| l.name == name)
}

pub fn lang_for_path(path: &Path) -> Option<&'static LangInfo> {
    let file_name = path.file_name()?.to_str()?;
    if let Some(lang) = LANGS.iter().find(|l| l.filenames.contains(&file_name)) {
        return Some(lang);
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    LANGS.iter().find(|l| l.extensions.contains(&ext.as_str()))
}

struct Grammar {
    language: tree_sitter::Language,
    query: Query,
    /// Where text of this language has code of another language in it.
    injections: Option<Injections>,
    /// Text of this language is always parsed with no old tree: see
    /// [`EACH`].
    anew: bool,
}

/// The grammars whose injection queries are used: the code in a Markdown
/// file's fenced blocks and the marks in its text, the scripts and styles
/// of an HTML, Svelte or Astro file, the HTML around a PHP file's code;
/// the comments with tags and the tagged templates of JavaScript and
/// TypeScript, the shell scripts in a Nix file or a Dockerfile, the
/// quasiquotes of Haskell, the shaders of Elm, the C a Lua file declares.
///
/// Not Rust's, which has what a macro is given parsed as Rust: a file has
/// more macros than it can have layers, so the first of them would have
/// colors the others have not. Not Zig's, which is for a grammar of the
/// marks in comments, and not Elixir's, which is most of all for
/// templates and regular expressions: med has none of those grammars.
const INJECTING: &[&str] = &[
    "markdown",
    "html",
    "svelte",
    "astro",
    "php",
    "javascript",
    "typescript",
    "tsx",
    "nix",
    "dockerfile",
    "haskell",
    "elm",
    "lua",
];

/// The injection query of one of med's own grammars.
fn own_injections(name: &str) -> &'static str {
    match name {
        "nix" => tree_sitter_nix::INJECTIONS_QUERY,
        "dockerfile" => tree_sitter_containerfile::INJECTIONS_QUERY,
        "haskell" => tree_sitter_haskell::INJECTIONS_QUERY,
        "elm" => tree_sitter_elm::INJECTIONS_QUERY,
        _ => "",
    }
}

/// The grammars of text that is parsed one node at a time, though the
/// injection query says all the nodes are one text: the marks in the
/// text of a Markdown file. That grammar keeps nothing of an old tree,
/// so with all the paragraphs as one text, each key typed in a paragraph
/// would have all of them parsed again. A paragraph is a text by itself.
///
/// And given an old tree, that grammar's parser can make a tree that is
/// not the tree it makes of the same text with none: an emphasis is not
/// found. So such text is parsed with no old tree; that takes no longer.
const EACH: &[&str] = &["markdown_inline"];

/// A grammar's injection query, as tree-sitter's own highlighter reads
/// one: a pattern captures the text that is of another language as
/// `@injection.content`, and names the language with a capture,
/// `@injection.language`, or a property, `(#set! injection.language "x")`.
struct Injections {
    query: Query,
    /// The capture that is the text of the other language.
    content: u32,
    /// The capture whose text names the language.
    language: Option<u32>,
    patterns: Vec<Pattern>,
    /// The query without what its patterns ask about the text of a node,
    /// as with `#eq?`, and its capture of the text of the other language;
    /// if the query asks nothing of the kind, there is none, and the
    /// query itself is that. What it matches in a tree is a matter of the
    /// tree only, so a tree from before an edit, whose text is no longer
    /// there, can be asked what could have matched in it.
    bare: Option<(Query, u32)>,
}

/// An injection query without its predicates on the text of nodes: the
/// forms that start with `(#` and a name that ends with `?`, as
/// `(#eq? @name "css")`. What sets a property, as `(#set! ...)`, stays.
fn without_predicates(source: &str) -> String {
    let bytes = source.as_bytes();
    // Past the string that starts at `at`.
    let string_end = |at: usize| {
        let mut at = at + 1;
        while at < bytes.len() && bytes[at] != b'"' {
            at += if bytes[at] == b'\\' { 2 } else { 1 };
        }
        (at + 1).min(bytes.len())
    };
    let mut bare = String::with_capacity(source.len());
    let (mut at, mut copied) = (0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b';' => {
                at += bytes[at..]
                    .iter()
                    .position(|b| *b == b'\n')
                    .unwrap_or(bytes.len() - at)
            }
            b'"' => at = string_end(at),
            b'(' if bytes.get(at + 1) == Some(&b'#') => {
                let name = bytes[at..]
                    .iter()
                    .position(|b| b.is_ascii_whitespace() || *b == b')');
                let name_end = at + name.unwrap_or(bytes.len() - at);
                if bytes[name_end - 1] != b'?' {
                    at = name_end;
                    continue;
                }
                bare.push_str(&source[copied..at]);
                let mut depth = 0;
                while at < bytes.len() {
                    match bytes[at] {
                        b'"' => {
                            at = string_end(at);
                            continue;
                        }
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    at += 1;
                    if depth == 0 {
                        break;
                    }
                }
                copied = at;
            }
            _ => at += 1,
        }
    }
    bare.push_str(&source[copied..]);
    bare
}

/// What a pattern of an injection query sets with `#set!`.
struct Pattern {
    language: Option<String>,
    /// All the text the pattern finds, for one language, is parsed as
    /// one text: the HTML around the code of a PHP file, each piece a
    /// part of it.
    combined: bool,
    /// The query says `combined`, but each node is parsed by itself: see
    /// [`EACH`].
    each: bool,
    /// The children of the content are of the other language too.
    include_children: bool,
}

impl Injections {
    fn new(language: &tree_sitter::Language, source: &str) -> Option<Self> {
        if source.trim().is_empty() {
            return None;
        }
        let query = Query::new(language, source).ok()?;
        let content = query.capture_index_for_name("injection.content")?;
        let patterns = (0..query.pattern_count())
            .map(|pattern| {
                let set = |key: &str| {
                    (query.property_settings(pattern).iter()).find(|property| &*property.key == key)
                };
                let language = set("injection.language")
                    .and_then(|property| property.value.as_deref())
                    .map(str::to_string);
                let each = language.as_deref().is_some_and(|name| EACH.contains(&name));
                Pattern {
                    language,
                    combined: set("injection.combined").is_some() && !each,
                    each,
                    include_children: set("injection.include-children").is_some(),
                }
            })
            .collect();
        let without = without_predicates(source);
        let bare = if without.len() == source.len() {
            None
        } else {
            let bare = Query::new(language, &without).ok()?;
            let content = bare.capture_index_for_name("injection.content")?;
            // The same patterns, in the same order.
            (bare.pattern_count() == query.pattern_count())
                .then_some((bare, content))?
                .into()
        };
        Some(Self {
            content,
            language: query.capture_index_for_name("injection.language"),
            patterns,
            bare,
            query,
        })
    }
}

fn load_grammar(name: &str) -> Option<Grammar> {
    let (language, highlights, injections) = match own_grammar(name) {
        Some((language, highlights)) => {
            let injections = own_injections(name);
            (language, highlights.to_string(), injections.to_string())
        }
        None => {
            let registry = LanguageRegistry::singleton();
            let config = registry.language(name)?;
            // TSX comes with no injection query: TypeScript's is for the
            // same nodes.
            let injections = match name {
                "tsx" => registry
                    .language("typescript")
                    .map(|config| config.injections),
                _ => Some(config.injections),
            };
            // Two queries are only what a language adds to another one.
            // The rules of that other one come first: a later rule wins.
            let highlights = match name {
                "cpp" => format!(
                    "{}\n{}",
                    registry.language("c")?.highlights,
                    config.highlights
                ),
                // TypeScript's query here already ends with these rules.
                "tsx" => registry.language("typescript")?.highlights.to_string(),
                _ => config.highlights.to_string(),
            };
            (
                config.language?,
                highlights,
                injections
                    .map(|query| query.to_string())
                    .unwrap_or_default(),
            )
        }
    };
    let query = Query::new(&language, &highlights).ok()?;
    let injections = (INJECTING.contains(&name))
        .then(|| Injections::new(&language, &injections))
        .flatten();
    Some(Grammar {
        language,
        query,
        injections,
        anew: EACH.contains(&name),
    })
}

/// Compiled grammars are shared between every buffer of a language, and
/// kept for as long as med runs.
fn grammar(name: &'static str) -> Option<&'static Grammar> {
    type Cache = Mutex<HashMap<&'static str, Option<&'static Grammar>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    *cache.entry(name).or_insert_with(|| {
        let grammar = load_grammar(name)?;
        Some(&*Box::leak(Box::new(grammar)))
    })
}

/// A grammar by a name that is not written in med: one of
/// gpui-component's that is of no kind of file, as `markdown_inline`.
/// It is kept as the others are; a name with no grammar is not kept, for
/// such names come from the text.
fn grammar_named(name: &str) -> Option<&'static Grammar> {
    type Cache = Mutex<HashMap<String, &'static Grammar>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    if let Some(grammar) = cache.get(name) {
        return Some(grammar);
    }
    let grammar: &'static Grammar = Box::leak(Box::new(load_grammar(name)?));
    cache.insert(name.to_string(), grammar);
    Some(grammar)
}

/// The language a name in the text means, as the word after the fence of
/// a Markdown code block: a language's name, an extension of its files,
/// or another name it goes by. `None` for one med has no grammar for.
fn injected_lang(name: &str) -> Option<&'static LangInfo> {
    const OTHER_NAMES: &[(&str, &str)] = &[
        ("shell", "bash"),
        ("zsh", "bash"),
        ("console", "bash"),
        ("c++", "cpp"),
        ("jsonc", "json"),
        ("golang", "go"),
    ];
    let other = OTHER_NAMES.iter().find(|(other, _)| *other == name);
    lang_named(name)
        .or_else(|| lang_for_path(Path::new(&format!("x.{name}"))))
        .or_else(|| lang_named(other?.1))
}

/// The grammar a name in the text or in an injection query means, and
/// the language it is, if it is one of med's: [`injected_lang`], or a
/// grammar that is of no kind of file.
///
/// The name is the first word of the text: `rust` in `rust,ignore`, in
/// `{.rust}`, and in `/* rust */`, the comment that names the language
/// of a string in a Nix file.
fn injected_grammar(name: &str) -> Option<(Option<&'static LangInfo>, &'static Grammar)> {
    let name = name
        .split(|c: char| c.is_whitespace() || c == ',')
        .find(|word| word.contains(char::is_alphanumeric))?
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim_end_matches(|c: char| !c.is_alphanumeric() && c != '+' && c != '#')
        .to_lowercase();
    match injected_lang(&name) {
        Some(lang) => Some((Some(lang), grammar(lang.grammar)?)),
        None => Some((None, grammar_named(&name)?)),
    }
}

/// The parts of `node` that are the text of an injected language: all of
/// it, or what is between its named children. Markdown's grammar has a
/// child with no name for each punctuation mark in a code block, and
/// those are code; its named children are what starts a line of a block
/// in a quote or a list.
fn content_ranges(node: Node, include_children: bool) -> Vec<tree_sitter::Range> {
    let mut ranges: Vec<tree_sitter::Range> = Vec::new();
    let mut start = (node.start_byte(), node.start_position());
    let mut part = |start: (usize, Point), end: (usize, Point)| {
        if end.0 <= start.0 {
            return;
        }
        // A child with no text in it parts nothing.
        match ranges.last_mut() {
            Some(last) if last.end_byte == start.0 => {
                last.end_byte = end.0;
                last.end_point = end.1;
            }
            _ => ranges.push(tree_sitter::Range {
                start_byte: start.0,
                end_byte: end.0,
                start_point: start.1,
                end_point: end.1,
            }),
        }
    };
    if !include_children {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            part(start, (child.start_byte(), child.start_position()));
            start = (child.end_byte(), child.end_position());
        }
    }
    part(start, (node.end_byte(), node.end_position()));
    ranges
}

/// A buffer has no more layers than this: the code that comes first in
/// the text has them. The layers are parsed where the keys are read, so
/// there must be an end to the work. A layer that is all the text one
/// pattern found (see [`Pattern::combined`]) is not counted: a tree has
/// no more of those than its injection query has patterns. Nor are the
/// small ones of [`Pattern::each`], which have [`MAX_EACH`].
const MAX_LAYERS: usize = 512;

/// A tree has no more layers than this of the kind [`Pattern::each`]
/// makes: the first paragraphs of a Markdown file.
const MAX_EACH: usize = 4096;

/// Code longer than this, in bytes, gets no layer.
const MAX_LAYER_BYTES: usize = 512 * 1024;

/// Code in code in code has a layer; code in that has none.
const MAX_DEPTH: u8 = 3;

/// Text of another language inside a buffer's, with a tree of its own.
struct Layer {
    grammar: &'static Grammar,
    /// The language it is, for [`Syntax::language_at`]: none if the
    /// grammar is of no kind of file.
    lang: Option<&'static LangInfo>,
    /// None if the text is too long to parse: only of a layer that is
    /// all the text one pattern found, which is kept to know how long
    /// that text is after the next edit.
    tree: Option<Tree>,
    /// The parts of the buffer it is, in order.
    ranges: Vec<tree_sitter::Range>,
    /// How many layers it is inside: 0 for one in the buffer's language.
    depth: u8,
    /// Where the names of its grammar's captures start in
    /// [`Syntax::capture_names`].
    base: u32,
    /// The pattern of the injection query that found it.
    pattern: usize,
    /// The nodes that pattern took as the text, in order: one, or all
    /// that the pattern found.
    contents: Vec<Content>,
    /// The code of other languages in its own text.
    inner: Layers,
}

/// A node that an injection query took as text of another language.
struct Content {
    range: Range<usize>,
    /// Which of the layer's ranges are its: all of the node, or it
    /// without some of its children.
    ranges: Range<usize>,
    /// An edit since the layer's tree was parsed was in the node, or at
    /// an end of it: where it is now is not known.
    touched: bool,
}

/// The layers of the code in one tree: the buffer's, or a layer's.
#[derive(Default)]
struct Layers {
    /// Each one text by itself. In the order of where they start; none
    /// has text of another.
    single: Vec<Layer>,
    /// The same, of the patterns of [`Pattern::each`]: counted apart.
    each: Vec<Layer>,
    /// Each all the text one pattern found for one language.
    combined: Vec<Layer>,
    /// Two matches of the injection query had the same text, so what
    /// the layers are is not a matter of each match by itself. After an
    /// edit, all of the tree is looked at again.
    whole: bool,
    /// There was more code than there can be layers in `single`: of the
    /// code after the last layer, nothing is known.
    cut: bool,
    /// The same of `each`.
    cut_each: bool,
}

/// Text of another language that an injection query found.
struct Found {
    grammar: &'static Grammar,
    lang: Option<&'static LangInfo>,
    pattern: usize,
    content: Range<usize>,
    ranges: Vec<tree_sitter::Range>,
}

impl Found {
    fn start(&self) -> usize {
        self.ranges[0].start_byte
    }

    fn end(&self) -> usize {
        self.ranges[self.ranges.len() - 1].end_byte
    }
}

/// All the text one pattern found for one language: each node that is
/// the text, with its ranges.
struct Group {
    grammar: &'static Grammar,
    lang: Option<&'static LangInfo>,
    pattern: usize,
    contents: Vec<(Range<usize>, Vec<tree_sitter::Range>)>,
}

/// What `injections` matches in `tree`: the node that is text of another
/// language, the pattern that found it, and the node whose text names
/// the language. With `within`, only the matches with a part in one of
/// those ranges; the same match can then come more than once.
///
/// With `bare`, what could match whatever the text of the nodes is (see
/// [`Injections::bare`]), and no node that names the language: for a
/// tree whose text is no longer there.
fn injected<'tree>(
    injections: &Injections,
    tree: &'tree Tree,
    rope: &Rope,
    within: Option<&[Range<usize>]>,
    bare: bool,
) -> Vec<(Node<'tree>, usize, Option<Node<'tree>>)> {
    let (query, content, language) = match &injections.bare {
        Some((query, content)) if bare => (query, *content, None),
        _ => (&injections.query, injections.content, injections.language),
    };
    let language = language.filter(|_| !bare);
    let mut found = Vec::new();
    let mut cursor = QueryCursor::new();
    let all = std::slice::from_ref(&(0..usize::MAX));
    for range in within.unwrap_or(all) {
        cursor.set_byte_range(range.clone());
        let mut matches = cursor.matches(query, tree.root_node(), RopeProvider(rope));
        while let Some(m) = matches.next() {
            let node = |index: u32| {
                (m.captures.iter())
                    .find(|capture| capture.index == index)
                    .map(|capture| capture.node)
            };
            if let Some(content) = node(content) {
                found.push((content, m.pattern_index, language.and_then(node)));
            }
        }
    }
    found
}

/// The text of other languages that `injections` finds in `tree`, in
/// all of it or in `within`: what there is a grammar for, and is not too
/// long. Each match once.
fn found_in(
    injections: &Injections,
    tree: &Tree,
    rope: &Rope,
    within: Option<&[Range<usize>]>,
) -> Vec<Found> {
    // What the language a pattern sets means: asked once.
    let mut set = vec![None; injections.patterns.len()];
    let mut found = Vec::new();
    for (content, index, language) in injected(injections, tree, rope, within, false) {
        let pattern = &injections.patterns[index];
        if !pattern.combined && content.byte_range().len() > MAX_LAYER_BYTES {
            continue;
        }
        let grammar = match language {
            Some(node) => short_text(rope, node.byte_range())
                .as_deref()
                .and_then(injected_grammar),
            None => *set[index]
                .get_or_insert_with(|| pattern.language.as_deref().and_then(injected_grammar)),
        };
        let Some((lang, grammar)) = grammar else {
            continue;
        };
        let ranges = content_ranges(content, pattern.include_children);
        if !ranges.is_empty() {
            found.push(Found {
                grammar,
                lang,
                pattern: index,
                content: content.byte_range(),
                ranges,
            });
        }
    }
    if within.is_some() {
        // A match with parts in two of the places comes twice.
        let key = |found: &Found| (found.pattern, found.content.start, found.content.end);
        found.sort_by_key(key);
        found.dedup_by_key(|found| key(found));
    }
    found
}

/// Where the text, or what the tree says of it, is not as before
/// `edits`: `old` is the tree before them, with the edits made to it,
/// and `new` the tree parsed from it. In order, and none next to
/// another. Each is one byte longer at both ends than what changed, so
/// that what ends where a change starts has a part in it.
fn changed(old: &Tree, new: &Tree, edits: &[InputEdit]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = old
        .changed_ranges(new)
        .map(|range| range.start_byte..range.end_byte)
        .collect();
    for (index, edit) in edits.iter().enumerate() {
        // Where the edit's text is after the edits that follow it.
        let (mut start, mut end) = (edit.start_byte, edit.new_end_byte);
        for later in &edits[index + 1..] {
            let moved = |at: usize, end: bool| {
                if at <= later.start_byte {
                    at
                } else if at >= later.old_end_byte {
                    at - later.old_end_byte + later.new_end_byte
                } else if end {
                    later.new_end_byte
                } else {
                    later.start_byte
                }
            };
            (start, end) = (moved(start, false), moved(end, true));
        }
        ranges.push(start..end.max(start));
    }
    ranges.sort_by_key(|range| range.start);
    let mut joined: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        let range = range.start.saturating_sub(1)..range.end + 1;
        match joined.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => joined.push(range),
        }
    }
    joined
}

/// Put `found` in order, and leave no two with the same text: of two
/// that two patterns found for one text, the first. True if there were
/// two such.
fn apart(found: &mut Vec<Found>) -> bool {
    found.sort_by_key(|found| found.start());
    let (mut end, mut two) = (0, false);
    found.retain(|found| {
        let apart = found.start() >= end;
        if apart {
            end = found.end();
        }
        two |= !apart;
        apart
    });
    two
}

/// True if two of these have the same text: `kept`, the starts and ends
/// of layers, and `new`, both in order.
fn share(kept: impl Iterator<Item = (usize, usize)>, new: &[Found]) -> bool {
    let mut new = (new.iter().map(|found| (found.start(), found.end()))).peekable();
    let (mut end, mut two) = (0, false);
    let mut check = |(start, last): (usize, usize)| {
        two |= start < end;
        end = last;
    };
    for layer in kept {
        while let Some(found) = new.next_if(|found| found.0 < layer.0) {
            check(found);
        }
        check(layer);
    }
    new.for_each(&mut check);
    two
}

/// `layers` in two: those `keep` says to keep, and the others.
fn split(layers: Vec<Layer>, keep: &[bool]) -> (Vec<Layer>, Vec<Layer>) {
    if keep.iter().all(|keep| *keep) {
        return (layers, Vec::new());
    }
    let (mut kept, mut others) = (Vec::new(), Vec::new());
    for (layer, keep) in layers.into_iter().zip(keep) {
        if *keep { &mut kept } else { &mut others }.push(layer);
    }
    (kept, others)
}

impl Layer {
    fn start(&self) -> usize {
        self.ranges.first().map_or(0, |range| range.start_byte)
    }

    fn end(&self) -> usize {
        self.ranges.last().map_or(0, |range| range.end_byte)
    }

    /// The parts of the layer that `range` has text of.
    fn parts(&self, range: &Range<usize>) -> &[tree_sitter::Range] {
        let first = self
            .ranges
            .partition_point(|part| part.end_byte <= range.start);
        let count = self.ranges[first..].partition_point(|part| part.start_byte < range.end);
        &self.ranges[first..first + count]
    }

    fn contains(&self, byte: usize) -> bool {
        !self.parts(&(byte..byte + 1)).is_empty()
    }

    /// No edit since the tree was parsed was in the layer's text.
    fn untouched(&self) -> bool {
        self.contents.iter().all(|content| !content.touched)
    }

    /// The text changed as `edit` says: move what comes after the edit,
    /// and note what the edit was in.
    fn edit(&mut self, edit: &InputEdit) {
        let byte = |at: usize| at - edit.old_end_byte + edit.new_end_byte;
        let (old, new) = (edit.old_end_position, edit.new_end_position);
        let point = |at: Point| match at.row == old.row {
            true => Point::new(new.row, at.column - old.column + new.column),
            false => Point::new(at.row - old.row + new.row, at.column),
        };
        // The first node that does not end before the edit.
        let first = (self.contents).partition_point(|content| content.range.end < edit.start_byte);
        for content in &mut self.contents[first..] {
            if edit.old_end_byte >= content.range.start {
                content.touched = true;
                continue;
            }
            content.range = byte(content.range.start)..byte(content.range.end);
            if content.touched {
                continue;
            }
            for range in &mut self.ranges[content.ranges.clone()] {
                range.start_byte = byte(range.start_byte);
                range.end_byte = byte(range.end_byte);
                range.start_point = point(range.start_point);
                range.end_point = point(range.end_point);
            }
        }
        if first < self.contents.len()
            && let Some(tree) = &mut self.tree
        {
            tree.edit(edit);
        }
        self.inner.edit(edit);
    }
}

/// Of layers in order, none with text of another: those with text in
/// `range`.
fn within<'a>(layers: &'a [Layer], range: &Range<usize>) -> &'a [Layer] {
    let first = layers.partition_point(|layer| layer.end() <= range.start);
    let count = layers[first..].partition_point(|layer| layer.start() < range.end);
    &layers[first..first + count]
}

impl Layers {
    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = &Layer> {
        (self.single.iter()).chain(&self.each).chain(&self.combined)
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = &mut Layer> {
        (self.single.iter_mut())
            .chain(&mut self.each)
            .chain(&mut self.combined)
    }

    /// The layers that can have text in `range`.
    fn near<'a>(&'a self, range: &Range<usize>) -> impl Iterator<Item = &'a Layer> {
        (within(&self.single, range).iter())
            .chain(within(&self.each, range))
            .chain(&self.combined)
    }

    fn edit(&mut self, edit: &InputEdit) {
        for layer in self.iter_mut() {
            layer.edit(edit);
        }
    }

    /// The language of the code `byte` is in: that of the layer deepest
    /// in, of those that are a language of med's.
    fn language_at(&self, byte: usize) -> Option<&'static LangInfo> {
        self.near(&(byte..byte + 1))
            .filter(|layer| layer.contains(byte))
            .find_map(|layer| layer.inner.language_at(byte).or(layer.lang))
    }

    /// The layers with the byte `at` in their text and a tree, the one
    /// deepest in first.
    fn at<'a>(&'a self, at: usize, found: &mut Vec<&'a Layer>) {
        for layer in self.near(&(at..at + 1)) {
            if layer.tree.is_some() && layer.contains(at) {
                layer.inner.at(at, found);
                found.push(layer);
            }
        }
    }

    /// The layers that are code of a language of med's, and those in
    /// them and in the others: where there are functions, types and
    /// comments to find.
    fn code<'a>(&'a self, found: &mut Vec<&'a Layer>) {
        for layer in (self.single.iter()).chain(&self.each).chain(&self.combined) {
            if layer.lang.is_some() && layer.tree.is_some() {
                found.push(layer);
            }
            layer.inner.code(found);
        }
    }

    /// Leave no more than `left` layers in the layers of these layers,
    /// the first ones in the text, and count them off `left`. True if
    /// some were taken away.
    fn trim(&mut self, left: &mut usize) -> bool {
        let mut trimmed = false;
        for layer in self.iter_mut() {
            let inner = &mut layer.inner;
            if inner.single.len() > *left {
                inner.single.truncate(*left);
                inner.cut = true;
                trimmed = true;
            }
            *left -= inner.single.len();
            trimmed |= inner.trim(left);
        }
        trimmed
    }
}

/// The grammar of one of med's languages, to parse with.
pub(crate) fn language(lang: &'static LangInfo) -> Option<tree_sitter::Language> {
    grammar(lang.grammar).map(|grammar| grammar.language.clone())
}

/// The text of `range`, if it is no longer than a language's name can be.
fn short_text(rope: &Rope, range: Range<usize>) -> Option<String> {
    let len = rope.len_bytes();
    let range = range.start.min(len)..range.end.min(len);
    (range.len() <= 64).then(|| rope.byte_slice(range).to_string())
}

struct RopeProvider<'a>(&'a Rope);

struct ChunkBytes<'a>(ropey::iter::Chunks<'a>);

impl<'a> Iterator for ChunkBytes<'a> {
    type Item = &'a [u8];
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(str::as_bytes)
    }
}

impl<'a> tree_sitter::TextProvider<&'a [u8]> for RopeProvider<'a> {
    type I = ChunkBytes<'a>;
    fn text(&mut self, node: tree_sitter::Node) -> Self::I {
        let len = self.0.len_bytes();
        let range = node.start_byte().min(len)..node.end_byte().min(len);
        ChunkBytes(self.0.byte_slice(range).chunks())
    }
}

fn parse(parser: &mut Parser, rope: &Rope, old: Option<&Tree>) -> Option<Tree> {
    let len = rope.len_bytes();
    parser.parse_with_options(
        &mut |byte: usize, _: Point| -> &[u8] {
            if byte >= len {
                return &[];
            }
            let (chunk, chunk_start, _, _) = rope.chunk_at_byte(byte);
            &chunk.as_bytes()[byte - chunk_start..]
        },
        old,
        None,
    )
}

/// One highlighted span: a byte range and the query capture that styles it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub range: Range<usize>,
    pub index: u32,
}

/// A buffer's syntax tree, kept in sync edit by edit.
pub struct Syntax {
    lang: &'static LangInfo,
    grammar: &'static Grammar,
    parser: Parser,
    tree: Option<Tree>,
    /// The buffer version the tree is of.
    version: u64,
    /// The tree was parsed anew since the last [`Syntax::update`], so the
    /// edits that one is given are no longer edits to this tree.
    reparsed: bool,
    /// The code of other languages in the text.
    layers: Layers,
    /// Parses the layers.
    layer_parser: Parser,
    /// The names of the captures of every grammar in use, one grammar
    /// after another: the buffer's own first.
    names: Vec<&'static str>,
    /// Where each grammar's names start in `names`.
    bases: Vec<(&'static Grammar, u32)>,
    /// Code of other languages is looked for.
    injecting: bool,
    /// The layers in layers were more than [`MAX_LAYERS`] leaves room
    /// for, and the last were taken away. After an edit, the layers in
    /// layers are all found again.
    over: bool,
}

/// What a text object or a motion can ask the tree for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Function,
    Type,
    Argument,
    Comment,
}

impl Kind {
    fn of(letter: char) -> Option<Self> {
        Some(match letter {
            'f' => Kind::Function,
            't' => Kind::Type,
            'a' => Kind::Argument,
            'c' => Kind::Comment,
            _ => return None,
        })
    }
}

/// Node names the grammars give functions and methods, closures included.
const FUNCTIONS: &[&str] = &[
    "function_item",
    "function_definition",
    "function_declaration",
    "function_expression",
    "function",
    "generator_function",
    "generator_function_declaration",
    "arrow_function",
    "method_definition",
    "method_declaration",
    "method",
    "singleton_method",
    "constructor_declaration",
    "local_function_statement",
    "closure_expression",
    "lambda",
    "lambda_expression",
    "func_literal",
    "anonymous_function",
];

/// Node names for what defines a type or holds its methods.
const TYPES: &[&str] = &[
    "struct_item",
    "enum_item",
    "union_item",
    "trait_item",
    "impl_item",
    "class_definition",
    "class_declaration",
    "class",
    "interface_declaration",
    "enum_declaration",
    "record_declaration",
    "struct_declaration",
    "protocol_declaration",
    "object_declaration",
    "object_definition",
    "trait_definition",
    "type_declaration",
    "struct_specifier",
    "class_specifier",
    "enum_specifier",
    "union_specifier",
    "module",
];

/// What else a sticky header stands for: what holds functions and types,
/// and a markdown heading's section.
const SCOPES: &[&str] = &["mod_item", "namespace_definition", "section"];

/// Functions with no name of their own, a closure in a call most of all:
/// a header of one would say little, and a chain of them would fill the
/// headers.
const ANONYMOUS: &[&str] = &[
    "closure_expression",
    "function_expression",
    "arrow_function",
    "lambda",
    "lambda_expression",
    "func_literal",
    "anonymous_function",
];

fn is_scope(node: Node) -> bool {
    node.is_named()
        && !ANONYMOUS.contains(&node.kind())
        && (is_function(node) || is_type(node) || SCOPES.contains(&node.kind()))
}

fn is_function(node: Node) -> bool {
    node.is_named() && FUNCTIONS.contains(&node.kind())
}

fn is_type(node: Node) -> bool {
    node.is_named() && TYPES.contains(&node.kind())
}

fn is_comment(node: Node) -> bool {
    node.kind().contains("comment")
}

/// A list of arguments or of parameters: what is in it are the arguments.
fn is_argument_list(node: Node) -> bool {
    let kind = node.kind();
    ["arguments", "parameters", "argument_list", "parameter_list"]
        .iter()
        .any(|list| kind.ends_with(list))
}

/// The part of a function or a type that is its body.
fn body_of(node: Node) -> Option<Node> {
    if let Some(body) = node.child_by_field_name("body") {
        return Some(body);
    }
    let mut cursor = node.walk();
    let children: Vec<Node> = node.named_children(&mut cursor).collect();
    children.into_iter().rev().find(|child| {
        let kind = child.kind();
        kind.contains("block") || kind.contains("body") || kind.ends_with("_list")
    })
}

impl Syntax {
    pub fn new(lang: &'static LangInfo, buf: &Buffer) -> Option<Self> {
        Self::new_with(lang, buf, true)
    }

    /// As [`Syntax::new`]. Without `injections`, code of other languages
    /// in the text is not looked for: all the text is of `lang`.
    pub fn new_with(lang: &'static LangInfo, buf: &Buffer, injections: bool) -> Option<Self> {
        let grammar = grammar(lang.grammar)?;
        let mut parser = Parser::new();
        parser.set_language(&grammar.language).ok()?;
        let tree = parse(&mut parser, buf.rope(), None);
        let mut syntax = Self {
            lang,
            grammar,
            parser,
            tree,
            version: buf.version(),
            reparsed: false,
            layers: Layers::default(),
            layer_parser: Parser::new(),
            names: grammar.query.capture_names().to_vec(),
            bases: vec![(grammar, 0)],
            injecting: injections,
            over: false,
        };
        syntax.find_layers(buf, None, &[]);
        Some(syntax)
    }

    /// Look for code of other languages in the text from now on, or no
    /// longer: see [`Syntax::new_with`].
    pub fn set_injections(&mut self, buf: &Buffer, injections: bool) {
        if self.injecting == injections {
            return;
        }
        self.injecting = injections;
        self.layers = Layers::default();
        if self.version == buf.version() {
            self.find_layers(buf, None, &[]);
        } else {
            self.ensure_current(buf);
        }
    }

    /// Where the names of `grammar`'s captures start in `names`: at its
    /// end, the first time a grammar is used.
    fn base_of(&mut self, grammar: &'static Grammar) -> u32 {
        let known = (self.bases.iter()).find(|(known, _)| std::ptr::eq(*known, grammar));
        if let Some((_, base)) = known {
            return *base;
        }
        let base = self.names.len() as u32;
        self.names.extend(grammar.query.capture_names());
        self.bases.push((grammar, base));
        base
    }

    /// Find the code of other languages in the buffer's tree as it is
    /// now, and in that code, and have a layer for each. `before` is the
    /// tree before the `edits` that led to this one, with the edits made
    /// to it; the layers there are, are those from before the edits,
    /// each moved as the edits moved the text. With no `before`, all is
    /// found anew.
    fn find_layers(&mut self, buf: &Buffer, before: Option<&Tree>, edits: &[InputEdit]) {
        let old = std::mem::take(&mut self.layers);
        let (Some(injections), true) = (&self.grammar.injections, self.injecting) else {
            return;
        };
        // Out of `self` for as long as the layers are made from it.
        let Some(tree) = self.tree.take() else {
            return;
        };
        let changed = before.map(|before| changed(before, &tree, edits));
        let before = before.zip(changed.as_deref());
        let mut layers = self.layers_of(buf.rope(), &tree, injections, old, before, 0, edits);
        let mut left = MAX_LAYERS.saturating_sub(layers.single.len());
        self.over = layers.trim(&mut left);
        self.layers = layers;
        self.tree = Some(tree);
    }

    /// The layers of the code of other languages that `injections` finds
    /// in `tree`, each at `depth`, and the layers in them. `old` is the
    /// layers of that tree before `edits`, each with its tree and its
    /// ranges moved as the edits moved the text: code that was a layer
    /// keeps its tree if no edit came near it, and is parsed again from
    /// its tree if one did.
    ///
    /// `before` is the tree before those edits, with the edits made to
    /// it, and where the text or the tree changed. With it, the query
    /// runs only there: a match with no part in those places, in the old
    /// tree or the new, is as it was, and so is its layer.
    #[allow(clippy::too_many_arguments)]
    fn layers_of(
        &mut self,
        rope: &Rope,
        tree: &Tree,
        injections: &'static Injections,
        mut old: Layers,
        before: Option<(&Tree, &[Range<usize>])>,
        depth: u8,
        edits: &[InputEdit],
    ) -> Layers {
        // The text one pattern found for one language, to add to.
        fn group<'a>(groups: &'a mut Vec<Group>, like: &Layer) -> &'a mut Group {
            let same = |group: &Group| {
                group.pattern == like.pattern && std::ptr::eq(group.grammar, like.grammar)
            };
            let index = groups.iter().position(same).unwrap_or_else(|| {
                groups.push(Group {
                    grammar: like.grammar,
                    lang: like.lang,
                    pattern: like.pattern,
                    contents: Vec::new(),
                });
                groups.len() - 1
            });
            &mut groups[index]
        }
        // What was found, each to where it goes: by itself, by itself
        // and counted apart, or with the others its pattern found.
        let sort = |found: Vec<Found>, groups: &mut Vec<Group>| {
            let (mut single, mut each) = (Vec::new(), Vec::new());
            for found in found {
                let pattern = &injections.patterns[found.pattern];
                if !pattern.combined {
                    let list = if pattern.each { &mut each } else { &mut single };
                    list.push(found);
                    continue;
                }
                let same = |group: &Group| {
                    group.pattern == found.pattern && std::ptr::eq(group.grammar, found.grammar)
                };
                let content = (found.content, found.ranges);
                match groups.iter_mut().find(|group| same(group)) {
                    Some(group) => group.contents.push(content),
                    None => groups.push(Group {
                        grammar: found.grammar,
                        lang: found.lang,
                        pattern: found.pattern,
                        contents: vec![content],
                    }),
                }
            }
            (single, each)
        };
        let mut layers = Layers::default();
        let mut groups: Vec<Group> = Vec::new();
        let mut all = true;
        if let Some((before, changed)) = before.filter(|_| !old.whole) {
            // The matches there were in the changed places: their text
            // is not kept, but found again if it is still there.
            let gone: HashSet<(usize, usize, usize)> =
                injected(injections, before, rope, Some(changed), true)
                    .into_iter()
                    .map(|(content, pattern, _)| {
                        (pattern, content.start_byte(), content.end_byte())
                    })
                    .collect();
            let kept = |pattern: usize, content: &Content| {
                let node = (pattern, content.range.start, content.range.end);
                !content.touched && !gone.contains(&node)
            };
            let kept_layer = |layer: &Layer| kept(layer.pattern, &layer.contents[0]);
            let found = found_in(injections, tree, rope, Some(changed));
            let (mut single, mut each) = sort(found, &mut groups);
            single.sort_by_key(|found| found.start());
            each.sort_by_key(|found| found.start());
            let keep_single: Vec<bool> = old.single.iter().map(kept_layer).collect();
            let keep_each: Vec<bool> = old.each.iter().map(kept_layer).collect();
            // The kept layers and what was found are the layers, but
            // not if two of them have the same text: which has it is a
            // matter of all the matches. And with more code than layers,
            // the code after the last layer is not known, but for what
            // is in the changed places: they are the layers only if as
            // many as there can be come no later than the last layer.
            let known = |old: &[Layer], keep: &[bool], new: &[Found], cut: bool, most: usize| {
                let kept =
                    || (old.iter().zip(keep)).filter_map(|(layer, keep)| keep.then_some(layer));
                if share(kept().map(|layer| (layer.start(), layer.end())), new) {
                    return false;
                }
                if !cut {
                    return true;
                }
                match (old.last(), keep.last()) {
                    (Some(last), Some(true)) => {
                        let before = |found: &&Found| found.start() <= last.start();
                        kept().count() + new.iter().filter(before).count() >= most
                    }
                    _ => false,
                }
            };
            if known(&old.single, &keep_single, &single, old.cut, MAX_LAYERS)
                && known(&old.each, &keep_each, &each, old.cut_each, MAX_EACH)
            {
                all = false;
                for layer in &old.combined {
                    for content in &layer.contents {
                        if kept(layer.pattern, content) {
                            let ranges = layer.ranges[content.ranges.clone()].to_vec();
                            let group = group(&mut groups, layer);
                            group.contents.push((content.range.clone(), ranges));
                        }
                    }
                }
                let (kept, gone) = split(std::mem::take(&mut old.single), &keep_single);
                let (list, more) = self.class(rope, kept, gone, single, MAX_LAYERS, depth, edits);
                (layers.single, layers.cut) = (list, old.cut || more);
                let (kept, gone) = split(std::mem::take(&mut old.each), &keep_each);
                let (list, more) = self.class(rope, kept, gone, each, MAX_EACH, depth, edits);
                (layers.each, layers.cut_each) = (list, old.cut_each || more);
            }
        }
        if all {
            groups.clear();
            let (mut single, mut each) = sort(found_in(injections, tree, rope, None), &mut groups);
            let two = [apart(&mut single), apart(&mut each)];
            layers.whole = two[0] || two[1];
            let was = std::mem::take(&mut old.single);
            (layers.single, layers.cut) =
                self.class(rope, Vec::new(), was, single, MAX_LAYERS, depth, edits);
            let was = std::mem::take(&mut old.each);
            (layers.each, layers.cut_each) =
                self.class(rope, Vec::new(), was, each, MAX_EACH, depth, edits);
        }
        for mut group in groups {
            let before = (old.combined.iter())
                .position(|layer| {
                    layer.pattern == group.pattern && std::ptr::eq(layer.grammar, group.grammar)
                })
                .map(|index| old.combined.swap_remove(index));
            group.contents.sort_by_key(|(content, _)| content.start);
            let (mut contents, mut ranges) = (Vec::new(), Vec::new());
            let mut end = 0;
            for (content, parts) in group.contents {
                // A node in a node the pattern also took is in its text.
                if content.start < end {
                    continue;
                }
                end = content.end;
                contents.push(Content {
                    range: content,
                    ranges: ranges.len()..ranges.len() + parts.len(),
                    touched: false,
                });
                ranges.extend(parts);
            }
            let layer = Layer {
                grammar: group.grammar,
                lang: group.lang,
                tree: None,
                ranges,
                depth,
                base: self.base_of(group.grammar),
                pattern: group.pattern,
                contents,
                inner: Layers::default(),
            };
            let bytes: usize = (layer.contents.iter())
                .map(|content| content.range.len())
                .sum();
            if bytes > MAX_LAYER_BYTES {
                // Too long to parse: kept with no tree.
                layers.combined.push(layer);
            } else {
                layers
                    .combined
                    .extend(self.parsed(rope, layer, before, edits));
            }
        }
        // In one order, however they were found.
        (layers.combined).sort_by_key(|layer| (layer.pattern, layer.start()));
        layers
    }

    /// The layers of one kind, in order: the `kept` ones as they are,
    /// and one for each of `new`, made from the layer of `old` that its
    /// text was. All three are in order. No more than `most` layers:
    /// true if there were more.
    #[allow(clippy::too_many_arguments)]
    fn class(
        &mut self,
        rope: &Rope,
        mut kept: Vec<Layer>,
        old: Vec<Layer>,
        mut new: Vec<Found>,
        most: usize,
        depth: u8,
        edits: &[InputEdit],
    ) -> (Vec<Layer>, bool) {
        let mut more = false;
        if kept.is_empty() {
            more = new.len() > most;
            new.truncate(most);
        }
        if self.over {
            for layer in &mut kept {
                self.again(rope, layer, edits);
            }
        }
        let mut old = old.into_iter().peekable();
        let mut made = Vec::with_capacity(new.len());
        for found in new {
            // The layer this code was: one of the same language, with
            // some of its text here.
            while old.next_if(|layer| layer.end() <= found.start()).is_some() {}
            let before = old.next_if(|layer| {
                layer.start() < found.end() && std::ptr::eq(layer.grammar, found.grammar)
            });
            let contents = vec![Content {
                range: found.content,
                ranges: 0..found.ranges.len(),
                touched: false,
            }];
            let layer = Layer {
                grammar: found.grammar,
                lang: found.lang,
                tree: None,
                ranges: found.ranges,
                depth,
                base: self.base_of(found.grammar),
                pattern: found.pattern,
                contents,
                inner: Layers::default(),
            };
            made.extend(self.parsed(rope, layer, before, edits));
        }
        if kept.is_empty() || made.is_empty() {
            let layers = if kept.is_empty() { made } else { kept };
            return (layers, more);
        }
        let mut layers = Vec::with_capacity(kept.len() + made.len());
        let (mut kept, mut made) = (kept.into_iter().peekable(), made.into_iter().peekable());
        loop {
            let first = match (kept.peek(), made.peek()) {
                (Some(kept), Some(made)) => made.start() < kept.start(),
                (Some(_), None) => false,
                (None, Some(_)) => true,
                (None, None) => break,
            };
            layers.extend(if first { made.next() } else { kept.next() });
        }
        more = layers.len() > most;
        layers.truncate(most);
        (layers, more)
    }

    /// Too many layers in layers (see [`Syntax::over`]): find those of
    /// `layer`, whose tree is as it was, all again.
    fn again(&mut self, rope: &Rope, layer: &mut Layer, edits: &[InputEdit]) {
        let injections =
            (layer.grammar.injections.as_ref()).filter(|_| layer.depth + 1 < MAX_DEPTH);
        if let (Some(injections), Some(tree)) = (injections, &layer.tree) {
            let inner = std::mem::take(&mut layer.inner);
            layer.inner =
                self.layers_of(rope, tree, injections, inner, None, layer.depth + 1, edits);
        }
    }

    /// `layer` with its tree, and with the layers of the code in it.
    /// `before` is the layer this text was before `edits`: its tree is
    /// kept if no edit was in its text and its ranges are the same, and
    /// the text is parsed again from that tree if not. None if the text
    /// does not parse.
    fn parsed(
        &mut self,
        rope: &Rope,
        mut layer: Layer,
        before: Option<Layer>,
        edits: &[InputEdit],
    ) -> Option<Layer> {
        let injections =
            (layer.grammar.injections.as_ref()).filter(|_| layer.depth + 1 < MAX_DEPTH);
        let same = (before.as_ref()).is_some_and(|before| {
            before.tree.is_some() && before.untouched() && before.ranges == layer.ranges
        });
        let (old_tree, old_inner) = match before {
            Some(before) => (before.tree, before.inner),
            None => (None, Layers::default()),
        };
        if same {
            (layer.tree, layer.inner) = (old_tree, old_inner);
            if self.over {
                self.again(rope, &mut layer, edits);
            }
            return Some(layer);
        }
        let parser = &mut self.layer_parser;
        parser.set_language(&layer.grammar.language).ok()?;
        parser.set_included_ranges(&layer.ranges).ok()?;
        // What a tree is parsed from says where it changed.
        let old_tree = old_tree.filter(|_| !layer.grammar.anew);
        let tree = parse(parser, rope, old_tree.as_ref())?;
        if let Some(injections) = injections {
            let changed = (old_tree.as_ref())
                .filter(|_| !self.over)
                .map(|old| changed(old, &tree, edits));
            let before = old_tree.as_ref().zip(changed.as_deref());
            let depth = layer.depth + 1;
            layer.inner = self.layers_of(rope, &tree, injections, old_inner, before, depth, edits);
        }
        layer.tree = Some(tree);
        Some(layer)
    }

    /// The language of the text at `byte`: that of the code it is in, if
    /// it is in code of another language than the buffer's.
    pub fn language_at(&self, byte: usize) -> &'static LangInfo {
        self.layers.language_at(byte).unwrap_or(self.lang)
    }

    /// As [`Syntax::language_at`], of the text as it is now: the buffer
    /// may have been edited since the last [`Syntax::update`].
    pub fn language_now_at(&mut self, buf: &Buffer, byte: usize) -> &'static LangInfo {
        self.ensure_current(buf);
        self.language_at(byte)
    }

    /// Have the tree be of the text as it is now. Between two
    /// [`Syntax::update`]s the buffer may have been edited (a macro, a
    /// repeated change): what asks about the text then gets a fresh parse.
    fn ensure_current(&mut self, buf: &Buffer) {
        if self.version != buf.version() {
            self.tree = parse(&mut self.parser, buf.rope(), None);
            self.version = buf.version();
            self.reparsed = true;
            self.layers = Layers::default();
            self.find_layers(buf, None, &[]);
        }
    }

    /// Reparse after `edits` (as returned by [`Buffer::take_edits`]).
    pub fn update(&mut self, buf: &Buffer, edits: &[Edit]) {
        if std::mem::take(&mut self.reparsed) {
            self.ensure_current(buf);
            self.reparsed = false;
            return;
        }
        self.version = buf.version();
        let point = |p: med_core::Point| Point::new(p.row, p.col);
        let edits: Vec<InputEdit> = (edits.iter())
            .map(|edit| InputEdit {
                start_byte: edit.start_byte,
                old_end_byte: edit.old_end_byte,
                new_end_byte: edit.new_end_byte,
                start_position: point(edit.start_point),
                old_end_position: point(edit.old_end_point),
                new_end_position: point(edit.new_end_point),
            })
            .collect();
        for edit in &edits {
            if let Some(tree) = &mut self.tree {
                tree.edit(edit);
            }
            self.layers.edit(edit);
        }
        let before = self.tree.take();
        self.tree = parse(&mut self.parser, buf.rope(), before.as_ref());
        self.find_layers(buf, before.as_ref(), &edits);
    }

    /// Names of the captures, indexed by [`Capture::index`]: those of the
    /// buffer's grammar, then those of each grammar that code in the
    /// text has been of.
    pub fn capture_names(&self) -> &[&str] {
        &self.names
    }

    /// Captures intersecting `range` (bytes), in paint order: a later capture
    /// overrides an earlier one where they overlap. Those of code in
    /// another language come after those of the text the code is in.
    pub fn captures(&self, buf: &Buffer, range: Range<usize>) -> Vec<Capture> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        /// A capture and what it is sorted by: how deep its tree is, and
        /// the pattern that found it.
        struct Found {
            depth: u8,
            range: Range<usize>,
            pattern: usize,
            index: u32,
        }
        /// The captures of the layers in `layers` that have text in
        /// `range`, and of the layers in them.
        fn of_layers(
            layers: &Layers,
            rope: &Rope,
            range: &Range<usize>,
            cursor: &mut QueryCursor,
            found: &mut Vec<Found>,
        ) {
            for layer in layers.near(range) {
                let Some(tree) = &layer.tree else {
                    continue;
                };
                if layer.parts(range).is_empty() {
                    continue;
                }
                let query = &layer.grammar.query;
                let mut matches = cursor.matches(query, tree.root_node(), RopeProvider(rope));
                while let Some(m) = matches.next() {
                    for capture in m.captures {
                        let node = capture.node.byte_range();
                        // A node that goes over text between two parts of
                        // the layer is the layer's only in those parts.
                        for part in layer.parts(&node) {
                            let r = node.start.max(part.start_byte)..node.end.min(part.end_byte);
                            if r.start < range.end && r.end > range.start && !r.is_empty() {
                                found.push(Found {
                                    depth: layer.depth + 1,
                                    range: r,
                                    pattern: m.pattern_index,
                                    index: layer.base + capture.index,
                                });
                            }
                        }
                    }
                }
                drop(matches);
                of_layers(&layer.inner, rope, range, cursor, found);
            }
        }
        let rope = buf.rope();
        let mut found: Vec<Found> = Vec::new();
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(range.clone());
        let query = &self.grammar.query;
        let mut matches = cursor.matches(query, tree.root_node(), RopeProvider(rope));
        while let Some(m) = matches.next() {
            for capture in m.captures {
                let r = capture.node.byte_range();
                if r.start < range.end && r.end > range.start && !r.is_empty() {
                    found.push(Found {
                        depth: 0,
                        range: r,
                        pattern: m.pattern_index,
                        index: capture.index,
                    });
                }
            }
        }
        drop(matches);
        of_layers(&self.layers, rope, &range, &mut cursor, &mut found);
        // Outer nodes first so inner ones paint over them; for the very same
        // node the earliest pattern in the query wins, so it goes last.
        found.sort_by(|a, b| {
            (a.depth.cmp(&b.depth))
                .then(a.range.start.cmp(&b.range.start))
                .then(b.range.end.cmp(&a.range.end))
                .then(b.pattern.cmp(&a.pattern))
        });
        found
            .into_iter()
            .map(|found| Capture {
                range: found.range,
                index: found.index,
            })
            .collect()
    }

    /// The trees with the byte `at` in their text: that of the code
    /// deepest in first, the buffer's last, each with its layer.
    fn trees_at(&self, at: usize) -> Vec<(&Tree, Option<&Layer>)> {
        let mut layers = Vec::new();
        self.layers.at(at, &mut layers);
        let layers = layers
            .into_iter()
            .map(|layer| (layer.tree.as_ref(), Some(layer)));
        (layers.chain([(self.tree.as_ref(), None)]))
            .filter_map(|(tree, layer)| Some((tree?, layer)))
            .collect()
    }

    /// The trees of the buffer and of all the code in it that is of a
    /// language of med's, each with its layer.
    fn trees(&self) -> Vec<(&Tree, Option<&Layer>)> {
        let mut layers = Vec::new();
        self.layers.code(&mut layers);
        let layers = layers
            .into_iter()
            .map(|layer| (layer.tree.as_ref(), Some(layer)));
        ([(self.tree.as_ref(), None)].into_iter().chain(layers))
            .filter_map(|(tree, layer)| Some((tree?, layer)))
            .collect()
    }

    /// The functions, types and the like the line `line` is in that start
    /// on a line before it: the first line of each and its last, the
    /// outermost first. Of those that start on the same line, the
    /// outermost. What sticky scroll shows at the top of the view. Those
    /// of the code the line is in come after those of the text the code
    /// is in.
    pub fn scopes(&self, buf: &Buffer, line: usize) -> Vec<(usize, usize)> {
        if line > buf.last_line() {
            return Vec::new();
        }
        // The line's first char that is not a blank: where it is indented
        // the blanks may be no node's.
        let text = buf.line_string(line);
        let blanks = text.len() - text.trim_start_matches([' ', '\t']).len();
        // The tree can be a change behind the text for a paint.
        let len = buf.len_bytes();
        let at = (buf.char_to_byte(buf.line_start(line)) + blanks).min(len);
        let line_at = |byte: usize| buf.line_of(buf.byte_to_char(byte.min(len)));
        let mut scopes = Vec::new();
        for (tree, _) in self.trees_at(at).into_iter().rev() {
            let mut node = tree.root_node().descendant_for_byte_range(at, at);
            let mut inner = Vec::new();
            // Not the root: Python's is a `module`, a type's name in Ruby.
            while let Some(n) = node.filter(|n| n.parent().is_some()) {
                if is_scope(n) {
                    let start = line_at(n.start_byte());
                    // Its last byte: a body can take in the line break after
                    // it, and a section the blank lines up to the next one.
                    let end = line_at(n.end_byte().saturating_sub(1).max(n.start_byte()));
                    if start < line && line <= end {
                        inner.push((start, end));
                    }
                }
                node = n.parent();
            }
            scopes.extend(inner.into_iter().rev());
        }
        scopes.dedup_by_key(|&mut (start, _)| start);
        scopes
    }

    /// What can be folded: each node of the tree over more than one line,
    /// and comments on lines that follow each other, as one; as its first
    /// line and its last. Of those that start on the same line, the
    /// outermost. In the order they start. The nodes of code in another
    /// language too. Where that code is many texts parsed as one, as all
    /// the `{expressions}` of a Svelte file, only the nodes in one of the
    /// texts: a node from one text into the next is not one thing to fold.
    pub fn folds(&self, buf: &Buffer) -> Vec<(usize, usize)> {
        let mut folds: Vec<(usize, usize)> = Vec::new();
        for (tree, layer) in self.trees() {
            tree_folds(tree, layer, buf, &mut folds);
        }
        // The outermost first of those that start on a line.
        folds.sort_unstable_by_key(|&(start, end)| (start, std::cmp::Reverse(end)));
        folds.dedup_by_key(|&mut (start, _)| start);
        folds
    }
}

/// Add to `folds` what can be folded in one tree: its nodes over more
/// than one line, and its comments on lines that follow each other. Of
/// the tree of a `layer` of many texts, only the nodes in one of them.
fn tree_folds(tree: &Tree, layer: Option<&Layer>, buf: &Buffer, folds: &mut Vec<(usize, usize)>) {
    let texts = layer.map_or(&[][..], |layer| &layer.contents[..]);
    let in_one_text = |node: Node| {
        if texts.len() < 2 {
            return true;
        }
        let after = texts.partition_point(|text| text.range.start <= node.start_byte());
        (after.checked_sub(1)).is_some_and(|index| node.end_byte() <= texts[index].range.end)
    };
    // The tree can be a change behind the text for a paint.
    let len = buf.len_bytes();
    let line_at = |byte: usize| buf.line_of(buf.byte_to_char(byte.min(len)));
    // The line the last fold of this tree starts on.
    let mut last: Option<usize> = None;
    // Lines that are a comment of one line and nothing else.
    let mut comments: Vec<usize> = Vec::new();
    let mut cursor = tree.walk();
    // Not the root: it is the whole file.
    let mut more = cursor.goto_first_child();
    while more {
        let node = cursor.node();
        // Its last byte: a body can take in the line break after it.
        let start = line_at(node.start_byte());
        let end = line_at(node.end_byte().saturating_sub(1).max(node.start_byte()));
        let many = end > start;
        let outermost = last.is_none_or(|last| last < start);
        if many && node.is_named() && outermost && in_one_text(node) {
            folds.push((start, end));
            last = Some(start);
        }
        if !many && is_comment(node) {
            let text = buf.line_string(start);
            let blanks = text.len() - text.trim_start_matches([' ', '\t']).len();
            if node.start_position().column == blanks {
                comments.push(start);
            }
        }
        // A node on one line has none over more under it.
        if many && cursor.goto_first_child() {
            continue;
        }
        more = loop {
            if cursor.goto_next_sibling() {
                break true;
            }
            if !cursor.goto_parent() || cursor.depth() == 0 {
                break false;
            }
        };
    }
    comments.dedup();
    let mut at = 0;
    while at < comments.len() {
        let mut end = at;
        while comments.get(end + 1) == Some(&(comments[end] + 1)) {
            end += 1;
        }
        if end > at {
            folds.push((comments[at], comments[end]));
        }
        at = end + 1;
    }
}

/// What can be folded where there is no syntax tree: each line followed by
/// lines indented further, to the last of them. Blank lines go with what
/// is around them. In the order they start.
pub fn indent_folds(indents: impl IntoIterator<Item = Option<usize>>) -> Vec<(usize, usize)> {
    let mut folds = Vec::new();
    // The lines still open, with their indents, the deepest last.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last_text = 0;
    let mut close = |open: &mut Vec<(usize, usize)>, below: usize, last_text: usize| {
        while let Some(&(line, indent)) = open.last() {
            if indent < below {
                break;
            }
            open.pop();
            if last_text > line {
                folds.push((line, last_text));
            }
        }
    };
    for (line, indent) in indents.into_iter().enumerate() {
        let Some(indent) = indent else {
            continue;
        };
        close(&mut open, indent, last_text);
        open.push((line, indent));
        last_text = line;
    }
    close(&mut open, 0, last_text);
    folds.sort_unstable();
    folds
}

// ---- what the vim engine asks ---------------------------------------------

/// True if `node` is an object of `kind`.
fn is_kind(node: Node, kind: Kind) -> bool {
    match kind {
        Kind::Function => is_function(node),
        Kind::Type => is_type(node),
        Kind::Comment => is_comment(node),
        Kind::Argument => node.is_named() && node.parent().is_some_and(is_argument_list),
    }
}

impl Syntax {
    /// The smallest node of `kind` around the byte `at`: in the code
    /// deepest in at that place, or else in the text that code is in.
    /// For an argument that is the one the byte is in, or else the
    /// nearest in its list.
    fn node_at(&self, at: usize, kind: Kind) -> Option<Node<'_>> {
        (self.trees_at(at).into_iter()).find_map(|(tree, _)| {
            let mut node = tree.root_node().descendant_for_byte_range(at, at)?;
            loop {
                if is_kind(node, kind) {
                    return Some(node);
                }
                // On the brackets or a comma of the list itself.
                if kind == Kind::Argument && is_argument_list(node) {
                    let mut cursor = node.walk();
                    let arguments: Vec<Node> = node.named_children(&mut cursor).collect();
                    let after = arguments.iter().find(|arg| arg.start_byte() >= at);
                    if let Some(argument) = after.or(arguments.last()) {
                        return Some(*argument);
                    }
                }
                node = node.parent()?;
            }
        })
    }

    /// The bytes of the text object `kind` that `node` is.
    fn object_range(&self, node: Node, kind: Kind, around: bool) -> Range<usize> {
        match kind {
            Kind::Function | Kind::Type if !around => match body_of(node) {
                Some(body) => {
                    let range = body.byte_range();
                    // Between the braces, when the body has them.
                    let delimited =
                        body.child(0).is_some_and(|open| !open.is_named()) && range.len() >= 2;
                    if delimited {
                        range.start + 1..range.end - 1
                    } else {
                        range
                    }
                }
                None => node.byte_range(),
            },
            Kind::Function | Kind::Type => node.byte_range(),
            Kind::Argument if around => {
                // With the comma that sets it apart: the one after it, or
                // for the last argument the one before.
                match (node.next_named_sibling(), node.prev_named_sibling()) {
                    (Some(next), _) => node.start_byte()..next.start_byte(),
                    (None, Some(prev)) => prev.end_byte()..node.end_byte(),
                    (None, None) => node.byte_range(),
                }
            }
            Kind::Argument => node.byte_range(),
            Kind::Comment => {
                // Line comments on lines that follow each other are one.
                let (mut first, mut last) = (node, node);
                while let Some(prev) = first.prev_sibling()
                    && is_comment(prev)
                    && prev.end_position().row + 1 >= first.start_position().row
                {
                    first = prev;
                }
                while let Some(next) = last.next_sibling()
                    && is_comment(next)
                    && next.start_position().row <= last.end_position().row + 1
                {
                    last = next;
                }
                let end = last.end_byte();
                first.start_byte()..end
            }
        }
    }

    /// Where every node of `kind` starts, in bytes: in the buffer's
    /// tree and in the code of other languages. In no order.
    fn starts(&self, kind: Kind) -> Vec<usize> {
        let mut starts = Vec::new();
        for (tree, _) in self.trees() {
            let mut cursor = tree.walk();
            'tree: loop {
                let node = cursor.node();
                if is_kind(node, kind) {
                    starts.push(node.start_byte());
                }
                if cursor.goto_first_child() {
                    continue;
                }
                while !cursor.goto_next_sibling() {
                    if !cursor.goto_parent() {
                        break 'tree;
                    }
                }
            }
        }
        starts
    }
}

impl med_vim::SyntaxTree for Syntax {
    fn object(
        &mut self,
        buf: &Buffer,
        pos: usize,
        kind: char,
        around: bool,
    ) -> Option<(usize, usize)> {
        let kind = Kind::of(kind)?;
        self.ensure_current(buf);
        let at = buf.char_to_byte(pos);
        let node = self.node_at(at, kind)?;
        let range = self.object_range(node, kind, around);
        let (mut start, mut end) = (buf.byte_to_char(range.start), buf.byte_to_char(range.end));
        // A comment node may take its line break with it.
        if kind == Kind::Comment {
            while end > start && buf.char_at(end - 1) == '\n' {
                end -= 1;
            }
        }
        // The inside of a body is what is between its braces, without the
        // blanks that only set it off from them.
        if !around && matches!(kind, Kind::Function | Kind::Type) {
            while start < end && matches!(buf.char_at(start), ' ' | '\t') {
                start += 1;
            }
            let own_lines = buf.char_at(start) == '\n' && {
                let last = buf.line_start(buf.line_of(end));
                (last..end).all(|at| matches!(buf.char_at(at), ' ' | '\t'))
            };
            if own_lines {
                start += 1;
                end = buf
                    .line_start(buf.line_of(end))
                    .saturating_sub(1)
                    .max(start);
                // Past the indentation of its first line.
                while start < end && matches!(buf.char_at(start), ' ' | '\t') {
                    start += 1;
                }
            } else {
                while end > start && matches!(buf.char_at(end - 1), ' ' | '\t') {
                    end -= 1;
                }
            }
        }
        (end > start).then_some((start, end))
    }

    fn enclosing(&mut self, buf: &Buffer, start: usize, end: usize) -> Option<(usize, usize)> {
        self.ensure_current(buf);
        let range = buf.char_to_byte(start)..buf.char_to_byte(end);
        // In the code deepest in that has all of the range; when that
        // code has no node with more than the range, in the text the
        // code is in.
        let found = (self.trees_at(range.start).into_iter()).find_map(|(tree, layer)| {
            let last = range.end.saturating_sub(1).max(range.start);
            if layer.is_some_and(|layer| !layer.contains(last)) {
                return None;
            }
            let root = tree.root_node();
            let mut node = root.named_descendant_for_byte_range(range.start, range.end)?;
            // The node that is exactly what is selected adds nothing.
            while node.byte_range() == range
                || node.start_byte() > range.start
                || node.end_byte() < range.end
            {
                node = node.parent()?;
            }
            Some(node.byte_range())
        })?;
        Some((buf.byte_to_char(found.start), buf.byte_to_char(found.end)))
    }

    fn line_comment_at(&mut self, buf: &Buffer, pos: usize) -> Option<Option<String>> {
        self.ensure_current(buf);
        let lang = self.layers.language_at(buf.char_to_byte(pos))?;
        Some(lang.line_comment.map(str::to_string))
    }

    fn neighbor(&mut self, buf: &Buffer, pos: usize, kind: char, forward: bool) -> Option<usize> {
        let kind = Kind::of(kind)?;
        self.ensure_current(buf);
        let at = buf.char_to_byte(pos);
        let starts = self.starts(kind);
        let found = if forward {
            starts.into_iter().filter(|start| *start > at).min()
        } else {
            starts.into_iter().filter(|start| *start < at).max()
        };
        found.map(|byte| buf.byte_to_char(byte))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names_at(syntax: &Syntax, buf: &Buffer, needle: &str) -> Vec<String> {
        let text = buf.text();
        let start = text.find(needle).unwrap();
        let range = start..start + needle.len();
        syntax
            .captures(buf, 0..buf.len_bytes())
            .into_iter()
            .filter(|c| c.range == range)
            .map(|c| syntax.capture_names()[c.index as usize].to_string())
            .collect()
    }

    #[test]
    fn detects_languages() {
        assert_eq!(
            lang_for_path(Path::new("src/main.rs")).unwrap().name,
            "rust"
        );
        assert_eq!(lang_for_path(Path::new("Makefile")).unwrap().name, "make");
        assert_eq!(lang_for_path(Path::new("a/flake.nix")).unwrap().name, "nix");
        assert_eq!(lang_for_path(Path::new("x.HPP")).unwrap().name, "cpp");
        assert_eq!(
            lang_for_path(Path::new("init.mlisp")).unwrap().name,
            "mlisp"
        );
        assert!(lang_for_path(Path::new("notes.txt")).is_none());
    }

    #[test]
    fn every_language_has_a_working_grammar() {
        for lang in LANGS {
            assert!(
                Syntax::new(lang, &Buffer::new("x")).is_some(),
                "no grammar or bad highlight query for {}",
                lang.name
            );
        }
    }

    /// The query of C++ is only what C++ adds to C, and that of TSX only
    /// what TypeScript adds to JavaScript.
    #[test]
    fn a_language_has_the_colors_of_the_one_it_adds_to() {
        let cpp = "// c\nclass A { int f() { return 1; } };\n";
        let tsx = "// c\nconst a: number = 1;\nexport const b = <div>{a}</div>;\n";
        for (file, text, needle, name) in [
            ("a.cpp", cpp, "// c", "comment"),
            ("a.cpp", cpp, "return", "keyword"),
            ("a.cpp", cpp, "int", "type"),
            ("a.cpp", cpp, "1", "number"),
            ("a.cpp", cpp, "class", "keyword"),
            ("a.tsx", tsx, "// c", "comment"),
            ("a.tsx", tsx, "const", "keyword"),
            ("a.tsx", tsx, "1", "number"),
            ("a.tsx", tsx, "number", "type.builtin"),
        ] {
            let (buf, syntax) = syntax_of(file, text);
            assert_eq!(painted(&syntax, &buf, needle), name, "{file}: {needle}");
        }
    }

    /// med's own grammars find their files and highlight a word of each.
    #[test]
    fn highlights_the_languages_of_its_own_grammars() {
        for (file, text, needle, name) in [
            ("top.v", "module top; endmodule\n", "module", "keyword"),
            (
                "a.sv",
                "module a; logic x; endmodule\n",
                "module",
                "keyword",
            ),
            (
                "a.vhd",
                "-- c\nentity e is end entity;\n",
                "-- c",
                "comment",
            ),
            ("a.hs", "-- c\nmain = pure ()\n", "-- c", "comment"),
            ("a.ml", "let x = 1\n", "let", "keyword"),
            ("a.mli", "val x : int\n", "val", "keyword"),
            ("Dockerfile", "FROM alpine\n", "FROM", "keyword"),
            ("a.xml", "<a>x</a>\n", "a", "tag"),
            ("a.dart", "// c\nvoid main() {}\n", "// c", "comment"),
            ("a.erl", "% c\n-module(a).\n", "% c", "comment"),
            ("a.R", "# c\nx <- 1\n", "# c", "comment"),
            ("a.elm", "-- c\nmodule A exposing (..)\n", "-- c", "comment"),
            ("a.gleam", "// c\npub fn a() { 1 }\n", "// c", "comment"),
            (".editorconfig", "; c\n[*]\n", "; c", "comment"),
            ("a.frag", "// c\nvoid main() {}\n", "// c", "comment"),
            ("a.ps1", "# c\n$x = 1\n", "# c", "comment"),
        ] {
            let lang = lang_for_path(Path::new(file)).unwrap_or_else(|| panic!("{file}"));
            let buf = Buffer::new(text);
            let syntax = Syntax::new(lang, &buf).unwrap_or_else(|| panic!("{file}"));
            // What starts there: some grammars take a comment's line end too.
            let start = text.find(needle).unwrap();
            let names: Vec<String> = (syntax.captures(&buf, 0..buf.len_bytes()).into_iter())
                .filter(|c| c.range.start == start)
                .map(|c| syntax.capture_names()[c.index as usize].to_string())
                .collect();
            assert!(
                names
                    .iter()
                    .any(|n| n == name || n.starts_with(&format!("{name}."))),
                "{file}: {needle} is {names:?}"
            );
        }
        assert_eq!(lang_for_path(Path::new("top.v")).unwrap().name, "verilog");
        assert_eq!(grammar_for("verilog"), Some("systemverilog"));
        assert_eq!(grammar_for("json"), Some("json"));
        assert_eq!(grammar_for("nope"), None);
    }

    #[test]
    fn highlights_rust_and_follows_edits() {
        let lang = lang_for_path(Path::new("a.rs")).unwrap();
        let mut buf = Buffer::new("fn main() {\n    let x = \"hi\";\n}\n");
        let mut syntax = Syntax::new(lang, &buf).unwrap();
        assert_eq!(names_at(&syntax, &buf, "fn"), ["keyword"]);
        assert_eq!(names_at(&syntax, &buf, "main").last().unwrap(), "function");
        assert_eq!(names_at(&syntax, &buf, "\"hi\""), ["string"]);

        // Turn the string into a number; the tree must follow.
        let start = buf.text().find("\"hi\"").unwrap();
        buf.take_edits();
        buf.edit(start..start + 4, "42");
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        let names = names_at(&syntax, &buf, "42");
        assert!(
            !names.is_empty() && !names.contains(&"string".to_string()),
            "{names:?}"
        );
        assert!(buf.text().contains("let x = 42;"));
    }

    /// What paints `needle`: the capture drawn last over it.
    fn painted(syntax: &Syntax, buf: &Buffer, needle: &str) -> String {
        names_at(syntax, buf, needle).pop().unwrap_or_default()
    }

    #[test]
    fn highlights_med_lisp() {
        let lang = lang_for_path(Path::new("init.mlisp")).unwrap();
        assert_eq!(lang.name, "mlisp");
        let buf = Buffer::new(
            "; c\n\
             (defn leader (chord cmd)\n\
             \x20 (bind 'normal (str \"<Space>\" chord) cmd :at 1))\n\
             (def lines nil)\n\
             (let ((count 0)) (when true (+ count 2)))\n",
        );
        let syntax = Syntax::new(lang, &buf).unwrap();
        for (needle, name) in [
            ("; c", "comment"),
            ("defn", "keyword"),
            ("leader", "function"),
            ("chord", "variable"),
            ("bind", "function"),
            ("'", "punctuation.special"),
            ("normal", "string.special.symbol"),
            ("\"<Space>\"", "string"),
            (":at", "string.special.symbol"),
            ("1", "number"),
            ("lines", "variable.special"),
            ("nil", "constant.builtin"),
            ("let", "keyword"),
            ("count", "variable"),
            ("when", "keyword"),
            ("true", "boolean"),
            ("+", "operator"),
            ("(", "punctuation.bracket"),
        ] {
            assert_eq!(painted(&syntax, &buf, needle), name, "{needle}");
        }
    }

    /// The Scheme grammar reads every example without an error.
    #[test]
    fn reads_the_examples_without_errors() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_scheme::LANGUAGE.into())
            .unwrap();
        let mut read = 0;
        for entry in std::fs::read_dir(examples).unwrap() {
            let path = entry.unwrap().path();
            if lang_for_path(&path).map(|l| l.name) != Some("mlisp") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let tree = parser.parse(&text, None).unwrap();
            assert!(!tree.root_node().has_error(), "{}", path.display());
            read += 1;
        }
        assert!(read > 0);
    }

    #[test]
    fn handles_multibyte_text() {
        let lang = lang_for_path(Path::new("a.rs")).unwrap();
        let mut buf = Buffer::new("// 註解\nlet s = \"字串\";\n");
        let mut syntax = Syntax::new(lang, &buf).unwrap();
        assert_eq!(names_at(&syntax, &buf, "// 註解"), ["comment"]);
        buf.take_edits();
        buf.insert(3, "好");
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        assert_eq!(names_at(&syntax, &buf, "// 好註解"), ["comment"]);
        assert_eq!(names_at(&syntax, &buf, "\"字串\""), ["string"]);
    }

    fn syntax_of(file: &str, text: &str) -> (Buffer, Syntax) {
        let lang = lang_for_path(Path::new(file)).unwrap();
        let buf = Buffer::new(text);
        let syntax = Syntax::new(lang, &buf).unwrap();
        (buf, syntax)
    }

    /// The names of the captures over `needle`, whatever their ranges,
    /// in the order they are painted.
    fn names_over(syntax: &Syntax, buf: &Buffer, needle: &str) -> Vec<String> {
        let start = buf.text().find(needle).unwrap();
        syntax
            .captures(buf, 0..buf.len_bytes())
            .into_iter()
            .filter(|c| c.range.start <= start && c.range.end >= start + needle.len())
            .map(|c| syntax.capture_names()[c.index as usize].to_string())
            .collect()
    }

    #[test]
    fn code_in_markdown_is_highlighted_as_its_language() {
        // The word after the fence: a name, an extension, any case, and
        // only the first word of it.
        for info in ["rust", "rs", "Rust", "rust,ignore", "rust ignore"] {
            let text = format!("# Title\n\n```{info}\nfn main() {{}}\n```\n\nafter\n");
            let (buf, syntax) = syntax_of("a.md", &text);
            assert_eq!(painted(&syntax, &buf, "fn"), "keyword", "{info}");
            assert_eq!(syntax.layers.single.len(), 1, "{info}");
        }
        for (info, lang) in [("python", "python"), ("sh", "bash"), ("c++", "cpp")] {
            let text = format!("```{info}\nx = 1\n```\n");
            let (buf, syntax) = syntax_of("a.md", &text);
            let at = buf.text().find("x = 1").unwrap();
            assert_eq!(syntax.language_at(at).name, lang, "{info}");
        }
        // A language there is no grammar for, and none named: as before.
        for info in ["nope", ""] {
            let text = format!("```{info}\nfn main() {{}}\n```\n");
            let (buf, syntax) = syntax_of("a.md", &text);
            assert!(names_at(&syntax, &buf, "fn").is_empty(), "{info}");
            assert!(syntax.layers.single.is_empty(), "{info}");
        }

        // What Markdown says of the block is under the code's colors: it
        // shows where the code's grammar says nothing.
        let text = "# Title\n\n```rust\nfn main() { 1 }\n```\n\nafter\n";
        let (buf, syntax) = syntax_of("a.md", text);
        assert_eq!(
            names_over(&syntax, &buf, "fn"),
            ["text.literal", "none", "keyword"]
        );
        assert_eq!(
            names_over(&syntax, &buf, " 1 }")[..2],
            ["text.literal", "none"]
        );
        assert_eq!(painted(&syntax, &buf, "```"), "punctuation.delimiter");
        assert_eq!(painted(&syntax, &buf, "Title"), "title");

        // The language of a place: the code's in the block, the file's on
        // the fence and outside.
        let at = |needle: &str| syntax.language_at(text.find(needle).unwrap()).name;
        assert_eq!(at("fn main"), "rust");
        assert_eq!(at("1 }"), "rust");
        assert_eq!(at("```rust"), "markdown");
        assert_eq!(at("rust\n"), "markdown");
        assert_eq!(at("```\n\nafter"), "markdown");
        assert_eq!(at("Title"), "markdown");
        assert_eq!(at("after"), "markdown");

        // Two blocks, each its own language.
        let text = "```rust\nlet a = 1;\n```\n\n```python\ndef f(): pass\n```\n";
        let (buf, syntax) = syntax_of("a.md", text);
        assert_eq!(painted(&syntax, &buf, "let"), "keyword");
        assert_eq!(painted(&syntax, &buf, "def"), "keyword");
        let langs: Vec<&str> = (syntax.layers.single.iter())
            .map(|layer| layer.lang.unwrap().name)
            .collect();
        assert_eq!(langs, ["rust", "python"]);

        // In a quote, what starts each line is not the code's.
        let text = "> ```rust\n> let s = \"a\n> b\";\n> ```\n";
        let (buf, syntax) = syntax_of("a.md", text);
        assert_eq!(painted(&syntax, &buf, "let"), "keyword");
        assert_eq!(painted(&syntax, &buf, "b\";"), "");
        assert_eq!(names_over(&syntax, &buf, "b\"").pop().unwrap(), "string");
        let marker = text.find("> b").unwrap();
        let over_marker = (syntax.captures(&buf, 0..buf.len_bytes()).into_iter())
            .filter(|c| c.range.start <= marker && c.range.end > marker)
            .map(|c| syntax.capture_names()[c.index as usize])
            .any(|name| name == "string");
        assert!(!over_marker);
    }

    #[test]
    fn scripts_and_styles_in_html_are_highlighted() {
        let text = "<html>\n<script>\nconst a = 1;\n</script>\n\
                    <style>\np { color: red; }\n</style>\n<p class=\"x\">hi</p>\n</html>\n";
        let (buf, syntax) = syntax_of("a.html", text);
        assert_eq!(painted(&syntax, &buf, "const"), "keyword");
        assert_eq!(painted(&syntax, &buf, "color"), "property");
        assert_eq!(painted(&syntax, &buf, "class"), "attribute");
        let at = |needle: &str| syntax.language_at(text.find(needle).unwrap()).name;
        assert_eq!(at("const"), "javascript");
        assert_eq!(at("color"), "css");
        assert_eq!(at("class"), "html");
        assert_eq!(at("<script>"), "html");
    }

    #[test]
    fn injected_code_follows_edits_and_multibyte_text() {
        let text = "# 標題\n\n中文的段落。\n\n```rust\nlet s = \"字串\"; // 註解\nfn a() {}\n```\n";
        let lang = lang_for_path(Path::new("a.md")).unwrap();
        let mut buf = Buffer::new(text);
        let mut syntax = Syntax::new(lang, &buf).unwrap();
        assert_eq!(names_at(&syntax, &buf, "\"字串\"").pop().unwrap(), "string");
        assert_eq!(painted(&syntax, &buf, "// 註解"), "comment");
        assert_eq!(painted(&syntax, &buf, "fn"), "keyword");

        // Text before the block, and in it.
        let edit = |buf: &mut Buffer, syntax: &mut Syntax, at: usize, text: &str| {
            buf.take_edits();
            buf.insert(at, text);
            let edits = buf.take_edits();
            syntax.update(buf, &edits);
        };
        edit(&mut buf, &mut syntax, 2, "大");
        assert_eq!(painted(&syntax, &buf, "fn"), "keyword");
        let at = buf.byte_to_char(buf.text().find("fn a").unwrap());
        edit(&mut buf, &mut syntax, at, "pub ");
        assert_eq!(painted(&syntax, &buf, "pub"), "keyword");
        assert_eq!(painted(&syntax, &buf, "fn"), "keyword");
        // Another language named: the block is of it.
        let at = buf.byte_to_char(buf.text().find("rust").unwrap());
        buf.take_edits();
        buf.edit(at..at + 4, "python");
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        let code = buf.text().find("pub fn").unwrap();
        assert_eq!(syntax.language_at(code).name, "python");
        // A change with no `update` between: asked, it is as the text is.
        buf.edit(at..at + 6, "rust");
        let found = med_vim::SyntaxTree::enclosing(&mut syntax, &buf, 0, 1);
        assert!(found.is_some());
        assert_eq!(
            syntax.language_at(buf.text().find("pub fn").unwrap()).name,
            "rust"
        );
    }

    /// The tree, the layers and the captures of a `Syntax`, to compare
    /// with those of another.
    fn described(syntax: &Syntax, buf: &Buffer) -> Vec<String> {
        describe(syntax, buf, false)
    }

    /// As [`described`]. With `but_errors`, of a tree with an error only
    /// that it has one, and no capture in the text of such a tree: of a
    /// text with errors, tree-sitter can make another tree from an old
    /// tree than it makes with none.
    fn describe(syntax: &Syntax, buf: &Buffer, but_errors: bool) -> Vec<String> {
        fn of_layers(
            layers: &Layers,
            but_errors: bool,
            lines: &mut Vec<String>,
            errors: &mut Vec<Range<usize>>,
        ) {
            for layer in layers.iter() {
                let ranges: Vec<_> = (layer.ranges.iter())
                    .map(|r| (r.start_byte, r.end_byte))
                    .collect();
                let tree = layer.tree.as_ref().map(|tree| {
                    let root = tree.root_node();
                    if but_errors && root.has_error() {
                        errors.push(layer.start()..layer.end());
                        return "has an error".to_string();
                    }
                    format!("{:?} {}", root.byte_range(), root.to_sexp())
                });
                let combined = layers
                    .combined
                    .iter()
                    .any(|other| std::ptr::eq(other, layer));
                lines.push(format!(
                    "{} {:?} {combined} {ranges:?} {tree:?}",
                    layer.depth,
                    layer.lang.map(|lang| lang.name),
                ));
                // The layers in a tree with an error are those of that tree.
                if tree.as_deref() != Some("has an error") {
                    of_layers(&layer.inner, but_errors, lines, errors);
                }
            }
        }
        let root = syntax.tree.as_ref().unwrap().root_node();
        if but_errors && root.has_error() {
            return vec!["has an error".to_string()];
        }
        let mut lines = vec![root.to_sexp()];
        let mut errors = Vec::new();
        of_layers(&syntax.layers, but_errors, &mut lines, &mut errors);
        for capture in syntax.captures(buf, 0..buf.len_bytes()) {
            let range = &capture.range;
            if (errors.iter()).any(|error| range.start < error.end && error.start < range.end) {
                continue;
            }
            let name = syntax.capture_names()[capture.index as usize];
            lines.push(format!("{:?} {name}", capture.range));
        }
        lines
    }

    /// After its edits, a `Syntax` says of the text what a new one says.
    #[track_caller]
    fn assert_as_new(syntax: &Syntax, buf: &Buffer) {
        let new = Syntax::new(syntax.lang, buf).unwrap();
        let (after, anew) = (described(syntax, buf), described(&new, buf));
        for (after, anew) in after.iter().zip(&anew) {
            assert_eq!(after, anew, "in {:?}", buf.text());
        }
        assert_eq!(after.len(), anew.len(), "in {:?}", buf.text());
    }

    /// Replace `old`, the first there is, with `new`, and tell the tree.
    fn change(buf: &mut Buffer, syntax: &mut Syntax, old: &str, new: &str) {
        let at = buf.byte_to_char(buf.text().find(old).unwrap());
        buf.take_edits();
        buf.edit(at..at + old.chars().count(), new);
        let edits = buf.take_edits();
        syntax.update(buf, &edits);
    }

    #[test]
    fn layers_follow_edits() {
        let text = "# Title\n\ntext\n\n```rust\nfn a() {}\n```\n\nmore text\n\n\
                    ```python\ndef f(): pass\n```\n\nthe end\n";
        let lang = lang_for_path(Path::new("a.md")).unwrap();
        let mut buf = Buffer::new(text);
        let mut syntax = Syntax::new(lang, &buf).unwrap();
        let language_at = |syntax: &Syntax, buf: &Buffer, needle: &str| {
            syntax.language_at(buf.text().find(needle).unwrap()).name
        };

        // Typing in a block.
        change(&mut buf, &mut syntax, "fn a", "pub fn a");
        assert_eq!(painted(&syntax, &buf, "pub"), "keyword");
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "{}", "{ let x = 1; }");
        assert_eq!(painted(&syntax, &buf, "let"), "keyword");
        assert_as_new(&syntax, &buf);
        // At the two ends of a block's code.
        change(&mut buf, &mut syntax, "pub fn", "// c\npub fn");
        assert_eq!(painted(&syntax, &buf, "// c"), "comment");
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "}\n```", "}\nstruct S;\n```");
        assert_eq!(painted(&syntax, &buf, "struct"), "keyword");
        assert_as_new(&syntax, &buf);
        // The other block kept its tree: no edit came near it.
        assert_eq!(painted(&syntax, &buf, "def"), "keyword");

        // Ten lines over the blocks: the colors are where the code is.
        change(&mut buf, &mut syntax, "text\n", &"line\n".repeat(10));
        assert_eq!(painted(&syntax, &buf, "struct"), "keyword");
        assert_eq!(painted(&syntax, &buf, "def"), "keyword");
        assert_as_new(&syntax, &buf);
        // And lines taken away.
        change(&mut buf, &mut syntax, &"line\n".repeat(4), "");
        assert_as_new(&syntax, &buf);

        // Another language named: the block is of it.
        change(&mut buf, &mut syntax, "```rust", "```python");
        assert_eq!(language_at(&syntax, &buf, "pub fn"), "python");
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "```python", "```rust");
        assert_eq!(language_at(&syntax, &buf, "pub fn"), "rust");
        assert_eq!(painted(&syntax, &buf, "pub"), "keyword");
        assert_as_new(&syntax, &buf);
        // No language named, then one again.
        change(&mut buf, &mut syntax, "```rust", "```");
        assert_eq!(language_at(&syntax, &buf, "pub fn"), "markdown");
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "```\n// c", "```rust\n// c");
        assert_as_new(&syntax, &buf);

        // The closing fence gone: the text after is code.
        change(&mut buf, &mut syntax, "struct S;\n```\n", "struct S;\n");
        assert_eq!(language_at(&syntax, &buf, "more text"), "rust");
        assert_as_new(&syntax, &buf);
        // And back.
        change(&mut buf, &mut syntax, "struct S;\n", "struct S;\n```\n");
        assert_eq!(language_at(&syntax, &buf, "more text"), "markdown");
        assert_eq!(language_at(&syntax, &buf, "def f"), "python");
        assert_as_new(&syntax, &buf);

        // A block cut in two, and two made one.
        change(&mut buf, &mut syntax, "pub fn", "```\n\n```rust\npub fn");
        assert_eq!(syntax.layers.single.len(), 3);
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "```\n\n```rust\npub fn", "pub fn");
        assert_eq!(syntax.layers.single.len(), 2);
        assert_as_new(&syntax, &buf);

        // A block gone, and all the text.
        let block = "```python\ndef f(): pass\n```\n";
        change(&mut buf, &mut syntax, block, "");
        assert_eq!(syntax.layers.single.len(), 1);
        assert_as_new(&syntax, &buf);
        let all = buf.text();
        change(&mut buf, &mut syntax, &all, "");
        assert!(syntax.layers.single.is_empty());
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "", text);
        assert_eq!(syntax.layers.single.len(), 2);
        assert_as_new(&syntax, &buf);

        // Two edits told of at once, one in each block.
        buf.take_edits();
        let at = buf.byte_to_char(buf.text().find("def f").unwrap());
        buf.insert(at, "x = 1\n");
        let at = buf.byte_to_char(buf.text().find("fn a").unwrap());
        buf.insert(at, "const N: u8 = 1;\n");
        let edits = buf.take_edits();
        assert_eq!(edits.len(), 2);
        syntax.update(&buf, &edits);
        assert_eq!(painted(&syntax, &buf, "const"), "keyword");
        assert_as_new(&syntax, &buf);
    }

    /// Two patterns of Markdown's injection query take one text: what is
    /// between two breaks at the start as YAML, an HTML block as HTML.
    #[test]
    fn one_text_has_one_layer() {
        let text = "***\n\n<div>x</div>\n\n***\n\nmore\n\n```rust\nfn a() {}\n```\n";
        let (mut buf, mut syntax) = syntax_of("a.md", text);
        assert_eq!(syntax.layers.single.len(), 2);
        assert!(syntax.layers.whole);
        let first = syntax.layers.single[0].lang.unwrap().name;
        for (old, new) in [
            ("x<", "xy<"),
            ("fn a", "fn ab"),
            ("more", "some more"),
            // The second break gone: only one pattern takes the block.
            ("***\n\nsome", "some"),
            ("xy<", "xyz<"),
            ("some", "***\n\nsome"),
            ("xyz<", "x<"),
        ] {
            change(&mut buf, &mut syntax, old, new);
            assert_as_new(&syntax, &buf);
        }
        assert!(syntax.layers.whole);
        assert_eq!(syntax.layers.single[0].lang.unwrap().name, first);
        // With the first break gone the text is no longer YAML.
        change(&mut buf, &mut syntax, "***\n\n<div>", "<div>");
        assert!(!syntax.layers.whole);
        assert_eq!(syntax.layers.single[0].lang.unwrap().name, "html");
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "<div>", "***\n\n<div>");
        assert!(syntax.layers.whole);
        assert_as_new(&syntax, &buf);
    }

    /// Many small edits, each in a place the last one chose.
    #[test]
    fn layers_are_as_new_after_many_edits() {
        let mut text = String::from("# Title\n\n");
        for (lang, code) in [
            ("rust", "fn a() { let s = \"x\"; }\n// c\n"),
            ("python", "def f():\n    return 1\n"),
            ("sh", "echo hi\n"),
            ("json", "{\"a\": [1, 2]}\n"),
        ] {
            text += &format!("some *text* here\n\n```{lang}\n{code}```\n\n");
        }
        text += "<script>\nconst a = 1;\n</script>\n\n> ```rust\n> let q = 2;\n> ```\n\n";
        text += "<div>\n<style>p { color: red; }</style>\n</div>\n\n- one `two` **three**\n";
        let svelte = "<script lang=\"ts\">\n  let count: number = 0;\n</script>\n\n\
                      <p class=\"a\">{count + 1} and {count}</p>\n\n<style>\n  p { color: red; }\n</style>\n";
        let astro = "---\nconst title = \"x\";\n---\n<html>\n<p class={title}>{title.length}</p>\n\
                     <style>\np { color: red; }\n</style>\n<script>\nlet b = 2;\n</script>\n</html>\n";
        let php = "<html>\n<?php\n// c\necho 1;\n?>\n<script>const z = 3;</script>\n\
                   <p class=\"k\">hi</p>\n<?php echo 2; ?>\n<style>p { color: red; }</style>\n</html>\n";
        // Queries that ask about the text of nodes.
        let script = "/** Adds.\n * @param {number} a\n */\nfunction f(a) {}\n/* plain */\n\
                      const s = css`a { color: red }`;\nconst q = sql`select 1`;\n\
                      const t = css`a { color: ${c}; b: 1 }`;\nconst h = html`<p>${a}</p>`;\n";
        let nix = "{ pkgs }:\npkgs.mkShell {\n  shellHook = ''\n    export A=1\n    \
                   echo ${pkgs.hello}/bin\n  '';\n  buildPhase = ''\n    make all\n  '';\n  \
                   text = /* python */ ''\n    def f(): pass\n  '';\n}\n";
        let docker = "# c\nFROM alpine\nRUN apk add curl && echo done\nRUN <<EOF\necho one\nEOF\n\
                      COPY <<EOF /a.json\n{\"a\": 1}\nEOF\n";
        let haskell = "module A where\nq = [sql|select 1 from t|]\nj = [aesonQQ|{\"a\": 1}|]\n\
                       h = [hamlet|<p>hi|]\nx = [json|{\"b\": 2}|]\n";
        let lua = "local ffi = require('ffi')\nffi.cdef[[\n  int printf(const char *fmt, ...);\n]]\n\
                   local s = [[ not c ]]\n";
        for (file, text) in [
            ("a.md", text.as_str()),
            ("a.html", text.as_str()),
            ("a.svelte", svelte),
            ("a.astro", astro),
            ("a.php", php),
            ("a.js", script),
            ("a.tsx", script),
            ("a.nix", nix),
            ("Dockerfile", docker),
            ("a.hs", haskell),
            ("a.lua", lua),
        ] {
            let lang = lang_for_path(Path::new(file)).unwrap();
            let mut buf = Buffer::new(text);
            let mut syntax = Syntax::new(lang, &buf).unwrap();
            let mut seed: u64 = 12345;
            let mut next = |below: usize| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (seed >> 33) as usize % below.max(1)
            };
            const PIECES: &[&str] = &[
                "x",
                " ",
                "\n",
                "`",
                "```",
                "\"",
                "{",
                "}",
                "> ",
                "字",
                "<",
                "*",
                "\n\n",
                "---\n",
                "?>",
                "<?php ",
                "</script>",
                ">",
                "css",
                "*/",
                "/**",
                "''",
                "|]",
                "[sql|",
                "RUN ",
                "Phase",
            ];
            let mut loose = 0;
            for step in 0..300 {
                buf.take_edits();
                let len = buf.len_chars();
                let at = next(len + 1);
                if next(3) == 0 && len > 0 {
                    let at = at.min(len - 1);
                    let end = (at + 1 + next(4)).min(len);
                    buf.edit(at..end, "");
                } else {
                    buf.insert(at, PIECES[next(PIECES.len())]);
                }
                let edits = buf.take_edits();
                syntax.update(&buf, &edits);
                let new = Syntax::new(lang, &buf).unwrap();
                if described(&syntax, &buf) == described(&new, &buf) {
                    continue;
                }
                // Not the same: then only in trees with errors.
                loose += 1;
                assert_eq!(
                    describe(&syntax, &buf, true),
                    describe(&new, &buf, true),
                    "{file}, step {step}: {:?}",
                    buf.text()
                );
            }
            // Nearly always all is the same.
            assert!(loose < 10, "{file}: {loose}");
        }
    }

    #[test]
    fn layers_have_their_limits() {
        // More blocks than there can be layers: the first ones have them.
        let text = "```rust\nfn a() {}\n```\n\n".repeat(MAX_LAYERS + 1);
        let (buf, mut syntax) = syntax_of("a.md", &text);
        assert_eq!(syntax.layers.single.len(), MAX_LAYERS);
        let block = text.len() / (MAX_LAYERS + 1);
        assert_eq!(
            syntax.language_at(block * (MAX_LAYERS - 1) + 10).name,
            "rust"
        );
        assert_eq!(syntax.language_at(block * MAX_LAYERS + 10).name, "markdown");
        // One block gone from the start: the last has a layer now.
        let mut buf = buf;
        buf.take_edits();
        buf.edit(0..block, "");
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        assert_eq!(syntax.layers.single.len(), MAX_LAYERS);
        assert_eq!(
            syntax.language_at(block * (MAX_LAYERS - 1) + 10).name,
            "rust"
        );
        assert!(!syntax.layers.cut);
        assert_as_new(&syntax, &buf);

        // With more blocks than layers, edits in a block that has a
        // layer, in one that has none, and in the text between.
        let text = "text\n\n```rust\nfn a() {}\n```\n\n".repeat(MAX_LAYERS + 3);
        let (mut buf, mut syntax) = syntax_of("a.md", &text);
        let block = text.len() / (MAX_LAYERS + 3);
        for (at, new) in [
            (block * 100 + 17, "b"),
            (block * (MAX_LAYERS + 1) + 17, "c"),
            (block * (MAX_LAYERS - 1) + 17, "d"),
            (block * 200 + 1, "e"),
            // A new block before the others, and one after them.
            (0, "```rust\nfn n() {}\n```\n\n"),
            (text.len() - 1, "\n```rust\nfn z() {}\n```\n"),
            // A block with a layer loses its language.
            (block * 50 + 9, "x"),
        ] {
            buf.take_edits();
            buf.insert(at, new);
            let edits = buf.take_edits();
            syntax.update(&buf, &edits);
            assert_eq!(syntax.layers.single.len(), MAX_LAYERS, "{new}");
            assert!(syntax.layers.cut, "{new}");
            assert_as_new(&syntax, &buf);
        }
        // Blocks gone from the start, until all that are left have layers.
        for _ in 0..6 {
            let end = buf.text()[1..].find("text\n").unwrap() + 1;
            buf.take_edits();
            buf.edit(0..end, "");
            let edits = buf.take_edits();
            syntax.update(&buf, &edits);
            assert_as_new(&syntax, &buf);
        }
        assert!(!syntax.layers.cut);

        // Code that is too long has no layer; the code after it has.
        let line = "let a = 1;\n";
        let long = line.repeat(MAX_LAYER_BYTES / line.len() + 1);
        let text = format!("```rust\n{long}```\n\n```rust\nfn b() {{}}\n```\n");
        let (buf, syntax) = syntax_of("a.md", &text);
        assert_eq!(syntax.layers.single.len(), 1);
        assert_eq!(syntax.language_at(20).name, "markdown");
        assert_eq!(painted(&syntax, &buf, "fn"), "keyword");
        // As long as code can be.
        let long = line.repeat(MAX_LAYER_BYTES / line.len());
        let text = format!("```rust\n{long}```\n");
        let (_, syntax) = syntax_of("a.md", &text);
        assert_eq!(syntax.layers.single.len(), 1);
    }

    /// How long [`Syntax::update`] takes after one typed character, with
    /// the layers and with none. Run it with
    /// `cargo test -p med --lib measure_layers -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a test"]
    fn measure_layers() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |file: &str| std::fs::read_to_string(repo.join(file)).unwrap();
        let mut made = String::new();
        for block in 0..500 {
            made += &format!("## Part {block}\n\nSome text about part {block}.\n\n```rust\n");
            for line in 0..13 {
                made += &format!("fn f{block}_{line}(a: u32) -> u32 {{ a + {line} }}\n");
            }
            made += "```\n\n";
        }
        assert_eq!(made.lines().count(), 10_000);
        // More blocks than there can be layers.
        let more = format!("{made}{}", &made[..made.len() / 5]);
        // A query with predicates: comments with tags and tagged
        // templates, more of them than there can be layers.
        let mut script = String::new();
        for part in 0..400 {
            script += &format!(
                "/**\n * Adds {part}.\n * @param {{number}} value the number\n */\n\
                 function add{part}(value) {{\n  const style = css`a {{ width: {part}px }}`;\n  \
                 const total = value + {part};\n  return [style, total];\n}}\n\n"
            );
        }
        // All the shell scripts of a file are one layer.
        let mut nix = "{ pkgs }:\n{\n".to_string();
        for part in 0..300 {
            nix += &format!(
                "  p{part} = pkgs.stdenv.mkDerivation {{\n    name = \"p{part}\";\n    \
                 buildPhase = ''\n      make all{part}\n      echo ${{pkgs.hello}}/bin\n    '';\n  }};\n"
            );
        }
        nix += "}\n";
        let texts = [
            ("README.md", "a.md", read("README.md")),
            ("CHANGELOG.md", "a.md", read("CHANGELOG.md")),
            ("docs/lisp.md", "a.md", read("docs/lisp.md")),
            ("500 blocks", "a.md", made),
            ("600 blocks", "a.md", more),
            // More paragraphs than there can be layers of them.
            (
                "5000 paragraphs",
                "a.md",
                "some *text* and `code`\n\n".repeat(5000),
            ),
            ("400 functions", "a.js", script),
            ("300 packages", "a.nix", nix),
        ];
        for (name, file, text) in &texts {
            let lang = lang_for_path(Path::new(file)).unwrap();
            // In the middle of the text, and in the second word of the code
            // of the first block that has a language and comes after the
            // middle: a name there, and a longer name after each key.
            let middle = text.chars().count() / 2;
            let mut places = vec![("text", middle)];
            // In a comment with tags, in a name of the code after it, and
            // in a shell script.
            for (place, needle) in [
                ("comment", "the number"),
                ("code", "total ="),
                ("script", "make all"),
            ] {
                if let Some(found) = text[middle..].find(needle) {
                    places.push((place, middle + found + 2));
                }
            }
            let mut at = 0;
            let mut lines = text.split_inclusive('\n').peekable();
            while let Some(line) = lines.next() {
                at += line.chars().count();
                let named = line.starts_with("```") && line.trim_end().len() > 3;
                let word = lines.peek().and_then(|code| {
                    let space = code.find(' ')?;
                    Some(space + code[space..].find(char::is_alphabetic)?)
                });
                if let (true, true, Some(word)) = (named, at > middle, word) {
                    places.push(("code", at + word + 1));
                    break;
                }
            }
            for (place, at) in places {
                let mut times = Vec::new();
                let mut layers = 0;
                for injecting in [true, false] {
                    let mut buf = Buffer::new(text);
                    let mut syntax = Syntax::new(lang, &buf).unwrap();
                    syntax.injecting = injecting;
                    syntax.layers = Layers::default();
                    syntax.find_layers(&buf, None, &[]);
                    layers = layers.max(syntax.layers.iter().count());
                    let mut spent = Vec::new();
                    for step in 0..200 {
                        buf.take_edits();
                        buf.insert(at + step, "x");
                        let edits = buf.take_edits();
                        let start = std::time::Instant::now();
                        syntax.update(&buf, &edits);
                        spent.push(start.elapsed());
                    }
                    spent.sort();
                    times.push((spent[100], spent[199]));
                }
                let ((with, with_most), (without, without_most)) = (times[0], times[1]);
                println!(
                    "{name} ({} lines, {layers} layers), typing in {place}: \
                     {with:?} (most {with_most:?}) with layers, \
                     {without:?} (most {without_most:?}) with none",
                    text.lines().count()
                );
            }
        }
    }

    #[test]
    fn marks_in_markdown_text_are_highlighted() {
        let text = "# A *b* c\n\nsome *強調* and `code` and [連結](http://u)\n\n\
                    > quote **strong**\n> more `c2`\n\n- item with `c3`\n\n\
                    ```rust\nfn a() {}\n```\n\nlast _one_\n";
        let (mut buf, mut syntax) = syntax_of("a.md", text);
        for (needle, name) in [
            ("*b*", "emphasis"),
            ("*強調*", "emphasis"),
            ("`code`", "text.code.span"),
            ("連結", "link_text"),
            ("http://u", "link_uri"),
            ("**strong**", "emphasis.strong"),
            ("`c2`", "text.code.span"),
            ("`c3`", "text.code.span"),
            ("_one_", "emphasis"),
            ("fn", "keyword"),
        ] {
            assert_eq!(painted(&syntax, &buf, needle), name, "{needle}");
        }
        // What Markdown says of a title is under the marks in it.
        assert_eq!(names_over(&syntax, &buf, "b*"), ["title", "emphasis"]);
        // Each text is a layer, of a grammar that is no language.
        assert_eq!(syntax.layers.each.len(), 5);
        assert!(syntax.layers.combined.is_empty());
        assert!(syntax.layers.each.iter().all(|layer| layer.lang.is_none()));
        let parts: Vec<&str> = (syntax.layers.each.iter())
            .flat_map(|layer| &layer.ranges)
            .map(|r| &text[r.start_byte..r.end_byte])
            .collect();
        // The mark that starts a line of a quote is not text.
        assert!(parts.contains(&"quote **strong**\n") && parts.contains(&"more `c2`"));
        let at = |needle: &str| syntax.language_at(text.find(needle).unwrap()).name;
        assert_eq!(at("強調"), "markdown");
        assert_eq!(at("fn a"), "rust");

        for (old, new) in [
            // In a paragraph, and a mark made and unmade.
            ("some", "some more"),
            ("and `code`", "and **`code`**"),
            ("**`code`**", "`code`"),
            // A paragraph more, in the middle and at the end.
            ("- item", "new *text*\n\n- item"),
            ("last _one_\n", "last _one_\n\nand `two`\n"),
            // Paragraphs gone.
            ("new *text*\n\n", ""),
            ("> quote **strong**\n> more `c2`\n\n", ""),
            // A paragraph made code, and code made a paragraph.
            ("- item with `c3`", "    item with `c3`"),
            ("```rust\nfn a() {}\n```\n", "fn *a*\n"),
        ] {
            change(&mut buf, &mut syntax, old, new);
            assert_as_new(&syntax, &buf);
        }
        assert_eq!(painted(&syntax, &buf, "*a*"), "emphasis");
        assert_eq!(painted(&syntax, &buf, "`two`"), "text.code.span");
        // No text left: no layer.
        let all = buf.text();
        change(&mut buf, &mut syntax, &all, "```\ncode\n```\n");
        assert!(syntax.layers.each.is_empty());
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "```\ncode", "a *b*\n\n```\ncode");
        assert_eq!(painted(&syntax, &buf, "*b*"), "emphasis");
        assert_as_new(&syntax, &buf);
    }

    #[test]
    fn what_starts_a_markdown_file_is_highlighted() {
        let text = "---\ntitle: x\ntags: [a, b]\n---\n\n# A\n";
        let (mut buf, mut syntax) = syntax_of("a.md", text);
        assert!(names_at(&syntax, &buf, "title").contains(&"property".to_string()));
        assert!(names_at(&syntax, &buf, "tags").contains(&"property".to_string()));
        assert_eq!(syntax.language_at(text.find("title").unwrap()).name, "yaml");
        assert_eq!(
            syntax.language_at(text.find("# A").unwrap()).name,
            "markdown"
        );
        change(&mut buf, &mut syntax, "title: x", "title: x\nmore: 1");
        assert!(names_at(&syntax, &buf, "more").contains(&"property".to_string()));
        assert_as_new(&syntax, &buf);

        let text = "+++\ntitle = \"x\"\n+++\n\n# A\n";
        let (buf, syntax) = syntax_of("a.md", text);
        assert!(!names_at(&syntax, &buf, "title").is_empty());
        assert_eq!(painted(&syntax, &buf, "\"x\""), "string");
        assert_eq!(syntax.language_at(text.find("title").unwrap()).name, "toml");
    }

    #[test]
    fn code_in_code_is_highlighted() {
        let text = "# A\n\n<div class=\"k\">\n<script>const a = 1;</script>\n\
                    <style>p { color: red; }</style>\n</div>\n\ntext\n";
        let (mut buf, mut syntax) = syntax_of("a.md", text);
        assert_eq!(painted(&syntax, &buf, "const"), "keyword");
        assert_eq!(painted(&syntax, &buf, "color"), "property");
        assert_eq!(painted(&syntax, &buf, "class"), "attribute");
        let at = |syntax: &Syntax, buf: &Buffer, needle: &str| {
            syntax.language_at(buf.text().find(needle).unwrap()).name
        };
        assert_eq!(at(&syntax, &buf, "const"), "javascript");
        assert_eq!(at(&syntax, &buf, "color"), "css");
        assert_eq!(at(&syntax, &buf, "class"), "html");
        assert_eq!(at(&syntax, &buf, "text"), "markdown");
        let html = &syntax.layers.single[0];
        assert_eq!((html.depth, html.inner.single.len()), (0, 2));
        assert_eq!(html.inner.single[0].depth, 1);
        for (old, new) in [
            ("const a", "const ab"),
            ("class=\"k\"", "id=\"k\""),
            ("</script>", "let b = 2;</script>"),
            // A script more, and one gone.
            ("</div>", "<script>var c;</script>\n</div>"),
            ("<style>p { color: red; }</style>\n", ""),
            ("# A", "# A\n\nmore"),
            // The block is no longer HTML: its scripts go with it.
            ("<div id", "```\n<div id"),
        ] {
            change(&mut buf, &mut syntax, old, new);
            assert_as_new(&syntax, &buf);
        }
        assert!(syntax.layers.single.is_empty());

        // Markdown in Markdown in Markdown: the code in the last has a
        // layer, and code one deeper has none.
        let three = "`````markdown\n````markdown\n```rust\nfn a() {}\n```\n````\n`````\n";
        let (buf, syntax) = syntax_of("a.md", three);
        assert_eq!(painted(&syntax, &buf, "fn"), "keyword");
        assert_eq!(at(&syntax, &buf, "fn a"), "rust");
        let rust = &syntax.layers.single[0].inner.single[0].inner.single[0];
        assert_eq!(
            (rust.depth, rust.lang.unwrap().name),
            (MAX_DEPTH - 1, "rust")
        );
        let four = format!("``````markdown\n{three}``````\n");
        let (mut buf, mut syntax) = syntax_of("a.md", &four);
        assert!(names_at(&syntax, &buf, "fn").is_empty());
        assert_eq!(at(&syntax, &buf, "fn a"), "markdown");
        // One fence gone, and the code is three deep.
        change(&mut buf, &mut syntax, "``````markdown\n", "");
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "``````\n", "");
        assert_eq!(painted(&syntax, &buf, "fn"), "keyword");
        assert_as_new(&syntax, &buf);
    }

    #[test]
    fn svelte_astro_and_php_have_their_code_highlighted() {
        let svelte = "<script lang=\"ts\">\n  let count: number = 0;\n</script>\n\n\
                      <p class=\"a\">{count + 1}</p>\n\n<style>\n  p { color: red; }\n</style>\n";
        let (buf, syntax) = syntax_of("a.svelte", svelte);
        assert_eq!(painted(&syntax, &buf, "let"), "keyword");
        assert_eq!(painted(&syntax, &buf, "number"), "type.builtin");
        assert_eq!(painted(&syntax, &buf, "+"), "operator");
        assert_eq!(painted(&syntax, &buf, "color"), "property");
        let at = |text: &str, syntax: &Syntax, needle: &str| {
            syntax.language_at(text.find(needle).unwrap()).name
        };
        assert_eq!(at(svelte, &syntax, "let count"), "typescript");
        assert_eq!(at(svelte, &syntax, "count + 1"), "typescript");
        assert_eq!(at(svelte, &syntax, "color"), "css");
        assert_eq!(at(svelte, &syntax, "class"), "svelte");

        let astro = "---\nconst title = \"x\";\n---\n<html>\n<p class={title}>{title.length}</p>\n\
                     <style>\np { color: red; }\n</style>\n<script>\nlet b = 2;\n</script>\n</html>\n";
        let (buf, syntax) = syntax_of("a.astro", astro);
        assert_eq!(painted(&syntax, &buf, "const"), "keyword");
        assert_eq!(painted(&syntax, &buf, "length"), "property");
        assert_eq!(painted(&syntax, &buf, "color"), "property");
        assert_eq!(painted(&syntax, &buf, "let"), "keyword");
        assert_eq!(at(astro, &syntax, "const title"), "typescript");
        assert_eq!(at(astro, &syntax, "title}"), "typescript");
        assert_eq!(at(astro, &syntax, "color"), "css");
        assert_eq!(at(astro, &syntax, "<p"), "astro");

        // The HTML around the code of a PHP file is one text, in two
        // parts here; the script in it is code in code.
        let php = "<html>\n<?php\n// c\necho 1;\n?>\n<script>const z = 3;</script>\n\
                   <p class=\"k\">hi</p>\n</html>\n";
        let (mut buf, mut syntax) = syntax_of("a.php", php);
        assert_eq!(painted(&syntax, &buf, "class"), "attribute");
        assert_eq!(painted(&syntax, &buf, "const"), "keyword");
        assert_eq!(at(php, &syntax, "<html>"), "html");
        assert_eq!(at(php, &syntax, "echo"), "php");
        assert_eq!(at(php, &syntax, "const z"), "javascript");
        assert_eq!(at(php, &syntax, "class"), "html");
        assert_eq!(syntax.layers.combined[0].ranges.len(), 2);
        for (old, new) in [
            ("echo 1;", "echo 12;"),
            ("const z", "const zz"),
            ("<p class", "<?php echo 2; ?>\n<p class"),
            ("<html>\n", ""),
        ] {
            change(&mut buf, &mut syntax, old, new);
            assert_as_new(&syntax, &buf);
        }
        assert_eq!(syntax.layers.combined[0].ranges.len(), 2);
    }

    #[test]
    fn layers_in_layers_have_their_limit() {
        // The HTML blocks leave room for some of their scripts: the
        // first ones in the text.
        let block = "<div>\n<script>const a = 1;</script>\n</div>\n\n";
        let blocks = 300;
        let text = block.repeat(blocks);
        let (mut buf, mut syntax) = syntax_of("a.md", &text);
        let scripts = |syntax: &Syntax| -> usize {
            (syntax.layers.single.iter())
                .map(|layer| layer.inner.single.len())
                .sum()
        };
        assert_eq!(syntax.layers.single.len(), blocks);
        assert_eq!(scripts(&syntax), MAX_LAYERS - blocks);
        assert!(syntax.over);
        let code = |index: usize| block.len() * index + block.find("const").unwrap();
        assert_eq!(
            syntax.language_at(code(MAX_LAYERS - blocks - 1)).name,
            "javascript"
        );
        assert_eq!(syntax.language_at(code(MAX_LAYERS - blocks)).name, "html");
        for (at, new) in [
            // In a script with a layer, in one with none, in a block.
            (code(10), "x"),
            (code(blocks - 1), "y"),
            (block.len() * 20 + 1, "z"),
            // A block more.
            (0, block),
        ] {
            buf.take_edits();
            buf.insert(at, new);
            let edits = buf.take_edits();
            syntax.update(&buf, &edits);
            assert!(syntax.over);
            assert_as_new(&syntax, &buf);
        }
        assert_eq!(scripts(&syntax), MAX_LAYERS - syntax.layers.single.len());
        // Blocks gone, until there is room for every script.
        buf.take_edits();
        buf.edit(0..block.len() * 51, "");
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        assert_as_new(&syntax, &buf);
        assert!(!syntax.over);
        assert_eq!(scripts(&syntax), buf.text().matches("<script>").count());
        buf.take_edits();
        buf.insert(code(100), "w");
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        assert_as_new(&syntax, &buf);
    }

    #[test]
    fn text_too_long_for_one_layer_has_none() {
        // The HTML of a PHP file is one layer, in two parts here.
        let line = "<p class=\"k\">some text that goes on</p>\n";
        let count = MAX_LAYER_BYTES / line.len() + 1;
        let text = format!("<?php echo 1; ?>\n{}", line.repeat(count));
        let (mut buf, mut syntax) = syntax_of("a.php", &text);
        assert!(syntax.layers.combined[0].tree.is_none());
        assert!(names_at(&syntax, &buf, "class").is_empty());
        let edit = |buf: &mut Buffer, syntax: &mut Syntax, range: Range<usize>, new: &str| {
            buf.take_edits();
            buf.edit(range, new);
            let edits = buf.take_edits();
            syntax.update(buf, &edits);
        };
        // Still too long after an edit.
        edit(&mut buf, &mut syntax, 20..20, "x");
        assert!(syntax.layers.combined[0].tree.is_none());
        // Two lines gone: it can be parsed.
        let start = text.find("<p").unwrap();
        edit(&mut buf, &mut syntax, start..start + line.len() * 2, "");
        assert!(syntax.layers.combined[0].tree.is_some());
        assert_eq!(painted(&syntax, &buf, "class"), "attribute");
        assert_as_new(&syntax, &buf);
        // And too long again.
        edit(&mut buf, &mut syntax, start..start, &line.repeat(3));
        assert!(syntax.layers.combined[0].tree.is_none());
        assert_as_new(&syntax, &buf);
    }

    #[test]
    fn the_first_paragraphs_have_layers() {
        let paragraph = "some *text*\n\n";
        let text = paragraph.repeat(MAX_EACH + 3);
        let (mut buf, mut syntax) = syntax_of("a.md", &text);
        assert_eq!(syntax.layers.each.len(), MAX_EACH);
        assert!(syntax.layers.cut_each);
        let mark = |index: usize| paragraph.len() * index + 5;
        let captured =
            |syntax: &Syntax, buf: &Buffer, at: usize| !syntax.captures(buf, at..at + 1).is_empty();
        assert!(captured(&syntax, &buf, mark(MAX_EACH - 1)));
        assert!(!captured(&syntax, &buf, mark(MAX_EACH)));
        // Edits in a paragraph with a layer and in one with none; a
        // paragraph more at the start; a code block, which is counted
        // apart from the paragraphs.
        for (at, new) in [
            (mark(7), "x"),
            (mark(MAX_EACH + 1), "y"),
            (0, "new `one`\n\n"),
            (0, "```rust\nfn a() {}\n```\n\n"),
        ] {
            buf.take_edits();
            buf.insert(at, new);
            let edits = buf.take_edits();
            syntax.update(&buf, &edits);
            assert_eq!(syntax.layers.each.len(), MAX_EACH, "{new}");
            assert_as_new(&syntax, &buf);
        }
        assert_eq!(syntax.layers.single.len(), 1);
        assert_eq!(painted(&syntax, &buf, "fn"), "keyword");
        // Paragraphs gone, until each one left has a layer.
        buf.take_edits();
        buf.edit(0..paragraph.len() * 8, "");
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        assert!(!syntax.layers.cut_each);
        assert_as_new(&syntax, &buf);
    }

    #[test]
    fn a_language_with_no_injections_has_no_layers() {
        let (buf, syntax) = syntax_of("a.rs", "fn main() {\n    println!(\"{}\", 1);\n}\n");
        assert!(syntax.layers.single.is_empty());
        assert_eq!(syntax.capture_names(), syntax.grammar.query.capture_names());
        assert_eq!(names_at(&syntax, &buf, "fn"), ["keyword"]);
        // Only the grammars named use their injection queries, and each
        // of those has one that works.
        let mut injecting = Vec::new();
        for lang in LANGS {
            let Some(grammar) = grammar(lang.grammar) else {
                continue;
            };
            assert_eq!(
                grammar.injections.is_some(),
                INJECTING.contains(&lang.grammar),
                "{}",
                lang.name
            );
            if grammar.injections.is_some() {
                injecting.push(lang.grammar);
            }
        }
        injecting.sort_unstable();
        injecting.dedup();
        let mut named = INJECTING.to_vec();
        named.sort_unstable();
        assert_eq!(injecting, named);
    }

    #[test]
    fn a_query_can_be_without_its_predicates() {
        // Not what sets a property, not what is in a comment or in a
        // string, and a bracket in a string does not end a predicate.
        let source = "((a) @x (#eq? @x \"b)\") (#set! injection.language \"c\"))\n\
                      ; (#eq? @x \"y\")\n\
                      ((d) @x (#match? @x \"^(e|f)$\") (#not-any-of? @x \"g\" \"h\"))\n\
                      ((i) @x (#set! k \"(#eq? 1 2)\"))\n";
        let bare = "((a) @x  (#set! injection.language \"c\"))\n\
                    ; (#eq? @x \"y\")\n\
                    ((d) @x  )\n\
                    ((i) @x (#set! k \"(#eq? 1 2)\"))\n";
        assert_eq!(without_predicates(source), bare);
        assert_eq!(without_predicates("(a) @x"), "(a) @x");
        assert_eq!(without_predicates("(#eq? @x \"y"), "");
        // The queries in use: those with predicates have the other query.
        for (name, predicates) in [("markdown", false), ("javascript", true), ("nix", true)] {
            let injections = grammar(name).unwrap().injections.as_ref().unwrap();
            assert_eq!(injections.bare.is_some(), predicates, "{name}");
        }
    }

    #[test]
    fn more_languages_have_code_of_other_languages() {
        // What a file has, and for each text in it the language there
        // and the capture that paints it.
        type Wanted = [(&'static str, &'static str, &'static str)];
        let cases: &[(&str, &str, &Wanted)] = &[
            (
                "a.js",
                "/** Adds.\n * @param {number} a\n */\nfunction f(a) {}\n\
                 const s = css`a { color: red }`;\nconst q = sql`select 1 from t`;\n",
                // The comment's grammar is no language of med's.
                &[
                    ("@param", "javascript", "keyword"),
                    ("number", "javascript", "type"),
                    ("color", "css", "property"),
                    ("select", "sql", "keyword"),
                    ("function", "javascript", "keyword"),
                ],
            ),
            (
                "a.ts",
                "/** @returns {void} */\nfunction f(a: number): void {}\nconst s = css`a { color: red }`;\n",
                &[
                    ("@returns", "typescript", "keyword"),
                    ("color", "css", "property"),
                ],
            ),
            (
                "a.tsx",
                "const s = css`a { color: red }`;\nconst e = <p>{s}</p>;\n",
                &[("color", "css", "property")],
            ),
            (
                "a.nix",
                "{ pkgs }:\npkgs.mkShell {\n  shellHook = ''\n    export A=1\n    \
                 echo ${pkgs.hello}/bin\n  '';\n  text = /* python */ ''\n    def f(): pass\n  '';\n  \
                 other = ''\n    not code\n  '';\n}\n",
                // What is in `${}` is Nix, and so is a string that is
                // no script.
                &[
                    ("export", "bash", "keyword"),
                    ("echo", "bash", "function"),
                    ("def", "python", "keyword"),
                    ("hello", "nix", "property"),
                    ("not code", "nix", ""),
                ],
            ),
            (
                "Dockerfile",
                "FROM alpine\nRUN apk add curl\nRUN <<EOF\nexport A=1\nEOF\n\
                 COPY <<EOF /a.json\n{\"a\": 1}\nEOF\n",
                &[
                    ("apk", "bash", "function"),
                    ("export", "bash", "keyword"),
                    ("\"a\"", "json", "string"),
                    ("FROM", "dockerfile", "keyword"),
                ],
            ),
            (
                "a.hs",
                "module A where\nq = [sql|select 1 from t|]\nj = [aesonQQ|{\"a\": 1}|]\n\
                 x = [json|{\"b\": 2}|]\ny = [nope|select|]\n",
                &[
                    ("select", "sql", "keyword"),
                    ("\"a\"", "json", "string"),
                    ("\"b\"", "json", "string"),
                    ("nope|select", "haskell", ""),
                ],
            ),
            (
                "a.elm",
                "module A exposing (..)\n\nshader =\n    [glsl|\n        void main () {}\n    |]\n",
                &[("void", "glsl", "type")],
            ),
            (
                "a.lua",
                "local ffi = require('ffi')\nffi.cdef[[\n  int printf(const char *fmt, ...);\n]]\n\
                 local s = [[ not c ]]\n",
                &[("int", "c", "type"), ("not c", "lua", "")],
            ),
            // Other names of a language in a Markdown file. `lisp` is not
            // one: med's own Lisp is a different language.
            (
                "a.md",
                "```golang\nfunc f() {}\n```\n\n``` {.python}\ndef f(): pass\n```\n\n\
                 ```lisp\n(define b 2)\n```\n",
                &[
                    ("func", "go", "keyword"),
                    ("pass", "python", "keyword"),
                    ("define", "markdown", ""),
                ],
            ),
        ];
        for (file, text, wanted) in cases {
            let (buf, syntax) = syntax_of(file, text);
            for (needle, language, name) in *wanted {
                let at = text.find(needle).unwrap();
                assert_eq!(syntax.language_at(at).name, *language, "{file}: {needle}");
                assert_eq!(painted(&syntax, &buf, needle), *name, "{file}: {needle}");
            }
        }
    }

    #[test]
    fn layers_of_a_query_with_predicates_follow_edits() {
        let text = "const a = 1;\nconst s = css`a { color: red }`;\nconst q = sql`select 1`;\n\
                    /** @param a */\nfunction f(a) {}\n";
        let (mut buf, mut syntax) = syntax_of("a.js", text);
        let language = |syntax: &Syntax, buf: &Buffer, needle: &str| {
            syntax.language_at(buf.text().find(needle).unwrap()).name
        };
        type Wanted<'a> = &'a [(&'a str, &'a str)];
        let edit = |buf: &mut Buffer, syntax: &mut Syntax, old: &str, new: &str, wanted: Wanted| {
            change(buf, syntax, old, new);
            // The query was asked about the changed places only.
            assert!(!syntax.layers.whole);
            for (needle, name) in wanted {
                assert_eq!(
                    language(syntax, buf, needle),
                    *name,
                    "{old} to {new}: {needle}"
                );
            }
            assert_as_new(syntax, buf);
        };
        let (buf, syntax) = (&mut buf, &mut syntax);
        // The name before a template: only some names say what it is.
        edit(
            buf,
            syntax,
            "css",
            "cs",
            &[("color", "javascript"), ("select", "sql")],
        );
        edit(
            buf,
            syntax,
            "cs`",
            "css`",
            &[("color", "css"), ("select", "sql")],
        );
        edit(buf, syntax, "sql", "css", &[("select", "css")]);
        // In the template, and far from it.
        edit(buf, syntax, "red", "blue", &[("color", "css")]);
        edit(buf, syntax, "const a", "const b", &[("color", "css")]);
        // A comment with tags is one only if it starts with `/**`.
        assert_eq!(painted(syntax, buf, "@param"), "keyword");
        edit(buf, syntax, "/** @", "/* @", &[("color", "css")]);
        assert_eq!(painted(syntax, buf, "@param"), "");
        edit(buf, syntax, "/* @", "/** @", &[]);
        assert_eq!(painted(syntax, buf, "@param"), "keyword");

        // The strings of a Nix file that are scripts go by the name they
        // are given; they are all one layer.
        let text =
            "{\n  buildPhase = ''\n    make all\n  '';\n  other = ''\n    export A=1\n  '';\n}\n";
        let (mut buf, mut syntax) = syntax_of("a.nix", text);
        assert_eq!(language(&syntax, &buf, "make"), "bash");
        assert_eq!(language(&syntax, &buf, "export"), "nix");
        change(&mut buf, &mut syntax, "other", "shellHook");
        assert_eq!(language(&syntax, &buf, "export"), "bash");
        assert_eq!(syntax.layers.combined[0].contents.len(), 2);
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "buildPhase", "build");
        assert_eq!(language(&syntax, &buf, "make"), "nix");
        assert_eq!(language(&syntax, &buf, "export"), "bash");
        assert_as_new(&syntax, &buf);
    }

    const RUST: &str = "\
// one
// two
struct Point {
    x: i32,
}

fn add(left: i32, right: i32) -> i32 {
    let sum = left + right;
    sum
}
";

    fn rust() -> (Buffer, Syntax) {
        let lang = lang_for_path(Path::new("a.rs")).unwrap();
        let buf = Buffer::new(RUST);
        let syntax = Syntax::new(lang, &buf).unwrap();
        (buf, syntax)
    }

    /// The text object at the first `needle`.
    fn object(needle: &str, kind: char, around: bool) -> Option<String> {
        use med_vim::SyntaxTree as _;
        let (buf, mut syntax) = rust();
        let pos = buf.byte_to_char(RUST.find(needle).unwrap());
        let (start, end) = syntax.object(&buf, pos, kind, around)?;
        Some(buf.slice_string(start..end))
    }

    #[test]
    fn finds_text_objects_in_the_tree() {
        let function = &RUST[RUST.find("fn add").unwrap()..RUST.len() - 1];
        assert_eq!(object("sum =", 'f', true).as_deref(), Some(function));
        assert_eq!(
            object("sum =", 'f', false).as_deref(),
            Some("let sum = left + right;\n    sum")
        );
        assert_eq!(
            object("x: i32", 't', true).as_deref(),
            Some("struct Point {\n    x: i32,\n}")
        );
        assert_eq!(object("x: i32", 't', false).as_deref(), Some("x: i32,"));
        assert_eq!(
            object("left: i32", 'a', false).as_deref(),
            Some("left: i32")
        );
        assert_eq!(
            object("left: i32", 'a', true).as_deref(),
            Some("left: i32, ")
        );
        assert_eq!(
            object("right: i32", 'a', true).as_deref(),
            Some(", right: i32")
        );
        // On the bracket: the argument that comes next.
        assert_eq!(object("(left", 'a', false).as_deref(), Some("left: i32"));
        assert_eq!(object("one", 'c', true).as_deref(), Some("// one\n// two"));
        // Not in one at all.
        assert_eq!(object("x: i32", 'f', true), None);
        assert_eq!(object("x: i32", 'q', true), None);
    }

    #[test]
    fn finds_neighbors_and_what_encloses() {
        use med_vim::SyntaxTree as _;
        let (buf, mut syntax) = rust();
        let at = |needle: &str| buf.byte_to_char(RUST.find(needle).unwrap());
        assert_eq!(syntax.neighbor(&buf, 0, 'f', true), Some(at("fn add")));
        assert_eq!(
            syntax.neighbor(&buf, at("sum ="), 'f', false),
            Some(at("fn add"))
        );
        assert_eq!(syntax.neighbor(&buf, at("fn add"), 'f', true), None);
        assert_eq!(
            syntax.neighbor(&buf, at("fn add"), 't', false),
            Some(at("struct"))
        );
        assert_eq!(
            syntax.neighbor(&buf, at("left:"), 'a', true),
            Some(at("right:"))
        );
        assert_eq!(
            syntax.neighbor(&buf, at("struct"), 'c', false),
            Some(at("// two"))
        );

        // From a name out: the expression, the statement, the block…
        let mut range = (at("left +"), at("left +") + 1);
        let mut seen = Vec::new();
        while let Some(next) = syntax.enclosing(&buf, range.0, range.1) {
            assert!(next.0 <= range.0 && next.1 >= range.1 && next != range);
            seen.push(buf.slice_string(next.0..next.1));
            range = next;
        }
        assert_eq!(seen[0], "left");
        assert_eq!(seen[1], "left + right");
        assert_eq!(seen[2], "let sum = left + right;");
        assert!(seen.last().unwrap().starts_with("// one"));
    }

    #[test]
    fn answers_for_the_text_as_it_is() {
        use med_vim::SyntaxTree as _;
        let (mut buf, mut syntax) = rust();
        // Edited, and the tree not told yet.
        buf.take_edits();
        buf.insert(0, "fn first() {}\n");
        assert_eq!(
            syntax.neighbor(&buf, 0, 'f', true),
            Some(buf.text().find("fn add").unwrap())
        );
        assert_eq!(syntax.object(&buf, 3, 'f', true), Some((0, 13)));
        // Told afterwards, it is none the worse.
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        assert_eq!(syntax.object(&buf, 3, 'f', true), Some((0, 13)));
        buf.insert(0, "\n");
        let edits = buf.take_edits();
        syntax.update(&buf, &edits);
        assert_eq!(syntax.object(&buf, 4, 'f', true), Some((1, 14)));
    }

    fn scopes_of(lang: &str, text: &str) -> Vec<Vec<(usize, usize)>> {
        let buf = Buffer::new(text);
        let syntax = Syntax::new(lang_named(lang).unwrap(), &buf).unwrap();
        (0..buf.line_count())
            .map(|line| syntax.scopes(&buf, line))
            .collect()
    }

    #[test]
    fn finds_the_scopes_a_line_is_in() {
        let scopes = scopes_of(
            "rust",
            "mod m {\n\
             impl X {\n\
             \x20   fn f() {\n\
             \x20       let g = |x| {\n\
             \x20           x\n\
             \x20       };\n\
             \n\
             \x20   }\n\
             }\n\
             }\n",
        );
        let (m, x, f) = ((0, 9), (1, 8), (2, 7));
        assert_eq!(scopes[0], []);
        assert_eq!(scopes[1], [m]);
        assert_eq!(scopes[2], [m, x]);
        // In a closure: not one of them.
        assert_eq!(scopes[4], [m, x, f]);
        // A blank line, and the line that closes it, are in it.
        assert_eq!(scopes[6], [m, x, f]);
        assert_eq!(scopes[7], [m, x, f]);
        assert_eq!(scopes[9], [m]);
    }

    #[test]
    fn a_scope_ends_with_its_last_line_not_the_break_after() {
        let scopes = scopes_of(
            "python",
            "class A:\n    def f(self):\n        return 1\n\n    x = 2\ny = 3\n",
        );
        assert_eq!(scopes[2], [(0, 4), (1, 2)]);
        assert_eq!(scopes[3], [(0, 4)]);
        assert_eq!(scopes[4], [(0, 4)]);
        assert_eq!(scopes[5], []);

        let scopes = scopes_of("markdown", "# A\n\ntext\n\n## B\n\nmore\n\n# C\n\nend\n");
        assert_eq!(scopes[2], [(0, 7)]);
        assert_eq!(scopes[6], [(0, 7), (4, 7)]);
        assert_eq!(scopes[10], [(8, 10)]);
    }

    #[test]
    fn folds_are_the_nodes_over_lines() {
        let text = "/// doc\n\
                    /// more\n\
                    fn f(\n\
                    \x20   a: u8,\n\
                    ) {\n\
                    \x20   if a {\n\
                    \x20       g();\n\
                    \x20   } else {\n\
                    \x20       h();\n\
                    \x20   }\n\
                    }\n\
                    fn one() {}\n";
        let buf = Buffer::new(text);
        let syntax = Syntax::new(lang_named("rust").unwrap(), &buf).unwrap();
        // The comments, the function, its body from where it starts on a
        // line of its own, the `if` and its `else`; not `one`.
        assert_eq!(
            syntax.folds(&buf),
            [(0, 1), (2, 10), (4, 10), (5, 9), (7, 9)]
        );
    }

    #[test]
    fn folds_go_by_indent_without_a_tree() {
        use super::indent_folds;
        let indents = |text: &str| -> Vec<Option<usize>> {
            text.lines()
                .map(|line| {
                    let blanks = line.len() - line.trim_start().len();
                    (!line.trim().is_empty()).then_some(blanks)
                })
                .collect()
        };
        let text = "a\n  b\n    c\n\n  d\ne\n  f\n\ng\n";
        assert_eq!(indent_folds(indents(text)), [(0, 4), (1, 2), (5, 6)]);
        assert_eq!(indent_folds(indents("a\nb\n")), []);
    }

    /// A Markdown file with a block of Rust and a block of Python.
    const BLOCKS: &str = "# Title\n\nsome text\n\n```rust\nconst A: u8 = 1;\n\n\
        fn add(left: i32, right: i32) -> i32 {\n    // sum\n    left + right\n}\n```\n\n\
        more `text`\n\n```python\ndef f(x):\n    return x\n```\n";

    const RUST_FN: &str = "fn add(left: i32, right: i32) -> i32 {\n    // sum\n    left + right\n}";

    #[test]
    fn text_objects_are_found_in_code_of_other_languages() {
        use med_vim::SyntaxTree as _;
        let (mut buf, mut syntax) = syntax_of("a.md", BLOCKS);
        let mut object = |buf: &Buffer, needle: &str, kind: char, around: bool| {
            let pos = buf.byte_to_char(buf.text().find(needle).unwrap());
            let (start, end) = syntax.object(buf, pos, kind, around)?;
            Some(buf.slice_string(start..end))
        };
        assert_eq!(object(&buf, "left +", 'f', true).as_deref(), Some(RUST_FN));
        assert_eq!(
            object(&buf, "left +", 'f', false).as_deref(),
            Some("// sum\n    left + right")
        );
        assert_eq!(
            object(&buf, "right: i32", 'a', true).as_deref(),
            Some(", right: i32")
        );
        assert_eq!(object(&buf, "// sum", 'c', true).as_deref(), Some("// sum"));
        assert_eq!(
            object(&buf, "return", 'f', true).as_deref(),
            Some("def f(x):\n    return x")
        );
        // In the code but in no function, and in the text: there is none,
        // and not all the file.
        assert_eq!(object(&buf, "const A", 'f', true), None);
        assert_eq!(object(&buf, "some text", 'f', true), None);
        // The text changed and the tree was not told.
        buf.insert(0, "a line\n\n");
        assert_eq!(object(&buf, "left +", 'f', true).as_deref(), Some(RUST_FN));

        // Code with no function around the cursor, in a function of the
        // code it is in: the HTML in a function of a PHP file.
        let text = "<?php\nfunction f() {\n?>\n<p>text</p>\n<?php\n}\n";
        let (buf, mut syntax) = syntax_of("a.php", text);
        assert_eq!(syntax.language_at(text.find("text").unwrap()).name, "html");
        let pos = buf.byte_to_char(text.find("text").unwrap());
        let (start, end) = syntax.object(&buf, pos, 'f', true).unwrap();
        assert_eq!(buf.slice_string(start..end), text[6..].trim_end());
    }

    #[test]
    fn a_selection_grows_from_code_to_the_text_around_it() {
        use med_vim::SyntaxTree as _;
        let (buf, mut syntax) = syntax_of("a.md", BLOCKS);
        let at = buf.byte_to_char(BLOCKS.find("left +").unwrap());
        let mut range = (at, at + 1);
        let mut seen = Vec::new();
        while let Some(next) = syntax.enclosing(&buf, range.0, range.1) {
            assert!(next.0 <= range.0 && next.1 >= range.1 && next != range);
            seen.push(buf.slice_string(next.0..next.1));
            range = next;
        }
        let code = "const A: u8 = 1;\n\n".to_string() + RUST_FN + "\n";
        let block = format!("```rust\n{code}```\n");
        // The name, the expression, the body, the function, all the code,
        // its block, and the section of the file.
        let want = [
            "left",
            "left + right",
            "{\n    // sum\n    left + right\n}",
            RUST_FN,
            &code,
            &block,
            BLOCKS,
        ];
        assert_eq!(seen, want);

        // A selection from the code to the text after it is not in the
        // code: the nodes are those of the file.
        let start = buf.byte_to_char(BLOCKS.find("left +").unwrap());
        let end = buf.byte_to_char(BLOCKS.find("more").unwrap()) + 1;
        assert_eq!(
            syntax.enclosing(&buf, start, end),
            Some((0, buf.len_chars()))
        );
    }

    #[test]
    fn the_next_function_can_be_in_code_of_another_language() {
        use med_vim::SyntaxTree as _;
        let (buf, mut syntax) = syntax_of("a.md", BLOCKS);
        let at = |needle: &str| buf.byte_to_char(BLOCKS.find(needle).unwrap());
        assert_eq!(syntax.neighbor(&buf, 0, 'f', true), Some(at("fn add")));
        assert_eq!(
            syntax.neighbor(&buf, at("fn add"), 'f', true),
            Some(at("def f"))
        );
        assert_eq!(syntax.neighbor(&buf, at("def f"), 'f', true), None);
        assert_eq!(
            syntax.neighbor(&buf, at("return"), 'f', false),
            Some(at("def f"))
        );
        assert_eq!(
            syntax.neighbor(&buf, at("def f"), 'f', false),
            Some(at("fn add"))
        );
        assert_eq!(syntax.neighbor(&buf, at("fn add"), 'f', false), None);
        assert_eq!(syntax.neighbor(&buf, 0, 'c', true), Some(at("// sum")));
        assert_eq!(
            syntax.neighbor(&buf, at("fn add"), 'a', true),
            Some(at("left: i32"))
        );

        // In code that is many parts of the file: a Svelte file's.
        let text = "<script>\n  function f() {}\n</script>\n<p>{g(1)}</p>\n";
        let (buf, mut syntax) = syntax_of("a.svelte", text);
        let function = buf.byte_to_char(text.find("function").unwrap());
        assert_eq!(syntax.neighbor(&buf, 0, 'f', true), Some(function));
    }

    #[test]
    fn code_of_other_languages_can_be_folded() {
        let folds = |file: &str, text: &str| {
            let (buf, syntax) = syntax_of(file, text);
            syntax.folds(&buf)
        };
        // The function of the script, lines 5 to 7, and the rule of the
        // style, lines 11 to 13, with the elements of the file.
        let html = "<html>\n<body>\n<p>a\nb</p>\n<script>\nfunction f() {\n  return 1;\n}\n\
            const a = 1;\n</script>\n<style>\np {\n  color: red;\n}\n</style>\n</body>\n</html>\n";
        assert_eq!(
            folds("a.html", html),
            [(0, 16), (1, 15), (2, 3), (4, 9), (5, 7), (10, 14), (11, 13)]
        );
        // The function in the block, and its body from the next line.
        assert_eq!(
            folds("a.md", BLOCKS),
            [(0, 18), (4, 11), (5, 10), (7, 10), (15, 18), (16, 17)]
        );
        // The marks in the text of a Markdown file are not folded: the
        // `*a\nb*` here is not.
        assert_eq!(
            folds("a.md", "Text *a\nb* more\ntext `c`\n\n- one\n  two\n"),
            [(0, 5), (4, 5)]
        );
        // Code that is many parts of the file, parsed as one: the script
        // and the style of a Svelte file.
        let svelte = "<script>\n  function f() {\n    return 1;\n  }\n</script>\n\n\
            <style>\n  p {\n    color: red;\n  }\n</style>\n";
        assert_eq!(folds("a.svelte", svelte), [(0, 4), (1, 3), (6, 10), (7, 9)]);
        // But not a node from one part into the next: the `<div>` here,
        // lines 1 to 4, is around PHP code. These are the PHP tree's.
        let php = "<?php $a = 1; ?>\n<div>\n  <?php echo $a; ?>\n  <p>b</p>\n</div>\n";
        let (buf, syntax) = syntax_of("a.php", php);
        assert_eq!(syntax.layers.combined[0].contents.len(), 2);
        assert_eq!(syntax.folds(&buf), [(0, 2), (1, 2), (2, 4), (3, 4)]);
    }

    #[test]
    fn a_line_is_in_the_scopes_of_code_of_other_languages() {
        let scopes = |file: &str, text: &str, line: usize| {
            let (buf, syntax) = syntax_of(file, text);
            syntax.scopes(&buf, line)
        };
        // The function of a Svelte file's script.
        let svelte = "<script>\n  function f() {\n    const a = 1;\n    return a;\n  }\n\
            </script>\n\n<p>{f()}</p>\n";
        assert_eq!(scopes("a.svelte", svelte, 1), []);
        assert_eq!(scopes("a.svelte", svelte, 3), [(1, 4)]);
        assert_eq!(scopes("a.svelte", svelte, 5), []);
        // The section of a Markdown file, then the function in its block.
        assert_eq!(scopes("a.md", BLOCKS, 9), [(0, 18), (7, 10)]);
        assert_eq!(scopes("a.md", BLOCKS, 5), [(0, 18)]);
        assert_eq!(scopes("a.md", BLOCKS, 17), [(0, 18), (16, 17)]);
    }

    #[test]
    fn code_of_other_languages_has_its_own_comments() {
        use med_vim::SyntaxTree as _;
        let (buf, mut syntax) = syntax_of("a.md", BLOCKS);
        let mut comment = |needle: &str| {
            let pos = buf.byte_to_char(BLOCKS.find(needle).unwrap());
            syntax.line_comment_at(&buf, pos)
        };
        assert_eq!(comment("left +"), Some(Some("//".to_string())));
        assert_eq!(comment("return"), Some(Some("#".to_string())));
        // The file's own text, and the marks in it: the file's language
        // says.
        assert_eq!(comment("some text"), None);
        assert_eq!(comment("`text`"), None);
        assert_eq!(comment("```rust"), None);

        // CSS has no line comments, and says so.
        let text = "<script>\nlet a;\n</script>\n<style>\np { color: red }\n</style>\n";
        let (buf, mut syntax) = syntax_of("a.html", text);
        let mut comment = |needle: &str| {
            let pos = buf.byte_to_char(text.find(needle).unwrap());
            syntax.line_comment_at(&buf, pos)
        };
        assert_eq!(comment("let a"), Some(Some("//".to_string())));
        assert_eq!(comment("color"), Some(None));
        assert_eq!(comment("<style>"), None);
    }
}
