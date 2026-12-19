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
use std::collections::HashMap;

use crossbeam_channel::Receiver;

use crate::android_downloads::Downloads;
use crate::android_playback::{Playback, PlaybackView, QueueItemView};
use crate::audio::{AudioEvent, AudioHandle};
use crate::backend::{ArtistPage, Backend, Collection, Library, Req, Resp, SearchResults};
use crate::lyrics::{Line, LyricsSet, Provider, Sync};
use crate::model::{Card, Shelf, ShelfKind, Target, Thumb, Track};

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
    /// Task 15's album or playlist page, opened from a card, a search result or the
    /// artist page. It carries what it opens, which is also its key.
    Collection(PageRef),
    /// Task 15's artist page. Like the collection, it draws its own header, so the shell
    /// shows the artist body for this kind.
    Artist(String),
    /// Task 17's Settings page. Opened from the Library's gear; Back pops it like any
    /// other page.
    Settings,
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
            // The album, playlist and artist pages draw their own headers (task 15).
            Page::Collection(_) | Page::Artist(_) => None,
            // The Settings page draws its own title (task 17).
            Page::Settings => None,
        })
    }

    /// Which kind of page is on top (0 the detail placeholder, 1 the gallery, 2 the
    /// track list, 3 the mood page, 4 an album/playlist, 5 an artist, 6 the Settings
    /// page). The shell picks its page body from this; an empty stack is 0 and is not
    /// drawn.
    pub fn top_kind(&self) -> i32 {
        match self.stacks.borrow()[self.tab.get()].last() {
            None | Some(Page::Detail) => 0,
            Some(Page::Gallery) => 1,
            Some(Page::TrackList) => 2,
            Some(Page::Mood(_)) => 3,
            Some(Page::Collection(_)) => 4,
            Some(Page::Artist(_)) => 5,
            Some(Page::Settings) => 6,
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

    /// Puts an album or playlist page (task 15) on top of the current tab's stack.
    pub fn push_collection(&self, page: PageRef) {
        self.stacks.borrow_mut()[self.tab.get()].push(Page::Collection(page));
    }

    /// Puts an artist page (task 15) on top of the current tab's stack.
    pub fn push_artist(&self, id: String) {
        self.stacks.borrow_mut()[self.tab.get()].push(Page::Artist(id));
    }

    /// Puts the Settings page (task 17) on top of the current tab's stack. Opened from
    /// the Library's gear; Back pops it through the same path as any other page.
    pub fn push_settings(&self) {
        self.stacks.borrow_mut()[self.tab.get()].push(Page::Settings);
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
    /// The page this card opens (an album, playlist or artist), or `None` when it is a
    /// song (playback, tasks 18-22) or opens nothing. Task 15 uses it to route a tap.
    pub page: Option<PageRef>,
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
        thumb: artwork_url(&card.thumbs, crate::android_images::dp(152)),
        page: page_ref(&card.target),
    }
}

fn row_view(track: &Track) -> HomeRowView {
    HomeRowView {
        id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist_line(),
        duration: duration_label(track.duration),
        thumb: artwork_url(&track.thumbs, crate::android_images::dp(48)),
    }
}

/// The smallest listed thumbnail at least `px` wide, asked of the CDN at `px` (see
/// `model::sized`). `None` means the caller draws its token placeholder.
fn artwork_url(thumbs: &[Thumb], px: u32) -> Option<String> {
    crate::model::pick(thumbs, px).map(|url| crate::model::sized(url, px))
}

/// A queue entry from a list row: the row's id, title, artist line, length and thumbnail.
fn row_track(row: &HomeRowView) -> Track {
    let seconds = row.duration.split(':').try_fold(0u32, |acc, part| part.trim().parse::<u32>().ok().map(|n| acc * 60 + n));
    Track {
        id: row.id.clone(),
        title: row.title.clone(),
        artists: if row.artist.is_empty() { Vec::new() } else { vec![crate::model::Link { name: row.artist.clone(), id: None }] },
        duration: seconds.filter(|s| *s > 0),
        thumbs: row.thumb.iter().map(|url| Thumb { url: url.clone(), width: 544, height: 544 }).collect(),
        ..Track::default()
    }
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

/// A millisecond time for the Now Playing bar, in the same shape as the rows' durations.
pub fn format_time(ms: u64) -> String {
    duration_label(Some((ms / 1000) as u32))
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

// --------------------------------------------------------------- Search (task 14)

/// The search-result sections that open a page (task 15). Songs, videos and episodes are
/// playback (tasks 18-22), so they have no page and are not here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchCard {
    Hits,
    Top,
    Albums,
    Artists,
    Playlists,
    Podcasts,
}

/// The account scopes over a search, as music.youtube.com's result tabs: all of YouTube/// Music, or only the signed-in account's library or uploads. The numbers match the
/// `Search` global's `scope` property (0/1/2), so the page can bind without a look-up.
pub const SCOPE_EVERYWHERE: i32 = 0;
pub const SCOPE_LIBRARY: i32 = 1;
pub const SCOPE_UPLOADS: i32 = 2;

/// The pause after the last keystroke before the search box asks for suggestions. The
/// desktop debounces the same way (250 ms): long enough that typing a word is one
/// request, short enough that the list feels live. The debounce lives in pure Rust so the
/// host tests drive it with an explicit clock (02 §12), not with a wall-clock sleep.
pub const SUGGEST_DEBOUNCE: f64 = 0.25;

/// One suggestion row: the term and whether it is a past search of the signed-in account
/// (drawn with a delete button). The token that removes it stays in Rust; the UI only
/// names the row by index, so no credential ever reaches the `.slint` side.
#[derive(Clone, Debug, PartialEq)]
pub struct SuggestTermView {
    pub text: String,
    pub removable: bool,
}

/// A search's results in the shape the page binds. `query` is the query they answer, so
/// a late answer for another search can be dropped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResultsView {
    pub loading: bool,
    pub error: Option<String>,
    pub query: String,
    /// The first artist named by the query, else the first song, as YouTube Music picks
    /// its "Top result" card.
    pub top: Option<HomeCardView>,
    pub songs: Vec<HomeRowView>,
    pub albums: Vec<HomeCardView>,
    pub artists: Vec<HomeCardView>,
    pub playlists: Vec<HomeCardView>,
    pub podcasts: Vec<HomeCardView>,
    pub videos: Vec<HomeRowView>,
    pub episodes: Vec<HomeRowView>,
}

impl SearchResultsView {
    /// Nothing to show in any section: the page says "No results" instead of an
    /// empty scroll.
    pub fn is_empty(&self) -> bool {
        self.top.is_none()
            && self.songs.is_empty()
            && self.videos.is_empty()
            && self.albums.is_empty()
            && self.artists.is_empty()
            && self.playlists.is_empty()
            && self.podcasts.is_empty()
            && self.episodes.is_empty()
    }
}

/// What the cdylib publishes into the `Search` global: the box's text, the suggestion
/// panel, the scope tabs and the results. Pure data (view types only), so the controller
/// stays free of Slint and JNI (02 §2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchView {
    pub query: String,
    /// The box is being edited: the page shows the suggestion panel, not the results.
    pub editing: bool,
    /// A search was submitted, so the results panel has something to show (or load).
    pub has_results: bool,
    pub signed_in: bool,
    pub scope: i32,
    pub suggestions: Vec<SuggestTermView>,
    pub hits: Vec<HomeCardView>,
    pub results: SearchResultsView,
}

impl SearchView {
    /// The results finished and every section is empty: the page shows the no-results
    /// message for the current scope.
    pub fn is_empty(&self) -> bool {
        self.has_results && !self.results.loading && self.results.error.is_none() && self.results.is_empty()
    }
}

/// The Search tab's state (task 14): the debounced suggestion rounds, the chosen scope
/// and the results. Pure Rust — no Slint, no JNI — so the debounce and the stale-answer
/// guards run in the normal host suite (02 §12).
pub struct SearchState {
    query: String,
    /// The query whose results are (or were last) submitted; `None` before the first
    /// search.
    submitted: Option<String>,
    /// The box is being edited, so the suggestion panel is the one on screen.
    editing: bool,
    signed_in: bool,
    scope: i32,
    /// Bumped on every edit and every forget: a suggestion answer for an older round is
    /// dropped instead of overwriting the newer list.
    round: u64,
    /// The debounce deadline; `None` when no suggestion is scheduled.
    suggest_due: Option<f64>,
    /// Ask for suggestions as soon as the next tick runs (entering the tab, a forget
    /// settling, a sign-in change).
    resuggest: bool,
    /// The tab has asked for its first list of suggestions (the recent searches).
    loaded: bool,
    suggestions: Vec<SuggestTermView>,
    /// The tokens of those rows, in the same order: the UI names a row by index.
    tokens: Vec<Option<String>>,
    hits: Vec<HomeCardView>,
    /// Forgets on the wire; when the last one settles, suggestions are asked again.
    forgets_pending: u32,
    results: SearchResultsView,
    /// The `(query, scope)` of the results request in flight.
    requested: Option<(String, i32)>,
}

impl SearchState {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            submitted: None,
            // The Search tab opens on the suggestion panel, which is where the account's
            // recent searches appear (05 §4.3's keyboard rule keeps them above it).
            editing: true,
            signed_in: false,
            scope: SCOPE_EVERYWHERE,
            round: 0,
            suggest_due: None,
            resuggest: false,
            loaded: false,
            suggestions: Vec::new(),
            tokens: Vec::new(),
            hits: Vec::new(),
            forgets_pending: 0,
            results: SearchResultsView::default(),
            requested: None,
        }
    }

    /// The tab was shown for the first time: ask for the recent searches once. A later
    /// visit keeps the list it already has.
    pub fn ensure_loaded(&mut self) -> bool {
        if self.loaded {
            return false;
        }
        self.loaded = true;
        self.resuggest = true;
        true
    }

    /// The box changed. The results stay on screen behind the panel, but the panel takes
    /// over until the next submit; the debounce restarts from this keystroke.
    pub fn on_input(&mut self, text: &str, now: f64) {
        self.query = text.to_owned();
        self.editing = true;
        self.round += 1;
        self.suggestions.clear();
        self.tokens.clear();
        self.hits.clear();
        self.suggest_due = Some(now + SUGGEST_DEBOUNCE);
    }

    /// Submits a query: the suggestion panel folds away and a search goes out. A blank
    /// query is ignored, so Enter on an empty box does not clear the page.
    pub fn submit(&mut self, query: &str) -> Option<String> {
        let query = query.trim();
        if query.is_empty() {
            return None;
        }
        self.query = query.to_owned();
        self.submitted = Some(query.to_owned());
        self.editing = false;
        self.scope = SCOPE_EVERYWHERE;
        self.round += 1;
        self.suggest_due = None;
        self.resuggest = false;
        self.suggestions.clear();
        self.tokens.clear();
        self.hits.clear();
        self.requested = Some((query.to_owned(), SCOPE_EVERYWHERE));
        self.results = SearchResultsView { loading: true, query: query.to_owned(), ..SearchResultsView::default() };
        Some(query.to_owned())
    }

    /// The clear button: back to an empty box and the recent searches.
    pub fn clear(&mut self) {
        self.query.clear();
        self.submitted = None;
        self.editing = true;
        self.scope = SCOPE_EVERYWHERE;
        self.round += 1;
        self.suggest_due = None;
        self.resuggest = true;
        self.suggestions.clear();
        self.tokens.clear();
        self.hits.clear();
        self.results = SearchResultsView::default();
        self.requested = None;
    }

    /// Picks one of the account scopes (the result tabs). Only meaningful signed in, as
    /// on the desktop: a library or uploads search needs the account. Returns the
    /// `(query, scope)` to request.
    pub fn set_scope(&mut self, scope: i32) -> Option<(String, i32)> {
        if !self.signed_in {
            return None;
        }
        let scope = scope.clamp(SCOPE_EVERYWHERE, SCOPE_UPLOADS);
        if scope == self.scope {
            return None;
        }
        let query = self.submitted.clone()?;
        self.scope = scope;
        self.requested = Some((query.clone(), scope));
        self.results = SearchResultsView { loading: true, query: query.clone(), ..SearchResultsView::default() };
        Some((query, scope))
    }

    /// The retry button on a failed search: asks for the submitted query again, in the
    /// scope tab that is on screen.
    pub fn retry_request(&mut self) -> Option<(String, i32)> {
        let query = self.submitted.clone()?;
        self.requested = Some((query.clone(), self.scope));
        self.results = SearchResultsView { loading: true, query: query.clone(), ..SearchResultsView::default() };
        Some((query, self.scope))
    }

    /// Removes a recent search from the list at once (it is the row the finger touched)
    /// and returns its token so the controller can tell YouTube. The row comes back only
    /// if the server refuses or the next suggestion round still lists it.
    pub fn forget(&mut self, token: &str) -> bool {
        let terms = std::mem::take(&mut self.suggestions);
        let tokens = std::mem::take(&mut self.tokens);
        let before = terms.len();
        let mut kept_terms = Vec::with_capacity(before);
        let mut kept_tokens = Vec::with_capacity(before);
        for (term, row_token) in terms.into_iter().zip(tokens) {
            if row_token.as_deref() == Some(token) {
                continue;
            }
            kept_terms.push(term);
            kept_tokens.push(row_token);
        }
        self.suggestions = kept_terms;
        self.tokens = kept_tokens;
        if self.suggestions.len() == before {
            return false;
        }
        self.round += 1;
        self.forgets_pending += 1;
        true
    }

    /// The token of the suggestion row the UI named, if it is a past search.
    pub fn suggestion_token(&self, index: usize) -> Option<String> {
        self.tokens.get(index).cloned().flatten()
    }

    /// The debounce (or an immediate re-ask) is due: the `(query, round)` to send.
    pub fn due_suggest(&mut self, now: f64) -> Option<(String, u64)> {
        if self.resuggest {
            self.resuggest = false;
            self.suggest_due = None;
            return Some((self.query.trim().to_owned(), self.round));
        }
        let due = self.suggest_due?;
        if now < due {
            return None;
        }
        self.suggest_due = None;
        Some((self.query.trim().to_owned(), self.round))
    }

    /// A suggestion answer arrived. One from an older round or for text the box no longer
    /// holds is dropped, which is what keeps the list from lagging the finger.
    pub fn on_suggest(&mut self, query: &str, round: u64, terms: &[crate::ytm::Suggestion], hits: &[Card]) {
        if round != self.round || query != self.query.trim() {
            return;
        }
        self.suggestions = terms
            .iter()
            .map(|term| SuggestTermView { text: term.text.clone(), removable: term.forget.is_some() })
            .collect();
        self.tokens = terms.iter().map(|term| term.forget.clone()).collect();
        self.hits = hits.iter().map(card_view).collect();
    }

    /// A search (everywhere) answered.
    pub fn on_search(&mut self, page: &SearchResults) {
        let Some((query, scope)) = self.requested.clone() else { return };
        if scope != SCOPE_EVERYWHERE || page.query != query {
            return;
        }
        self.requested = None;
        self.results = search_results_view(page);
    }

    /// A library or uploads search answered; the scope must still be the one on screen.
    pub fn on_search_in(&mut self, page: &SearchResults) {
        let Some((query, scope)) = self.requested.clone() else { return };
        let page_scope = scope_code(page.scope);
        if scope == SCOPE_EVERYWHERE || page.query != query || page_scope != scope {
            return;
        }
        self.requested = None;
        self.results = search_results_view(page);
    }

    /// A request failed. A forget that failed puts its row back on the next suggestions
    /// round; a search that failed says so when it has nothing else to show.
    pub fn on_error(&mut self, message: &str) {
        if self.forgets_pending > 0 {
            self.forgets_pending -= 1;
            if self.forgets_pending == 0 {
                self.resuggest = true;
            }
            return;
        }
        if self.requested.is_none() {
            return;
        }
        self.requested = None;
        self.results.loading = false;
        self.results.error = Some(message.to_owned());
    }

    /// The server removed a past search: ask again so the list is the server's, not the
    /// optimistic one.
    pub fn on_forgotten(&mut self) {
        self.forgets_pending = self.forgets_pending.saturating_sub(1);
        if self.forgets_pending == 0 {
            self.resuggest = true;
        }
    }

    /// The account signed in or out. Recents belong to the account, and a library or
    /// uploads scope cannot outlive it, so the list is asked for again.
    pub fn on_logged_in(&mut self, on: bool) {
        if self.signed_in == on {
            return;
        }
        self.signed_in = on;
        if !on {
            self.scope = SCOPE_EVERYWHERE;
        }
        self.resuggest = true;
    }

    pub fn view(&self) -> SearchView {
        SearchView {
            query: self.query.clone(),
            editing: self.editing,
            has_results: self.submitted.is_some(),
            signed_in: self.signed_in,
            scope: self.scope,
            suggestions: self.suggestions.clone(),
            hits: self.hits.clone(),
            results: self.results.clone(),
        }
    }
}

impl Default for SearchState {
    fn default() -> Self {
        Self::new()
    }
}

/// The `Search` global's fixed strings, through `tr!` like every other label the app
/// shows. The section titles and states reuse the desktop's navigation ids so both
/// screens read the same; only the two Android-only labels are new.
pub struct SearchLabels {
    pub hint: &'static str,
    pub clear: &'static str,
    pub remove: &'static str,
    pub recents: &'static str,
    pub retry: &'static str,
    pub empty: &'static str,
    pub no_results: &'static str,
    pub no_library: &'static str,
    pub no_uploads: &'static str,
    pub top: &'static str,
    pub songs: &'static str,
    pub albums: &'static str,
    pub artists: &'static str,
    pub playlists: &'static str,
    pub podcasts: &'static str,
    pub videos: &'static str,
    pub episodes: &'static str,
    pub scope_all: &'static str,
    pub scope_library: &'static str,
    pub scope_uploads: &'static str,
    pub menu: &'static str,
}

pub fn search_labels() -> SearchLabels {
    SearchLabels {
        hint: crate::tr!("nav-search-music"),
        clear: crate::tr!("nav-clear-search"),
        remove: crate::tr!("nav-remove-recent-search"),
        recents: crate::tr!("android-search-recents"),
        retry: crate::tr!("android-home-retry"),
        empty: crate::tr!("android-home-empty"),
        no_results: crate::tr!("nav-no-results"),
        no_library: crate::tr!("nav-no-library-results"),
        no_uploads: crate::tr!("nav-no-upload-results"),
        top: crate::tr!("nav-top-result"),
        songs: crate::tr!("nav-songs"),
        albums: crate::tr!("nav-albums"),
        artists: crate::tr!("nav-artists"),
        playlists: crate::tr!("nav-playlists"),
        podcasts: crate::tr!("nav-podcasts"),
        videos: crate::tr!("nav-videos"),
        episodes: crate::tr!("nav-episodes"),
        scope_all: crate::tr!("android-search-scope-all"),
        scope_library: crate::tr!("nav-library"),
        scope_uploads: crate::tr!("nav-uploads"),
        menu: crate::tr!("android-home-menu"),
    }
}

/// Maps a `ytm::Scope` to the number the page binds.
pub fn scope_code(scope: crate::ytm::Scope) -> i32 {
    match scope {
        crate::ytm::Scope::Everywhere => SCOPE_EVERYWHERE,
        crate::ytm::Scope::Library => SCOPE_LIBRARY,
        crate::ytm::Scope::Uploads => SCOPE_UPLOADS,
    }
}

/// Maps one `Resp::Search`/`SearchIn` to the page model. Pure Rust, so the mapping is
/// host-tested like Home's.
pub(crate) fn search_results_view(page: &SearchResults) -> SearchResultsView {
    // The "Top result" rule of the desktop: the first artist the query names exactly,
    // otherwise the first song (as its playable card).
    let top = match page.artists.first().filter(|artist| artist.title.eq_ignore_ascii_case(page.query.trim())) {
        Some(artist) => Some(card_view(artist)),
        None => page.tracks.first().map(|track| HomeCardView {
            title: track.title.clone(),
            subtitle: format!("{} • {}", crate::tr!("ui-song"), track.artist_line()),
            thumb: artwork_url(&track.thumbs, crate::android_images::dp(96)),
            // A song result plays (tasks 18-22), it does not open a page.
            page: None,
        }),
    };
    SearchResultsView {
        loading: false,
        error: None,
        query: page.query.clone(),
        top,
        songs: page.tracks.iter().map(row_view).collect(),
        albums: page.albums.iter().map(card_view).collect(),
        artists: page.artists.iter().map(card_view).collect(),
        playlists: page.playlists.iter().map(card_view).collect(),
        podcasts: page.podcasts.iter().map(card_view).collect(),
        videos: page.videos.iter().map(row_view).collect(),
        episodes: page.episodes.iter().map(row_view).collect(),
    }
}

// --------------------------------------------------- Albums, playlists, artists (task 15)

/// What a card or a header link opens (task 15): an album, a playlist or an artist page.
/// A song is playback (tasks 18-22), not a page, so a song target maps to `None`. Public
/// so the cdylib can carry what [`card_page`] hands it — `crate::model::Target` lives in a
/// private module, so it cannot name that.
#[derive(Clone, Debug, PartialEq)]
pub enum PageRef {
    Album(String),
    Playlist(String),
    Artist(String),
}

impl PageRef {
    /// The browse id this opens.
    pub fn id(&self) -> &str {
        match self {
            PageRef::Album(id) | PageRef::Playlist(id) | PageRef::Artist(id) => id,
        }
    }

    /// Whether this is the artist page (the shell shows a different body for each kind).
    pub fn is_artist(&self) -> bool {
        matches!(self, PageRef::Artist(_))
    }
}

/// A card's or a target's [`PageRef`], when it is a page rather than a song.
fn page_ref(target: &Target) -> Option<PageRef> {
    match target {
        Target::Album(id) => Some(PageRef::Album(id.clone())),
        Target::Playlist(id) => Some(PageRef::Playlist(id.clone())),
        Target::Artist(id) => Some(PageRef::Artist(id.clone())),
        Target::Song(_) => None,
    }
}

/// One album or playlist page (task 15), in the shape the `Collection` global binds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollectionPageView {
    /// 0 an album, 1 a playlist (or podcast show). The page shows a different body for each.
    pub kind: i32,
    /// "Album", "Playlist" or "Podcast", translated.
    pub kind_label: String,
    pub title: String,
    /// The byline: the artist/owner, with the song count for a playlist.
    pub subtitle: String,
    pub artwork: Option<String>,
    pub description: Option<String>,
    /// The id to save/remove this from the account library; `None` when it cannot be saved
    /// (an owned playlist, an album with no save id, a podcast show).
    pub save_id: Option<String>,
    pub saved: bool,
    pub can_save: bool,
    pub rows: Vec<HomeRowView>,
    pub loading: bool,
    /// A streamed playlist still has pages on the way.
    pub more: bool,
    pub error: Option<String>,
    /// The list's scroll offset, kept across a page pop so returning keeps the position.
    pub scroll_y: f64,
}

/// Maps one loaded `Collection` to the page model. Pure Rust, so the host tests drive it.
pub(crate) fn collection_view(c: &Collection) -> CollectionPageView {
    let kind_label = if c.is_album {
        crate::tr!("ui-album")
    } else if c.is_show() {
        crate::tr!("ui-podcast")
    } else {
        crate::tr!("transfer-playlist")
    };
    // Saving only applies to someone else's playlist or an album, as on the desktop.
    let save_id = if c.is_album { c.save_id.clone() } else { (!c.owned).then(|| c.id.clone()) };
    CollectionPageView {
        kind: i32::from(!c.is_album),
        kind_label: kind_label.to_owned(),
        title: c.title.clone(),
        subtitle: c.byline(),
        artwork: artwork_url(&c.thumbs, crate::android_images::dp(228)),
        description: c.description.clone().filter(|d| !d.trim().is_empty()),
        save_id,
        saved: false,
        can_save: false,
        rows: c.tracks.iter().map(row_view).collect(),
        loading: false,
        more: false,
        error: None,
        scroll_y: 0.0,
    }
}

/// A collection page's loaded-or-loading state (task 15). Pure Rust, so the host tests
/// drive the load epochs and the stale-answer guards (02 §12).
#[derive(Default)]
pub struct CollectionState {
    view: CollectionPageView,
    key: Option<PageRef>,
    /// The load epoch of the newest request issued; an answer for another is stale.
    issued_load: u64,
    /// The load whose first page is on screen (`CollectionMore` must match it).
    shown_load: u64,
    /// The key a request is still waiting for.
    pending: Option<PageRef>,
}

impl CollectionState {
    /// Opens `target`: a new collection starts loading, one already here is kept (its list
    /// position with it, so returning does not refetch or jump to the top). Returns whether
    /// a request must be sent.
    pub fn begin(&mut self, target: &PageRef) -> bool {
        if self.key.as_ref() == Some(target) && !self.view.loading && self.view.error.is_none() {
            return false;
        }
        self.issued_load += 1;
        self.pending = Some(target.clone());
        if self.key.as_ref() != Some(target) {
            self.view = CollectionPageView { loading: true, ..CollectionPageView::default() };
            self.key = Some(target.clone());
        } else {
            self.view.loading = true;
            self.view.error = None;
        }
        true
    }

    pub fn load(&self) -> u64 {
        self.issued_load
    }

    /// The first page (or the whole collection) answered.
    pub fn on_collection(&mut self, load: u64, c: &Collection, more: bool) {
        if self.pending.is_none() || load != self.issued_load {
            return;
        }
        self.pending = None;
        self.shown_load = load;
        let scroll = self.view.scroll_y;
        let mut view = collection_view(c);
        view.more = more;
        view.scroll_y = scroll;
        self.view = view;
    }

    /// A streamed playlist's next page: appended, never replacing the page above it.
    pub fn on_more(&mut self, id: &str, load: u64, tracks: &[Track], more: bool) {
        if load != self.shown_load || self.key.as_ref().map(PageRef::id) != Some(id) {
            return;
        }
        self.view.rows.extend(tracks.iter().map(row_view));
        self.view.more = more;
    }

    /// A load failed before anything came: the page names the reason for its retry.
    pub fn on_error(&mut self, message: &str) {
        if self.pending.is_none() {
            return;
        }
        self.pending = None;
        self.view.loading = false;
        if self.view.rows.is_empty() {
            self.view.error = Some(message.to_owned());
        }
    }

    /// The list's scroll offset, stored so a pop/return keeps the position.
    pub fn set_scroll(&mut self, y: f64) {
        self.view.scroll_y = y;
    }
}

/// One artist page (task 15), in the shape the `Artist` global binds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistPageView {
    pub name: String,
    pub banner: Option<String>,
    /// "12.3M subscribers", already formatted; empty when YouTube did not say.
    pub subscribers: String,
    pub description: Option<String>,
    pub channel_id: Option<String>,
    pub subscribed: bool,
    pub can_subscribe: bool,
    pub rows: Vec<HomeRowView>,
    pub albums: Vec<HomeCardView>,
    pub library: Vec<HomeCardView>,
    pub playlists: Vec<HomeCardView>,
    pub similar: Vec<HomeCardView>,
    pub loading: bool,
    pub error: Option<String>,
    pub scroll_y: f64,
}

/// Maps one loaded `ArtistPage` to the page model.
pub(crate) fn artist_view(a: &ArtistPage) -> ArtistPageView {
    ArtistPageView {
        name: a.name.clone(),
        banner: artwork_url(&a.banner, crate::android_images::dp(412)),
        subscribers: a.subscribers.map(|n| crate::tr!("android-artist-subscribers", count = compact_count(n))).unwrap_or_default(),
        description: a.description.clone().filter(|d| !d.trim().is_empty()),
        channel_id: a.channel_id.clone(),
        subscribed: a.subscribed,
        can_subscribe: false,
        rows: a.top.iter().take(5).map(row_view).collect(),
        albums: a.albums.iter().map(card_view).collect(),
        library: a.library.iter().map(card_view).collect(),
        playlists: a.playlists.iter().map(card_view).collect(),
        similar: a.similar.iter().map(card_view).collect(),
        loading: false,
        error: None,
        scroll_y: 0.0,
    }
}

/// `1.2M`, `345K`, `812` — the artist subscriber count as YouTube Music writes it.
fn compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// An artist page's loaded-or-loading state (task 15).
#[derive(Default)]
pub struct ArtistState {
    view: ArtistPageView,
    key: Option<String>,
    pending: Option<String>,
}

impl ArtistState {
    /// Opens the artist `id`: a new one starts loading, one already here is kept (so
    /// returning keeps its list position). Returns whether a request must be sent.
    pub fn begin(&mut self, id: &str, name: &str) -> bool {
        if self.key.as_deref() == Some(id) && !self.view.loading && self.view.error.is_none() {
            return false;
        }
        self.pending = Some(id.to_owned());
        if self.key.as_deref() != Some(id) {
            self.view = ArtistPageView { name: name.to_owned(), loading: true, ..ArtistPageView::default() };
            self.key = Some(id.to_owned());
        } else {
            self.view.loading = true;
            self.view.error = None;
        }
        true
    }

    pub fn on_artist(&mut self, a: &ArtistPage) {
        if self.pending.as_deref() != Some(a.id.as_str()) {
            return;
        }
        self.pending = None;
        let scroll = self.view.scroll_y;
        let mut view = artist_view(a);
        view.scroll_y = scroll;
        self.view = view;
    }

    pub fn on_error(&mut self, message: &str) {
        if self.pending.is_none() {
            return;
        }
        self.pending = None;
        self.view.loading = false;
        if self.view.rows.is_empty() && self.view.albums.is_empty() && self.view.playlists.is_empty() && self.view.similar.is_empty() {
            self.view.error = Some(message.to_owned());
        }
    }

    pub fn set_scroll(&mut self, y: f64) {
        self.view.scroll_y = y;
    }
}

// --------------------------------------------------------------- Library (task 16)

/// The eight tabs of the phone's Library, in the order the tab row draws them. The
/// desktop splits its library into nine (Liked Music and the songs saved to the library
/// apart); YouTube Music's phone app shows one Songs tab, and the plan's R5/01 §2 names
/// eight. Each tab is the account's data except Downloads, which is local and works
/// signed out (D9).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LibTab {
    #[default]
    Playlists,
    /// The songs saved to the library (`ytm::LIBRARY_SONGS`), streamed like any playlist.
    Songs,
    Albums,
    Artists,
    Podcasts,
    History,
    Uploads,
    /// Songs saved on this phone. Local: no request, and it works without an account.
    Downloads,
}

pub const LIB_TAB_COUNT: usize = 8;

impl LibTab {
    pub const ALL: [Self; LIB_TAB_COUNT] = [
        Self::Playlists,
        Self::Songs,
        Self::Albums,
        Self::Artists,
        Self::Podcasts,
        Self::History,
        Self::Uploads,
        Self::Downloads,
    ];

    /// The tab's position in [`LibTab::ALL`] and in the page's chip row.
    pub fn index(self) -> usize {
        self as usize
    }

    /// The tabs drawn as artwork grids; the rest are track lists.
    pub fn is_grid(self) -> bool {
        matches!(self, Self::Playlists | Self::Albums | Self::Artists | Self::Podcasts)
    }

    /// The chip's label, through `tr!` like every string the app shows. Public since
    /// task 25: the cdylib builds the chip row from it (the Podcasts chip only exists
    /// when Settings › Show podcasts is on, as on the desktop).
    pub fn label(self) -> &'static str {
        match self {
            Self::Playlists => crate::tr!("nav-playlists"),
            Self::Songs => crate::tr!("nav-songs"),
            Self::Albums => crate::tr!("nav-albums"),
            Self::Artists => crate::tr!("nav-artists"),
            Self::Podcasts => crate::tr!("nav-podcasts"),
            Self::History => crate::tr!("nav-history"),
            Self::Uploads => crate::tr!("nav-uploads"),
            Self::Downloads => crate::tr!("settings-downloads"),
        }
    }

    /// The line an empty tab says. Downloads and Uploads explain what they hold; the
    /// account tabs share the generic "nothing here yet".
    fn empty_label(self) -> &'static str {
        match self {
            Self::Uploads => crate::tr!("nav-no-uploads"),
            Self::Downloads => crate::tr!("nav-no-downloads"),
            _ => crate::tr!("nav-empty"),
        }
    }
}

/// How the current tab's items are ordered. Recent is the order YouTube Music sent
/// (newest first for history/downloads); the title orders are the local sort. The phone
/// library keeps one order across its tabs, as the tab row is the same control.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LibSort {
    #[default]
    Recent,
    Title,
    TitleDesc,
}

impl LibSort {
    fn next(self) -> Self {
        match self {
            Self::Recent => Self::Title,
            Self::Title => Self::TitleDesc,
            Self::TitleDesc => Self::Recent,
        }
    }

    fn code(self) -> i32 {
        match self {
            Self::Recent => 0,
            Self::Title => 1,
            Self::TitleDesc => 2,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Recent => crate::tr!("android-library-sort-recent"),
            Self::Title => crate::tr!("android-library-sort-az"),
            Self::TitleDesc => crate::tr!("android-library-sort-za"),
        }
    }
}

/// What a tab has to ask the backend for (Downloads asks nothing: it is local). Pure
/// data, so [`LibraryState`] stays free of `Req` and is host-tested (02 §12).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibRequest {
    /// Playlists, albums, artists and podcasts arrive together.
    Library,
    /// The library songs' first page; the value is the load epoch.
    Songs(u64),
    History,
    Uploads,
}

/// The Library in the shape the page binds: the current tab, its state, and the items
/// after the local filter and sort. `cards` is filled for a grid tab, `rows` for a list
/// tab; the other stays empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryView {
    pub tab: i32,
    pub loading: bool,
    pub error: Option<String>,
    /// The account tabs need an account; Downloads does not.
    pub signed_out: bool,
    /// The current tab draws artwork cards (an album/playlist grid) instead of rows.
    pub grid: bool,
    pub filter: String,
    pub sort: i32,
    /// What the filter left, and how many the tab had before it.
    pub shown: usize,
    pub total: usize,
    /// The tab finished loading and holds nothing (the empty state).
    pub empty: bool,
    /// The tab holds items but the filter matches none (a different message).
    pub no_matches: bool,
    /// The empty tab's own line (generic, uploads or downloads).
    pub empty_label: String,
    pub cards: Vec<HomeCardView>,
    pub rows: Vec<HomeRowView>,
}

/// The Library's state (task 16): the eight tabs' data, the local filter and sort, and
/// the per-tab empty/error state. Pure Rust — no Slint, no JNI — so the filter, the sort
/// and the stale-answer guards run in the normal host suite.
#[derive(Default)]
pub struct LibraryState {
    tab: LibTab,
    filter: String,
    sort: LibSort,
    /// An account's data is shown. Fed by `Resp::LoggedIn` (or the debug demo).
    signed_in: bool,
    playlists: Vec<HomeCardView>,
    songs: Vec<HomeRowView>,
    albums: Vec<HomeCardView>,
    artists: Vec<HomeCardView>,
    podcasts: Vec<HomeCardView>,
    history: Vec<HomeRowView>,
    uploads: Vec<HomeRowView>,
    downloads: Vec<HomeRowView>,
    loading: [bool; LIB_TAB_COUNT],
    loaded: [bool; LIB_TAB_COUNT],
    error: [Option<String>; LIB_TAB_COUNT],
    /// The epoch of the newest library-songs request; an older `Resp::Collection` is stale.
    songs_load: u64,
    /// The current tab after the filter and sort. Recomputed on every change, never on
    /// `view()`: that is what makes filtering instant and a repaint cheap.
    shown_cards: Vec<HomeCardView>,
    shown_rows: Vec<HomeRowView>,
}

impl LibraryState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tab(&self) -> LibTab {
        self.tab
    }

    /// The Library tab was shown (from the shell): open the tab it last had. A refreshed
    /// visit keeps the data it already has; a first visit asks for it.
    pub fn open(&mut self, tab: LibTab, downloads: &[Track]) -> Option<LibRequest> {
        self.tab = tab;
        self.filter.clear();
        // The tab changed, so the shown list is the new tab's (possibly already-loaded)
        // items, before any request goes out.
        self.refresh_shown();
        self.ensure(downloads)
    }

    /// A tab chip was tapped. Tapping the tab already on screen refreshes it, as the
    /// desktop does; another tab opens with its data (or starts its request).
    pub fn select(&mut self, tab: LibTab, downloads: &[Track]) -> Option<LibRequest> {
        let same = self.tab == tab;
        self.tab = tab;
        self.filter.clear();
        self.refresh_shown();
        if same {
            self.begin(tab, downloads)
        } else {
            self.ensure(downloads)
        }
    }

    /// Sends the first request for the current tab when it has none and none is on the
    /// way. Downloads are read locally and never request anything.
    fn ensure(&mut self, downloads: &[Track]) -> Option<LibRequest> {
        if self.tab == LibTab::Downloads {
            self.set_downloads(downloads);
            return None;
        }
        if !self.signed_in || self.loading[self.tab.index()] {
            return None;
        }
        // Task 25 ("history syncs"): History and Uploads are logs YouTube Music keeps
        // outside this app — every visit reads them again, so songs played or uploaded
        // on the phone show up instead of the list a previous visit left behind. The
        // grid and Songs tabs keep what they have until their chip is tapped again.
        if matches!(self.tab, LibTab::History | LibTab::Uploads) {
            return self.begin(self.tab, downloads);
        }
        if self.loaded[self.tab.index()] {
            return None;
        }
        self.begin(self.tab, downloads)
    }

    fn begin(&mut self, tab: LibTab, downloads: &[Track]) -> Option<LibRequest> {
        match tab {
            LibTab::Playlists | LibTab::Albums | LibTab::Artists | LibTab::Podcasts => {
                // One request fills the four grid tabs; each answers independently and
                // reports its own failure, so all four are marked loading.
                for t in [LibTab::Playlists, LibTab::Albums, LibTab::Artists, LibTab::Podcasts] {
                    self.loading[t.index()] = true;
                    self.error[t.index()] = None;
                }
                Some(LibRequest::Library)
            }
            LibTab::Songs => {
                self.songs_load += 1;
                self.loading[tab.index()] = true;
                self.error[tab.index()] = None;
                Some(LibRequest::Songs(self.songs_load))
            }
            LibTab::History => {
                self.loading[tab.index()] = true;
                self.error[tab.index()] = None;
                Some(LibRequest::History)
            }
            LibTab::Uploads => {
                self.loading[tab.index()] = true;
                self.error[tab.index()] = None;
                Some(LibRequest::Uploads)
            }
            LibTab::Downloads => {
                self.set_downloads(downloads);
                None
            }
        }
    }

    /// The retry button of a failed tab: asks for the current tab again. The debug error
    /// probe uses the same path.
    pub fn retry(&mut self, downloads: &[Track]) -> Option<LibRequest> {
        if self.tab == LibTab::Downloads {
            self.set_downloads(downloads);
            return None;
        }
        if !self.signed_in {
            return None;
        }
        self.begin(self.tab, downloads)
    }

    pub fn set_filter(&mut self, text: &str) {
        if self.filter == text {
            return;
        }
        self.filter = text.to_owned();
        self.refresh_shown();
    }

    pub fn cycle_sort(&mut self) {
        self.sort = self.sort.next();
        self.refresh_shown();
    }

    /// The account signed in or out. The account tabs' data goes with it; Downloads stay
    /// (they are files on this phone and work signed out too).
    pub fn on_logged_in(&mut self, on: bool) {
        if self.signed_in == on {
            return;
        }
        self.signed_in = on;
        self.clear_account();
    }

    fn clear_account(&mut self) {
        self.playlists.clear();
        self.songs.clear();
        self.albums.clear();
        self.artists.clear();
        self.podcasts.clear();
        self.history.clear();
        self.uploads.clear();
        for tab in [
            LibTab::Playlists,
            LibTab::Songs,
            LibTab::Albums,
            LibTab::Artists,
            LibTab::Podcasts,
            LibTab::History,
            LibTab::Uploads,
        ] {
            self.loading[tab.index()] = false;
            self.loaded[tab.index()] = false;
            self.error[tab.index()] = None;
        }
        self.songs_load = 0;
        self.refresh_shown();
    }

    /// The four grid tabs answered. A list that failed keeps its (empty) result and says
    /// so when it has nothing; one that succeeded clears the earlier failure.
    pub fn on_library(&mut self, l: &Library) {
        if !self.signed_in {
            return;
        }
        for tab in [LibTab::Playlists, LibTab::Albums, LibTab::Artists, LibTab::Podcasts] {
            self.loading[tab.index()] = false;
            self.loaded[tab.index()] = true;
        }
        self.playlists = l.playlists.iter().map(card_view).collect();
        self.albums = l.albums.iter().map(card_view).collect();
        self.artists = l.artists.iter().map(card_view).collect();
        self.podcasts = l.podcasts.iter().map(card_view).collect();
        self.error[LibTab::Playlists.index()] =
            (l.playlists_failed && self.playlists.is_empty()).then(|| crate::tr!("nav-playlists-failed").to_owned());
        self.error[LibTab::Albums.index()] =
            (l.albums_failed && self.albums.is_empty()).then(|| crate::tr!("nav-load-failed").to_owned());
        self.error[LibTab::Artists.index()] =
            (l.artists_failed && self.artists.is_empty()).then(|| crate::tr!("nav-load-failed").to_owned());
        // Podcasts have no failure flag of their own: a refused call just lists none.
        self.error[LibTab::Podcasts.index()] = None;
        self.refresh_shown();
    }

    /// The library songs' first page. `load` and `c.id` drop an answer for a previous
    /// request or another collection.
    pub fn on_songs(&mut self, load: u64, c: &Collection) {
        if !self.signed_in || load != self.songs_load || c.id != crate::ytm::LIBRARY_SONGS {
            return;
        }
        self.songs = c.tracks.iter().map(row_view).collect();
        self.loading[LibTab::Songs.index()] = false;
        self.loaded[LibTab::Songs.index()] = true;
        self.error[LibTab::Songs.index()] = None;
        self.refresh_shown();
    }

    /// A following page of the streamed library songs: appended, then re-filtered and
    /// re-sorted so the order stays the one on screen.
    pub fn on_songs_more(&mut self, load: u64, id: &str, tracks: &[Track]) {
        if !self.signed_in || load != self.songs_load || id != crate::ytm::LIBRARY_SONGS {
            return;
        }
        self.songs.extend(tracks.iter().map(row_view));
        self.refresh_shown();
    }

    pub fn on_history(&mut self, tracks: &[Track]) {
        if !self.signed_in {
            return;
        }
        self.history = tracks.iter().map(row_view).collect();
        self.loading[LibTab::History.index()] = false;
        self.loaded[LibTab::History.index()] = true;
        self.error[LibTab::History.index()] = None;
        self.refresh_shown();
    }

    pub fn on_uploads(&mut self, tracks: &[Track]) {
        if !self.signed_in {
            return;
        }
        self.uploads = tracks.iter().map(row_view).collect();
        self.loading[LibTab::Uploads.index()] = false;
        self.loaded[LibTab::Uploads.index()] = true;
        self.error[LibTab::Uploads.index()] = None;
        self.refresh_shown();
    }

    pub fn set_downloads(&mut self, tracks: &[Track]) {
        self.downloads = tracks.iter().map(row_view).collect();
        self.loading[LibTab::Downloads.index()] = false;
        self.loaded[LibTab::Downloads.index()] = true;
        self.error[LibTab::Downloads.index()] = None;
        self.refresh_shown();
    }

    /// A request failed. `Resp::Error` carries no page key, so every tab with a request
    /// out takes the message; one that already has items keeps them (a failed refresh is
    /// not a wipe), and a tab with nothing shows the error and its retry.
    pub fn on_error(&mut self, message: &str) {
        let mut changed = false;
        for tab in LibTab::ALL {
            if !self.loading[tab.index()] {
                continue;
            }
            self.loading[tab.index()] = false;
            self.loaded[tab.index()] = true;
            if self.raw_empty(tab) {
                self.error[tab.index()] = Some(message.to_owned());
            }
            changed = true;
        }
        if changed {
            self.refresh_shown();
        }
    }

    fn raw_empty(&self, tab: LibTab) -> bool {
        match tab {
            LibTab::Playlists => self.playlists.is_empty(),
            LibTab::Songs => self.songs.is_empty(),
            LibTab::Albums => self.albums.is_empty(),
            LibTab::Artists => self.artists.is_empty(),
            LibTab::Podcasts => self.podcasts.is_empty(),
            LibTab::History => self.history.is_empty(),
            LibTab::Uploads => self.uploads.is_empty(),
            LibTab::Downloads => self.downloads.is_empty(),
        }
    }

    /// Applies the local filter and sort to the current tab. Called from every mutation,
    /// never from `view()`: a keystroke recomputes once, not on each repaint.
    fn refresh_shown(&mut self) {
        let needle = fold(&self.filter);
        if self.tab.is_grid() {
            let raw: &[HomeCardView] = match self.tab {
                LibTab::Playlists => &self.playlists,
                LibTab::Albums => &self.albums,
                LibTab::Artists => &self.artists,
                LibTab::Podcasts => &self.podcasts,
                _ => &[],
            };
            let mut cards: Vec<HomeCardView> = raw
                .iter()
                .filter(|card| needle.is_empty() || fold(&format!("{} {}", card.title, card.subtitle)).contains(&needle))
                .cloned()
                .collect();
            match self.sort {
                LibSort::Recent => {}
                LibSort::Title => cards.sort_by_cached_key(|card| fold(&card.title)),
                LibSort::TitleDesc => cards.sort_by_cached_key(|card| std::cmp::Reverse(fold(&card.title))),
            }
            self.shown_cards = cards;
            self.shown_rows.clear();
        } else {
            let raw: &[HomeRowView] = match self.tab {
                LibTab::Songs => &self.songs,
                LibTab::History => &self.history,
                LibTab::Uploads => &self.uploads,
                LibTab::Downloads => &self.downloads,
                _ => &[],
            };
            let mut rows: Vec<HomeRowView> = raw
                .iter()
                .filter(|row| needle.is_empty() || fold(&format!("{} {}", row.title, row.artist)).contains(&needle))
                .cloned()
                .collect();
            match self.sort {
                LibSort::Recent => {}
                LibSort::Title => rows.sort_by_cached_key(|row| fold(&row.title)),
                LibSort::TitleDesc => rows.sort_by_cached_key(|row| std::cmp::Reverse(fold(&row.title))),
            }
            self.shown_rows = rows;
            self.shown_cards.clear();
        }
    }

    /// The page's view: the current tab's state and its filtered, sorted items.
    pub fn view(&self) -> LibraryView {
        let tab = self.tab;
        let i = tab.index();
        let raw_empty = self.raw_empty(tab);
        let signed_out = !self.signed_in && tab != LibTab::Downloads;
        // A signed-in tab that was never asked for yet shows its skeleton rather than a
        // blank page (a login can reset the account tabs while the page is open).
        let loading = (self.loading[i] || (!self.loaded[i] && !signed_out)) && raw_empty;
        let error = if signed_out { None } else { self.error[i].clone().filter(|_| raw_empty) };
        let empty = !signed_out && self.loaded[i] && raw_empty && error.is_none() && !loading;
        let shown = if tab.is_grid() { self.shown_cards.len() } else { self.shown_rows.len() };
        let total = if tab.is_grid() {
            match tab {
                LibTab::Playlists => self.playlists.len(),
                LibTab::Albums => self.albums.len(),
                LibTab::Artists => self.artists.len(),
                LibTab::Podcasts => self.podcasts.len(),
                _ => 0,
            }
        } else {
            match tab {
                LibTab::Songs => self.songs.len(),
                LibTab::History => self.history.len(),
                LibTab::Uploads => self.uploads.len(),
                LibTab::Downloads => self.downloads.len(),
                _ => 0,
            }
        };
        let no_matches = !signed_out
            && !empty
            && !loading
            && error.is_none()
            && total > 0
            && shown == 0
            && !self.filter.trim().is_empty();
        LibraryView {
            tab: tab.index() as i32,
            loading,
            error,
            signed_out,
            grid: tab.is_grid(),
            filter: self.filter.clone(),
            sort: self.sort.code(),
            shown,
            total,
            empty,
            no_matches,
            empty_label: tab.empty_label().to_owned(),
            cards: if tab.is_grid() { self.shown_cards.clone() } else { Vec::new() },
            rows: if tab.is_grid() { Vec::new() } else { self.shown_rows.clone() },
        }
    }

    /// The `(PageRef, title)` a card of the current (filtered) grid opens, or `None` for
    /// a demo card, which opens nothing.
    pub fn card_page(&self, item: usize) -> Option<(PageRef, String)> {
        card_page(&self.shown_cards, item)
    }

    /// One row of the current (filtered, sorted) list, as the page tapped it. Task 24 uses
    /// it to find the downloaded song behind a Library › Downloads row.
    pub fn shown_row(&self, item: usize) -> Option<HomeRowView> {
        self.shown_rows.get(item).cloned()
    }

    /// Debug builds only: fill every tab with local demo items, so the filter, the sort
    /// and the states can be exercised on the phone before login (task 23) exists. It
    /// stands in for a signed-in account, so the page draws content instead of the
    /// sign-in note. Release never compiles it.
    #[cfg(debug_assertions)]
    pub fn seed_demo(&mut self) {
        let card = |n: usize| HomeCardView {
            title: crate::tr!("android-library-demo-title", n = n),
            subtitle: crate::tr!("android-library-demo-artist", n = n),
            thumb: None,
            page: None,
        };
        let row = |n: usize| HomeRowView {
            id: format!("demo-{n}"),
            title: crate::tr!("android-library-demo-title", n = n),
            artist: crate::tr!("android-library-demo-artist", n = n),
            duration: "3:00".to_owned(),
            thumb: None,
        };
        // Newest first, like the account's own lists, so the A–Z order is visibly different.
        self.playlists = (1..=5).rev().map(card).collect();
        self.albums = (1..=4).rev().map(card).collect();
        self.artists = (1..=4).rev().map(card).collect();
        self.podcasts = (1..=2).rev().map(card).collect();
        self.songs = (1..=7).rev().map(row).collect();
        self.history = (1..=5).rev().map(row).collect();
        self.uploads = (1..=3).rev().map(row).collect();
        self.downloads = (1..=2).rev().map(row).collect();
        self.signed_in = true;
        for tab in LibTab::ALL {
            self.loading[tab.index()] = false;
            self.loaded[tab.index()] = true;
            self.error[tab.index()] = None;
        }
        self.refresh_shown();
    }

    /// Debug builds only: empty the current tab, so its empty state can be seen.
    #[cfg(debug_assertions)]
    pub fn demo_empty(&mut self) {
        self.clear_tab(self.tab);
    }

    /// Debug builds only: put a load error on the current tab, so its error state and
    /// retry can be seen.
    #[cfg(debug_assertions)]
    pub fn demo_error(&mut self) {
        self.clear_tab(self.tab);
        self.loaded[self.tab.index()] = true;
        self.error[self.tab.index()] = Some(crate::tr!("nav-load-failed").to_owned());
        self.refresh_shown();
    }

    #[cfg(debug_assertions)]
    fn clear_tab(&mut self, tab: LibTab) {
        match tab {
            LibTab::Playlists => self.playlists.clear(),
            LibTab::Songs => self.songs.clear(),
            LibTab::Albums => self.albums.clear(),
            LibTab::Artists => self.artists.clear(),
            LibTab::Podcasts => self.podcasts.clear(),
            LibTab::History => self.history.clear(),
            LibTab::Uploads => self.uploads.clear(),
            LibTab::Downloads => self.downloads.clear(),
        }
        self.loading[tab.index()] = false;
        self.loaded[tab.index()] = true;
        self.error[tab.index()] = None;
        self.refresh_shown();
    }
}

/// The case-insensitive needle and haystack the local filter compares. YouTube's and the
/// account's own text are not folded beyond case: a diacritic is part of the title.
fn fold(text: &str) -> String {
    text.trim().to_lowercase()
}

/// The Library's fixed strings, through `tr!` like every other label the app shows. The
/// tab labels reuse the desktop's navigation ids; Downloads uses the settings one.
pub struct LibraryLabels {
    pub title: &'static str,
    pub tabs: [&'static str; LIB_TAB_COUNT],
    pub retry: &'static str,
    pub sign_in: &'static str,
    pub filter_hint: &'static str,
    pub clear: &'static str,
    pub no_matches: &'static str,
    pub menu: &'static str,
    /// Task 24: the Downloads tab's row actions and the Wi-Fi-only note.
    pub download_export: &'static str,
    pub download_delete: &'static str,
    pub download_cancel: &'static str,
    /// Task 25: the Uploads tab's "Upload music" button.
    pub upload: &'static str,
    pub debug_seed: &'static str,
    pub debug_empty: &'static str,
    pub debug_error: &'static str,
}

pub fn library_labels() -> LibraryLabels {
    LibraryLabels {
        title: crate::tr!("nav-library"),
        tabs: LibTab::ALL.map(LibTab::label),
        retry: crate::tr!("android-home-retry"),
        sign_in: crate::tr!("nav-library-sign-in"),
        filter_hint: crate::tr!("android-library-filter"),
        clear: crate::tr!("android-library-clear"),
        no_matches: crate::tr!("android-library-no-matches"),
        menu: crate::tr!("android-home-menu"),
        download_export: crate::tr!("android-downloads-export"),
        download_delete: crate::tr!("android-downloads-delete"),
        download_cancel: crate::tr!("android-downloads-cancel"),
        upload: crate::tr!("nav-upload-music"),
        debug_seed: crate::tr!("android-library-debug-seed"),
        debug_empty: crate::tr!("android-library-debug-empty"),
        debug_error: crate::tr!("android-library-debug-error"),
    }
}

/// Task 24: the status line under the Downloads tab after a delete.
pub fn download_deleted(title: &str) -> String {
    crate::tr!("android-downloads-deleted", title = title)
}

/// Task 24: a delete that found nothing to remove.
pub fn download_delete_failed(title: &str) -> String {
    crate::tr!("android-downloads-delete-failed", title = title)
}

/// Task 24: the export picker could not be opened.
pub fn download_export_failed() -> &'static str {
    crate::tr!("android-downloads-export-failed")
}

/// Task 24: the note shown where a download was asked for on a metered connection with
/// Wi-Fi only on.
pub fn download_wifi_note() -> &'static str {
    crate::tr!("android-downloads-wifi")
}

/// Task 25: the line under the Uploads tab once `Resp::Uploaded` says how the pick went:
/// everything up, some refused, or none — with the refused files named, as the desktop's
/// own upload report does.
pub fn upload_finished(done: usize, failed: &[String]) -> String {
    if failed.is_empty() {
        crate::tr!("status-upload-complete", count = done)
    } else if done == 0 {
        crate::tr!("status-upload-failed", details = failed.join(", "))
    } else {
        crate::tr!("status-upload-partial", count = done, details = failed.join(", "))
    }
}

/// Task 25: the file picker itself could not be opened (no activity took the intent).
pub fn upload_picker_failed() -> &'static str {
    crate::tr!("android-uploads-picker-failed")
}

/// The sort button's label: "Sort: Recent" and so on, assembled through Fluent so a
/// translation can place the order where its language puts it.
pub fn library_sort_label(sort: i32) -> String {
    let order = match sort {
        1 => LibSort::Title,
        2 => LibSort::TitleDesc,
        _ => LibSort::Recent,
    };
    crate::tr!("android-library-sort-current", order = order.label())
}

/// "3 of 12" while a filter is narrowing a tab.
pub fn library_filter_count(shown: usize, total: usize) -> String {
    crate::tr!("android-library-filter-count", shown = shown as i64, total = total as i64)
}

/// The `(PageRef, title)` a card of the shelf at `shelf`, item `item` opens, or `None`
/// when the shelf is a song list or the item is out of range. Shared by Home, Explore, the
/// mood pages and the artist's related shelves (task 15).
pub(crate) fn shelf_card_page(shelves: &[HomeShelfView], shelf: usize, item: usize) -> Option<(PageRef, String)> {
    let cards = match &shelves.get(shelf)?.section {
        HomeSection::Cards(cards) => cards,
        HomeSection::Songs(_) => return None,
    };
    let card = cards.get(item)?;
    Some((card.page.clone()?, card.title.clone()))
}

/// The `(PageRef, title)` a card of a flat card list opens.
pub(crate) fn card_page(cards: &[HomeCardView], item: usize) -> Option<(PageRef, String)> {
    let card = cards.get(item)?;
    Some((card.page.clone()?, card.title.clone()))
}

/// The album/playlist and artist pages' fixed strings, through `tr!` like every other
/// label the app shows. The section titles reuse the desktop's navigation ids so both
/// screens read the same; only the subscriber count is a new id.
pub struct DetailLabels {
    pub play: &'static str,
    pub shuffle: &'static str,
    pub save: &'static str,
    pub unsave: &'static str,
    pub subscribe: &'static str,
    pub subscribed: &'static str,
    pub retry: &'static str,
    pub menu: &'static str,
    pub empty: &'static str,
    pub top_songs: &'static str,
    pub albums: &'static str,
    pub from_library: &'static str,
    pub featured_on: &'static str,
    pub similar: &'static str,
    pub about: &'static str,
    pub load_failed: &'static str,
    /// Task 24: the album/playlist page's Download button.
    pub download: &'static str,
}

pub fn detail_labels() -> DetailLabels {
    DetailLabels {
        play: crate::tr!("ui-play"),
        shuffle: crate::tr!("ui-shuffle"),
        save: crate::tr!("ui-save-library"),
        unsave: crate::tr!("ui-remove-library"),
        subscribe: crate::tr!("ui-subscribe"),
        subscribed: crate::tr!("ui-subscribed"),
        retry: crate::tr!("android-home-retry"),
        menu: crate::tr!("android-home-menu"),
        empty: crate::tr!("android-home-empty"),
        top_songs: crate::tr!("nav-top-songs"),
        albums: crate::tr!("nav-albums-singles"),
        from_library: crate::tr!("nav-from-library"),
        featured_on: crate::tr!("nav-featured-on"),
        similar: crate::tr!("nav-similar-artists"),
        about: crate::tr!("settings-about"),
        load_failed: crate::tr!("nav-load-failed"),
        download: crate::tr!("android-downloads-download"),
    }
}

/// The player's fixed strings (task 20), through `tr!` like every other label the app
/// shows. The Now Playing overlay, the mini player and the queue sheet read them; the
/// shuffle and repeat lines describe the *action* and the *current mode* respectively,
/// so the component can pick by state without inventing text.
pub struct PlayerLabels {
    pub play: &'static str,
    pub pause: &'static str,
    pub next: &'static str,
    pub previous: &'static str,
    pub shuffle_on: &'static str,
    pub shuffle_off: &'static str,
    pub repeat_off: &'static str,
    pub repeat_all: &'static str,
    pub repeat_one: &'static str,
    pub open: &'static str,
    pub close: &'static str,
    pub queue: &'static str,
    pub seek: &'static str,
    pub move_up: &'static str,
    pub move_down: &'static str,
    /// Task 25: the Now Playing heart, its two states' accessible names.
    pub like: &'static str,
    pub unlike: &'static str,
}

pub fn player_labels() -> PlayerLabels {
    PlayerLabels {
        play: crate::tr!("ui-play"),
        pause: crate::tr!("ui-pause"),
        next: crate::tr!("ui-next"),
        previous: crate::tr!("player-previous-song"),
        shuffle_on: crate::tr!("player-shuffle-on"),
        shuffle_off: crate::tr!("player-shuffle-off"),
        repeat_off: crate::tr!("player-repeat-off"),
        repeat_all: crate::tr!("player-repeat-all"),
        repeat_one: crate::tr!("player-repeat-one"),
        open: crate::tr!("ui-open-now-playing"),
        close: crate::tr!("ui-close-now-playing"),
        queue: crate::tr!("ui-queue"),
        seek: crate::tr!("ui-seek"),
        move_up: crate::tr!("player-move-up"),
        move_down: crate::tr!("player-move-down"),
        like: crate::tr!("ui-like"),
        unlike: crate::tr!("ui-unlike"),
    }
}

// ------------------------------------------------------------------- Lyrics (task 21)

/// One word of a word/syllable-synced line, in the shape the karaoke delegate binds. The
/// timings are already the source's own (milliseconds into the song); the page only
/// compares them with the smoothed clock, so a frame needs no Rust work per word.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricWordView {
    pub text: String,
    /// The word's start, milliseconds into the song.
    pub start_ms: u64,
    /// The word's end, milliseconds into the song (`>= start`).
    pub end_ms: u64,
    /// Background vocals: drawn quieter than the lead, as the desktop does.
    pub bg: bool,
}

/// One line of the lyrics, in the shape the delegate binds.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricLineView {
    pub text: String,
    /// A translation shipped with the source, when there is one; empty otherwise.
    pub translation: String,
    /// A romanization shipped with the source, when there is one; empty otherwise.
    pub roman: String,
    pub start_ms: u64,
    pub end_ms: u64,
    /// A gap nobody sings over: the page draws the instrumental mark, not the text.
    pub instrumental: bool,
    /// The singer (`v1`, `v2`…) for multi-singer lyrics; empty for one voice.
    pub agent: String,
    /// The words, for word/syllable-synced lines; empty for line-synced and plain.
    pub words: Vec<LyricWordView>,
}

/// The lyrics screen's data, in the shape the `.slint` side binds. Built when the source
/// changes (once per track), never per frame: the clock and the active line are separate
/// ([`LyricsClockView`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricsView {
    /// The source's timing: `false` is plain (unsynced) and the page shows `plain`.
    pub synced: bool,
    pub word_synced: bool,
    /// "Lyrics source: Unison", already through `tr!`.
    pub source_label: String,
    /// "Word synced" / "Line synced" / "Not synced", already through `tr!`.
    pub sync_label: String,
    /// The words of an unsynced source, one per line.
    pub plain: String,
    pub lines: Vec<LyricLineView>,
}

/// The lyrics screen's live state: opening/loading, the smoothed clock and the line it is
/// on. Small enough to publish every frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricsClockView {
    pub open: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// The smoothed song position, milliseconds.
    pub position_ms: u64,
    /// The active line index, `-1` before the first line starts.
    pub active: i32,
    pub playing: bool,
}

/// The lyrics screen's fixed strings, through `tr!` like every other label the app shows.
pub struct LyricsLabels {
    pub empty: &'static str,
    pub loading: &'static str,
    pub unsynced: &'static str,
    pub fullscreen: &'static str,
    pub exit_fullscreen: &'static str,
    pub close: &'static str,
    /// The Now Playing button that opens the screen ("Lyrics").
    pub button: &'static str,
}

pub fn lyrics_labels() -> LyricsLabels {
    LyricsLabels {
        empty: crate::tr!("player-no-lyrics"),
        loading: crate::tr!("player-loading-lyrics"),
        unsynced: crate::tr!("player-lyrics-unsynced"),
        fullscreen: crate::tr!("player-full-screen"),
        exit_fullscreen: crate::tr!("player-exit-full-screen"),
        close: crate::tr!("ui-close-now-playing"),
        button: crate::tr!("settings-lyrics"),
    }
}

/// A song's lyrics chosen for this platform. The verified Better Lyrics source needs the
/// Cloudflare WebView (turnstile.rs, desktop only, plan 04), so the unverified sources —
/// Unison, LRCLib and YouTube Music's own plain text — are what answer here. The same
/// `choose` the desktop runs picks the first available in order, then the lines become
/// the view. Pure Rust, so the host suite drives it.
pub(crate) fn lyrics_view(video_id: &str, set: &LyricsSet) -> LyricsView {
    let order: Vec<(Provider, bool)> = Provider::ALL.iter().map(|p| (*p, true)).collect();
    let Some(provider) = crate::lyrics::choose(&order, &HashMap::new(), video_id, set) else {
        return LyricsView::default();
    };
    let Some(lyrics) = set.get(provider) else {
        return LyricsView::default();
    };
    let sync = provider.sync();
    LyricsView {
        synced: lyrics.sync != Sync::None,
        word_synced: lyrics.sync == Sync::Word,
        source_label: crate::tr!("player-lyrics-source-name", name = provider.name()),
        sync_label: match sync {
            crate::lyrics::SyncKind::Syllable => crate::tr!("player-sync-syllable"),
            crate::lyrics::SyncKind::Word => crate::tr!("player-sync-word"),
            crate::lyrics::SyncKind::Line => crate::tr!("player-sync-line"),
            crate::lyrics::SyncKind::Unsynced => crate::tr!("player-sync-none"),
        }
        .to_owned(),
        plain: crate::lyrics::plain_words(lyrics),
        lines: lyrics.lines.iter().map(line_view).collect(),
    }
}

fn line_view(line: &Line) -> LyricLineView {
    let rtl = crate::bidi::rtl_base(&line.text);
    let mut words: Vec<LyricWordView> = line
        .parts
        .iter()
        .map(|part| LyricWordView {
            text: crate::bidi::visual(&part.text).into_owned(),
            start_ms: part.start.max(0) as u64,
            end_ms: (part.start + part.dur).max(0) as u64,
            bg: part.bg,
        })
        .collect();
    // Right-to-left lines are laid out right to left: the words are handed over in display
    // order, each keeping its own timing, as `bidi.rs` orders the desktop's words.
    if rtl {
        words.reverse();
    }
    LyricLineView {
        text: crate::bidi::visual(&line.text).into_owned(),
        // Translations and romanizations ship with some sources; without a chosen language
        // on Android yet, the first shipped one is shown, or nothing (plain fallback).
        translation: line.translations.first().map(|(_, text)| text.clone()).unwrap_or_default(),
        roman: line.romanization.clone().unwrap_or_default(),
        start_ms: line.start.max(0) as u64,
        end_ms: line.end().max(0) as u64,
        instrumental: line.instrumental,
        agent: line.agent.clone().unwrap_or_default(),
        words,
    }
}

/// The last line whose start is at or before `t_ms`, or `-1` before the first. Instrumental
/// gaps are lines too, so "the line being sung" is `♪` through them.
fn active_line(lines: &[LyricLineView], t_ms: f64) -> i32 {
    let mut active = -1i32;
    for (index, line) in lines.iter().enumerate() {
        if line.start_ms as f64 <= t_ms {
            active = index as i32;
        } else {
            break;
        }
    }
    active
}

/// The lyrics clock: the audio position smoothed so it never steps backwards while
/// playing. The output device takes audio in blocks (~40 ms), so the raw position jumps;
/// without this the karaoke sweep steps once per block instead of flowing. The same idea
/// as the desktop's `lyric_prefs::Clock`.
#[derive(Default)]
struct LyricClock {
    shown_ms: f64,
    wall: f64,
    playing: bool,
}

impl LyricClock {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Eases the shown position toward the engine's, never backwards while playing. `now` is
    /// a monotonic seconds clock; the song clock runs at 1×.
    fn tick(&mut self, pos_ms: f64, playing: bool, now: f64) -> f64 {
        if !playing || !self.playing || self.wall == 0.0 {
            self.shown_ms = pos_ms;
        } else {
            let dt = (now - self.wall).max(0.0);
            let predicted = self.shown_ms + dt * 1000.0;
            let err = pos_ms - predicted;
            if err.abs() > 250.0 {
                // A seek or a stall: snap rather than glide.
                self.shown_ms = pos_ms;
            } else {
                self.shown_ms = (predicted + err * (dt * 6.0).min(1.0)).max(self.shown_ms);
            }
        }
        self.wall = now;
        self.playing = playing;
        self.shown_ms
    }
}

/// The Android lyrics state (task 21): the chosen source, the lines, the smoothed clock
/// and the line the clock is on. Pure Rust — no Slint, no JNI and no network — so the host
/// suite drives the clock and the active-line search (02 §12). The controller sends the
/// `Req::Lyrics` and receives `Resp::Lyrics`.
pub struct LyricsState {
    /// Whether the panel wants lyrics (opening asks for the current track's).
    open: bool,
    /// The track id a request is in flight for.
    requested: Option<String>,
    /// The track id whose lines are on screen.
    shown: Option<String>,
    view: LyricsView,
    /// Bumped when the lines (not the clock) change: the cdylib rebuilds the model only
    /// then, never every frame.
    generation: u64,
    clock: LyricClock,
    position_ms: u64,
    active: i32,
    playing: bool,
    error: Option<String>,
    loading: bool,
}

impl LyricsState {
    pub fn new() -> Self {
        Self {
            open: false,
            requested: None,
            shown: None,
            view: LyricsView::default(),
            generation: 0,
            clock: LyricClock::default(),
            position_ms: 0,
            active: -1,
            playing: false,
            error: None,
            loading: false,
        }
    }

    pub fn open(&self) -> bool {
        self.open
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn view(&self) -> LyricsView {
        self.view.clone()
    }

    pub fn clock_view(&self) -> LyricsClockView {
        LyricsClockView {
            open: self.open,
            loading: self.loading,
            error: self.error.clone(),
            position_ms: self.position_ms,
            active: self.active,
            playing: self.playing,
        }
    }

    /// The panel opened or closed. Opening asks for the current track when it is not
    /// already loaded or loading; closing keeps the lines, so reopening the same song is
    /// instant.
    pub fn set_open(&mut self, open: bool, track: Option<&Track>) -> Option<Track> {
        self.open = open;
        if !open {
            return None;
        }
        self.ensure(track)
    }

    /// Asks for the track's lyrics when neither they nor a request for them are already
    /// here. A new song clears the previous lines at once (they belong to it), so the
    /// screen never shows one song's words under another.
    pub fn ensure(&mut self, track: Option<&Track>) -> Option<Track> {
        let Some(track) = track else {
            if self.shown.take().is_some() || self.requested.take().is_some() {
                self.clear();
            }
            return None;
        };
        if self.shown.as_deref() == Some(track.id.as_str()) || self.requested.as_deref() == Some(track.id.as_str()) {
            return None;
        }
        self.requested = Some(track.id.clone());
        self.shown = None;
        self.view = LyricsView::default();
        self.loading = true;
        self.error = None;
        self.clock.reset();
        self.active = -1;
        self.generation += 1;
        Some(track.clone())
    }

    /// The answered lyrics. An answer for a track the user has moved on from is dropped.
    pub fn on_lyrics(&mut self, video_id: &str, set: &LyricsSet) -> bool {
        if self.requested.as_deref() != Some(video_id) {
            return false;
        }
        self.requested = None;
        self.shown = Some(video_id.to_owned());
        self.loading = false;
        self.error = None;
        self.view = lyrics_view(video_id, set);
        self.active = -1;
        self.clock.reset();
        self.generation += 1;
        true
    }

    /// A lyrics request failed. It stays a readable state (the page names it) rather than
    /// a crash; the previous source is gone, so the page offers the empty state after it.
    pub fn on_error(&mut self, message: &str) -> bool {
        if self.requested.is_none() {
            return false;
        }
        self.requested = None;
        self.loading = false;
        self.error = Some(message.to_owned());
        true
    }

    /// Every frame while open: smooth the clock and find the active line. Returns whether
    /// the active line changed (the page re-centres then, and only then).
    pub fn tick(&mut self, position_ms: u64, playing: bool, now: f64) -> bool {
        if !self.open {
            return false;
        }
        let smoothed = self.clock.tick(position_ms as f64, playing, now).max(0.0);
        self.position_ms = smoothed as u64;
        self.playing = playing;
        let active = active_line(&self.view.lines, smoothed);
        if active != self.active {
            self.active = active;
            return true;
        }
        false
    }

    fn clear(&mut self) {
        self.shown = None;
        self.requested = None;
        self.view = LyricsView::default();
        self.loading = false;
        self.error = None;
        self.active = -1;
        self.position_ms = 0;
        self.generation += 1;
    }
}

impl Default for LyricsState {
    fn default() -> Self {
        Self::new()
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
    /// Task 14: the Search tab and its debounced suggestions.
    search: RefCell<SearchState>,
    /// Task 15: the album/playlist page and the artist page, each kept across a pop so
    /// returning does not refetch and keeps the list position.
    collection: RefCell<CollectionState>,
    artist: RefCell<ArtistState>,
    /// Task 16: the Library's eight tabs, their local filter and sort, and their states.
    library: RefCell<LibraryState>,
    /// Whether an account is signed in: the collection's Save and the artist's Subscribe
    /// only exist then, as on the desktop. Fed by `Resp::LoggedIn`.
    logged_in: Cell<bool>,
    /// Task 19: the play queue and the state around it (repeat, shuffle, what plays next,
    /// the session restored across launches). It returns `Req`s; the controller sends them.
    playback: RefCell<Playback>,
    /// Task 21: the lyrics panel, its chosen source, the smoothed clock and the active
    /// line.
    lyrics: RefCell<LyricsState>,
    /// Task 24: the runs of albums and playlists being downloaded, for the Downloads tab.
    downloads: RefCell<Downloads>,
    /// Task 25: the Now Playing heart — the account's rating for the song on screen and
    /// the like sent from the phone (instant locally, confirmed by the account).
    likes: RefCell<crate::android_ratings::Likes>,
    /// Task 25: the line under the Uploads tab after a pick went up ("Upload complete
    /// (2)…"), cleared when the picker opens again. Empty when there is nothing to say.
    upload_status: RefCell<String>,
    /// The audio engine, so a play can install its generation (`wanted_gen`/`staged_gen`)
    /// and the controls can pause and resume. The engine itself is the task 06 one.
    audio: AudioHandle,
    /// The engine's events (`Finished`, `PrepareNext`, `GaplessAdvanced`…), drained with the
    /// backend's answers so the queue advances when a song ends without any UI polling.
    audio_events: Receiver<AudioEvent>,
    /// The clock the suggestion debounce counts on. A plain `Instant` at the boundary
    /// keeps the state itself testable with an explicit `now` (see [`SearchState`]).
    started: std::time::Instant,
    changed: Cell<bool>,
    /// Task 22: a pause caused by audio focus is resumed on gain; a pause the user asked
    /// for is not. Set only when the focus loss actually paused the engine.
    focus_resume: Cell<bool>,
    /// Task 22: the app volume saved when focus asked to duck (0..1), so gain restores
    /// exactly what the user had.
    ducked_volume: Cell<Option<f32>>,
}

impl Controller {
    // `Backend` and `Resp` live in the crate's private `backend` module; the cdylib
    // passes the values it gets from `platform::start_backend` without naming them.
    // Their effective visibility is crate-wide, so the public constructor needs this.
    #[allow(private_interfaces)]
    pub fn new(backend: Backend, responses: Receiver<Resp>, audio: AudioHandle, audio_events: Receiver<AudioEvent>) -> Self {
        // A saved session is loaded by the API before the controller exists (as on the
        // desktop, `ui::App::new`), and `Resp::LoggedIn` is only sent when the user signs
        // in or out. Starting from the backend's answer keeps a relaunch signed in
        // instead of painting "Not signed in" over a live account (task 23b).
        let signed_in = backend.is_logged_in();
        let mut search = SearchState::new();
        search.on_logged_in(signed_in);
        let mut library = LibraryState::new();
        library.on_logged_in(signed_in);
        let controller = Self {
            backend,
            responses,
            feed: RefCell::new(HomeFeed::loading()),
            list: RefCell::new(Vec::new()),
            list_title: RefCell::new(String::new()),
            explore: RefCell::new(ExploreState::default()),
            mood: RefCell::new(MoodState::default()),
            search: RefCell::new(search),
            collection: RefCell::new(CollectionState::default()),
            artist: RefCell::new(ArtistState::default()),
            library: RefCell::new(library),
            logged_in: Cell::new(signed_in),
            playback: RefCell::new(Playback::new()),
            lyrics: RefCell::new(LyricsState::new()),
            downloads: RefCell::new(Downloads::new()),
            likes: RefCell::new(crate::android_ratings::Likes::new()),
            upload_status: RefCell::new(String::new()),
            audio,
            audio_events,
            started: std::time::Instant::now(),
            changed: Cell::new(false),
            focus_resume: Cell::new(false),
            ducked_volume: Cell::new(None),
        };
        // Task 19: the queue the last run left comes back, paused at its place, before the
        // first frame draws it (a killed app opens on the same song). Read from filesDir,
        // where task 17's settings live; a queue is not a secret, so it is not vaulted.
        controller.restore_session();
        controller.request_home();
        controller
    }

    /// Reads the saved queue from `filesDir/queue.json` into the playback state. A missing
    /// file is a first run; a broken one starts empty rather than failing startup. The
    /// restored song is left paused where it was (`resume_at`), with the engine's duration
    /// and position set so the UI would read them without opening a stream.
    fn restore_session(&self) {
        let path = self.backend.data_dir().join(crate::android_playback::FILE);
        match std::fs::read_to_string(&path) {
            Ok(json) => {
                if self.playback.borrow_mut().restore(&json) {
                    self.install_restored_state();
                    let view = self.playback.borrow().view(self.position_ms());
                    log::info!("playback: restored the last queue ({} songs, index {}, shuffled {})", view.len, view.index, view.shuffled);
                } else {
                    log::warn!("playback: {} could not be read back; starting with no queue", path.display());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log::warn!("playback: couldn't read {}: {e}", path.display()),
        }
    }

    /// After a restore, the engine's atomics describe the waiting song, so the UI reads the
    /// right length and position without a play.
    fn install_restored_state(&self) {
        let playback = self.playback.borrow();
        let duration_ms = playback.playing_track().and_then(|t| t.duration).map_or(0, |d| d as u64 * 1000);
        let position_ms = playback.resume_at().map_or(0, |at| at.as_millis() as u64);
        self.audio.status.duration_ms.store(duration_ms, std::sync::atomic::Ordering::Relaxed);
        self.audio.status.position_ms.store(position_ms, std::sync::atomic::Ordering::Relaxed);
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

    // ------------------------------------------------------- task 15: pages

    /// Opens an album or playlist page. The caller pushes the shell page; the request is
    /// sent here unless the same collection is already loaded (then its list position is
    /// kept). `Album` uses `Req::Album`; a playlist streams, so its first page shows at
    /// once and the rest arrive as `CollectionMore`.
    pub fn open_collection(&self, target: &PageRef) {
        let send = self.collection.borrow_mut().begin(target);
        if send {
            let load = self.collection.borrow().load();
            let req = match target {
                PageRef::Album(id) => Req::Album { id: id.clone(), load },
                PageRef::Playlist(id) => Req::Playlist { id: id.clone(), load, stream: true },
                PageRef::Artist(_) => return,
            };
            self.backend.request(req);
        }
        self.changed.set(true);
    }

    /// The retry button on a failed album/playlist page: asks for it again.
    pub fn retry_collection(&self) {
        let target = self.collection.borrow().key.clone();
        if let Some(target) = target {
            self.open_collection(&target);
        }
    }

    /// Opens an artist page. The caller pushes the shell page; the request is sent here
    /// unless the same artist is already loaded.
    pub fn open_artist(&self, id: &str, name: &str) {
        if self.artist.borrow_mut().begin(id, name) {
            self.backend.request(Req::Artist(id.to_owned()));
        }
        self.changed.set(true);
    }

    /// The retry button on a failed artist page.
    pub fn retry_artist(&self) {
        let key = self.artist.borrow().key.clone();
        if let Some(id) = key {
            let name = self.artist.borrow().view.name.clone();
            self.open_artist(&id, &name);
        }
    }

    /// The Play button of the album/playlist page on screen: asks the backend for the
    /// collection's songs. The `Resp::PlayQueue` that answers builds the queue and starts it
    /// (task 19), shuffled or not.
    pub fn play_open(&self) {
        if let Some(target) = self.collection.borrow().key.clone() {
            self.request_play(&target, false);
        }
    }

    /// The Shuffle button: the same play request, remembering that the order asked for was
    /// the shuffled one. The order itself is the queue's (task 19).
    pub fn shuffle_open(&self) {
        if let Some(target) = self.collection.borrow().key.clone() {
            log::info!("playback: shuffle asked for {}", target.id());
            self.request_play(&target, true);
        }
    }

    /// The Play button of the artist page on screen: their top songs as a play queue.
    pub fn play_open_artist(&self) {
        if let Some(id) = self.artist.borrow().key.clone() {
            self.request_play(&PageRef::Artist(id), false);
        }
    }

    /// The artist page's Shuffle button (see [`Controller::shuffle_open`]).
    pub fn shuffle_open_artist(&self) {
        if let Some(id) = self.artist.borrow().key.clone() {
            log::info!("playback: shuffle asked for artist {id}");
            self.request_play(&PageRef::Artist(id), true);
        }
    }

    /// Asks the backend for a collection's or artist's songs, and tells the playback state
    /// what was asked for so its answer (a `Resp::PlayQueue`) starts the queue.
    fn request_play(&self, target: &PageRef, shuffled: bool) {
        let target = match target {
            PageRef::Album(id) => Target::Album(id.clone()),
            PageRef::Playlist(id) => Target::Playlist(id.clone()),
            PageRef::Artist(id) => Target::Artist(id.clone()),
        };
        self.playback.borrow_mut().begin(target.clone(), shuffled);
        self.backend.request(Req::PlayCollection { target });
        self.changed.set(true);
    }

    // ------------------------------------------------------- task 19: the queue controls

    /// The next song. Instant when the song after the current one was prefetched; at the end
    /// of the queue with autoplay on, radio's songs continue.
    pub fn play_next(&self) {
        let reqs = self.playback.borrow_mut().next_track();
        self.run(reqs);
    }

    /// The song before the current one.
    pub fn play_prev(&self) {
        let reqs = self.playback.borrow_mut().prev();
        self.run(reqs);
    }

    /// The Shuffle button of now playing (tasks 20-22 call this): on, or off putting the
    /// songs back in the order they had.
    pub fn toggle_shuffle(&self) {
        let reqs = self.playback.borrow_mut().toggle_shuffle();
        self.run(reqs);
    }

    /// The Repeat button: Off -> All -> One -> Off.
    pub fn toggle_repeat(&self) {
        let repeat = self.playback.borrow_mut().cycle_repeat();
        log::info!("playback: repeat is now {repeat:?}");
        self.persist_session();
        self.changed.set(true);
    }

    /// Play/pause from the mini player (tasks 20-22). A restored, not-yet-loaded song starts
    /// from where it was saved; a loaded one resumes where the engine paused.
    pub fn toggle_play(&self) {
        use crate::audio::AudioCmd;
        if self.audio.status.playing.load(std::sync::atomic::Ordering::Relaxed) {
            self.audio.send(AudioCmd::Pause);
            return;
        }
        let reqs = self.playback.borrow_mut().resume();
        if reqs.is_empty() {
            self.audio.send(AudioCmd::Resume);
        } else {
            self.run(reqs);
        }
    }

    /// The settings the queue depends on (task 17's file): autoplay's radio, gapless handoff
    /// and hidden explicit songs. Applied at startup and on every toggle.
    pub fn set_playback_settings(&self, autoplay: bool, gapless: bool, hide_explicit: bool) {
        self.playback.borrow_mut().set_settings(autoplay, gapless, hide_explicit);
        self.audio.set_gapless(gapless);
        self.changed.set(true);
    }

    /// The Quality setting (task 17's `high_quality_audio`, task 24 wires it): the resolver
    /// asks for the higher stream when the account allows it. Applied at startup and on the
    /// toggle, like the desktop's Settings › Playback switch.
    pub fn set_high_quality(&self, on: bool) {
        self.backend.set_high_quality(on);
    }

    /// The song playing and the queue's shape, for the now-playing and mini-player surfaces
    /// (task 20 binds it). The position is read live off the engine, and whether it is
    /// playing comes from the audio status (`Playback` does not own the device).
    pub fn playback(&self) -> PlaybackView {
        let mut view = self.playback.borrow().view(self.position_ms());
        view.playing = self.audio.status.playing.load(std::sync::atomic::Ordering::Relaxed);
        // The engine reports the decoded length once it has one; prefer it so the seek bar
        // and the time labels match the media, and fall back to the track's metadata
        // before a stream is open.
        let duration = self.duration_ms();
        if duration > 0 {
            view.duration_ms = duration;
        }
        // Task 25: the heart reads as the account has it for the song on screen; it
        // exists only signed in with a song to like.
        let (liked, can_like) = self.likes.borrow().view(&view.track_id, self.logged_in.get());
        view.liked = liked;
        view.can_like = can_like;
        view
    }

    // -------------------------------------------------------- task 20: now playing

    /// The queue sheet's songs (task 20): every song, the one playing marked.
    pub fn queue(&self) -> Vec<QueueItemView> {
        self.playback.borrow().queue_items()
    }

    /// The queue sheet's drag: the song moved, the one playing still playing. The prefetch
    /// follows the new next song and the new order is saved, so a kill keeps it.
    pub fn move_queue(&self, from: i32, to: i32) {
        if from < 0 || to < 0 {
            return;
        }
        let reqs = self.playback.borrow_mut().move_to(from as usize, to as usize);
        self.run(reqs);
    }

    /// The queue sheet's tap: play the song at `index`.
    pub fn play_queue_item(&self, index: i32) {
        if index < 0 {
            return;
        }
        let reqs = self.playback.borrow_mut().jump_to(index as usize);
        self.run(reqs);
    }

    /// The Now Playing seek slider moved: seek to `ratio` (0..1) of the song. The engine
    /// reports the new position; nothing is stored here. The denominator is the one the
    /// slider was drawn with (`playback().duration_ms`), so the mapping is exact.
    pub fn seek_ratio(&self, ratio: f64) {
        let duration = self.playback().duration_ms;
        if duration == 0 {
            return;
        }
        let at = (ratio.clamp(0.0, 1.0) * duration as f64) as u64;
        use crate::audio::AudioCmd;
        self.audio.send(AudioCmd::Seek(std::time::Duration::from_millis(at)));
    }

    // ------------------------------------------------------------ task 21: lyrics

    /// The lyrics panel opened (true) or closed (false). Opening asks for the current
    /// track's lyrics once; closing keeps them, so reopening the same song is instant.
    pub fn set_lyrics_open(&self, open: bool) {
        let current = self.playback.borrow().playing_track().cloned();
        let request = self.lyrics.borrow_mut().set_open(open, current.as_ref());
        if let Some(track) = request {
            self.backend.request(Req::Lyrics(track));
        }
        self.changed.set(true);
    }

    /// Whether the lyrics panel is open (the cdylib keeps the panel and the frame rate in
    /// step with it).
    pub fn lyrics_open(&self) -> bool {
        self.lyrics.borrow().open()
    }

    /// The lyrics data (the model). Rebuilt only when the source changes.
    pub fn lyrics(&self) -> LyricsView {
        self.lyrics.borrow().view()
    }

    /// The lyrics clock and active line, small enough to publish every frame.
    pub fn lyrics_clock(&self) -> LyricsClockView {
        self.lyrics.borrow().clock_view()
    }

    /// The generation of the lyrics model; the cdylib rebuilds the Slint model only when
    /// it changes, never every frame.
    pub fn lyrics_generation(&self) -> u64 {
        self.lyrics.borrow().generation()
    }

    /// A lyric line tapped: seek to its start time.
    pub fn seek_to_ms(&self, ms: u64) {
        use crate::audio::AudioCmd;
        self.audio.send(AudioCmd::Seek(std::time::Duration::from_millis(ms)));
    }

    // ------------------------------------------------------ task 22: the media session

    /// Whether the engine is playing; the media commands and the focus handling share it.
    fn playing(&self) -> bool {
        self.audio.status.playing.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Runs what Kotlin's notification, lock screen, headset and Bluetooth controls queued
    /// since the last frame. The queue is the only thread hop: the JNI entry points may run
    /// on any thread, this runs on the UI thread like every other controller call (02 §4).
    fn apply_media_commands(&self) -> bool {
        use crate::android_media::Command;
        use crate::audio::AudioCmd;

        let commands = crate::android_media::take_commands();
        if commands.is_empty() {
            return false;
        }
        for command in commands {
            match command {
                Command::Play => {
                    // A restored queue comes back paused; Play starts it where it was.
                    self.focus_resume.set(false);
                    let has_track = self.playback.borrow().playing_track().is_some();
                    if !self.playing() && has_track {
                        self.toggle_play();
                    }
                }
                Command::Pause => {
                    self.focus_resume.set(false);
                    // A duck lowers the whole app; pausing from the notification must not
                    // leave it quiet when a later play asks for focus again (02 §7).
                    self.restore_ducked_volume();
                    if self.playing() {
                        self.audio.send(AudioCmd::Pause);
                    }
                }
                Command::Next => self.play_next(),
                Command::Previous => self.play_prev(),
                Command::Seek(ms) => self.seek_to_ms(ms),
                Command::SetVolume(volume) => self.audio.set_volume(volume.clamp(0.0, 1.0)),
                Command::Focus(focus) => self.on_audio_focus(focus),
                Command::ActivityResumed => log::debug!("media: the Activity is visible again"),
                Command::ActivitySuspended => log::debug!("media: the Activity went away; the service keeps playing"),
            }
        }
        true
    }

    /// Audio focus (02 §7): loss pauses and forgets; a transient loss pauses but a gain
    /// resumes; a duck lowers the app's own volume and a gain restores it.
    fn on_audio_focus(&self, focus: crate::android_media::Focus) {
        use crate::android_media::Focus;
        use crate::audio::AudioCmd;

        match focus {
            Focus::Loss => {
                self.focus_resume.set(false);
                self.restore_ducked_volume();
                if self.playing() {
                    self.audio.send(AudioCmd::Pause);
                }
            }
            Focus::Transient => {
                if self.playing() {
                    self.focus_resume.set(true);
                    self.audio.send(AudioCmd::Pause);
                }
            }
            Focus::Duck => {
                if self.ducked_volume.get().is_none() && self.playing() {
                    let volume = self.audio.volume();
                    self.ducked_volume.set(Some(volume));
                    self.audio.set_volume(volume * 0.2);
                }
            }
            Focus::Gain => {
                self.restore_ducked_volume();
                if self.focus_resume.replace(false) && !self.playing() {
                    self.toggle_play();
                }
            }
        }
        self.changed.set(true);
    }

    fn restore_ducked_volume(&self) {
        if let Some(volume) = self.ducked_volume.take() {
            self.audio.set_volume(volume);
        }
    }

    /// Sends the requests one playback operation returned, installing each play's generation
    /// as the engine's `wanted_gen` (and a staged track's as `staged_gen`) before it goes
    /// out, exactly as the desktop does, then saves the session so killing the app from
    /// recents keeps the queue.
    fn run(&self, reqs: Vec<Req>) {
        for req in reqs {
            match &req {
                Req::Play { generation, .. } => self.audio.status.wanted_gen.store(*generation, std::sync::atomic::Ordering::Relaxed),
                Req::StageNext { generation, .. } => self.audio.status.staged_gen.store(*generation, std::sync::atomic::Ordering::Release),
                _ => {}
            }
            self.backend.request(req);
        }
        self.persist_session();
        self.changed.set(true);
    }

    /// Writes the queue to `filesDir/queue.json` atomically (a temp file, then a rename), so
    /// a kill mid-write leaves the previous session rather than a truncated one.
    fn persist_session(&self) {
        let json = {
            let playback = self.playback.borrow();
            playback.session_json(self.position_ms(), self.duration_ms())
        };
        let Some(json) = json else { return };
        let path = self.backend.data_dir().join(crate::android_playback::FILE);
        let tmp = path.with_extension("json.tmp");
        let write = std::fs::write(&tmp, json.as_bytes()).and_then(|()| std::fs::rename(&tmp, &path));
        if let Err(e) = write {
            log::warn!("playback: couldn't save the queue to {}: {e}", path.display());
        }
    }

    /// The engine's position, in milliseconds.
    fn position_ms(&self) -> u64 {
        self.audio.status.position().as_millis() as u64
    }

    /// The engine's duration, in milliseconds.
    fn duration_ms(&self) -> u64 {
        self.audio.status.duration_ms.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Task 19's on-device proof, debug builds only (the marker idea of tasks 04-23):
    /// `adb shell run-as io.bestrs touch files/queue-self-check` then relaunch. The marker
    /// stays for the two launches the proof needs and is removed when it is done:
    /// - First launch with no queue: plants a 30-song shuffled queue and saves it (the
    ///   marker is left in place).
    /// - Next launch, after the kill: the queue has been restored (by [`Self::new`]); this
    ///   walks it to the end with `next`, logging that every song played once and none
    ///   repeated before the queue ran out, then removes the marker.
    ///
    /// Start from a clear install (no saved queue) so the first launch has nothing to
    /// restore. Release builds never compile it.
    #[cfg(debug_assertions)]
    pub fn debug_queue_probe(&self) {
        let marker = self.backend.data_dir().join("queue-self-check");
        if !marker.exists() {
            return;
        }
        // A queue is already loaded only when [`Self::new`] read the saved session back on
        // this launch — the second half of the proof.
        let restored = {
            let mut playback = self.playback.borrow_mut();
            if playback.playing_track().is_none() {
                // Launch 1: plant a synthetic queue (no network: the ids are not real songs)
                // and save it. The Play requests are dropped, not sent. The marker stays, so
                // the relaunch runs the second half.
                let target = Target::Playlist("self-check".into());
                let tracks: Vec<Track> = (0..30)
                    .map(|i| Track { id: format!("self-check-{i}"), title: format!("Self check {i}"), duration: Some(200), ..Default::default() })
                    .collect();
                playback.begin(target.clone(), true);
                let _ = playback.on_play_queue(&target, tracks);
                let view = playback.view(0);
                log::info!("queue self-check: planted a {}-song shuffled queue at index {}; kill the app (swipe from recents, or `am force-stop io.bestrs`) and relaunch to see it restored", view.len, view.index);
                false
            } else {
                true
            }
        };
        if !restored {
            self.persist_session();
            return;
        }
        // Launch 2: the queue came back. Walk it with `next` and count what played, then
        // retire the marker so later launches run nothing.
        let _ = std::fs::remove_file(&marker);
        let mut playback = self.playback.borrow_mut();
        let view = playback.view(0);
        log::info!("queue self-check: restored the last queue ({} songs, index {}, shuffled {}) - the queue survived the kill", view.len, view.index, view.shuffled);
        let mut heard: Vec<String> = Vec::new();
        if let Some(t) = playback.playing_track() {
            heard.push(t.id.clone());
        }
        loop {
            let reqs = playback.next_track();
            if !reqs.iter().any(|r| matches!(r, Req::Play { .. })) {
                break;
            }
            if let Some(t) = playback.playing_track() {
                heard.push(t.id.clone());
            }
        }
        let distinct: std::collections::HashSet<&String> = heard.iter().collect();
        log::info!(
            "queue self-check: next walked {} songs, {} distinct, before the queue ran out - shuffle does not repeat until exhausted: {}",
            heard.len(),
            distinct.len(),
            heard.len() == distinct.len()
        );
    }

    /// The Save/Remove button of the collection on screen: toggles it in the account
    /// library, shown at once and confirmed when the backend answers.
    pub fn toggle_save(&self) {
        let (save_id, saved) = {
            let view = self.collection.borrow();
            (view.view.save_id.clone(), view.view.saved)
        };
        let Some(id) = save_id else { return };
        self.collection.borrow_mut().view.saved = !saved;
        self.backend.request(Req::SaveCollection { id, save: !saved });
        self.changed.set(true);
    }

    /// The Subscribe/Unsubscribe button of the artist on screen.
    pub fn toggle_subscribe(&self) {
        let (channel_id, subscribed) = {
            let view = self.artist.borrow();
            (view.view.channel_id.clone(), view.view.subscribed)
        };
        let Some(channel_id) = channel_id else { return };
        self.artist.borrow_mut().view.subscribed = !subscribed;
        self.backend.request(Req::Subscribe { channel_id, on: !subscribed });
        self.changed.set(true);
    }

    /// The Now Playing heart tapped (task 25): the state flips at once, so the next frame
    /// already shows it ("reflected instantly"), and the like goes to the account to be
    /// confirmed there ("persists"). Signed out the button does not exist, and with no
    /// song there is nothing to like.
    pub fn toggle_like(&self) {
        let id = match self.playback.borrow().playing_track() {
            Some(track) => crate::android_ratings::rating_id(track),
            None => return,
        };
        let ask = self.likes.borrow_mut().toggle(&id, self.logged_in.get());
        if let Some(req) = ask {
            let liked = self.likes.borrow().view(&id, true).0;
            log::info!("ratings: {} {id}", if liked { "liking" } else { "unliking" });
            self.backend.request(req);
        }
        self.changed.set(true);
    }

    /// Stores the list's scroll offset so a pop and return keeps the position.
    pub fn set_collection_scroll(&self, y: f64) {
        self.collection.borrow_mut().set_scroll(y);
    }

    /// The artist page's scroll offset, the same way.
    pub fn set_artist_scroll(&self, y: f64) {
        self.artist.borrow_mut().set_scroll(y);
    }

    // ------------------------------------------------------- task 16: the Library

    /// The Library tab was shown. The tab it last had opens; a first visit asks for its
    /// data (when signed in). Downloads are read from this phone, so they need no account
    /// and no request.
    pub fn ensure_library(&self) {
        let tab = self.library.borrow().tab();
        let downloads = if tab == LibTab::Downloads { crate::downloads::all() } else { Vec::new() };
        let request = self.library.borrow_mut().open(tab, &downloads);
        if let Some(request) = request {
            self.send_library(request);
        }
        self.changed.set(true);
    }

    /// A Library tab chip was tapped: switch to it and ask for what it needs. Tapping the
    /// tab already on screen refreshes it, as the desktop does.
    pub fn select_library_tab(&self, index: usize) {
        let Some(tab) = LibTab::ALL.get(index).copied() else { return };
        let downloads = if tab == LibTab::Downloads { crate::downloads::all() } else { Vec::new() };
        let request = self.library.borrow_mut().select(tab, &downloads);
        if let Some(request) = request {
            self.send_library(request);
        }
        self.changed.set(true);
    }

    /// The filter box changed: the local list is narrowed at once. No request leaves the
    /// page, which is what makes it instant.
    pub fn set_library_filter(&self, text: &str) {
        self.library.borrow_mut().set_filter(text);
        self.changed.set(true);
    }

    /// The sort button: Recent -> A–Z -> Z–A, re-ordering the current tab locally.
    pub fn cycle_library_sort(&self) {
        self.library.borrow_mut().cycle_sort();
        self.changed.set(true);
    }

    /// The retry button of a failed Library tab.
    pub fn retry_library(&self) {
        let tab = self.library.borrow().tab();
        let downloads = if tab == LibTab::Downloads { crate::downloads::all() } else { Vec::new() };
        let request = self.library.borrow_mut().retry(&downloads);
        if let Some(request) = request {
            self.send_library(request);
        }
        self.changed.set(true);
    }

    /// The `(PageRef, title)` a card of the Library grid opens.
    pub fn library_card_page(&self, item: usize) -> Option<(PageRef, String)> {
        self.library.borrow().card_page(item)
    }

    pub fn library(&self) -> LibraryView {
        self.library.borrow().view()
    }

    /// Task 25: the line under the Uploads tab once a pick went up. Empty until there is
    /// something to say; the cdylib writes it into the `Library` global with the rest of
    /// the page (02 §2: Slint only ever reads).
    pub fn upload_status(&self) -> String {
        self.upload_status.borrow().clone()
    }

    /// The picker is opening: the previous pick's line is not about this one.
    pub fn clear_upload_status(&self) {
        self.upload_status.borrow_mut().clear();
        self.changed.set(true);
    }

    // ------------------------------------------------------- task 24: downloads

    /// The runs on their way, for the Downloads tab's progress cards.
    pub fn download_runs(&self) -> Vec<crate::android_downloads::RunView> {
        self.downloads.borrow().runs().to_vec()
    }

    /// Whether this album's or playlist's own download is on its way (its button state).
    pub fn download_active_for(&self, key: &str) -> bool {
        self.downloads.borrow().active_for(key)
    }

    /// Whether the collection page on screen is the one whose download is running, so its
    /// Download button reads as in progress.
    pub fn collection_download_active(&self) -> bool {
        let key = self.collection.borrow().key.clone();
        key.is_some_and(|k| self.downloads.borrow().active_for(k.id()))
    }

    /// The Download button of the album/playlist page: the backend fetches the collection
    /// and queues its songs (`tracks: None`). Confirmed: the tap is the confirmation, so a
    /// large list is not asked about again (a mobile confirm dialog is not in v1). The
    /// Wi-Fi-only gate is checked by the caller (`downloads::wifi_blocked`) before this is
    /// reached, so it only ever sends.
    pub fn download_open(&self) -> bool {
        let (key, title) = {
            let c = self.collection.borrow();
            match c.key.clone() {
                Some(k) => (k, c.view.title.clone()),
                None => return false,
            }
        };
        if self.downloads.borrow().active_for(key.id()) {
            return true;
        }
        let target = match &key {
            PageRef::Album(id) => Target::Album(id.clone()),
            PageRef::Playlist(id) => Target::Playlist(id.clone()),
            // The backend queues albums and playlists; an artist is not a download unit.
            PageRef::Artist(_) => return false,
        };
        self.backend.request(Req::DownloadMany { target: Some(target), title, tracks: None, confirmed: true });
        self.changed.set(true);
        true
    }

    /// The cancel button of a run on the Downloads tab.
    pub fn cancel_download(&self, key: &str) {
        self.backend.cancel_downloads(key);
        self.changed.set(true);
    }

    /// A Downloads tab row was tapped: play the downloaded songs from it. The list is read
    /// from the files (newest first); a song removed since the row was drawn is a no-op.
    pub fn play_download(&self, index: usize) {
        let Some(row) = self.library.borrow().shown_row(index) else { return };
        let tracks = crate::downloads::all();
        let Some(start) = tracks.iter().position(|t| t.id == row.id) else { return };
        let reqs = self.playback.borrow_mut().play_tracks(tracks, start);
        self.run(reqs);
    }

    /// The delete button of a Downloads row: the file, its lyrics and its index entry go,
    /// then the list is re-read. Returns the row's title and whether something was removed,
    /// for the status line.
    pub fn delete_download(&self, index: usize) -> Option<(String, bool)> {
        let row = self.library.borrow().shown_row(index)?;
        let removed = crate::downloads::remove(&row.id);
        if removed {
            self.refresh_downloads();
            self.changed.set(true);
        }
        Some((row.title, removed))
    }

    /// Whether the Library's Downloads tab is the one on screen, so a row tap plays the
    /// file (task 24) instead of being a placeholder.
    pub fn on_downloads_tab(&self) -> bool {
        self.library.borrow().tab() == LibTab::Downloads
    }

    /// The export button of a Downloads row: the file behind it, for the cdylib to hand to
    /// the Storage Access Framework picker. `None` when it is gone.
    pub fn download_file(&self, index: usize) -> Option<std::path::PathBuf> {
        let row = self.library.borrow().shown_row(index)?;
        crate::downloads::path(&row.id)
    }

    /// Re-reads the downloaded songs from disk into the Library's Downloads tab when that
    /// tab is the one on screen. Called when a download finishes or one is deleted.
    fn refresh_downloads(&self) {
        if self.library.borrow().tab() != LibTab::Downloads {
            return;
        }
        let downloads = crate::downloads::all();
        self.library.borrow_mut().set_downloads(&downloads);
    }

    /// Maps a [`LibRequest`] to the backend's request. The pure state names what it wants,
    /// never the backend type, so it stays host-testable (02 §12).
    fn send_library(&self, request: LibRequest) {
        match request {
            LibRequest::Library => self.backend.request(Req::Library),
            LibRequest::Songs(load) => self.backend.request(Req::Playlist {
                id: crate::ytm::LIBRARY_SONGS.to_owned(),
                load,
                stream: true,
            }),
            LibRequest::History => self.backend.request(Req::History),
            LibRequest::Uploads => self.backend.request(Req::Uploads),
        }
    }

    /// Debug builds only: fill the Library with local demo items (filter/sort/state
    /// probe before login, task 23).
    #[cfg(debug_assertions)]
    pub fn seed_library_demo(&self) {
        self.library.borrow_mut().seed_demo();
        self.changed.set(true);
    }

    /// Debug builds only: empty the current tab for its empty state.
    #[cfg(debug_assertions)]
    pub fn library_demo_empty(&self) {
        self.library.borrow_mut().demo_empty();
        self.changed.set(true);
    }

    /// Debug builds only: put a load error on the current tab.
    #[cfg(debug_assertions)]
    pub fn library_demo_error(&self) {
        self.library.borrow_mut().demo_error();
        self.changed.set(true);
    }

    /// Plays a list of rows as the queue, starting at the tapped one: what a song tap on
    /// Home, Explore, Search, an album or an artist page does. The rows carry the id, the
    /// title, the artist line and the length, which is all a queue entry needs; the
    /// backend resolves the stream when the song starts.
    pub fn play_rows(&self, rows: &[HomeRowView], start: usize) {
        let Some(tapped) = rows.get(start) else { return };
        let tapped_id = tapped.id.clone();
        let tracks: Vec<Track> = rows.iter().filter(|r| !r.id.is_empty()).map(row_track).collect();
        let Some(at) = tracks.iter().position(|t| t.id == tapped_id) else { return };
        log::info!("playback: row tapped, queue of {} from {at} ({tapped_id})", tracks.len());
        let reqs = self.playback.borrow_mut().play_tracks(tracks, at);
        self.run(reqs);
        self.changed.set(true);
    }

    /// A song of Home shelf `shelf` was tapped.
    pub fn play_home_row(&self, shelf: usize, row: usize) {
        let rows = match self.feed.borrow().view.shelves.get(shelf).map(|s| s.section.clone()) {
            Some(HomeSection::Songs(rows)) => rows,
            _ => return,
        };
        self.play_rows(&rows, row);
    }

    /// A row of the full-screen song list (the stress list).
    pub fn play_list_row(&self, row: usize) {
        let rows = self.list.borrow().clone();
        self.play_rows(&rows, row);
    }

    /// A top song of Explore was tapped.
    pub fn play_explore_row(&self, row: usize) {
        let rows = self.explore.borrow().view.top.clone();
        self.play_rows(&rows, row);
    }

    /// A song of the mood page's shelf `shelf` was tapped.
    pub fn play_mood_row(&self, shelf: usize, row: usize) {
        let rows = match self.mood.borrow().view.shelves.get(shelf).map(|s| s.section.clone()) {
            Some(HomeSection::Songs(rows)) => rows,
            _ => return,
        };
        self.play_rows(&rows, row);
    }

    /// A Search result row: `kind` 0 songs, 1 videos, 2 episodes.
    pub fn play_search_row(&self, kind: usize, row: usize) {
        let rows = {
            let search = self.search.borrow();
            match kind {
                0 => search.results.songs.clone(),
                1 => search.results.videos.clone(),
                _ => search.results.episodes.clone(),
            }
        };
        self.play_rows(&rows, row);
    }

    /// A song of the album/playlist page on screen.
    pub fn play_collection_row(&self, row: usize) {
        let rows = self.collection.borrow().view.rows.clone();
        self.play_rows(&rows, row);
    }

    /// A top song of the artist page on screen.
    pub fn play_artist_row(&self, row: usize) {
        let rows = self.artist.borrow().view.rows.clone();
        self.play_rows(&rows, row);
    }

    /// A Library row (not Downloads, which plays its files).
    pub fn play_library_row(&self, row: usize) {
        let rows = self.library.borrow().shown_rows.clone();
        self.play_rows(&rows, row);
    }

    /// The `(PageRef, title)` a Home shelf card opens.
    pub fn home_card_page(&self, shelf: usize, item: usize) -> Option<(PageRef, String)> {
        shelf_card_page(&self.feed.borrow().view.shelves, shelf, item)
    }

    /// The `(PageRef, title)` a card of the mood page's shelf `shelf`, item `item` opens.
    pub fn mood_card_page(&self, shelf: usize, item: usize) -> Option<(PageRef, String)> {
        shelf_card_page(&self.mood.borrow().view.shelves, shelf, item)
    }

    /// The `(PageRef, title)` a card of Explore's `which` shelf opens (0 new releases,
    /// 1 charts), or a top song's `None` (a song plays, it does not open a page).
    pub fn explore_card_page(&self, which: usize, item: usize) -> Option<(PageRef, String)> {
        let explore = self.explore.borrow();
        let cards = if which == 0 { &explore.view.new_albums } else { &explore.view.charts };
        card_page(cards, item)
    }

    /// The `(PageRef, title)` a card of the artist page's related shelf opens (0 albums,
    /// 1 from your library, 2 featured on, 3 similar).
    pub fn artist_card_page(&self, shelf: usize, item: usize) -> Option<(PageRef, String)> {
        let artist = self.artist.borrow();
        let cards = match shelf {
            0 => &artist.view.albums,
            1 => &artist.view.library,
            2 => &artist.view.playlists,
            3 => &artist.view.similar,
            _ => return None,
        };
        card_page(cards, item)
    }

    /// The `(PageRef, title)` of a search result card in `section` (the hit row, the top
    /// result, or an albums/artists/playlists/podcasts card).
    pub fn search_card_page(&self, section: SearchCard, item: usize) -> Option<(PageRef, String)> {
        let search = self.search.borrow();
        if section == SearchCard::Top {
            let top = search.results.top.as_ref()?;
            return Some((top.page.clone()?, top.title.clone()));
        }
        let cards = match section {
            SearchCard::Hits => &search.hits,
            SearchCard::Albums => &search.results.albums,
            SearchCard::Artists => &search.results.artists,
            SearchCard::Playlists => &search.results.playlists,
            SearchCard::Podcasts => &search.results.podcasts,
            SearchCard::Top => unreachable!(),
        };
        card_page(cards, item)
    }

    /// The album/playlist page's view for the page on screen.
    pub fn collection(&self) -> CollectionPageView {
        let mut view = self.collection.borrow().view.clone();
        view.can_save = self.logged_in.get() && view.save_id.is_some();
        view
    }

    /// The artist page's view for the page on screen.
    pub fn artist(&self) -> ArtistPageView {
        let mut view = self.artist.borrow().view.clone();
        view.can_subscribe = self.logged_in.get() && view.channel_id.is_some();
        view
    }

    /// Task 14: the Search tab was shown. The first visit asks for the account's recent
    /// searches; a later visit keeps what it has. The actual `Req::Suggest` goes out from
    /// [`Controller::tick`], which also owns the debounce.
    pub fn ensure_search(&self) {
        let first_visit = self.search.borrow_mut().ensure_loaded();
        if first_visit {
            self.changed.set(true);
        }
    }

    /// The search box changed: store the text and restart the debounce. The request
    /// itself is sent by [`Controller::tick`] once the finger pauses.
    pub fn search_input(&self, text: &str) {
        let now = self.started.elapsed().as_secs_f64();
        self.search.borrow_mut().on_input(text, now);
        self.changed.set(true);
    }

    /// Submits a query (Enter, or a picked suggestion): the results panel takes over and
    /// the search goes out at once.
    pub fn submit_search(&self, query: &str) {
        let Some(query) = self.search.borrow_mut().submit(query) else { return };
        self.backend.request(Req::Search(query));
        self.changed.set(true);
    }

    /// The clear button: empty the box and show the recent searches again.
    pub fn clear_search(&self) {
        self.search.borrow_mut().clear();
        self.changed.set(true);
    }

    /// One of the result tabs (all / library / uploads). Signed out it does nothing, as
    /// on the desktop: the scoped searches need the account.
    pub fn set_search_scope(&self, scope: i32) {
        let Some((query, scope)) = self.search.borrow_mut().set_scope(scope) else { return };
        match scope {
            SCOPE_LIBRARY => self.backend.request(Req::SearchIn { query, scope: crate::ytm::Scope::Library }),
            SCOPE_UPLOADS => self.backend.request(Req::SearchIn { query, scope: crate::ytm::Scope::Uploads }),
            _ => self.backend.request(Req::Search(query)),
        }
        self.changed.set(true);
    }

    /// The retry button on a failed search: asks for the same query in the scope on screen.
    pub fn retry_search(&self) {
        let Some((query, scope)) = self.search.borrow_mut().retry_request() else { return };
        match scope {
            SCOPE_LIBRARY => self.backend.request(Req::SearchIn { query, scope: crate::ytm::Scope::Library }),
            SCOPE_UPLOADS => self.backend.request(Req::SearchIn { query, scope: crate::ytm::Scope::Uploads }),
            _ => self.backend.request(Req::Search(query)),
        }
        self.changed.set(true);
    }

    /// Removes a recent search by its row index: the row leaves at once and YouTube is
    /// told to drop it from the account's history.
    pub fn forget_search(&self, index: usize) {
        let Some(token) = self.search.borrow().suggestion_token(index) else { return };
        if !self.search.borrow_mut().forget(&token) {
            return;
        }
        self.backend.request(Req::ForgetSearch(token));
        self.changed.set(true);
    }

    /// The suggestion debounce's clock, called from the frame timer. Sends the queued
    /// `Req::Suggest` when the pause has passed; returns whether anything started. From
    /// task 21 it also keeps the lyrics panel's track loaded and its clock moving.
    pub fn tick(&self) -> bool {
        let now = self.started.elapsed().as_secs_f64();
        let mut changed = false;
        // Reconcile the account flag with the backend's authoritative session. A WebView
        // sign-in finishes on the backend thread while the Slint window is paused; if its
        // `Resp::LoggedIn(true)` is not seen, the open Settings/Library pages keep saying
        // "Not signed in" until the app is relaunched. `account()` is an `Arc` clone under
        // a read lock (no JNI), so checking once a frame is cheap; when it disagrees with
        // what the UI believes, do exactly what the `Resp::LoggedIn` arm does.
        let backend_signed_in = self.backend.is_logged_in();
        if self.logged_in.get() != backend_signed_in {
            let was = self.logged_in.replace(backend_signed_in);
            // Another account (or none) has its own ratings, so the heart starts over.
            *self.likes.borrow_mut() = crate::android_ratings::Likes::new();
            #[cfg(target_os = "android")]
            if was && !backend_signed_in {
                // The notification has no sign-in surface; the service still logs it.
                crate::android_media::on_session_expired();
            }
            #[cfg(not(target_os = "android"))]
            let _ = was;
            self.search.borrow_mut().on_logged_in(backend_signed_in);
            self.library.borrow_mut().on_logged_in(backend_signed_in);
            log::info!("account: reconciled with the backend session (signed in: {backend_signed_in})");
            changed = true;
        }
        if let Some((query, round)) = self.search.borrow_mut().due_suggest(now) {
            self.backend.request(Req::Suggest { query, round });
            changed = true;
        }
        let lyrics_open = self.lyrics.borrow().open();
        if lyrics_open {
            let current = self.playback.borrow().playing_track().cloned();
            if let Some(track) = self.lyrics.borrow_mut().ensure(current.as_ref()) {
                self.backend.request(Req::Lyrics(track));
                changed = true;
            }
            let position = self.position_ms();
            let playing = self.audio.status.playing.load(std::sync::atomic::Ordering::Relaxed);
            if self.lyrics.borrow_mut().tick(position, playing, now) {
                changed = true;
            }
        }
        // Task 25: the Now Playing heart follows the song on screen. A new song asks the
        // account for its stored rating once (signed in only), so the button shows what
        // YouTube Music has rather than what this session did; a song that is already
        // known, being read or being written costs nothing here. No repaint is owed for
        // asking — `publish_player` runs every tick and the answer arrives with its own
        // `changed`.
        if let Some(track) = self.playback.borrow().playing_track().cloned() {
            let id = crate::android_ratings::rating_id(&track);
            if let Some(req) = self.likes.borrow_mut().ensure(&id, self.logged_in.get()) {
                self.backend.request(req);
            }
        }
        changed
    }

    pub fn search(&self) -> SearchView {
        self.search.borrow().view()
    }

    /// Drains what the backend answered since the last call. The caller repaints when
    /// true. Never blocks: the UI thread must not wait for the network (02 §3).
    pub fn drain(&self) -> bool {
        let mut changed = self.changed.replace(false);
        // Task 22: the notification, lock screen and headset controls queued their state
        // events from Kotlin's threads; they run here, on the one thread that owns the
        // queue and the engine.
        if self.apply_media_commands() {
            changed = true;
        }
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
                // Task 14: search, its suggestions and the remove-recent round trip.
                Resp::Search(page) => {
                    self.search.borrow_mut().on_search(&page);
                    changed = true;
                }
                Resp::SearchIn(page) => {
                    self.search.borrow_mut().on_search_in(&page);
                    changed = true;
                }
                Resp::Suggest { query, round, terms, hits } => {
                    self.search.borrow_mut().on_suggest(&query, round, &terms, &hits);
                    changed = true;
                }
                Resp::SearchForgotten => {
                    self.search.borrow_mut().on_forgotten();
                    changed = true;
                }
                Resp::LoggedIn(on) => {
                    let was = self.logged_in.replace(on);
                    // Task 25: another account (or none) has its own ratings, so the
                    // heart starts over and asks the new session for the song on screen.
                    *self.likes.borrow_mut() = crate::android_ratings::Likes::new();
                    #[cfg(target_os = "android")]
                    if was && !on {
                        // Task 22: the notification has no sign-in surface of its own, but
                        // the session ending is still worth a line in the service's log.
                        crate::android_media::on_session_expired();
                    }
                    #[cfg(not(target_os = "android"))]
                    let _ = was;
                    self.search.borrow_mut().on_logged_in(on);
                    self.library.borrow_mut().on_logged_in(on);
                    changed = true;
                }
                // Task 15: the album/playlist and artist pages.
                Resp::Collection { load, c, more } => {
                    self.collection.borrow_mut().on_collection(load, &c, more);
                    // Task 16: the same answer is the library songs when it is that list.
                    self.library.borrow_mut().on_songs(load, &c);
                    changed = true;
                }
                Resp::CollectionMore { id, load, tracks, more, .. } => {
                    self.collection.borrow_mut().on_more(&id, load, &tracks, more);
                    self.library.borrow_mut().on_songs_more(load, &id, &tracks);
                    changed = true;
                }
                Resp::Artist(page) => {
                    self.artist.borrow_mut().on_artist(&page);
                    changed = true;
                }
                // Task 16: the Library's grid tabs and its two track lists.
                Resp::Library(page) => {
                    self.library.borrow_mut().on_library(&page);
                    changed = true;
                }
                Resp::History(tracks) => {
                    self.library.borrow_mut().on_history(&tracks);
                    changed = true;
                }
                Resp::Uploads(tracks) => {
                    self.library.borrow_mut().on_uploads(&tracks);
                    changed = true;
                }
                // Task 19: the songs the Play/Shuffle button asked for are in — build the
                // queue and start it, shuffled or in order.
                Resp::PlayQueue { target, title, tracks } => {
                    log::info!("playback: {title} ready ({} songs)", tracks.len());
                    let reqs = self.playback.borrow_mut().on_play_queue(&target, tracks);
                    self.run(reqs);
                    changed = true;
                }
                // Autoplay's or Smart shuffle's songs: join the queue (or mix in).
                Resp::Radio { seed, tracks, smart } => {
                    let reqs = self.playback.borrow_mut().on_radio(&seed, tracks, smart);
                    self.run(reqs);
                    changed = true;
                }
                Resp::PlayError { generation, msg, .. } => {
                    if self.playback.borrow_mut().on_play_error(generation) {
                        log::warn!("playback: generation {generation} failed: {msg}");
                    }
                    changed = true;
                }
                // Android has no music-video stand-ins (plan 01 §2), so the two swaps have
                // nothing to do here; a play's song version is resolved server-side already.
                Resp::PlayingAs { .. } | Resp::StagedSong { .. } => {}
                Resp::Subscribed { channel_id, on, ok } => {
                    if ok {
                        let mut artist = self.artist.borrow_mut();
                        if artist.view.channel_id.as_deref() == Some(channel_id.as_str()) {
                            artist.view.subscribed = on;
                        }
                    }
                    changed = true;
                }
                Resp::PlaylistChanged { id, change } => {
                    if let crate::backend::PlaylistChange::SavedToLibrary | crate::backend::PlaylistChange::RemovedFromLibrary = change {
                        let mut collection = self.collection.borrow_mut();
                        if collection.view.save_id.as_deref() == Some(id.as_str()) {
                            collection.view.saved = matches!(change, crate::backend::PlaylistChange::SavedToLibrary);
                        }
                    }
                    changed = true;
                }
                // Task 25: the Now Playing heart. The tap was already shown locally, so
                // these only confirm it — or roll it back when the account refuses, so
                // the screen never claims a like YouTube Music does not have.
                Resp::Liked { video_id, like, .. } => {
                    self.likes.borrow_mut().on_liked(&video_id, like);
                    changed = true;
                }
                Resp::LikedMany { video_ids, failed, like, .. } => {
                    for id in &video_ids {
                        self.likes.borrow_mut().on_liked(id, like);
                    }
                    for id in &failed {
                        log::warn!("ratings: the like of {id} was refused (like={like})");
                        self.likes.borrow_mut().on_liked_failed(id, like);
                    }
                    changed = true;
                }
                Resp::SongRating { video_id, round, rating } => {
                    self.likes.borrow_mut().on_song_rating(&video_id, round, rating);
                    changed = true;
                }
                // Task 25: the picked files went up (or didn't). The line under the
                // Uploads tab says how it went; the list itself follows through the
                // `Resp::Uploads` the backend sends once YouTube processes them.
                Resp::Uploaded { done, failed } => {
                    let status = upload_finished(done, &failed);
                    log::info!("uploads: {status}");
                    self.upload_status.replace(status);
                    changed = true;
                }
                // Task 21: the lyrics the open panel asked for. An answer for a song the
                // user has moved on from is dropped inside the state.
                Resp::Lyrics { video_id, lyrics } => {
                    if self.lyrics.borrow_mut().on_lyrics(&video_id, &lyrics) {
                        changed = true;
                    }
                }
                Resp::Error(message) => {
                    // An error carries no page key, so every view that is waiting is told;
                    // one that is not loading ignores it (HomeFeed shows it only when it
                    // has no shelves; Explore and Mood only while their request is out).
                    self.feed.borrow_mut().on_error(&message);
                    self.explore.borrow_mut().on_error(&message);
                    self.mood.borrow_mut().on_error(&message);
                    self.search.borrow_mut().on_error(&message);
                    self.collection.borrow_mut().on_error(&message);
                    self.artist.borrow_mut().on_error(&message);
                    self.library.borrow_mut().on_error(&message);
                    self.lyrics.borrow_mut().on_error(&message);
                    log::warn!("android controller: {message}");
                    #[cfg(target_os = "android")]
                    crate::android_media::on_error(&message);
                    changed = true;
                }
                // Task 24: a download run moved on. The finished ones leave the cards (their
                // songs are on disk), and once one is through the tab re-reads the files.
                Resp::Downloads(runs) => {
                    self.downloads.borrow_mut().on_runs(&runs);
                    if runs.iter().any(|r| r.finished()) {
                        self.refresh_downloads();
                    }
                    changed = true;
                }
                // Task 24: a single song saved from its menu.
                Resp::Downloaded { title, .. } => {
                    log::info!("downloads: saved \"{title}\"");
                    self.refresh_downloads();
                    changed = true;
                }
                _ => log::debug!("android controller: an answer whose page is not built yet"),
            }
        }
        // Task 19: the engine's events advance the queue when a song runs out, stage the next
        // one for gapless, and recover nothing else. The lines are the ones the task 05-07
        // self-checks' log formerly showed, so the diagnostics read the same.
        while let Ok(event) = self.audio_events.try_recv() {
            match event {
                AudioEvent::Finished { generation } => {
                    log::info!("audio: generation {generation} finished");
                    let reqs = self.playback.borrow_mut().on_finished(generation);
                    self.run(reqs);
                    changed = true;
                }
                AudioEvent::Ending { generation } => log::debug!("audio: generation {generation} nears its end"),
                AudioEvent::PrepareNext { generation } => {
                    log::debug!("audio: staging generation {generation} for gapless");
                    let reqs = self.playback.borrow_mut().stage(generation);
                    self.run(reqs);
                }
                AudioEvent::GaplessAdvanced { generation } => {
                    log::info!("audio: gapless advanced to generation {generation}");
                    let reqs = self.playback.borrow_mut().on_gapless_advanced(generation);
                    self.run(reqs);
                    changed = true;
                }
                AudioEvent::Interrupted { generation, at, failure } => {
                    log::warn!("audio: generation {generation} interrupted at {at:?} ({}): {}", failure.offer_backup, failure.reason)
                }
                AudioEvent::Error(message) => log::warn!("audio: {message}"),
            }
        }
        changed
    }

    pub fn home(&self) -> HomeView {
        self.feed.borrow().view.clone()
    }

    /// Whether an account is signed in (`Resp::LoggedIn`). The Settings page's account
    /// row reads it (task 17).
    pub fn signed_in(&self) -> bool {
        self.logged_in.get()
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

    #[test]
    fn settings_is_its_own_page_kind() {
        let nav = Navigator::new();
        nav.push_settings();
        assert_eq!(nav.top_kind(), 6, "the Settings page is the top page");
        assert_eq!(nav.top_title(), None, "the page draws its own title");
        assert!(nav.pop(), "Back closes Settings");
        assert_eq!(nav.top_kind(), 0);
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
                let px = crate::android_images::dp(152);
                assert!(url.contains(&format!("w{px}")) && url.contains(&format!("h{px}")), "{url}");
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

    // ------------------------------------------------------------- Search (task 14)

    fn suggestion(text: &str, token: Option<&str>) -> crate::ytm::Suggestion {
        crate::ytm::Suggestion { text: text.into(), forget: token.map(str::to_owned) }
    }

    fn search_results(query: &str) -> SearchResults {
        SearchResults {
            query: query.into(),
            scope: crate::ytm::Scope::Everywhere,
            tracks: vec![track("s1", "One", Some(200))],
            videos: Vec::new(),
            albums: Vec::new(),
            artists: vec![Card {
                title: "Artist".into(),
                subtitle: "2M subscribers".into(),
                thumbs: vec![thumb()],
                target: crate::model::Target::Artist("UC1".into()),
                round: false,
                links: vec![],
            }],
            playlists: Vec::new(),
            podcasts: Vec::new(),
            episodes: Vec::new(),
        }
    }

    #[test]
    fn suggestions_are_debounced_until_the_pause_ends() {
        let mut search = SearchState::new();
        search.on_input("d", 0.0);
        assert_eq!(search.due_suggest(0.1), None, "a keystroke inside the pause sends nothing");
        search.on_input("da", 0.1);
        let (query, round) = search.due_suggest(0.1 + SUGGEST_DEBOUNCE).expect("the pause has passed");
        assert_eq!(query, "da");
        assert_eq!(search.due_suggest(5.0), None, "one request per pause");
        // The round is the one the answer must echo; it is captured before the assert so
        // the test does not depend on the counter's absolute value.
        assert!(round > 0);
    }

    #[test]
    fn a_suggestion_for_an_older_round_is_dropped() {
        let mut search = SearchState::new();
        search.on_input("a", 0.0);
        let (_, old_round) = search.due_suggest(1.0).unwrap();
        search.on_input("ab", 1.0);
        let (_, new_round) = search.due_suggest(2.0).unwrap();
        search.on_suggest("a", old_round, &[suggestion("alpha", None)], &[]);
        assert!(search.view().suggestions.is_empty(), "the answer for the old text is dropped");
        search.on_suggest("ab", new_round, &[suggestion("about", None)], &[]);
        assert_eq!(search.view().suggestions[0].text, "about");
    }

    #[test]
    fn a_suggestion_for_other_text_is_dropped() {
        let mut search = SearchState::new();
        search.on_input("jazz", 0.0);
        let (_, round) = search.due_suggest(1.0).unwrap();
        search.on_suggest("rock", round, &[suggestion("rock", None)], &[]);
        assert!(search.view().suggestions.is_empty(), "the box no longer holds that text");
    }

    #[test]
    fn forgetting_a_recent_removes_it_at_once_and_asks_again() {
        let mut search = SearchState::new();
        search.on_input("", 0.0);
        let (query, round) = search.due_suggest(1.0).unwrap();
        assert_eq!(query, "");
        search.on_suggest(
            "",
            round,
            &[suggestion("lofi", Some("t1")), suggestion("jazz", Some("t2")), suggestion("hits", None)],
            &[],
        );
        assert_eq!(search.view().suggestions.len(), 3);
        assert!(search.view().suggestions[0].removable);
        assert!(!search.view().suggestions[2].removable, "a plain suggestion has no history token");
        assert_eq!(search.suggestion_token(0).as_deref(), Some("t1"));

        assert!(search.forget("t1"), "the row is known");
        let view = search.view();
        assert_eq!(view.suggestions.len(), 2, "the row leaves without waiting for the server");
        assert_eq!(view.suggestions[0].text, "jazz");
        assert!(!search.forget("t1"), "a second forget of the same row does nothing");

        search.on_forgotten();
        let (query, round) = search.due_suggest(2.0).expect("the server's answer re-asks for the list");
        assert_eq!(query, "");
        assert!(round > 0);
    }

    #[test]
    fn submit_shows_loading_then_maps_the_results() {
        let mut search = SearchState::new();
        assert_eq!(search.submit("  daft punk  "), Some("daft punk".into()));
        let view = search.view();
        assert!(view.has_results);
        assert!(!view.editing, "submitting folds the suggestion panel away");
        assert!(view.results.loading);
        assert_eq!(view.query, "daft punk");

        search.on_search(&search_results("daft punk"));
        let view = search.view();
        assert!(!view.results.loading);
        assert_eq!(view.results.songs.len(), 1);
        assert_eq!(view.results.artists.len(), 1);
        assert_eq!(view.results.artists[0].title, "Artist");
        assert!(!view.is_empty());
        assert_eq!(view.results.songs[0].duration, "3:20");
    }

    #[test]
    fn a_blank_submit_is_ignored() {
        let mut search = SearchState::new();
        assert!(search.submit("   ").is_none());
        assert!(!search.view().has_results);
    }

    #[test]
    fn an_answer_for_another_query_is_dropped() {
        let mut search = SearchState::new();
        search.submit("one");
        search.on_search(&search_results("two"));
        assert!(search.view().results.loading, "the old query's answer is not shown");
        search.on_search(&search_results("one"));
        assert!(!search.view().results.loading);
    }

    #[test]
    fn the_top_result_is_the_named_artist_or_the_first_song() {
        // No artist matches the query: the first song is the top result.
        let page = search_results("some words");
        let view = search_results_view(&page);
        assert_eq!(view.top.as_ref().map(|c| c.title.as_str()), Some("One"));
        assert!(view.top.as_ref().unwrap().subtitle.contains(crate::tr!("ui-song")));

        // An artist named exactly by the query wins, as on the desktop.
        let page = search_results("artist");
        let view = search_results_view(&page);
        assert_eq!(view.top.as_ref().map(|c| c.title.as_str()), Some("Artist"));
    }

    #[test]
    fn an_empty_answer_says_so() {
        let page = SearchResults {
            query: "nothing".into(),
            scope: crate::ytm::Scope::Everywhere,
            tracks: vec![],
            videos: vec![],
            albums: vec![],
            artists: vec![],
            playlists: vec![],
            podcasts: vec![],
            episodes: vec![],
        };
        let mut search = SearchState::new();
        search.submit("nothing");
        search.on_search(&page);
        assert!(search.view().is_empty());
    }

    #[test]
    fn scope_tabs_need_an_account_and_a_submitted_search() {
        let mut search = SearchState::new();
        assert!(search.set_scope(SCOPE_LIBRARY).is_none(), "nothing submitted yet");
        search.submit("x");
        assert!(search.set_scope(SCOPE_LIBRARY).is_none(), "signed out: the scopes need the account");
        search.on_logged_in(true);
        assert_eq!(search.set_scope(SCOPE_LIBRARY), Some(("x".into(), SCOPE_LIBRARY)));
        assert_eq!(search.view().scope, SCOPE_LIBRARY);
        assert_eq!(search.set_scope(SCOPE_LIBRARY), None, "already on that tab");

        // A scoped answer for the scope on screen is shown; one for another is dropped.
        let mut page = search_results("x");
        page.scope = crate::ytm::Scope::Uploads;
        search.on_search_in(&page);
        assert!(search.view().results.loading, "the uploads answer is not the library tab's");
        page.scope = crate::ytm::Scope::Library;
        search.on_search_in(&page);
        assert!(!search.view().results.loading);
    }

    #[test]
    fn signing_out_drops_the_scope_and_asks_again() {
        let mut search = SearchState::new();
        search.submit("x");
        search.on_logged_in(true);
        search.set_scope(SCOPE_UPLOADS);
        assert_eq!(search.view().scope, SCOPE_UPLOADS);
        search.on_logged_in(false);
        assert_eq!(search.view().scope, SCOPE_EVERYWHERE);
        assert!(!search.view().signed_in);
        assert!(search.due_suggest(9.0).is_some(), "recents change with the account");
    }

    #[test]
    fn clearing_the_box_returns_to_the_recent_searches() {
        let mut search = SearchState::new();
        search.submit("x");
        search.on_search(&search_results("x"));
        assert!(search.view().has_results);
        search.clear();
        let view = search.view();
        assert!(!view.has_results);
        assert!(view.editing);
        assert!(view.query.is_empty());
        assert!(view.results.is_empty());
        let (query, _) = search.due_suggest(2.0).expect("recents are asked for again");
        assert_eq!(query, "");
    }

    #[test]
    fn the_first_visit_loads_recents_once() {
        let mut search = SearchState::new();
        assert!(search.ensure_loaded());
        assert!(!search.ensure_loaded(), "a second visit keeps the list it has");
        assert!(search.due_suggest(1.0).is_some(), "the first list is asked for at once");
    }

    // ------------------------------------------------- Album/playlist/artist (task 15)

    fn collection(id: &str, is_album: bool, title: &str) -> Collection {
        Collection {
            id: id.into(),
            is_album,
            save_id: is_album.then(|| format!("save-{id}")),
            title: title.into(),
            subtitle: "An artist".into(),
            artists: vec![],
            description: None,
            thumbs: vec![thumb()],
            tracks: vec![track("t1", "One", Some(200))],
            set_ids: vec![None],
            count: Some(1),
            owned: false,
            sorts: vec![],
        }
    }

    fn artist(id: &str, name: &str) -> crate::backend::ArtistPage {
        crate::backend::ArtistPage {
            id: id.into(),
            name: name.into(),
            banner: vec![],
            subscribers: Some(1_200_000),
            subscribed: false,
            channel_id: Some("UC1".into()),
            asked: std::time::Instant::now(),
            description: None,
            top: vec![track("a1", "Top", Some(180))],
            top_playlist: None,
            albums: vec![],
            library: vec![],
            playlists: vec![],
            similar: vec![],
        }
    }

    #[test]
    fn the_collection_page_maps_an_album_and_a_playlist() {
        let album = collection_view(&collection("MPREb_1", true, "An album"));
        assert_eq!(album.kind, 0);
        assert_eq!(album.kind_label, crate::tr!("ui-album"));
        assert_eq!(album.title, "An album");
        assert_eq!(album.rows.len(), 1);
        assert_eq!(album.save_id.as_deref(), Some("save-MPREb_1"), "an album saves under its playlist id");
        let song_count = crate::tr!("status-songs", count = 1);
        assert!(album.subtitle.contains(song_count.as_str()), "the byline counts the songs: {}", album.subtitle);

        let list = collection_view(&collection("VL1", false, "A playlist"));
        assert_eq!(list.kind, 1);
        assert_eq!(list.kind_label, crate::tr!("transfer-playlist"));
        assert_eq!(list.save_id.as_deref(), Some("VL1"), "someone else's playlist can be saved");
    }

    #[test]
    fn a_collection_is_loaded_once_and_returns_to_its_position() {
        let mut state = CollectionState::default();
        let key = PageRef::Playlist("VL1".into());
        assert!(state.begin(&key), "first open asks for it");
        state.on_collection(1, &collection("VL1", false, "A playlist"), true);
        assert!(!state.view.loading);
        state.set_scroll(320.0);
        // Returning to the same collection: no refetch, and the position stays.
        assert!(!state.begin(&key), "an already loaded collection is kept");
        assert_eq!(state.view.scroll_y, 320.0);
        assert!(!state.view.loading);
    }

    #[test]
    fn a_streamed_page_is_appended_and_a_stale_load_is_dropped() {
        let mut state = CollectionState::default();
        let key = PageRef::Playlist("VL1".into());
        assert!(state.begin(&key));
        state.on_collection(1, &collection("VL1", false, "A playlist"), true);
        assert_eq!(state.view.rows.len(), 1);
        state.on_more("VL1", 1, &[track("t2", "Two", Some(201))], false);
        assert_eq!(state.view.rows.len(), 2, "the next page is appended");
        assert!(!state.view.more);

        // A new collection is opened while the old one is still streaming.
        let other = PageRef::Album("MPREb_2".into());
        assert!(state.begin(&other));
        assert!(state.view.rows.is_empty(), "the new page starts empty");
        state.on_more("VL1", 1, &[track("t3", "Stale", None)], false);
        assert!(state.view.rows.is_empty(), "a page of the collection the user left is dropped");
        state.on_collection(2, &collection("MPREb_2", true, "Another album"), false);
        assert_eq!(state.view.rows.len(), 1, "the new album's own page shows");
    }

    #[test]
    fn a_failed_collection_names_the_reason_and_can_retry() {
        let mut state = CollectionState::default();
        let key = PageRef::Album("MPREb_1".into());
        assert!(state.begin(&key));
        state.on_error("no network");
        assert!(state.view.error.is_some());
        assert!(!state.view.loading);
        assert!(state.begin(&key), "the retry asks again");
    }

    #[test]
    fn the_artist_page_maps_and_keeps_its_position() {
        let view = artist_view(&artist("UC1", "A band"));
        assert_eq!(view.name, "A band");
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.subscribers, crate::tr!("android-artist-subscribers", count = "1.2M"));
        assert!(view.channel_id.is_some());

        let mut state = ArtistState::default();
        assert!(state.begin("UC1", "A band"));
        state.on_artist(&artist("UC1", "A band"));
        state.set_scroll(88.0);
        assert!(!state.begin("UC1", "A band"), "an already loaded artist is kept");
        assert_eq!(state.view.scroll_y, 88.0);
    }

    #[test]
    fn a_card_page_names_what_it_opens() {
        let shelf = HomeShelfView {
            title: "An album".into(),
            section: HomeSection::Cards(vec![HomeCardView {
                title: "The slow rush".into(),
                subtitle: "Tame Impala".into(),
                thumb: None,
                page: Some(PageRef::Album("MPREb_1".into())),
            }]),
        };
        let (page, title) = shelf_card_page(std::slice::from_ref(&shelf), 0, 0).expect("a card page");
        assert_eq!(page, PageRef::Album("MPREb_1".into()));
        assert_eq!(title, "The slow rush");
        assert!(shelf_card_page(&[shelf], 0, 9).is_none(), "an index out of range opens nothing");
    }

    #[test]
    fn the_collection_and_artist_are_their_own_page_kinds() {
        let nav = Navigator::new();
        nav.push_collection(PageRef::Album("MPREb_1".into()));
        assert_eq!(nav.top_kind(), 4);
        assert!(nav.top_title().is_none(), "the page draws its own header");
        nav.push_artist("UC1".into());
        assert_eq!(nav.top_kind(), 5);
        assert!(nav.pop(), "Back pops the artist");
        assert_eq!(nav.top_kind(), 4, "the album is back on top");
    }

    // ------------------------------------------------------------- task 16: Library

    fn library_card(id: &str, title: &str) -> Card {
        Card {
            title: title.into(),
            subtitle: "Artist".into(),
            thumbs: vec![thumb()],
            target: crate::model::Target::Playlist(id.into()),
            round: false,
            links: vec![],
        }
    }

    fn library_page(playlists: Vec<Card>, albums: Vec<Card>, artists: Vec<Card>, podcasts: Vec<Card>) -> Library {
        Library { playlists, albums, artists, podcasts, playlists_failed: false, albums_failed: false, artists_failed: false }
    }

    fn library_collection(id: &str, tracks: Vec<Track>) -> Collection {
        Collection {
            id: id.into(),
            is_album: false,
            save_id: None,
            title: String::new(),
            subtitle: String::new(),
            artists: Vec::new(),
            description: None,
            thumbs: Vec::new(),
            tracks,
            set_ids: Vec::new(),
            count: None,
            owned: false,
            sorts: Vec::new(),
        }
    }

    #[test]
    fn the_library_has_the_eight_tabs_the_plan_names() {
        let labels = library_labels();
        assert_eq!(labels.tabs.len(), LIB_TAB_COUNT);
        assert_eq!(labels.tabs[LibTab::Playlists.index()], crate::tr!("nav-playlists"));
        assert_eq!(labels.tabs[LibTab::Songs.index()], crate::tr!("nav-songs"));
        assert_eq!(labels.tabs[LibTab::Downloads.index()], crate::tr!("settings-downloads"));
        assert!(LibTab::Playlists.is_grid() && LibTab::Podcasts.is_grid());
        assert!(!LibTab::Songs.is_grid() && !LibTab::Downloads.is_grid());
    }

    #[test]
    fn a_signed_out_library_asks_for_nothing_and_says_so() {
        let mut lib = LibraryState::new();
        assert_eq!(lib.open(LibTab::Playlists, &[]), None);
        let view = lib.view();
        assert!(view.signed_out, "the account tabs say to sign in");
        assert!(!view.empty, "the sign-in note is not the empty state");
        assert_eq!(view.total, 0);
    }

    #[test]
    fn downloads_load_without_an_account_and_need_no_request() {
        let mut lib = LibraryState::new();
        assert_eq!(lib.open(LibTab::Downloads, &[track("d1", "Saved", Some(90))]), None);
        let view = lib.view();
        assert!(!view.signed_out, "downloads are local, not the account's");
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].title, "Saved");
        assert!(!view.empty);
    }

    #[test]
    fn the_grid_tabs_load_together_and_filter_instantly() {
        let mut lib = LibraryState::new();
        lib.on_logged_in(true);
        assert_eq!(lib.open(LibTab::Playlists, &[]), Some(LibRequest::Library));
        assert!(lib.view().loading, "the first visit shows the skeleton");
        lib.on_library(&library_page(
            vec![library_card("p1", "Zeta"), library_card("p2", "Alpha")],
            vec![library_card("a1", "Moon")],
            vec![],
            vec![],
        ));
        let view = lib.view();
        assert_eq!(view.cards.len(), 2, "playlists are the grid on screen");
        assert_eq!(view.total, 2);

        // The filter is local: one call narrows the list, and no request is involved.
        lib.set_filter("ALP");
        let view = lib.view();
        assert_eq!(view.shown, 1);
        assert_eq!(view.cards[0].title, "Alpha");
        assert!(!view.no_matches);
        lib.set_filter("nothing matches");
        assert!(lib.view().no_matches, "a filter that matches nothing is its own state");
        lib.set_filter("");
        assert_eq!(lib.view().shown, 2);

        // Every grid tab got the same answer.
        lib.select(LibTab::Albums, &[]);
        assert_eq!(lib.view().cards[0].title, "Moon");
        lib.select(LibTab::Artists, &[]);
        assert!(lib.view().empty, "an empty grid says so");
    }

    #[test]
    fn the_sort_cycles_and_reorders_the_grid_locally() {
        let mut lib = LibraryState::new();
        lib.on_logged_in(true);
        lib.open(LibTab::Playlists, &[]);
        lib.on_library(&library_page(
            vec![library_card("p1", "Moon"), library_card("p2", "Zeta"), library_card("p3", "Alpha")],
            vec![],
            vec![],
            vec![],
        ));
        assert_eq!(lib.view().cards[0].title, "Moon", "Recent keeps the order YouTube sent");
        lib.cycle_sort();
        assert_eq!(lib.view().sort, 1);
        assert_eq!(lib.view().cards[0].title, "Alpha", "A–Z");
        lib.cycle_sort();
        assert_eq!(lib.view().cards[0].title, "Zeta", "Z–A");
        lib.cycle_sort();
        assert_eq!(lib.view().sort, 0);
        assert_eq!(lib.view().cards[0].title, "Moon", "Recent again");
    }

    #[test]
    fn the_library_songs_stream_matches_its_load_and_appends() {
        let mut lib = LibraryState::new();
        lib.on_logged_in(true);
        let Some(LibRequest::Songs(load)) = lib.open(LibTab::Songs, &[]) else { panic!("the songs request") };
        assert!(lib.view().loading);
        lib.on_songs(load, &library_collection(crate::ytm::LIBRARY_SONGS, vec![track("a", "One", Some(60))]));
        assert_eq!(lib.view().rows.len(), 1);

        lib.on_songs_more(load, crate::ytm::LIBRARY_SONGS, &[track("b", "Two", Some(61))]);
        assert_eq!(lib.view().rows.len(), 2, "the next streamed page is appended");

        // Tapping the tab refreshes it; the old load's answer must not replace the list.
        let Some(LibRequest::Songs(next)) = lib.select(LibTab::Songs, &[]) else { panic!("the refresh") };
        assert_ne!(next, load);
        lib.on_songs(load, &library_collection(crate::ytm::LIBRARY_SONGS, vec![track("x", "Stale", None)]));
        assert_eq!(lib.view().rows.len(), 2, "a stale collection answer is dropped");
        let other = library_collection("PLother", vec![track("y", "Other", None)]);
        lib.on_songs(next, &other);
        assert_eq!(lib.view().rows.len(), 2, "another collection is not the library songs");
        lib.on_songs(next, &library_collection(crate::ytm::LIBRARY_SONGS, vec![track("c", "Three", Some(62))]));
        assert_eq!(lib.view().rows.len(), 1, "the current refresh replaces the list");
    }

    #[test]
    fn every_library_tab_can_show_its_empty_and_error_states() {
        for tab in LibTab::ALL {
            let mut lib = LibraryState::new();
            lib.on_logged_in(true);
            let request = lib.open(tab, &[]);
            match tab {
                LibTab::Playlists | LibTab::Albums | LibTab::Artists | LibTab::Podcasts => {
                    assert_eq!(request, Some(LibRequest::Library));
                    lib.on_library(&library_page(vec![], vec![], vec![], vec![]));
                }
                LibTab::Songs => {
                    let Some(LibRequest::Songs(load)) = request else { panic!("{tab:?}") };
                    lib.on_songs(load, &library_collection(crate::ytm::LIBRARY_SONGS, vec![]));
                }
                LibTab::History => {
                    assert_eq!(request, Some(LibRequest::History));
                    lib.on_history(&[]);
                }
                LibTab::Uploads => {
                    assert_eq!(request, Some(LibRequest::Uploads));
                    lib.on_uploads(&[]);
                }
                LibTab::Downloads => assert_eq!(request, None),
            }
            let view = lib.view();
            assert!(view.empty, "{tab:?} has an empty state");
            assert!(view.error.is_none(), "{tab:?} is not an error");
            assert!(!view.loading, "{tab:?} finished loading");

            lib.demo_error();
            let view = lib.view();
            assert!(view.error.is_some(), "{tab:?} has an error state");
            assert!(!view.empty && !view.no_matches, "{tab:?} shows the error, not another state");
        }
    }

    // Task 25: History and Uploads are logs YouTube Music keeps outside this app, so a
    // visit reads them again — songs played or uploaded on the phone show up instead of
    // the list a previous visit left behind ("history syncs").
    #[test]
    fn history_and_uploads_are_read_again_on_every_visit() {
        let mut lib = LibraryState::new();
        lib.on_logged_in(true);
        assert_eq!(lib.open(LibTab::History, &[]), Some(LibRequest::History));
        lib.on_history(&[]);
        assert_eq!(lib.open(LibTab::History, &[]), Some(LibRequest::History), "the log is re-read, not kept");
        lib.on_history(&[]);
        assert_eq!(lib.open(LibTab::Uploads, &[]), Some(LibRequest::Uploads));
        lib.on_uploads(&[]);
        assert_eq!(lib.open(LibTab::Uploads, &[]), Some(LibRequest::Uploads), "uploads too");
        // The other tabs still keep what they have: only their chip asks again.
        assert_eq!(lib.open(LibTab::Playlists, &[]), Some(LibRequest::Library));
        lib.on_library(&library_page(vec![], vec![], vec![], vec![]));
        assert_eq!(lib.open(LibTab::Playlists, &[]), None, "the grid keeps its first answer");
        assert_eq!(lib.select(LibTab::Playlists, &[]), Some(LibRequest::Library), "the chip refreshes");
    }

    // Task 25: the line under the Uploads tab, from the desktop's own upload report ids.
    #[test]
    fn the_upload_line_says_how_it_went() {
        assert_eq!(upload_finished(2, &[]), crate::tr!("status-upload-complete", count = 2));
        assert_eq!(upload_finished(1, &["b.mp3".to_owned()]), crate::tr!("status-upload-partial", count = 1, details = "b.mp3"));
        assert_eq!(
            upload_finished(0, &["a.mp3".to_owned(), "b.mp3".to_owned()]),
            crate::tr!("status-upload-failed", details = "a.mp3, b.mp3")
        );
    }

    #[test]
    fn a_failed_grid_list_names_its_own_error() {
        let mut lib = LibraryState::new();
        lib.on_logged_in(true);
        lib.open(LibTab::Playlists, &[]);
        lib.on_library(&Library {
            playlists: vec![],
            albums: vec![library_card("a1", "Moon")],
            artists: vec![],
            podcasts: vec![],
            playlists_failed: true,
            albums_failed: false,
            artists_failed: false,
        });
        let view = lib.view();
        assert_eq!(view.error.as_deref(), Some(crate::tr!("nav-playlists-failed")));
        lib.select(LibTab::Albums, &[]);
        assert!(lib.view().error.is_none());
        assert_eq!(lib.view().cards.len(), 1);
    }

    #[test]
    fn signing_out_drops_the_account_and_keeps_downloads() {
        let mut lib = LibraryState::new();
        lib.on_logged_in(true);
        lib.open(LibTab::Songs, &[]);
        let Some(LibRequest::Songs(load)) = lib.select(LibTab::Songs, &[]) else { panic!("songs") };
        lib.on_songs(load, &library_collection(crate::ytm::LIBRARY_SONGS, vec![track("a", "One", None)]));
        lib.open(LibTab::Downloads, &[track("d", "Saved", None)]);
        assert_eq!(lib.view().rows.len(), 1);

        lib.on_logged_in(false);
        let view = lib.view();
        assert!(!view.signed_out, "Downloads still shows its own list");
        assert_eq!(view.rows.len(), 1, "the local file list survives a sign-out");
        lib.select(LibTab::Playlists, &[]);
        assert!(lib.view().signed_out);
        assert!(lib.view().cards.is_empty(), "the account's lists went with the account");
    }

    #[test]
    fn the_filter_and_sort_apply_to_the_streamed_song_list_too() {
        let mut lib = LibraryState::new();
        lib.on_logged_in(true);
        let Some(LibRequest::Songs(load)) = lib.open(LibTab::Songs, &[]) else { panic!("songs") };
        lib.on_songs(
            load,
            &library_collection(
                crate::ytm::LIBRARY_SONGS,
                vec![track("a", "Zeta", None), track("b", "Alpha", None), track("c", "Moon", None)],
            ),
        );
        lib.cycle_sort();
        assert_eq!(lib.view().rows[0].title, "Alpha");
        lib.set_filter("moon");
        assert_eq!(lib.view().shown, 1);
        assert_eq!(lib.view().rows[0].title, "Moon");
    }

    // -------------------------------------------------------------- task 21: lyrics

    fn lyric_line(start: i32, dur: i32, text: &str) -> Line {
        Line { start, dur, text: text.into(), ..Default::default() }
    }

    fn lyric_set(provider: Provider, sync: Sync, lines: Vec<Line>) -> LyricsSet {
        LyricsSet { sources: vec![crate::lyrics::Lyrics { lines, sync, provider, language: None, songwriters: vec![] }] }
    }

    #[test]
    fn the_active_line_follows_the_clock_and_a_gap_is_instrumental() {
        let lines = vec![
            line_view(&lyric_line(0, 2000, "one")),
            line_view(&Line { start: 2000, dur: 3000, instrumental: true, ..Default::default() }),
            line_view(&lyric_line(5000, 2000, "two")),
        ];
        assert_eq!(active_line(&lines, 0.0), 0);
        assert_eq!(active_line(&lines, 1999.0), 0);
        assert_eq!(active_line(&lines, 2000.0), 1, "an instrumental gap is a line of its own");
        assert_eq!(active_line(&lines, 5001.0), 2);
        assert_eq!(active_line(&lines, -5.0), -1, "before the song nothing is active");
    }

    #[test]
    fn a_plain_source_is_the_plain_fallback_and_a_synced_one_has_lines() {
        let plain = lyric_set(Provider::LrclibPlain, Sync::None, vec![lyric_line(0, 0, "a"), lyric_line(0, 0, "b")]);
        let view = lyrics_view("v", &plain);
        assert!(!view.synced, "an unsynced source is the plain fallback");
        assert_eq!(view.lines.len(), 2);
        assert_eq!(view.plain, "a\nb", "the fallback joins the words");

        let synced = lyric_set(Provider::UnisonSynced, Sync::Line, vec![lyric_line(1000, 2000, "hello")]);
        let view = lyrics_view("v", &synced);
        assert!(view.synced);
        assert_eq!(view.lines[0].start_ms, 1000);
        assert_eq!(view.lines[0].end_ms, 3000);
        assert!(view.lines[0].words.is_empty(), "line-synced lines carry no word timings");
    }

    #[test]
    fn word_timings_are_carried_for_the_karaoke_sweep() {
        let line = Line {
            start: 0,
            dur: 1000,
            text: "hello world".into(),
            parts: vec![
                crate::lyrics::Part { start: 0, dur: 500, text: "hello ".into(), bg: false },
                crate::lyrics::Part { start: 500, dur: 500, text: "world".into(), bg: false },
            ],
            ..Default::default()
        };
        let set = lyric_set(Provider::UnisonRich, Sync::Word, vec![line]);
        let view = lyrics_view("v", &set);
        assert!(view.word_synced);
        assert_eq!(view.lines[0].words.len(), 2);
        assert_eq!(view.lines[0].words[1].start_ms, 500);
        assert_eq!(view.lines[0].words[1].end_ms, 1000);
    }

    #[test]
    fn opening_asks_once_and_a_new_song_replaces_the_old_lines() {
        let mut state = LyricsState::default();
        let first = track("a", "One", Some(100));
        assert!(state.set_open(true, Some(&first)).is_some(), "opening asks for the song");
        assert!(state.set_open(true, Some(&first)).is_none(), "a second open does not ask again");
        assert!(state.clock_view().loading);
        let set = lyric_set(Provider::UnisonSynced, Sync::Line, vec![lyric_line(0, 1000, "one")]);
        assert!(state.on_lyrics("a", &set));
        assert!(!state.clock_view().loading);
        // Reopening the same song is instant.
        state.set_open(false, None);
        assert!(state.set_open(true, Some(&first)).is_none());

        // A different song: the old lines go at once and the new ones are requested.
        state.set_open(false, None);
        let second = track("b", "Two", Some(100));
        assert!(state.set_open(true, Some(&second)).is_some());
        assert!(state.view().lines.is_empty(), "the previous song's words do not linger");
        assert!(!state.on_lyrics("a", &set), "an answer for the song the user left is dropped");
    }

    #[test]
    fn the_clock_glides_forward_and_snaps_on_a_seek() {
        let mut state = LyricsState::default();
        state.set_open(true, Some(&track("a", "One", Some(100))));
        state.on_lyrics("a", &lyric_set(Provider::UnisonSynced, Sync::Line, vec![lyric_line(0, 10000, "one")]));
        // Playing from 1000 ms, then the device reports the same block a moment later.
        state.tick(1000, true, 10.0);
        let a = state.clock_view().position_ms;
        state.tick(1000, true, 10.016);
        let b = state.clock_view().position_ms;
        assert!(b >= a, "the clock never steps back while playing");
        // A seek jumps rather than glides.
        state.tick(50_000, true, 10.05);
        assert_eq!(state.clock_view().active, 0, "the only line spans the seek target");
        assert!((state.clock_view().position_ms as i64 - 50_000).abs() < 50);
    }

    #[test]
    fn the_active_change_is_reported_once_per_line() {
        let mut state = LyricsState::default();
        state.set_open(true, Some(&track("a", "One", Some(100))));
        let lines = vec![lyric_line(0, 1000, "one"), lyric_line(1000, 1000, "two")];
        state.on_lyrics("a", &lyric_set(Provider::UnisonSynced, Sync::Line, lines));
        assert!(state.tick(0, false, 1.0), "the first line becomes active");
        assert!(!state.tick(100, false, 1.1), "same line: no re-centre");
        assert!(state.tick(1500, false, 1.2), "the next line becomes active");
    }
}
