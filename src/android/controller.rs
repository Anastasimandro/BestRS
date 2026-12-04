//! The shell's navigation state (task 09): which tab is on screen and the stack of
//! pages pushed on top of it. This module is the product-state half of the controller
//! in 02 §2: it owns the truth and nothing Slint. The generated Slint types live in
//! the `bestrs-android` cdylib (Slint is not in this crate's graph, so this file cannot
//! name them), and that crate's `android_main` binds this state into the `Nav` global:
//! it reads the state after each mutation and writes the properties, while the UI only
//! calls the callbacks.
//!
//! It will grow into the full bridge with task 11, when `Req`/`Resp` arrives.

use std::cell::{Cell, RefCell};

/// The four tabs of the shell, in tab-bar order (R5: Home, Explore/Moods, Search,
/// Library). Settings joins as a page, not a tab (17).
pub const TAB_COUNT: usize = 4;

/// A page on the stack above a tab's root. Task 09 pushes only the placeholder detail
/// page; tasks 13-17 replace it with the real entries (album, playlist, artist, mood,
/// settings), each carrying its id.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Detail,
    /// Task 10's component gallery. It is only pushed by the debug build's probe, but
    /// it is a page like any other so Back pops it through the same stack.
    Gallery,
}

/// The tabs and their stacks. Kept alive for the window's lifetime by the callbacks that
/// hold it; the Activity is never recreated on rotation (`configChanges` in the
/// manifest), so this state outlives every resize and the shell needs no save/restore
/// (05 §4.3).
pub struct Navigator {
    tab: Cell<usize>,
    /// One stack per tab: a page belongs to the tab it was pushed from, so switching
    /// tabs shows that tab's own stack and a page opened from Home is never still on
    /// screen under Search, as on the desktop.
    stacks: RefCell<[Vec<Page>; TAB_COUNT]>,
}

impl Navigator {
    pub fn new() -> Self {
        Self { tab: Cell::new(0), stacks: RefCell::new(std::array::from_fn(|_| Vec::new())) }
    }

    /// Which tab is on screen, in [`TAB_COUNT`] order.
    pub fn tab(&self) -> usize {
        self.tab.get()
    }

    /// How many pages sit above the current tab's root.
    pub fn depth(&self) -> usize {
        self.stacks.borrow()[self.tab.get()].len()
    }

    /// The title of the topmost page, if any. The placeholder page names itself (the
    /// same title at every level); real pages carry their own with their entry.
    pub fn top_title(&self) -> Option<String> {
        self.stacks.borrow()[self.tab.get()].last().map(|page| match page {
            Page::Detail => crate::tr!("nav-page-title").to_owned(),
            Page::Gallery => crate::tr!("components-title").to_owned(),
        })
    }

    /// Which kind of page is on top (0 the detail placeholder, 1 the gallery). The
    /// shell picks its page body from this; an empty stack is 0 and is not drawn.
    pub fn top_kind(&self) -> i32 {
        match self.stacks.borrow()[self.tab.get()].last() {
            None | Some(Page::Detail) => 0,
            Some(Page::Gallery) => 1,
        }
    }

    /// Switches tab. The stacks stay: coming back to a tab finds the pages pushed from
    /// it exactly where they were, as on the desktop.
    pub fn select_tab(&self, tab: usize) {
        if tab < TAB_COUNT {
            self.tab.set(tab);
        }
    }

    /// Puts a detail page on top of the current tab's stack.
    pub fn push_detail(&self) {
        self.stacks.borrow_mut()[self.tab.get()].push(Page::Detail);
    }

    /// Puts task 10's component gallery on top of the current tab's stack. Debug builds
    /// call this from the Home tab's probe; release never does.
    pub fn push_gallery(&self) {
        self.stacks.borrow_mut()[self.tab.get()].push(Page::Gallery);
    }

    /// Pops the current tab's top page. False when that stack is already at its root,
    /// which is the shell's cue to reject Back and let the system close the app.
    pub fn pop(&self) -> bool {
        self.stacks.borrow_mut()[self.tab.get()].pop().is_some()
    }
}

impl Default for Navigator {
    fn default() -> Self {
        Self::new()
    }
}

/// The four tab labels, in [`TAB_COUNT`] order, through `tr!` like every string the app
/// shows (CONTRIBUTING). The ids live in `src` so the i18n test that pairs used ids with
/// defined ones sees them; the cdylib passes them to the `Nav` global.
pub fn tab_labels() -> [&'static str; TAB_COUNT] {
    [crate::tr!("nav-home"), crate::tr!("nav-explore"), crate::tr!("nav-search"), crate::tr!("nav-library")]
}

/// The placeholder pages' strings, in the order the shell asks for them: the button that
/// pushes, the button that closes a page, the level a pushed page sits at, and the mini
/// player slot's placeholder.
pub fn page_labels(depth: u64) -> (String, String, String, String) {
    (
        crate::tr!("nav-open-page").to_owned(),
        crate::tr!("nav-close-page").to_owned(),
        crate::tr!("nav-stack-depth", depth = depth),
        crate::tr!("nav-mini-player-soon").to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_tab_keeps_its_own_stack() {
        let nav = Navigator::new();
        nav.push_detail();
        assert_eq!(nav.depth(), 1, "Home holds the page it pushed");

        nav.select_tab(2);
        assert_eq!(nav.depth(), 0, "Search starts at its own root");
        nav.push_detail();
        nav.push_detail();
        assert_eq!(nav.depth(), 2);

        nav.select_tab(0);
        assert_eq!(nav.depth(), 1, "Home still has the page it pushed");
        assert!(nav.pop());
        assert_eq!(nav.depth(), 0);
        assert!(!nav.pop(), "Home is at its root now");
    }

    #[test]
    fn pop_at_the_root_says_so() {
        let nav = Navigator::new();
        assert!(!nav.pop(), "nothing to pop at the root");
        assert_eq!(nav.depth(), 0);
    }

    #[test]
    fn tabs_outside_the_bar_are_ignored() {
        let nav = Navigator::new();
        nav.select_tab(TAB_COUNT);
        assert_eq!(nav.tab(), 0);
        nav.select_tab(1);
        assert_eq!(nav.tab(), 1);
    }

    #[test]
    fn the_top_title_names_the_page() {
        let nav = Navigator::new();
        assert_eq!(nav.top_title(), None);
        nav.push_detail();
        assert!(nav.top_title().is_some(), "a pushed page has a title");
    }

    #[test]
    fn the_gallery_is_its_own_page_kind() {
        let nav = Navigator::new();
        assert_eq!(nav.top_kind(), 0, "an empty stack is not a gallery");
        nav.push_detail();
        assert_eq!(nav.top_kind(), 0);
        nav.push_gallery();
        assert_eq!(nav.top_kind(), 1, "the gallery is the top page");
        assert!(nav.pop(), "Back closes the gallery");
        assert_eq!(nav.top_kind(), 0, "the detail page is back on top");
    }
}
