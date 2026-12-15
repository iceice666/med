//! Boxes of text laid out on a grid of character cells, as a terminal
//! program draws them: rows, columns and grids of boxes, with padding,
//! gaps and borders, and text that wraps or is cut short. What comes out
//! is lines of text, the colors on them, and where each box is, so that
//! a tab of text can show it and still be moved about in as text.
//!
//! ```
//! use med_layout::{Content, GridRow, Node, Style, Track, lay_out};
//!
//! let commits = [("Ada", "first"), ("段先生", "修正")];
//! let rows = commits.iter().map(|(who, what)| GridRow {
//!     item: Some(*what),
//!     cells: vec![Node::text(*who), Node::text(*what)],
//! });
//! let table: Node<(), &str> = Node::new(
//!     Style::default(),
//!     Content::Grid {
//!         columns: vec![Track::Auto, Track::Grow(1.)],
//!         rows: rows.collect(),
//!     },
//! );
//! let laid = lay_out(&table, 20);
//! assert_eq!(laid.lines, ["Ada   first", "段先生修正"]);
//! // A row stands for its commit wherever the cursor is on it.
//! assert_eq!(laid.item_at(0, 4).map(|placed| placed.item), Some("first"));
//! ```
//!
//! Widths are in cells, as wide as a char of most scripts; a char of
//! Chinese, Japanese or Korean takes two. Places in the text that comes
//! out (`Paint`) are in chars, as the editor counts them; places of boxes
//! (`Placed`) in cells, which `cell_of` and `char_at` go between.

mod text;

pub use text::{cell_of, char_at, char_width, width};

use taffy::prelude::*;
use text::Glyph;

/// One box: how it is laid out, what it is to the program, and what is
/// in it. `P` is a color, `T` what the box stands for.
#[derive(Clone, Debug)]
pub struct Node<P, T> {
    pub style: Style<P>,
    /// What the box stands for, found again by where it is (`item_at`).
    pub item: Option<T>,
    pub content: Content<P, T>,
}

#[derive(Clone, Debug)]
pub enum Content<P, T> {
    /// Its children side by side.
    Row(Vec<Node<P, T>>),
    /// Its children one under another.
    Col(Vec<Node<P, T>>),
    /// Rows of boxes, one in each column, lined up.
    Grid {
        columns: Vec<Track>,
        rows: Vec<GridRow<P, T>>,
    },
    /// Text, in runs of a color each.
    Text(Vec<Run<P>>),
}

/// A row of a grid: a box for each column, from the first, and what the
/// row stands for, from one side of the grid to the other.
#[derive(Clone, Debug)]
pub struct GridRow<P, T> {
    pub item: Option<T>,
    pub cells: Vec<Node<P, T>>,
}

/// A part of some text, in a color of its own, or else the box's, and
/// over a color of its own, or else what is behind it.
#[derive(Clone, Debug)]
pub struct Run<P> {
    pub text: String,
    pub color: Option<P>,
    pub bg: Option<P>,
}

#[derive(Clone, Debug)]
pub struct Style<P> {
    pub width: Option<Size>,
    pub height: Option<Size>,
    /// A share of the room left over, next to others that grow.
    pub grow: Option<f32>,
    /// `false` keeps the box as wide as it would be when room runs out.
    pub shrink: Option<bool>,
    pub padding: Sides<u16>,
    /// Cells between children, both ways.
    pub gap: u16,
    /// Children across the way they go.
    pub align: Option<Align>,
    /// Children along it.
    pub justify: Option<Justify>,
    /// A line on each side that has it, a cell wide.
    pub border: Sides<bool>,
    pub border_color: Option<P>,
    /// Behind the box.
    pub bg: Option<P>,
    /// Of its text, and of what is in it that has none of its own.
    pub color: Option<P>,
    pub wrap: Wrap,
}

impl<P> Default for Style<P> {
    fn default() -> Self {
        Style {
            width: None,
            height: None,
            grow: None,
            shrink: None,
            padding: Sides::default(),
            gap: 0,
            align: None,
            justify: None,
            border: Sides::default(),
            border_color: None,
            bg: None,
            color: None,
            wrap: Wrap::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    Cells(u16),
    /// All the room there is.
    Full,
}

/// How wide a column of a grid is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    Cells(u16),
    /// As wide as the widest of what is in it, room allowing.
    Auto,
    /// A share of the room left over, next to the others that grow.
    Grow(f32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sides<V> {
    pub top: V,
    pub right: V,
    pub bottom: V,
    pub left: V,
}

impl<V: Copy> Sides<V> {
    pub fn all(value: V) -> Self {
        Sides {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Justify {
    Start,
    Center,
    End,
    /// The room left over between children.
    Between,
}

/// What text does where a line of it is wider than its box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Wrap {
    /// Go on in another line, broken between words.
    #[default]
    Wrap,
    /// Stop at the box's edge.
    Clip,
    /// Stop a cell short of it, with an ellipsis; such a box gives up room
    /// before any other.
    Truncate,
    /// Go on past it, to the right of the line, as long as it is: for code,
    /// whose lines are not to be broken or cut, last on its line. Such a
    /// box gives up room as one cut short does.
    Overflow,
}

impl<P, T> Node<P, T> {
    pub fn new(style: Style<P>, content: Content<P, T>) -> Self {
        Node {
            style,
            item: None,
            content,
        }
    }

    /// Text in the color of the box it is in.
    pub fn text(text: impl Into<String>) -> Self {
        let run = Run {
            text: text.into(),
            color: None,
            bg: None,
        };
        Node::new(Style::default(), Content::Text(vec![run]))
    }

    pub fn with_item(mut self, item: T) -> Self {
        self.item = Some(item);
        self
    }
}

/// A tree laid out: the lines of text, from the first, with no spaces at
/// their ends that have nothing behind them.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout<P, T> {
    /// How wide it was laid out, in cells: text that goes on past the
    /// edge (`Wrap::Overflow`) makes some lines wider.
    pub width: usize,
    pub lines: Vec<String>,
    /// The colors on the lines, in the order of the lines.
    pub paints: Vec<Paint<P>>,
    /// The boxes that stand for something, outer ones before the boxes
    /// in them.
    pub boxes: Vec<Placed<T>>,
}

/// Colors on a part of a line, from the char at `start` to the one before
/// `end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Paint<P> {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub color: Option<P>,
    pub bg: Option<P>,
}

/// Where a box that stands for something is, in cells from the top left.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed<T> {
    pub item: T,
    pub top: usize,
    pub left: usize,
    pub width: usize,
    pub height: usize,
    /// How many boxes it is in.
    pub depth: usize,
}

impl<T> Placed<T> {
    fn has(&self, line: usize, cell: usize) -> bool {
        (self.top..self.top + self.height).contains(&line)
            && (self.left..self.left + self.width).contains(&cell)
    }

    fn holds(&self, other: &Placed<T>) -> bool {
        self.depth < other.depth
            && self.top <= other.top
            && self.left <= other.left
            && other.top + other.height <= self.top + self.height
            && other.left + other.width <= self.left + self.width
    }
}

impl<P, T> Layout<P, T> {
    /// The innermost box at a char of a line that stands for something.
    /// Past the edge, it is the box at the edge: text that goes on past
    /// it is that box's.
    pub fn item_at(&self, line: usize, char: usize) -> Option<&Placed<T>> {
        let cell = cell_of(self.lines.get(line).map_or("", String::as_str), char);
        let cell = cell.min(self.width.saturating_sub(1));
        self.boxes
            .iter()
            .filter(|placed| placed.has(line, cell))
            .max_by_key(|placed| placed.depth)
    }

    /// The innermost boxes that stand for something on some lines, from
    /// `first` to `last`, and in the column of `cell`: in the order they
    /// were laid out.
    pub fn items_in(&self, first: usize, last: usize, cell: usize) -> Vec<&Placed<T>> {
        let cell = cell.min(self.width.saturating_sub(1));
        let column =
            |placed: &&Placed<T>| (placed.left..placed.left + placed.width).contains(&cell);
        let met: Vec<&Placed<T>> = self
            .boxes
            .iter()
            .filter(|placed| placed.top <= last && placed.top + placed.height > first)
            .filter(column)
            .collect();
        met.iter()
            .filter(|outer| !met.iter().any(|inner| outer.holds(inner)))
            .copied()
            .collect()
    }
}

/// What taffy is told of a box of text.
struct Leaf {
    lines: Vec<Vec<Glyph>>,
    wrap: Wrap,
}

impl Leaf {
    fn lines_at(&self, width: usize) -> Vec<Vec<Glyph>> {
        match self.wrap {
            Wrap::Wrap => self
                .lines
                .iter()
                .flat_map(|l| text::wrap(l, width))
                .collect(),
            Wrap::Clip | Wrap::Overflow => self.lines.clone(),
            Wrap::Truncate => self
                .lines
                .iter()
                .map(|l| text::truncate(l, width))
                .collect(),
        }
    }

    fn max_width(&self) -> usize {
        self.lines
            .iter()
            .map(|l| text::line_width(l))
            .max()
            .unwrap_or(0)
    }

    fn min_width(&self) -> usize {
        match self.wrap {
            Wrap::Wrap => self
                .lines
                .iter()
                .map(|l| text::min_width(l))
                .max()
                .unwrap_or(0),
            // Cut where its box ends, it can be in as little room as
            // there is: two columns of code that grow share the room.
            Wrap::Clip | Wrap::Truncate | Wrap::Overflow => self.max_width().min(1),
        }
    }

    fn measure(
        &self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<AvailableSpace>,
    ) -> taffy::Size<f32> {
        let width = known
            .width
            .map(|w| w.max(0.).round() as usize)
            .unwrap_or_else(|| match available.width {
                AvailableSpace::Definite(room) => self
                    .max_width()
                    .min(room.max(0.).round() as usize)
                    .max(self.min_width()),
                AvailableSpace::MinContent => self.min_width(),
                AvailableSpace::MaxContent => self.max_width(),
            });
        let height = known
            .height
            .unwrap_or_else(|| self.lines_at(width).len() as f32);
        let width = match (known.width, self.wrap) {
            (Some(w), _) => w,
            (None, Wrap::Wrap) => self
                .lines_at(width)
                .iter()
                .map(|l| text::line_width(l))
                .max()
                .unwrap_or(0) as f32,
            (None, _) => width as f32,
        };
        taffy::Size { width, height }
    }
}

fn dimension(size: Option<Size>) -> Dimension {
    match size {
        None => Dimension::auto(),
        Some(Size::Cells(cells)) => Dimension::length(cells as f32),
        Some(Size::Full) => Dimension::percent(1.),
    }
}

fn track(track: Track) -> GridTemplateComponent<String> {
    match track {
        Track::Cells(cells) => length(cells as f32),
        Track::Auto => auto(),
        Track::Grow(share) => fr(share),
    }
}

/// The style taffy lays a box out by.
fn taffy_style<P, T>(node: &Node<P, T>) -> taffy::Style {
    let style = &node.style;
    let side = |on: bool| LengthPercentage::length(if on { 1. } else { 0. });
    let cells = |n: u16| LengthPercentage::length(n as f32);
    let mut laid = taffy::Style {
        size: taffy::Size {
            width: dimension(style.width),
            height: dimension(style.height),
        },
        padding: Rect {
            top: cells(style.padding.top),
            right: cells(style.padding.right),
            bottom: cells(style.padding.bottom),
            left: cells(style.padding.left),
        },
        border: Rect {
            top: side(style.border.top),
            right: side(style.border.right),
            bottom: side(style.border.bottom),
            left: side(style.border.left),
        },
        // Along the way the children go; a grid's between its columns.
        gap: match node.content {
            Content::Col(_) => taffy::Size {
                width: cells(0),
                height: cells(style.gap),
            },
            _ => taffy::Size {
                width: cells(style.gap),
                height: cells(0),
            },
        },
        flex_grow: style.grow.unwrap_or(0.),
        flex_shrink: match style.shrink {
            Some(false) => 0.,
            _ => 1.,
        },
        ..Default::default()
    };
    if let Some(align) = style.align {
        laid.align_items = match align {
            Align::Start => AlignItems::START,
            Align::Center => AlignItems::CENTER,
            Align::End => AlignItems::END,
        };
    }
    if let Some(justify) = style.justify {
        laid.justify_content = match justify {
            Justify::Start => JustifyContent::START,
            Justify::Center => JustifyContent::CENTER,
            Justify::End => JustifyContent::END,
            Justify::Between => JustifyContent::SPACE_BETWEEN,
        };
    }
    match &node.content {
        Content::Row(_) => laid.flex_direction = FlexDirection::Row,
        Content::Col(_) => laid.flex_direction = FlexDirection::Column,
        Content::Grid { columns, .. } => {
            laid.display = Display::Grid;
            laid.grid_template_columns = columns.iter().copied().map(track).collect();
        }
        Content::Text(_) => {}
    }
    // Text that is cut short gives up its room first; other text can be
    // made no narrower than its widest word.
    if let Content::Text(_) = node.content
        && matches!(style.wrap, Wrap::Truncate | Wrap::Overflow)
        && style.shrink.is_none()
    {
        laid.flex_shrink = 1000.;
    }
    laid
}

/// Lay a tree out `width` cells wide, as tall as it takes.
pub fn lay_out<P: Clone + PartialEq, T: Clone>(root: &Node<P, T>, width: u16) -> Layout<P, T> {
    let mut tree: TaffyTree<Leaf> = TaffyTree::new();
    let root_id = add(&mut tree, root, Some(width));
    tree.compute_layout_with_measure(
        root_id,
        taffy::Size {
            width: AvailableSpace::Definite(width as f32),
            height: AvailableSpace::MaxContent,
        },
        |inputs, _, leaf, style| {
            taffy::compute_leaf_layout(
                inputs,
                style,
                |_, _| 0.,
                |known, available| match &leaf {
                    Some(leaf) => leaf.measure(known, available),
                    None => taffy::Size::ZERO,
                },
            )
        },
    )
    .expect("a tree made here is laid out");

    let size = tree.layout(root_id).expect("the root is in the tree").size;
    let mut canvas = Canvas::new(width as usize, size.height.max(0.).round() as usize);
    let mut boxes = Vec::new();
    let whole = Area {
        top: 0,
        left: 0,
        bottom: canvas.height,
        right: canvas.width,
    };
    let mut painter = Painter {
        tree: &tree,
        canvas: &mut canvas,
        boxes: &mut boxes,
    };
    painter.paint(root, root_id, (0., 0.), whole, None, 0);
    let (lines, paints) = canvas.into_text();
    Layout {
        width: width as usize,
        lines,
        paints,
        boxes,
    }
}

/// A box and what is in it added to the tree; the root, `width` wide.
fn add<P, T>(tree: &mut TaffyTree<Leaf>, node: &Node<P, T>, width: Option<u16>) -> NodeId {
    let mut style = taffy_style(node);
    if let Some(width) = width
        && node.style.width.is_none()
    {
        style.size.width = Dimension::length(width as f32);
    }
    let added = match &node.content {
        Content::Row(children) | Content::Col(children) => {
            let ids: Vec<NodeId> = children
                .iter()
                .map(|child| add(tree, child, None))
                .collect();
            tree.new_with_children(style, &ids)
        }
        // Each cell in its row, however many cells the rows before had.
        Content::Grid { rows, .. } => {
            let mut ids = Vec::new();
            for (at, row) in rows.iter().enumerate() {
                for cell in &row.cells {
                    let id = add(tree, cell, None);
                    let mut placed = tree.style(id).expect("just added").clone();
                    placed.grid_row = taffy::Line {
                        start: line(at as i16 + 1),
                        end: span(1),
                    };
                    tree.set_style(id, placed).expect("just added");
                    ids.push(id);
                }
            }
            tree.new_with_children(style, &ids)
        }
        Content::Text(runs) => {
            let texts: Vec<&str> = runs.iter().map(|run| run.text.as_str()).collect();
            let leaf = Leaf {
                lines: text::glyph_lines(&texts),
                wrap: node.style.wrap,
            };
            tree.new_leaf_with_context(style, leaf)
        }
    };
    added.expect("taffy takes a new node")
}

/// A part of the canvas, in cells: what is drawn of a box is cut to it.
#[derive(Clone, Copy, Debug)]
struct Area {
    top: usize,
    left: usize,
    bottom: usize,
    right: usize,
}

impl Area {
    /// The part of it in `other`: empty, its far sides at its near ones,
    /// where there is none.
    fn within(self, other: Area) -> Area {
        let (top, left) = (self.top.max(other.top), self.left.max(other.left));
        Area {
            top,
            left,
            bottom: self.bottom.min(other.bottom).max(top),
            right: self.right.min(other.right).max(left),
        }
    }

    fn has(self, line: usize, cell: usize) -> bool {
        (self.top..self.bottom).contains(&line) && (self.left..self.right).contains(&cell)
    }
}

/// What a cell shows: most often one char, kept without a `String` of
/// its own, as a canvas has a cell for each place of each line.
#[derive(Clone, Debug, PartialEq)]
enum Glyphs {
    One(char),
    /// A letter with marks over it, and the like.
    Many(Box<str>),
}

impl Glyphs {
    fn of(glyph: &str) -> Self {
        let mut chars = glyph.chars();
        match (chars.next(), chars.next()) {
            (Some(one), None) => Glyphs::One(one),
            _ => Glyphs::Many(glyph.into()),
        }
    }

    /// Put them at the end of `line`: how many chars that is.
    fn push_to(&self, line: &mut String) -> usize {
        match self {
            Glyphs::One(one) => {
                line.push(*one);
                1
            }
            Glyphs::Many(many) => {
                line.push_str(many);
                many.chars().count()
            }
        }
    }
}

/// One cell: a glyph, or the right half of a wide one before it.
#[derive(Clone, Debug)]
struct Cell<P> {
    text: Glyphs,
    /// 0 for the right half of a wide glyph.
    width: usize,
    color: Option<P>,
    bg: Option<P>,
}

impl<P> Cell<P> {
    fn blank() -> Self {
        Cell {
            text: Glyphs::One(' '),
            width: 1,
            color: None,
            bg: None,
        }
    }
}

struct Canvas<P> {
    width: usize,
    height: usize,
    cells: Vec<Vec<Cell<P>>>,
}

impl<P: Clone + PartialEq> Canvas<P> {
    fn new(width: usize, height: usize) -> Self {
        Canvas {
            width,
            height,
            // A line is as long as what is drawn on it: blank cells are only
            // those before what is.
            cells: (0..height).map(|_| Vec::new()).collect(),
        }
    }

    /// Put a glyph a cell or two wide at a place, in `area`; the halves of
    /// wide glyphs it covers part of are left blank.
    fn put(
        &mut self,
        line: usize,
        cell: usize,
        glyph: &str,
        width: usize,
        color: Option<P>,
        area: Area,
    ) {
        if !area.has(line, cell) || (width > 1 && !area.has(line, cell + width - 1)) {
            return;
        }
        let row = &mut self.cells[line];
        // Text that goes on past the right edge makes its line longer.
        if row.len() < cell + width {
            row.resize_with(cell + width, Cell::blank);
        }
        let blank = |cell: &mut Cell<P>| {
            cell.text = Glyphs::One(' ');
            cell.width = 1;
        };
        if row[cell].width == 0 && cell > 0 {
            blank(&mut row[cell - 1]);
        }
        let end = cell + width;
        if end < row.len() && row[end].width == 0 {
            blank(&mut row[end]);
        }
        row[cell].text = Glyphs::of(glyph);
        row[cell].width = width;
        row[cell].color = color.clone();
        for half in &mut row[cell + 1..end] {
            half.text = Glyphs::One(' ');
            half.width = 0;
            half.color = color.clone();
        }
    }

    fn fill(&mut self, area: Area, bg: &P) {
        for row in &mut self.cells[area.top..area.bottom] {
            if row.len() < area.right {
                row.resize_with(area.right, Cell::blank);
            }
            for cell in &mut row[area.left..area.right] {
                cell.bg = Some(bg.clone());
            }
        }
    }

    /// The lines, and the colors on them in chars.
    fn into_text(self) -> (Vec<String>, Vec<Paint<P>>) {
        let mut lines = Vec::with_capacity(self.height);
        let mut paints = Vec::new();
        for (index, row) in self.cells.into_iter().enumerate() {
            let kept = row
                .iter()
                .rposition(|cell| cell.text != Glyphs::One(' ') || cell.bg.is_some())
                .map_or(0, |last| last + 1);
            let mut line = String::new();
            let mut char = 0;
            for cell in &row[..kept] {
                if cell.width == 0 {
                    continue;
                }
                let start = char;
                char += cell.text.push_to(&mut line);
                if cell.color.is_none() && cell.bg.is_none() {
                    continue;
                }
                match paints.last_mut() {
                    Some(Paint {
                        line: at,
                        end,
                        color,
                        bg,
                        ..
                    }) if *at == index
                        && *end == start
                        && *color == cell.color
                        && *bg == cell.bg =>
                    {
                        *end = char;
                    }
                    _ => paints.push(Paint {
                        line: index,
                        start,
                        end: char,
                        color: cell.color.clone(),
                        bg: cell.bg.clone(),
                    }),
                }
            }
            lines.push(line);
        }
        (lines, paints)
    }
}

struct Painter<'a, P, T> {
    tree: &'a TaffyTree<Leaf>,
    canvas: &'a mut Canvas<P>,
    boxes: &'a mut Vec<Placed<T>>,
}

impl<P: Clone + PartialEq, T: Clone> Painter<'_, P, T> {
    /// Draw a box laid out at `id`, its parent's top left at `origin`, cut
    /// to `clip`, its text in `color` if it has none of its own.
    fn paint(
        &mut self,
        node: &Node<P, T>,
        id: NodeId,
        origin: (f32, f32),
        clip: Area,
        color: Option<P>,
        depth: usize,
    ) {
        let layout = *self.tree.layout(id).expect("a node of the tree");
        let x = origin.0 + layout.location.x;
        let y = origin.1 + layout.location.y;
        let cell = |v: f32| v.max(0.).round() as usize;
        let outer = Area {
            top: cell(y),
            left: cell(x),
            bottom: cell(y + layout.size.height),
            right: cell(x + layout.size.width),
        };
        let area = outer.within(clip);
        let style = &node.style;
        let color = style.color.clone().or(color);
        if let Some(item) = &node.item {
            self.boxes.push(Placed {
                item: item.clone(),
                top: outer.top,
                left: outer.left,
                width: outer.right.saturating_sub(outer.left),
                height: outer.bottom.saturating_sub(outer.top),
                depth,
            });
        }
        if area.top >= area.bottom || area.left >= area.right {
            return;
        }
        if let Some(bg) = &style.bg {
            self.canvas.fill(area, bg);
        }
        self.border(
            style,
            outer,
            area,
            style.border_color.clone().or(color.clone()),
        );
        let inner = Area {
            top: outer.top + cell(layout.border.top + layout.padding.top),
            left: outer.left + cell(layout.border.left + layout.padding.left),
            bottom: outer
                .bottom
                .saturating_sub(cell(layout.border.bottom + layout.padding.bottom)),
            right: outer
                .right
                .saturating_sub(cell(layout.border.right + layout.padding.right)),
        };
        match &node.content {
            Content::Row(children) | Content::Col(children) => {
                let ids = self.tree.children(id).expect("a node of the tree");
                for (child, child_id) in children.iter().zip(ids) {
                    self.paint(child, child_id, (x, y), area, color.clone(), depth + 1);
                }
            }
            Content::Grid { rows, .. } => {
                let mut ids = self
                    .tree
                    .children(id)
                    .expect("a node of the tree")
                    .into_iter();
                for row in rows {
                    let row_ids: Vec<NodeId> = ids.by_ref().take(row.cells.len()).collect();
                    // A row is as tall as its tallest cell, as wide as the
                    // grid's inside.
                    if let Some(item) = &row.item {
                        let spans = row_ids.iter().map(|&cell_id| {
                            let laid = self.tree.layout(cell_id).expect("a node of the tree");
                            (
                                cell(y + laid.location.y),
                                cell(y + laid.location.y + laid.size.height),
                            )
                        });
                        let (top, bottom) = spans
                            .fold((usize::MAX, 0), |(top, bottom), (from, to)| {
                                (top.min(from), bottom.max(to))
                            });
                        if top < bottom {
                            self.boxes.push(Placed {
                                item: item.clone(),
                                top,
                                left: inner.left,
                                width: inner.right.saturating_sub(inner.left),
                                height: bottom - top,
                                depth: depth + 1,
                            });
                        }
                    }
                    for (cell_node, cell_id) in row.cells.iter().zip(row_ids) {
                        self.paint(cell_node, cell_id, (x, y), area, color.clone(), depth + 2);
                    }
                }
            }
            Content::Text(runs) => {
                let leaf = self.tree.get_node_context(id).expect("text has its lines");
                let room = inner.right.saturating_sub(inner.left);
                let mut text_area = inner.within(area);
                if node.style.wrap == Wrap::Overflow {
                    text_area.right = usize::MAX;
                }
                for (row, line) in leaf.lines_at(room).iter().enumerate() {
                    let mut at = inner.left;
                    for glyph in line {
                        let run = &runs[glyph.run];
                        let paint = run.color.clone().or(color.clone());
                        self.canvas.put(
                            inner.top + row,
                            at,
                            &glyph.text,
                            glyph.width,
                            paint,
                            text_area,
                        );
                        if let Some(bg) = &run.bg {
                            let cells = Area {
                                top: inner.top + row,
                                left: at,
                                bottom: inner.top + row + 1,
                                right: at + glyph.width,
                            };
                            self.canvas.fill(cells.within(text_area), bg);
                        }
                        at += glyph.width;
                    }
                }
            }
        }
    }

    fn border(&mut self, style: &Style<P>, outer: Area, area: Area, color: Option<P>) {
        let sides = style.border;
        if !(sides.top || sides.right || sides.bottom || sides.left) {
            return;
        }
        let (top, left) = (outer.top, outer.left);
        let (Some(bottom), Some(right)) = (outer.bottom.checked_sub(1), outer.right.checked_sub(1))
        else {
            return;
        };
        let mut put = |line: usize, cell: usize, glyph: &str| {
            self.canvas.put(line, cell, glyph, 1, color.clone(), area);
        };
        for cell in left..=right {
            if sides.top {
                put(top, cell, "─");
            }
            if sides.bottom {
                put(bottom, cell, "─");
            }
        }
        for line in top..=bottom {
            if sides.left {
                put(line, left, "│");
            }
            if sides.right {
                put(line, right, "│");
            }
        }
        let corners = [
            (sides.top && sides.left, top, left, "┌"),
            (sides.top && sides.right, top, right, "┐"),
            (sides.bottom && sides.left, bottom, left, "└"),
            (sides.bottom && sides.right, bottom, right, "┘"),
        ];
        for (on, line, cell, glyph) in corners {
            if on {
                put(line, cell, glyph);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type N = Node<&'static str, &'static str>;

    fn text(words: &str) -> N {
        Node::text(words)
    }

    fn styled(style: Style<&'static str>, content: Content<&'static str, &'static str>) -> N {
        Node::new(style, content)
    }

    fn col(children: Vec<N>) -> N {
        styled(Style::default(), Content::Col(children))
    }

    fn row(children: Vec<N>) -> N {
        styled(Style::default(), Content::Row(children))
    }

    /// A grid of rows that stand for nothing.
    fn grid(columns: Vec<Track>, rows: Vec<Vec<N>>) -> N {
        let rows = rows
            .into_iter()
            .map(|cells| GridRow { item: None, cells })
            .collect();
        styled(Style::default(), Content::Grid { columns, rows })
    }

    fn cut(words: &str) -> N {
        let mut node = text(words);
        node.style.wrap = Wrap::Truncate;
        node
    }

    fn lines(node: &N, width: u16) -> Vec<String> {
        lay_out(node, width).lines
    }

    #[test]
    fn text_wraps_to_the_width() {
        let tree = col(vec![text("one two three"), text("four")]);
        assert_eq!(lines(&tree, 8), ["one two", "three", "four"]);
        assert_eq!(lines(&tree, 40), ["one two three", "four"]);
        // Lines it says itself are lines.
        assert_eq!(lines(&text("a\nb"), 10), ["a", "b"]);
    }

    #[test]
    fn what_grows_takes_the_room_left() {
        let mut spacer = col(vec![]);
        spacer.style.grow = Some(1.);
        let tree = row(vec![text("Staged (2)"), spacer, text("u unstage")]);
        assert_eq!(lines(&tree, 30), ["Staged (2)           u unstage"]);
        let mut between = row(vec![text("left"), text("right")]);
        between.style.justify = Some(Justify::Between);
        assert_eq!(lines(&between, 12), ["left   right"]);
        let mut gapped = row(vec![text("a"), text("b"), text("c")]);
        gapped.style.gap = 2;
        assert_eq!(lines(&gapped, 12), ["a  b  c"]);
    }

    #[test]
    fn a_grid_lines_its_columns_up_whatever_the_script() {
        let commits = [
            (
                "2b5db1e",
                "feat: a fairly long subject that runs on",
                "Brian Duan",
                "32 hours ago",
            ),
            ("ddb14f5", "修正：中文標題的寬度", "段先生", "5 days ago"),
            ("782b28e", "first", "Ada", "2 weeks ago"),
        ];
        let cells = commits
            .iter()
            .map(|(hash, subject, who, when)| vec![text(hash), cut(subject), text(who), text(when)])
            .collect();
        let mut table = grid(
            vec![Track::Cells(8), Track::Grow(1.), Track::Auto, Track::Auto],
            cells,
        );
        table.style.gap = 1;
        assert_eq!(
            lines(&table, 60),
            [
                "2b5db1e  feat: a fairly long subjec… Brian Duan 32 hours ago",
                "ddb14f5  修正：中文標題的寬度        段先生     5 days ago",
                "782b28e  first                       Ada        2 weeks ago",
            ]
        );
        // Who and when are there however narrow: the subject gives way.
        let narrow = lines(&table, 44);
        assert_eq!(
            narrow,
            [
                "2b5db1e  feat: a fa… Brian Duan 32 hours ago",
                "ddb14f5  修正：中文… 段先生     5 days ago",
                "782b28e  first       Ada        2 weeks ago",
            ]
        );
        for line in &narrow {
            assert!(width(line) <= 44, "{line}");
        }
    }

    #[test]
    fn a_grid_row_stands_for_its_commit_from_side_to_side() {
        let commits = [
            ("2b5db1e", "a long subject", "Brian"),
            ("ddb14f5", "修正", "段先生"),
        ];
        let rows = commits
            .iter()
            .map(|(hash, subject, who)| GridRow {
                item: Some(*hash),
                cells: vec![text(hash), cut(subject), text(who)],
            })
            .collect();
        let mut table = styled(
            Style::default(),
            Content::Grid {
                columns: vec![Track::Auto, Track::Grow(1.), Track::Auto],
                rows,
            },
        );
        table.style.gap = 2;
        let mut list = col(vec![text("Commits (2)"), table]);
        list.style.padding.left = 1;
        let laid = lay_out(&list, 34);
        assert_eq!(
            laid.lines,
            [
                " Commits (2)",
                " 2b5db1e  a long subject    Brian",
                " ddb14f5  修正              段先生",
            ]
        );
        // Wherever the cursor is on a row, in the gaps and after a short
        // subject too, it is on that commit; on the heading, on none.
        for (line, hash) in [(1, "2b5db1e"), (2, "ddb14f5")] {
            for char in 1..laid.lines[line].chars().count() {
                let found = laid.item_at(line, char).map(|placed| placed.item);
                assert_eq!(found, Some(hash), "line {line}, char {char}");
            }
        }
        assert_eq!(laid.item_at(0, 3), None);
        // Lines chosen are the commits on them.
        let chosen: Vec<_> = laid
            .items_in(0, 2, 12)
            .iter()
            .map(|placed| placed.item)
            .collect();
        assert_eq!(chosen, ["2b5db1e", "ddb14f5"]);
    }

    #[test]
    fn text_cut_short_gives_way_in_a_row() {
        let stash = row(vec![
            text("stash@{0}"),
            text(" "),
            cut("WIP on main: 2b5db1e feat: a fairly long subject"),
            text("  54 seconds ago"),
        ]);
        assert_eq!(
            lines(&stash, 40),
            ["stash@{0} WIP on main: …  54 seconds ago"]
        );
        assert_eq!(width(&lines(&stash, 40)[0]), 40);
        // With room, it is all there.
        assert_eq!(
            lines(&stash, 80),
            ["stash@{0} WIP on main: 2b5db1e feat: a fairly long subject  54 seconds ago"]
        );
    }

    #[test]
    fn children_go_to_the_middle_or_the_end() {
        let mut middle = row(vec![text("ab")]);
        middle.style.justify = Some(Justify::Center);
        assert_eq!(lines(&middle, 6), ["  ab"]);
        let mut end = row(vec![text("ab")]);
        end.style.justify = Some(Justify::End);
        assert_eq!(lines(&end, 6), ["    ab"]);
        // Across: a short box beside a tall one.
        let tall = text("1\n2\n3");
        let mut low = row(vec![tall.clone(), text("x")]);
        low.style.align = Some(Align::End);
        assert_eq!(lines(&low, 6), ["1", "2", "3x"]);
        let mut centered = row(vec![tall, text("x")]);
        centered.style.align = Some(Align::Center);
        assert_eq!(lines(&centered, 6), ["1", "2x", "3"]);
    }

    #[test]
    fn a_box_has_its_border_and_padding() {
        let mut boxed = col(vec![text("hi")]);
        boxed.style.border = Sides::all(true);
        boxed.style.padding = Sides {
            left: 1,
            right: 1,
            ..Sides::default()
        };
        boxed.style.width = Some(Size::Cells(8));
        assert_eq!(lines(&boxed, 20), ["┌──────┐", "│ hi   │", "└──────┘"]);
        // Only some sides.
        let mut ruled = col(vec![text("Commits")]);
        ruled.style.border.bottom = true;
        assert_eq!(lines(&ruled, 7), ["Commits", "───────"]);
    }

    #[test]
    fn a_run_has_a_color_behind_it_of_its_own() {
        let word = |text: &str, bg| Run {
            text: text.into(),
            color: None,
            bg,
        };
        let changed = styled(
            Style {
                wrap: Wrap::Overflow,
                ..Style::default()
            },
            Content::Text(vec![
                word("let ", None),
                word("中文", Some("changed")),
                word(" = 1;", None),
            ]),
        );
        // Past the edge, as code goes on.
        let laid = lay_out(&col(vec![changed]), 6);
        assert_eq!(laid.lines, ["let 中文 = 1;"]);
        assert_eq!(
            laid.paints,
            [Paint {
                line: 0,
                start: 4,
                end: 6,
                color: None,
                bg: Some("changed"),
            }]
        );
    }

    #[test]
    fn colors_are_given_in_chars() {
        let mut heading = styled(
            Style::default(),
            Content::Text(vec![
                Run {
                    text: "段先生 ".into(),
                    color: Some("warning"),
                    bg: None,
                },
                Run {
                    text: "first".into(),
                    color: None,
                    bg: None,
                },
            ]),
        );
        heading.style.color = Some("muted");
        let mut tree = col(vec![heading, text("plain")]);
        tree.style.bg = None;
        let laid = lay_out(&tree, 20);
        assert_eq!(laid.lines, ["段先生 first", "plain"]);
        assert_eq!(
            laid.paints,
            [
                Paint {
                    line: 0,
                    start: 0,
                    end: 4,
                    color: Some("warning"),
                    bg: None
                },
                Paint {
                    line: 0,
                    start: 4,
                    end: 9,
                    color: Some("muted"),
                    bg: None
                },
            ]
        );
        // A box's color behind it all, to the end of its lines.
        let mut shaded = col(vec![text("ab")]);
        shaded.style.bg = Some("selection");
        shaded.style.width = Some(Size::Cells(4));
        let laid = lay_out(&shaded, 10);
        assert_eq!(laid.lines, ["ab  "]);
        assert_eq!(
            laid.paints,
            [Paint {
                line: 0,
                start: 0,
                end: 4,
                color: None,
                bg: Some("selection")
            }]
        );
    }

    #[test]
    fn text_cut_short_with_a_shrink_of_its_own_keeps_its_room() {
        let cut = |words: &str, shrink: Option<bool>| {
            styled(
                Style {
                    wrap: Wrap::Truncate,
                    shrink,
                    ..Style::default()
                },
                Content::Text(vec![Run {
                    text: words.into(),
                    color: None,
                    bg: None,
                }]),
            )
        };
        let line = row(vec![
            cut("(HEAD -> main, feature)", None),
            cut("what the commit says", Some(true)),
        ]);
        assert_eq!(lines(&line, 30), ["(HEAD -> …what the commit says"]);
    }

    #[test]
    fn code_goes_on_past_the_edge() {
        let code = |words: &str| {
            styled(
                Style {
                    wrap: Wrap::Overflow,
                    ..Style::default()
                },
                Content::Text(vec![Run {
                    text: words.into(),
                    color: Some("code"),
                    bg: None,
                }]),
            )
        };
        let tree = col(vec![
            row(vec![text("head"), text("right")]),
            code("a line of code wider than the view"),
            code("short"),
        ]);
        let laid = lay_out(&tree, 12);
        assert_eq!(
            laid.lines,
            ["headright", "a line of code wider than the view", "short"]
        );
        // Its colors go on as far, and it is one line, not more.
        assert_eq!(laid.paints[0].end, 34);
        // Past the edge, it is the box at the edge.
        let boxed = col(vec![
            code("a line of code wider than the view").with_item("code"),
        ]);
        let laid = lay_out(&boxed, 12);
        assert_eq!(laid.item_at(0, 30).map(|placed| placed.item), Some("code"));
        // It does not push what is beside it, which is drawn over it: it
        // is for the last thing on a line.
        let beside = row(vec![code("a long line of code"), text("|")]);
        assert_eq!(lines(&beside, 10), ["a long li|e of code"]);
    }

    #[test]
    fn columns_that_grow_share_the_room_whatever_is_cut_in_them() {
        let clipped = |words: &str| {
            styled(
                Style {
                    wrap: Wrap::Clip,
                    ..Style::default()
                },
                Content::Text(vec![Run {
                    text: words.into(),
                    color: None,
                    bg: None,
                }]),
            )
        };
        let table = grid(
            vec![Track::Grow(1.), Track::Cells(1), Track::Grow(1.)],
            vec![vec![
                clipped("a line longer than half"),
                text("|"),
                clipped("b"),
            ]],
        );
        assert_eq!(lines(&table, 21), ["a line lon|b"]);
        // A color behind what is cut off is cut off with it.
        let mut behind = clipped("a line longer than half");
        if let Content::Text(runs) = &mut behind.content {
            runs[0].bg = Some("changed");
        }
        let table = grid(
            vec![Track::Grow(1.), Track::Cells(1), Track::Grow(1.)],
            vec![vec![behind, text("|"), clipped("b")]],
        );
        let laid = lay_out(&table, 21);
        assert_eq!(laid.lines, ["a line lon|b"]);
        assert_eq!((laid.paints[0].start, laid.paints[0].end), (0, 10));
    }

    #[test]
    fn a_wide_char_that_does_not_fit_is_left_out() {
        let mut narrow = col(vec![styled(
            Style {
                wrap: Wrap::Clip,
                ..Style::default()
            },
            Content::Text(vec![Run {
                text: "ab中".into(),
                color: None,
                bg: None,
            }]),
        )]);
        narrow.style.width = Some(Size::Cells(3));
        assert_eq!(lines(&row(vec![narrow, text("|")]), 10), ["ab |"]);
    }

    #[test]
    fn boxes_are_found_by_where_they_are() {
        let file = |name: &'static str| text(name).with_item(name);
        let section =
            col(vec![text("Staged (2)"), file("a.txt"), file("新檔案.txt")]).with_item("staged");
        let detail = col(vec![text("diff"), text("+two")]).with_item("diff");
        let mut tree = row(vec![section, detail]);
        tree.style.gap = 2;
        let laid = lay_out(&tree, 30);
        assert_eq!(
            laid.lines,
            ["Staged (2)  diff", "a.txt       +two", "新檔案.txt"]
        );
        let at = |line, char| laid.item_at(line, char).map(|placed| placed.item);
        assert_eq!(at(0, 0), Some("staged"));
        assert_eq!(at(1, 2), Some("a.txt"));
        // After 新檔案, three chars in, is cell 6, still the file's.
        assert_eq!(at(2, 3), Some("新檔案.txt"));
        assert_eq!(at(1, 13), Some("diff"));
        // Between the two, in the gap, nothing.
        assert_eq!(at(1, 11), None);
        assert_eq!(at(5, 0), None);
        let between = |first, last, cell| {
            laid.items_in(first, last, cell)
                .iter()
                .map(|placed| placed.item)
                .collect::<Vec<_>>()
        };
        // In the column of the cursor, the innermost.
        assert_eq!(between(1, 2, 0), ["a.txt", "新檔案.txt"]);
        // The section holds the files, which are what is chosen.
        assert_eq!(between(0, 2, 0), ["a.txt", "新檔案.txt"]);
        assert_eq!(between(0, 1, 13), ["diff"]);
        assert_eq!(laid.boxes.len(), 4);
        assert_eq!(laid.boxes[0].depth, 1);
        assert_eq!(laid.boxes[1].depth, 2);
    }
}
