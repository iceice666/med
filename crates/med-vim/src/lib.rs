//! Vim-style modal editing for med, independent of any UI.

mod command;
mod ex;
mod flash;
mod fold;
mod keymap;
pub mod motion;
mod number;
mod reflow;
mod textobj;
mod vim;

#[cfg(test)]
mod tests;

pub use command::command_names;
pub use ex::build_regex;
pub use flash::{FlashMatch, FlashView};
pub use fold::Hidden;
pub use keymap::{
    Bound, KeyTrie, Keymap, KeysFor, Lookup, MapMode, NextKey, VIM_LAYOUT, format_keys, parse_keys,
};
pub use motion::{cell_width, wrap_breaks};
pub use vim::{
    Awaiting, Clipboard, Ctx, EX_NAMES, Effect, Key, Lang, MemClipboard, Mode, PAIRS, PendingKeys,
    Register, Scroll, Search, Shared, SyntaxTree, Viewport, Vim, find_match,
};
