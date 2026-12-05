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
#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    Detail,
    /// Task 10's component gallery. It is only pushed by the debug build's probe, but
    /// it is a page like any other so Back pops it through the same stack.
    Gallery,
    /// Task 11's virtualised track list. The debug build fills it with 5,000 rows so the
    /// list can be stress-tested before the Library page (task 16) reaches it for real;
    /// album and playlist pages (task 15) reuse the same surface.
    TrackList,
    /// Task 13's Moods & genres category, opened from Explore. It carries the category's
    /// browse params, which is also the key its `Resp::Mood` is matched by.
    Mood(String),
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
        self.stacks.borrow()[self.tab.get()].last().and_then(|page| match page {
            Page::Detail => Some(crate::tr!("nav-page-title").to_owned()),
            Page::Gallery => Some(crate::tr!("components-title").to_owned()),
            Page::TrackList => Some(crate::tr!("android-home-list-title").to_owned()),
            // The mood page draws its own title from the loaded category (Explore.mood-title),
            // so there is nothing for the shell's top-title line to add.
            Page::Mood(_) => None,
        })
    }

    /// Which kind of page is on top (0 the detail placeholder, 1 the gallery, 2 the
    /// track list, 3 the mood page). The shell picks its page body from this; an empty
    /// stack is 0 and is not drawn.
    pub fn top_kind(&self) -> i32 {
        match self.stacks.borrow()[self.tab.get()].last() {
            None | Some(Page::Detail) => 0,
            Some(Page::Gallery) => 1,
            Some(Page::TrackList) => 2,
            Some(Page::Mood(_)) => 3,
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

    /// Puts a Moods & genres category's page (task 13) on top of the current tab's stack.
    /// Back pops it through the same path as any other page.
    pub fn push_mood(&self, params: String) {
        self.stacks.borrow_mut()[self.tab.get()].push(Page::Mood(params));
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
/// loading/error state the page shows when there is nothing else and, for task 12's
/// pagination, whether a next page exists and one is on its way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeView {
    pub chips: Vec<ChipView>,
    pub shelves: Vec<HomeShelfView>,
    pub loading: bool,
    /// A next page was asked for and has not answered yet.
    pub loading_more: bool,
    /// YouTube Music sent a continuation token: there is at least one more page.
    pub has_more: bool,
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
        loading_more: false,
        has_more: page.continuation.is_some(),
        error: None,
    }
}

fn shelf_view(shelf: &Shelf) -> HomeShelfView {
    let section = match &shelf.kind {
        ShelfKind::Cards(cards) => HomeSection::Cards(cards.iter().map(card_view).collect()),
        ShelfKind::Songs { tracks, .. } => HomeSection::Songs(tracks.iter().map(row_view).collect()),
    };
    HomeShelfView { title: shelf_title(&shelf.title), section }
}

/// YouTube Music's own shelf names, translated like the desktop's `browse_label`; any
/// other title (a mood, a mix, a chart) is data and stays as it arrives. "Listen again"
/// is the "continue listening" shelf of the task's description.
fn shelf_title(title: &str) -> String {
    match title {
        "Listen again" => crate::tr!("nav-listen-again").to_owned(),
        "Quick picks" => crate::tr!("nav-quick-picks").to_owned(),
        "Your mixes" => crate::tr!("nav-your-mixes").to_owned(),
        other => other.to_owned(),
    }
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

/// Explore's fixed strings (task 13), through `tr!` like every string the app shows. The
/// section titles are the desktop's own ids, so the two screens read the same; the mood
/// and group names come from `browse_label` instead, because they are catalogue data.
pub struct ExploreLabels {
    pub title: &'static str,
    pub retry: &'static str,
    pub empty: &'static str,
    pub new_releases: &'static str,
    pub top: &'static str,
    pub charts: &'static str,
    pub menu: &'static str,
}

pub fn explore_labels() -> ExploreLabels {
    ExploreLabels {
        title: crate::tr!("nav-explore"),
        retry: crate::tr!("android-home-retry"),
        empty: crate::tr!("android-home-empty"),
        new_releases: crate::tr!("nav-new-releases"),
        top: crate::tr!("nav-top-songs"),
        charts: crate::tr!("nav-charts"),
        menu: crate::tr!("android-home-menu"),
    }
}

/// The Home feed's pagination state (task 12): the view the page binds plus the
/// continuation token and the in-flight guard. Pure Rust — no Slint and no JNI — so the
/// host tests below drive the whole state machine (02 §12).
#[derive(Default)]
pub struct HomeFeed {
    view: HomeView,
    /// The token for the page after the ones loaded; `None` means the feed is complete.
    continuation: Option<String>,
    /// The token sent while a page is in flight; `None` when nothing was asked.
    requested: Option<String>,
    /// Bumped by every `Req::Home`; a `HomeMore` from an older epoch is stale.
    epoch: u64,
    /// The epoch the in-flight `HomeMore` was issued at.
    more_epoch: u64,
}

impl HomeFeed {
    /// A feed with its first page still loading.
    pub fn loading() -> Self {
        Self { view: HomeView { loading: true, ..HomeView::default() }, ..Self::default() }
    }

    /// Starts (or restarts) the feed from the top. The shelves already on screen stay
    /// there while the refresh runs: the page only shows the skeleton when it has none.
    /// A page still in flight stays accounted for: the backend answers out of order, so
    /// forgetting it would let its late answer pose as the next request's page.
    pub fn begin(&mut self) {
        self.epoch += 1;
        self.continuation = None;
        self.view.loading = true;
        self.view.loading_more = false;
        self.view.has_more = false;
        self.view.error = None;
    }

    /// The whole first (or refreshed) feed answered: it replaces what is on screen.
    pub fn on_home(&mut self, page: &crate::ytm::HomePage) {
        self.continuation = page.continuation.clone();
        self.view = home_view(page);
    }

    /// Asks for the next page when there is one and none is in flight, returning its
    /// token. `None` means there is nothing to ask for; a second call while a page is in
    /// flight is one of the guards that keep pagination from duplicating.
    pub fn begin_more(&mut self) -> Option<String> {
        if self.view.loading_more || self.requested.is_some() {
            return None;
        }
        let token = self.continuation.clone()?;
        self.requested = Some(token.clone());
        self.more_epoch = self.epoch;
        self.view.loading_more = true;
        Some(token)
    }

    /// The next page answered: its shelves are appended, never replacing the ones above.
    /// A page from before the last refresh is dropped, and a page whose token did not
    /// advance stops pagination instead of asking for the same page forever.
    pub fn on_home_more(&mut self, page: &crate::ytm::HomePage) {
        self.view.loading_more = false;
        let Some(requested) = self.requested.take() else { return };
        if self.more_epoch != self.epoch {
            log::debug!("android controller: a HomeMore page from before the last refresh");
            return;
        }
        self.view.shelves.extend(page.shelves.iter().map(shelf_view));
        // Only advance when YouTube actually moved the cursor; a repeated token would
        // otherwise ask for and append the same page again.
        self.continuation = page.continuation.clone().filter(|next| *next != requested);
        self.view.has_more = self.continuation.is_some();
    }

    /// A Home request failed. The shelves already shown stay (a failed refresh is a
    /// snackbar, not a wipe); the error text is only for an empty feed. A failed next
    /// page ends paging rather than letting the end-of-feed timer retry it every tick;
    /// a refresh starts it again.
    pub fn on_error(&mut self, message: &str) {
        let failed_page = self.view.loading_more;
        self.view.loading = false;
        self.view.loading_more = false;
        self.requested = None;
        if failed_page {
            self.view.has_more = false;
        }
        if self.view.shelves.is_empty() {
            self.view.error = Some(message.to_owned());
        }
    }
}

// ------------------------------------------------------- Explore and Moods (task 13)

/// One mood button of Explore: its name and YouTube's own stripe colour (ARGB), drawn the
/// way the desktop draws it. The colour is content from the catalogue, not a themed token,
/// so it does not go through `Palette` (07 §7.4).
#[derive(Clone, Debug, PartialEq)]
pub struct MoodButtonView {
    pub title: String,
    pub params: String,
    pub color: u32,
}

/// A "Moods & moments" / "Genres" group of Explore.
#[derive(Clone, Debug, PartialEq)]
pub struct MoodGroupView {
    pub title: String,
    pub moods: Vec<MoodButtonView>,
}

/// Explore in the shape the page binds (task 13): popular new releases, top songs, charts
/// and the mood groups that open their own pages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExploreView {
    pub loading: bool,
    pub error: Option<String>,
    pub new_albums: Vec<HomeCardView>,
    pub top: Vec<HomeRowView>,
    pub charts: Vec<HomeCardView>,
    pub moods: Vec<MoodGroupView>,
}

/// A Moods & genres category's page: shelves of playlists and songs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MoodPageView {
    pub params: String,
    pub title: String,
    pub loading: bool,
    pub error: Option<String>,
    pub shelves: Vec<HomeShelfView>,
}

/// Maps one `Resp::Explore` to the page model. Pure Rust (the `ytm` types in, view types
/// out), so it runs on the host in the normal test suite as well as on the phone.
pub(crate) fn explore_view(page: &crate::backend::Explore) -> ExploreView {
    ExploreView {
        loading: false,
        error: None,
        new_albums: page.new_albums.iter().map(card_view).collect(),
        top: page.top.iter().map(row_view).collect(),
        charts: page.charts.iter().map(card_view).collect(),
        moods: page.moods.iter().map(mood_group_view).collect(),
    }
}

fn mood_group_view(group: &crate::ytm::MoodGroup) -> MoodGroupView {
    MoodGroupView {
        title: browse_label(&group.title),
        moods: group
            .moods
            .iter()
            .map(|mood| MoodButtonView { title: browse_label(&mood.title), params: mood.params.clone(), color: mood.color })
            .collect(),
    }
}

/// Maps one `Resp::Mood` to the mood page's model. Its title goes through the same
/// browse-category translation as the button that opened it.
pub(crate) fn mood_view(page: &crate::ytm::MoodPage) -> MoodPageView {
    MoodPageView {
        params: page.params.clone(),
        title: browse_label(&page.title),
        loading: false,
        error: None,
        shelves: page.shelves.iter().map(shelf_view).collect(),
    }
}

/// [`crate::model::browse_label`] borrows (the id's own string, or the title as it
/// arrived), so the views own a copy.
fn browse_label(title: &str) -> String {
    crate::model::browse_label(title).to_owned()
}

/// Explore's loaded-or-loading state (task 13). It loads once on the first visit to the
/// tab; a failure keeps an error for the retry button. Pure Rust, so the host tests below
/// drive it (02 §12).
#[derive(Default)]
pub struct ExploreState {
    view: ExploreView,
    /// A request is on its way.
    requested: bool,
    /// A first answer already arrived, so visiting the tab again does not refetch.
    loaded: bool,
}

impl ExploreState {
    pub fn begin(&mut self) {
        self.requested = true;
        self.view.loading = true;
        self.view.error = None;
    }

    pub fn on_explore(&mut self, page: &crate::backend::Explore) {
        self.requested = false;
        self.loaded = true;
        self.view = explore_view(page);
    }

    pub fn on_error(&mut self, message: &str) {
        if !self.requested {
            return;
        }
        self.requested = false;
        self.view.loading = false;
        if self.view.new_albums.is_empty() && self.view.top.is_empty() && self.view.charts.is_empty() && self.view.moods.is_empty() {
            self.view.error = Some(message.to_owned());
        }
    }

    /// Whether the tab still has to ask the backend (nothing loaded, nothing on the way).
    pub fn needs_load(&self) -> bool {
        !self.loaded && !self.requested
    }
}

/// A mood's page state (task 13). `requested` keys which `Resp::Mood` is current: an
/// answer for a category the user has left is dropped rather than shown.
#[derive(Default)]
pub struct MoodState {
    view: MoodPageView,
    requested: Option<String>,
}

impl MoodState {
    pub fn begin(&mut self, params: &str, title: &str) {
        if self.view.params == params {
            self.view.title = title.to_owned();
            self.view.loading = true;
            self.view.error = None;
        } else {
            self.view = MoodPageView { params: params.to_owned(), title: title.to_owned(), loading: true, ..MoodPageView::default() };
        }
        self.requested = Some(params.to_owned());
    }

    pub fn on_mood(&mut self, page: &crate::ytm::MoodPage) {
        if self.requested.as_deref() != Some(page.params.as_str()) {
            return;
        }
        self.requested = None;
        let shown = self.view.title.clone();
        let mut view = mood_view(page);
        // YouTube sometimes sends no header, so the name the button carried stays.
        if view.title.is_empty() {
            view.title = shown;
        }
        self.view = view;
    }

    pub fn on_error(&mut self, message: &str) {
        if self.requested.is_none() {
            return;
        }
        self.requested = None;
        self.view.loading = false;
        if self.view.shelves.is_empty() {
            self.view.error = Some(message.to_owned());
        }
    }
}

/// The bridge (task 11): the backend's answers drained on the UI thread, Home mapped to
/// [`HomeView`], and the 5,000-row probe that proves the virtualised list.
///
/// It owns no drawing and no Slint types. The cdylib calls [`Controller::drain`] from its
/// frame timer, publishes the view it returns, and forwards the page's callbacks here.
/// Page-specific answers (an album, a search, lyrics…) are left for their tasks 12-25;
/// this bridge claims Home and, from task 13, Explore and the mood pages it opens, plus
/// the shared error surface.
pub struct Controller {
    backend: Backend,
    responses: Receiver<Resp>,
    feed: RefCell<HomeFeed>,
    list: RefCell<Vec<HomeRowView>>,
    list_title: RefCell<String>,
    /// Task 13: Explore's feed and the mood page it opens.
    explore: RefCell<ExploreState>,
    mood: RefCell<MoodState>,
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
            feed: RefCell::new(HomeFeed::loading()),
            list: RefCell::new(Vec::new()),
            list_title: RefCell::new(String::new()),
            explore: RefCell::new(ExploreState::default()),
            mood: RefCell::new(MoodState::default()),
            changed: Cell::new(false),
        };
        controller.request_home();
        controller
    }

    /// Asks for the default Home feed again (first fill, retry, pull-to-refresh).
    pub fn request_home(&self) {
        self.feed.borrow_mut().begin();
        self.backend.request(Req::Home(None));
        self.changed.set(true);
    }

    /// A chip was tapped: filter by its params, or clear the filter when it was already
    /// selected (YouTube Music's own behaviour).
    pub fn select_chip(&self, index: usize) {
        let Some(chip) = self.feed.borrow().view.chips.get(index).cloned() else { return };
        let params = if chip.selected { None } else { chip.params.clone() };
        self.feed.borrow_mut().begin();
        self.backend.request(Req::Home(params));
        self.changed.set(true);
    }

    /// Asks for the next Home page when the page's finger reached the end of the feed
    /// (task 12). The guard in [`HomeFeed`] makes a repeated call while a page is in
    /// flight a no-op, which is what keeps pagination from duplicating.
    pub fn request_home_more(&self) {
        if let Some(token) = self.feed.borrow_mut().begin_more() {
            self.backend.request(Req::HomeMore(token));
            self.changed.set(true);
        }
    }

    /// Loads Explore the first time the tab is shown (task 13); a later visit keeps what
    /// was already loaded.
    pub fn ensure_explore(&self) {
        if !self.explore.borrow().needs_load() {
            return;
        }
        self.explore.borrow_mut().begin();
        self.backend.request(Req::Explore(Vec::new()));
        self.changed.set(true);
    }

    /// The retry button on a failed Explore: it has nothing loaded, so it refetches.
    pub fn refresh_explore(&self) {
        self.explore.borrow_mut().begin();
        self.backend.request(Req::Explore(Vec::new()));
        self.changed.set(true);
    }

    /// Opens a mood's page: the caller pushes the page, the request goes here.
    pub fn request_mood(&self, params: &str, title: &str) {
        self.mood.borrow_mut().begin(params, title);
        self.backend.request(Req::Mood(params.to_owned()));
        self.changed.set(true);
    }

    /// The retry button on a failed mood page: asks for the same category again.
    pub fn refresh_mood(&self) {
        let (params, title) = {
            let view = self.mood.borrow();
            (view.view.params.clone(), view.view.title.clone())
        };
        if params.is_empty() {
            return;
        }
        self.mood.borrow_mut().begin(&params, &title);
        self.backend.request(Req::Mood(params));
        self.changed.set(true);
    }

    /// The `(title, params)` of one mood button, or `None` when Explore has not loaded or
    /// the indices are out of range.
    pub fn mood_button(&self, group: usize, mood: usize) -> Option<(String, String)> {
        let explore = self.explore.borrow();
        let mood = explore.view.moods.get(group)?.moods.get(mood)?;
        Some((mood.title.clone(), mood.params.clone()))
    }

    pub fn explore(&self) -> ExploreView {
        self.explore.borrow().view.clone()
    }

    pub fn mood(&self) -> MoodPageView {
        self.mood.borrow().view.clone()
    }

    /// Drains what the backend answered since the last call. The caller repaints when
    /// true. Never blocks: the UI thread must not wait for the network (02 §3).
    pub fn drain(&self) -> bool {
        let mut changed = self.changed.replace(false);
        while let Ok(response) = self.responses.try_recv() {
            match response {
                Resp::Home(page) => {
                    self.feed.borrow_mut().on_home(&page);
                    changed = true;
                }
                Resp::HomeMore(page) => {
                    self.feed.borrow_mut().on_home_more(&page);
                    changed = true;
                }
                // Task 13: Explore and the mood pages it opens.
                Resp::Explore(page) => {
                    self.explore.borrow_mut().on_explore(&page);
                    changed = true;
                }
                Resp::Mood(page) => {
                    self.mood.borrow_mut().on_mood(&page);
                    changed = true;
                }
                Resp::Error(message) => {
                    // An error carries no page key, so every view that is waiting is told;
                    // one that is not loading ignores it (HomeFeed shows it only when it
                    // has no shelves; Explore and Mood only while their request is out).
                    self.feed.borrow_mut().on_error(&message);
                    self.explore.borrow_mut().on_error(&message);
                    self.mood.borrow_mut().on_error(&message);
                    log::warn!("android controller: {message}");
                    changed = true;
                }
                _ => log::debug!("android controller: an answer whose page is not built yet"),
            }
        }
        changed
    }

    pub fn home(&self) -> HomeView {
        self.feed.borrow().view.clone()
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
        let songs = self.feed.borrow().view.songs();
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

    /// A Home answer with one song shelf per title and the given continuation.
    fn home_page(titles: &[&str], continuation: Option<&str>) -> crate::ytm::HomePage {
        crate::ytm::HomePage {
            chips: vec![],
            shelves: titles
                .iter()
                .map(|title| Shelf {
                    title: (*title).into(),
                    strapline: None,
                    strap_thumb: None,
                    own: false,
                    kind: ShelfKind::Songs { tracks: Vec::new(), rows: 4 },
                })
                .collect(),
            continuation: continuation.map(str::to_owned),
        }
    }

    fn shelf_titles(feed: &HomeFeed) -> Vec<&str> {
        feed.view.shelves.iter().map(|s| s.title.as_str()).collect()
    }

    #[test]
    fn pagination_appends_instead_of_replacing() {
        let mut feed = HomeFeed::loading();
        assert!(feed.view.loading);
        feed.on_home(&home_page(&["Listen again"], Some("t1")));
        assert!(!feed.view.loading);
        assert!(feed.view.has_more, "a continuation means another page");

        assert_eq!(feed.begin_more().as_deref(), Some("t1"));
        assert!(feed.view.loading_more);
        assert!(feed.begin_more().is_none(), "a page is already in flight");

        feed.on_home_more(&home_page(&["Quick picks"], Some("t2")));
        assert!(!feed.view.loading_more);
        assert_eq!(shelf_titles(&feed), ["Listen again", "Quick picks"], "the new page is appended, the old one stays");

        assert_eq!(feed.begin_more().as_deref(), Some("t2"));
        feed.on_home_more(&home_page(&["A mix"], None));
        assert!(!feed.view.has_more, "the last page ends the feed");
        assert_eq!(feed.view.shelves.len(), 3);
        assert!(feed.begin_more().is_none(), "nothing left to ask for");
    }

    #[test]
    fn a_continuation_that_does_not_advance_stops_paging_without_duplicating() {
        let mut feed = HomeFeed::loading();
        feed.on_home(&home_page(&["A"], Some("t1")));
        assert_eq!(feed.begin_more().as_deref(), Some("t1"));
        // YouTube answers the same cursor: advancing would ask for the same page again.
        feed.on_home_more(&home_page(&["B"], Some("t1")));
        assert_eq!(shelf_titles(&feed), ["A", "B"]);
        assert!(!feed.view.has_more);
        assert!(feed.begin_more().is_none());
    }

    #[test]
    fn a_refresh_drops_a_page_that_was_already_in_flight() {
        let mut feed = HomeFeed::loading();
        feed.on_home(&home_page(&["A"], Some("t1")));
        assert_eq!(feed.begin_more().as_deref(), Some("t1"));
        // The user pulls to refresh before the next page answers.
        feed.begin();
        feed.on_home(&home_page(&["Fresh"], Some("t9")));
        // The stale answer lands now.
        feed.on_home_more(&home_page(&["Stale"], Some("t10")));
        assert_eq!(shelf_titles(&feed), ["Fresh"], "the stale page is not appended to the fresh feed");
    }

    #[test]
    fn a_late_page_cannot_pose_as_the_one_asked_after_a_refresh() {
        let mut feed = HomeFeed::loading();
        feed.on_home(&home_page(&["A"], Some("t1")));
        assert_eq!(feed.begin_more().as_deref(), Some("t1"));
        // The user refreshes while that page is still on the wire.
        feed.begin();
        feed.on_home(&home_page(&["Fresh"], Some("t9")));
        // The next page waits for the old answer: the backend answers out of order, so
        // issuing it now would let the old page pose as the new one.
        assert!(feed.begin_more().is_none());
        feed.on_home_more(&home_page(&["Stale"], Some("t10")));
        assert_eq!(shelf_titles(&feed), ["Fresh"], "the late page is dropped");
        assert_eq!(feed.begin_more().as_deref(), Some("t9"), "the slot is free again");
    }

    #[test]
    fn a_failed_page_stops_paging_without_losing_the_shelves() {
        let mut feed = HomeFeed::loading();
        feed.on_home(&home_page(&["A"], Some("t1")));
        assert_eq!(feed.begin_more().as_deref(), Some("t1"));
        feed.on_error("the page did not arrive");
        assert!(!feed.view.loading_more);
        assert!(!feed.view.has_more, "a failed page ends the retry loop");
        assert_eq!(feed.view.shelves.len(), 1, "the shelves above it stay");
        assert!(feed.view.error.is_none(), "an existing feed is not replaced by an error");
        // A refresh starts paging again.
        feed.begin();
        feed.on_home(&home_page(&["A"], Some("t2")));
        assert!(feed.view.has_more);
    }

    #[test]
    fn a_failed_refresh_keeps_the_shelves_and_only_names_an_empty_error() {
        let mut feed = HomeFeed::loading();
        feed.on_home(&home_page(&["A"], Some("t1")));
        feed.begin();
        feed.on_error("the network is gone");
        assert_eq!(feed.view.shelves.len(), 1, "a failed refresh is not a wipe");
        assert!(feed.view.error.is_none(), "the shelves keep the page");

        let mut empty = HomeFeed::loading();
        empty.begin();
        empty.on_error("nothing, and no network");
        assert!(empty.view.error.is_some(), "an empty feed shows the reason");
    }

    #[test]
    fn shelf_titles_translate_the_known_youtube_names() {
        assert_eq!(shelf_title("Listen again"), crate::tr!("nav-listen-again"));
        assert_eq!(shelf_title("Quick picks"), crate::tr!("nav-quick-picks"));
        assert_eq!(shelf_title("Your mixes"), crate::tr!("nav-your-mixes"));
        assert_eq!(shelf_title("Christmas hits"), "Christmas hits", "a data title stays as it arrives");
    }

    #[test]
    fn a_mood_page_is_its_own_kind_and_pops_back() {
        let nav = Navigator::new();
        nav.select_tab(1);
        nav.push_mood("p1".into());
        assert_eq!(nav.top_kind(), 3, "the mood page is the top page");
        assert!(nav.top_title().is_none(), "the mood page draws its own title");
        assert!(nav.pop(), "Back closes the mood page");
        assert_eq!(nav.top_kind(), 0);
    }

    #[test]
    fn explore_loads_once_and_keeps_its_error_for_the_retry() {
        let mut explore = ExploreState::default();
        assert!(explore.needs_load());
        explore.begin();
        assert!(!explore.needs_load(), "a request is already on its way");
        explore.on_error("no network");
        assert!(explore.view.error.is_some(), "an empty Explore names the failure");
        assert!(explore.needs_load(), "the retry can ask again");

        explore.begin();
        explore.on_explore(&crate::backend::Explore {
            new_albums: vec![],
            charts: vec![],
            top: vec![],
            moods: vec![crate::ytm::MoodGroup { title: "Genres".into(), moods: vec![] }],
        });
        assert!(!explore.needs_load(), "a loaded Explore is not fetched again");
        assert_eq!(explore.view.moods[0].title, crate::tr!("mood-group-genres"), "the group name is translated");
        assert!(explore.view.error.is_none());
    }

    #[test]
    fn a_mood_button_carries_its_translated_name_and_params() {
        let group = crate::ytm::MoodGroup {
            title: "Moods & moments".into(),
            moods: vec![crate::ytm::Mood { title: "Chill".into(), params: "p1".into(), color: 0xFFA4_C5FF }],
        };
        let view = mood_group_view(&group);
        assert_eq!(view.title, crate::tr!("mood-group-moments"));
        assert_eq!(view.moods[0].title, crate::tr!("mood-chill"));
        assert_eq!(view.moods[0].params, "p1");
        assert_eq!(view.moods[0].color, 0xFFA4_C5FF, "the stripe colour stays as YouTube sent it");
    }

    #[test]
    fn a_mood_answer_for_another_category_is_dropped() {
        let mut mood = MoodState::default();
        mood.begin("p1", "Chill");
        assert_eq!(mood.view.title, "Chill", "the button's name shows while loading");
        // An answer for the category the user left behind is not shown.
        mood.on_mood(&crate::ytm::MoodPage { params: "p0".into(), title: "Party".into(), shelves: vec![] });
        assert_eq!(mood.view.params, "p1");
        assert!(mood.view.loading, "still waiting for p1");
        mood.on_mood(&crate::ytm::MoodPage { params: "p1".into(), title: "Chill".into(), shelves: vec![] });
        assert!(!mood.view.loading);
        assert_eq!(mood.view.params, "p1");
    }
}
