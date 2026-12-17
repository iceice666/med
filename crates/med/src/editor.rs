//! The editor view: one buffer, its vim state, and everything needed to
//! draw it and feed it input.

use crate::commands::{Args, Commands, Handler};
use crate::lsp::{
    LspEvent, LspStore, Place, SemanticAnswer, SemanticTokens, ServerName, uri_to_path,
};
use crate::syntax::{LangInfo, Syntax};
use crate::theme::MedColor;
use crate::{Settings, VimGlobal};
use anyhow::Context as _;
use gpui::component::ActiveTheme as _;
use gpui::component::text::{RangeHighlight, TextView, TextViewState, TextViewStyle};
use gpui::prelude::*;
use gpui::*;
use lsp_types as lsp;
use med_core::{Bias, Buffer};
use med_git::{Hunk, HunkKind};
pub(crate) use med_vim::wrap_breaks;
use med_vim::{
    Clipboard, Ctx, Effect, FlashMatch, Hidden, Key, Mode, PendingKeys, Scroll, Viewport, Vim,
    cell_width,
};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const COMPLETION_ROWS: usize = 10;

/// Lines above and below the view looked through for a blank line's
/// indent, and for the block the cursor is in.
const GUIDE_REACH: usize = 100;

/// The most first lines of scopes sticky scroll stands at the top.
const STICKY_MAX: usize = 5;

/// How long writing a file waits for the language server to format it.
const FORMAT_TIMEOUT: Duration = Duration::from_millis(800);

/// How much is left of the color of text a diagnostic says is of no use.
const UNNECESSARY_OPACITY: f32 = 0.55;

/// Whether a code action may have more to it than it came with: it has
/// no edit, and either nothing else to do or what its server knows it by
/// when asked for the rest. One that is a command alone is all there.
fn held_back(action: &lsp::CodeAction) -> bool {
    action.edit.is_none() && (action.command.is_none() || action.data.is_some())
}

/// Whether a server put `tag` on a diagnostic.
fn tagged(diagnostic: &lsp::Diagnostic, tag: lsp::DiagnosticTag) -> bool {
    diagnostic
        .tags
        .as_ref()
        .is_some_and(|tags| tags.contains(&tag))
}

/// Another place a diagnostic is about, and what it says of it.
#[derive(Clone, Debug)]
pub struct Related {
    pub location: lsp::Location,
    pub message: String,
}

/// A diagnostic in buffer coordinates (char offsets).
#[derive(Clone, Debug)]
pub struct Diag {
    pub start: usize,
    pub end: usize,
    /// 1 = error … 4 = hint, as in LSP.
    pub severity: u8,
    pub message: String,
    /// What it is from, as `rustc`.
    pub source: Option<String>,
    /// What it is called there, as `E0308`.
    pub code: Option<String>,
    /// Where its code is told of at length.
    pub href: Option<String>,
    /// Its text is of no use, as a name never read: drawn dimmed.
    pub unnecessary: bool,
    /// Its text names what is not to be used any more: drawn struck out.
    pub deprecated: bool,
    /// The other places it is about.
    pub related: Vec<Related>,
}

impl Diag {
    /// Where it is from: `rustc(E0308)`, or the one of the two it has.
    pub fn origin(&self) -> Option<String> {
        match (&self.source, &self.code) {
            (Some(source), Some(code)) => Some(format!("{source}({code})")),
            (Some(one), None) | (None, Some(one)) => Some(one.clone()),
            (None, None) => None,
        }
    }

    /// Its first line, and where it is from.
    pub fn headline(&self) -> String {
        let first = self.message.lines().next().unwrap_or_default();
        match self.origin() {
            Some(origin) => format!("{first}  {origin}"),
            None => first.to_string(),
        }
    }

    /// Whether how its text is drawn says all of it: a hint that the text
    /// is of no use, or not to be used. It is not underlined then, as the
    /// whole of a block that is not compiled would be.
    fn quiet(&self) -> bool {
        self.severity == 4 && (self.unnecessary || self.deprecated)
    }

    /// All it says, as Markdown: its message, where it is from, where to
    /// read of it, and the other places it is about, each with its path
    /// from `root`.
    fn detail(&self, root: Option<&Path>) -> String {
        let mut text = self.message.clone();
        let origin = match (self.origin(), &self.href) {
            (Some(origin), Some(href)) => Some(format!("[{origin}]({href})")),
            (Some(origin), None) => Some(origin),
            (None, Some(href)) => Some(format!("<{href}>")),
            (None, None) => None,
        };
        if let Some(origin) = origin {
            text.push_str(&format!("\n\n{origin}"));
        }
        if !self.related.is_empty() {
            text.push('\n');
        }
        for related in &self.related {
            let path = uri_to_path(&related.location.uri);
            let file = path.as_deref().map(|path| {
                let under = root.and_then(|root| path.strip_prefix(root).ok());
                under.unwrap_or(path).display().to_string()
            });
            let start = related.location.range.start;
            let said = related.message.lines().next().unwrap_or_default();
            text.push_str(&format!(
                "\n- `{}:{}:{}` {said}",
                file.unwrap_or_default(),
                start.line + 1,
                start.character + 1,
            ));
        }
        text
    }
}

/// What is drawn of a diagnostic after the end of its line: the first
/// line of its message.
fn inline_message(d: &Diag) -> String {
    d.message
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(160)
        .collect()
}

/// What is drawn of the words a program put after the end of a line.
fn decoration_words(words: &str) -> String {
    words
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect()
}

/// What is drawn after the first line of a closed fold of `lines` lines.
fn fold_words(lines: usize) -> String {
    match lines {
        1 => "⋯ 1 line".to_string(),
        n => format!("⋯ {n} lines"),
    }
}

/// How many cells `text` takes on one row.
fn text_cells(text: &str) -> usize {
    text.chars().map(|c| cell_width(c, 0, 1)).sum()
}

/// A mark a program put on the text: see `buffer_api.rs`.
#[derive(Clone)]
pub(crate) struct Decoration {
    /// Char offsets. For a line's decoration both are where it starts.
    pub start: usize,
    pub end: usize,
    pub whole_line: bool,
    /// A character beside the line's number.
    pub sign: Option<SharedString>,
    /// Words after the end of the line.
    pub text: Option<SharedString>,
    pub bg: Option<crate::panel::Color>,
    pub color: Option<crate::panel::Color>,
}

/// Keep `start..end` on its text through an edit.
/// What a language server says inline of the text, before the char at
/// `offset`: a type, a parameter's name.
#[derive(Clone, Debug)]
pub struct InlayHint {
    pub offset: usize,
    pub text: String,
    /// As its server gave it, for what else it has to it.
    said: Option<Box<lsp::InlayHint>>,
}

/// Hints are the same that show the same at the same place.
impl PartialEq for InlayHint {
    fn eq(&self, other: &Self) -> bool {
        (self.offset, &self.text) == (other.offset, &other.text)
    }
}

/// How long the text is still before the servers are asked for lenses.
const LENS_DELAY: Duration = Duration::from_millis(400);

/// What stands between a line and its lenses, and how much of them is
/// shown at most.
/// How long the text is still before the server is asked for its colors,
/// or for what can be folded of it.
const COLORS_DELAY: Duration = Duration::from_millis(300);

/// Said when a question for rust-analyzer alone has none to go to.
const NO_RUST_ANALYZER: &str = "No rust-analyzer serves this file";

/// The tab `editor.expand_macro` shows what a macro comes to in.
pub const MACRO_EXPANSION: &str = "macro expansion";
/// A file of more lines than this is asked for the tokens of the lines
/// on screen and a screen on each side, by a server that can tell those
/// of a part: all of them would be long in coming.
const TOKENS_PART_LINES: usize = 5000;
const LENS_GAP: &str = "    ";
const LENS_CHARS: usize = 120;

/// What to do with the hint at the cursor.
#[derive(Clone, Copy)]
enum HintUse {
    /// Write into the text what it shows.
    Insert,
    /// Go to what it names.
    Goto,
}

impl HintUse {
    /// Whether `hint` has what this needs of it.
    fn has(self, hint: &lsp::InlayHint) -> bool {
        match (self, &hint.label) {
            (Self::Insert, _) => hint.text_edits.is_some(),
            (Self::Goto, lsp::InlayHintLabel::LabelParts(parts)) => {
                parts.iter().any(|part| part.location.is_some())
            }
            (Self::Goto, lsp::InlayHintLabel::String(_)) => false,
        }
    }
}

/// A hint's label as it is shown: its parts, with the blanks it asks for
/// either side, on one line and not too long.
fn hint_text(hint: &lsp::InlayHint) -> String {
    let label = match &hint.label {
        lsp::InlayHintLabel::String(text) => text.clone(),
        lsp::InlayHintLabel::LabelParts(parts) => parts.iter().map(|p| p.value.as_str()).collect(),
    };
    let mut text: String = label.chars().filter(|c| !c.is_control()).take(80).collect();
    if hint.padding_left == Some(true) {
        text.insert(0, ' ');
    }
    if hint.padding_right == Some(true) {
        text.push(' ');
    }
    text
}

/// A range through an edit: after what the edit took out, moved by it.
/// Unlike [`med_core::Edit::map`], an end inside what the edit took out
/// stays at the offset it had.
fn shift_range(start: &mut usize, end: &mut usize, edit: &med_core::Edit) {
    let delta = edit.delta();
    let shift = |offset: usize| (offset as isize + delta).max(0) as usize;
    if *start >= edit.old_end_char {
        *start = shift(*start);
        *end = shift(*end);
    } else if *end >= edit.old_end_char {
        *end = shift(*end).max(*start);
    }
}

/// A place of one of the window's lists (`locations.next`) in a text,
/// as the offset of a char: the place `item` of the list `list`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceAnchor {
    pub list: u64,
    pub item: usize,
    pub offset: usize,
}

pub enum EditorEvent {
    /// An ex command for the workspace (`w`, `q`, `e foo`…): the line
    /// without its range, and the lines the range names, from 0.
    Ex {
        range: Option<(usize, usize)>,
        line: String,
    },
    /// A key bound to an operator of a program's got its target: the
    /// text from `start` up to `end`, each a line and a column from 0;
    /// with `linewise`, whole lines.
    Operate {
        name: String,
        start: (usize, usize),
        end: (usize, usize),
        linewise: bool,
    },
    /// A key bound to a command that is not the editor's to run.
    Command {
        name: String,
        args: Args,
    },
    /// A key is about to be handled: what the status bar says about the
    /// last one is stale.
    KeyPress,
    /// What the keys typed so far wait for is no longer what it was:
    /// `None` when no command is half typed any more.
    Pending(Option<PendingKeys>),
    /// Title, dirty state, cursor or mode changed.
    Changed,
    OpenLocation {
        path: PathBuf,
        position: lsp::Position,
    },
    /// Places to choose among: the references to a name, its
    /// implementations, the symbols of the file. `what` they are, in the
    /// plural, for a message. `keep` them as a list to go through one by
    /// one, which the symbols of a file are not: of those one is chosen,
    /// and that is all.
    Locations {
        what: &'static str,
        keep: bool,
        places: Vec<Place>,
    },
    /// Edits a language server asked for, in this file or in others.
    WorkspaceEdit(lsp::WorkspaceEdit),
    /// A program for a terminal to run, as a language server's command
    /// comes to: from `cwd`, or the project's root.
    Run {
        command: String,
        cwd: Option<PathBuf>,
    },
    /// The cursor is about to jump away from this offset.
    PushJump(usize),
    /// A file to go to, where the cursor last was in it.
    OpenFile(PathBuf),
    /// A page of the web, or an address to write to, for the program
    /// the system opens such with.
    OpenUrl(String),
    /// Text to show in a tab of its own called `name`, as code of
    /// `language`: what a macro comes to.
    Show {
        name: &'static str,
        text: String,
        language: Option<&'static str>,
    },
    Message(String),
    /// The mark of git beside a line was clicked: the line, from 0.
    GitMarkClicked(usize),
}

/// Cells kept in sight beside the cursor, and after the widest line, when
/// the view is scrolled to the side.
const SIDE_MARGIN: usize = 4;

/// Geometry of the last paint, for hit-testing and popup placement.
#[derive(Clone)]
struct Metrics {
    text_origin: Point<Pixels>,
    text_width: Pixels,
    line_height: Pixels,
    char_width: Pixels,
    font_size: Pixels,
    font: Font,
}

/// A scope's first line standing at the top of the view.
struct StickyHeader {
    line: usize,
    /// The row of the view it stands for.
    row: usize,
    /// Where it was drawn, in window coordinates.
    bounds: Bounds<Pixels>,
}

/// A selection grown part by part through what a server said is around
/// a place.
struct Grown {
    /// The version of the text it said it of.
    version: u64,
    /// The parts, the smallest first, each in the next.
    around: Vec<Range<usize>>,
    /// What was selected before each part taken, and where the cursor
    /// was, the last first to go back to.
    from: Vec<(Option<(usize, usize)>, usize)>,
    /// What is selected now, if it was selected here.
    now: Option<(usize, usize)>,
}

/// Parts of the text that are to hold the same text, as a server said:
/// the two tags of an element. While one is typed in, the others follow.
struct Linked {
    /// The parts, the one typed in first.
    ranges: Vec<Range<usize>>,
    /// What all of their text is to be like, when the server says: once
    /// it is not, they follow no more.
    pattern: Option<regex::Regex>,
}

struct CompletionMenu {
    items: Vec<lsp::CompletionItem>,
    /// The servers asked, the one asked first first.
    servers: Vec<ServerName>,
    /// For each item, the place of the server it came from among those
    /// asked: what is asked of the first comes first among equals.
    ranks: Vec<usize>,
    /// Indices into `items` that match what has been typed, best first.
    filtered: Vec<usize>,
    selected: usize,
    /// Start of the word being completed.
    start: usize,
    /// What the servers said at length of the items they were asked
    /// about, by the item: `None` for nothing.
    docs: HashMap<usize, Option<String>>,
    /// The item whose server is being asked.
    doc_asked: Option<usize>,
}

/// How long an item is the one chosen in the list before its server is
/// asked what it says of it at length.
const COMPLETION_DOC_DELAY: Duration = Duration::from_millis(120);

/// What a completion says of itself at length, as Markdown: what it is,
/// in full, and its documentation.
fn completion_doc(item: &lsp::CompletionItem) -> Option<String> {
    let said = match &item.documentation {
        Some(lsp::Documentation::String(text)) => text.trim(),
        Some(lsp::Documentation::MarkupContent(content)) => content.value.trim(),
        None => "",
    };
    let detail = item.detail.as_deref().unwrap_or_default().trim();
    let mut parts = Vec::new();
    if !detail.is_empty() {
        parts.push(format!("```\n{detail}\n```"));
    }
    if !said.is_empty() {
        parts.push(said.to_string());
    }
    (!said.is_empty() || detail.contains('\n')).then(|| parts.join("\n\n"))
}

/// Whether a completion is of something no longer to be used.
#[allow(deprecated)]
fn completion_deprecated(item: &lsp::CompletionItem) -> bool {
    let tagged =
        |tags: &Vec<lsp::CompletionItemTag>| tags.contains(&lsp::CompletionItemTag::DEPRECATED);
    item.deprecated == Some(true) || item.tags.as_ref().is_some_and(tagged)
}

/// The completion last put in, while its server may still say what else
/// goes with it.
struct Completed {
    /// Where it went in. Nothing before it has changed since.
    start: usize,
    /// What went in there, as far as its first place to fill in.
    text: String,
}

/// A snippet put in, while its places are being filled in.
struct SnippetSession {
    /// Its places, in the order `Tab` goes through them, each with every
    /// range that has its text, the one typed in first; the last is where
    /// the cursor ends up.
    stops: Vec<Vec<Range<usize>>>,
    current: usize,
    /// The placeholder of the place the cursor is at is as the snippet
    /// put it: what is typed there first takes its place.
    fresh: bool,
}

impl SnippetSession {
    /// From the start of the first place to the end of the last.
    fn contains(&self, offset: usize) -> bool {
        let ranges = self.stops.iter().flatten();
        let start = ranges.clone().map(|r| r.start).min();
        let end = ranges.map(|r| r.end).max();
        matches!((start, end), (Some(start), Some(end)) if start <= offset && offset <= end)
    }
}

/// Keep a place of a snippet on its text through an edit. One of the place
/// being filled in (`active`) takes in what is typed at either end of it;
/// another moves on from what is typed at its start.
fn shift_place(range: &mut Range<usize>, edit: &med_core::Edit, active: bool) {
    let inside = edit.start_char >= range.start && edit.old_end_char <= range.end;
    // What is typed at the start of another goes before it.
    let start = match active && inside {
        true => Bias::Before,
        false => Bias::After,
    };
    *range = edit.map_range(range.clone(), start, Bias::After);
}

impl Offer {
    fn of((server, action): (Option<ServerName>, lsp::CodeActionOrCommand)) -> Self {
        Self::Action(server, Box::new(action))
    }
}

/// What is on offer, to choose one from: code actions, or the answers to
/// what a server asked.
struct ActionMenu {
    /// What a server asked, over its answers.
    heading: Option<String>,
    actions: Vec<Offer>,
    selected: usize,
}

/// One of the things to choose from in an [`ActionMenu`].
enum Offer {
    /// A code action, with the server that offered it, which is to run
    /// its command.
    Action(Option<ServerName>, Box<lsp::CodeActionOrCommand>),
    /// An answer to one of the questions the servers of `store` asked:
    /// one that its server offered, or with `None` none of them.
    Answer {
        store: Entity<LspStore>,
        question: u64,
        answer: Option<usize>,
        title: String,
    },
}

/// What the answer that is none of those a server offered is called.
const NO_ANSWER: &str = "None of these";

/// A title as one row of the [`ActionMenu`] shows it: on one line, with
/// each run of whitespace, line breaks too, made one space. A title may
/// have line breaks in it, as rust-analyzer's do for what rustc says to
/// put in, which ends in one.
fn one_line(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The signature of what is being called, with the argument the cursor
/// is at.
/// Why the signature of what is called is asked for.
#[derive(Clone, Copy)]
enum SignatureFor {
    /// By the command.
    Asked,
    /// A character the server named was typed.
    Typed(char),
    /// The text or the cursor changed while it was shown.
    Changed,
}

struct Signature {
    label: String,
    /// The bytes of `label` that are that argument's parameter.
    active: Option<Range<usize>>,
}

/// Replace what `edits` say in `buf`, as one step to undo, and say how
/// many changed anything and where a cursor at `cursor` ends up.
/// Where in a file a link to it leads, from what comes after the `#` of
/// its address: a line and maybe a column, both from 1, as `L12`, `12,5`
/// or `L12C5`. The top of the file with none.
fn link_position(fragment: Option<&str>) -> lsp::Position {
    let fragment = fragment.unwrap_or_default();
    let mut numbers = fragment
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u32>().ok());
    let line = numbers.next().unwrap_or(1);
    let column = numbers.next().unwrap_or(1);
    lsp::Position::new(line.saturating_sub(1), column.saturating_sub(1))
}

pub(crate) fn apply_edits(
    buf: &mut Buffer,
    edits: &[lsp::TextEdit],
    cursor: usize,
) -> (usize, usize) {
    let offset = |position: lsp::Position| {
        buf.utf16_to_offset(med_core::Point::new(
            position.line as usize,
            position.character as usize,
        ))
    };
    let mut resolved: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|edit| {
            let (start, end) = (offset(edit.range.start), offset(edit.range.end));
            (start, end.max(start), edit.new_text.as_str())
        })
        .collect();
    // From the end, so that no edit moves one still to be made.
    resolved.sort_by_key(|edit| std::cmp::Reverse((edit.0, edit.1)));
    // The same text put for the same text twice is put once: rust-analyzer
    // says a place twice when a macro uses what is there twice. Text put
    // in twice at one place, for none, may be meant twice.
    resolved.dedup_by(|a, b| a == b && a.0 != a.1);

    let point = buf.offset_to_point(cursor);
    let (mut applied, mut shifted, mut inside) = (0, cursor as isize, false);
    buf.begin(cursor);
    for (start, end, text) in resolved {
        // A formatter may send the whole file back: only the part that
        // differs is an edit.
        let old: Vec<char> = buf.slice(start..end).chars().collect();
        let new: Vec<char> = text.chars().collect();
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let (start, end) = (start + prefix, end - suffix);
        let text: String = new[prefix..new.len() - suffix].iter().collect();
        if start == end && text.is_empty() {
            continue;
        }
        if end <= cursor {
            shifted += text.chars().count() as isize - (end - start) as isize;
        } else if start < cursor {
            inside = true;
        }
        buf.edit(start..end, &text);
        applied += 1;
    }
    buf.end();
    let cursor = if inside {
        // Its text was rewritten: the same line and column is the best guess.
        let row = point.row.min(buf.last_line());
        buf.line_start(row) + point.col.min(buf.line_len(row))
    } else {
        shifted.max(0) as usize
    };
    (applied, cursor.min(buf.max_offset()))
}

/// What a row of the completion menu says besides the label of `item`:
/// what its server adds to the label, to go right after it, and what the
/// item is, to the side, as the server puts it for the menu or else as
/// the item says itself.
pub(crate) fn completion_notes(item: &lsp::CompletionItem) -> (&str, &str) {
    let details = item.label_details.as_ref();
    let after = details.and_then(|d| d.detail.as_deref());
    let aside = details
        .and_then(|d| d.description.as_deref())
        .or(item.detail.as_deref());
    (after.unwrap_or_default(), aside.unwrap_or_default())
}

/// What to show of a server's answer about the call the cursor is in.
fn signature_of(help: lsp::SignatureHelp) -> Option<Signature> {
    let index = help.active_signature.unwrap_or(0) as usize;
    let signature = help.signatures.into_iter().nth(index)?;
    let parameter = signature.active_parameter.or(help.active_parameter);
    let parameter = parameter.and_then(|index| signature.parameters.as_ref()?.get(index as usize));
    let label = signature.label;
    let active = parameter.and_then(|parameter| match &parameter.label {
        lsp::ParameterLabel::Simple(text) => {
            let start = label.find(text.as_str())?;
            Some(start..start + text.len())
        }
        // Counted in UTF-16 units of the label.
        lsp::ParameterLabel::LabelOffsets([start, end]) => {
            let byte = |units: u32| {
                let mut seen = 0;
                for (byte, c) in label.char_indices() {
                    if seen >= units as usize {
                        return byte;
                    }
                    seen += c.len_utf16();
                }
                label.len()
            };
            Some(byte(*start)..byte(*end))
        }
    });
    Some(Signature { label, active })
}

pub struct Editor {
    focus_handle: FocusHandle,
    pub buf: Buffer,
    pub vim: Vim,
    pub path: Option<PathBuf>,
    pub lang: Option<&'static LangInfo>,
    vim_lang: med_vim::Lang,
    /// The tab width the file's language and indentation give; the
    /// `tab-width` option, the tab's own or every tab's, where set, is the
    /// one `vim_lang` has.
    file_tab_width: usize,
    /// This tab's own values of the options that can have one, over the
    /// ones `set-option` gives every tab.
    pub options: BufferOptions,
    syntax: Option<Syntax>,
    lsp: Option<Entity<LspStore>>,
    lsp_version: i32,
    /// First visible line; fractional while wheel-scrolling.
    scroll_top: f32,
    /// Wrapped, the row of that line the view starts at, and the wheel's
    /// scrolling not yet come to a whole row.
    top_row: usize,
    wheel_rows: f32,
    /// Cells to a row as the view was last laid out, where lines wrap.
    wrap_cells: Option<usize>,
    scroll_left: Pixels,
    visible_lines: usize,
    metrics: Option<Metrics>,
    /// The first lines of scopes standing at the top of the view, as it
    /// was last laid out, the outermost first: a click on one goes to it.
    sticky: Vec<StickyHeader>,
    /// The closed folds, each from the start of its first line to the end
    /// of its last, as char offsets that follow the text as it is edited;
    /// and the lines they hide.
    folds: Vec<Range<usize>>,
    hidden: Hidden,
    /// IME composition in progress, as a char range of the buffer.
    marked: Option<Range<usize>>,
    /// IME composition on the `:` line, not yet given to it: it goes in at
    /// the line's cursor.
    pub(crate) cmdline_preedit: Option<String>,
    /// Where the status bar last drew the `:` line's cursor, in window
    /// coordinates: where the input method puts its window.
    pub(crate) cmdline_caret: Option<Bounds<Pixels>>,
    diagnostics: Vec<Diag>,
    /// What the language server says inline of the text, in order; the
    /// version of the text they were last asked for, and the asking.
    inlay_hints: Vec<InlayHint>,
    /// What the language server has to run or to list at each line that
    /// has any, its code lenses: the start of the line, and their titles
    /// as they are shown after it. In order.
    lenses: Vec<(usize, String)>,
    /// What a server said is around a place, while it is being selected
    /// part by part: see [`Editor::select_larger`].
    grown: Option<Grown>,
    /// The colors written in the text, as a server found them, each with
    /// where it is written; the version of the text they were last asked
    /// for, and the asking.
    doc_colors: Vec<(Range<usize>, lsp::Color)>,
    colors_asked: Option<u64>,
    colors_task: Option<Task<()>>,
    /// What a server said can be folded, as first and last lines, and
    /// the version of the text it said it of: for a file with no syntax
    /// tree to tell.
    server_folds: Option<(u64, Vec<(usize, usize)>)>,
    folds_asked: Option<u64>,
    folds_task: Option<Task<()>>,
    /// The parts of the text that follow the one being typed in, as a
    /// server said; the text's version and the cursor they were last
    /// asked for, and the asking.
    linked: Option<Linked>,
    linked_asked: Option<(u64, usize)>,
    linked_task: Option<Task<()>>,
    /// A server setting right what was just typed.
    typed_task: Option<Task<()>>,
    lenses_asked: Option<u64>,
    lenses_task: Option<Task<()>>,
    /// Whether they are drawn, as the view was last laid out.
    show_lenses: bool,
    hints_asked: Option<u64>,
    /// The version of the text the hints kept are of.
    hints_of: Option<u64>,
    hints_task: Option<Task<()>>,
    /// Whether they are drawn, as the view was last laid out.
    show_hints: bool,
    /// The places of the name under the cursor, as the language server
    /// sees them, each with whether it is written there; the text's
    /// version and the cursor they were last asked for, and the asking.
    doc_highlights: Vec<(Range<usize>, bool)>,
    highlights_asked: Option<(u64, usize)>,
    highlights_task: Option<Task<()>>,
    /// The tokens the language server tells apart, each a char range and
    /// the highlight it is drawn as, in order; the numbers they were read
    /// from, as the server last sent them, and which of its answers that
    /// was; the version of the text they were last asked for, and the
    /// asking.
    semantic_spans: Vec<(Range<usize>, &'static str)>,
    semantic_data: Vec<u32>,
    semantic_result: Option<(ServerName, String)>,
    tokens_asked: Option<u64>,
    /// When the tokens kept are those of a part of the file only: the
    /// version of the text they are of, and its first and last line.
    tokens_part: Option<(u64, usize, usize)>,
    tokens_task: Option<Task<()>>,
    /// What programs marked on the text, by the group they gave.
    decorations: Vec<(SharedString, Vec<Decoration>)>,
    /// The places of the window's lists that are in this text
    /// (`locations.next`), which go where their text goes.
    place_anchors: Vec<PlaceAnchor>,
    /// A program's layout, when the text is one (`render-view`).
    pub(crate) view: Option<crate::text_view::TextView>,
    /// The columns and lines the text has room for, once drawn, or as
    /// guessed before that.
    pub(crate) view_cells: Option<(u16, u16)>,
    /// Whether the text has been drawn, and `view_cells` is what it is.
    pub(crate) view_drawn: bool,
    /// Laying the view out again for another width, once it settles.
    pub(crate) view_task: Option<Task<()>>,
    completion: Option<CompletionMenu>,
    completion_task: Option<Task<()>>,
    /// The completion last put in, and the asking of its server for what
    /// else goes with it.
    completed: Option<Completed>,
    resolve_task: Option<Task<()>>,
    /// Waits for what the item chosen in the completion menu says of
    /// itself at length.
    doc_task: Option<Task<()>>,
    /// The snippet whose places are being filled in.
    snippet: Option<SnippetSession>,
    /// `Tab` going through what the `:` line could be.
    cmdline_completion: Option<crate::cmdline::Completion>,
    /// The `:` line before its cursor as last drawn, where on the window
    /// that text starts, and the text shaped: for lining things up with a
    /// word on it.
    cmdline_drawn: Option<(String, Pixels, ShapedLine)>,
    /// The project's root, which a file named on the command line is
    /// relative to; set by the workspace.
    pub(crate) root: Option<PathBuf>,
    key_timeout: Option<Task<()>>,
    /// What the keys typed so far waited for when that was last told.
    pending_keys: Option<PendingKeys>,
    hover: Option<SharedString>,
    request_task: Option<Task<()>>,
    menu: Option<ActionMenu>,
    signature: Option<Signature>,
    signature_task: Option<Task<()>>,
    /// What the server answered for the signature shown, to tell it when
    /// it is asked again.
    signature_said: Option<lsp::SignatureHelp>,
    drag_anchor: Option<usize>,
    /// When the file on disk was last changed, as of when it was read or
    /// written: `:w` writes over no change made since by anyone else.
    mtime: Option<SystemTime>,
    /// How many times the file was written, for the `buffer-written` hook.
    pub(crate) written: u64,
    /// A change on disk to a file with unsaved changes here, already told
    /// of: its time.
    conflict_said: Option<SystemTime>,
    /// What is kept on disk of the unsaved changes.
    unsaved: Unsaved,
    /// The file as it is at HEAD, which the gutter marks the changes from.
    git_base: GitBase,
    /// The lines changed from it, the version of the text they are for,
    /// and the working out.
    git_hunks: Vec<Hunk>,
    git_diffed: Option<u64>,
    git_diff_task: Option<Task<()>>,
    /// A tab that a program made, with no file behind it.
    pub scratch: Option<Scratch>,
    /// A tab that shows a Markdown file rendered.
    pub preview: Option<Preview>,
    /// Only a `:` line, the workspace's, for when the keyboard is not in
    /// an editor (a panel has it): no text of its own is drawn.
    line_only: bool,
    _subscriptions: Vec<Subscription>,
}

/// What a Markdown preview tab shows: another tab's file, rendered. Its own
/// text is that file's, as it is typed there, so that the keys move about
/// in it, but it is not to be edited here: what is, is put back.
pub struct Preview {
    /// The file shown, which tells one file's preview from another's.
    pub source_path: PathBuf,
    source: WeakEntity<Editor>,
    /// The text, as last taken from the file's tab.
    text: SharedString,
    /// The file's version that `text` is.
    source_version: u64,
    /// The version of this tab's text when it was last given `text`: any
    /// other is an edit made here.
    version: u64,
    view: Entity<TextViewState>,
    /// The images in it, from beside the file.
    images: Arc<crate::preview_images::PreviewImages>,
    /// The line the view last followed the cursor to.
    line: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

/// A tab of text that is no file: a program's, by the name it gave it.
pub struct Scratch {
    pub name: SharedString,
    /// What a program does with the text when it is written (`:w`); with
    /// nothing to do, the text is never unsaved.
    pub on_save: Option<med_lisp::Value>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

struct AppClipboard<'a>(&'a mut App);

impl Clipboard for AppClipboard<'_> {
    fn get(&mut self) -> Option<String> {
        self.0.read_from_clipboard().and_then(|item| item.text())
    }
    fn set(&mut self, text: &str) {
        self.0
            .write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Where undo histories are kept, if they are to be: the `undo-file`
/// option.
fn undo_dir(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<Settings>()?;
    settings
        .undo_file
        .then(|| settings.undo_dir.clone())
        .flatten()
}

/// Where unsaved changes are kept, if they are to be: the `recovery`
/// option.
fn recovery_dir(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<Settings>()?;
    settings
        .recovery
        .then(|| settings.recovery_dir.clone())
        .flatten()
}

/// The longest a text that keeps changing waits to be kept.
const RECOVERY_MAX_WAIT: Duration = Duration::from_secs(15);

/// What is kept on disk of a tab's unsaved changes: `recovery.rs`.
#[derive(Default)]
struct Unsaved {
    keeper: crate::recovery::Keeper,
    /// The text on disk, as it was last read or written, the changes are
    /// to: `recovery::id` of it. `None` when it is not known, or too
    /// large to be kept.
    base: Option<(usize, u64)>,
    /// The version of the text last looked at, and whether it had changes.
    seen: Option<(u64, bool)>,
    /// A text of this tab's is kept, or being written.
    kept: bool,
    /// One that is not this tab's was there when the file was opened: it
    /// is left alone, and none of this tab's written, until `:recover`
    /// says what to do with it or it is gone.
    other: bool,
    /// The wait before the text is kept.
    task: Option<Task<()>>,
    /// Since when there have been changes not kept.
    since: Option<Instant>,
    /// That the file is too large has been said.
    said_too_large: bool,
}

/// A tab's own values of options, from `set-buffer-option`; `None` where
/// it goes by the one of every tab. Auto-pairs is the vim engine's,
/// [`Vim::auto_pairs`](med_vim::Vim::auto_pairs).
#[derive(Clone, Debug, Default)]
pub struct BufferOptions {
    pub tab_width: Option<usize>,
    pub relative_number: Option<bool>,
    pub format_on_save: Option<bool>,
    pub code_actions_on_save: Option<Vec<String>>,
    pub scroll_off: Option<usize>,
    pub text_width: Option<usize>,
    pub cursor_line: Option<bool>,
    pub color_columns: Option<Vec<usize>>,
    pub wrap: Option<bool>,
    pub inlay_hints: Option<bool>,
    pub code_lens: Option<bool>,
    pub semantic_tokens: Option<bool>,
    pub document_colors: Option<bool>,
    pub linked_editing: Option<bool>,
    pub format_on_type: Option<bool>,
    pub indent_guides: Option<bool>,
    pub whitespace: Option<bool>,
    pub sticky_scroll: Option<bool>,
    pub injections: Option<bool>,
    pub git_gutter: Option<bool>,
    pub ligatures: Option<bool>,
}

/// What the file was at HEAD, as far as it is known.
enum GitBase {
    /// To be read: the file is new to the tab, or HEAD may have moved.
    Unread,
    /// Kept to be dropped, which gives up the reading.
    Reading {
        _task: Task<()>,
    },
    /// Nothing to compare with: no repository, or not committed.
    Missing,
    Text(Arc<str>),
}

/// The cells of a line's leading blanks, a tab to its stop; `None` for a
/// line that is nothing but blanks.
pub(crate) fn indent_cells(text: &str, tab_width: usize) -> Option<usize> {
    let mut cells = 0;
    for c in text.chars() {
        match c {
            ' ' | '\t' => cells += cell_width(c, cells, tab_width.max(1)),
            _ => return Some(cells),
        }
    }
    None
}

/// The indent of each line, a blank one taking the less of the nearest
/// lines either side that are not: a block's guides go on through it.
pub(crate) fn line_indents(indents: &[Option<usize>]) -> Vec<usize> {
    let mut before = vec![None; indents.len()];
    let mut last = None;
    for (i, indent) in indents.iter().enumerate() {
        last = indent.or(last);
        before[i] = last;
    }
    let mut next = None;
    let mut out = vec![0; indents.len()];
    for i in (0..indents.len()).rev() {
        next = indents[i].or(next);
        out[i] = match (indents[i], before[i], next) {
            (Some(indent), ..) => indent,
            (None, Some(a), Some(b)) => a.min(b),
            _ => 0,
        };
    }
    out
}

/// The guide of the block the line at `at` is in: its column, and the
/// first and last line of the block, the lines either side indented past
/// it. `None` for a line at the margin.
pub(crate) fn block_guide(
    indents: &[usize],
    at: usize,
    width: usize,
) -> Option<(usize, usize, usize)> {
    let width = width.max(1);
    let indent = *indents.get(at)?;
    if indent == 0 {
        return None;
    }
    let column = (indent - 1) / width * width;
    let inside = |i: usize| indents[i] > column;
    let first = (0..at)
        .rev()
        .take_while(|&i| inside(i))
        .last()
        .unwrap_or(at);
    let last = (at + 1..indents.len())
        .take_while(|&i| inside(i))
        .last()
        .unwrap_or(at);
    Some((column, first, last))
}

/// The scopes whose first lines stand at the top of the view, a row of it
/// each, the outermost first. `under(row)` is the first and the last line
/// that row of the view is over (two where the view starts part of a line
/// down), or `None` past the text; `scopes(line)` those a line is in, as
/// [`Syntax::scopes`]. A row's is the next scope in of the line under it,
/// and no row is put over the cursor's line.
pub(crate) fn sticky_scopes(
    max: usize,
    cursor_line: usize,
    under: impl Fn(usize) -> Option<(usize, usize)>,
    mut scopes: impl FnMut(usize) -> Vec<(usize, usize)>,
) -> Vec<(usize, usize)> {
    let mut sticky: Vec<(usize, usize)> = Vec::new();
    while sticky.len() < max {
        let row = sticky.len();
        let Some((first, last)) = under(row) else {
            break;
        };
        if (first..=last).contains(&cursor_line) {
            break;
        }
        let around = scopes(first);
        match around.get(row) {
            Some(&scope) if around[..row] == sticky[..] => sticky.push(scope),
            _ => break,
        }
    }
    sticky
}

/// Where the `color-column` columns are drawn: each a cell wide, down the
/// whole of the text, as far in as it is from the start of the line.
pub(crate) fn column_bands(
    columns: &[usize],
    text: Bounds<Pixels>,
    char_width: Pixels,
    scroll_left: Pixels,
) -> Vec<Bounds<Pixels>> {
    columns
        .iter()
        .map(|column| {
            let x = text.left() + char_width * column.saturating_sub(1) as f32 - scroll_left;
            Bounds::new(point(x, text.top()), size(char_width, text.size.height))
        })
        .filter(|band| band.right() > text.left() && band.left() < text.right())
        .collect()
}

/// What the git gutter marks at a line.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct GitMarks {
    /// The line was added, or changed.
    pub line: Option<HunkKind>,
    /// Lines were taken out just before it, or, it being the last, after.
    pub deleted_above: bool,
    pub deleted_below: bool,
}

/// What the git gutter marks at `line`, of `hunks` in order; `last` is
/// the last line of the text.
pub(crate) fn git_marks(hunks: &[Hunk], line: usize, last: usize) -> GitMarks {
    let mut marks = GitMarks::default();
    // The one that could hold the line is the last to start before it.
    let from = hunks
        .partition_point(|h| h.lines.start < line)
        .saturating_sub(1);
    for hunk in hunks[from..]
        .iter()
        .take_while(|h| h.lines.start <= line + 1)
    {
        match hunk.kind {
            HunkKind::Deleted if hunk.lines.start == line => marks.deleted_above = true,
            HunkKind::Deleted if hunk.lines.start > line && line == last => {
                marks.deleted_below = true
            }
            HunkKind::Deleted => {}
            kind if hunk.lines.contains(&line) => marks.line = Some(kind),
            _ => {}
        }
    }
    marks
}

/// What the gutter shows for a line, right-aligned to `digits`: its number,
/// or with `relative` how many lines it is from the cursor's, the count
/// `j` and `k` take to get there. The cursor's line keeps its number.
pub(crate) fn line_number(
    line: usize,
    cursor_line: usize,
    relative: bool,
    digits: usize,
) -> String {
    let number = if relative && line != cursor_line {
        line.abs_diff(cursor_line)
    } else {
        line + 1
    };
    format!("{number:>digits$}")
}

/// Guess (expand_tab, width) from how the file is already indented.
fn detect_indent(text: &str) -> Option<(bool, usize)> {
    let mut min_spaces: Option<usize> = None;
    for line in text.lines().take(400) {
        if line.starts_with('\t') {
            return Some((false, 4));
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if spaces >= 2 && spaces < line.len() {
            min_spaces = Some(min_spaces.map_or(spaces, |m| m.min(spaces)));
        }
    }
    min_spaces.map(|n| (true, n.min(8)))
}

/// `shaped` moved onto a grid of cells `char_width` wide, as a program's
/// view (`render-view`) is laid out: each char on the cells it starts at,
/// a wide one (Chinese, Japanese, Korean) on two, its glyph in the middle
/// of them. A font's wide glyphs, often from another font, are seldom just
/// two cells wide, and the columns after them would not be in line.
fn on_cells(shaped: &mut ShapedLine, char_width: Pixels) {
    // Where each char starts, its cell and how many cells it takes.
    let mut chars = Vec::new();
    let mut cells = 0;
    for (byte, ch) in shaped.text.char_indices() {
        let width = med_layout::char_width(ch);
        chars.push((byte, cells, width));
        cells += width;
    }
    let char_at = |byte: usize| {
        let at = chars.partition_point(|&(start, ..)| start <= byte);
        at.checked_sub(1)
            .map_or((0, 1), |at| (chars[at].1, chars[at].2))
    };
    let xs: Vec<(usize, Pixels)> = shaped
        .runs
        .iter()
        .flat_map(|run| {
            run.glyphs
                .iter()
                .map(|glyph| (glyph.index, glyph.position.x))
        })
        .collect();
    let mut runs = shaped.runs.clone();
    // The char being placed: its byte, where it was and where it goes.
    let mut placing: Option<(usize, Pixels, Pixels)> = None;
    for (nth, glyph) in runs
        .iter_mut()
        .flat_map(|run| run.glyphs.iter_mut())
        .enumerate()
    {
        let was = glyph.position.x;
        if placing.is_none_or(|(byte, ..)| byte != glyph.index) {
            let (cell, width) = char_at(glyph.index);
            let mut x = char_width * cell as f32;
            if width == 2 {
                let next = xs[nth..]
                    .iter()
                    .find(|(byte, _)| *byte != glyph.index)
                    .map_or(shaped.width, |&(_, x)| x);
                x += ((char_width * 2. - (next - was)) / 2.).max(px(0.));
            }
            placing = Some((glyph.index, was, x));
        }
        let (_, from, to) = placing.expect("just set");
        glyph.position.x = to + (was - from);
    }
    let layout = LineLayout {
        font_size: shaped.font_size,
        width: char_width * cells as f32,
        ascent: shaped.ascent,
        descent: shaped.descent,
        runs,
        len: shaped.len,
    };
    *std::ops::DerefMut::deref_mut(shaped) = Arc::new(layout);
}

/// Where a line's things go on screen: each of its rows starts at an x of
/// the line laid out on one row, and is drawn `line_height` below the
/// last. Unwrapped, one row starts where the view is scrolled to.
struct Fold {
    /// The x, in the line, each row starts at.
    starts: Vec<Pixels>,
    /// Where the text area starts, and where the line's first row is.
    left: Pixels,
    top: Pixels,
    line_height: Pixels,
}

impl Fold {
    fn rows(&self) -> usize {
        self.starts.len()
    }

    fn row_at(&self, x: Pixels) -> usize {
        self.starts
            .partition_point(|start| *start <= x)
            .saturating_sub(1)
    }

    fn row_top(&self, row: usize) -> Pixels {
        self.top + self.line_height * row as f32
    }

    /// The screen point of an x in the line.
    fn at(&self, x: Pixels) -> Point<Pixels> {
        let row = self.row_at(x);
        point(self.left + x - self.starts[row], self.row_top(row))
    }

    /// From one x of the line to another, as rectangles a row high: one
    /// on each row it goes over.
    fn spans(&self, from: Pixels, to: Pixels) -> Vec<Bounds<Pixels>> {
        let last = if to > from {
            self.row_at(to - px(0.01))
        } else {
            self.row_at(from)
        };
        (self.row_at(from)..=last)
            .map(|row| {
                let start = from.max(self.starts[row]);
                let end = match self.starts.get(row + 1) {
                    Some(next) => to.min(*next),
                    None => to,
                };
                let origin = point(self.left + start - self.starts[row], self.row_top(row));
                Bounds::new(origin, size((end - start).max(px(0.)), self.line_height))
            })
            .collect()
    }
}

/// What the `whitespace` option marks blanks with: a space, a tab, a
/// no-break space and a full-width (ideographic) space.
const WHITESPACE_MARKS: [&str; 4] = ["·", "→", "␣", "□"];
/// The one of [`WHITESPACE_MARKS`] that is a tab's: at the tab's start,
/// where the others are in the middle of their cells.
const TAB_MARK: usize = 1;

/// The blanks of a line, for the `whitespace` option: the char column
/// each is at, and which of [`WHITESPACE_MARKS`] it is marked with.
fn whitespace_columns(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    text.chars().enumerate().filter_map(|(col, c)| {
        let mark = match c {
            ' ' => 0,
            '\t' => TAB_MARK,
            // No-break space, and the narrow one.
            '\u{a0}' | '\u{202f}' => 2,
            '\u{3000}' => 3,
            _ => return None,
        };
        Some((col, mark))
    })
}

/// Expand tabs for display. Returns the display text and, for every char
/// column (plus one past the end), its byte offset in that text.
fn expand_tabs(text: &str, tab_width: usize) -> (String, Vec<u32>) {
    let tab_width = tab_width.max(1);
    let mut display = String::with_capacity(text.len());
    let mut offsets = Vec::with_capacity(text.len() + 1);
    let mut col = 0;
    for c in text.chars() {
        offsets.push(display.len() as u32);
        if c == '\t' {
            let n = tab_width - col % tab_width;
            display.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            display.push(if c.is_control() { ' ' } else { c });
            col += 1;
        }
    }
    offsets.push(display.len() as u32);
    (display, offsets)
}

/// Put labels into a line's display text, between its characters. Each of
/// `labels` is the char column it stands before and the label, in the
/// order of the columns, and for one column in the order they are to
/// stand in. The `offsets` of [`expand_tabs`] then point past the labels
/// before a column; what comes back is how many bytes of them there are
/// before each.
fn insert_labels(display: &mut String, offsets: &mut [u32], labels: &[(usize, char)]) -> Vec<u32> {
    let mut before = vec![0; offsets.len()];
    // From the last one back: what is still to come stays where it was.
    for &(col, label) in labels.iter().rev() {
        let col = col.min(offsets.len() - 1);
        display.insert((offsets[col] - before[col]) as usize, label);
        let len = label.len_utf8() as u32;
        before[col] += len;
        for offset in &mut offsets[col..] {
            *offset += len;
        }
    }
    before
}

/// Put text into a line's display text, between its characters, as
/// [`insert_labels`] puts labels: before the column each is at, in order.
/// What comes back is how many bytes of it there are before each column.
fn insert_texts(display: &mut String, offsets: &mut [u32], texts: &[(usize, &str)]) -> Vec<u32> {
    let mut before = vec![0; offsets.len()];
    for &(col, text) in texts.iter().rev() {
        let col = col.min(offsets.len() - 1);
        display.insert_str((offsets[col] - before[col]) as usize, text);
        let len = text.len() as u32;
        before[col] += len;
        for offset in &mut offsets[col..] {
            *offset += len;
        }
    }
    before
}

/// What is closed as it is opened in the file at `path`: everything a
/// language has in pairs, which a `'` is not where it marks a lifetime or
/// quotes a form.
fn pairs_for(path: &Path) -> Vec<(char, char)> {
    let extension = path.extension().and_then(|ext| ext.to_str());
    let lone_quote = matches!(
        extension,
        Some("rs" | "lisp" | "el" | "clj" | "cljs" | "scm" | "rkt" | "ml" | "mli" | "hs")
    );
    let mut pairs = med_vim::PAIRS.to_vec();
    pairs.retain(|pair| !(lone_quote && pair.0 == '\''));
    pairs
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A keystroke as the vim engine's key. `None` for the ones that are not
/// its business: app shortcuts, and text that must go through the input
/// method.
pub(crate) fn translate_key(keystroke: &Keystroke, mode: Mode) -> Option<Key> {
    let m = &keystroke.modifiers;
    if m.platform || m.function {
        return None;
    }
    let key = keystroke.key.as_str();
    let named = match key {
        "escape" => Some(Key::Esc),
        "enter" => Some(Key::Enter),
        "backspace" => Some(Key::Backspace),
        "delete" => Some(Key::Delete),
        // Back through what the command line completes to, or the places
        // of a snippet.
        "tab" if m.shift && (mode == Mode::Command || mode.is_insert()) => Some(Key::BackTab),
        "tab" => Some(Key::Tab),
        "left" => Some(Key::Left),
        "right" => Some(Key::Right),
        "up" => Some(Key::Up),
        "down" => Some(Key::Down),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "pageup" => Some(Key::PageUp),
        "pagedown" => Some(Key::PageDown),
        _ => None,
    };
    if m.control && !m.alt {
        if key == "space" {
            return Some(Key::Ctrl(' '));
        }
        let mut chars = key.chars();
        return match (chars.next(), chars.next()) {
            (Some(c), None) => Some(Key::Ctrl(c.to_ascii_lowercase())),
            _ => named,
        };
    }
    if named.is_some() {
        return named;
    }
    // Printable keys: while inserting they must reach the input method, so
    // they are left for the text input handler.
    if m.alt || mode.is_insert() || mode == Mode::Command {
        return None;
    }
    let text = match &keystroke.key_char {
        Some(text) => text.clone(),
        None if key == "space" => " ".to_string(),
        None if m.shift => key.to_uppercase(),
        None => key.to_string(),
    };
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(Key::Char(c)),
        _ => None,
    }
}

fn hover_markdown(hover: lsp::Hover) -> String {
    fn marked(s: lsp::MarkedString) -> String {
        match s {
            lsp::MarkedString::String(s) => s,
            lsp::MarkedString::LanguageString(ls) => {
                format!("```{}\n{}\n```", ls.language, ls.value)
            }
        }
    }
    match hover.contents {
        lsp::HoverContents::Scalar(s) => marked(s),
        lsp::HoverContents::Array(items) => items
            .into_iter()
            .map(marked)
            .collect::<Vec<_>>()
            .join("\n\n"),
        lsp::HoverContents::Markup(markup) => markup.value,
    }
}

/// What every server said of a symbol, each apart, in the order they
/// were asked; none when none said anything.
fn hovers_markdown(hovers: Vec<lsp::Hover>) -> Option<String> {
    let parts: Vec<String> = hovers
        .into_iter()
        .map(hover_markdown)
        .filter(|text| !text.trim().is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n\n---\n\n"))
}

impl Editor {
    pub fn new(
        path: Option<PathBuf>,
        text: &str,
        lsp: Option<Entity<LspStore>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            buf: Buffer::new(text),
            vim: Vim::new(),
            path: None,
            lang: None,
            vim_lang: med_vim::Lang::default(),
            file_tab_width: med_vim::Lang::default().tab_width,
            options: BufferOptions::default(),
            syntax: None,
            lsp,
            lsp_version: 0,
            scroll_top: 0.,
            top_row: 0,
            wheel_rows: 0.,
            wrap_cells: None,
            scroll_left: px(0.),
            visible_lines: 0,
            metrics: None,
            sticky: Vec::new(),
            folds: Vec::new(),
            hidden: Hidden::default(),
            marked: None,
            cmdline_preedit: None,
            cmdline_caret: None,
            diagnostics: Vec::new(),
            inlay_hints: Vec::new(),
            lenses: Vec::new(),
            grown: None,
            doc_colors: Vec::new(),
            colors_asked: None,
            colors_task: None,
            server_folds: None,
            folds_asked: None,
            folds_task: None,
            linked: None,
            linked_asked: None,
            linked_task: None,
            typed_task: None,
            lenses_asked: None,
            lenses_task: None,
            show_lenses: false,
            hints_asked: None,
            hints_of: None,
            hints_task: None,
            show_hints: false,
            doc_highlights: Vec::new(),
            highlights_asked: None,
            highlights_task: None,
            semantic_spans: Vec::new(),
            semantic_data: Vec::new(),
            semantic_result: None,
            tokens_asked: None,
            tokens_part: None,
            tokens_task: None,
            decorations: Vec::new(),
            place_anchors: Vec::new(),
            view: None,
            view_cells: None,
            view_drawn: false,
            view_task: None,
            completion: None,
            completion_task: None,
            completed: None,
            resolve_task: None,
            doc_task: None,
            snippet: None,
            cmdline_completion: None,
            cmdline_drawn: None,
            root: None,
            key_timeout: None,
            pending_keys: None,
            hover: None,
            request_task: None,
            menu: None,
            signature: None,
            signature_task: None,
            signature_said: None,
            drag_anchor: None,
            mtime: None,
            written: 0,
            conflict_said: None,
            unsaved: Unsaved::default(),
            git_base: GitBase::Unread,
            git_hunks: Vec::new(),
            git_diffed: None,
            git_diff_task: None,
            scratch: None,
            preview: None,
            line_only: false,
            _subscriptions: Vec::new(),
        };
        if let Some(lsp) = this.lsp.clone() {
            this._subscriptions
                .push(cx.subscribe(&lsp, |this, store, event: &LspEvent, cx| {
                    match event {
                        LspEvent::Diagnostics(path)
                            if this.path.as_deref() == Some(path.as_path()) =>
                        {
                            let diagnostics = store.read(cx).diagnostics(path).to_vec();
                            this.set_diagnostics(&diagnostics);
                            // The server has been through the file: what it
                            // says inline may be more now.
                            this.hints_asked = None;
                            cx.notify();
                        }
                        LspEvent::InlayHintsRefresh => {
                            this.hints_asked = None;
                            cx.notify();
                        }
                        LspEvent::CodeLensRefresh => {
                            this.lenses_asked = None;
                            cx.notify();
                        }
                        LspEvent::SemanticTokensRefresh => {
                            this.tokens_asked = None;
                            cx.notify();
                        }
                        _ => {}
                    }
                }));
        }
        if let Some(path) = path {
            if let Some(dir) = undo_dir(cx) {
                crate::undo_file::read(&dir, &path, &mut this.buf);
            }
            this.set_path(path, cx);
        }
        this
    }

    /// An editor that is only a `:` line, the workspace's for when a panel
    /// has the keyboard: the status bar shows the line, and the commands
    /// typed on it go to the workspace as an editor's do.
    pub(crate) fn line_only(cx: &mut Context<Self>) -> Self {
        Self {
            line_only: true,
            ..Self::new(None, "", None, cx)
        }
    }

    /// Open the `:` line, as `:` does in normal mode.
    pub(crate) fn open_ex_line(&mut self, text: &str, cx: &mut Context<Self>) {
        self.vim.open_prompt(':');
        self.vim.set_cmdline_text(text);
        self.after_change(cx);
    }

    /// Announce the file to the language server again, as after the
    /// servers were restarted.
    pub fn reopen_in_lsp(&mut self, cx: &mut Context<Self>) {
        if let (Some(lsp), Some(lang), Some(path)) = (&self.lsp, self.lang, &self.path) {
            self.lsp_version = 0;
            self.diagnostics.clear();
            let text = self.buf.text();
            lsp.update(cx, |store, cx| store.open(path, lang, text, cx));
        }
    }

    /// Read the text as code of the language called `name`, with no file
    /// to tell it by: its syntax tree, and how it comments a line.
    pub(crate) fn set_language(&mut self, name: &str) {
        let Some(lang) = crate::syntax::lang_named(name) else {
            return;
        };
        self.lang = Some(lang);
        self.syntax = Syntax::new(lang, &self.buf);
        self.vim_lang.line_comment = lang.line_comment.map(str::to_string);
    }

    /// Attach the buffer to a file: language, syntax tree, language server.
    pub fn set_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // What was kept was kept as another file's.
        if self.path.as_ref() != Some(&path) {
            self.drop_unsaved(cx);
        }
        if let (Some(lsp), Some(old)) = (&self.lsp, &self.path) {
            lsp.update(cx, |store, cx| store.close(old, cx));
        }
        self.lang = crate::lsp_config::lang_for_path(&path, cx);
        let injections = self.injections(cx);
        self.syntax = (self.lang).and_then(|lang| Syntax::new_with(lang, &self.buf, injections));
        let text = self.buf.text();
        let detected = detect_indent(&text);
        self.file_tab_width = detected
            .map(|d| d.1)
            .or(self.lang.map(|l| l.tab_width))
            .unwrap_or(4);
        self.vim_lang = med_vim::Lang {
            tab_width: self.tab_width(cx),
            expand_tab: detected
                .map(|d| d.0)
                .or(self.lang.map(|l| l.expand_tab))
                .unwrap_or(true),
            line_comment: self.lang.and_then(|l| l.line_comment).map(str::to_string),
            text_width: self.vim_lang.text_width,
            pairs: pairs_for(&path),
            wrap: self.wrap_cells,
            hidden: self.hidden.clone(),
        };
        self.mtime = mtime(&path);
        self.conflict_said = None;
        self.note_base(cx);
        self.diagnostics.clear();
        self.git_base = GitBase::Unread;
        self.git_hunks.clear();
        self.git_diffed = None;
        self.git_diff_task = None;
        if let (Some(lsp), Some(lang)) = (&self.lsp, self.lang) {
            self.lsp_version = 0;
            lsp.update(cx, |store, cx| store.open(&path, lang, text, cx));
        }
        self.path = Some(path);
        // Written under a name, a program's text is a file from then on,
        // and its keys are the program's no longer.
        if self.scratch.take().is_some() {
            self.vim.tables.clear();
        }
        self.preview = None;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    pub fn title(&self) -> String {
        if let Some(scratch) = &self.scratch {
            return scratch.name.to_string();
        }
        match &self.path {
            Some(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            None => "[No Name]".to_string(),
        }
    }

    /// The empty tab that stands in when no file is open: no file, no
    /// program's text, never typed in, nothing in it (as `med -` gives
    /// it). The next file opened takes its place.
    pub fn is_pristine(&self) -> bool {
        self.path.is_none()
            && self.scratch.is_none()
            && self.buf.version() == 0
            && self.buf.len_bytes() <= 1
    }

    /// Whether there is anything to lose: a program's text that it does not
    /// write anywhere is never unsaved.
    pub fn is_dirty(&self) -> bool {
        let nowhere = self.scratch.as_ref().is_some_and(|s| s.on_save.is_none());
        self.buf.is_dirty() && !nowhere
    }

    /// Put `text` in place of what is there, as written: a program's
    /// scratch text, made again. Text that was never changed is replaced
    /// for good, so that there is no undoing back to none.
    pub fn replace_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.folds.clear();
        self.hidden = Hidden::default();
        if self.buf.version() == 0 {
            self.buf = Buffer::new(text);
        } else {
            self.buf.set_text(text);
            self.buf.mark_saved();
        }
        self.vim.set_cursor(self.vim.cursor, &self.buf);
        self.after_change(cx);
    }

    // ---- Markdown preview ----------------------------------------------

    /// A tab that shows `source`'s file, at `path`, as rendered Markdown,
    /// and follows it as it is typed.
    pub fn preview_of(source: &Entity<Editor>, path: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut this = Editor::new(None, "", None, cx);
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        this.scratch = Some(Scratch {
            name: format!("{name} (preview)").into(),
            on_save: None,
        });
        let view = cx.new(|cx| {
            TextViewState::markdown("", cx)
                .scrollable(true)
                .selectable(false)
        });
        // Once the text is parsed, the view can find the cursor's line.
        let parsed = cx.observe(&view, |this, _, cx| this.follow_cursor_in_preview(cx));
        let images = crate::preview_images::PreviewImages::of(&path);
        this.preview = Some(Preview {
            source_path: path,
            source: source.downgrade(),
            text: SharedString::default(),
            source_version: 0,
            version: this.buf.version(),
            view,
            images,
            line: None,
            _subscriptions: vec![parsed],
        });
        this.link_preview(source, cx);
        this
    }

    /// Follow `source` from now on: the preview's file, in a tab that may
    /// have been opened again since.
    pub fn link_preview(&mut self, source: &Entity<Editor>, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        preview.source = source.downgrade();
        let changed = cx.observe(source, |this, source, cx| this.mirror_source(&source, cx));
        // The view's, then the file's.
        preview._subscriptions.truncate(1);
        preview._subscriptions.push(changed);
        // Whatever version it is at, take its text.
        preview.source_version = source.read(cx).buf.version().wrapping_add(1);
        self.mirror_source(source, cx);
    }

    /// The tab whose file this previews, while it is open.
    pub fn preview_source(&self) -> Option<Entity<Editor>> {
        self.preview.as_ref()?.source.upgrade()
    }

    /// Take the text of the file's tab, if it changed.
    fn mirror_source(&mut self, source: &Entity<Editor>, cx: &mut Context<Self>) {
        let buf = &source.read(cx).buf;
        let version = buf.version();
        if self
            .preview
            .as_ref()
            .is_none_or(|p| p.source_version == version)
        {
            return;
        }
        let text = SharedString::from(buf.text());
        let cursor = self.vim.cursor;
        self.buf = Buffer::new(&text);
        self.vim.set_cursor(cursor, &self.buf);
        let Some(preview) = &mut self.preview else {
            return;
        };
        preview.source_version = version;
        preview.version = self.buf.version();
        preview.text = text.clone();
        preview.line = None;
        preview.view.update(cx, |view, cx| view.set_text(&text, cx));
        self.after_change(cx);
    }

    /// A preview's text is its file's: an edit made in it is put back, and
    /// it does not stay in insert mode.
    fn keep_preview_text(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        let edited = self.buf.version() != preview.version;
        if !edited && !self.vim.mode.is_insert() {
            return;
        }
        if edited {
            let cursor = self.vim.cursor;
            self.buf = Buffer::new(&preview.text);
            preview.version = self.buf.version();
            self.vim.set_cursor(cursor, &self.buf);
        }
        if self.vim.mode.is_insert() {
            self.vim.mode = Mode::Normal;
        }
        cx.emit(EditorEvent::Message(
            "A preview is not edited here: edit its file".into(),
        ));
    }

    /// Scroll a preview to what the cursor's line renders, and mark it.
    fn follow_cursor_in_preview(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = &self.preview else {
            return;
        };
        let line = self.buf.line_of(self.vim.cursor);
        if preview.line == Some(line) {
            return;
        }
        let view = preview.view.clone();
        let color = cx.theme().selection;
        let buf = &self.buf;
        let rope = buf.rope();
        let source_len = rope.len_bytes();
        let bytes = |line: usize| {
            rope.char_to_byte(buf.line_start(line))..rope.char_to_byte(buf.line_end(line))
        };
        // A blank line, a fence or a rule renders nothing of its own: the
        // nearest line that does, below and then above.
        let mut lines = (line..=buf.last_line()).chain((0..line).rev());
        let found = view.update(cx, |view, cx| {
            let rendered = view.rendered_text();
            // Not parsed yet: the view says when it is.
            if rendered.source().len() != source_len {
                return false;
            }
            let Some(range) = lines.find_map(|line| rendered.range_for_source(bytes(line))) else {
                return false;
            };
            view.reveal_range(range.clone(), cx).ok();
            view.set_range_highlights([RangeHighlight::new(range, color)], cx)
                .ok();
            true
        });
        if found && let Some(preview) = &mut self.preview {
            preview.line = Some(line);
        }
    }

    /// What takes the keys and the input method's text for a `:` line
    /// that the status bar draws: nothing to see.
    fn render_line_only(&self, key_context: KeyContext, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let focus_handle = self.focus_handle.clone();
        div()
            .id("command-line")
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context(key_context)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, entity),
                            cx,
                        );
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn render_preview(
        &self,
        preview: &Preview,
        key_context: KeyContext,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let focus_handle = self.focus_handle.clone();
        // The file's text, rendered, at the size it is edited at.
        let size = px(cx.global::<Settings>().font_size);
        let images = preview.images.clone();
        let view = TextView::new(&preview.view).image_source(move |url| images.source(url));
        div()
            .id("editor")
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .track_focus(&self.focus_handle)
            .key_context(key_context)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.focus_handle.focus(window, cx);
                }),
            )
            // What is typed on the `:` line comes as text input.
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, entity),
                            cx,
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div().size_full().px_6().py_2().text_size(size).child(
                    in_editor_font(view, size, cx)
                        .scrollable(true)
                        .selectable(false)
                        .size_full(),
                ),
            )
            .into_any_element()
    }

    pub fn language_name(&self) -> &'static str {
        self.lang.map_or("text", |l| l.name)
    }

    /// The language of the text at the char `offset`, named as
    /// [`Editor::language_name`] names the file's: that of the code the
    /// char is in, where the file has code of another language in it, as
    /// a block of Rust in a Markdown file.
    pub fn language_name_at(&mut self, offset: usize) -> &'static str {
        let byte = self.buf.char_to_byte(offset.min(self.buf.len_chars()));
        match &mut self.syntax {
            Some(syntax) => syntax.language_now_at(&self.buf, byte).name,
            None => self.language_name(),
        }
    }

    /// (line, column), both 1-based, for the status bar.
    pub fn cursor_position(&self) -> (usize, usize) {
        let point = self.buf.offset_to_point(self.vim.cursor);
        (point.row + 1, point.col + 1)
    }

    /// The diagnostics the cursor is in, or else the most severe of its
    /// line: what a command about "the diagnostic here" is about.
    fn diagnostics_here(&self) -> Vec<&Diag> {
        let cursor = self.vim.cursor;
        let on = |d: &&Diag| d.start <= cursor && cursor < d.end.max(d.start + 1);
        let here: Vec<&Diag> = self.diagnostics.iter().filter(on).collect();
        match here.is_empty() {
            true => self.diagnostic_at_cursor().into_iter().collect(),
            false => here,
        }
    }

    /// The most severe diagnostic on the cursor's line, if any.
    pub fn diagnostic_at_cursor(&self) -> Option<&Diag> {
        let line = self.buf.line_of(self.vim.cursor);
        let (ls, le) = (self.buf.line_start(line), self.buf.line_end(line));
        self.diagnostics
            .iter()
            .filter(|d| d.start <= le && d.end >= ls)
            .min_by_key(|d| d.severity)
    }

    /// The first line on screen, and how many there are room for.
    #[cfg(test)]
    pub(crate) fn view(&self) -> (usize, usize) {
        (self.scroll_top as usize, self.visible_lines)
    }

    /// How far the view is scrolled to the side, in cells.
    #[cfg(test)]
    pub(crate) fn scroll_left_cells(&self) -> f32 {
        let width = self.metrics.as_ref().map_or(px(1.), |m| m.char_width);
        self.scroll_left / width
    }

    /// Wrapped: cells to a row, the line and row the view starts at, and
    /// how many rows down it the cursor is, if it is on screen.
    #[cfg(test)]
    pub(crate) fn wrapped_view(&self) -> (Option<usize>, (usize, usize), Option<usize>) {
        let cursor = self.place_of(self.vim.cursor);
        let rows = self.rows_between(self.top(), cursor, self.visible_lines.max(1) - 1);
        (self.wrap_cells, self.top(), rows)
    }

    /// The lines on screen, for the engine's `H`, `L`, paging and flash.
    /// Wrapped, the lines wholly on screen, or the one there is: a line
    /// is a row at least, so the engine's margin in lines keeps the
    /// view's in rows, and the first and last line of the file are the
    /// view's edge only where it shows all of them.
    pub(crate) fn viewport(&self, cx: &App) -> Viewport {
        let scroll_off = self.scroll_margin(cx);
        if !self.by_rows() {
            return Viewport {
                top: self.scroll_top.max(0.) as usize,
                height: self.visible_lines.max(1),
                scroll_off,
            };
        }
        let (top, bottom) = (self.top(), self.bottom());
        let first = if top.1 == 0 { top.0 } else { top.0 + 1 };
        let whole = bottom.1 + 1 == self.rows(bottom.0);
        let last = if whole {
            bottom.0
        } else {
            bottom.0.saturating_sub(1)
        };
        let (first, last) = if first <= last {
            (first, last)
        } else {
            (top.0, top.0)
        };
        Viewport {
            top: first,
            height: last - first + 1,
            scroll_off,
        }
    }

    /// Lines between the cursor and the edges of the view: the
    /// `scroll-off` option, no more than fit with the cursor between.
    fn scroll_margin(&self, cx: &App) -> usize {
        let wanted = self.options.scroll_off.unwrap_or_else(|| {
            cx.try_global::<Settings>()
                .map_or(Settings::SCROLL_OFF, |s| s.scroll_off)
        });
        wanted.min(self.visible_lines.max(1).saturating_sub(1) / 2)
    }

    /// Columns to an indent: this tab's `tab-width`, else every tab's,
    /// else what the file's language and indentation say.
    fn tab_width(&self, cx: &App) -> usize {
        self.options
            .tab_width
            .or_else(|| cx.try_global::<Settings>().and_then(|s| s.tab_width))
            .unwrap_or(self.file_tab_width)
    }

    /// The kinds of code action made before the file is written.
    pub(crate) fn code_actions_on_save(&self, cx: &App) -> Vec<String> {
        self.options
            .code_actions_on_save
            .clone()
            .unwrap_or_else(|| {
                cx.try_global::<Settings>()
                    .map(|s| s.code_actions_on_save.clone())
                    .unwrap_or_default()
            })
    }

    pub(crate) fn format_on_save(&self, cx: &App) -> bool {
        self.options.format_on_save.unwrap_or_else(|| {
            cx.try_global::<Settings>()
                .is_some_and(|s| s.format_on_save)
        })
    }

    pub(crate) fn cursor_line(&self, cx: &App) -> bool {
        self.options
            .cursor_line
            .unwrap_or_else(|| cx.try_global::<Settings>().is_none_or(|s| s.cursor_line))
    }

    pub(crate) fn color_columns(&self, cx: &App) -> Vec<usize> {
        match &self.options.color_columns {
            Some(columns) => columns.clone(),
            None => cx
                .try_global::<Settings>()
                .map(|s| s.color_columns.clone())
                .unwrap_or_default(),
        }
    }

    pub(crate) fn indent_guides(&self, cx: &App) -> bool {
        self.options
            .indent_guides
            .unwrap_or_else(|| cx.try_global::<Settings>().is_some_and(|s| s.indent_guides))
    }

    pub(crate) fn whitespace(&self, cx: &App) -> bool {
        self.options
            .whitespace
            .unwrap_or_else(|| cx.try_global::<Settings>().is_some_and(|s| s.whitespace))
    }

    pub(crate) fn git_gutter(&self, cx: &App) -> bool {
        self.options
            .git_gutter
            .unwrap_or_else(|| cx.try_global::<Settings>().is_some_and(|s| s.git_gutter))
    }

    pub(crate) fn sticky_scroll(&self, cx: &App) -> bool {
        self.options
            .sticky_scroll
            .unwrap_or_else(|| cx.try_global::<Settings>().is_some_and(|s| s.sticky_scroll))
    }

    /// Whether code of other languages in the text is read as code of
    /// those languages: the `injections` option.
    pub(crate) fn injections(&self, cx: &App) -> bool {
        self.options
            .injections
            .unwrap_or_else(|| cx.try_global::<Settings>().is_none_or(|s| s.injections))
    }

    /// Have the syntax tree go by the `injections` option as it is now.
    pub(crate) fn sync_injections(&mut self, cx: &App) {
        let injections = self.injections(cx);
        if let Some(syntax) = &mut self.syntax {
            syntax.set_injections(&self.buf, injections);
        }
    }

    pub(crate) fn ligatures(&self, cx: &App) -> bool {
        self.options
            .ligatures
            .unwrap_or_else(|| cx.try_global::<Settings>().is_none_or(|s| s.ligatures))
    }

    pub(crate) fn wrap(&self, cx: &App) -> bool {
        self.options
            .wrap
            .unwrap_or_else(|| cx.try_global::<Settings>().is_some_and(|s| s.wrap))
    }

    pub(crate) fn relative_number(&self, cx: &App) -> bool {
        self.options.relative_number.unwrap_or_else(|| {
            cx.try_global::<Settings>()
                .is_some_and(|s| s.relative_number)
        })
    }

    /// Write the file. Not over a change made on disk since it was read,
    /// unless `force` (`:w!`).
    pub fn save(&mut self, force: bool, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.write(force, true, cx)
    }

    /// Write the file as the text is, with no code actions and no
    /// formatting on save: as a program saves it, not one who typed `:w`,
    /// so that what is being written is not changed under one's eyes. Not
    /// over a change made on disk since it was read.
    pub fn save_as_is(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.write(false, false, cx)
    }

    fn write(&mut self, force: bool, tidy: bool, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let path = self.path.clone().context("No file name")?;
        // Before anything is done to the text for the writing.
        if !force {
            self.check_disk(&path)?;
        }
        // First, so that what they leave is formatted too.
        if tidy {
            for kind in self.code_actions_on_save(cx) {
                self.code_action_now(&kind, cx);
            }
            if self.format_on_save(cx) {
                self.format_now(cx);
            }
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        crate::atomic::write(&path, self.buf.to_disk_string().as_bytes())
            .with_context(|| format!("Cannot write {}", path.display()))?;
        self.buf.mark_saved();
        self.mtime = mtime(&path);
        self.written += 1;
        self.conflict_said = None;
        self.drop_unsaved(cx);
        self.note_base(cx);
        if let Some(dir) = undo_dir(cx) {
            crate::undo_file::write(&dir, &path, &self.buf);
        }
        if let Some(lsp) = &self.lsp {
            lsp.update(cx, |store, cx| store.save(&path, cx));
        }
        cx.emit(EditorEvent::Changed);
        cx.notify();
        Ok(())
    }

    /// An error if the file on disk is not the one read or last written:
    /// changed, made or deleted since by something else.
    fn check_disk(&self, path: &Path) -> anyhow::Result<()> {
        let disk = mtime(path);
        if disk == self.mtime {
            return Ok(());
        }
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        match disk {
            Some(_) => anyhow::bail!(
                "{name} changed on disk since it was read (`:w!` to write over it, `:e!` to take the file's)"
            ),
            None => anyhow::bail!(
                "{name} is gone from disk since it was read (`:w!` to write it again)"
            ),
        }
    }

    /// Pick up a change made on disk, unless there are unsaved edits.
    /// True if there are, and this change has not been told of before:
    /// the workspace says so once.
    pub fn reload_if_changed(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.path.clone() else {
            return false;
        };
        let disk = mtime(&path);
        if disk.is_none() || disk == self.mtime {
            return false;
        }
        if self.buf.is_dirty() {
            // `mtime` stays, so that `:w` does not write over the change.
            let new = self.conflict_said != disk;
            self.conflict_said = disk;
            return new && self.scratch.is_none();
        }
        let _ = self.reload(cx);
        false
    }

    /// Read the file again, dropping unsaved changes (`:e!`). One step
    /// that `u` takes back, changes and all.
    pub fn reload(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let path = self.path.clone().context("No file name")?;
        let disk = mtime(&path);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Cannot read {}", path.display()))?;
        self.mtime = disk;
        self.conflict_said = None;
        self.folds.clear();
        self.hidden = Hidden::default();
        let before = self.buf.edits().len();
        let places: Vec<med_core::Point> = (self.place_anchors.iter())
            .map(|anchor| self.buf.offset_to_point(anchor.offset))
            .collect();
        self.buf.set_text(&text);
        // The text that is not as it was is one stretch, from the first
        // char that differs to the last, however little in it changed.
        // The places in it stay on their lines, which is nearer the
        // truth than its start; those after it go with their text.
        let changed = (self.buf.edits().get(before))
            .map(|edit| edit.start_char..edit.old_end_char)
            .unwrap_or_default();
        let inside: Vec<(usize, med_core::Point)> = (self.place_anchors.iter().zip(places))
            .enumerate()
            .filter(|(_, (anchor, _))| changed.start < anchor.offset && anchor.offset < changed.end)
            .map(|(index, (_, point))| (index, point))
            .collect();
        self.buf.mark_saved();
        self.note_base(cx);
        self.vim.set_cursor(self.vim.cursor, &self.buf);
        self.after_change(cx);
        for (index, point) in inside {
            self.place_anchors[index].offset = self.buf.point_to_offset(point);
        }
        Ok(())
    }

    // ---- unsaved changes kept on disk ----------------------------------

    /// The text is as it is on disk: what changes to it are kept against.
    fn note_base(&mut self, cx: &App) {
        let Some(settings) = cx.try_global::<Settings>() else {
            return;
        };
        let small = self.buf.len_bytes() <= settings.recovery_max_size;
        self.unsaved.base =
            (recovery_dir(cx).is_some() && small).then(|| crate::recovery::id(&self.buf.text()));
    }

    /// After a change: keep the text once it stays as it is for a while,
    /// or take away what was kept once nothing is unsaved.
    fn keep_unsaved(&mut self, cx: &mut Context<Self>) {
        let seen = (self.buf.version(), self.buf.has_changes());
        if self.unsaved.seen == Some(seen) {
            return;
        }
        self.unsaved.seen = Some(seen);
        if !seen.1 {
            self.drop_unsaved(cx);
            return;
        }
        let keeps = self.path.is_some() && self.scratch.is_none() && self.preview.is_none();
        let Some(settings) = cx.try_global::<Settings>().filter(|_| keeps) else {
            return;
        };
        if recovery_dir(cx).is_none() {
            return;
        }
        let delay = settings.recovery_delay;
        // Not known: read with the option off. One too large is said
        // once the text is to be kept, as the keys that change it would
        // take the message away.
        let large = self.buf.len_bytes() > settings.recovery_max_size;
        if self.unsaved.base.is_none() && !large {
            return;
        }
        let now = cx.background_executor().now();
        let since = *self.unsaved.since.get_or_insert(now);
        let left = RECOVERY_MAX_WAIT.saturating_sub(now.saturating_duration_since(since));
        // Changed all along: kept when the wait under way is over.
        if left.is_zero() && self.unsaved.task.is_some() {
            return;
        }
        let wait = delay.min(left);
        self.unsaved.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| this.write_unsaved(cx)).ok();
        }));
    }

    /// Keep the text on disk now, in the background.
    fn write_unsaved(&mut self, cx: &mut Context<Self>) {
        self.unsaved.task = None;
        self.unsaved.since = None;
        let max = cx
            .try_global::<Settings>()
            .map_or(0, |s| s.recovery_max_size);
        if self.buf.len_bytes() > max {
            if !std::mem::replace(&mut self.unsaved.said_too_large, true) {
                let name = self.file_name();
                cx.emit(EditorEvent::Message(format!(
                    "{name} is too large for its unsaved changes to be kept (recovery-max-size)"
                )));
            }
            return;
        }
        let (Some(dir), Some(path), Some(base)) =
            (recovery_dir(cx), self.path.clone(), self.unsaved.base)
        else {
            return;
        };
        if !self.buf.has_changes() {
            return;
        }
        if self.unsaved.other {
            if crate::recovery::path_for(&dir, &path).exists() {
                return;
            }
            self.unsaved.other = false;
        }
        let kept = crate::recovery::Recovery::new(path, base, self.buf.text(), self.vim.cursor);
        self.unsaved.kept = true;
        let keeper = self.unsaved.keeper.clone();
        let at = keeper.now();
        cx.background_spawn(async move { keeper.write(at, &dir, &kept) })
            .detach();
    }

    /// Take away what is kept of the unsaved changes: there are none, or
    /// they are let go.
    pub(crate) fn drop_unsaved(&mut self, cx: &App) {
        self.unsaved.task = None;
        self.unsaved.since = None;
        if !std::mem::take(&mut self.unsaved.kept) {
            return;
        }
        // Wherever they are kept, even with the option turned off since.
        let dir = cx
            .try_global::<Settings>()
            .and_then(|s| s.recovery_dir.clone());
        if let (Some(dir), Some(path)) = (dir, &self.path) {
            self.unsaved.keeper.remove(&dir, path);
        }
    }

    /// Whether this tab took up the unsaved changes a med that stopped
    /// left, or kept its own.
    pub(crate) fn keeps_unsaved(&self) -> bool {
        self.unsaved.kept
    }

    /// The file's name, for a message.
    fn file_name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Take up the unsaved changes that a med which stopped without saying
    /// what to do with them left of this file, just opened. What to say
    /// about them, if anything.
    pub(crate) fn take_up_unsaved(&mut self, cx: &mut Context<Self>) -> Option<String> {
        use crate::recovery::Owner;
        let dir = recovery_dir(cx)?;
        let path = self.path.clone()?;
        let kept = crate::recovery::read(&dir, &path)?;
        let name = self.file_name();
        if let Some(elsewhere) = match crate::recovery::owner(&dir, kept.pid) {
            Owner::Gone => None,
            Owner::This => Some("another window"),
            Owner::Other => Some("another med"),
        } {
            self.unsaved.other = true;
            return Some(format!("{name} has unsaved changes in {elsewhere}"));
        }
        let text = self.buf.text();
        if kept.text == text {
            self.unsaved.keeper.remove(&dir, &path);
            return None;
        }
        let when = crate::recovery::when(kept.written);
        if kept.fits(&text) {
            self.put_back(kept, cx);
            Some(format!(
                "{name}: unsaved changes from {when} are back (`u` for the file as it is on disk)"
            ))
        } else {
            self.unsaved.other = true;
            Some(format!(
                "{name}: unsaved changes from {when} were kept, but the file has changed since (`:recover` to take them, `:recover!` to drop them)"
            ))
        }
    }

    /// `:recover`: put the unsaved changes kept for this file in, whatever
    /// the file is now; with `drop` (`:recover!`), take them away. What
    /// was done.
    pub(crate) fn recover(&mut self, drop: bool, cx: &mut Context<Self>) -> String {
        use crate::recovery::Owner;
        let name = self.file_name();
        let none = format!("nothing was kept for {name}");
        let (Some(dir), Some(path)) = (recovery_dir(cx), self.path.clone()) else {
            return none;
        };
        let Some(kept) = crate::recovery::read(&dir, &path) else {
            return none;
        };
        match crate::recovery::owner(&dir, kept.pid) {
            // This tab's own, the changes it has.
            Owner::This if !self.unsaved.other => return none,
            Owner::This => return format!("{name} has unsaved changes in another window"),
            Owner::Other => return format!("{name} has unsaved changes in another med"),
            Owner::Gone => {}
        }
        if drop {
            self.unsaved.keeper.remove(&dir, &path);
            self.unsaved.other = false;
            return format!("the unsaved changes kept for {name} are dropped");
        }
        let when = crate::recovery::when(kept.written);
        self.put_back(kept, cx);
        format!("{name}: unsaved changes from {when} are back (`u` to undo)")
    }

    /// The kept text in place of the buffer's, as one step `u` takes back;
    /// kept from now on as this tab's.
    fn put_back(&mut self, kept: crate::recovery::Recovery, cx: &mut Context<Self>) {
        self.unsaved.other = false;
        self.unsaved.kept = true;
        self.buf.set_text(&kept.text);
        self.vim
            .set_cursor(kept.cursor.min(self.buf.len_chars()), &self.buf);
        self.after_change(cx);
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if let (Some(lsp), Some(path)) = (&self.lsp, &self.path) {
            lsp.update(cx, |store, cx| store.close(path, cx));
        }
        // Closed with unsaved changes, it was to let them go.
        self.drop_unsaved(cx);
    }

    // ---- places of lists -----------------------------------------------

    /// Keep places of the list `list` that are in this text: for each,
    /// which of the list it is, and its line and column from 0, the
    /// column in UTF-16 units if `utf16` and in chars if not. From now on
    /// they go where their text goes.
    pub fn anchor_places(
        &mut self,
        list: u64,
        places: impl IntoIterator<Item = (usize, usize, usize, bool)>,
    ) {
        for (item, line, col, utf16) in places {
            let point = med_core::Point::new(line, col);
            let offset = match utf16 {
                true => self.buf.utf16_to_offset(point),
                false => self.buf.point_to_offset(point),
            };
            self.place_anchors.push(PlaceAnchor { list, item, offset });
        }
    }

    /// Where the places kept are now, each with its line and its column
    /// in chars, from 0.
    pub fn place_anchors(&self) -> impl Iterator<Item = (PlaceAnchor, usize, usize)> + '_ {
        self.place_anchors.iter().map(|anchor| {
            let point = self.buf.offset_to_point(anchor.offset);
            (*anchor, point.row, point.col)
        })
    }

    /// Where the place `item` of the list `list` is now, if it is kept.
    pub fn place_anchor(&self, list: u64, item: usize) -> Option<usize> {
        let found = (self.place_anchors.iter())
            .find(|anchor| anchor.list == list && anchor.item == item)?;
        Some(found.offset.min(self.buf.max_offset()))
    }

    /// Let go of the places of `lists`, which are no more.
    pub fn drop_place_anchors(&mut self, lists: &[u64]) {
        self.place_anchors
            .retain(|anchor| !lists.contains(&anchor.list));
    }

    // ---- positions -----------------------------------------------------

    fn lsp_position(&self, offset: usize) -> lsp::Position {
        let point = self.buf.offset_to_utf16(offset);
        lsp::Position::new(point.row as u32, point.col as u32)
    }

    fn offset_from_lsp(&self, position: lsp::Position) -> usize {
        self.buf.utf16_to_offset(med_core::Point::new(
            position.line as usize,
            position.character as usize,
        ))
    }

    /// Move the cursor to an LSP position and center it.
    pub fn goto_position(&mut self, position: lsp::Position, cx: &mut Context<Self>) {
        let offset = self.offset_from_lsp(position);
        self.goto_offset(offset, cx);
    }

    /// Move the cursor to a 0-based line and char column and center it.
    pub fn goto_line_col(&mut self, line: usize, col: usize, cx: &mut Context<Self>) {
        let offset = self.buf.point_to_offset(med_core::Point::new(line, col));
        self.goto_offset(offset, cx);
    }

    pub fn goto_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.vim.set_cursor(offset, &self.buf);
        self.center_cursor();
        self.report_pending(cx);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn center_cursor(&mut self) {
        let half = self.visible_lines.max(20) / 2;
        if self.by_rows() {
            self.set_top(self.rows_back(self.place_of(self.vim.cursor), half));
            return;
        }
        let line = self.buf.line_of(self.vim.cursor);
        self.scroll_top = line.saturating_sub(half) as f32;
    }

    // ---- git gutter ----------------------------------------------------

    /// Read again what the file is at HEAD, which a commit, a checkout or
    /// a pull may have changed. The marks stay as they are until it is.
    pub fn reread_git_base(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.git_base, GitBase::Unread) {
            self.git_base = GitBase::Unread;
            cx.notify();
        }
    }

    /// Work out which lines are not as at HEAD, once the text has been
    /// still a moment, if that is not known for this version of it.
    /// Drawing asks.
    pub fn request_git_diff(&mut self, cx: &mut Context<Self>) {
        let file = self.scratch.is_none() && self.preview.is_none();
        let Some(path) = self.path.clone().filter(|_| file && self.git_gutter(cx)) else {
            return;
        };
        let base = match &self.git_base {
            GitBase::Unread => {
                let task = cx.spawn(async move |this, cx| {
                    let base = cx
                        .background_executor()
                        .spawn(async move { med_git::committed_text(&path) })
                        .await;
                    this.update(cx, |this, cx| this.set_git_base(base.as_deref(), cx))
                        .ok();
                });
                self.git_base = GitBase::Reading { _task: task };
                return;
            }
            GitBase::Reading { .. } => return,
            GitBase::Missing => return,
            GitBase::Text(base) => base.clone(),
        };
        if self.git_diff_task.is_some() || self.git_diffed == Some(self.buf.version()) {
            return;
        }
        self.git_diffed = Some(self.buf.version());
        self.git_diff_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let Ok((version, rope)) =
                this.update(cx, |this, _| (this.buf.version(), this.buf.rope().clone()))
            else {
                return;
            };
            let hunks = cx
                .background_executor()
                .spawn(async move {
                    // A file so changed that the diff takes long is marked
                    // more roughly.
                    let deadline = Instant::now() + Duration::from_millis(200);
                    med_git::line_hunks(&base, &rope.to_string(), Some(deadline))
                })
                .await;
            this.update(cx, |this, cx| {
                this.git_diff_task = None;
                if this.buf.version() == version {
                    this.git_hunks = hunks;
                    this.git_diffed = Some(version);
                } else {
                    // Typed in meanwhile: again, for the text as it is now.
                    this.git_diffed = None;
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Take what the file is at HEAD (`None`: nothing to compare with),
    /// and mark the lines again by it.
    pub(crate) fn set_git_base(&mut self, base: Option<&str>, cx: &mut Context<Self>) {
        self.git_base = match base {
            Some(text) => GitBase::Text(text.into()),
            None => GitBase::Missing,
        };
        if base.is_none() {
            self.git_hunks.clear();
        }
        self.git_diffed = None;
        self.git_diff_task = None;
        cx.notify();
    }

    /// Go to the first line of the next change from HEAD, or the
    /// previous, around the ends of the file; there, to its first
    /// character that is not a blank. Says which of how many it is.
    fn jump_to_hunk(&mut self, forward: bool, cx: &mut Context<Self>) {
        let hunks: &[Hunk] = match self.git_gutter(cx) {
            true => &self.git_hunks,
            false => &[],
        };
        let line = self.buf.line_of(self.vim.cursor);
        let index = if forward {
            hunks
                .iter()
                .position(|h| h.lines.start > line)
                .or((!hunks.is_empty()).then_some(0))
        } else {
            hunks
                .iter()
                .rposition(|h| h.lines.start < line)
                .or(hunks.len().checked_sub(1))
        };
        let Some(index) = index else {
            cx.emit(EditorEvent::Message("No changes from HEAD".into()));
            return;
        };
        // Lines taken out after the last are marked on the last.
        let to = hunks[index].lines.start.min(self.buf.last_line());
        let count = hunks.len();
        let indent = self
            .buf
            .line_string(to)
            .chars()
            .take_while(|c| c.is_whitespace() && *c != '\n')
            .count();
        let offset = self.offset_at_place(to, indent);
        self.vim.set_cursor(offset, &self.buf);
        let message = format!("Change {} of {count}", index + 1);
        cx.emit(EditorEvent::Message(message));
        cx.notify();
    }

    /// The lines changed from HEAD as last worked out, for programs and
    /// tests.
    pub fn git_hunks(&self) -> &[Hunk] {
        &self.git_hunks
    }

    /// Work out the changes from HEAD here and now if the text changed
    /// since they last were: for what is asked of them by name, which
    /// must not be of the text as it was a moment ago.
    pub(crate) fn git_hunks_now(&mut self, cx: &mut Context<Self>) {
        if !self.git_gutter(cx) || self.git_diffed == Some(self.buf.version()) {
            return;
        }
        let GitBase::Text(base) = &self.git_base else {
            return;
        };
        let deadline = Instant::now() + Duration::from_millis(200);
        let text = self.buf.rope().to_string();
        self.git_hunks = med_git::line_hunks(base, &text, Some(deadline));
        self.git_diffed = Some(self.buf.version());
        // One under way would only come to the same.
        self.git_diff_task = None;
        cx.notify();
    }

    /// The change from HEAD that a line is marked for: one it is among
    /// the lines of, or else lines taken out just above or below it.
    pub(crate) fn git_hunk_at(&self, line: usize, cx: &App) -> Option<&Hunk> {
        let hunks = match self.git_gutter(cx) {
            true => &self.git_hunks[..],
            false => &[],
        };
        let deleted = |at: usize| {
            hunks
                .iter()
                .find(|h| h.kind == HunkKind::Deleted && h.lines.start == at)
        };
        hunks
            .iter()
            .find(|h| h.lines.contains(&line))
            .or_else(|| deleted(line))
            .or_else(|| deleted(line + 1))
    }

    /// The lines a change from HEAD took the place of, as they were.
    pub(crate) fn git_old_lines(&self, hunk: &Hunk) -> Vec<String> {
        let GitBase::Text(base) = &self.git_base else {
            return Vec::new();
        };
        base.lines()
            .skip(hunk.old.start)
            .take(hunk.old.len())
            .map(str::to_string)
            .collect()
    }

    /// Put the lines of the change at `line` back as they are at HEAD, in
    /// one step to undo. Whether there was one.
    pub(crate) fn revert_git_hunk(&mut self, line: usize, cx: &mut Context<Self>) -> bool {
        self.git_hunks_now(cx);
        let Some(hunk) = self.git_hunk_at(line, cx).cloned() else {
            return false;
        };
        let old = self.git_old_lines(&hunk);
        // Every line, the last too, ends with a newline in the buffer.
        let at = |line: usize| match line < self.buf.line_count() {
            true => self.buf.line_start(line),
            false => self.buf.len_chars(),
        };
        let range = at(hunk.lines.start)..at(hunk.lines.end);
        let mut text: String = old.iter().map(|line| format!("{line}\n")).collect();
        if text.is_empty() && range.start == 0 && range.end == self.buf.len_chars() {
            text.push('\n');
        }
        self.replace_range(range, &text, cx);
        true
    }

    // ---- inlay hints ---------------------------------------------------

    pub(crate) fn inlay_hints_on(&self, cx: &App) -> bool {
        self.options
            .inlay_hints
            .unwrap_or_else(|| cx.try_global::<Settings>().is_some_and(|s| s.inlay_hints))
    }

    pub(crate) fn code_lens_on(&self, cx: &App) -> bool {
        self.options
            .code_lens
            .unwrap_or_else(|| cx.try_global::<Settings>().is_some_and(|s| s.code_lens))
    }

    /// Ask the servers for the lenses of the file, once the text has been
    /// still a moment, if they are not known for this version of it and
    /// are to be shown. Drawing asks; so can whatever has an editor that
    /// is not drawn.
    pub fn request_lenses(&mut self, cx: &mut Context<Self>) {
        if !self.code_lens_on(cx) {
            return;
        }
        let version = self.buf.version();
        if self.lenses_task.is_some() || self.lenses_asked == Some(version) || self.lsp.is_none() {
            return;
        }
        self.lenses_asked = Some(version);
        self.lenses_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LENS_DELAY).await;
            let request = this.update(cx, |this, cx| {
                let (lsp, path) = (this.lsp.as_ref()?, this.path.as_ref()?);
                if this.buf.version() != version {
                    return None;
                }
                lsp.read(cx).code_lenses(path)
            });
            let lenses = match request.ok().flatten() {
                Some(request) => Some(request.await),
                None => None,
            };
            this.update(cx, |this, cx| {
                this.lenses_task = None;
                match lenses {
                    Some(lenses) if this.buf.version() == version => {
                        this.set_lenses(lenses.iter().map(|(_, lens)| lens));
                        cx.notify();
                    }
                    // The text changed under them, or there is no server
                    // to ask yet: ask again later.
                    _ => this.lenses_asked = None,
                }
            })
            .ok();
        }));
    }

    /// Keep what `lenses`, in the order of their lines, are called, to
    /// show after the lines they are at: those of a line together.
    pub(crate) fn set_lenses<'a>(&mut self, lenses: impl Iterator<Item = &'a lsp::CodeLens>) {
        let lines = self.buf.line_count();
        let mut shown: Vec<(usize, String)> = Vec::new();
        for lens in lenses {
            let line = lens.range.start.line as usize;
            let title = lens.command.as_ref().map(|command| command.title.trim());
            let Some(title) = title.filter(|title| !title.is_empty() && line < lines) else {
                continue;
            };
            let title: String = title.chars().filter(|c| !c.is_control()).collect();
            let start = self.buf.line_start(line);
            match shown.last_mut() {
                Some((at, titles)) if *at == start => {
                    titles.push_str(" | ");
                    titles.push_str(&title);
                }
                _ => shown.push((start, format!("{LENS_GAP}{title}"))),
            }
        }
        for (_, titles) in &mut shown {
            if let Some((cut, _)) = titles.char_indices().nth(LENS_CHARS) {
                titles.truncate(cut);
                titles.push('…');
            }
        }
        self.lenses = shown;
    }

    /// The lenses shown, each as the line it is after and what it says.
    pub fn lens_texts(&self) -> Vec<(usize, String)> {
        let line = |&(at, ref titles): &(usize, String)| {
            (self.buf.line_of(at), titles.trim_start().to_string())
        };
        self.lenses.iter().map(line).collect()
    }

    /// What is drawn after `line` of its lenses.
    pub(crate) fn lens_after(&self, line: usize) -> Option<&str> {
        if !self.show_lenses {
            return None;
        }
        let (from, until) = (self.buf.line_start(line), self.buf.line_end(line));
        let at = self.lenses.partition_point(|(start, _)| *start < from);
        let (start, titles) = self.lenses.get(at)?;
        (*start <= until).then_some(titles.as_str())
    }

    /// Ask the server what it says inline, once the text has been still a
    /// moment, if it is not known for this version of it. Drawing asks;
    /// so can whatever has an editor that is not drawn.
    pub fn request_hints(&mut self, cx: &mut Context<Self>) {
        // Off, they are not drawn nor asked for, but kept for when it is on.
        if !self.inlay_hints_on(cx) {
            return;
        }
        let version = self.buf.version();
        if self.hints_task.is_some() || self.hints_asked == Some(version) || self.lsp.is_none() {
            return;
        }
        self.hints_asked = Some(version);
        self.hints_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let request = this.update(cx, |this, cx| {
                let (lsp, path) = (this.lsp.as_ref()?, this.path.as_ref()?);
                if this.buf.version() != version {
                    return None;
                }
                let end = this.lsp_position(this.buf.max_offset());
                let range = lsp::Range::new(lsp::Position::new(0, 0), end);
                lsp.read(cx).inlay_hints(path, range)
            });
            let hints = match request.ok().flatten() {
                Some(request) => request.await.ok().flatten(),
                None => None,
            };
            this.update(cx, |this, cx| {
                this.hints_task = None;
                match hints {
                    Some(hints) => {
                        if this.apply_inlay_hints(version, &hints) {
                            cx.notify();
                        }
                    }
                    // No server to ask yet, or no answer: ask again later.
                    None => this.hints_asked = None,
                }
            })
            .ok();
        }));
    }

    /// Take the hints a server gave for `version` of the text, unless the
    /// text has changed since: theirs would be in the wrong places.
    pub(crate) fn apply_inlay_hints(&mut self, version: u64, hints: &[lsp::InlayHint]) -> bool {
        if self.buf.version() != version {
            return false;
        }
        let mut hints: Vec<InlayHint> = hints
            .iter()
            .map(|hint| InlayHint {
                offset: self.offset_from_lsp(hint.position),
                text: hint_text(hint),
                said: Some(Box::new(hint.clone())),
            })
            .filter(|hint| !hint.text.is_empty())
            .collect();
        hints.sort_by_key(|hint| hint.offset);
        self.inlay_hints = hints;
        self.hints_of = Some(version);
        true
    }

    /// Use the hint nearest the cursor on its line: see [`HintUse`]. What
    /// that needs of the hint is asked of its server if it came without.
    fn use_hint(&mut self, to: HintUse, cx: &mut Context<Self>) {
        if !self.inlay_hints_on(cx) {
            cx.emit(EditorEvent::Message("The hints are not shown".into()));
            return;
        }
        let cursor = self.vim.cursor;
        let line = self.buf.line_of(cursor);
        let (from, until) = (self.buf.line_start(line), self.buf.line_end(line));
        let on_line = self
            .inlay_hints
            .iter()
            .filter(|hint| (from..=until).contains(&hint.offset));
        let nearest = on_line.min_by_key(|hint| hint.offset.abs_diff(cursor));
        let Some(hint) = nearest.and_then(|hint| hint.said.as_deref()).cloned() else {
            cx.emit(EditorEvent::Message("No hint on this line".into()));
            return;
        };
        // What it says is of the text as it was when it was given.
        let version = self.buf.version();
        if self.hints_of != Some(version) {
            let stale = "The hints are of the text as it was: try again in a moment";
            cx.emit(EditorEvent::Message(stale.into()));
            return;
        }
        let resolve = match (&self.lsp, &self.path) {
            (Some(lsp), Some(path)) if !to.has(&hint) => {
                lsp.read(cx).resolve_inlay_hint(path, hint.clone())
            }
            _ => None,
        };
        let Some(resolve) = resolve else {
            self.finish_hint(hint, to, cx);
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            // A server that fails to say more has said all there is.
            let whole = resolve.await.unwrap_or(hint);
            this.update(cx, |this, cx| {
                if this.buf.version() == version {
                    this.finish_hint(whole, to, cx);
                }
            })
            .ok();
        }));
    }

    fn finish_hint(&mut self, hint: lsp::InlayHint, to: HintUse, cx: &mut Context<Self>) {
        match to {
            HintUse::Insert => {
                let edits = hint.text_edits.unwrap_or_default();
                if self.apply_text_edits(&edits, cx) == 0 {
                    let none = "The hint has nothing to write into the text";
                    cx.emit(EditorEvent::Message(none.into()));
                }
            }
            HintUse::Goto => {
                let parts = match hint.label {
                    lsp::InlayHintLabel::LabelParts(parts) => parts,
                    lsp::InlayHintLabel::String(_) => Vec::new(),
                };
                let places: Vec<Place> = parts
                    .into_iter()
                    .filter_map(|part| {
                        let label = part.value.trim().to_string();
                        Some(Place {
                            location: part.location?,
                            label: (!label.is_empty()).then_some(label),
                        })
                    })
                    .collect();
                if places.is_empty() {
                    cx.emit(EditorEvent::Message("The hint names no place".into()));
                    return;
                }
                cx.emit(EditorEvent::Locations {
                    what: "places the hint names",
                    keep: false,
                    places,
                });
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn set_inlay_hints(&mut self, hints: &[(usize, &str)]) {
        self.inlay_hints = hints
            .iter()
            .map(|&(offset, text)| InlayHint {
                offset,
                text: text.to_string(),
                said: None,
            })
            .collect();
        self.hints_asked = Some(self.buf.version());
    }

    pub fn inlay_hint_texts(&self) -> Vec<String> {
        self.inlay_hints
            .iter()
            .map(|hint| hint.text.clone())
            .collect()
    }

    // ---- the colors written in the text ---------------------------------

    pub(crate) fn document_colors_on(&self, cx: &App) -> bool {
        self.options.document_colors.unwrap_or_else(|| {
            cx.try_global::<Settings>()
                .is_none_or(|s| s.document_colors)
        })
    }

    /// Ask the server for the colors written in the text, once the text
    /// has been still a moment, if they are not known for this version of
    /// it and a server finds any. Drawing asks.
    pub fn request_colors(&mut self, cx: &mut Context<Self>) {
        if !self.document_colors_on(cx) {
            self.doc_colors.clear();
            self.colors_asked = None;
            return;
        }
        let version = self.buf.version();
        if self.colors_task.is_some() || self.colors_asked == Some(version) {
            return;
        }
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        if !lsp.read(cx).finds_colors(path) {
            return;
        }
        self.colors_asked = Some(version);
        self.colors_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COLORS_DELAY).await;
            let request = this.update(cx, |this, cx| {
                let (lsp, path) = (this.lsp.as_ref()?, this.path.as_ref()?);
                if this.buf.version() != version {
                    return None;
                }
                lsp.read(cx).document_colors(path)
            });
            let colors = match request.ok().flatten() {
                Some(request) => request.await.ok(),
                None => None,
            };
            this.update(cx, |this, cx| {
                this.colors_task = None;
                match colors {
                    Some(colors) if this.buf.version() == version => {
                        this.doc_colors = colors
                            .iter()
                            .map(|found| {
                                let (start, end) = (found.range.start, found.range.end);
                                let range = this.offset_from_lsp(start)..this.offset_from_lsp(end);
                                (range, found.color)
                            })
                            .filter(|(range, _)| range.start < range.end)
                            .collect();
                        cx.notify();
                    }
                    // The text changed under them: ask again later.
                    _ => this.colors_asked = None,
                }
            })
            .ok();
        }));
    }

    /// The colors a server found in the text: what each is written as,
    /// and how much of red, green and blue it has, and how solid it is,
    /// each out of 255.
    pub fn color_texts(&self) -> Vec<(String, [u8; 4])> {
        let part = |amount: f32| (amount.clamp(0., 1.) * 255.).round() as u8;
        self.doc_colors
            .iter()
            .map(|(range, color)| {
                let parts = [color.red, color.green, color.blue, color.alpha].map(part);
                (self.buf.slice_string(range.clone()), parts)
            })
            .collect()
    }

    // ---- what the server says can be folded ---------------------------------

    /// Ask the server what can be folded of the text, once the text has
    /// been still a moment, if that is not known for this version of it.
    /// Only for a file with no syntax tree, which says it better and at
    /// once. Drawing asks.
    pub fn request_folds(&mut self, cx: &mut Context<Self>) {
        let version = self.buf.version();
        if self.syntax.is_some() || self.folds_task.is_some() || self.folds_asked == Some(version) {
            return;
        }
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        if !lsp.read(cx).folds(path) {
            return;
        }
        self.folds_asked = Some(version);
        self.folds_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COLORS_DELAY).await;
            let request = this.update(cx, |this, cx| {
                let (lsp, path) = (this.lsp.as_ref()?, this.path.as_ref()?);
                if this.buf.version() != version {
                    return None;
                }
                lsp.read(cx).folding_ranges(path)
            });
            let found = match request.ok().flatten() {
                Some(request) => request.await.ok(),
                None => None,
            };
            this.update(cx, |this, _| {
                this.folds_task = None;
                match found {
                    Some(found) if this.buf.version() == version => {
                        let last = this.buf.last_line();
                        let mut folds: Vec<(usize, usize)> = found
                            .iter()
                            .map(|&(first, end)| (first as usize, (end as usize).min(last)))
                            .filter(|(first, end)| first < end)
                            .collect();
                        folds.sort();
                        folds.dedup();
                        this.server_folds = Some((version, folds));
                    }
                    _ => this.folds_asked = None,
                }
            })
            .ok();
        }));
    }

    // ---- parts of the text that follow the one typed in --------------------

    pub(crate) fn linked_editing_on(&self, cx: &App) -> bool {
        self.options.linked_editing.unwrap_or_else(|| {
            cx.try_global::<Settings>()
                .is_some_and(|s| s.linked_editing)
        })
    }

    /// While text is typed: ask the server which other parts of the text
    /// are to be the same as the one the cursor is in, unless that is
    /// known. They are forgotten once the cursor leaves it, or typing
    /// ends. Drawing asks.
    pub fn request_linked(&mut self, cx: &mut Context<Self>) {
        if self.vim.mode != Mode::Insert || !self.linked_editing_on(cx) {
            self.linked = None;
            self.linked_asked = None;
            self.linked_task = None;
            return;
        }
        let cursor = self.vim.cursor;
        if let Some(linked) = &self.linked {
            let typed = &linked.ranges[0];
            if typed.start <= cursor && cursor <= typed.end {
                return;
            }
            self.linked = None;
        }
        let key = (self.buf.version(), cursor);
        if self.linked_asked == Some(key) {
            return;
        }
        self.linked_asked = Some(key);
        self.linked_task = None;
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(cursor);
        let Some(request) = lsp.read(cx).linked_editing_ranges(path, position) else {
            return;
        };
        self.linked_task = Some(cx.spawn(async move |this, cx| {
            let Ok(Some(found)) = request.await else {
                return;
            };
            this.update(cx, |this, _| {
                if (this.buf.version(), this.vim.cursor) != key || this.vim.mode != Mode::Insert {
                    return;
                }
                let mut ranges: Vec<Range<usize>> = found
                    .ranges
                    .iter()
                    .map(|range| this.offset_from_lsp(range.start)..this.offset_from_lsp(range.end))
                    .collect();
                let typed = ranges
                    .iter()
                    .position(|range| range.start <= cursor && cursor <= range.end);
                let Some(typed) = typed.filter(|_| ranges.len() > 1) else {
                    return;
                };
                ranges.swap(0, typed);
                // All of the text is to be like it, not a part.
                let pattern = found
                    .word_pattern
                    .and_then(|pattern| regex::Regex::new(&format!("^(?:{pattern})$")).ok());
                this.linked = Some(Linked { ranges, pattern });
            })
            .ok();
        }));
    }

    /// The text of the parts that follow the one typed in, that one
    /// first: for tests.
    pub fn linked_texts(&self) -> Option<Vec<String>> {
        let linked = self.linked.as_ref()?;
        Some(
            linked
                .ranges
                .iter()
                .map(|range| self.buf.slice_string(range.clone()))
                .collect(),
        )
    }

    /// Make the parts that follow the one typed in have its text, if they
    /// do not. Whether there was anything to do. Once the text typed is
    /// no longer what such a part can hold, as with a space in the name
    /// of a tag, they follow no more.
    fn mirror_linked(&mut self) -> bool {
        let Some(linked) = &self.linked else {
            return false;
        };
        let len = self.buf.len_chars();
        if linked.ranges.iter().any(|range| range.end > len) {
            self.linked = None;
            return false;
        }
        let text = self.buf.slice_string(linked.ranges[0].clone());
        let fits = match &linked.pattern {
            Some(pattern) => pattern.is_match(&text),
            None => !text.chars().any(char::is_whitespace),
        };
        if !fits {
            self.linked = None;
            return false;
        }
        let mut stale: Vec<Range<usize>> = linked.ranges[1..]
            .iter()
            .filter(|range| self.buf.slice_string((*range).clone()) != text)
            .cloned()
            .collect();
        if stale.is_empty() {
            return false;
        }
        // The last first, for the ones before to stay where they are.
        stale.sort_by_key(|range| std::cmp::Reverse(range.start));
        let len = text.chars().count() as isize;
        for range in stale {
            if range.end <= self.vim.cursor {
                let cursor = self.vim.cursor as isize + len - range.len() as isize;
                self.vim.cursor = cursor.max(0) as usize;
            }
            self.buf.edit(range, &text);
        }
        true
    }

    // ---- what was just typed, set right by the server ----------------------

    pub(crate) fn format_on_type_on(&self, cx: &App) -> bool {
        self.options.format_on_type.unwrap_or_else(|| {
            cx.try_global::<Settings>()
                .is_some_and(|s| s.format_on_type)
        })
    }

    /// After `c` was typed: have the server that asked to be asked after
    /// it set the text right, as the indent of the line after a `}`.
    /// Its edits are made only if nothing more was typed meanwhile.
    fn format_typed(&mut self, c: char, cx: &mut Context<Self>) {
        if self.vim.mode != Mode::Insert || !self.format_on_type_on(cx) {
            return;
        }
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let lsp = lsp.read(cx);
        if !lsp.formats_after(path, c) {
            return;
        }
        let position = self.lsp_position(self.vim.cursor);
        let (width, spaces) = (self.tab_width(cx) as u32, self.vim_lang.expand_tab);
        let Some(request) = lsp.on_type_formatting(path, position, c, width, spaces) else {
            return;
        };
        let version = self.buf.version();
        self.typed_task = Some(cx.spawn(async move |this, cx| {
            let edits = request.await.ok().flatten().unwrap_or_default();
            this.update(cx, |this, cx| {
                let same = this.buf.version() == version && this.vim.mode == Mode::Insert;
                if same && !edits.is_empty() {
                    this.apply_text_edits(&edits, cx);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    // ---- the tokens the language server tells apart ----------------------

    pub(crate) fn semantic_tokens_on(&self, cx: &App) -> bool {
        self.options.semantic_tokens.unwrap_or_else(|| {
            cx.try_global::<Settings>()
                .is_none_or(|s| s.semantic_tokens)
        })
    }

    /// Ask the server what each token of the text is, once the text has
    /// been still a moment, if it is not known for this version of it:
    /// only what changed, when the server can say so.
    pub fn request_tokens(&mut self, cx: &mut Context<Self>) {
        if !self.semantic_tokens_on(cx) {
            self.semantic_spans.clear();
            return;
        }
        let version = self.buf.version();
        // Those of a part are asked for again once the screen shows
        // lines outside it.
        if let Some((of, first, last)) = self.tokens_part
            && of == version
            && self.tokens_asked == Some(version)
        {
            let (top, bottom) = self.visible_lines();
            if top < first || bottom > last {
                self.tokens_asked = None;
            }
        }
        if self.tokens_task.is_some() || self.tokens_asked == Some(version) || self.lsp.is_none() {
            return;
        }
        self.tokens_asked = Some(version);
        self.tokens_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let mut lines = (0, 0);
            let request = this.update(cx, |this, cx| {
                if this.buf.version() != version {
                    return None;
                }
                let (lsp, path) = (this.lsp.as_ref()?, this.path.as_ref()?);
                let previous = this
                    .semantic_result
                    .as_ref()
                    .map(|(server, id)| (&**server, id.as_str()));
                // The part a server would be asked about, if it is asked
                // about a part: the whole of a file that is not long.
                let last_line = this.buf.last_line();
                let all = this.buf.line_count() <= TOKENS_PART_LINES;
                lines = match all {
                    true => (0, last_line),
                    false => {
                        let (top, bottom) = this.visible_lines();
                        let screen = bottom - top + 1;
                        (top.saturating_sub(screen), (bottom + screen).min(last_line))
                    }
                };
                let end = match lines.1 < last_line {
                    true => lsp::Position::new(lines.1 as u32 + 1, 0),
                    false => this.lsp_position(this.buf.max_offset()),
                };
                let part = lsp::Range::new(lsp::Position::new(lines.0 as u32, 0), end);
                lsp.read(cx).semantic_tokens(path, previous, part, all)
            });
            // Changed meanwhile, or no server to ask yet: later, still
            // only what changed since the last answer.
            let Some(request) = request.ok().flatten() else {
                this.update(cx, |this, _| {
                    this.tokens_task = None;
                    this.tokens_asked = None;
                })
                .ok();
                return;
            };
            let answer = request.await.ok();
            this.update(cx, |this, cx| {
                this.tokens_task = None;
                match answer {
                    Some(answer) => {
                        let part = matches!(answer.tokens, SemanticTokens::Part { .. });
                        this.tokens_part = part.then_some((version, lines.0, lines.1));
                        if this.take_tokens(version, answer) {
                            cx.notify();
                        }
                    }
                    // No answer: all of them, later.
                    None => {
                        this.semantic_result = None;
                        this.tokens_asked = None;
                    }
                }
            })
            .ok();
        }));
    }

    /// Take a server's answer about the tokens of `version` of the text.
    /// What it sent is kept whatever the text is now, as what it says
    /// next is of that; where the tokens are is only worked out if the
    /// text is still that version.
    pub(crate) fn take_tokens(&mut self, version: u64, answer: SemanticAnswer) -> bool {
        let SemanticAnswer {
            server,
            legend,
            tokens,
        } = answer;
        let result_id = match tokens {
            SemanticTokens::All { result_id, data } => {
                self.semantic_data = data;
                result_id
            }
            SemanticTokens::Changes { result_id, edits } => {
                crate::lsp::apply_token_edits(&mut self.semantic_data, &edits);
                result_id
            }
            // Of a part there is no saying later what changed.
            SemanticTokens::Part { data } => {
                self.semantic_data = data;
                None
            }
            SemanticTokens::None => {
                self.semantic_result = None;
                self.tokens_asked = None;
                return false;
            }
        };
        self.semantic_result = result_id.map(|id| (server, id));
        if self.buf.version() != version {
            return false;
        }
        let tokens = crate::lsp::decode_tokens(&self.semantic_data);
        self.semantic_spans = tokens
            .iter()
            .filter_map(|token| {
                let name = crate::lsp::token_highlight(&legend, token)?;
                let at = |character| lsp::Position {
                    line: token.line,
                    character,
                };
                let start = self.offset_from_lsp(at(token.start));
                let end = self.offset_from_lsp(at(token.start + token.length));
                (start < end).then_some((start..end, name))
            })
            .collect();
        true
    }

    /// The tokens the server told apart, each as its text and the
    /// highlight it is drawn as.
    pub fn semantic_token_texts(&self) -> Vec<(String, &'static str)> {
        self.semantic_spans
            .iter()
            .map(|(range, name)| (self.buf.slice_string(range.clone()), *name))
            .collect()
    }

    // ---- the places of the name under the cursor -------------------------

    /// Ask the server where else the name under the cursor is, once the
    /// cursor has been still a moment, unless that is known. What was
    /// found goes as soon as the text changes or the cursor leaves it.
    pub fn request_highlights(&mut self, cx: &mut Context<Self>) {
        let key = (self.buf.version(), self.vim.cursor);
        if self.highlights_asked == Some(key) {
            return;
        }
        let cursor = self.vim.cursor;
        let same_text = self.highlights_asked.map(|(version, _)| version) == Some(key.0);
        let on_one = self
            .doc_highlights
            .iter()
            .any(|(range, _)| range.contains(&cursor));
        if !(same_text && on_one) {
            self.doc_highlights.clear();
        }
        self.highlights_asked = Some(key);
        self.highlights_task = None;
        if self.lsp.is_none() || self.path.is_none() || self.vim.mode.is_insert() {
            return;
        }
        self.highlights_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let request = this.update(cx, |this, cx| {
                if (this.buf.version(), this.vim.cursor) != key {
                    return None;
                }
                let (lsp, path) = (this.lsp.as_ref()?, this.path.as_ref()?);
                lsp.read(cx)
                    .document_highlight(path, this.lsp_position(key.1))
            });
            let Some(request) = request.ok().flatten() else {
                return;
            };
            let found = request.await.ok().flatten().unwrap_or_default();
            this.update(cx, |this, cx| {
                if this.apply_document_highlights(key, &found) {
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Take the places a server gave for the cursor at `key.1` in version
    /// `key.0` of the text, unless either has changed since.
    pub(crate) fn apply_document_highlights(
        &mut self,
        key: (u64, usize),
        found: &[lsp::DocumentHighlight],
    ) -> bool {
        if (self.buf.version(), self.vim.cursor) != key {
            return false;
        }
        self.doc_highlights = found
            .iter()
            .map(|highlight| {
                let start = self.offset_from_lsp(highlight.range.start);
                let end = self.offset_from_lsp(highlight.range.end);
                let write = highlight.kind == Some(lsp::DocumentHighlightKind::WRITE);
                (start..end, write)
            })
            .filter(|(range, _)| range.start < range.end)
            .collect();
        true
    }

    /// The places of the name under the cursor that are marked, and
    /// whether each is written there.
    pub fn document_highlights(&self) -> &[(Range<usize>, bool)] {
        &self.doc_highlights
    }

    /// The hints drawn between `from` and `to`, both offsets of one line.
    fn hints_between(&self, from: usize, to: usize) -> &[InlayHint] {
        if !self.show_hints {
            return &[];
        }
        let start = self.inlay_hints.partition_point(|hint| hint.offset < from);
        let end = self.inlay_hints.partition_point(|hint| hint.offset <= to);
        &self.inlay_hints[start..end.max(start)]
    }

    /// A line as it is drawn: its tabs laid out, and the hints in it. The
    /// offsets of each char in that, and how many bytes of hints are
    /// before each.
    fn display_line(&self, line: usize) -> (String, Vec<u32>, Vec<u32>) {
        let (mut display, mut offsets) =
            expand_tabs(&self.buf.line_string(line), self.vim_lang.tab_width);
        let ls = self.buf.line_start(line);
        let hints: Vec<(usize, &str)> = self
            .hints_between(ls, ls + offsets.len() - 1)
            .iter()
            .map(|hint| (hint.offset - ls, hint.text.as_str()))
            .collect();
        let hint_bytes = insert_texts(&mut display, &mut offsets, &hints);
        (display, offsets, hint_bytes)
    }

    fn set_diagnostics(&mut self, diagnostics: &[lsp::Diagnostic]) {
        self.diagnostics = diagnostics
            .iter()
            .map(|d| Diag {
                start: self.offset_from_lsp(d.range.start),
                end: self.offset_from_lsp(d.range.end),
                severity: match d.severity {
                    Some(lsp::DiagnosticSeverity::ERROR) | None => 1,
                    Some(lsp::DiagnosticSeverity::WARNING) => 2,
                    Some(lsp::DiagnosticSeverity::INFORMATION) => 3,
                    _ => 4,
                },
                message: d.message.clone(),
                source: d.source.clone(),
                code: d.code.as_ref().map(|code| match code {
                    lsp::NumberOrString::Number(number) => number.to_string(),
                    lsp::NumberOrString::String(name) => name.clone(),
                }),
                href: d
                    .code_description
                    .as_ref()
                    .map(|description| description.href.as_str().to_string()),
                unnecessary: tagged(d, lsp::DiagnosticTag::UNNECESSARY),
                deprecated: tagged(d, lsp::DiagnosticTag::DEPRECATED),
                related: d
                    .related_information
                    .iter()
                    .flatten()
                    .map(|related| Related {
                        location: related.location.clone(),
                        message: related.message.clone(),
                    })
                    .collect(),
            })
            .collect();
        self.diagnostics.sort_by_key(|d| d.start);
    }

    // ---- vim plumbing --------------------------------------------------

    fn with_vim<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Vim, &mut Ctx<'_>) -> R,
    ) -> R {
        let viewport = self.viewport(cx);
        self.sync_injections(cx);
        self.vim_lang.tab_width = self.tab_width(cx);
        self.vim_lang.text_width = self.options.text_width.unwrap_or_else(|| {
            cx.try_global::<Settings>()
                .map_or(Settings::TEXT_WIDTH, |settings| settings.text_width)
        });
        self.vim_lang.wrap = self.wrap_cells;
        self.vim_lang.hidden = self.hidden.clone();
        let file = self.register_path();
        let (vim, buf, lang) = (&mut self.vim, &mut self.buf, &self.vim_lang);
        let syntax = &mut self.syntax;
        cx.update_global::<VimGlobal, R>(|global, cx| {
            let mut clipboard = AppClipboard(cx);
            let mut ctx = Ctx {
                buf,
                shared: &mut global.0,
                clipboard: &mut clipboard,
                viewport,
                lang,
                syntax: syntax
                    .as_mut()
                    .map(|syntax| syntax as &mut dyn med_vim::SyntaxTree),
                file: file.as_deref(),
            };
            f(vim, &mut ctx)
        })
    }

    /// The file's path as the register `%` gives it: from the project's
    /// root, for a file in the project.
    fn register_path(&self) -> Option<String> {
        let path = self.path.as_deref()?;
        let root = self.root.as_deref();
        let under = root.and_then(|root| path.strip_prefix(root).ok());
        Some(under.unwrap_or(path).display().to_string())
    }

    /// Every register that holds text, with its name, in the order
    /// `:registers` lists them.
    pub(crate) fn registers(&self, cx: &mut Context<Self>) -> Vec<(char, med_vim::Register)> {
        let file = self.register_path();
        cx.update_global::<VimGlobal, _>(|global, cx| {
            let mut clipboard = AppClipboard(cx);
            global.0.registers(&mut clipboard, file.as_deref())
        })
    }

    /// Run one key through the vim engine and apply what comes out.
    pub fn handle_key(&mut self, key: Key, cx: &mut Context<Self>) {
        self.hover = None;
        cx.emit(EditorEvent::KeyPress);
        let effects = self.with_vim(cx, |vim, ctx| vim.handle_key(key, ctx));
        self.apply_effects(effects, cx);
        self.after_change(cx);
        self.refresh_completion();
        self.want_completion_doc(cx);
        self.arm_key_timeout(cx);
    }

    /// Run an ex command line as if it were typed after `:`. What the
    /// engine leaves to the workspace comes out as [`EditorEvent::Ex`].
    pub fn ex(&mut self, text: &str, cx: &mut Context<Self>) {
        let effects = self.with_vim(cx, |vim, ctx| vim.ex(text, ctx));
        self.apply_effects(effects, cx);
        self.after_change(cx);
    }

    /// Say so when what the keys typed so far wait for has changed.
    fn report_pending(&mut self, cx: &mut Context<Self>) {
        let pending = self.vim.pending_keys();
        if pending != self.pending_keys {
            self.pending_keys = pending.clone();
            cx.emit(EditorEvent::Pending(pending));
        }
    }

    /// While the keys typed could still grow into a longer binding, give
    /// the next key a moment to arrive, then settle for what there is.
    /// With no `key-timeout`, they wait for the next key instead.
    fn arm_key_timeout(&mut self, cx: &mut Context<Self>) {
        // Headless, there may be no settings.
        let timeout = match cx.try_global::<Settings>() {
            Some(settings) => settings.key_timeout,
            None => Some(Settings::KEY_TIMEOUT),
        };
        let wanted = self.vim.wants_timeout(&cx.global::<VimGlobal>().0);
        let Some(timeout) = timeout.filter(|_| wanted) else {
            self.key_timeout = None;
            return;
        };
        let timer = cx.background_executor().timer(timeout);
        self.key_timeout = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                let effects = this.with_vim(cx, |vim, ctx| vim.timeout(ctx));
                this.apply_effects(effects, cx);
                this.after_change(cx);
                this.refresh_completion();
                this.want_completion_doc(cx);
            })
            .ok();
        }));
    }

    pub fn feed_keys(&mut self, keys: impl IntoIterator<Item = Key>, cx: &mut Context<Self>) {
        for key in keys {
            self.handle_key(key, cx);
        }
    }

    /// Text typed by the user, including input-method commits.
    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.type_over_placeholder(None, cx);
        self.hover = None;
        cx.emit(EditorEvent::KeyPress);
        let effects = self.with_vim(cx, |vim, ctx| vim.type_text(text, ctx));
        self.apply_effects(effects, cx);
        self.after_change(cx);
        self.arm_key_timeout(cx);
        if self.vim.mode != Mode::Insert {
            self.completion = None;
            return;
        }
        let Some(last) = text.chars().last() else {
            return;
        };
        let is_trigger = match (&self.lsp, &self.path) {
            (Some(lsp), Some(path)) => lsp.read(cx).triggers_completion(path, last),
            _ => false,
        };
        let shown = self.signature.is_some();
        let has_signature = match (&self.lsp, &self.path) {
            (Some(lsp), Some(path)) => {
                let lsp = lsp.read(cx);
                lsp.signature_triggers(path).contains(&last)
                    || (shown && lsp.signature_retriggers(path).contains(&last))
            }
            _ => false,
        };
        // Once it is up it follows the cursor from argument to argument.
        if has_signature {
            self.request_signature(SignatureFor::Typed(last), cx);
        } else if shown {
            self.request_signature(SignatureFor::Changed, cx);
        }
        self.format_typed(last, cx);
        if is_trigger {
            // What was on offer before it is for another place.
            self.completion = None;
            self.request_completion(Some(last), cx);
        } else if is_ident(last) {
            self.refresh_completion();
            self.request_completion(None, cx);
        } else {
            self.completion = None;
        }
    }

    fn apply_effects(&mut self, effects: Vec<Effect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                Effect::Ex { range, line } => cx.emit(EditorEvent::Ex { range, line }),
                Effect::Operate {
                    name,
                    start,
                    end,
                    linewise,
                } => {
                    if name == "operator.format" {
                        // Whole lines, the last line's break too, as a
                        // selection of lines is.
                        let end = end + usize::from(linewise);
                        self.format(Some((start, end)), cx);
                        continue;
                    }
                    let point = |offset: usize| {
                        let point = self.buf.offset_to_point(offset);
                        (point.row, point.col)
                    };
                    cx.emit(EditorEvent::Operate {
                        name,
                        start: point(start),
                        end: point(end),
                        linewise,
                    });
                }
                Effect::Scroll(scroll) => self.scroll(scroll, cx),
                Effect::Jump { from } => cx.emit(EditorEvent::PushJump(from)),
                Effect::Command { name, count } => {
                    let args = Args {
                        count,
                        ..Args::default()
                    };
                    match cx.global::<Commands>().handler(&name) {
                        Some(Handler::Editor(run)) => run(self, &args, cx),
                        // Another view's, or unknown: the workspace sorts
                        // it out.
                        _ => cx.emit(EditorEvent::Command { name, args }),
                    }
                }
            }
        }
        if let Some(message) = self.vim.message.clone() {
            cx.emit(EditorEvent::Message(message));
        }
    }

    // ---- folds -----------------------------------------------------------
    //
    // A closed fold shows its first line, with how many lines it hides
    // after it, and none of the rest. What can be folded is worked out when
    // it is asked for: the syntax tree's nodes over more than one line, or
    // lines indented further where there is no tree.

    /// What can be folded, as first and last lines, in the order they start.
    pub fn foldable(&self) -> Vec<(usize, usize)> {
        if let Some(syntax) = &self.syntax {
            return syntax.folds(&self.buf);
        }
        // What a server said of the text as it is now, before the guess
        // from the indents.
        if let Some((version, folds)) = &self.server_folds
            && *version == self.buf.version()
        {
            return folds.clone();
        }
        let tab = self.vim_lang.tab_width;
        crate::syntax::indent_folds(
            (0..self.buf.line_count()).map(|line| indent_cells(&self.buf.line_string(line), tab)),
        )
    }

    /// The first and last line of a closed fold, as the text is now.
    fn fold_lines(&self, fold: &Range<usize>) -> (usize, usize) {
        (self.buf.line_of(fold.start), self.buf.line_of(fold.end))
    }

    /// After the folds or the text changed: a fold edited down to a line is
    /// gone, and the lines hidden are worked out again.
    fn refold(&mut self) {
        let len = self.buf.len_chars();
        let mut folds = std::mem::take(&mut self.folds);
        folds.retain(|fold| {
            let (first, last) = self.fold_lines(fold);
            fold.end <= len && first < last
        });
        folds.sort_by_key(|fold| (fold.start, std::cmp::Reverse(fold.end)));
        folds.dedup();
        self.hidden = Hidden::new(
            folds
                .iter()
                .map(|fold| {
                    let (first, last) = self.fold_lines(fold);
                    (first + 1, last)
                })
                .collect(),
        );
        self.folds = folds;
    }

    /// Open every closed fold that hides `line`.
    fn unfold_line(&mut self, line: usize) {
        if !self.hidden.is_hidden(line) {
            return;
        }
        let mut folds = std::mem::take(&mut self.folds);
        folds.retain(|fold| {
            let (first, last) = self.fold_lines(fold);
            !(first < line && line <= last)
        });
        self.folds = folds;
        self.refold();
    }

    /// The closed fold whose first line is `line`, the outermost there.
    fn closed_fold_at(&self, line: usize) -> Option<usize> {
        self.folds
            .iter()
            .position(|fold| self.fold_lines(fold).0 == line)
    }

    /// Close `folds`; the cursor, if hidden now, goes to the first line of
    /// the fold it is in.
    fn close_folds(&mut self, folds: &[(usize, usize)], cx: &mut Context<Self>) {
        for &(first, last) in folds {
            let fold = self.buf.line_start(first)..self.buf.line_end(last);
            self.folds.push(fold);
        }
        self.refold();
        let line = self.buf.line_of(self.vim.cursor);
        if self.hidden.is_hidden(line) {
            let first = self.hidden.shown(line);
            let at = med_vim::motion::first_non_blank(&self.buf, first);
            self.vim.set_cursor(at, &self.buf);
        }
        self.after_folding(cx);
    }

    /// The view after folds opened or closed: it starts on a line on
    /// screen, and keeps the cursor.
    fn after_folding(&mut self, cx: &mut Context<Self>) {
        let (line, _) = self.top();
        if self.hidden.is_hidden(line) {
            self.set_top((self.hidden.shown(line), 0));
        }
        if !self.by_rows() {
            self.top_row = 0;
        } else {
            self.scroll_top = self.scroll_top.floor();
        }
        self.after_change(cx);
    }

    /// `zc`: close the innermost fold the cursor's line is in that is not
    /// closed already, of those that start on it first.
    fn fold_close(&mut self, cx: &mut Context<Self>) {
        let line = self.buf.line_of(self.vim.cursor);
        let closed: Vec<(usize, usize)> = self.folds.iter().map(|f| self.fold_lines(f)).collect();
        let fold = self
            .foldable()
            .into_iter()
            .filter(|&(first, last)| {
                first <= line && line <= last && !closed.contains(&(first, last))
            })
            .max_by_key(|&(first, _)| first);
        match fold {
            Some(fold) => self.close_folds(&[fold], cx),
            None => cx.emit(EditorEvent::Message("No fold here".into())),
        }
    }

    /// `zo`: open the closed fold on the cursor's line.
    fn fold_open(&mut self, cx: &mut Context<Self>) -> bool {
        let line = self.buf.line_of(self.vim.cursor);
        let Some(at) = self.closed_fold_at(line) else {
            return false;
        };
        self.folds.remove(at);
        self.refold();
        self.after_folding(cx);
        true
    }

    /// `za`: open the closed fold on the cursor's line, or close one.
    fn fold_toggle(&mut self, cx: &mut Context<Self>) {
        if !self.fold_open(cx) {
            self.fold_close(cx);
        }
    }

    /// `zM`: close every fold.
    fn fold_close_all(&mut self, cx: &mut Context<Self>) {
        let folds = self.foldable();
        if folds.is_empty() {
            cx.emit(EditorEvent::Message("Nothing to fold".into()));
            return;
        }
        self.close_folds(&folds, cx);
    }

    /// `zR`: open every fold.
    fn fold_open_all(&mut self, cx: &mut Context<Self>) {
        self.folds.clear();
        self.refold();
        self.after_folding(cx);
    }

    /// The closed folds, as first and last lines, in the order they start.
    pub fn closed_folds(&self) -> Vec<(usize, usize)> {
        self.folds
            .iter()
            .map(|fold| self.fold_lines(fold))
            .collect()
    }

    // ---- rows of wrapped lines ------------------------------------------
    //
    // Where lines wrap, a place on screen is a line and a row of it, and
    // the view starts at one. Unwrapped, every line is one row. A line a
    // closed fold hides has none: the walks go over it.

    /// Whether the view goes by rows rather than by lines, which may be
    /// scrolled a part of one: where lines wrap, or folds hide some.
    fn by_rows(&self) -> bool {
        self.wrap_cells.is_some() || !self.hidden.is_empty()
    }

    /// Where a line's rows start, as char columns.
    fn breaks(&self, line: usize) -> Vec<usize> {
        match self.wrap_cells {
            Some(cells) => wrap_breaks(&self.buf.line_string(line), self.vim_lang.tab_width, cells),
            None => vec![0],
        }
    }

    fn rows(&self, line: usize) -> usize {
        self.breaks(line).len()
    }

    /// The line and row an offset is on; in a closed fold, its first line.
    fn place_of(&self, offset: usize) -> (usize, usize) {
        let line = self.buf.line_of(offset);
        if self.hidden.is_hidden(line) {
            return (self.hidden.shown(line), 0);
        }
        let col = offset - self.buf.line_start(line);
        let row = self.breaks(line).partition_point(|&b| b <= col);
        (line, row.saturating_sub(1))
    }

    fn top(&self) -> (usize, usize) {
        (self.scroll_top.max(0.) as usize, self.top_row)
    }

    fn set_top(&mut self, (line, row): (usize, usize)) {
        self.scroll_top = line as f32;
        self.top_row = row;
    }

    /// `n` rows on from a place, or as far as there are.
    fn rows_on(&self, (mut line, mut row): (usize, usize), mut n: usize) -> (usize, usize) {
        let last = self.buf.last_line();
        while n > 0 {
            let rows = self.rows(line);
            let ahead = (rows - 1 - row).min(n);
            row += ahead;
            n -= ahead;
            if n == 0 {
                break;
            }
            let Some(next) = self.hidden.next(line, last) else {
                break;
            };
            line = next;
            row = 0;
            n -= 1;
        }
        (line, row)
    }

    /// `n` rows back from a place, or to the first.
    fn rows_back(&self, (mut line, mut row): (usize, usize), mut n: usize) -> (usize, usize) {
        while n > 0 {
            let back = row.min(n);
            row -= back;
            n -= back;
            if n == 0 {
                break;
            }
            let Some(prev) = self.hidden.prev(line) else {
                break;
            };
            line = prev;
            row = self.rows(line) - 1;
            n -= 1;
        }
        (line, row)
    }

    /// How many rows down `to` is from `from`, if it is no further than
    /// `limit`: the walk goes no further, whatever the size of the file.
    fn rows_between(
        &self,
        from: (usize, usize),
        to: (usize, usize),
        limit: usize,
    ) -> Option<usize> {
        if to < from || self.hidden.between(from.0, to.0) > limit {
            return None;
        }
        // A line at a time: a long line is broken into rows once.
        let (mut rows, mut row) = (0, from.1);
        let mut line = from.0;
        while line < to.0 {
            rows += self.rows(line) - row;
            row = 0;
            if rows > limit {
                return None;
            }
            line = self.hidden.next(line, to.0).unwrap_or(to.0);
        }
        rows += to.1 - row;
        (rows <= limit).then_some(rows)
    }

    /// The offset a row starts at.
    fn row_start(&self, (line, row): (usize, usize)) -> usize {
        let col = self.breaks(line).get(row).copied().unwrap_or(0);
        self.buf.line_start(line) + col.min(self.buf.line_len(line))
    }

    /// The last place on screen, from where the view starts.
    fn bottom(&self) -> (usize, usize) {
        self.rows_on(self.top(), self.visible_lines.max(1) - 1)
    }

    /// `scroll` where lines wrap: by rows.
    fn scroll_rows(&mut self, scroll: Scroll, cx: &App) {
        let visible = self.visible_lines.max(1);
        let cursor = self.place_of(self.vim.cursor);
        match scroll {
            Scroll::Center => self.set_top(self.rows_back(cursor, visible / 2)),
            Scroll::Top => self.set_top(cursor),
            Scroll::Bottom => self.set_top(self.rows_back(cursor, visible - 1)),
            Scroll::Lines(n) => {
                let top = self.top();
                let top = if n < 0 {
                    self.rows_back(top, n.unsigned_abs())
                } else {
                    self.rows_on(top, n as usize)
                };
                self.set_top(top);
                // The cursor is dragged along as it is unwrapped, by rows.
                let margin = self.scroll_margin(cx);
                let last = self.hidden.shown(self.buf.last_line());
                let end = (last, self.rows(last) - 1);
                let bottom = self.bottom();
                let low = if top == (0, 0) {
                    top
                } else {
                    self.rows_on(top, margin)
                };
                let high = if bottom == end {
                    end
                } else {
                    self.rows_back(bottom, margin)
                };
                let target = if cursor < low {
                    low
                } else if cursor > high {
                    high
                } else {
                    return;
                };
                // The same column in the line there, if that is on the
                // row; else where the row starts.
                let col = self.vim.cursor - self.buf.line_start(cursor.0);
                let same = self.buf.line_start(target.0) + col.min(self.buf.line_len(target.0));
                self.vim.cursor = if self.place_of(same) == target {
                    same
                } else {
                    self.row_start(target)
                };
            }
        }
    }

    fn scroll(&mut self, scroll: Scroll, cx: &App) {
        if self.by_rows() {
            self.scroll_rows(scroll, cx);
            return;
        }
        let line = self.buf.line_of(self.vim.cursor) as f32;
        let visible = self.visible_lines.max(1) as f32;
        match scroll {
            Scroll::Center => self.scroll_top = (line - (visible / 2.).floor()).max(0.),
            Scroll::Top => self.scroll_top = line,
            Scroll::Bottom => self.scroll_top = (line - visible + 1.).max(0.),
            Scroll::Lines(n) => {
                let max = self.buf.last_line() as f32;
                self.scroll_top = (self.scroll_top.round() + n as f32).clamp(0., max);
                // `ctrl-e`/`ctrl-y`: the cursor is dragged along if the view
                // would leave it behind, or nearer its edge than the scroll
                // margin, where the edge is not the file's.
                let last = self.buf.last_line();
                let top = self.scroll_top as usize;
                let bottom = top + self.visible_lines.max(1) - 1;
                let margin = self.scroll_margin(cx);
                let low = if top == 0 { top } else { top + margin };
                let high = if bottom >= last {
                    last
                } else {
                    bottom - margin
                };
                let cursor_line = self.buf.line_of(self.vim.cursor);
                let target = cursor_line.clamp(low.min(high), high);
                if target != cursor_line {
                    let col = self.buf.offset_to_point(self.vim.cursor).col;
                    let offset = self.buf.point_to_offset(med_core::Point::new(target, col));
                    self.vim.cursor = offset;
                }
            }
        }
    }

    /// Housekeeping after anything that may have edited or moved: feed the
    /// edits to the syntax tree and the language server, keep the cursor on
    /// screen, repaint.
    fn after_change(&mut self, cx: &mut Context<Self>) {
        self.keep_preview_text(cx);
        // Parts of the text follow another only while it is typed in.
        if self.vim.mode != Mode::Insert {
            self.linked = None;
        }
        // What `Tab` went through, and what was being composed, were for
        // the command line just closed.
        if self.vim.cmdline().is_none() {
            self.cmdline_completion = None;
            self.cmdline_drawn = None;
            self.cmdline_preedit = None;
            self.cmdline_caret = None;
        }
        loop {
            // Marks follow the edits made here as they do the engine's own.
            self.vim.sync(&self.buf);
            let edits = self.buf.take_edits();
            if edits.is_empty() {
                break;
            }
            if let Some(syntax) = &mut self.syntax {
                syntax.update(&self.buf, &edits);
            }
            let mut typed_in_linked = false;
            for edit in &edits {
                for d in &mut self.diagnostics {
                    shift_range(&mut d.start, &mut d.end, edit);
                }
                for hint in &mut self.inlay_hints {
                    let mut end = hint.offset;
                    shift_range(&mut hint.offset, &mut end, edit);
                }
                for (start, _) in &mut self.lenses {
                    let mut end = *start;
                    shift_range(start, &mut end, edit);
                }
                // A color the edit touches is no longer known; those
                // after it move with the text.
                self.doc_colors.retain_mut(|(range, _)| {
                    let moved = edit.untouched(range);
                    moved.map(|moved| *range = moved).is_some()
                });
                if let Some(linked) = &mut self.linked {
                    let typed = &linked.ranges[0];
                    typed_in_linked |=
                        edit.start_char >= typed.start && edit.old_end_char <= typed.end;
                    for (at, range) in linked.ranges.iter_mut().enumerate() {
                        shift_place(range, edit, at == 0);
                    }
                }
                for (_, group) in &mut self.decorations {
                    for d in group {
                        shift_range(&mut d.start, &mut d.end, edit);
                    }
                }
                // A place whose text is taken out stays, where the text
                // was.
                for anchor in &mut self.place_anchors {
                    anchor.offset = edit.map_char(anchor.offset);
                }
                // A fold taken out whole comes to nothing.
                for fold in &mut self.folds {
                    *fold = edit.map(fold.start, Bias::After)..edit.map(fold.end, Bias::After);
                }
                // What a server says goes before the completion put in
                // is for the text that was before it then.
                if (self.completed.as_ref()).is_some_and(|done| edit.start_char < done.start) {
                    self.completed = None;
                }
                // A token the edit touches is no longer known; those
                // after it move with the text.
                self.semantic_spans.retain_mut(|(range, _)| {
                    let moved = edit.untouched(range);
                    moved.map(|moved| *range = moved).is_some()
                });
            }
            if let (Some(lsp), Some(path)) = (&self.lsp, &self.path) {
                self.lsp_version += 1;
                let position = |p: med_core::Point| lsp::Position::new(p.row as u32, p.col as u32);
                let changes = edits
                    .iter()
                    .map(|edit| lsp::TextDocumentContentChangeEvent {
                        range: Some(lsp::Range::new(
                            position(edit.start_utf16),
                            position(edit.old_end_utf16),
                        )),
                        range_length: None,
                        text: edit.new_text.clone(),
                    })
                    .collect();
                let (buf, version) = (&self.buf, self.lsp_version);
                lsp.update(cx, |store, cx| {
                    store.change(path, version, changes, || buf.text(), cx)
                });
            }
            if let Some(session) = &mut self.snippet {
                for edit in &edits {
                    for (at, stop) in session.stops.iter_mut().enumerate() {
                        for range in stop {
                            shift_place(range, edit, at == session.current);
                        }
                    }
                }
            }
            // The other ranges of the place typed in follow it: more edits,
            // seen to in turn.
            let followed = typed_in_linked && self.mirror_linked();
            if !self.mirror_snippet() && !followed {
                break;
            }
        }
        // A place found in a closed fold, or a change made there, opens
        // it: what the cursor is on is never hidden.
        if !self.folds.is_empty() {
            self.refold();
            self.unfold_line(self.buf.line_of(self.vim.cursor));
            if !self.by_rows() {
                self.top_row = 0;
            }
        }
        // The snippet is done with once its places are left.
        if self
            .snippet
            .as_ref()
            .is_some_and(|s| self.vim.mode != Mode::Insert || !s.contains(self.vim.cursor))
        {
            self.snippet = None;
        }
        // Replace mode has the input method's text too, but no menus.
        if !self.vim.mode.is_insert() {
            self.marked = None;
        }
        if self.vim.mode != Mode::Insert {
            self.completion = None;
            self.signature = None;
        }
        self.ensure_cursor_visible(cx);
        self.follow_cursor_in_preview(cx);
        self.report_pending(cx);
        self.keep_unsaved(cx);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn display_col(&self, offset: usize) -> usize {
        let line = self.buf.line_of(offset);
        let tab = self.vim_lang.tab_width.max(1);
        let ls = self.buf.line_start(line);
        let mut col = 0;
        for c in self.buf.slice(ls..offset).chars() {
            col += cell_width(c, col, tab);
        }
        // Hints before it take their cells too; tabs stop where they would
        // without them, as they are laid out.
        let hints: usize = self
            .hints_between(ls, offset)
            .iter()
            .map(|hint| {
                hint.text
                    .chars()
                    .map(|c| cell_width(c, 0, tab))
                    .sum::<usize>()
            })
            .sum();
        col + hints
    }

    fn ensure_cursor_visible(&mut self, cx: &App) {
        if self.by_rows() {
            let visible = self.visible_lines.max(1);
            let margin = self.scroll_margin(cx);
            let cursor = self.place_of(self.vim.cursor);
            let top = self.top();
            match self.rows_between(top, cursor, visible) {
                Some(rows) if rows >= margin && rows + margin < visible => {}
                Some(rows) if rows >= margin => {
                    self.set_top(self.rows_back(cursor, visible - 1 - margin));
                }
                // Above the view, or nearer its top than the margin.
                Some(_) => self.set_top(self.rows_back(cursor, margin)),
                None if cursor < top => self.set_top(self.rows_back(cursor, margin)),
                None => self.set_top(self.rows_back(cursor, visible - 1 - margin)),
            }
            if self.wrap_cells.is_some() {
                self.scroll_left = px(0.);
                return;
            }
        } else {
            let line = self.buf.line_of(self.vim.cursor);
            let visible = self.visible_lines.max(1);
            let margin = self.scroll_margin(cx);
            let top = self.scroll_top;
            if (line as f32) < top + margin as f32 {
                self.scroll_top = line.saturating_sub(margin) as f32;
            } else if line as f32 > top + (visible - 1 - margin) as f32 {
                self.scroll_top = (line + margin + 1).saturating_sub(visible) as f32;
            }
        }
        if let Some(m) = &self.metrics {
            let x = m.char_width * self.display_col(self.vim.cursor) as f32;
            let margin = m.char_width * SIDE_MARGIN as f32;
            if x < self.scroll_left + margin {
                self.scroll_left = (x - margin).max(px(0.));
            } else if x + margin > self.scroll_left + m.text_width {
                self.scroll_left = x + margin - m.text_width;
            }
        }
    }

    /// The farthest the view may be scrolled to the right: so far that the
    /// widest line in sight, with all that is drawn after its end, ends
    /// with the cursor's margin after it.
    fn max_scroll_left(&self) -> Pixels {
        let Some(m) = &self.metrics else {
            return px(0.);
        };
        let (first, last) = self.visible_lines();
        let widest = (first..=last)
            .filter(|&line| !self.hidden.is_hidden(line))
            .map(|line| self.drawn_cells(line))
            .fold(0., f32::max);
        (m.char_width * (widest + SIDE_MARGIN as f32) - m.text_width).max(px(0.))
    }

    /// How many cells wide `line` is drawn: its text and hints, and after
    /// its end its lenses, a closed fold's count of lines, what programs
    /// say of it and its diagnostic, as `layout_frame` puts them.
    fn drawn_cells(&self, line: usize) -> f32 {
        let ls = self.buf.line_start(line);
        let le = self.buf.line_end(line);
        let mut cells = self.display_col(le) as f32;
        if let Some(lens) = self.lens_after(line) {
            cells += text_cells(lens) as f32;
        }
        if let Some((_, end)) = self.hidden.around(line + 1) {
            cells += 1.5 + text_cells(&fold_words(end - line)) as f32;
        }
        let words = self
            .decorations
            .iter()
            .flat_map(|(_, group)| group)
            .filter(|d| d.whole_line && d.start >= ls && d.start <= le)
            .filter_map(|d| d.text.as_deref());
        for words in words {
            cells += 3. + text_cells(&decoration_words(words)) as f32;
        }
        if let Some(d) = self.end_diagnostic(ls, le) {
            cells += 3. + text_cells(&inline_message(d)) as f32;
        }
        cells
    }

    /// The diagnostic told of after the end of the line from `ls` to `le`:
    /// the most severe of those that start on it, the first of equals.
    fn end_diagnostic(&self, ls: usize, le: usize) -> Option<&Diag> {
        self.diagnostics
            .iter()
            .filter(|d| d.start >= ls && d.start <= le)
            .min_by_key(|d| d.severity)
    }

    // ---- language server features --------------------------------------

    fn goto_definition(&mut self, cx: &mut Context<Self>) {
        self.goto_location(LspStore::definition, "definitions", cx);
    }

    fn goto_declaration(&mut self, cx: &mut Context<Self>) {
        self.goto_location(LspStore::declaration, "declarations", cx);
    }

    fn goto_type_definition(&mut self, cx: &mut Context<Self>) {
        self.goto_location(LspStore::type_definition, "type definitions", cx);
    }

    fn goto_implementation(&mut self, cx: &mut Context<Self>) {
        self.goto_location(LspStore::implementation, "implementations", cx);
    }

    /// Ask the language server where something of the symbol under the
    /// cursor is (its definition, its type, its implementations) and go
    /// there, as a jump; when there are several, list them to choose from.
    fn goto_location<F>(
        &mut self,
        ask: impl FnOnce(&LspStore, &Path, lsp::Position) -> Option<F>,
        what: &'static str,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = anyhow::Result<Option<lsp::GotoDefinitionResponse>>> + 'static,
    {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = ask(lsp.read(cx), path, position) else {
            cx.emit(EditorEvent::Message("No language server".into()));
            return;
        };
        let from = self.vim.cursor;
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = match request.await {
                Ok(Some(response)) => crate::lsp::locations(response),
                _ => Vec::new(),
            };
            this.update(cx, |_, cx| Self::go_to(found, from, what, cx))
                .ok();
        }));
    }

    /// Go to the one place `found`, as a jump from `from`, or list the
    /// several there are to choose from: `what` they are, in the plural.
    fn go_to(found: Vec<lsp::Location>, from: usize, what: &'static str, cx: &mut Context<Self>) {
        match found.as_slice() {
            [] => cx.emit(EditorEvent::Message(format!("No {what} found"))),
            [only] => match uri_to_path(&only.uri) {
                Some(path) => {
                    cx.emit(EditorEvent::PushJump(from));
                    cx.emit(EditorEvent::OpenLocation {
                        path,
                        position: only.range.start,
                    });
                }
                None => cx.emit(EditorEvent::Message(format!("No {what} found"))),
            },
            _ => cx.emit(EditorEvent::Locations {
                what,
                keep: true,
                places: found
                    .into_iter()
                    .map(|location| Place {
                        location,
                        label: None,
                    })
                    .collect(),
            }),
        }
    }

    // ---- what one server alone can be asked ------------------------------

    /// Show what the macro under the cursor comes to, by rust-analyzer,
    /// in a tab of its own.
    fn expand_macro(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).expand_macro(path, position) else {
            cx.emit(EditorEvent::Message(NO_RUST_ANALYZER.into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |_, cx| match found {
                Ok(Some((name, code))) => cx.emit(EditorEvent::Show {
                    name: MACRO_EXPANSION,
                    text: format!(
                        "// What the macro {name} comes to.\n\n{}\n",
                        code.trim_end()
                    ),
                    language: Some("rust"),
                }),
                Ok(None) => cx.emit(EditorEvent::Message("No macro under the cursor".into())),
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    /// Open, in the browser, the page that tells of what is under the
    /// cursor, by rust-analyzer.
    fn open_docs(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).external_docs(path, position) else {
            cx.emit(EditorEvent::Message(NO_RUST_ANALYZER.into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |_, cx| match found {
                // A page of the web and nothing else: a server is not to
                // have a program of this computer started.
                Ok(Some(page)) if page.starts_with("https://") || page.starts_with("http://") => {
                    cx.emit(EditorEvent::OpenUrl(page));
                }
                Ok(_) => cx.emit(EditorEvent::Message(
                    "No page tells of what is under the cursor".into(),
                )),
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    /// Go to where the module the cursor is in is declared, by
    /// rust-analyzer: the `mod` of the file, from its top.
    fn parent_module(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let from = self.vim.cursor;
        let Some(request) = lsp.read(cx).parent_module(path, self.lsp_position(from)) else {
            cx.emit(EditorEvent::Message(NO_RUST_ANALYZER.into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |_, cx| match found {
                Ok(found) => Self::go_to(found, from, "parent modules", cx),
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    /// Go to the `Cargo.toml` of the crate the file is of, by
    /// rust-analyzer.
    fn open_cargo_toml(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let from = self.vim.cursor;
        let Some(request) = lsp.read(cx).cargo_toml(path) else {
            cx.emit(EditorEvent::Message(NO_RUST_ANALYZER.into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |_, cx| match found {
                Ok(found) => Self::go_to(found.into_iter().collect(), from, "Cargo.toml", cx),
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    /// List what can be run where the cursor is, by rust-analyzer, to
    /// run one in a terminal: the test under the cursor, the tests of
    /// its module, the program, a check of the crate.
    fn runnables(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).runnables(path, position) else {
            cx.emit(EditorEvent::Message(NO_RUST_ANALYZER.into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |this, cx| match found {
                Ok(found) if found.is_empty() => {
                    cx.emit(EditorEvent::Message("Nothing to run here".into()))
                }
                Ok(found) => {
                    let actions = found
                        .into_iter()
                        .map(|(server, command)| {
                            let command = lsp::CodeActionOrCommand::Command(command);
                            Offer::of((Some(server), command))
                        })
                        .collect();
                    this.menu = Some(ActionMenu {
                        heading: None,
                        actions,
                        selected: 0,
                    });
                    cx.notify();
                }
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    /// Make code of one shape into code of another, by rust-analyzer,
    /// as `rule` says: `foo($a, $b) ==>> ($a).foo($b)`. Wherever it is in
    /// the project, or (`selected`) only in what was last selected. With
    /// no rule, it is asked for: the `:` line is opened for it, for the
    /// selection when there is one.
    fn ssr(&mut self, rule: &str, selected: bool, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let rule = rule.trim();
        if rule.is_empty() {
            let start = match self.vim.mode.is_visual() {
                true => "ssr! ",
                false => "ssr ",
            };
            self.vim.open_prompt(':');
            self.vim.set_cmdline_text(start);
            self.after_change(cx);
            return;
        }
        let within = match (selected, self.vim.last_selection(&self.buf)) {
            (false, _) => Vec::new(),
            (true, Some((start, end))) => {
                vec![lsp::Range::new(
                    self.lsp_position(start),
                    self.lsp_position(end),
                )]
            }
            (true, None) => {
                cx.emit(EditorEvent::Message("Nothing was selected".into()));
                return;
            }
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).ssr(path, position, rule, &within) else {
            cx.emit(EditorEvent::Message(NO_RUST_ANALYZER.into()));
            return;
        };
        let version = self.buf.version();
        let rule = rule.to_string();
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |this, cx| {
                let edit = match found {
                    Ok(edit) => edit.unwrap_or_default(),
                    Err(error) => {
                        cx.emit(EditorEvent::Message(format!("{error:#}")));
                        return;
                    }
                };
                // The places are of the text as it was when asked.
                if this.buf.version() != version {
                    let changed = "The text changed meanwhile: nothing was replaced";
                    cx.emit(EditorEvent::Message(changed.into()));
                } else if crate::lsp::edit_steps(edit.clone()).is_empty() {
                    cx.emit(EditorEvent::Message(format!("Nothing matches {rule}")));
                } else {
                    cx.emit(EditorEvent::WorkspaceEdit(edit));
                }
            })
            .ok();
        }));
    }

    /// Have rust-analyzer read the project again, or (`macros`) build its
    /// procedural macros again.
    fn reload_rust(&mut self, macros: bool, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let message = match (lsp.read(cx).reload_rust(path, macros), macros) {
            (false, _) => NO_RUST_ANALYZER,
            (true, false) => "rust-analyzer reads the project again",
            (true, true) => "rust-analyzer builds the procedural macros again",
        };
        cx.emit(EditorEvent::Message(message.into()));
    }

    /// Go to the header of a source file, or the source file of a
    /// header, by clangd.
    fn switch_source_header(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let from = self.vim.cursor;
        let Some(request) = lsp.read(cx).source_or_header(path) else {
            cx.emit(EditorEvent::Message("No clangd serves this file".into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |_, cx| match found {
                Ok(Some(other)) => {
                    cx.emit(EditorEvent::PushJump(from));
                    cx.emit(EditorEvent::OpenFile(other));
                }
                Ok(None) => cx.emit(EditorEvent::Message(
                    "No header or source file goes with this file".into(),
                )),
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    fn find_references(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).references(path, position) else {
            cx.emit(EditorEvent::Message("No language server".into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let locations = request.await.ok().flatten().unwrap_or_default();
            this.update(cx, |_, cx| {
                if locations.is_empty() {
                    cx.emit(EditorEvent::Message("No references found".into()));
                } else {
                    cx.emit(EditorEvent::Locations {
                        what: "references",
                        keep: true,
                        places: locations
                            .into_iter()
                            .map(|location| Place {
                                location,
                                label: None,
                            })
                            .collect(),
                    });
                }
            })
            .ok();
        }));
    }

    /// List what calls the function under the cursor (`incoming`), or
    /// what it calls, to go to one.
    fn show_calls(&mut self, incoming: bool, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).calls(path, position, incoming) else {
            cx.emit(EditorEvent::Message("No language server".into()));
            return;
        };
        let what = if incoming { "callers" } else { "calls" };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |_, cx| match found {
                Ok(places) if places.is_empty() => {
                    cx.emit(EditorEvent::Message(format!("No {what} found")))
                }
                Ok(places) => cx.emit(EditorEvent::Locations {
                    what,
                    keep: true,
                    places,
                }),
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    /// List what the type under the cursor is made from, or what is made
    /// from it, to go to one.
    fn show_types(&mut self, supertypes: bool, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).types(path, position, supertypes) else {
            let none = "No language server says what types are made from";
            cx.emit(EditorEvent::Message(none.into()));
            return;
        };
        let what = if supertypes { "supertypes" } else { "subtypes" };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |_, cx| match found {
                Ok(places) if places.is_empty() => {
                    cx.emit(EditorEvent::Message(format!("No {what} found")))
                }
                Ok(places) => cx.emit(EditorEvent::Locations {
                    what,
                    keep: true,
                    places,
                }),
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    /// List the symbols of the file, as the language server sees them, to
    /// go to one.
    fn document_symbols(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let Some(uri) = crate::lsp::path_to_uri(path) else {
            return;
        };
        let Some(request) = lsp.read(cx).document_symbols(path) else {
            cx.emit(EditorEvent::Message("No language server".into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let places = match request.await {
                Ok(Some(response)) => crate::lsp::symbol_places(response, &uri),
                _ => Vec::new(),
            };
            this.update(cx, |_, cx| {
                if places.is_empty() {
                    cx.emit(EditorEvent::Message("No symbols found".into()));
                } else {
                    cx.emit(EditorEvent::Locations {
                        what: "symbols",
                        keep: false,
                        places,
                    });
                }
            })
            .ok();
        }));
    }

    fn show_hover(&mut self, cx: &mut Context<Self>) {
        let cursor = self.vim.cursor;
        let diagnostics: Vec<String> = self
            .diagnostics
            .iter()
            .filter(|d| d.start <= cursor && cursor < d.end.max(d.start + 1))
            .map(|d| d.detail(self.root.as_deref()))
            .collect();
        let local = (!diagnostics.is_empty()).then(|| diagnostics.join("\n\n"));
        self.hover = local.clone().map(SharedString::from);
        cx.notify();

        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let Some(request) = lsp.read(cx).hover(path, self.lsp_position(cursor)) else {
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let Some(mut text) = hovers_markdown(request.await) else {
                return;
            };
            if let Some(local) = local {
                text = format!("{local}\n\n---\n\n{text}");
            }
            this.update(cx, |this, cx| {
                if this.vim.cursor == cursor && !text.trim().is_empty() {
                    this.hover = Some(text.into());
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn jump_to_diagnostic(&mut self, forward: bool, cx: &mut Context<Self>) {
        let cursor = self.vim.cursor;
        let target = if forward {
            self.diagnostics
                .iter()
                .find(|d| d.start > cursor)
                .or(self.diagnostics.first())
        } else {
            self.diagnostics
                .iter()
                .rev()
                .find(|d| d.start < cursor)
                .or(self.diagnostics.last())
        };
        match target.map(|d| (d.start, d.headline())) {
            Some((start, headline)) => {
                self.vim.set_cursor(start, &self.buf);
                cx.emit(EditorEvent::Message(headline));
            }
            None => cx.emit(EditorEvent::Message("No diagnostics".into())),
        }
    }

    /// List the other places the diagnostics under the cursor are about,
    /// to go to one: where a name was first defined, say, or where a
    /// value was moved.
    fn diagnostic_related(&mut self, cx: &mut Context<Self>) {
        let places: Vec<Place> = self
            .diagnostics_here()
            .into_iter()
            .flat_map(|d| &d.related)
            .map(|related| Place {
                location: related.location.clone(),
                label: Some(related.message.lines().next().unwrap_or_default().into()),
            })
            .collect();
        match places.is_empty() {
            true => cx.emit(EditorEvent::Message(
                "No diagnostic here is about another place".into(),
            )),
            false => cx.emit(EditorEvent::Locations {
                what: "related places",
                keep: true,
                places,
            }),
        }
    }

    /// Open the page that tells of the diagnostic under the cursor, when
    /// its server names one.
    fn diagnostic_help(&mut self, cx: &mut Context<Self>) {
        let href = self
            .diagnostics_here()
            .into_iter()
            .find_map(|d| d.href.clone());
        match href {
            Some(href) => cx.emit(EditorEvent::OpenUrl(href)),
            None => cx.emit(EditorEvent::Message(
                "No diagnostic here names a page to read".into(),
            )),
        }
    }

    // ---- for programs ---------------------------------------------------

    pub fn diagnostics(&self) -> &[Diag] {
        &self.diagnostics
    }

    /// The offset of a line and a column, both from 0; beyond the text it
    /// is the nearest place in it.
    pub fn offset_at_place(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.buf.last_line());
        self.buf.line_start(line) + col.min(self.buf.line_len(line))
    }

    /// The first and the last line on screen, from 0.
    pub fn visible_lines(&self) -> (usize, usize) {
        if self.by_rows() {
            return (self.top().0, self.bottom().0);
        }
        let first = (self.scroll_top.max(0.) as usize).min(self.buf.last_line());
        let last = first + self.visible_lines.max(1) - 1;
        (first, last.min(self.buf.last_line()))
    }

    /// The lines standing at the top of the view as it was last laid out,
    /// the outermost scope's first, and where each was drawn.
    pub fn sticky_lines(&self) -> Vec<(usize, Bounds<Pixels>)> {
        self.sticky
            .iter()
            .map(|header| (header.line, header.bounds))
            .collect()
    }

    /// Move the cursor, keeping it on screen.
    pub fn move_cursor(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.vim.place_cursor(offset, &self.buf);
        self.after_change(cx);
    }

    /// Put `text` in place of the lines `first..=last`, as one step to
    /// undo, and the cursor on the first of them. With no text, the
    /// lines go.
    pub fn replace_lines(&mut self, first: usize, last: usize, text: &str, cx: &mut Context<Self>) {
        let buf = &mut self.buf;
        let last = last.min(buf.last_line());
        let first = first.min(last);
        let mut text = text.to_string();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let (start, end) = (buf.line_start(first), buf.line_end(last) + 1);
        // The file keeps a line, if an empty one.
        let all = start == 0 && end == buf.len_chars();
        match all && text.is_empty() {
            true => buf.edit(start..end - 1, ""),
            false => buf.edit(start..end, &text),
        }
        let line = first.min(self.buf.last_line());
        let cursor = med_vim::motion::first_non_blank(&self.buf, line);
        self.vim.set_cursor(cursor, &self.buf);
        self.completion = None;
        self.after_change(cx);
    }

    /// Put `text` in as lines of their own below `line`, as one step to
    /// undo, and the cursor on the first of them.
    pub fn insert_lines_below(&mut self, line: usize, text: &str, cx: &mut Context<Self>) {
        let mut text = text.to_string();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let line = line.min(self.buf.last_line());
        let at = self.buf.line_end(line) + 1;
        self.buf.insert(at, &text);
        let cursor = med_vim::motion::first_non_blank(&self.buf, line + 1);
        self.vim.set_cursor(cursor, &self.buf);
        self.completion = None;
        self.after_change(cx);
    }

    /// Put `text` in place of `range`, as one step to undo. A cursor in
    /// or at what is replaced ends up after the new text.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let max = self.buf.len_chars();
        let (start, end) = (range.start.min(max), range.end.min(max));
        let cursor = self.vim.cursor;
        self.buf.edit(start..end, text);
        let new_end = start + text.chars().count();
        let cursor = if cursor > end {
            cursor + new_end - end
        } else if cursor >= start {
            new_end
        } else {
            cursor
        };
        self.vim.place_cursor(cursor, &self.buf);
        self.completion = None;
        self.after_change(cx);
    }

    /// Give a group the decorations it is to have from now on; none takes
    /// the group away.
    pub(crate) fn set_decorations(
        &mut self,
        group: SharedString,
        decorations: Vec<Decoration>,
        cx: &mut Context<Self>,
    ) {
        self.decorations.retain(|(known, _)| *known != group);
        if !decorations.is_empty() {
            self.decorations.push((group, decorations));
        }
        cx.notify();
    }

    /// The lines a group's decorations are on, from 0, in the order they
    /// were given.
    pub fn decoration_lines(&self, group: &str) -> Vec<usize> {
        let group = self.decorations.iter().find(|(known, _)| known == group);
        group.map_or_else(Vec::new, |(_, decorations)| {
            let line = |d: &Decoration| self.buf.line_of(d.start.min(self.buf.max_offset()));
            decorations.iter().map(line).collect()
        })
    }

    /// A group's decorations: their chars, and whether each has a color
    /// and one behind it.
    #[cfg(test)]
    pub fn decoration_spans(&self, group: &str) -> Vec<(std::ops::Range<usize>, bool, bool)> {
        let group = self.decorations.iter().find(|(known, _)| known == group);
        group.map_or_else(Vec::new, |(_, decorations)| {
            decorations
                .iter()
                .map(|d| (d.start..d.end, d.color.is_some(), d.bg.is_some()))
                .collect()
        })
    }

    // ---- edits from the language server --------------------------------

    /// Make the edits a language server asked for in this file. How many
    /// of them changed anything.
    pub fn apply_text_edits(&mut self, edits: &[lsp::TextEdit], cx: &mut Context<Self>) -> usize {
        let (applied, cursor) = apply_edits(&mut self.buf, edits, self.vim.cursor);
        if applied > 0 {
            self.vim.place_cursor(cursor, &self.buf);
            self.completion = None;
            self.after_change(cx);
        }
        applied
    }

    /// Start renaming what is under the cursor: ask its server what
    /// would be renamed, and open the `:` line with `rename` and the name
    /// it has now, to be changed there.
    fn rename_from(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let cursor = self.vim.cursor;
        let Some(request) = lsp.read(cx).prepare_rename(path, self.lsp_position(cursor)) else {
            cx.emit(EditorEvent::Message("No language server".into()));
            return;
        };
        let version = self.buf.version();
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            this.update(cx, |this, cx| {
                let moved = this.buf.version() != version || this.vim.cursor != cursor;
                if moved || this.vim.mode != Mode::Normal {
                    return;
                }
                use lsp::PrepareRenameResponse as Prepared;
                let name = match answer {
                    Ok(Some(Prepared::Range(range))) => {
                        let (start, end) = (range.start, range.end);
                        let range = this.offset_from_lsp(start)..this.offset_from_lsp(end);
                        Some(this.buf.slice_string(range))
                    }
                    Ok(Some(Prepared::RangeWithPlaceholder { placeholder, .. })) => {
                        Some(placeholder)
                    }
                    Ok(Some(Prepared::DefaultBehavior { .. })) => {
                        med_vim::motion::word_under_cursor(&this.buf, cursor)
                            .map(|(start, end)| this.buf.slice_string(start..end))
                    }
                    Ok(None) => None,
                    Err(error) => {
                        cx.emit(EditorEvent::Message(format!("{error:#}")));
                        return;
                    }
                };
                // A name is one line: more could not be typed here.
                let name = name.filter(|name| !name.is_empty() && !name.contains('\n'));
                let Some(name) = name else {
                    cx.emit(EditorEvent::Message("Nothing to rename here".into()));
                    return;
                };
                this.feed_keys([Key::Char(':'), Key::Text(format!("rename {name}"))], cx);
            })
            .ok();
        }));
    }

    /// Give what is under the cursor another name, wherever it is used.
    /// With no name given, the name is asked for: see [`Self::rename_from`].
    fn rename(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            self.rename_from(cx);
            return;
        }
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).rename(path, position, name.to_string()) else {
            cx.emit(EditorEvent::Message("No language server".into()));
            return;
        };
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |_, cx| match result {
                Ok(Some(edit)) => cx.emit(EditorEvent::WorkspaceEdit(edit)),
                Ok(None) => cx.emit(EditorEvent::Message("Nothing to rename here".into())),
                Err(error) => cx.emit(EditorEvent::Message(format!("{error:#}"))),
            })
            .ok();
        }));
    }

    fn formatting_request(
        &self,
        cx: &App,
    ) -> Option<impl Future<Output = anyhow::Result<Option<Vec<lsp::TextEdit>>>> + use<>> {
        let (lsp, path) = (self.lsp.as_ref()?, self.path.as_ref()?);
        let width = self.tab_width(cx);
        lsp.read(cx)
            .formatting(path, width as u32, self.vim_lang.expand_tab)
    }

    /// Have the language server format the file, or a part of it: the
    /// text `part`, or else what is selected. Then the selection is
    /// left, the cursor where it starts.
    fn format(&mut self, part: Option<(usize, usize)>, cx: &mut Context<Self>) {
        use futures::future::Either;
        let selected = part.or_else(|| self.vim.selection(&self.buf));
        let request = match selected {
            Some((start, end)) => {
                let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
                    cx.emit(EditorEvent::Message("No language server".into()));
                    return;
                };
                let range = lsp::Range::new(self.lsp_position(start), self.lsp_position(end));
                let (width, spaces) = (self.tab_width(cx) as u32, self.vim_lang.expand_tab);
                let lsp = lsp.read(cx);
                let Some(request) = lsp.range_formatting(path, range, width, spaces) else {
                    let none = "No language server formats a part of a file";
                    cx.emit(EditorEvent::Message(none.into()));
                    return;
                };
                Either::Left(request)
            }
            None => match self.formatting_request(cx) {
                Some(request) => Either::Right(request),
                None => {
                    cx.emit(EditorEvent::Message("No language server".into()));
                    return;
                }
            },
        };
        let version = self.buf.version();
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |this, cx| {
                let message = match result {
                    // What it formatted is no longer what is here.
                    Ok(_) if this.buf.version() != version => return,
                    Ok(edits) => {
                        if let Some((start, _)) = selected.filter(|_| this.vim.mode.is_visual()) {
                            this.vim.set_cursor(start, &this.buf);
                        }
                        match this.apply_text_edits(&edits.unwrap_or_default(), cx) {
                            0 => "Already formatted".to_string(),
                            _ => "Formatted".to_string(),
                        }
                    }
                    Err(error) => format!("{error:#}"),
                };
                cx.emit(EditorEvent::Message(message));
                cx.notify();
            })
            .ok();
        }));
    }

    // ---- what is around the cursor, to select -----------------------------

    /// Select the next part around what is selected, or around the
    /// cursor, as the language server sees the text: a name, the call it
    /// is in, the statement, the function. The server is asked once, and
    /// what it said is gone through for as long as the selection is the
    /// one made here.
    fn select_larger(&mut self, cx: &mut Context<Self>) {
        if self.grow_selection(cx) {
            return;
        }
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let cursor = self.vim.cursor;
        let position = self.lsp_position(cursor);
        let Some(request) = lsp.read(cx).selection_ranges(path, position) else {
            let none = "No language server says what is around the cursor";
            cx.emit(EditorEvent::Message(none.into()));
            return;
        };
        let version = self.buf.version();
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            this.update(cx, |this, cx| {
                if this.buf.version() != version || this.vim.cursor != cursor {
                    return;
                }
                let ranges = match answer {
                    Ok(ranges) => ranges,
                    Err(error) => {
                        cx.emit(EditorEvent::Message(format!("{error:#}")));
                        return;
                    }
                };
                let around = ranges
                    .iter()
                    .map(|range| this.offset_from_lsp(range.start)..this.offset_from_lsp(range.end))
                    .filter(|range| range.start < range.end)
                    .collect();
                this.grown = Some(Grown {
                    version,
                    around,
                    from: Vec::new(),
                    now: None,
                });
                if !this.grow_selection(cx) {
                    cx.emit(EditorEvent::Message("Nothing more to select".into()));
                }
            })
            .ok();
        }));
    }

    /// Select the next part of what the server said that holds all that
    /// is selected and more. Whether what it said is still of use: it is
    /// not once the text or the selection has changed.
    fn grow_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let selected = self.vim.selection(&self.buf);
        let cursor = self.vim.cursor;
        let Some(grown) = &mut self.grown else {
            return false;
        };
        // Just asked for, it is of what is selected now, whatever that is.
        let fresh = grown.from.is_empty() && grown.now.is_none();
        if grown.version != self.buf.version() || !(fresh || grown.now == selected) {
            self.grown = None;
            return false;
        }
        let (start, end) = selected.unwrap_or((cursor, cursor));
        let next = grown.around.iter().find(|range| {
            range.start <= start && end <= range.end && (range.start, range.end) != (start, end)
        });
        let Some(next) = next.cloned() else {
            // Kept: a smaller part can still be gone back to.
            return !fresh && {
                cx.emit(EditorEvent::Message("Nothing more to select".into()));
                true
            };
        };
        grown.from.push((selected, cursor));
        self.vim
            .select(next.start, next.end - 1, false, &mut self.buf);
        // As the engine has it, which for a part that ends a line is
        // not to the offset asked for.
        let now = self.vim.selection(&self.buf);
        if let Some(grown) = &mut self.grown {
            grown.now = now;
        }
        self.after_change(cx);
        cx.notify();
        true
    }

    /// Go back to what was selected before the last [`select_larger`]
    /// (Self::select_larger), or to no selection before the first.
    fn select_smaller(&mut self, cx: &mut Context<Self>) {
        let selected = self.vim.selection(&self.buf);
        let version = self.buf.version();
        let before = self
            .grown
            .as_mut()
            .filter(|grown| grown.version == version && grown.now == selected)
            .and_then(|grown| grown.from.pop());
        let Some((before, cursor)) = before else {
            cx.emit(EditorEvent::Message("Nothing smaller to select".into()));
            return;
        };
        match before {
            Some((start, end)) => self.vim.select(start, end - 1, false, &mut self.buf),
            None => self.vim.set_cursor(cursor, &self.buf),
        }
        let now = self.vim.selection(&self.buf);
        if let Some(grown) = &mut self.grown {
            grown.now = now;
            // Back where it began: the next larger asks again.
            if grown.from.is_empty() {
                self.grown = None;
            }
        }
        self.after_change(cx);
        cx.notify();
    }

    /// What is selected, as offsets: for tests.
    pub fn selected(&self) -> Option<(usize, usize)> {
        self.vim.selection(&self.buf)
    }

    // ---- where the text leads ---------------------------------------------

    /// Go where the text under the cursor leads, as the language server
    /// sees it: the file it names is opened, or the page in the browser.
    /// With the cursor on none, the first after it on its line is taken.
    fn open_link(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (self.lsp.clone(), self.path.clone()) else {
            return;
        };
        let Some(request) = lsp.read(cx).document_links(&path) else {
            let none = "No language server says where the text leads";
            cx.emit(EditorEvent::Message(none.into()));
            return;
        };
        let cursor = self.vim.cursor;
        let version = self.buf.version();
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let links = match request.await {
                Ok(links) => links.unwrap_or_default(),
                Err(error) => {
                    this.update(cx, |_, cx| {
                        cx.emit(EditorEvent::Message(format!("{error:#}")))
                    })
                    .ok();
                    return;
                }
            };
            let link = this.update(cx, |this, _| {
                if this.buf.version() != version || this.vim.cursor != cursor {
                    return None;
                }
                let line_end = this.buf.line_end(this.buf.line_of(cursor));
                let mut on_line: Vec<(Range<usize>, lsp::DocumentLink)> = links
                    .into_iter()
                    .map(|link| {
                        let (start, end) = (link.range.start, link.range.end);
                        (this.offset_from_lsp(start)..this.offset_from_lsp(end), link)
                    })
                    .filter(|(range, _)| range.end > cursor && range.start <= line_end)
                    .collect();
                on_line.sort_by_key(|(range, _)| range.start);
                Some(on_line.into_iter().next().map(|(_, link)| link))
            });
            let Ok(Some(link)) = link else {
                return;
            };
            let Some(mut link) = link else {
                this.update(cx, |_, cx| {
                    cx.emit(EditorEvent::Message("Nothing here leads anywhere".into()))
                })
                .ok();
                return;
            };
            // Where it leads may be said only when asked for.
            if link.target.is_none() {
                let resolve =
                    lsp.read_with(cx, |lsp, _| lsp.resolve_document_link(&path, link.clone()));
                if let Some(resolve) = resolve
                    && let Ok(whole) = resolve.await
                {
                    link = whole;
                }
            }
            this.update(cx, |this, cx| {
                if this.buf.version() != version || this.vim.cursor != cursor {
                    return;
                }
                let Some(target) = link.target else {
                    cx.emit(EditorEvent::Message("Nothing here leads anywhere".into()));
                    return;
                };
                let scheme = target.scheme().map(|s| s.as_str().to_ascii_lowercase());
                match scheme.as_deref() {
                    Some("file") => match uri_to_path(&target) {
                        Some(path) => {
                            let position = link_position(target.fragment().map(|f| f.as_str()));
                            cx.emit(EditorEvent::PushJump(cursor));
                            cx.emit(EditorEvent::OpenLocation { path, position });
                        }
                        None => cx.emit(EditorEvent::Message(format!(
                            "{}: not a file of this machine",
                            target.as_str()
                        ))),
                    },
                    Some("http" | "https" | "mailto") => {
                        cx.emit(EditorEvent::OpenUrl(target.as_str().to_string()))
                    }
                    _ => cx.emit(EditorEvent::Message(format!(
                        "{}: med does not open that",
                        target.as_str()
                    ))),
                }
            })
            .ok();
        }));
    }

    /// Format the file before going on, for a moment at most: a server
    /// that takes its time does not hold up writing the file.
    pub fn format_now(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(request) = self.formatting_request(cx) else {
            return false;
        };
        let executor = cx.foreground_executor().clone();
        match executor.block_with_timeout(FORMAT_TIMEOUT, request) {
            Ok(Ok(Some(edits))) => {
                self.apply_text_edits(&edits, cx);
                true
            }
            _ => false,
        }
    }

    /// Make the first code action of `kind` the servers have for the
    /// whole file, as `source.organizeImports`, before going on, for a
    /// moment at most, as [`format_now`](Self::format_now) does. Only its
    /// edits to this file are made: what a command of it would change, or
    /// what it changes of other files, would come after the file is
    /// written. Whether the file was changed.
    pub fn code_action_now(&mut self, kind: &str, cx: &mut Context<Self>) -> bool {
        let (Some(lsp), Some(path)) = (self.lsp.clone(), self.path.clone()) else {
            return false;
        };
        // Not of a server that never said it has any, which `code_actions`
        // would ask, once all are ready: this waits for its answer.
        if !lsp.read(cx).has_code_actions(&path) {
            return false;
        }
        let end = self.lsp_position(self.buf.max_offset());
        let range = lsp::Range::new(lsp::Position::new(0, 0), end);
        let only = vec![lsp::CodeActionKind::from(kind.to_string())];
        let Some(request) = lsp.read(cx).code_actions(&path, range, Some(only)) else {
            return false;
        };
        let executor = cx.foreground_executor().clone();
        let Ok(actions) = executor.block_with_timeout(FORMAT_TIMEOUT, request) else {
            return false;
        };
        let first = actions
            .into_iter()
            .find_map(|(server, action)| match action {
                lsp::CodeActionOrCommand::CodeAction(action) if action.disabled.is_none() => {
                    Some((server, action))
                }
                _ => None,
            });
        let Some((server, mut action)) = first else {
            return false;
        };
        if held_back(&action)
            && let Some(request) = lsp.read(cx).resolve_code_action(&server, action.clone())
            && let Ok(Some(whole)) = executor.block_with_timeout(FORMAT_TIMEOUT, request)
        {
            action = whole;
        }
        let mut changed = false;
        for (file, edits) in action
            .edit
            .map(crate::lsp::edits_by_file)
            .unwrap_or_default()
        {
            if file == path {
                changed |= self.apply_text_edits(&edits, cx) > 0;
            }
        }
        changed
    }

    /// Ask what can be done about what is under the cursor, or selected.
    fn code_action(&mut self, cx: &mut Context<Self>) {
        self.ask_actions(false, cx);
    }

    /// Fix what is under the cursor, or selected, the way its server
    /// would: the fix a server says is the one to prefer is made at once,
    /// and so is the only fix there is. Otherwise the fixes are listed.
    fn quick_fix(&mut self, cx: &mut Context<Self>) {
        self.ask_actions(true, cx);
    }

    /// Ask for the code actions here, the ones a server prefers first, to
    /// list them; or with `fix` for the fixes alone, to make one at once
    /// when it is clear which.
    fn ask_actions(&mut self, fix: bool, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let cursor = self.vim.cursor;
        let (start, end) = self.vim.selection(&self.buf).unwrap_or((cursor, cursor));
        let range = lsp::Range::new(self.lsp_position(start), self.lsp_position(end));
        let only = fix.then(|| vec![lsp::CodeActionKind::QUICKFIX]);
        let Some(request) = lsp.read(cx).code_actions(path, range, only) else {
            cx.emit(EditorEvent::Message("No language server".into()));
            return;
        };
        let version = self.buf.version();
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let actions = request.await;
            let offered = |(_, action): &(ServerName, lsp::CodeActionOrCommand)| match action {
                lsp::CodeActionOrCommand::CodeAction(action) => action.disabled.is_none(),
                lsp::CodeActionOrCommand::Command(_) => true,
            };
            let preferred = |action: &lsp::CodeActionOrCommand| match action {
                lsp::CodeActionOrCommand::CodeAction(action) => action.is_preferred == Some(true),
                lsp::CodeActionOrCommand::Command(_) => false,
            };
            let mut actions: Vec<_> = actions
                .into_iter()
                .filter(offered)
                .map(|(server, action)| (Some(server), action))
                .collect();
            // Among themselves they stay in the order they came.
            actions.sort_by_key(|(_, action)| !preferred(action));
            this.update(cx, |this, cx| {
                if this.buf.version() != version {
                    return;
                }
                if actions.is_empty() {
                    let none = match fix {
                        true => "No fix here",
                        false => "No code actions here",
                    };
                    cx.emit(EditorEvent::Message(none.into()));
                    return;
                }
                if fix && (actions.len() == 1 || preferred(&actions[0].1)) {
                    let (server, action) = actions.swap_remove(0);
                    this.run_action(server, action, cx);
                    return;
                }
                this.menu = Some(ActionMenu {
                    heading: None,
                    actions: actions.into_iter().map(Offer::of).collect(),
                    selected: 0,
                });
                cx.notify();
            })
            .ok();
        }));
    }

    /// List the answers to what a server of `store` asked, to choose one
    /// from, with one more that is none of them. Closing the list leaves
    /// the question to be answered later.
    pub fn offer_answers(
        &mut self,
        store: Entity<LspStore>,
        question: &crate::lsp::Question,
        cx: &mut Context<Self>,
    ) {
        let answer = |answer: Option<usize>, title: &str| Offer::Answer {
            store: store.clone(),
            question: question.id,
            answer,
            title: title.to_string(),
        };
        let offered = question.answers().enumerate();
        let mut actions: Vec<Offer> = offered.map(|(at, title)| answer(Some(at), title)).collect();
        actions.push(answer(None, NO_ANSWER));
        self.completion = None;
        self.menu = Some(ActionMenu {
            heading: Some(format!("{}: {}", question.server, question.message)),
            actions,
            selected: 0,
        });
        cx.notify();
    }

    /// What the menu's question is, if it is up with one.
    pub fn menu_heading(&self) -> Option<&str> {
        self.menu.as_ref()?.heading.as_deref()
    }

    /// The titles of what is on offer, code actions or answers, if the
    /// menu is up.
    pub fn code_action_titles(&self) -> Vec<String> {
        let title = |offer: &Offer| match offer {
            Offer::Action(_, action) => match &**action {
                lsp::CodeActionOrCommand::CodeAction(action) => action.title.clone(),
                lsp::CodeActionOrCommand::Command(command) => command.title.clone(),
            },
            Offer::Answer { title, .. } => title.clone(),
        };
        self.menu
            .as_ref()
            .map_or_else(Vec::new, |menu| menu.actions.iter().map(title).collect())
    }

    /// Keys while the code actions are listed: they all go to the list.
    fn menu_key(&mut self, key: &Key, cx: &mut Context<Self>) -> bool {
        let Some(menu) = &mut self.menu else {
            return false;
        };
        let count = menu.actions.len();
        match key {
            Key::Char('j') | Key::Down | Key::Ctrl('n') | Key::Tab => {
                menu.selected = (menu.selected + 1) % count;
            }
            Key::Char('k') | Key::Up | Key::Ctrl('p') | Key::BackTab => {
                menu.selected = (menu.selected + count - 1) % count;
            }
            Key::Enter => self.accept_action(cx),
            Key::Char(digit @ '1'..='9') if (*digit as usize - '1' as usize) < count => {
                menu.selected = *digit as usize - '1' as usize;
                self.accept_action(cx);
            }
            _ => self.menu = None,
        }
        cx.notify();
        true
    }

    fn accept_action(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        match menu.actions.into_iter().nth(menu.selected) {
            Some(Offer::Action(server, action)) => self.run_action(server, *action, cx),
            Some(Offer::Answer {
                store,
                question,
                answer,
                ..
            }) => {
                // Its server may have ended, or taken the question back.
                let waited = store.update(cx, |store, cx| store.reply(question, answer, cx));
                if !waited {
                    let gone = "Nothing waits for that answer any more";
                    cx.emit(EditorEvent::Message(gone.into()));
                }
            }
            None => {}
        }
    }

    /// Do what a code action is for. One that may have come without its
    /// edit ([`held_back`]) is first asked whole of the server that
    /// offered it, if that server holds edits back; it is not run if the
    /// text changed meanwhile.
    fn run_action(
        &mut self,
        server: Option<ServerName>,
        action: lsp::CodeActionOrCommand,
        cx: &mut Context<Self>,
    ) {
        let resolve = match (&action, &self.lsp, &server) {
            (lsp::CodeActionOrCommand::CodeAction(action), Some(lsp), Some(server))
                if held_back(action) =>
            {
                let request = lsp.read(cx).resolve_code_action(server, action.clone());
                request.map(|request| (request, action.clone()))
            }
            _ => None,
        };
        let Some((request, held_back)) = resolve else {
            self.finish_action(server, action, cx);
            return;
        };
        let version = self.buf.version();
        self.request_task = Some(cx.spawn(async move |this, cx| {
            // A server that fails to say more has said all there is.
            let whole = request.await.unwrap_or(held_back);
            this.update(cx, |this, cx| {
                if this.buf.version() != version {
                    let changed = "The text changed: the action was not run";
                    cx.emit(EditorEvent::Message(changed.into()));
                    return;
                }
                this.finish_action(server, lsp::CodeActionOrCommand::CodeAction(whole), cx);
            })
            .ok();
        }));
    }

    /// Make the edit of a code action, and run its command.
    fn finish_action(
        &mut self,
        server: Option<ServerName>,
        action: lsp::CodeActionOrCommand,
        cx: &mut Context<Self>,
    ) {
        let (edit, command) = match action {
            lsp::CodeActionOrCommand::CodeAction(action) => (action.edit, action.command),
            lsp::CodeActionOrCommand::Command(command) => (None, Some(command)),
        };
        if let Some(edit) = edit {
            cx.emit(EditorEvent::WorkspaceEdit(edit));
        }
        let Some(command) = command else {
            return;
        };
        self.run_server_command(server, command, cx);
    }

    /// Run a command a server gave, with a code action, a lens or a
    /// completion: med runs the ones it knows itself, and `server`, or
    /// else the first that runs commands, is asked to run the rest.
    fn run_server_command(
        &mut self,
        server: Option<ServerName>,
        command: lsp::Command,
        cx: &mut Context<Self>,
    ) {
        // One med runs itself.
        match crate::lsp::client_command(&command) {
            Some(Ok(crate::lsp::ClientCommand::Complete)) => {
                self.request_completion(None, cx);
                return;
            }
            Some(Ok(crate::lsp::ClientCommand::Signature)) => {
                self.request_signature(SignatureFor::Asked, cx);
                return;
            }
            Some(Ok(crate::lsp::ClientCommand::Locations(locations))) => {
                Self::go_to(locations, self.vim.cursor, "places", cx);
                return;
            }
            Some(Ok(crate::lsp::ClientCommand::Run { command, cwd })) => {
                cx.emit(EditorEvent::Run { command, cwd });
                return;
            }
            Some(Err(problem)) => {
                cx.emit(EditorEvent::Message(problem));
                return;
            }
            None => {}
        }
        // What the command edits comes back through the server.
        if let (Some(lsp), Some(path)) = (&self.lsp, &self.path) {
            lsp.read(cx)
                .execute_command(path, server.as_deref(), command);
        }
    }

    /// List the lenses of the file to run one: the commands a language
    /// server puts above a function or a type, such as running a test.
    /// The one nearest above the cursor is chosen first.
    fn code_lens(&mut self, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let Some(request) = lsp.read(cx).code_lenses(path) else {
            cx.emit(EditorEvent::Message("No language server".into()));
            return;
        };
        let line = self.buf.line_of(self.vim.cursor) as u32;
        let version = self.buf.version();
        self.request_task = Some(cx.spawn(async move |this, cx| {
            let lenses = request.await;
            this.update(cx, |this, cx| {
                if this.buf.version() != version {
                    return;
                }
                if lenses.is_empty() {
                    cx.emit(EditorEvent::Message("No lenses in this file".into()));
                    return;
                }
                let selected = lenses
                    .iter()
                    .rposition(|(_, lens)| lens.range.start.line <= line)
                    .unwrap_or(0);
                let actions = lenses
                    .into_iter()
                    .filter_map(|(server, lens)| {
                        let mut command = lens.command?;
                        command.title = format!("{}: {}", lens.range.start.line + 1, command.title);
                        let command = lsp::CodeActionOrCommand::Command(command);
                        Some(Offer::of((Some(server), command)))
                    })
                    .collect();
                this.menu = Some(ActionMenu {
                    heading: None,
                    actions,
                    selected,
                });
                cx.notify();
            })
            .ok();
        }));
    }

    /// Ask for the signature of what is being called at the cursor. The
    /// server is told why, and what it said last if that is still shown:
    /// it may keep to the signature chosen then.
    fn request_signature(&mut self, why: SignatureFor, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let (trigger_kind, trigger_character) = match why {
            SignatureFor::Asked => (lsp::SignatureHelpTriggerKind::INVOKED, None),
            SignatureFor::Typed(c) => (
                lsp::SignatureHelpTriggerKind::TRIGGER_CHARACTER,
                Some(c.to_string()),
            ),
            SignatureFor::Changed => (lsp::SignatureHelpTriggerKind::CONTENT_CHANGE, None),
        };
        let shown = self.signature.as_ref().and(self.signature_said.clone());
        let context = lsp::SignatureHelpContext {
            trigger_kind,
            trigger_character,
            is_retrigger: shown.is_some(),
            active_signature_help: shown,
        };
        let Some(request) = lsp.read(cx).signature_help(path, position, context) else {
            return;
        };
        let version = self.buf.version();
        self.signature_task = Some(cx.spawn(async move |this, cx| {
            let help = request.await.ok().flatten();
            this.update(cx, |this, cx| {
                if this.buf.version() == version && this.vim.mode == Mode::Insert {
                    this.signature = help.clone().and_then(signature_of);
                    this.signature_said = help;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Put up what a language server would have answered with.
    #[cfg(test)]
    pub(crate) fn offer(
        &mut self,
        actions: Vec<lsp::CodeActionOrCommand>,
        signature: Option<lsp::SignatureHelp>,
        cx: &mut Context<Self>,
    ) {
        self.menu = (!actions.is_empty()).then_some(ActionMenu {
            heading: None,
            actions: actions
                .into_iter()
                .map(|action| Offer::of((None, action)))
                .collect(),
            selected: 0,
        });
        self.signature = signature.and_then(signature_of);
        cx.notify();
    }

    /// The signature being shown, and the parameter the cursor is at.
    pub fn signature_text(&self) -> Option<(&str, Option<&str>)> {
        let signature = self.signature.as_ref()?;
        let active = signature
            .active
            .clone()
            .and_then(|range| signature.label.get(range));
        Some((signature.label.as_str(), active))
    }

    // ---- completion ----------------------------------------------------

    fn word_start(&self, cursor: usize) -> usize {
        let line_start = self.buf.line_start(self.buf.line_of(cursor));
        let mut start = cursor;
        while start > line_start && is_ident(self.buf.char_at(start - 1)) {
            start -= 1;
        }
        start
    }

    fn request_completion(&mut self, trigger: Option<char>, cx: &mut Context<Self>) {
        let (Some(lsp), Some(path)) = (&self.lsp, &self.path) else {
            return;
        };
        let position = self.lsp_position(self.vim.cursor);
        let Some(request) = lsp.read(cx).completion(path, position, trigger) else {
            return;
        };
        let version = self.buf.version();
        self.completion_task = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            let servers = answer.servers;
            let (ranks, items): (Vec<usize>, Vec<lsp::CompletionItem>) =
                answer.items.into_iter().unzip();
            if items.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                if this.buf.version() != version || this.vim.mode != Mode::Insert {
                    return;
                }
                let start = this.word_start(this.vim.cursor);
                this.completion = Some(CompletionMenu {
                    items,
                    servers,
                    ranks,
                    filtered: Vec::new(),
                    selected: 0,
                    start,
                    docs: HashMap::new(),
                    doc_asked: None,
                });
                this.refresh_completion();
                this.want_completion_doc(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    // ---- the places of a snippet ------------------------------------------

    /// Make the other ranges of the place being filled in have the text of
    /// the one typed in, if they do not. Whether there was anything to do.
    fn mirror_snippet(&mut self) -> bool {
        let Some(session) = &self.snippet else {
            return false;
        };
        let stop = &session.stops[session.current];
        let Some(typed) = stop.first() else {
            return false;
        };
        let text = self.buf.slice_string(typed.clone());
        let mut stale: Vec<Range<usize>> = stop[1..]
            .iter()
            .filter(|range| self.buf.slice_string((*range).clone()) != text)
            .cloned()
            .collect();
        if stale.is_empty() {
            return false;
        }
        // The last first, for the ones before to stay where they are.
        stale.sort_by_key(|range| std::cmp::Reverse(range.start));
        let len = text.chars().count() as isize;
        for range in stale {
            if range.end <= self.vim.cursor {
                let cursor = self.vim.cursor as isize + len - range.len() as isize;
                self.vim.cursor = cursor.max(0) as usize;
            }
            self.buf.edit(range, &text);
        }
        true
    }

    /// Go `step` places on in the snippet, or back. At its last place it
    /// is done with.
    fn snippet_jump(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(session) = &mut self.snippet else {
            return;
        };
        let last = session.stops.len() - 1;
        let next = (session.current as isize + step).clamp(0, last as isize) as usize;
        session.current = next;
        session.fresh = true;
        let target = session.stops[next]
            .first()
            .map_or(self.vim.cursor, |r| r.start);
        if next == last {
            self.snippet = None;
        }
        self.vim.cursor = target;
        self.completion = None;
        self.after_change(cx);
        // What is being called follows the cursor to its next argument.
        if self.signature.is_some() {
            self.request_signature(SignatureFor::Changed, cx);
        }
    }

    /// `Tab` and `S-Tab` while a snippet is being filled in, and nothing
    /// else wants them. Returns true if consumed.
    fn snippet_key(&mut self, key: &Key, cx: &mut Context<Self>) -> bool {
        if self.snippet.is_none() || self.vim.mode != Mode::Insert {
            return false;
        }
        match key {
            Key::Tab => self.snippet_jump(1, cx),
            Key::BackTab => self.snippet_jump(-1, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// What is typed (`key`, or text when `None`) at the start of a
    /// placeholder the snippet put there takes its place: the placeholder
    /// goes first. Returns true if that was all the key was to do, as a
    /// backspace's is.
    fn type_over_placeholder(&mut self, key: Option<&Key>, cx: &mut Context<Self>) -> bool {
        let Some(session) = &mut self.snippet else {
            return false;
        };
        if self.vim.mode != Mode::Insert || !session.fresh {
            return false;
        }
        let typed = session.stops[session.current].first().cloned();
        let Some(range) = typed.filter(|r| !r.is_empty() && r.start == self.vim.cursor) else {
            return false;
        };
        let consumed = match key {
            None | Some(Key::Char(_) | Key::Text(_)) => false,
            Some(Key::Backspace | Key::Delete) => true,
            Some(_) => return false,
        };
        session.fresh = false;
        self.buf.edit(range, "");
        self.after_change(cx);
        consumed
    }

    /// The places of the snippet being filled in, and which one the
    /// cursor is at.
    pub fn snippet_places(&self) -> Option<(usize, Vec<Vec<Range<usize>>>)> {
        self.snippet
            .as_ref()
            .map(|session| (session.current, session.stops.clone()))
    }

    /// Open the menu with `items`, as an answer from a server would.
    #[cfg(test)]
    pub(crate) fn show_completions(&mut self, items: Vec<lsp::CompletionItem>) {
        let start = self.word_start(self.vim.cursor);
        self.completion = Some(CompletionMenu {
            servers: Vec::new(),
            ranks: vec![0; items.len()],
            items,
            filtered: Vec::new(),
            selected: 0,
            start,
            docs: HashMap::new(),
            doc_asked: None,
        });
        self.refresh_completion();
    }

    /// What the item chosen in the completion menu says of itself at
    /// length, as Markdown, if the menu is up and it says anything.
    pub fn completion_doc_text(&self) -> Option<String> {
        let menu = self.completion.as_ref()?;
        let index = *menu.filtered.get(menu.selected)?;
        let known = menu.docs.get(&index).cloned().flatten();
        known.or_else(|| completion_doc(&menu.items[index]))
    }

    /// Ask the server of the item chosen in the completion menu what it
    /// says of it at length, once it has been the one chosen for a
    /// moment, if the item came without that and was not asked about.
    fn want_completion_doc(&mut self, cx: &mut Context<Self>) {
        let (Some(menu), Some(lsp)) = (&mut self.completion, &self.lsp) else {
            return;
        };
        let Some(&index) = menu.filtered.get(menu.selected) else {
            return;
        };
        let item = &menu.items[index];
        let known = item.documentation.is_some() || menu.docs.contains_key(&index);
        if known || menu.doc_asked == Some(index) {
            return;
        }
        let Some(server) = menu.servers.get(menu.ranks[index]) else {
            return;
        };
        let Some(request) = lsp.read(cx).resolve_completion(server, item.clone()) else {
            return;
        };
        menu.doc_asked = Some(index);
        // One asked about before is not waited for: its task is dropped,
        // and so its request is taken back.
        self.doc_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COMPLETION_DOC_DELAY).await;
            let whole = request.await;
            this.update(cx, |this, cx| {
                let Some(menu) = &mut this.completion else {
                    return;
                };
                if menu.doc_asked != Some(index) {
                    return;
                }
                menu.doc_asked = None;
                menu.docs
                    .insert(index, whole.as_ref().and_then(completion_doc));
                cx.notify();
            })
            .ok();
        }));
    }

    /// Re-filter the open menu against what is typed now; close it when the
    /// cursor has left the word or nothing matches.
    fn refresh_completion(&mut self) {
        let Some(menu) = &mut self.completion else {
            return;
        };
        let cursor = self.vim.cursor;
        if self.vim.mode != Mode::Insert
            || cursor < menu.start
            || self.buf.line_of(cursor) != self.buf.line_of(menu.start)
        {
            self.completion = None;
            return;
        }
        let typed = self.buf.slice_string(menu.start..cursor);
        if !typed.chars().all(is_ident) {
            self.completion = None;
            return;
        }
        // blink.cmp's matcher, with its default of one typo per four
        // typed characters. An empty needle matches everything at score 0.
        let haystacks: Vec<&str> = menu
            .items
            .iter()
            .map(|item| item.filter_text.as_deref().unwrap_or(&item.label))
            .collect();
        let config = frizbee::Config {
            max_typos: Some((typed.len() / 4) as u16),
            ..frizbee::Config::default()
        };
        let matches = frizbee::Matcher::new(typed.as_str(), &config).match_list(&haystacks);
        // Best score first; among equals the server asked first, then that
        // server's `sort_text`: one server's cannot be weighed against
        // another's.
        let mut scored: Vec<(std::cmp::Reverse<u16>, usize, &str, usize)> = matches
            .into_iter()
            .map(|m| {
                let index = m.index as usize;
                let item = &menu.items[index];
                let order = item.sort_text.as_deref().unwrap_or(&item.label);
                (std::cmp::Reverse(m.score), menu.ranks[index], order, index)
            })
            .collect();
        scored.sort();
        let filtered: Vec<usize> = scored.into_iter().map(|(_, _, _, i)| i).take(200).collect();
        if filtered.is_empty() {
            self.completion = None;
        } else {
            menu.selected = menu.selected.min(filtered.len() - 1);
            menu.filtered = filtered;
        }
    }

    /// Keys the completion menu takes for itself. Returns true if consumed.
    fn completion_key(&mut self, key: &Key, cx: &mut Context<Self>) -> bool {
        let Some(menu) = &mut self.completion else {
            return false;
        };
        let count = menu.filtered.len();
        match key {
            Key::Ctrl('n') | Key::Down => menu.selected = (menu.selected + 1) % count,
            Key::Ctrl('p') | Key::Up | Key::BackTab => {
                menu.selected = (menu.selected + count - 1) % count
            }
            Key::Tab | Key::Enter => self.accept_completion(cx),
            Key::Ctrl('e') => self.completion = None,
            _ => return false,
        }
        self.want_completion_doc(cx);
        cx.notify();
        true
    }

    fn accept_completion(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.completion.take() else {
            return;
        };
        let Some(&index) = menu.filtered.get(menu.selected) else {
            return;
        };
        let item = &menu.items[index];
        // What else goes with it, if it does not say: asked of its server
        // before the text changes under what the item was made for.
        (self.completed, self.resolve_task) = (None, None);
        let resolve = match (&self.lsp, menu.servers.get(menu.ranks[index])) {
            (Some(lsp), Some(server)) if item.additional_text_edits.is_none() => {
                lsp.read(cx).resolve_completion(server, item.clone())
            }
            _ => None,
        };
        // What it is to have run once it is in, by the server it is from.
        let then = item.command.clone();
        let from = menu.servers.get(menu.ranks[index]).cloned();
        let cursor = self.vim.cursor;
        let (start, text) = match &item.text_edit {
            Some(lsp::CompletionTextEdit::Edit(edit)) => (
                self.offset_from_lsp(edit.range.start),
                edit.new_text.clone(),
            ),
            Some(lsp::CompletionTextEdit::InsertAndReplace(edit)) => (
                self.offset_from_lsp(edit.insert.start),
                edit.new_text.clone(),
            ),
            None => (
                menu.start,
                item.insert_text
                    .clone()
                    .unwrap_or_else(|| item.label.clone()),
            ),
        };
        let start = start.min(cursor);
        // A snippet is its text, with the cursor at the first place to
        // fill in.
        let (text, at, places) = if item.insert_text_format == Some(lsp::InsertTextFormat::SNIPPET)
        {
            let line = self.buf.line_string(self.buf.line_of(start));
            let indent: String = line
                .chars()
                .take_while(|c| matches!(c, ' ' | '\t'))
                .collect();
            let unit = self.vim_lang.indent_unit();
            let expanded = crate::snippet::reindent(crate::snippet::expand(&text), &indent, &unit);
            let at = expanded.cursor();
            let places = expanded.has_places().then_some(expanded.stops);
            (expanded.text, at, places)
        } else {
            let at = text.chars().count();
            (text, at, None)
        };
        // Resolve extra edits (auto-imports) before the buffer shifts.
        let mut extra: Vec<(usize, usize, String)> = item
            .additional_text_edits
            .iter()
            .flatten()
            .map(|edit| {
                (
                    self.offset_from_lsp(edit.range.start),
                    self.offset_from_lsp(edit.range.end),
                    edit.new_text.clone(),
                )
            })
            .collect();
        extra.sort_by_key(|edit| std::cmp::Reverse(edit.0));

        self.buf.edit(start..cursor, &text);
        let mut new_cursor = start + at;
        for (s, e, text) in extra {
            if e <= start {
                self.buf.edit(s..e, &text);
                new_cursor = new_cursor + text.chars().count() - (e - s);
            }
        }
        self.vim.cursor = new_cursor;
        self.after_change(cx);
        // Its places, to go through with `Tab`; ones of a snippet put in
        // before are done with.
        if let Some(stops) = places {
            let base = new_cursor - at;
            let stops = stops
                .into_iter()
                .map(|stop| {
                    stop.into_iter()
                        .map(|r| base + r.start..base + r.end)
                        .collect()
                })
                .collect();
            self.snippet = Some(SnippetSession {
                stops,
                current: 0,
                fresh: true,
            });
            if self.mirror_snippet() {
                self.after_change(cx);
            }
        }
        if item.additional_text_edits.is_none() {
            let start = new_cursor - at;
            self.completed = Some(Completed {
                start,
                text: self.buf.slice_string(start..new_cursor),
            });
        }
        if let Some(resolve) = resolve {
            self.resolve_task = Some(cx.spawn(async move |this, cx| {
                let edits = resolve.await.and_then(|item| item.additional_text_edits);
                this.update(cx, |this, cx| {
                    this.finish_completion(&edits.unwrap_or_default(), cx);
                })
                .ok();
            }));
        }
        // A call put in with the cursor in its parentheses: what it takes.
        let before = new_cursor.checked_sub(1).map(|at| self.buf.char_at(at));
        let typed = match (&self.lsp, &self.path, before) {
            (Some(lsp), Some(path), Some(c)) => lsp
                .read(cx)
                .signature_triggers(path)
                .contains(&c)
                .then_some(c),
            _ => None,
        };
        if let Some(typed) = typed {
            self.request_signature(SignatureFor::Typed(typed), cx);
        }
        if let Some(command) = then {
            self.run_server_command(from, command, cx);
        }
    }

    /// Make the `edits` the server of the completion last put in said go
    /// with it, once asked: the import of what it names. Only those before
    /// it, as of the ones an item comes with; none if what was put in is
    /// no longer there, or the text before it has changed since.
    pub(crate) fn finish_completion(&mut self, edits: &[lsp::TextEdit], cx: &mut Context<Self>) {
        let Some(done) = self.completed.take() else {
            return;
        };
        let end = done.start + done.text.chars().count();
        if end > self.buf.len_chars() || self.buf.slice_string(done.start..end) != done.text {
            return;
        }
        let before: Vec<lsp::TextEdit> = edits
            .iter()
            .filter(|edit| self.offset_from_lsp(edit.range.end) <= done.start)
            .cloned()
            .collect();
        let cursor = self.vim.cursor;
        let (applied, moved) = apply_edits(&mut self.buf, &before, cursor);
        if applied == 0 {
            return;
        }
        // A menu open by now is for a word after it, which moved as the
        // cursor did.
        if let Some(menu) = &mut self.completion {
            menu.start = (menu.start + moved).saturating_sub(cursor);
        }
        self.vim.place_cursor(moved, &self.buf);
        self.after_change(cx);
    }

    // ---- input ---------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.key_of(&event.keystroke) else {
            return;
        };
        cx.stop_propagation();
        self.press(key, cx);
    }

    /// A keystroke as the engine's key, or `None` for one that is left
    /// to the input method.
    pub(crate) fn key_of(&self, keystroke: &Keystroke) -> Option<Key> {
        // The name of a register after `ctrl-r` is a key as in normal
        // mode: an input method would start to compose with it.
        let mode = match self.vim.awaits_register() {
            true => Mode::Normal,
            false => self.vim.mode,
        };
        translate_key(keystroke, mode)
    }

    /// A key press as the user makes it: the menus get first refusal, then
    /// completion on the `:` line, then the vim engine.
    pub fn press(&mut self, key: Key, cx: &mut Context<Self>) {
        if !self.menu_key(&key, cx)
            && !self.completion_key(&key, cx)
            && !self.snippet_key(&key, cx)
            && !self.cmdline_complete(&key, cx)
            && !self.type_over_placeholder(Some(&key), cx)
        {
            // With no snippet to go back through, as it was: a tab.
            let key = match key {
                Key::BackTab if self.vim.mode.is_insert() => Key::Tab,
                key => key,
            };
            let new_line = matches!(key, Key::Enter) && self.vim.mode == Mode::Insert;
            self.handle_key(key, cx);
            if new_line {
                self.format_typed('\n', cx);
            }
        }
    }

    /// `Tab` and `S-Tab` on the `:` line. Returns true if consumed.
    fn cmdline_complete(&mut self, key: &Key, cx: &mut Context<Self>) -> bool {
        let forward = match key {
            Key::Tab => true,
            Key::BackTab => false,
            _ => return false,
        };
        let Some((':', line)) = self.vim.cmdline() else {
            return false;
        };
        let line = line.to_string();
        let previous = self.cmdline_completion.take();
        let commands = cx.global::<Commands>();
        // With nothing to complete, the key does nothing: a tab in a
        // command is never what was meant.
        if let Some((shown, state)) = crate::cmdline::Completion::step(
            previous,
            &line,
            forward,
            self.root.as_deref(),
            commands,
        ) {
            self.cmdline_completion = state;
            self.vim.set_cmdline_text(shown);
            self.after_change(cx);
        }
        true
    }

    /// The `:` line's matches and the one on it, while `Tab` is going
    /// through them; once the line is typed on, they are gone.
    pub fn cmdline_matches(&self) -> Option<(&[String], Option<usize>)> {
        let (_, line) = self.vim.cmdline()?;
        let (matches, selected, _) = self.cmdline_completion.as_ref()?.menu(line)?;
        Some((matches, selected))
    }

    /// Where on the window the `:` line's word being completed starts, as
    /// the bar last drew it. `None` with no `(caret)` to go by.
    pub(crate) fn cmdline_word_x(&self) -> Option<Pixels> {
        let (_, line) = self.vim.cmdline()?;
        let (_, _, start) = self.cmdline_completion.as_ref()?.menu(line)?;
        let (before, left, shaped) = self.cmdline_drawn.as_ref()?;
        // What comes before the word is as it was drawn: `Tab` changes
        // only the word.
        (before.get(..start)? == line.get(..start)?).then(|| *left + shaped.x_for_index(start))
    }

    /// Labels of the completion menu's entries, best match first.
    pub fn completion_labels(&self) -> Vec<String> {
        self.completion.as_ref().map_or_else(Vec::new, |menu| {
            menu.filtered
                .iter()
                .map(|&index| menu.items[index].label.clone())
                .collect()
        })
    }

    /// The hover popup's markdown, if it is showing.
    pub fn hover_text(&self) -> Option<&str> {
        self.hover.as_deref()
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if self.vim.mode.is_insert() || self.vim.mode == Mode::Command {
            self.with_vim(cx, |vim, ctx| vim.paste(&text, ctx));
            self.after_change(cx);
        } else {
            self.feed_keys([Key::Char('"'), Key::Char('+'), Key::Char('P')], cx);
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if self.vim.mode.is_visual() {
            self.handle_key(Key::Char('y'), cx);
        }
    }

    fn offset_at(&self, position: Point<Pixels>, window: &Window) -> Option<usize> {
        let m = self.metrics.as_ref()?;
        // The line, and the row of it, under the pointer.
        let (line, row) = if self.by_rows() {
            let rows = ((position.y - m.text_origin.y) / m.line_height).max(0.) as usize;
            self.rows_on(self.top(), rows)
        } else {
            let row = (position.y - m.text_origin.y) / m.line_height + self.scroll_top;
            ((row.max(0.) as usize).min(self.buf.last_line()), 0)
        };
        let breaks = self.breaks(line);
        let (display, offsets, _) = self.display_line(line);
        let run = TextRun {
            len: display.len(),
            font: m.font.clone(),
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let mut shaped = window
            .text_system()
            .shape_line(display.into(), m.font_size, &[run], None);
        if self.view.is_some() {
            on_cells(&mut shaped, m.char_width);
        }
        // The x in the line laid out on one row: where the row starts in it.
        let row_x = shaped.x_for_index(offsets[breaks[row]] as usize);
        let x = (position.x - m.text_origin.x + self.scroll_left).max(px(0.)) + row_x;
        let index = shaped.closest_index_for_x(x) as u32;
        let col = offsets.partition_point(|&b| b <= index).saturating_sub(1);
        // Past the end of a row is its last char, not the next row's first.
        let col = match breaks.get(row + 1) {
            Some(&next) => col.min(next - 1),
            None => col,
        };
        Some(self.buf.line_start(line) + col)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        // On a scope's first line standing at the top: to that line, put
        // where it stood.
        let header = self
            .sticky
            .iter()
            .find(|header| header.bounds.contains(&event.position))
            .map(|header| (header.line, header.row));
        if let Some((line, row)) = header {
            self.hover = None;
            self.completion = None;
            self.menu = None;
            let blanks = self
                .buf
                .line(line)
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .count();
            let offset = self.buf.line_start(line) + blanks.min(self.buf.line_len(line));
            self.vim.set_cursor(offset, &self.buf);
            self.set_top(self.rows_back((line, 0), row));
            self.after_change(cx);
            return;
        }
        let Some(offset) = self.offset_at(event.position, window) else {
            return;
        };
        self.hover = None;
        self.completion = None;
        self.menu = None;
        // On git's mark, between the number and the text: the cursor to
        // the line, and programs told.
        let git_mark = self.metrics.as_ref().is_some_and(|m| {
            let x = event.position.x;
            x < m.text_origin.x && x >= m.text_origin.x - m.char_width
        });
        let line = self.buf.line_of(offset);
        if git_mark && event.click_count == 1 && self.git_hunk_at(line, cx).is_some() {
            self.vim.set_cursor(offset, &self.buf);
            self.after_change(cx);
            cx.emit(EditorEvent::GitMarkClicked(line));
            return;
        }
        match event.click_count {
            2 => {
                if let Some((s, e)) = med_vim::motion::word_under_cursor(&self.buf, offset) {
                    self.vim.select(s, e - 1, false, &mut self.buf);
                }
            }
            3 => self.vim.select(offset, offset, true, &mut self.buf),
            _ => {
                self.vim.set_cursor(offset, &self.buf);
                self.drag_anchor = Some(self.vim.cursor);
            }
        }
        self.after_change(cx);
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(anchor) = self.drag_anchor else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag_anchor = None;
            return;
        }
        let Some(offset) = self.offset_at(event.position, window) else {
            return;
        };
        if offset != anchor || self.vim.mode.is_visual() {
            self.vim.select(anchor, offset, false, &mut self.buf);
            self.after_change(cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag_anchor = None;
    }

    fn on_scroll_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &self.metrics else {
            return;
        };
        let delta = event.delta.pixel_delta(m.line_height);
        if self.by_rows() {
            if self.wrap_cells.is_none() {
                self.scroll_left = (self.scroll_left - delta.x).max(px(0.));
            }
            self.scroll_left = self.scroll_left.min(self.max_scroll_left());
            // By whole rows, what is left over kept for the next turn.
            self.wheel_rows -= delta.y / m.line_height;
            let rows = self.wheel_rows.trunc();
            self.wheel_rows -= rows;
            let top = self.top();
            let top = if rows < 0. {
                self.rows_back(top, -rows as usize)
            } else {
                self.rows_on(top, rows as usize)
            };
            self.set_top(top);
            self.hover = None;
            cx.notify();
            return;
        }
        let max = self.buf.last_line() as f32;
        self.scroll_top = (self.scroll_top - delta.y / m.line_height).clamp(0., max);
        self.scroll_left = (self.scroll_left - delta.x)
            .min(self.max_scroll_left())
            .max(px(0.));
        self.hover = None;
        cx.notify();
    }

    // ---- painting ------------------------------------------------------

    fn layout_frame(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Frame {
        let settings = cx.global::<Settings>().clone();
        let relative_number = self.relative_number(cx);
        let cursor_line_shown = self.cursor_line(cx);
        let color_columns = self.color_columns(cx);
        let theme = cx.theme();
        let (bg, fg, muted) = (theme.background, theme.foreground, theme.muted_foreground);
        let selection_bg = theme.selection;
        let caret = theme.caret;
        let caret_inactive = crate::theme::med_color(MedColor::CursorInactive, cx);
        let highlight = theme.highlight_theme.clone();
        let line_number_color = highlight.style.editor_line_number.unwrap_or(muted);
        let active_line_bg = highlight
            .style
            .editor_active_line
            .unwrap_or(theme.secondary.opacity(0.5));
        // Med's own colors: theme.rs works them out.
        let med = |color: MedColor| crate::theme::med_color(color, cx);
        let color_column_bg = med(MedColor::ColorColumn);
        let guide_color = med(MedColor::IndentGuide);
        let block_guide_color = med(MedColor::IndentGuideActive);
        // A closed fold: behind the count of its lines, and its sign.
        let fold_bg = med(MedColor::Fold);
        let fold_sign = SharedString::new_static("▸");
        let indent_guides = self.indent_guides(cx);
        let whitespace = self.whitespace(cx);
        let sticky_scroll = self.sticky_scroll(cx);
        let sticky_edge_color = theme.border;
        let diag_colors = [
            med(MedColor::DiagnosticError),
            med(MedColor::DiagnosticWarning),
            med(MedColor::DiagnosticInfo),
            med(MedColor::DiagnosticHint),
        ];
        let git_added = med(MedColor::GitAdded);
        let git_modified = med(MedColor::GitModified);
        let git_deleted = med(MedColor::GitDeleted);
        let git_hunks = match self.git_gutter(cx) {
            true => self.git_hunks.clone(),
            false => Vec::new(),
        };
        let search_bg = med(MedColor::Search);
        // What `motion.flash` found: the place `enter` goes to stands out
        // among the others, and a label from everything.
        let flash_target_bg = med(MedColor::FlashTarget);
        let (label_bg, label_fg) = (
            med(MedColor::FlashLabel),
            med(MedColor::FlashLabelForeground),
        );
        let scrollbar_color = theme.scrollbar_thumb;
        let base_font = settings.editor_font_with(&theme.mono_font_family, self.ligatures(cx));
        let font_size = px(settings.font_size);
        let line_height = px((settings.font_size * settings.line_height).round());
        let text_system = window.text_system().clone();
        let plain = |len: usize, color: Hsla| TextRun {
            len,
            font: base_font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let char_width = text_system
            .shape_line("0".into(), font_size, &[plain(1, fg)], None)
            .width;
        // The marks of blanks, laid out once for every one.
        let whitespace_marks = whitespace.then(|| {
            let color = med(MedColor::Whitespace);
            WHITESPACE_MARKS.map(|glyph| {
                let run = plain(glyph.len(), color);
                text_system.shape_line(glyph.into(), font_size, &[run], None)
            })
        });

        // A program's view is on a grid of cells, as it was laid out.
        let on_grid = self.view.is_some();
        let buf = &self.buf;
        let line_count = buf.line_count();
        let digits = line_count.to_string().len().max(3);
        let gutter_width = char_width * (digits as f32 + 3.);
        let text_origin = point(bounds.left() + gutter_width, bounds.top());
        let text_width = (bounds.size.width - gutter_width).max(px(0.));
        let visible = ((bounds.size.height / line_height).floor() as usize).max(1);
        let text_bounds = Bounds::new(text_origin, size(text_width, bounds.size.height));

        // Wrapped, a row has as many whole cells as fit.
        let wrap_cells = self
            .wrap(cx)
            .then(|| ((text_width / char_width).floor() as usize).max(1));
        let first_layout = self.visible_lines != visible
            || self.metrics.is_none()
            || self.wrap_cells != wrap_cells;
        self.visible_lines = visible;
        self.wrap_cells = wrap_cells;
        // Not where lines wrap: rows are as wide as their text.
        self.show_hints = self.inlay_hints_on(cx) && wrap_cells.is_none();
        self.show_lenses = self.code_lens_on(cx) && wrap_cells.is_none();
        self.metrics = Some(Metrics {
            text_origin,
            text_width,
            line_height,
            char_width,
            font_size,
            font: base_font.clone(),
        });
        // The room a program's view has, told once the frame is laid out.
        let columns = (text_width / char_width).floor().clamp(1., u16::MAX as f32) as u16;
        let room = (columns, visible.min(u16::MAX as usize) as u16);
        self.scroll_top = self.scroll_top.clamp(0., (line_count - 1) as f32);
        let by_rows = self.by_rows();
        if by_rows {
            // Whole lines and rows of them: the wheel keeps its own part.
            // The first is on screen, not in a closed fold.
            self.scroll_top = self.scroll_top.floor();
            let (top, _) = self.top();
            if self.hidden.is_hidden(top) {
                self.set_top((self.hidden.shown(top), 0));
            }
            self.top_row = self.top_row.min(self.rows(self.top().0) - 1);
            if wrap_cells.is_some() {
                self.scroll_left = px(0.);
            }
        } else {
            self.top_row = 0;
        }
        if first_layout {
            self.ensure_cursor_visible(cx);
        }
        // Not past the widest line in sight, so that the text cannot be
        // scrolled out of the view.
        self.scroll_left = self.scroll_left.min(self.max_scroll_left());
        let buf = &self.buf;

        let first = self.scroll_top.floor() as usize;
        let hidden = &self.hidden;
        // The lines that may be drawn: those not in closed folds, from the
        // first, as many as the view could show.
        let mut shown = vec![first];
        while shown.len() < visible + 2 {
            match hidden.next(shown[shown.len() - 1], line_count - 1) {
                Some(next) => shown.push(next),
                None => break,
            }
        }
        let last = shown[shown.len() - 1] + 1;
        // Of lines that follow each other: the hidden ones not looked at.
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for &line in &shown {
            match spans.last_mut() {
                Some(span) if span.1 + 1 == line => span.1 = line,
                _ => spans.push((line, line)),
            }
        }
        let y0 = match by_rows {
            true => bounds.top() - line_height * self.top_row as f32,
            false => bounds.top() - line_height * self.scroll_top.fract(),
        };
        let scroll_left = self.scroll_left;

        let (mut captures, mut styles) = match &self.syntax {
            Some(syntax) => (
                spans
                    .iter()
                    .flat_map(|&(from, to)| {
                        let start = buf.char_to_byte(buf.line_start(from));
                        let end = buf.char_to_byte(buf.line_end(to));
                        syntax.captures(buf, start..end)
                    })
                    .collect(),
                syntax
                    .capture_names()
                    .iter()
                    .map(|name| highlight.style(name))
                    .collect::<Vec<Option<HighlightStyle>>>(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        // The tokens the language server told apart, over the syntax
        // tree's: drawn after its captures, they win.
        let char_start = buf.line_start(first);
        let char_end = buf.line_end(last - 1);
        let mut token_styles: Vec<(&str, u32)> = Vec::new();
        for (range, name) in &self.semantic_spans {
            if range.end <= char_start || range.start >= char_end {
                continue;
            }
            let index = match token_styles.iter().find(|(known, _)| known == name) {
                Some((_, index)) => *index,
                None => {
                    let Some(style) = highlight.style(name) else {
                        continue;
                    };
                    let index = styles.len() as u32;
                    styles.push(Some(style));
                    token_styles.push((name, index));
                    index
                }
            };
            captures.push(crate::syntax::Capture {
                range: buf.char_to_byte(range.start)..buf.char_to_byte(range.end),
                index,
            });
        }

        let focused = self.focus_handle.is_focused(window);
        let mode = self.vim.mode;
        let cursor = self.vim.cursor;
        let cursor_line = buf.line_of(cursor);
        let block_cursor = focused && (mode == Mode::Normal || mode.is_visual());
        let selections = self.vim.selections(buf);
        let search = {
            let shared = &cx.global::<VimGlobal>().0;
            shared
                .search
                .as_ref()
                .filter(|_| shared.hlsearch)
                .map(|s| s.regex.clone())
        };
        let tab_width = self.vim_lang.tab_width;
        let flash = self.vim.flash();
        // Decorations, with the colors they come to in this theme.
        struct Mark {
            start: usize,
            end: usize,
            whole_line: bool,
            sign: Option<SharedString>,
            text: Option<SharedString>,
            bg: Option<Hsla>,
            color: Option<Hsla>,
        }
        let mut marks: Vec<Mark> = self
            .decorations
            .iter()
            .flat_map(|(_, group)| group)
            .map(|d| Mark {
                start: d.start,
                end: d.end,
                whole_line: d.whole_line,
                sign: d.sign.clone(),
                text: d.text.clone(),
                bg: d.bg.map(|color| color.of(cx)),
                color: d.color.map(|color| color.of(cx)),
            })
            .collect();
        // The places of a snippet still to fill in: the one the cursor is
        // at as if selected.
        if let Some(session) = &self.snippet {
            let last = session.stops.len() - 1;
            for (at, stop) in session.stops.iter().enumerate().take(last) {
                for range in stop.iter().filter(|r| !r.is_empty()) {
                    marks.push(Mark {
                        start: range.start,
                        end: range.end,
                        whole_line: false,
                        sign: None,
                        text: None,
                        bg: Some(if at == session.current {
                            theme.selection
                        } else {
                            theme.list_hover
                        }),
                        color: None,
                    });
                }
            }
        }
        // A color written in the text is drawn in it, its letters in
        // whichever of black and white shows on it.
        if self.document_colors_on(cx) {
            marks.extend(self.doc_colors.iter().map(|(range, color)| {
                let light = 0.299 * color.red + 0.587 * color.green + 0.114 * color.blue > 0.5;
                let bg = Rgba {
                    r: color.red,
                    g: color.green,
                    b: color.blue,
                    a: color.alpha,
                };
                Mark {
                    start: range.start,
                    end: range.end,
                    whole_line: false,
                    sign: None,
                    text: None,
                    bg: Some(bg.into()),
                    color: Some(if light { gpui::black() } else { gpui::white() }),
                }
            }));
        }
        // The places of the name under the cursor: brighter where it is
        // written.
        marks.extend(self.doc_highlights.iter().map(|(range, write)| Mark {
            start: range.start,
            end: range.end,
            whole_line: false,
            sign: None,
            text: None,
            bg: Some(if *write {
                theme.list_active
            } else {
                theme.list_hover
            }),
            color: None,
        }));

        let mut frame = Frame {
            bounds,
            text_bounds,
            background: bg,
            line_height,
            back: Vec::new(),
            text_back: Vec::new(),
            lines: Vec::new(),
            gutter: Vec::new(),
            front: Vec::new(),
            whitespace: Vec::new(),
            labels: Vec::new(),
            sticky: Vec::new(),
            sticky_edge: None,
            scrollbar: None,
        };
        for band in column_bands(&color_columns, text_bounds, char_width, scroll_left) {
            frame.text_back.push(fill(band, color_column_bg));
        }
        // Indent guides: the lines' indents, and a blank one's from those
        // around it, looked for no further than this from the view.
        // Closed folds are a line each, as on screen.
        let guides = indent_guides.then(|| {
            let from = hidden.up(first, GUIDE_REACH);
            let to = hidden.down(last - 1, GUIDE_REACH, line_count - 1);
            let mut lines = vec![from];
            while let Some(next) = hidden.next(lines[lines.len() - 1], to) {
                lines.push(next);
            }
            let raw: Vec<Option<usize>> = lines
                .iter()
                .map(|&line| indent_cells(&buf.line_string(line), tab_width))
                .collect();
            let indents = line_indents(&raw);
            let block = lines
                .binary_search(&cursor_line)
                .ok()
                .and_then(|at| block_guide(&indents, at, tab_width));
            (lines, indents, block)
        });

        // Each line drawn: where its first row is, and how many it has.
        let mut drawn: Vec<(usize, Pixels, usize)> = Vec::new();
        let mut y = y0;
        for &line in &shown {
            if y >= bounds.bottom() {
                break;
            }
            let ls = buf.line_start(line);
            let text = buf.line_string(line);
            let (mut display, mut offsets, hint_bytes) = self.display_line(line);
            let nchars = offsets.len() - 1;
            let le = ls + nchars;
            let line_byte = buf.char_to_byte(ls);
            // The labels of syntax nodes stand in the text, before a node
            // and after it, like brackets: the outer ones outside.
            let mut labels: Vec<(usize, char)> = Vec::new();
            for view in flash.iter().filter(|view| view.nodes) {
                let on_line = |at: usize| (ls..=le).contains(&at).then(|| at - ls);
                let labelled = |m: &FlashMatch| m.label.map(|label| (*m, label));
                for (m, label) in view.matches.iter().filter_map(labelled) {
                    // A node that ends with its line: before the line break.
                    let ends_line = m.end > m.start && buf.char_at(m.end - 1) == '\n';
                    let end = if ends_line { m.end - 1 } else { m.end };
                    labels.extend(on_line(end).map(|col| (col, label)));
                }
                for (m, label) in view.matches.iter().rev().filter_map(labelled) {
                    labels.extend(on_line(m.start).map(|col| (col, label)));
                }
            }
            labels.sort_by_key(|&(col, _)| col);
            let label_bytes = insert_labels(&mut display, &mut offsets, &labels);

            // Which capture styles each byte of the line.
            let mut capture_at = vec![u32::MAX; text.len()];
            for capture in &captures {
                let s = capture.range.start.max(line_byte);
                let e = capture.range.end.min(line_byte + text.len());
                if s < e {
                    capture_at[s - line_byte..e - line_byte].fill(capture.index);
                }
            }
            // Most severe diagnostic over each char (0 = none), and
            // whether one says the char is of no use (1) or not to be
            // used (2).
            let mut severity_at = vec![0u8; nchars + 1];
            let mut tags_at = vec![0u8; nchars + 1];
            let line_diag = self.end_diagnostic(ls, le);
            for d in &self.diagnostics {
                let d_end = d.end.max(d.start + 1);
                if d.start > le || d_end <= ls {
                    continue;
                }
                let tags = d.unnecessary as u8 | (d.deprecated as u8) << 1;
                let quiet = d.quiet();
                for i in d.start.max(ls)..d_end.min(le + 1) {
                    tags_at[i - ls] |= tags;
                    let slot = &mut severity_at[i - ls];
                    if !quiet && (*slot == 0 || d.severity < *slot) {
                        *slot = d.severity;
                    }
                }
            }

            // The decorations that touch this line, and the color each
            // char of it is given by one.
            let line_marks: Vec<&Mark> = marks
                .iter()
                .filter(|m| match m.whole_line {
                    true => m.start >= ls && m.start <= le,
                    false => m.start <= le && m.end > ls,
                })
                .collect();
            let mut color_at: Vec<Option<Hsla>> = vec![None; nchars + 1];
            for mark in line_marks.iter().filter(|m| !m.whole_line) {
                if let Some(color) = mark.color {
                    for slot in &mut color_at[mark.start.max(ls) - ls..mark.end.min(le) - ls] {
                        *slot = Some(color);
                    }
                }
            }
            // While `motion.flash` looks for text, or a find has marked
            // where it could go next, the text is dimmed but for those
            // places.
            let found: Vec<&FlashMatch> = flash
                .iter()
                .filter(|view| !view.nodes)
                .flat_map(|view| view.matches)
                .filter(|m| m.start >= ls && m.end <= le)
                .collect();
            if let Some(view) = &flash {
                let (from, to) = view.dim;
                for (i, slot) in color_at.iter_mut().enumerate() {
                    if (from..to).contains(&(ls + i)) {
                        *slot = Some(muted);
                    }
                }
                for m in &found {
                    color_at[m.start - ls..m.end - ls].fill(Some(fg));
                }
            }

            let label_run = |len: u32| {
                let mut run = plain(len as usize, label_fg);
                run.font.weight = FontWeight::BOLD;
                run
            };
            let mut runs: Vec<TextRun> = Vec::new();
            let mut last_key = None;
            for (i, (byte, _)) in text.char_indices().enumerate() {
                if hint_bytes[i] > 0 {
                    runs.push(plain(hint_bytes[i] as usize, muted));
                    last_key = None;
                }
                if label_bytes[i] > 0 {
                    runs.push(label_run(label_bytes[i]));
                    last_key = None;
                }
                let len =
                    (offsets[i + 1] - offsets[i] - label_bytes[i + 1] - hint_bytes[i + 1]) as usize;
                let offset = ls + i;
                let inverse = block_cursor && offset == cursor;
                let marked = self.marked.as_ref().is_some_and(|m| m.contains(&offset));
                let key = (
                    capture_at[byte],
                    severity_at[i],
                    marked,
                    inverse,
                    color_at[i],
                    tags_at[i],
                );
                if last_key == Some(key) {
                    if let Some(run) = runs.last_mut() {
                        run.len += len;
                    }
                    continue;
                }
                last_key = Some(key);
                let style = styles.get(key.0 as usize).copied().flatten();
                let color = key.4.or(style.and_then(|s| s.color)).unwrap_or(fg);
                let mut run = plain(len, color);
                if let Some(style) = style {
                    if let Some(weight) = style.font_weight {
                        run.font.weight = weight;
                    }
                    if let Some(font_style) = style.font_style {
                        run.font.style = font_style;
                    }
                }
                if inverse {
                    run.color = bg;
                } else if key.5 & 1 != 0 {
                    run.color = run.color.opacity(UNNECESSARY_OPACITY);
                }
                if key.5 & 2 != 0 {
                    run.strikethrough = Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: Some(run.color),
                    });
                }
                if key.1 > 0 {
                    run.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(diag_colors[(key.1 - 1) as usize]),
                        wavy: true,
                    });
                } else if marked {
                    run.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(fg),
                        wavy: false,
                    });
                }
                runs.push(run);
            }
            if hint_bytes[nchars] > 0 {
                runs.push(plain(hint_bytes[nchars] as usize, muted));
            }
            if label_bytes[nchars] > 0 {
                runs.push(label_run(label_bytes[nchars]));
            }
            // Its lenses, after all that is the line's own: the cursor
            // at the end of the line is before them.
            if let Some(lens) = self.lens_after(line) {
                runs.push(plain(lens.len(), muted));
                display.push_str(lens);
            }
            let mut shaped = text_system.shape_line(display.into(), font_size, &runs, None);
            if on_grid {
                on_cells(&mut shaped, char_width);
            }
            let x_of = |col: usize| shaped.x_for_index(offsets[col.min(nchars)] as usize);
            let starts = match wrap_cells {
                Some(cells) => wrap_breaks(&text, tab_width, cells)
                    .into_iter()
                    .map(&x_of)
                    .collect(),
                None => vec![scroll_left],
            };
            let fold = Fold {
                starts,
                left: text_origin.x,
                top: y,
                line_height,
            };
            let span = |from: usize, to: usize, through_newline: bool, color: Hsla| {
                let x1 = x_of(from);
                let mut x2 = x_of(to);
                if through_newline {
                    x2 += char_width;
                }
                fold.spans(x1, x2)
                    .into_iter()
                    .map(move |cell| fill(cell, color))
            };
            // The whole width of the view, on every row of the line.
            let whole_line = |color: Hsla| -> Vec<PaintQuad> {
                (0..fold.rows())
                    .map(|row| {
                        let origin = point(bounds.left(), fold.row_top(row));
                        fill(
                            Bounds::new(origin, size(bounds.size.width, line_height)),
                            color,
                        )
                    })
                    .collect()
            };

            if cursor_line_shown && line == cursor_line && !mode.is_visual() {
                frame.back.extend(whole_line(active_line_bg));
            }
            if let Some((lines, indents, block)) = &guides
                && let Ok(at) = lines.binary_search(&line)
            {
                let indent = indents[at];
                for column in (0..indent).step_by(tab_width.max(1)) {
                    let in_block = block.is_some_and(|(c, first, last)| {
                        c == column && (first..=last).contains(&at)
                    });
                    let color = if in_block {
                        block_guide_color
                    } else {
                        guide_color
                    };
                    let x = char_width * column as f32;
                    if let Some(cell) = fold.spans(x, x + px(1.)).into_iter().next() {
                        frame.text_back.push(fill(cell, color));
                    }
                }
            }
            for mark in &line_marks {
                let Some(color) = mark.bg else {
                    continue;
                };
                if mark.whole_line {
                    frame.back.extend(whole_line(color));
                } else {
                    let (a, b) = (mark.start.max(ls), mark.end.min(le + 1));
                    if a < b {
                        let through = b > le;
                        frame
                            .text_back
                            .extend(span(a - ls, (b - ls).min(nchars), through, color));
                    }
                }
            }
            if let Some(regex) = &search {
                for m in regex.find_iter(&text) {
                    if m.is_empty() {
                        continue;
                    }
                    let from = text[..m.start()].chars().count();
                    let to = from + text[m.start()..m.end()].chars().count();
                    frame.text_back.extend(span(from, to, false, search_bg));
                }
            }
            for m in &found {
                let color = if m.target { flash_target_bg } else { search_bg };
                frame
                    .text_back
                    .extend(span(m.start - ls, m.end - ls, false, color));
                // Its label, over the character after it.
                let Some(label) = m.label else {
                    continue;
                };
                let origin = fold.at(x_of(m.end - ls));
                let cell = Bounds::new(origin, size(char_width, line_height));
                frame.front.push(fill(cell, label_bg));
                let mut run = plain(label.len_utf8(), label_fg);
                run.font.weight = FontWeight::BOLD;
                let label =
                    text_system.shape_line(label.to_string().into(), font_size, &[run], None);
                frame.labels.push((origin, label));
            }
            // Behind the labels that stand in the text.
            for (col, &bytes) in label_bytes
                .iter()
                .enumerate()
                .filter(|(_, bytes)| **bytes > 0)
            {
                let from = shaped.x_for_index((offsets[col] - bytes) as usize);
                for cell in fold.spans(from, x_of(col)) {
                    frame.text_back.push(fill(cell, label_bg));
                }
            }
            for &(s, e) in &selections {
                let (a, b) = (s.max(ls), e.min(le + 1));
                if a < b {
                    frame.text_back.extend(span(
                        a - ls,
                        (b - ls).min(nchars),
                        b > le,
                        selection_bg,
                    ));
                }
            }
            if line == cursor_line {
                let col = cursor - ls;
                let x = x_of(col);
                let width = if col < nchars {
                    (x_of(col + 1) - x).max(px(2.))
                } else {
                    char_width
                };
                let cell = Bounds::new(fold.at(x), size(width, line_height));
                if block_cursor {
                    frame.text_back.push(fill(cell, caret));
                } else if focused && mode == Mode::Insert {
                    frame.front.push(fill(
                        Bounds::new(cell.origin, size(px(2.), line_height)),
                        caret,
                    ));
                } else if focused && mode == Mode::Replace {
                    // A line under the character that the next one typed
                    // takes the place of.
                    let under = point(cell.origin.x, cell.origin.y + line_height - px(2.));
                    frame
                        .front
                        .push(fill(Bounds::new(under, size(width, px(2.))), caret));
                } else {
                    frame
                        .front
                        .push(outline(cell, caret_inactive, BorderStyle::default()));
                }
            }

            // Each blank marked: a tab at its start, the others in the
            // middle of their cells, as a full-width space is two.
            if let Some(marks) = &whitespace_marks {
                for (col, kind) in whitespace_columns(&text).take_while(|&(col, _)| col < nchars) {
                    let mark = &marks[kind];
                    let x = x_of(col);
                    let x = match kind {
                        TAB_MARK => x,
                        _ => {
                            // Where the char ends, not what is put after it.
                            let after = label_bytes[col + 1] + hint_bytes[col + 1];
                            let end = shaped.x_for_index((offsets[col + 1] - after) as usize);
                            x + ((end - x - mark.width) / 2.).max(px(0.))
                        }
                    };
                    frame.whitespace.push((fold.at(x), mark.clone()));
                }
            }

            // Inline diagnostic after the end of the line.
            let mut text_end = shaped.width;
            for (row, start) in fold.starts.iter().enumerate() {
                // Wrapped, each row shows its part of the line and no more.
                let clip = (fold.rows() > 1).then(|| {
                    let origin = point(text_origin.x, fold.row_top(row));
                    // To where the next row starts: the text area can be
                    // a part of a cell wider, which would show its start.
                    let width = match fold.starts.get(row + 1) {
                        Some(next) => *next - *start,
                        None => text_width,
                    };
                    Bounds::new(origin, size(width, line_height))
                });
                let origin = point(text_origin.x - *start, fold.row_top(row));
                frame.lines.push((origin, shaped.clone(), clip));
            }
            // A closed fold's first line: how many lines it hides.
            let folded = hidden.around(line + 1).map(|(_, end)| end - line);
            if let Some(lines) = folded {
                let words = fold_words(lines);
                let run = plain(words.len(), muted);
                let shaped = text_system.shape_line(words.into(), font_size, &[run], None);
                let x = text_end + char_width * 1.5;
                let origin = fold.at(x);
                let pill = Bounds::new(
                    point(origin.x - char_width * 0.5, origin.y),
                    size(shaped.width + char_width, line_height),
                );
                frame
                    .text_back
                    .push(fill(pill, fold_bg).corner_radii(line_height * 0.25));
                text_end = x + shaped.width;
                frame.lines.push((origin, shaped, None));
            }
            // What programs have to say of the line, after its end.
            for mark in &line_marks {
                let Some(words) = mark.text.as_ref().filter(|_| mark.whole_line) else {
                    continue;
                };
                let words = decoration_words(words);
                let run = plain(words.len(), mark.color.unwrap_or(muted));
                let shaped = text_system.shape_line(words.into(), font_size, &[run], None);
                let x = text_end + char_width * 3.;
                text_end = x + shaped.width;
                frame.lines.push((fold.at(x), shaped, None));
            }
            if let Some(d) = line_diag {
                let color = diag_colors[(d.severity - 1) as usize];
                let message = inline_message(d);
                let run = plain(message.len(), color.opacity(0.75));
                let shaped = text_system.shape_line(message.into(), font_size, &[run], None);
                let x = text_end + char_width * 3.;
                frame.lines.push((fold.at(x), shaped, None));
            }
            // Gutter: line number, tinted by the worst diagnostic. Counted
            // from the cursor's, a closed fold is a line.
            let number = match relative_number && line != cursor_line {
                true => {
                    let away = hidden.between(line.min(cursor_line), line.max(cursor_line));
                    format!("{away:>digits$}")
                }
                false => line_number(line, cursor_line, relative_number, digits),
            };
            let worst = severity_at.iter().copied().filter(|s| *s > 0).min();
            let color = match worst {
                Some(severity) => diag_colors[(severity - 1) as usize],
                None if line == cursor_line => fg,
                None => line_number_color,
            };
            let run = plain(number.len(), color);
            let shaped = text_system.shape_line(number.into(), font_size, &[run], None);
            frame
                .gutter
                .push((point(bounds.left() + char_width * 1.5, y), shaped));
            if let Some(severity) = worst {
                frame.back.push(fill(
                    Bounds::new(point(bounds.left(), y), size(px(3.), line_height)),
                    diag_colors[(severity - 1) as usize],
                ));
            }
            // A program's sign, in front of the number: the first there is.
            let sign = line_marks
                .iter()
                .filter(|m| m.whole_line)
                .find_map(|m| Some((m.sign.as_ref()?, m.color)))
                .or_else(|| folded.map(|_| (&fold_sign, Some(muted))));
            if let Some((sign, color)) = sign {
                let sign: String = sign.chars().filter(|c| !c.is_control()).take(1).collect();
                let run = plain(sign.len(), color.unwrap_or(fg));
                let shaped = text_system.shape_line(sign.into(), font_size, &[run], None);
                frame
                    .gutter
                    .push((point(bounds.left() + char_width * 0.5, y), shaped));
            }
            // What git has of the line: a bar between the number and the
            // text down a line added or changed, and a tick where lines
            // were taken out.
            let marks = git_marks(&git_hunks, line, line_count.saturating_sub(1));
            let git_x = bounds.left() + gutter_width - char_width;
            if let Some(kind) = marks.line {
                let color = match kind {
                    HunkKind::Added => git_added,
                    _ => git_modified,
                };
                let height = line_height * fold.rows() as f32;
                frame.back.push(fill(
                    Bounds::new(point(git_x, y), size(px(3.), height)),
                    color,
                ));
            }
            let tick = |y: Pixels| {
                let bounds = Bounds::new(point(git_x, y - px(1.5)), size(char_width * 0.6, px(3.)));
                fill(bounds, git_deleted)
            };
            if marks.deleted_above {
                frame.back.push(tick(y));
            }
            if marks.deleted_below {
                frame.back.push(tick(y + line_height * fold.rows() as f32));
            }
            drawn.push((line, y, fold.rows()));
            y += line_height * fold.rows() as f32;
        }

        // Sticky scroll: the first lines of the scopes the top of the
        // view is in, standing over it.
        let mut sticky = Vec::new();
        if let Some(syntax) = self.syntax.as_ref().filter(|_| sticky_scroll) {
            let line_under = |y: Pixels| {
                drawn
                    .iter()
                    .find(|(_, top, rows)| y >= *top && y < *top + line_height * *rows as f32)
                    .map(|(line, ..)| *line)
            };
            let under = |row: usize| {
                let top = bounds.top() + line_height * row as f32;
                let first = line_under(top)?;
                let last = line_under(top + line_height - px(1.)).unwrap_or(first);
                Some((first, last))
            };
            let max = STICKY_MAX.min(visible / 3);
            let scopes = sticky_scopes(max, cursor_line, under, |line| syntax.scopes(buf, line));
            for (row, &(start, end)) in scopes.iter().enumerate() {
                // The tree can be a change behind the text for a paint.
                let line = start.min(buf.last_line());
                // As the line after its scope comes up, pushed up by it,
                // under the one before.
                let mut top = bounds.top() + line_height * row as f32;
                if let Some((_, y, rows)) = drawn.iter().find(|(l, ..)| *l == end) {
                    top = top.min(*y + line_height * (*rows as f32 - 1.));
                }
                let text = buf.line_string(line);
                let (display, offsets, hint_bytes) = self.display_line(line);
                let nchars = offsets.len() - 1;
                let line_byte = buf.char_to_byte(buf.line_start(line));
                let mut capture_at = vec![u32::MAX; text.len()];
                for capture in syntax.captures(buf, line_byte..line_byte + text.len()) {
                    let s = capture.range.start.max(line_byte);
                    let e = capture.range.end.min(line_byte + text.len());
                    if s < e {
                        capture_at[s - line_byte..e - line_byte].fill(capture.index);
                    }
                }
                let mut runs: Vec<TextRun> = Vec::new();
                for (i, (byte, _)) in text.char_indices().enumerate() {
                    if hint_bytes[i] > 0 {
                        runs.push(plain(hint_bytes[i] as usize, muted));
                    }
                    let len = (offsets[i + 1] - offsets[i] - hint_bytes[i + 1]) as usize;
                    let style = styles.get(capture_at[byte] as usize).copied().flatten();
                    let mut run = plain(len, style.and_then(|s| s.color).unwrap_or(fg));
                    if let Some(style) = style {
                        if let Some(weight) = style.font_weight {
                            run.font.weight = weight;
                        }
                        if let Some(font_style) = style.font_style {
                            run.font.style = font_style;
                        }
                    }
                    runs.push(run);
                }
                if hint_bytes[nchars] > 0 {
                    runs.push(plain(hint_bytes[nchars] as usize, muted));
                }
                let mut shaped = text_system.shape_line(display.into(), font_size, &runs, None);
                if on_grid {
                    on_cells(&mut shaped, char_width);
                }
                let number = line_number(line, cursor_line, relative_number, digits);
                let run = plain(number.len(), line_number_color);
                let number = text_system.shape_line(number.into(), font_size, &[run], None);
                let row_bounds = Bounds::new(
                    point(bounds.left(), top),
                    size(bounds.size.width, line_height),
                );
                frame.sticky.push(StickyRow {
                    bounds: row_bounds,
                    number: (point(bounds.left() + char_width * 1.5, top), number),
                    text: (point(text_origin.x - scroll_left, top), shaped),
                });
                sticky.push(StickyHeader {
                    line,
                    row,
                    bounds: row_bounds,
                });
            }
            // Each over the one after it, and a line under them.
            frame.sticky.reverse();
            if let Some(bottom) = frame.sticky.iter().map(|row| row.bounds.bottom()).max() {
                frame.sticky_edge = Some(fill(
                    Bounds::new(
                        point(bounds.left(), bottom - px(1.)),
                        size(bounds.size.width, px(1.)),
                    ),
                    sticky_edge_color,
                ));
            }
        }

        // A plain scroll position indicator.
        if line_count > visible {
            let height = bounds.size.height;
            let thumb = (height * (visible as f32 / line_count as f32)).max(px(24.));
            let top = (height - thumb) * (self.scroll_top / (line_count - 1) as f32);
            frame.scrollbar = Some(fill(
                Bounds::new(
                    point(bounds.right() - px(6.), bounds.top() + top),
                    size(px(4.), thumb),
                ),
                scrollbar_color,
            ));
        }
        self.sticky = sticky;
        self.view_has_room(room, cx);
        frame
    }

    /// Window position of the top-left corner of the cell at `offset`, as of
    /// the last paint.
    pub fn cell_origin(&self, offset: usize) -> Option<Point<Pixels>> {
        let m = self.metrics.as_ref()?;
        if self.by_rows() {
            let place = self.place_of(offset);
            let top = self.top();
            // Near the view, or nowhere to show it.
            let near = self.visible_lines.max(1) * 2;
            let rows = match self.rows_between(top, place, near) {
                Some(rows) => rows as f32,
                None => -(self.rows_between(place, top, near)? as f32),
            };
            let row_col = self.display_col(self.row_start(place));
            let x = m.char_width * (self.display_col(offset) - row_col) as f32 - self.scroll_left;
            let y = m.line_height * rows;
            return Some(point(m.text_origin.x + x, m.text_origin.y + y));
        }
        let line = self.buf.line_of(offset) as f32;
        let x = m.char_width * self.display_col(offset) as f32 - self.scroll_left;
        let y = m.line_height * (line - self.scroll_top);
        Some(point(m.text_origin.x + x, m.text_origin.y + y))
    }

    /// Window position just below the cursor, for popups.
    fn popup_origin(&self) -> Option<Point<Pixels>> {
        let line_height = self.metrics.as_ref()?.line_height;
        let origin = self.cell_origin(self.vim.cursor)?;
        Some(point(origin.x, origin.y + line_height))
    }

    fn render_completion(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let menu = self.completion.as_ref()?;
        let origin = self.popup_origin()?;
        let theme = cx.theme();
        let first = (menu.selected + 1).saturating_sub(COMPLETION_ROWS);
        let rows = menu
            .filtered
            .iter()
            .enumerate()
            .skip(first)
            .take(COMPLETION_ROWS)
            .map(|(row, &index)| {
                let item = &menu.items[index];
                let (after, aside) = completion_notes(item);
                let note = |text: &str| {
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(theme.muted_foreground)
                        .child(text.to_string())
                };
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .h(popup_size(22., cx))
                    .when(row == menu.selected, |el| el.bg(theme.list_active))
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .when(completion_deprecated(item), |el| {
                                        el.line_through().text_color(theme.muted_foreground)
                                    })
                                    .child(item.label.clone()),
                            )
                            .child(note(after)),
                    )
                    .child(note(aside).flex_1())
            })
            .collect::<Vec<_>>();
        let shown = rows.len().max(4) as f32;
        // What the one chosen says of itself goes over the line, so the
        // list stays under the cursor; beside the list only when there
        // is too little room over the line.
        let doc = match self.completion_doc_room_above(cx) {
            Some(_) => None,
            None => self.render_completion_doc(popup_size(22. * shown + 10., cx), cx),
        };
        Some(
            deferred(
                anchored().position(origin).snap_to_window().child(
                    div()
                        .flex()
                        .items_start()
                        .gap_1()
                        .child(
                            div()
                                .occlude()
                                .flex_shrink_0()
                                .w(popup_size(420., cx))
                                .py_1()
                                .bg(theme.popover)
                                .text_color(theme.popover_foreground)
                                .border_1()
                                .border_color(theme.border)
                                .rounded_md()
                                .shadow_md()
                                .text_size(popup_size(12., cx))
                                .font(crate::mono_font(cx))
                                .overflow_hidden()
                                .children(rows),
                        )
                        .children(doc),
                ),
            )
            .with_priority(1),
        )
    }

    /// How tall the chosen completion's doc may be over the cursor's
    /// line, under the top of the window and over the signature, if one
    /// is shown; `None` when that is too little and it goes beside the
    /// list.
    fn completion_doc_room_above(&self, cx: &App) -> Option<Pixels> {
        let top = self.cell_origin(self.vim.cursor)?.y;
        let signature = if self.signature.is_some() {
            popup_size(SIGNATURE_HEIGHT, cx) + px(4.)
        } else {
            px(0.)
        };
        let room = top - signature - px(8.);
        (room >= popup_size(22. * 3. + 10., cx)).then_some(room)
    }

    /// What the item chosen in the completion menu says of itself at
    /// length, no taller than `max_h`, if the menu is up and it says
    /// anything.
    fn render_completion_doc(&self, max_h: Pixels, cx: &App) -> Option<Stateful<Div>> {
        let text = self.completion_doc_text()?;
        let theme = cx.theme();
        Some(
            div()
                .id("completion-doc")
                .occlude()
                .w(popup_size(380., cx))
                .max_h(max_h)
                .overflow_y_scroll()
                .p_2()
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .border_1()
                .border_color(theme.border)
                .rounded_md()
                .shadow_md()
                .text_size(popup_size(12., cx))
                .child(in_editor_font(
                    TextView::markdown("completion-doc-text", text),
                    popup_size(12., cx),
                    cx,
                )),
        )
    }

    fn render_menu(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let menu = self.menu.as_ref()?;
        let origin = self.popup_origin()?;
        let theme = cx.theme();
        let titles = self.code_action_titles();
        // What is asked, in full: it may run over lines.
        let heading = menu.heading.clone().map(|heading| {
            div()
                .px_2()
                .pb_1()
                .mb_1()
                .border_b_1()
                .border_color(theme.border)
                .child(heading)
        });
        let rows = titles.into_iter().enumerate().map(|(row, title)| {
            let number = if row < 9 {
                format!("{}", row + 1)
            } else {
                " ".to_string()
            };
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_2()
                .h(popup_size(22., cx))
                .when(row == menu.selected, |el| el.bg(theme.list_active))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground)
                        .child(number),
                )
                .child(div().whitespace_nowrap().child(one_line(&title)))
        });
        Some(
            deferred(
                anchored().position(origin).snap_to_window().child(
                    div()
                        .occlude()
                        .max_w(popup_size(560., cx))
                        .py_1()
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .border_1()
                        .border_color(theme.border)
                        .rounded_md()
                        .shadow_md()
                        .text_size(popup_size(12., cx))
                        .overflow_hidden()
                        .children(heading)
                        .children(rows),
                ),
            )
            .with_priority(1),
        )
    }

    /// Over the cursor's line: the chosen completion's doc, when there
    /// is room for it there, and under it the signature of the call
    /// being typed.
    fn render_above(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let origin = self.cell_origin(self.vim.cursor)?;
        let doc = self
            .completion_doc_room_above(cx)
            .and_then(|room| self.render_completion_doc(room.min(popup_size(320., cx)), cx));
        let signature = self.render_signature(cx);
        if doc.is_none() && signature.is_none() {
            return None;
        }
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .position(origin)
                    .snap_to_window()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap_1()
                            .children(doc)
                            .children(signature),
                    ),
            )
            .with_priority(1),
        )
    }

    /// The signature of the call being typed, on one line.
    fn render_signature(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let signature = self.signature.as_ref()?;
        let theme = cx.theme();
        let label = &signature.label;
        let (before, active, after) = match signature.active.clone() {
            Some(range) if label.get(range.clone()).is_some() => (
                label[..range.start].to_string(),
                label[range.clone()].to_string(),
                label[range.end..].to_string(),
            ),
            _ => (label.clone(), String::new(), String::new()),
        };
        Some(
            div()
                .occlude()
                .flex()
                .max_w(popup_size(640., cx))
                .px_2()
                .py_1()
                .bg(theme.popover)
                .text_color(theme.muted_foreground)
                .border_1()
                .border_color(theme.border)
                .rounded_md()
                .shadow_md()
                .text_size(popup_size(12., cx))
                .font(crate::mono_font(cx))
                .whitespace_nowrap()
                .overflow_hidden()
                .child(before)
                .child(
                    div()
                        .text_color(theme.popover_foreground)
                        .font_weight(FontWeight::BOLD)
                        .child(active),
                )
                .child(after),
        )
    }

    fn render_hover(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let text = self.hover.clone()?;
        let origin = self.popup_origin()?;
        let theme = cx.theme();
        Some(
            deferred(
                anchored().position(origin).snap_to_window().child(
                    div()
                        .id("hover")
                        .occlude()
                        .max_w(popup_size(640., cx))
                        .max_h(popup_size(320., cx))
                        .overflow_y_scroll()
                        .p_2()
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .border_1()
                        .border_color(theme.border)
                        .rounded_md()
                        .shadow_md()
                        .text_size(popup_size(12., cx))
                        .child(in_editor_font(
                            TextView::markdown("hover-text", text),
                            popup_size(12., cx),
                            cx,
                        )),
                ),
            )
            .with_priority(1),
        )
    }
}

/// Markdown whose code, in blocks and inline, is in the editor's font:
/// its family, weight, features and fallbacks. Its text is at the size
/// it is put in, and so are its code blocks, which would be at the
/// theme's size for code otherwise.
fn in_editor_font(view: TextView, size: Pixels, cx: &App) -> TextView {
    let font = crate::mono_font(cx);
    let mut code = StyleRefinement::default()
        .font_family(font.family)
        .font_features(font.features)
        .font_weight(font.weight);
    code.text.font_fallbacks = font.fallbacks;
    view.inline_code_style(code.clone()).style(TextViewStyle {
        code_block: code.text_size(size),
        ..Default::default()
    })
}

/// About how tall the signature popup is, at the default font size.
const SIGNATURE_HEIGHT: f32 = 30.;

/// A size of a popup over the text, as it is at the default font size:
/// the popups grow and shrink with the text they are over.
fn popup_size(at_default: f32, cx: &App) -> Pixels {
    px(at_default * cx.global::<Settings>().font_size / Settings::FONT_SIZE)
}

/// Everything one paint needs, computed during prepaint.
struct Frame {
    bounds: Bounds<Pixels>,
    text_bounds: Bounds<Pixels>,
    background: Hsla,
    line_height: Pixels,
    /// Full-width decorations behind everything (current line, gutter marks).
    back: Vec<PaintQuad>,
    /// Decorations behind the text, clipped to the text area.
    text_back: Vec<PaintQuad>,
    /// The marks of spaces and tabs, under the text.
    whitespace: Vec<(Point<Pixels>, ShapedLine)>,
    /// Text, and the row it is cut down to where it is a wrapped line's.
    lines: Vec<(Point<Pixels>, ShapedLine, Option<Bounds<Pixels>>)>,
    gutter: Vec<(Point<Pixels>, ShapedLine)>,
    /// Drawn over the text: bar cursor, scroll indicator, and what is
    /// behind a label.
    front: Vec<PaintQuad>,
    /// The labels of `motion.flash`, over all of it.
    labels: Vec<(Point<Pixels>, ShapedLine)>,
    /// Sticky scroll's lines, over the text and the gutter: the innermost
    /// scope's first, as each is over the one after it.
    sticky: Vec<StickyRow>,
    sticky_edge: Option<PaintQuad>,
    /// The scroll position indicator, over everything.
    scrollbar: Option<PaintQuad>,
}

/// A line of sticky scroll's, the whole width of the view.
struct StickyRow {
    bounds: Bounds<Pixels>,
    number: (Point<Pixels>, ShapedLine),
    text: (Point<Pixels>, ShapedLine),
}

impl Frame {
    fn paint(self, window: &mut Window, cx: &mut App) {
        let line_height = self.line_height;
        window.with_content_mask(
            Some(ContentMask {
                bounds: self.bounds,
            }),
            |window| {
                window.paint_quad(fill(self.bounds, self.background));
                for quad in self.back {
                    window.paint_quad(quad);
                }
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: self.text_bounds,
                    }),
                    |window| {
                        for quad in self.text_back {
                            window.paint_quad(quad);
                        }
                        for (origin, mark) in &self.whitespace {
                            let _ =
                                mark.paint(*origin, line_height, TextAlign::Left, None, window, cx);
                        }
                        for (origin, line, clip) in &self.lines {
                            let mut paint = |window: &mut Window| {
                                let _ = line.paint(
                                    *origin,
                                    line_height,
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                            };
                            match clip {
                                Some(bounds) => window.with_content_mask(
                                    Some(ContentMask { bounds: *bounds }),
                                    paint,
                                ),
                                None => paint(window),
                            }
                        }
                        for quad in self.front {
                            window.paint_quad(quad);
                        }
                        for (origin, line) in &self.labels {
                            let _ =
                                line.paint(*origin, line_height, TextAlign::Left, None, window, cx);
                        }
                    },
                );
                for (origin, line) in &self.gutter {
                    let _ = line.paint(*origin, line_height, TextAlign::Left, None, window, cx);
                }
                for row in &self.sticky {
                    window.paint_quad(fill(row.bounds, self.background));
                    let (origin, number) = &row.number;
                    let _ = number.paint(*origin, line_height, TextAlign::Left, None, window, cx);
                    let clip = self.text_bounds.intersect(&row.bounds);
                    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                        let (origin, text) = &row.text;
                        let _ = text.paint(*origin, line_height, TextAlign::Left, None, window, cx);
                    });
                }
                for quad in self.sticky_edge.into_iter().chain(self.scrollbar) {
                    window.paint_quad(quad);
                }
            },
        );
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // `set-option` refreshes the windows: a new tab width shows at once.
        self.sync_injections(cx);
        self.vim_lang.tab_width = self.tab_width(cx);
        self.vim_lang.wrap = self.wrap_cells;
        self.request_hints(cx);
        self.request_lenses(cx);
        self.request_colors(cx);
        self.request_folds(cx);
        self.request_linked(cx);
        self.request_tokens(cx);
        self.request_highlights(cx);
        self.request_git_diff(cx);
        let mut key_context = KeyContext::default();
        key_context.add("Editor");
        key_context.set(
            "vim_mode",
            match self.vim.mode {
                Mode::Normal if self.vim.has_pending() => "pending",
                Mode::Normal => "normal",
                Mode::Insert => "insert",
                Mode::Replace => "replace",
                Mode::Visual | Mode::VisualLine | Mode::VisualBlock => "visual",
                Mode::Command => "command",
            },
        );
        if let Some(preview) = &self.preview {
            return self.render_preview(preview, key_context, cx);
        }
        if self.line_only {
            return self.render_line_only(key_context, cx);
        }
        let prepaint_entity = cx.entity();
        let paint_entity = cx.entity();
        let focus_handle = self.focus_handle.clone();

        div()
            .id("editor")
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context(key_context)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        prepaint_entity
                            .update(cx, |editor, cx| editor.layout_frame(bounds, window, cx))
                    },
                    move |_, frame, window, cx| {
                        let text_bounds = frame.text_bounds;
                        frame.paint(window, cx);
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(text_bounds, paint_entity),
                            cx,
                        );
                    },
                )
                .size_full(),
            )
            .children(self.render_completion(cx))
            .children(self.render_menu(cx))
            .children(self.render_above(cx))
            .children(self.render_hover(cx))
            .into_any_element()
    }
}

// ---- input method support ------------------------------------------------

impl Editor {
    fn utf16_to_char(&self, offset: usize) -> usize {
        let rope = self.buf.rope();
        rope.utf16_cu_to_char(offset.min(rope.len_utf16_cu()))
    }

    fn char_to_utf16(&self, offset: usize) -> usize {
        let rope = self.buf.rope();
        rope.char_to_utf16_cu(offset.min(rope.len_chars()))
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_char(range.start)..self.utf16_to_char(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.char_to_utf16(range.start)..self.char_to_utf16(range.end)
    }

    /// The command line's cursor was drawn at `bounds`: the input method
    /// puts its window there, and is told again when that moves. Only
    /// while `:` is typed, as the caret is forgotten when it is done.
    pub(crate) fn place_cmdline_caret(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        let Some((_, line)) = self.vim.cmdline() else {
            return;
        };
        // In the bar's own text style, which is what the caret sits in.
        let at = self.vim.cmdline_cursor().unwrap_or(line.len());
        let before = line.get(..at).unwrap_or(line).to_string();
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let shaped = window.text_system().shape_line(
            before.clone().into(),
            size,
            &[style.to_run(before.len())],
            None,
        );
        self.cmdline_drawn = Some((before, bounds.origin.x - shaped.width(), shaped));
        if self.cmdline_caret != Some(bounds) {
            self.cmdline_caret = Some(bounds);
            window.invalidate_character_coordinates();
        }
    }

    /// While `:` is typed the input method works on the command line, not
    /// the buffer: its text with the composition put in at the cursor, and
    /// where the composition starts, in UTF-16 units of that text.
    fn cmdline_composed(&self) -> Option<(String, usize)> {
        if self.vim.mode != Mode::Command {
            return None;
        }
        let (_, text) = self.vim.cmdline()?;
        let at = self
            .vim
            .cmdline_cursor()
            .unwrap_or(text.len())
            .min(text.len());
        let (head, tail) = text.split_at(at);
        let preedit = self.cmdline_preedit.as_deref().unwrap_or_default();
        Some((format!("{head}{preedit}{tail}"), utf16_len(head)))
    }
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The byte offset in `text` that `units` UTF-16 units in come to.
fn byte_of_utf16(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, c) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += c.len_utf16();
    }
    text.len()
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if let Some((line, _)) = self.cmdline_composed() {
            let start = byte_of_utf16(&line, range_utf16.start);
            let end = byte_of_utf16(&line, range_utf16.end).max(start);
            adjusted_range.replace(utf16_len(&line[..start])..utf16_len(&line[..end]));
            return Some(line[start..end].to_string());
        }
        let range = self.range_from_utf16(&range_utf16);
        adjusted_range.replace(self.range_to_utf16(&range));
        Some(self.buf.slice_string(range))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if let Some((_, at)) = self.cmdline_composed() {
            let caret = at + utf16_len(self.cmdline_preedit.as_deref().unwrap_or_default());
            return Some(UTF16Selection {
                range: caret..caret,
                reversed: false,
            });
        }
        let cursor = self.vim.cursor;
        Some(UTF16Selection {
            range: self.range_to_utf16(&(cursor..cursor)),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if let Some((_, at)) = self.cmdline_composed() {
            let preedit = self.cmdline_preedit.as_deref()?;
            return Some(at..at + utf16_len(preedit));
        }
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        // Composition on the `:` line is kept as it stands, as it is in
        // the buffer.
        if let Some(preedit) = self.cmdline_preedit.take()
            && self.vim.mode == Mode::Command
        {
            self.type_text(&preedit, cx);
        }
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.vim.mode {
            Mode::Insert | Mode::Replace => {
                // Drop the composition (or the range the IME names), then
                // let the text through as if typed.
                let range = range_utf16
                    .map(|r| self.range_from_utf16(&r))
                    .or(self.marked.take());
                if let Some(range) = range
                    && !range.is_empty()
                {
                    self.buf.delete(range.clone());
                    self.vim.cursor = range.start;
                }
                self.marked = None;
                self.type_text(text, cx);
            }
            Mode::Command => {
                // What is committed takes the composition's place.
                self.cmdline_preedit = None;
                self.type_text(text, cx);
            }
            _ => {}
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim.mode == Mode::Command {
            // Shown on the `:` line, and given to it only when committed.
            self.cmdline_preedit = (!new_text.is_empty()).then(|| new_text.to_string());
            cx.notify();
            return;
        }
        if !self.vim.mode.is_insert() {
            return;
        }
        let cursor = self.vim.cursor;
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(cursor..cursor);
        self.buf.edit(range.clone(), new_text);
        let len = new_text.chars().count();
        self.marked = (len > 0).then(|| range.start..range.start + len);
        // The IME's selection is in UTF-16 units relative to the new text.
        let caret = new_selected_range
            .map(|sel| {
                let mut units = 0;
                new_text
                    .chars()
                    .take_while(|c| {
                        let before = units;
                        units += c.len_utf16();
                        before < sel.end
                    })
                    .count()
            })
            .unwrap_or(len);
        self.vim.cursor = range.start + caret.min(len);
        self.completion = None;
        self.after_change(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.cmdline_composed().is_some() {
            // Never the buffer's cursor: the window would sit up in the
            // text, or in the corner of the screen when that is out of view.
            return Some(self.cmdline_caret.unwrap_or_else(|| {
                Bounds::new(element_bounds.bottom_left(), size(px(1.), px(0.)))
            }));
        }
        let m = self.metrics.as_ref()?;
        let offset = self.utf16_to_char(range_utf16.start);
        let origin = self.cell_origin(offset)?;
        Some(Bounds::new(origin, size(m.char_width, m.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if self.cmdline_composed().is_some() {
            return None;
        }
        self.offset_at(point, window)
            .map(|offset| self.char_to_utf16(offset))
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        // Outside insert mode keys are commands, not text; keeping the input
        // method out of it stops it swallowing them. So is the name of a
        // register after `ctrl-r`.
        (self.vim.mode.is_insert() || self.vim.mode == Mode::Command) && !self.vim.awaits_register()
    }
}

pub(crate) fn register(commands: &mut Commands) {
    use Handler::Editor as E;
    commands.register(
        "fold.toggle",
        "Open the closed fold on the cursor's line, or close the fold it is in",
        E(|editor, _, cx| editor.fold_toggle(cx)),
    );
    commands.register(
        "fold.open",
        "Open the closed fold on the cursor's line",
        E(|editor, _, cx| {
            if !editor.fold_open(cx) {
                cx.emit(EditorEvent::Message("No closed fold here".into()));
            }
        }),
    );
    commands.register(
        "fold.close",
        "Close the fold the cursor's line is in, or the one around a closed one",
        E(|editor, _, cx| editor.fold_close(cx)),
    );
    commands.register(
        "fold.open_all",
        "Open every fold",
        E(|editor, _, cx| editor.fold_open_all(cx)),
    );
    commands.register(
        "fold.close_all",
        "Close every fold, by the syntax tree or else by indent",
        E(|editor, _, cx| editor.fold_close_all(cx)),
    );
    commands.register(
        "editor.goto_definition",
        "Go to the definition of the symbol under the cursor",
        E(|editor, _, cx| editor.goto_definition(cx)),
    );
    commands.register(
        "editor.goto_declaration",
        "Go to the declaration of the symbol under the cursor",
        E(|editor, _, cx| editor.goto_declaration(cx)),
    );
    commands.register(
        "editor.goto_type_definition",
        "Go to the definition of the type of the symbol under the cursor",
        E(|editor, _, cx| editor.goto_type_definition(cx)),
    );
    commands.register(
        "editor.goto_implementation",
        "Go to the implementations of the symbol under the cursor",
        E(|editor, _, cx| editor.goto_implementation(cx)),
    );
    commands.register(
        "editor.code_lens",
        "List the lenses of the file, such as running a test, to run one",
        E(|editor, _, cx| editor.code_lens(cx)),
    );
    commands.register(
        "editor.incoming_calls",
        "List what calls the function under the cursor",
        E(|editor, _, cx| editor.show_calls(true, cx)),
    );
    commands.register(
        "editor.outgoing_calls",
        "List what the function under the cursor calls",
        E(|editor, _, cx| editor.show_calls(false, cx)),
    );
    commands.register(
        "editor.supertypes",
        "List what the type under the cursor is made from",
        E(|editor, _, cx| editor.show_types(true, cx)),
    );
    commands.register(
        "editor.subtypes",
        "List what is made from the type under the cursor",
        E(|editor, _, cx| editor.show_types(false, cx)),
    );
    commands.register(
        "editor.expand_macro",
        "Show what the macro under the cursor comes to (rust-analyzer)",
        E(|editor, _, cx| editor.expand_macro(cx)),
    );
    commands.register(
        "editor.open_docs",
        "Open the page that tells of what is under the cursor (rust-analyzer)",
        E(|editor, _, cx| editor.open_docs(cx)),
    );
    commands.register(
        "editor.parent_module",
        "Go to where the module of the cursor is declared (rust-analyzer)",
        E(|editor, _, cx| editor.parent_module(cx)),
    );
    commands.register(
        "editor.open_cargo_toml",
        "Go to the Cargo.toml of the file's crate (rust-analyzer)",
        E(|editor, _, cx| editor.open_cargo_toml(cx)),
    );
    commands.register(
        "editor.runnables",
        "List what can be run where the cursor is, to run one (rust-analyzer)",
        E(|editor, _, cx| editor.runnables(cx)),
    );
    commands.register(
        "editor.ssr",
        "Make code of one shape into code of another: search ==>> replace, with ! only in what was last selected (rust-analyzer)",
        E(|editor, args, cx| editor.ssr(&args.arg, args.bang, cx)),
    );
    commands.register(
        "editor.reload_project",
        "Have rust-analyzer read the project again",
        E(|editor, _, cx| editor.reload_rust(false, cx)),
    );
    commands.register(
        "editor.rebuild_macros",
        "Have rust-analyzer build the procedural macros again",
        E(|editor, _, cx| editor.reload_rust(true, cx)),
    );
    commands.register(
        "editor.switch_source_header",
        "Go to the header of a source file, or the source file of a header (clangd)",
        E(|editor, _, cx| editor.switch_source_header(cx)),
    );
    commands.register(
        "editor.select_larger",
        "Select the next part around the selection, as the language server sees the text",
        E(|editor, _, cx| editor.select_larger(cx)),
    );
    commands.register(
        "editor.select_smaller",
        "Go back to what was selected before editor.select_larger",
        E(|editor, _, cx| editor.select_smaller(cx)),
    );
    commands.register(
        "editor.open_link",
        "Go where the text under the cursor leads, as the language server sees it",
        E(|editor, _, cx| editor.open_link(cx)),
    );
    commands.register(
        "editor.document_symbols",
        "List the symbols of the file",
        E(|editor, _, cx| editor.document_symbols(cx)),
    );
    commands.register(
        "editor.references",
        "List the references to the symbol under the cursor",
        E(|editor, _, cx| editor.find_references(cx)),
    );
    commands.register(
        "editor.hover",
        "Show documentation for the symbol under the cursor",
        E(|editor, _, cx| editor.show_hover(cx)),
    );
    commands.register(
        "editor.next_diagnostic",
        "Go to the next diagnostic",
        E(|editor, _, cx| editor.jump_to_diagnostic(true, cx)),
    );
    commands.register(
        "editor.prev_diagnostic",
        "Go to the previous diagnostic",
        E(|editor, _, cx| editor.jump_to_diagnostic(false, cx)),
    );
    commands.register(
        "editor.diagnostic_related",
        "List the other places the diagnostic under the cursor is about",
        E(|editor, _, cx| editor.diagnostic_related(cx)),
    );
    commands.register(
        "editor.diagnostic_help",
        "Open the page that tells of the diagnostic under the cursor",
        E(|editor, _, cx| editor.diagnostic_help(cx)),
    );
    commands.register(
        "editor.next_hunk",
        "Go to the next change from HEAD that the gutter marks",
        E(|editor, _, cx| editor.jump_to_hunk(true, cx)),
    );
    commands.register(
        "editor.prev_hunk",
        "Go to the previous change from HEAD that the gutter marks",
        E(|editor, _, cx| editor.jump_to_hunk(false, cx)),
    );
    commands.register(
        "editor.complete",
        "Ask the language server for completions",
        E(|editor, _, cx| editor.request_completion(None, cx)),
    );
    commands.register(
        "editor.rename",
        "Rename the symbol under the cursor to the name given, or start from the name it has",
        E(|editor, args, cx| editor.rename(&args.arg, cx)),
    );
    commands.register(
        "editor.code_action",
        "List what the language server can do here, to choose from",
        E(|editor, _, cx| editor.code_action(cx)),
    );
    commands.register(
        "editor.quick_fix",
        "Fix what is here as its language server would, or list the fixes",
        E(|editor, _, cx| editor.quick_fix(cx)),
    );
    commands.register(
        "editor.format",
        "Have the language server format the file, or what is selected of it, or the lines of a range, as :2,4format",
        E(|editor, args, cx| {
            let lines = args.range.map(|(first, last)| {
                let buf = &editor.buf;
                (buf.line_start(first), buf.line_end(last) + 1)
            });
            editor.format(lines, cx)
        }),
    );
    commands.register(
        "editor.inlay_hint_insert",
        "Write into the text what the hint nearest the cursor on its line shows",
        E(|editor, _, cx| editor.use_hint(HintUse::Insert, cx)),
    );
    commands.register(
        "editor.inlay_hint_goto",
        "Go to what the hint nearest the cursor on its line names",
        E(|editor, _, cx| editor.use_hint(HintUse::Goto, cx)),
    );
    commands.register(
        "editor.signature_help",
        "Show the signature of what is being called",
        E(|editor, _, cx| editor.request_signature(SignatureFor::Asked, cx)),
    );
    commands.register(
        "editor.paste",
        "Paste from the system clipboard",
        E(|editor, _, cx| editor.paste(cx)),
    );
    commands.register(
        "editor.copy",
        "Copy the selection to the system clipboard",
        E(|editor, _, cx| editor.copy(cx)),
    );
}

#[cfg(test)]
mod tests {
    use super::{
        Buffer, Diag, Fold, Related, apply_edits, completion_deprecated, completion_doc,
        expand_tabs, hovers_markdown, insert_labels, insert_texts, on_cells, one_line,
        whitespace_columns,
    };
    use gpui::{point, px};
    use lsp_types as lsp;
    use std::path::Path;

    #[test]
    fn the_same_edit_twice_is_made_once() {
        let edit = |start: u32, end: u32, text: &str| lsp::TextEdit {
            range: lsp::Range::new(lsp::Position::new(0, start), lsp::Position::new(0, end)),
            new_text: text.to_string(),
        };
        // One place said twice, as of what a macro uses twice.
        let mut buf = Buffer::new("twice!(one());\n");
        let twice = [edit(7, 12, "another()"), edit(7, 12, "another()")];
        assert_eq!(apply_edits(&mut buf, &twice, 0).0, 1);
        assert_eq!(buf.text(), "twice!(another());\n");

        // Text put in twice at one place is put in twice.
        let mut buf = Buffer::new("ab\n");
        let both = [edit(1, 1, "-"), edit(1, 1, "-")];
        assert_eq!(apply_edits(&mut buf, &both, 0).0, 2);
        assert_eq!(buf.text(), "a--b\n");
    }

    #[test]
    fn a_menu_row_shows_its_title_on_one_line() {
        // As rust-analyzer puts what rustc says to put in.
        let title = "consider importing this enum: `use crate::ast::Expr;\n\n`";
        assert_eq!(
            one_line(title),
            "consider importing this enum: `use crate::ast::Expr; `"
        );
        assert_eq!(
            one_line("Change visibility to pub(crate)"),
            "Change visibility to pub(crate)"
        );
    }

    #[test]
    fn where_in_a_file_a_link_leads() {
        let at = |fragment| {
            let position = super::link_position(fragment);
            (position.line, position.character)
        };
        assert_eq!(at(None), (0, 0));
        assert_eq!(at(Some("L12")), (11, 0));
        assert_eq!(at(Some("12,5")), (11, 4));
        assert_eq!(at(Some("L12C5")), (11, 4));
        assert_eq!(at(Some("heading")), (0, 0));
    }

    #[test]
    fn all_a_completion_says() {
        let item = |value: serde_json::Value| -> lsp::CompletionItem {
            serde_json::from_value(value).unwrap()
        };
        // What it is on one line is in the list already: alone it is
        // not said again.
        let plain = item(serde_json::json!({ "label": "f", "detail": "fn f()" }));
        assert_eq!(completion_doc(&plain), None);
        assert!(!completion_deprecated(&plain));
        let whole = item(serde_json::json!({
            "label": "f",
            "detail": "fn f()",
            "documentation": { "kind": "markdown", "value": "Does *f*.\n" },
            "tags": [1],
        }));
        let said = "```\nfn f()\n```\n\nDoes *f*.";
        assert_eq!(completion_doc(&whole).as_deref(), Some(said));
        assert!(completion_deprecated(&whole));
        let old = item(serde_json::json!({ "label": "f", "deprecated": true }));
        assert!(completion_deprecated(&old));
        let text = item(serde_json::json!({ "label": "f", "documentation": "plain" }));
        assert_eq!(completion_doc(&text).as_deref(), Some("plain"));
    }

    /// A diagnostic says where it is from after its first line, and with
    /// all of it where to read of it and the other places it is about.
    #[test]
    fn all_a_diagnostic_says() {
        let location = |uri: &str| lsp::Location {
            uri: uri.parse().unwrap(),
            range: lsp::Range::new(lsp::Position::new(2, 4), lsp::Position::new(2, 5)),
        };
        let mut diag = Diag {
            start: 0,
            end: 1,
            severity: 1,
            message: "mismatched types\nexpected u8".into(),
            source: None,
            code: None,
            href: None,
            unnecessary: false,
            deprecated: false,
            related: Vec::new(),
        };
        assert_eq!(diag.headline(), "mismatched types");
        assert_eq!(diag.detail(None), "mismatched types\nexpected u8");
        assert!(!diag.quiet());

        diag.code = Some("E0308".into());
        assert_eq!(diag.headline(), "mismatched types  E0308");
        diag.source = Some("rustc".into());
        assert_eq!(diag.headline(), "mismatched types  rustc(E0308)");
        diag.href = Some("https://example.com/E0308".into());
        diag.related = vec![
            Related {
                location: location("file:///p/src/a.rs"),
                message: "expected because of this\nmore".into(),
            },
            Related {
                location: location("file:///q/b.rs"),
                message: "elsewhere".into(),
            },
        ];
        assert_eq!(
            diag.detail(Some(Path::new("/p"))),
            "mismatched types\nexpected u8\n\n\
             [rustc(E0308)](https://example.com/E0308)\n\n\
             - `src/a.rs:3:5` expected because of this\n\
             - `/q/b.rs:3:5` elsewhere"
        );

        // Only a hint that is all in how its text is drawn goes without
        // its underline.
        diag.unnecessary = true;
        assert!(!diag.quiet());
        diag.severity = 4;
        assert!(diag.quiet());
    }

    /// What each server says is shown apart, in the order they were
    /// asked; one that said nothing leaves no gap.
    #[test]
    fn hovers_of_every_server_are_shown() {
        let markup = |value: &str| lsp::Hover {
            contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                kind: lsp::MarkupKind::Markdown,
                value: value.into(),
            }),
            range: None,
        };
        let hovers = vec![
            markup("```ts\nconst a: number\n```"),
            markup("  "),
            lsp::Hover {
                contents: lsp::HoverContents::Scalar(lsp::MarkedString::LanguageString(
                    lsp::LanguageString {
                        language: "css".into(),
                        value: ".flex { display: flex; }".into(),
                    },
                )),
                range: None,
            },
        ];
        assert_eq!(
            hovers_markdown(hovers).as_deref(),
            Some("```ts\nconst a: number\n```\n\n---\n\n```css\n.flex { display: flex; }\n```")
        );
        assert_eq!(hovers_markdown(vec![markup("")]), None);
        assert_eq!(hovers_markdown(Vec::new()), None);
    }

    #[test]
    fn a_view_is_drawn_on_cells() {
        use gpui::{FontId, GlyphId, LineLayout, ShapedGlyph, ShapedLine, ShapedRun, point};
        // "a中b": the wide char's glyph from a font where it is 17 wide,
        // not the two cells of 10 its place in the columns needs.
        let glyph = |index: usize, x: f32| ShapedGlyph {
            id: GlyphId(0),
            position: point(px(x), px(0.)),
            index,
            is_emoji: false,
        };
        let mut shaped = ShapedLine::default();
        shaped.text = "a中b".into();
        *std::ops::DerefMut::deref_mut(&mut shaped) = std::sync::Arc::new(LineLayout {
            font_size: px(14.),
            width: px(37.),
            ascent: px(10.),
            descent: px(3.),
            runs: vec![ShapedRun {
                font_id: FontId(0),
                glyphs: vec![glyph(0, 0.), glyph(1, 10.), glyph(4, 27.)],
            }],
            len: 5,
        });
        on_cells(&mut shaped, px(10.));
        // The wide char in the middle of its two cells, what is after it
        // on the cell after them.
        let xs: Vec<f32> = shaped.runs[0]
            .glyphs
            .iter()
            .map(|glyph| f32::from(glyph.position.x))
            .collect();
        assert_eq!(xs, [0., 11.5, 30.]);
        assert_eq!(shaped.width, px(40.));
        assert_eq!(shaped.x_for_index(4), px(30.));
        assert_eq!(shaped.closest_index_for_x(px(29.)), 4);
        assert_eq!(shaped.closest_index_for_x(px(13.)), 1);
    }

    #[test]
    fn a_span_is_cut_where_the_rows_are() {
        let fold = Fold {
            starts: vec![px(0.), px(50.), px(100.)],
            left: px(10.),
            top: px(200.),
            line_height: px(20.),
        };
        let spans: Vec<_> = fold
            .spans(px(40.), px(120.))
            .iter()
            .map(|b| {
                (
                    f32::from(b.left()),
                    f32::from(b.top()),
                    f32::from(b.size.width),
                )
            })
            .collect();
        // The end of the first row, all of the second, the start of the last.
        assert_eq!(
            spans,
            [(50., 200., 10.), (10., 220., 50.), (10., 240., 20.)]
        );
        // Within a row, and at a row's start: on that row.
        assert_eq!(fold.spans(px(60.), px(70.)).len(), 1);
        assert_eq!(fold.at(px(50.)), point(px(10.), px(220.)));
        // Past the last row's start: on the last row, however far.
        assert_eq!(fold.at(px(300.)), point(px(210.), px(240.)));
    }

    #[test]
    fn whitespace_marks_go_by_char_columns() {
        // Mixed indent, a tab off its stop, and a space after CJK text: a
        // column is a char's, as `x_of` takes it, not a cell or a byte.
        let found: Vec<_> = whitespace_columns("\t  a\tb 中文 x").collect();
        assert_eq!(found, [(0, 1), (1, 0), (2, 0), (4, 1), (6, 0), (9, 0)]);
        // A no-break space, a narrow one, and a full-width one: each its
        // own mark.
        let found: Vec<_> = whitespace_columns("a\u{a0}b\u{202f}c\u{3000}d").collect();
        assert_eq!(found, [(1, 2), (3, 2), (5, 3)]);
        assert_eq!(whitespace_columns("abc").count(), 0);
    }

    #[test]
    fn hints_stand_before_labels_between_the_characters() {
        // `ab`: a hint before `b`, and a flash label there too.
        let (mut display, mut offsets) = expand_tabs("ab", 4);
        let hints = insert_texts(&mut display, &mut offsets, &[(1, ": T")]);
        let labels = insert_labels(&mut display, &mut offsets, &[(1, 'x')]);
        assert_eq!(display, "a: Txb");
        assert_eq!((&hints, &labels), (&vec![0, 3, 0], &vec![0, 1, 0]));
        // `b` is past both; `a` alone between offsets 0 and 1.
        assert_eq!(offsets, [0, 5, 6]);
        assert_eq!(offsets[1] - offsets[0] - hints[1] - labels[1], 1);
    }

    #[test]
    fn labels_stand_between_the_characters() {
        // A tab, then `ab`: the labels go before `a`, two of them, and
        // after `b`, at the end of the line.
        let (mut display, mut offsets) = expand_tabs("\tab", 4);
        assert_eq!(
            (display.as_str(), offsets.as_slice()),
            ("    ab", &[0, 4, 5, 6][..])
        );
        let before = insert_labels(&mut display, &mut offsets, &[(1, 'x'), (1, 'y'), (3, 'z')]);
        assert_eq!(display, "    xyabz");
        // Each column is where its character is, past its labels.
        assert_eq!(offsets, [0, 6, 7, 9]);
        assert_eq!(before, [0, 2, 0, 1]);

        // A label of more than a byte, and none at all.
        let (mut display, mut offsets) = expand_tabs("ab", 4);
        let before = insert_labels(&mut display, &mut offsets, &[(0, 'é')]);
        assert_eq!(
            (display.as_str(), offsets.as_slice()),
            ("éab", &[2, 3, 4][..])
        );
        assert_eq!(before, [2, 0, 0]);
        assert_eq!(insert_labels(&mut display, &mut offsets, &[]), [0, 0, 0]);
        assert_eq!(display, "éab");
    }
}
