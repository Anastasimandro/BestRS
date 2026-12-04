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

use crossbeam_channel::Receiver;

use crate::backend::{Backend, Req, Resp};
use crate::model::{Card, Shelf, ShelfKind, Thumb, Track};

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
    /// Task 11's virtualised track list. The debug build fills it with 5,000 rows so the
    /// list can be stress-tested before the Library page (task 16) reaches it for real;
    /// album and playlist pages (task 15) reuse the same surface.
    TrackList,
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
            Page::TrackList => crate::tr!("android-home-list-title").to_owned(),
        })
    }

    /// Which kind of page is on top (0 the detail placeholder, 1 the gallery, 2 the
    /// track list). The shell picks its page body from this; an empty stack is 0 and is
    /// not drawn.
    pub fn top_kind(&self) -> i32 {
        match self.stacks.borrow()[self.tab.get()].last() {
            None | Some(Page::Detail) => 0,
            Some(Page::Gallery) => 1,
            Some(Page::TrackList) => 2,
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

    /// Puts task 11's virtualised track list on top of the current tab's stack. The
    /// debug build's stress probe calls it; task 15's album and playlist pages will.
    pub fn push_track_list(&self) {
        self.stacks.borrow_mut()[self.tab.get()].push(Page::TrackList);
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

// --------------------------------------------------------------- the Req/Resp bridge

/// One chip of Home's mood row, in the shape the page binds.
#[derive(Clone, Debug, PartialEq)]
pub struct ChipView {
    pub title: String,
    pub params: Option<String>,
    pub selected: bool,
}

/// One card of a horizontal shelf (an album, playlist, artist or mix).
#[derive(Clone, Debug, PartialEq)]
pub struct HomeCardView {
    pub title: String,
    pub subtitle: String,
    /// The CDN URL to ask the image pipeline for, already sized for the card.
    pub thumb: Option<String>,
}

/// One song row. `duration` is already formatted for the row's right edge.
#[derive(Clone, Debug, PartialEq)]
pub struct HomeRowView {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration: String,
    pub thumb: Option<String>,
}

/// A shelf of Home, whichever of the two shapes YouTube Music sent.
#[derive(Clone, Debug, PartialEq)]
pub enum HomeSection {
    Cards(Vec<HomeCardView>),
    Songs(Vec<HomeRowView>),
}

/// A titled section of Home.
#[derive(Clone, Debug, PartialEq)]
pub struct HomeShelfView {
    pub title: String,
    pub section: HomeSection,
}

/// Home in the shape the Slint page wants: the chip row and the shelves, plus the
/// loading/error state the page shows when there is nothing else.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeView {
    pub chips: Vec<ChipView>,
    pub shelves: Vec<HomeShelfView>,
    pub loading: bool,
    pub error: Option<String>,
}

impl HomeView {
    /// The songs of every shelf, in order: the stress list and, later, "play all" reuse
    /// them through the bridge instead of asking the backend again.
    pub fn songs(&self) -> Vec<HomeRowView> {
        self.shelves
            .iter()
            .flat_map(|shelf| match &shelf.section {
                HomeSection::Songs(rows) => rows.clone(),
                HomeSection::Cards(_) => Vec::new(),
            })
            .collect()
    }
}

/// Maps one Home answer to the page model. Pure Rust (the `ytm` types in, view types
/// out), so this runs on the host in the normal test suite as well as on the phone.
/// `pub(crate)`: the cdylib asks the controller for the view, not for the mapping.
pub(crate) fn home_view(page: &crate::ytm::HomePage) -> HomeView {
    HomeView {
        chips: page
            .chips
            .iter()
            .map(|chip| ChipView { title: chip.title.clone(), params: chip.params.clone(), selected: chip.selected })
            .collect(),
        shelves: page.shelves.iter().map(shelf_view).collect(),
        loading: false,
        error: None,
    }
}

fn shelf_view(shelf: &Shelf) -> HomeShelfView {
    let section = match &shelf.kind {
        ShelfKind::Cards(cards) => HomeSection::Cards(cards.iter().map(card_view).collect()),
        ShelfKind::Songs { tracks, .. } => HomeSection::Songs(tracks.iter().map(row_view).collect()),
    };
    HomeShelfView { title: shelf.title.clone(), section }
}

fn card_view(card: &Card) -> HomeCardView {
    HomeCardView {
        title: card.title.clone(),
        subtitle: card.subtitle.clone(),
        thumb: artwork_url(&card.thumbs, 240),
    }
}

fn row_view(track: &Track) -> HomeRowView {
    HomeRowView {
        id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist_line(),
        duration: duration_label(track.duration),
        thumb: artwork_url(&track.thumbs, 96),
    }
}

/// The smallest listed thumbnail at least `px` wide, asked of the CDN at `px` (see
/// `model::sized`). `None` means the caller draws its token placeholder.
fn artwork_url(thumbs: &[Thumb], px: u32) -> Option<String> {
    crate::model::pick(thumbs, px).map(|url| crate::model::sized(url, px))
}

/// `4:05`, or `1:02:03` for a long mix. Empty when YouTube has not said yet.
fn duration_label(seconds: Option<u32>) -> String {
    let Some(seconds) = seconds else { return String::new() };
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, (seconds % 3600) / 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// Home's fixed strings, through `tr!` (the `.slint` file carries no English).
pub struct HomeLabels {
    pub title: &'static str,
    pub retry: &'static str,
    pub see_all: &'static str,
    pub menu: &'static str,
    pub empty: &'static str,
    pub stress: &'static str,
}

pub fn home_labels() -> HomeLabels {
    HomeLabels {
        title: crate::tr!("nav-home"),
        retry: crate::tr!("android-home-retry"),
        see_all: crate::tr!("android-home-see-all"),
        menu: crate::tr!("android-home-menu"),
        empty: crate::tr!("android-home-empty"),
        stress: crate::tr!("android-home-stress"),
    }
}

/// The bridge (task 11): the backend's answers drained on the UI thread, Home mapped to
/// [`HomeView`], and the 5,000-row probe that proves the virtualised list.
///
/// It owns no drawing and no Slint types. The cdylib calls [`Controller::drain`] from its
/// frame timer, publishes the view it returns, and forwards the page's callbacks here.
/// Page-specific answers (an album, a search, lyrics…) are left for their tasks 12-25;
/// this bridge only claims Home plus the shared error surface.
pub struct Controller {
    backend: Backend,
    responses: Receiver<Resp>,
    home: RefCell<HomeView>,
    list: RefCell<Vec<HomeRowView>>,
    list_title: RefCell<String>,
    changed: Cell<bool>,
}

impl Controller {
    // `Backend` and `Resp` live in the crate's private `backend` module; the cdylib
    // passes the values it gets from `platform::start_backend` without naming them.
    // Their effective visibility is crate-wide, so the public constructor needs this.
    #[allow(private_interfaces)]
    pub fn new(backend: Backend, responses: Receiver<Resp>) -> Self {
        let controller = Self {
            backend,
            responses,
            home: RefCell::new(HomeView { loading: true, ..HomeView::default() }),
            list: RefCell::new(Vec::new()),
            list_title: RefCell::new(String::new()),
            changed: Cell::new(false),
        };
        controller.request_home();
        controller
    }

    /// Asks for the default Home feed again (first fill, retry, pull-to-refresh).
    pub fn request_home(&self) {
        self.backend.request(Req::Home(None));
        let mut home = self.home.borrow_mut();
        home.loading = true;
        home.error = None;
        drop(home);
        self.changed.set(true);
    }

    /// A chip was tapped: filter by its params, or clear the filter when it was already
    /// selected (YouTube Music's own behaviour).
    pub fn select_chip(&self, index: usize) {
        let Some(chip) = self.home.borrow().chips.get(index).cloned() else { return };
        let params = if chip.selected { None } else { chip.params.clone() };
        self.backend.request(Req::Home(params));
        let mut home = self.home.borrow_mut();
        home.loading = true;
        home.error = None;
        drop(home);
        self.changed.set(true);
    }

    /// Drains what the backend answered since the last call. The caller repaints when
    /// true. Never blocks: the UI thread must not wait for the network (02 §3).
    pub fn drain(&self) -> bool {
        let mut changed = self.changed.replace(false);
        while let Ok(response) = self.responses.try_recv() {
            match response {
                Resp::Home(page) | Resp::HomeMore(page) => {
                    *self.home.borrow_mut() = home_view(&page);
                    changed = true;
                }
                Resp::Error(message) => {
                    let mut home = self.home.borrow_mut();
                    home.loading = false;
                    // Keep shelves that are already on screen: a failed refresh is a
                    // snackbar, not a wipe (02 §11).
                    if home.shelves.is_empty() {
                        home.error = Some(message.clone());
                    }
                    drop(home);
                    log::warn!("android controller: {message}");
                    changed = true;
                }
                _ => log::debug!("android controller: an answer whose page is not built yet"),
            }
        }
        changed
    }

    pub fn home(&self) -> HomeView {
        self.home.borrow().clone()
    }

    pub fn list(&self) -> Vec<HomeRowView> {
        self.list.borrow().clone()
    }

    pub fn list_title(&self) -> String {
        self.list_title.borrow().clone()
    }

    /// Fills the virtualised list with `count` rows for the on-device stress test (task
    /// 11's "5,000 rows without jank"). Real tracks and their artwork are reused when
    /// Home has them, so the list exercises the same image cache as the page; otherwise
    /// it still renders, with the row placeholder.
    pub fn load_stress(&self, count: usize) {
        let songs = self.home.borrow().songs();
        let mut rows = Vec::with_capacity(count);
        for index in 0..count {
            let row = match songs.get(index % songs.len().max(1)) {
                Some(song) => HomeRowView { id: format!("stress-{index}"), ..song.clone() },
                None => HomeRowView {
                    id: format!("stress-{index}"),
                    title: crate::tr!("android-home-stress-row", n = index + 1),
                    artist: crate::tr!("android-home-stress-artist").to_owned(),
                    duration: duration_label(Some(180 + (index as u32 % 120))),
                    thumb: None,
                },
            };
            rows.push(row);
        }
        *self.list.borrow_mut() = rows;
        *self.list_title.borrow_mut() = crate::tr!("android-home-list-title").to_owned();
        self.changed.set(true);
    }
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

    #[test]
    fn the_track_list_is_its_own_page_kind() {
        let nav = Navigator::new();
        nav.push_track_list();
        assert_eq!(nav.top_kind(), 2, "the stress list is the top page");
        assert!(nav.top_title().is_some());
        assert!(nav.pop(), "Back closes the list");
    }

    fn thumb() -> Thumb {
        Thumb { url: "https://lh3.googleusercontent.com/cover=w120-h120".into(), width: 120, height: 120 }
    }

    fn track(id: &str, title: &str, seconds: Option<u32>) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artists: vec![crate::model::Link { name: "Artist".into(), id: None }],
            duration: seconds,
            thumbs: vec![thumb()],
            ..Track::default()
        }
    }

    #[test]
    fn home_maps_chips_cards_and_songs() {
        let page = crate::ytm::HomePage {
            chips: vec![
                crate::model::Chip { title: "Moods".into(), params: Some("p".into()), selected: false },
                crate::model::Chip { title: "Podcasts".into(), params: None, selected: true },
            ],
            shelves: vec![
                Shelf {
                    title: "Listen again".into(),
                    strapline: None,
                    strap_thumb: None,
                    own: false,
                    kind: ShelfKind::Cards(vec![Card {
                        title: "An album".into(),
                        subtitle: "An artist".into(),
                        thumbs: vec![thumb()],
                        target: crate::model::Target::Album("MPREb_1".into()),
                        round: false,
                        links: vec![],
                    }]),
                },
                Shelf {
                    title: "Quick picks".into(),
                    strapline: None,
                    strap_thumb: None,
                    own: false,
                    kind: ShelfKind::Songs { tracks: vec![track("a", "One", Some(245))], rows: 4 },
                },
            ],
            continuation: None,
        };
        let view = home_view(&page);
        assert!(!view.loading);
        assert!(view.error.is_none());
        assert_eq!(view.chips.len(), 2);
        assert!(view.chips[1].selected);
        match &view.shelves[0].section {
            HomeSection::Cards(cards) => {
                assert_eq!(cards[0].title, "An album");
                let url = cards[0].thumb.as_deref().expect("card artwork");
                assert!(url.contains("w240") && url.contains("h240"), "{url}");
            }
            other => panic!("expected cards, got {other:?}"),
        }
        match &view.shelves[1].section {
            HomeSection::Songs(rows) => {
                assert_eq!(rows[0].title, "One");
                assert_eq!(rows[0].artist, "Artist");
                assert_eq!(rows[0].duration, "4:05");
            }
            other => panic!("expected songs, got {other:?}"),
        }
        assert_eq!(view.songs().len(), 1, "only the song shelf feeds play-all");
    }

    #[test]
    fn durations_read_like_a_player() {
        assert_eq!(duration_label(None), "");
        assert_eq!(duration_label(Some(0)), "0:00");
        assert_eq!(duration_label(Some(245)), "4:05");
        assert_eq!(duration_label(Some(3723)), "1:02:03");
    }
}
