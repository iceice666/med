//! A program's layout shown as the text of one of its tabs, laid out on
//! the tab's character cells: rows, columns and grids of boxes, as a
//! panel's layout is written, but each box text that the cursor moves
//! over, searches and copies as any other.
//!
//! ```lisp
//! (open-scratch "branches")
//! (render-view
//!   (col
//!     (text "Branches" :color 'info)
//!     (grid :columns (list 'auto '(grow 1) 'auto) :gap 2
//!       (map (fn (b)
//!              (grid-row :item b
//!                (text (get b :name)) (text (get b :subject) :truncate true)
//!                (text (get b :date) :color 'muted-foreground)))
//!            branches))))
//! (view-item)                    ; what the box at the cursor stands for
//! (view-items '(3 1) '(9 1))     ; those on some lines, in the cursor's column
//! (view-size)                    ; (columns lines) the tab has room for
//! ```
//!
//! The layout is laid out as wide as the tab, and again when the tab is
//! made wider or narrower. Drawn again, the cursor stays on the box with
//! the same `:key` (its `:item`, if not given), as far into it as it was.

use crate::editor::{Decoration, Editor};
use crate::panel::{Color, Tag, TextTree, layout_node, text_tree, wrong};
use crate::script;
use gpui::{App, Context, Entity, SharedString};
use med_layout::{Layout, cell_of, char_at};
use med_lisp::{Error, ErrorKind, Interp, Value};
use std::time::Duration;

/// The decorations a view's colors are, apart from the program's own.
const GROUP: &str = "render-view";

/// How wide a view is laid out before its tab has been drawn.
const FIRST_WIDTH: u16 = 100;

/// How long the tab's width has to stay as it is before the view is laid
/// out for it, as a window's edge is dragged.
const SETTLE: Duration = Duration::from_millis(120);

/// A view, as it was given and as it was laid out.
pub(crate) struct TextView {
    tree: TextTree,
    palette: Vec<Color>,
    laid: Layout<usize, Tag>,
    width: u16,
}

/// The innermost box at a place that stands for something, how far down
/// it the place is, and at which cell.
fn tag_at(laid: &Layout<usize, Tag>, line: usize, col: usize) -> Option<(&Tag, usize, usize)> {
    let placed = laid.item_at(line, col)?;
    let text = laid.lines.get(line).map_or("", String::as_str);
    Some((&placed.item, line - placed.top, cell_of(text, col)))
}

impl Editor {
    /// Show `tree` as the text of the tab, in place of what it had.
    pub(crate) fn show_view(
        &mut self,
        tree: TextTree,
        palette: Vec<Color>,
        cx: &mut Context<Self>,
    ) {
        let width = self.view_cells.map_or(FIRST_WIDTH, |(columns, _)| columns);
        let before = self.view.take();
        self.lay_view_out(tree, palette, width, before.map(|view| view.laid), cx);
    }

    /// The tab is as wide as it will be for now: lay the view out for it.
    fn view_resized(&mut self, cx: &mut Context<Self>) {
        self.view_task = None;
        let Some(width) = self.view_cells.map(|(columns, _)| columns) else {
            return;
        };
        if let Some(view) = self.view.take_if(|view| view.width != width) {
            let TextView {
                tree,
                palette,
                laid,
                ..
            } = view;
            self.lay_view_out(tree, palette, width, Some(laid), cx);
        }
    }

    /// The tab has room for `cells`, columns and lines: if that is another
    /// width than the view was laid out for, lay it out again once it
    /// settles.
    pub(crate) fn view_has_room(&mut self, cells: (u16, u16), cx: &mut Context<Self>) {
        // Drawn the first time, it was laid out before its width was known:
        // again at once if that was not it, not once the width settles.
        let first = !std::mem::replace(&mut self.view_drawn, true);
        if self.view_cells == Some(cells) {
            return;
        }
        self.view_cells = Some(cells);
        if self.view.as_ref().is_some_and(|view| view.width != cells.0) {
            self.view_task = Some(cx.spawn(async move |this, cx| {
                if !first {
                    cx.background_executor().timer(SETTLE).await;
                }
                this.update(cx, |this, cx| this.view_resized(cx)).ok();
            }));
        }
    }

    /// Lay `tree` out `width` wide as the tab's text, the cursor kept on
    /// the box it was on in `before`, the view laid out last.
    fn lay_view_out(
        &mut self,
        tree: TextTree,
        palette: Vec<Color>,
        width: u16,
        before: Option<Layout<usize, Tag>>,
        cx: &mut Context<Self>,
    ) {
        let laid = med_layout::lay_out(&tree, width);
        let point = self.buf.offset_to_point(self.vim.cursor);
        let kept = before.as_ref().and_then(|before| {
            let (tag, down, cell) = tag_at(before, point.row, point.col)?;
            Some((tag.key.clone(), down, cell))
        });

        self.replace_text(&laid.lines.join("\n"), cx);
        self.buf.forget_history();
        let decorations = laid
            .paints
            .iter()
            .map(|paint| Decoration {
                start: self.offset_at_place(paint.line, paint.start),
                end: self.offset_at_place(paint.line, paint.end),
                whole_line: false,
                sign: None,
                text: None,
                bg: paint.bg.map(|at| palette[at]),
                color: paint.color.map(|at| palette[at]),
            })
            .collect();
        self.set_decorations(SharedString::from(GROUP), decorations, cx);

        // On the box it was on, as far down it and across; else where it was.
        let found = kept.and_then(|(key, down, cell)| {
            let placed = laid.boxes.iter().find(|placed| placed.item.key == key)?;
            let line = placed.top + down.min(placed.height.saturating_sub(1));
            let text = laid.lines.get(line).map_or("", String::as_str);
            Some((line, char_at(text, cell)))
        });
        let (line, col) = found.unwrap_or((point.row, point.col));
        let line = line.min(laid.lines.len().saturating_sub(1));
        let last = laid.lines.get(line).map_or(0, |text| text.chars().count());
        let offset = self.offset_at_place(line, col.min(last.saturating_sub(1)));
        self.vim.place_cursor(offset, &self.buf);

        self.view = Some(TextView {
            tree,
            palette,
            laid,
            width,
        });
        cx.notify();
    }

    /// What the box at the cursor stands for.
    pub(crate) fn view_item(&self) -> Option<Value> {
        let point = self.buf.offset_to_point(self.vim.cursor);
        let view = self.view.as_ref()?;
        let (tag, _, _) = tag_at(&view.laid, point.row, point.col)?;
        Some(tag.item.clone())
    }

    /// What the boxes on lines `first` to `last` stand for, in the column
    /// the cursor is in: the innermost, in the order they were laid out.
    pub(crate) fn view_items(&self, first: usize, last: usize) -> Vec<Value> {
        let Some(view) = &self.view else {
            return Vec::new();
        };
        let point = self.buf.offset_to_point(self.vim.cursor);
        let text = view.laid.lines.get(point.row).map_or("", String::as_str);
        let cell = cell_of(text, point.col);
        let placed = view.laid.items_in(first.min(last), first.max(last), cell);
        placed
            .iter()
            .map(|placed| placed.item.item.clone())
            .collect()
    }

    /// Where the box with `key` starts, line and char from 0.
    pub(crate) fn view_place(&self, key: &Value) -> Option<(usize, usize)> {
        let laid = &self.view.as_ref()?.laid;
        let placed = laid.boxes.iter().find(|placed| placed.item.key == *key)?;
        let text = laid.lines.get(placed.top).map_or("", String::as_str);
        Some((placed.top, char_at(text, placed.left)))
    }

    /// The tab is no view now: its text is the program's own.
    pub(crate) fn forget_view(&mut self, cx: &mut Context<Self>) {
        if self.view.take().is_some() {
            self.set_decorations(SharedString::from(GROUP), Vec::new(), cx);
        }
        self.view_task = None;
    }
}

fn failed(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Raised, message)
}

/// The editor of the tab that is up, where the program was started from.
fn editor(name: &str, cx: &mut App) -> Result<Entity<Editor>, Error> {
    script::in_workspace(cx, |workspace, _, _| workspace.active_editor().cloned())
        .flatten()
        .ok_or_else(|| failed(format!("{name}: there is no tab of text up")))
}

/// A `(line column)`, both from 1: the line, from 0.
fn line_of(name: &str, value: &Value) -> Result<usize, Error> {
    let line = value.to_vec().ok().and_then(|parts| match parts.first() {
        Some(Value::Int(line)) if *line >= 1 => Some(*line as usize - 1),
        _ => None,
    });
    line.ok_or_else(|| wrong(name, "a place, (line column) counted from 1", value))
}

pub(crate) fn define_functions(interp: &mut Interp) {
    // (render-view layout): show a layout, as a panel's is written, as the
    // text of the tab up, which is a program's (`open-scratch`).
    interp.define_native("render-view", 1, |call, args| {
        let Some(node) = layout_node(&args[0]) else {
            return Err(wrong(
                "render-view",
                "a layout: a row, col, grid or text",
                &args[0],
            ));
        };
        let cx = script::app(call)?;
        let editor = editor("render-view", cx)?;
        if editor.read(cx).scratch.is_none() {
            return Err(failed(
                "render-view: the tab up is a file's; open-scratch makes one of the program's",
            ));
        }
        let mut palette = Vec::new();
        let tree = text_tree(&node, &mut palette, &mut |function, args| {
            call.apply(function, args)
        })?;
        let cx = script::app(call)?;
        editor.update(cx, |editor, cx| editor.show_view(tree, palette, cx));
        Ok(Value::Nil)
    });

    // (view-item): what the box at the cursor stands for, or nil.
    interp.define_native("view-item", 0, |call, _| {
        let cx = script::app(call)?;
        let item = editor("view-item", cx)?.read(cx).view_item();
        Ok(item.unwrap_or(Value::Nil))
    });

    // (view-items from to): what the boxes on the lines from one place to
    // another stand for, in the cursor's column.
    interp.define_native("view-items", 2, |call, args| {
        let first = line_of("view-items", &args[0])?;
        let last = line_of("view-items", &args[1])?;
        let cx = script::app(call)?;
        let items = editor("view-items", cx)?.read(cx).view_items(first, last);
        Ok(Value::list(items))
    });

    // (view-place key): where the box with that :key (or :item) starts,
    // (line column) from 1, or nil if there is none.
    interp.define_native("view-place", 1, |call, args| {
        let cx = script::app(call)?;
        let place = editor("view-place", cx)?.read(cx).view_place(&args[0]);
        Ok(place.map_or(Value::Nil, |(line, col)| {
            Value::list([Value::Int(line as i64 + 1), Value::Int(col as i64 + 1)])
        }))
    });

    // (view-size): (columns lines) the tab up has room for, or nil before
    // it is first drawn.
    interp.define_native("view-size", 0, |call, _| {
        let cx = script::app(call)?;
        let cells = editor("view-size", cx)?.read(cx).view_cells;
        Ok(cells.map_or(Value::Nil, |(columns, lines)| {
            Value::list([Value::Int(columns as i64), Value::Int(lines as i64)])
        }))
    });
}
