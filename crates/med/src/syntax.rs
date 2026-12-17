//! Languages and tree-sitter highlighting.
//!
//! Grammars and highlight queries come from gpui-component's language
//! registry (plus a few of our own); parsing and querying run directly
//! against the editor's rope.

use gpui::component::highlighter::LanguageRegistry;
use med_core::{Buffer, Edit};
use ropey::Rope;
use std::collections::HashMap;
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
}

/// The grammars whose injection queries are used: the code in a Markdown
/// file's fenced blocks, the scripts and styles of an HTML file.
const INJECTING: &[&str] = &["markdown", "html"];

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
}

/// What a pattern of an injection query sets with `#set!`.
struct Pattern {
    language: Option<String>,
    /// Everything the pattern finds is parsed as one text. Not done yet:
    /// such a pattern is passed over.
    combined: bool,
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
                Pattern {
                    language: set("injection.language")
                        .and_then(|property| property.value.as_deref())
                        .map(str::to_string),
                    combined: set("injection.combined").is_some(),
                    include_children: set("injection.include-children").is_some(),
                }
            })
            .collect();
        Some(Self {
            content,
            language: query.capture_index_for_name("injection.language"),
            patterns,
            query,
        })
    }
}

fn load_grammar(name: &str) -> Option<Grammar> {
    let (language, highlights, injections) = match own_grammar(name) {
        Some((language, highlights)) => (language, highlights.to_string(), String::new()),
        None => {
            let config = LanguageRegistry::singleton().language(name)?;
            let (highlights, injections) = (&config.highlights, &config.injections);
            (
                config.language?,
                highlights.to_string(),
                injections.to_string(),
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
    let name = name
        .trim()
        .split(|c: char| c.is_whitespace() || c == ',')
        .next()?
        .to_lowercase();
    if name.is_empty() {
        return None;
    }
    let other = OTHER_NAMES.iter().find(|(other, _)| *other == name);
    lang_named(&name)
        .or_else(|| lang_for_path(Path::new(&format!("x.{name}"))))
        .or_else(|| lang_named(other?.1))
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
/// there must be an end to the work.
const MAX_LAYERS: usize = 512;

/// Code longer than this, in bytes, gets no layer.
const MAX_LAYER_BYTES: usize = 512 * 1024;

/// Text of another language inside a buffer's, with a tree of its own.
struct Layer {
    grammar: &'static Grammar,
    lang: &'static LangInfo,
    tree: Tree,
    /// The parts of the buffer it is, in order.
    ranges: Vec<tree_sitter::Range>,
    /// How many layers it is inside: 0 for one in the buffer's language.
    depth: u8,
    /// Where the names of its grammar's captures start in
    /// [`Syntax::capture_names`].
    base: u32,
    /// The pattern of the injection query that found it, and the node
    /// that pattern took as the text: the layer's ranges are all of that
    /// node, or it without some of its children.
    pattern: usize,
    content: Range<usize>,
    /// An edit since the tree was parsed was in its text, or at an end
    /// of it: the tree is not of the text as it is.
    touched: bool,
}

/// Text of another language that an injection query found.
struct Found {
    lang: &'static LangInfo,
    ranges: Vec<tree_sitter::Range>,
    pattern: usize,
    content: Range<usize>,
}

impl Found {
    fn start(&self) -> usize {
        self.ranges[0].start_byte
    }

    fn end(&self) -> usize {
        self.ranges[self.ranges.len() - 1].end_byte
    }
}

/// What `injections` matches in `tree`: the node that is text of another
/// language, the pattern that found it, and the node whose text names
/// the language. With `within`, only the matches with a part in one of
/// those ranges; the same match can then come more than once.
fn injected<'tree>(
    injections: &Injections,
    tree: &'tree Tree,
    rope: &Rope,
    within: Option<&[Range<usize>]>,
) -> Vec<(Node<'tree>, usize, Option<Node<'tree>>)> {
    let mut found = Vec::new();
    let mut cursor = QueryCursor::new();
    let all = std::slice::from_ref(&(0..usize::MAX));
    for range in within.unwrap_or(all) {
        cursor.set_byte_range(range.clone());
        let mut matches = cursor.matches(&injections.query, tree.root_node(), RopeProvider(rope));
        while let Some(m) = matches.next() {
            if injections.patterns[m.pattern_index].combined {
                continue;
            }
            let node = |index: u32| {
                (m.captures.iter())
                    .find(|capture| capture.index == index)
                    .map(|capture| capture.node)
            };
            if let Some(content) = node(injections.content) {
                let language = injections.language.and_then(node);
                found.push((content, m.pattern_index, language));
            }
        }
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

impl Layer {
    fn start(&self) -> usize {
        self.ranges.first().map_or(0, |range| range.start_byte)
    }

    fn end(&self) -> usize {
        self.ranges.last().map_or(0, |range| range.end_byte)
    }

    fn contains(&self, byte: usize) -> bool {
        (self.ranges.iter()).any(|range| (range.start_byte..range.end_byte).contains(&byte))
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
    /// The code of other languages in the text, in the order of where
    /// each starts.
    layers: Vec<Layer>,
    /// Parses the layers.
    layer_parser: Parser,
    /// The names of the captures of every grammar in use, one grammar
    /// after another: the buffer's own first.
    names: Vec<&'static str>,
    /// Where each grammar's names start in `names`.
    bases: Vec<(&'static Grammar, u32)>,
    /// Code of other languages is looked for.
    injecting: bool,
    /// Two matches of the injection query had the same text, so what
    /// the layers are is not a matter of each match by itself. After an
    /// edit, all of the tree is looked at again.
    whole: bool,
    /// There was more code than there can be layers: of the code after
    /// the last layer, nothing is known.
    cut: bool,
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
            layers: Vec::new(),
            layer_parser: Parser::new(),
            names: grammar.query.capture_names().to_vec(),
            bases: vec![(grammar, 0)],
            injecting: true,
            whole: false,
            cut: false,
        };
        syntax.find_layers(buf, Vec::new(), None);
        Some(syntax)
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

    /// The text of other languages that the injection query finds in the
    /// tree, in all of it or in `within`: what there is a grammar for,
    /// and is not too long.
    fn found(&self, rope: &Rope, within: Option<&[Range<usize>]>) -> Vec<Found> {
        let (Some(tree), Some(injections)) = (&self.tree, &self.grammar.injections) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (content, pattern, language) in injected(injections, tree, rope, within) {
            if content.byte_range().len() > MAX_LAYER_BYTES {
                continue;
            }
            let set = &injections.patterns[pattern];
            let lang = match (language, &set.language) {
                (Some(node), _) => short_text(rope, node.byte_range())
                    .as_deref()
                    .and_then(injected_lang),
                (None, Some(name)) => injected_lang(name),
                (None, None) => None,
            };
            let Some(lang) = lang else {
                continue;
            };
            let ranges = content_ranges(content, set.include_children);
            if !ranges.is_empty() {
                found.push(Found {
                    lang,
                    ranges,
                    pattern,
                    content: content.byte_range(),
                });
            }
        }
        found
    }

    /// Find the code of other languages in the tree as it is now, and
    /// have a layer for each. `old` is the layers before the edits that
    /// led to this tree, each with its tree and its ranges moved as the
    /// edits moved the text: code that was a layer keeps its tree if no
    /// edit came near it, and is parsed again from its tree if one did.
    ///
    /// `before` is the tree before those edits, with the edits made to
    /// it, and where the text or the tree changed. With it, the query
    /// runs only there: a match with no part in those places, in the old
    /// tree or the new, is as it was, and so is its layer.
    fn find_layers(
        &mut self,
        buf: &Buffer,
        old: Vec<Layer>,
        before: Option<(&Tree, &[Range<usize>])>,
    ) {
        self.layers.clear();
        if !self.injecting {
            return;
        }
        let Some(injections) = &self.grammar.injections else {
            return;
        };
        let rope = buf.rope();
        // In order, and no two with the same text: of two that two
        // patterns found for one text, the first found. True if there
        // were two such.
        let apart = |found: &mut Vec<Found>| {
            found.sort_by_key(|found| found.start());
            let (mut end, mut last, mut two) = (0, None, false);
            found.retain(|found| {
                let apart = found.start() >= end;
                if apart {
                    end = found.end();
                    last = Some((found.pattern, found.content.clone()));
                } else {
                    // The same match, found in two of the changed places.
                    two |= last != Some((found.pattern, found.content.clone()));
                }
                apart
            });
            two
        };
        let mut found = Vec::new();
        let mut all = true;
        if let Some((tree, changed)) = before.filter(|_| !self.whole) {
            found = self.found(rope, Some(changed));
            // Where the last layer starts, if it is kept.
            let mut last = None;
            // The matches there were in the changed places: their layers
            // are not kept, but found again if they are still there.
            let gone: Vec<(usize, Range<usize>)> = injected(injections, tree, rope, Some(changed))
                .into_iter()
                .map(|(content, pattern, _)| (pattern, content.byte_range()))
                .collect();
            for layer in &old {
                let gone = layer.touched
                    || (gone.iter()).any(|(pattern, content)| {
                        *pattern == layer.pattern && *content == layer.content
                    });
                last = (!gone).then(|| layer.start());
                if !gone {
                    found.push(Found {
                        lang: layer.lang,
                        ranges: layer.ranges.clone(),
                        pattern: layer.pattern,
                        content: layer.content.clone(),
                    });
                }
            }
            // Two with the same text: which of them has it is a matter
            // of all the matches.
            all = apart(&mut found);
            // The code after the last layer is not known, but for what
            // is in the changed places. If as many as there can be
            // layers come no later than the last layer, they are the
            // layers; if not, code that is not known can be one.
            if self.cut && !all {
                all = !last.is_some_and(|last| {
                    (found.get(MAX_LAYERS - 1)).is_some_and(|found| found.start() <= last)
                });
            }
        }
        if all {
            found = self.found(rope, None);
            self.whole = apart(&mut found);
            self.cut = false;
        }
        self.cut |= found.len() > MAX_LAYERS;
        found.truncate(MAX_LAYERS);

        let mut old = old.into_iter().peekable();
        for found in found {
            let Some(grammar) = grammar(found.lang.grammar) else {
                continue;
            };
            // The layer this code was: one of the same language, with
            // some of its text here.
            while old.next_if(|layer| layer.end() <= found.start()).is_some() {}
            let before = old.next_if(|layer| {
                layer.start() < found.end() && std::ptr::eq(layer.grammar, grammar)
            });
            let tree = match before {
                Some(layer) if !layer.touched && layer.ranges == found.ranges => Some(layer.tree),
                before => {
                    let parser = &mut self.layer_parser;
                    if parser.set_language(&grammar.language).is_err()
                        || parser.set_included_ranges(&found.ranges).is_err()
                    {
                        continue;
                    }
                    parse(parser, rope, before.as_ref().map(|layer| &layer.tree))
                }
            };
            let Some(tree) = tree else {
                continue;
            };
            let base = self.base_of(grammar);
            self.layers.push(Layer {
                grammar,
                lang: found.lang,
                tree,
                ranges: found.ranges,
                depth: 0,
                base,
                pattern: found.pattern,
                content: found.content,
                touched: false,
            });
        }
    }

    /// The language of the text at `byte`: that of the code it is in, if
    /// it is in code of another language than the buffer's.
    pub fn language_at(&self, byte: usize) -> &'static LangInfo {
        (self.layers.iter().rev())
            .filter(|layer| layer.contains(byte))
            .max_by_key(|layer| layer.depth)
            .map_or(self.lang, |layer| layer.lang)
    }

    /// Have the tree be of the text as it is now. Between two
    /// [`Syntax::update`]s the buffer may have been edited (a macro, a
    /// repeated change): what asks about the text then gets a fresh parse.
    fn ensure_current(&mut self, buf: &Buffer) {
        if self.version != buf.version() {
            self.tree = parse(&mut self.parser, buf.rope(), None);
            self.version = buf.version();
            self.reparsed = true;
            self.find_layers(buf, Vec::new(), None);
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
        if let Some(tree) = &mut self.tree {
            for edit in &edits {
                tree.edit(edit);
            }
        }
        for layer in &mut self.layers {
            for edit in &edits {
                // An edit after the layer's text changes nothing of it.
                if edit.start_byte > layer.content.end {
                    continue;
                }
                if edit.old_end_byte >= layer.content.start {
                    layer.touched = true;
                } else {
                    // One before it moves it.
                    let moved = |at: usize| at - edit.old_end_byte + edit.new_end_byte;
                    layer.content = moved(layer.content.start)..moved(layer.content.end);
                }
                layer.tree.edit(edit);
                layer.ranges = layer.tree.included_ranges();
            }
        }
        let before = self.tree.take();
        self.tree = parse(&mut self.parser, buf.rope(), before.as_ref());
        let changed = match (&before, &self.tree) {
            (Some(before), Some(tree)) => Some(changed(before, tree, &edits)),
            _ => None,
        };
        let old = std::mem::take(&mut self.layers);
        self.find_layers(buf, old, before.as_ref().zip(changed.as_deref()));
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
        let rope = buf.rope();
        let mut found: Vec<Found> = Vec::new();
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(range.clone());
        let within = |r: &Range<usize>| r.start < range.end && r.end > range.start && !r.is_empty();
        let query = &self.grammar.query;
        let mut matches = cursor.matches(query, tree.root_node(), RopeProvider(rope));
        while let Some(m) = matches.next() {
            for capture in m.captures {
                let r = capture.node.byte_range();
                if within(&r) {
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
        for layer in &self.layers {
            if layer.start() >= range.end || layer.end() <= range.start {
                continue;
            }
            let query = &layer.grammar.query;
            let mut matches = cursor.matches(query, layer.tree.root_node(), RopeProvider(rope));
            while let Some(m) = matches.next() {
                for capture in m.captures {
                    let node = capture.node.byte_range();
                    // A node that goes over text between two parts of
                    // the layer is the layer's only in those parts.
                    for part in &layer.ranges {
                        let r = node.start.max(part.start_byte)..node.end.min(part.end_byte);
                        if r.start < r.end && within(&r) {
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
        }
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

    /// The functions, types and the like the line `line` is in that start
    /// on a line before it: the first line of each and its last, the
    /// outermost first. Of those that start on the same line, the
    /// outermost. What sticky scroll shows at the top of the view.
    pub fn scopes(&self, buf: &Buffer, line: usize) -> Vec<(usize, usize)> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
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
        let mut node = tree.root_node().descendant_for_byte_range(at, at);
        let mut scopes = Vec::new();
        // Not the root: Python's is a `module`, a type's name in Ruby.
        while let Some(n) = node.filter(|n| n.parent().is_some()) {
            if is_scope(n) {
                let start = line_at(n.start_byte());
                // Its last byte: a body can take in the line break after
                // it, and a section the blank lines up to the next one.
                let end = line_at(n.end_byte().saturating_sub(1).max(n.start_byte()));
                if start < line && line <= end {
                    scopes.push((start, end));
                }
            }
            node = n.parent();
        }
        scopes.reverse();
        scopes.dedup_by_key(|&mut (start, _)| start);
        scopes
    }

    /// What can be folded: each node of the tree over more than one line,
    /// and comments on lines that follow each other, as one; as its first
    /// line and its last. Of those that start on the same line, the
    /// outermost. In the order they start.
    pub fn folds(&self, buf: &Buffer) -> Vec<(usize, usize)> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        // The tree can be a change behind the text for a paint.
        let len = buf.len_bytes();
        let line_at = |byte: usize| buf.line_of(buf.byte_to_char(byte.min(len)));
        let mut folds: Vec<(usize, usize)> = Vec::new();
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
            if many && node.is_named() && folds.last().is_none_or(|&(last, _)| last < start) {
                folds.push((start, end));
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
        // The outermost first of those that start on a line.
        folds.sort_unstable_by_key(|&(start, end)| (start, std::cmp::Reverse(end)));
        folds.dedup_by_key(|&mut (start, _)| start);
        folds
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

impl Syntax {
    /// The smallest node of `kind` around the byte `at`. For an argument
    /// that is the one the byte is in, or else the nearest in its list.
    fn node_at(&self, at: usize, kind: Kind) -> Option<Node<'_>> {
        let root = self.tree.as_ref()?.root_node();
        let mut node = root.descendant_for_byte_range(at, at)?;
        loop {
            let found = match kind {
                Kind::Function => is_function(node),
                Kind::Type => is_type(node),
                Kind::Comment => is_comment(node),
                Kind::Argument => node.is_named() && node.parent().is_some_and(is_argument_list),
            };
            if found {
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

    /// Where every node of `kind` starts, in bytes.
    fn starts(&self, kind: Kind) -> Vec<usize> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let mut starts = Vec::new();
        let mut cursor = tree.walk();
        loop {
            let node = cursor.node();
            let found = match kind {
                Kind::Function => is_function(node),
                Kind::Type => is_type(node),
                Kind::Comment => is_comment(node),
                Kind::Argument => node.is_named() && node.parent().is_some_and(is_argument_list),
            };
            if found {
                starts.push(node.start_byte());
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return starts;
                }
            }
        }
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
        let root = self.tree.as_ref()?.root_node();
        let mut node = root.named_descendant_for_byte_range(range.start, range.end)?;
        // The node that is exactly what is selected adds nothing.
        while node.byte_range() == range
            || node.start_byte() > range.start
            || node.end_byte() < range.end
        {
            node = node.parent()?;
        }
        let found = node.byte_range();
        Some((buf.byte_to_char(found.start), buf.byte_to_char(found.end)))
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
            assert_eq!(syntax.layers.len(), 1, "{info}");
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
            assert!(syntax.layers.is_empty(), "{info}");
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
        let langs: Vec<&str> = syntax.layers.iter().map(|layer| layer.lang.name).collect();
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

    /// All that a `Syntax` says of a text: its tree, its layers and their
    /// trees, and its captures by name.
    fn described(syntax: &Syntax, buf: &Buffer) -> Vec<String> {
        let mut lines = vec![syntax.tree.as_ref().unwrap().root_node().to_sexp()];
        for layer in &syntax.layers {
            let ranges: Vec<_> = layer
                .ranges
                .iter()
                .map(|r| (r.start_byte, r.end_byte))
                .collect();
            let root = layer.tree.root_node();
            lines.push(format!(
                "{} {ranges:?} {:?} {}",
                layer.lang.name,
                root.byte_range(),
                root.to_sexp()
            ));
        }
        for capture in syntax.captures(buf, 0..buf.len_bytes()) {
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
        assert_eq!(syntax.layers.len(), 3);
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "```\n\n```rust\npub fn", "pub fn");
        assert_eq!(syntax.layers.len(), 2);
        assert_as_new(&syntax, &buf);

        // A block gone, and all the text.
        let block = "```python\ndef f(): pass\n```\n";
        change(&mut buf, &mut syntax, block, "");
        assert_eq!(syntax.layers.len(), 1);
        assert_as_new(&syntax, &buf);
        let all = buf.text();
        change(&mut buf, &mut syntax, &all, "");
        assert!(syntax.layers.is_empty());
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "", text);
        assert_eq!(syntax.layers.len(), 2);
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
        assert_eq!(syntax.layers.len(), 2);
        assert!(syntax.whole);
        let first = syntax.layers[0].lang.name;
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
        assert!(syntax.whole);
        assert_eq!(syntax.layers[0].lang.name, first);
        // With the first break gone the text is no longer YAML.
        change(&mut buf, &mut syntax, "***\n\n<div>", "<div>");
        assert!(!syntax.whole);
        assert_eq!(syntax.layers[0].lang.name, "html");
        assert_as_new(&syntax, &buf);
        change(&mut buf, &mut syntax, "<div>", "***\n\n<div>");
        assert!(syntax.whole);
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
        text += "<script>\nconst a = 1;\n</script>\n\n> ```rust\n> let q = 2;\n> ```\n";
        for file in ["a.md", "a.html"] {
            let lang = lang_for_path(Path::new(file)).unwrap();
            let mut buf = Buffer::new(&text);
            let mut syntax = Syntax::new(lang, &buf).unwrap();
            let mut seed: u64 = 12345;
            let mut next = |below: usize| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (seed >> 33) as usize % below.max(1)
            };
            const PIECES: &[&str] = &["x", " ", "\n", "`", "```", "\"", "{", "}", "> ", "字", "<"];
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
                assert_eq!(
                    described(&syntax, &buf),
                    described(&new, &buf),
                    "{file}, step {step}: {:?}",
                    buf.text()
                );
            }
        }
    }

    #[test]
    fn layers_have_their_limits() {
        // More blocks than there can be layers: the first ones have them.
        let text = "```rust\nfn a() {}\n```\n\n".repeat(MAX_LAYERS + 1);
        let (buf, mut syntax) = syntax_of("a.md", &text);
        assert_eq!(syntax.layers.len(), MAX_LAYERS);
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
        assert_eq!(syntax.layers.len(), MAX_LAYERS);
        assert_eq!(
            syntax.language_at(block * (MAX_LAYERS - 1) + 10).name,
            "rust"
        );
        assert!(!syntax.cut);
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
            assert_eq!(syntax.layers.len(), MAX_LAYERS, "{new}");
            assert!(syntax.cut, "{new}");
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
        assert!(!syntax.cut);

        // Code that is too long has no layer; the code after it has.
        let line = "let a = 1;\n";
        let long = line.repeat(MAX_LAYER_BYTES / line.len() + 1);
        let text = format!("```rust\n{long}```\n\n```rust\nfn b() {{}}\n```\n");
        let (buf, syntax) = syntax_of("a.md", &text);
        assert_eq!(syntax.layers.len(), 1);
        assert_eq!(syntax.language_at(20).name, "markdown");
        assert_eq!(painted(&syntax, &buf, "fn"), "keyword");
        // As long as code can be.
        let long = line.repeat(MAX_LAYER_BYTES / line.len());
        let text = format!("```rust\n{long}```\n");
        let (_, syntax) = syntax_of("a.md", &text);
        assert_eq!(syntax.layers.len(), 1);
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
        let texts = [
            ("README.md", read("README.md")),
            ("CHANGELOG.md", read("CHANGELOG.md")),
            ("docs/lisp.md", read("docs/lisp.md")),
            ("500 blocks", made),
            ("600 blocks", more),
        ];
        let lang = lang_for_path(Path::new("a.md")).unwrap();
        for (name, text) in &texts {
            // In the middle of the text, and in the second word of the code
            // of the first block that has a language and comes after the
            // middle: a name there, and a longer name after each key.
            let middle = text.chars().count() / 2;
            let mut places = vec![("text", middle)];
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
                    syntax.layers.clear();
                    syntax.find_layers(&buf, Vec::new(), None);
                    layers = layers.max(syntax.layers.len());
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
    fn a_language_with_no_injections_has_no_layers() {
        let (buf, syntax) = syntax_of("a.rs", "fn main() {\n    println!(\"{}\", 1);\n}\n");
        assert!(syntax.layers.is_empty());
        assert_eq!(syntax.capture_names(), syntax.grammar.query.capture_names());
        assert_eq!(names_at(&syntax, &buf, "fn"), ["keyword"]);
        // Only the grammars named use their injection queries.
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
        }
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
}
