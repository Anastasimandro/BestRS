//! Local screenshot demo (YTM_DEMO=1): fake Home, albums, queue, lyrics, search, library and
//! artist so the UI can be rendered without YouTube Music. Art comes from
//! http://127.0.0.1:8099/a<N>.png (albums) and p<N>.png (artists). The song titles are real
//! but the covers and the lyrics are made up for the screenshots.
use super::{App, LibTab, Page};
use crate::backend::{Collection, Library, Resp, SearchResults};
use crate::lyrics::{Line, Lyrics, LyricsSet, Part, Provider, Sync};
use crate::model::{Card, Chip, Link, Shelf, ShelfKind, Target, Thumb, Track};
use crate::ytm::HomePage;

const ALBUMS: [(&str, &str, u32); 12] = [
    ("After Hours", "The Weeknd", 2020),
    ("Future Nostalgia", "Dua Lipa", 2020),
    ("SOUR", "Olivia Rodrigo", 2021),
    ("Harry's House", "Harry Styles", 2022),
    ("Dreamland", "Glass Animals", 2020),
    ("Planet Her", "Doja Cat", 2021),
    ("Happier Than Ever", "Billie Eilish", 2021),
    ("Currents", "Tame Impala", 2015),
    ("AM", "Arctic Monkeys", 2013),
    ("Random Access Memories", "Daft Punk", 2013),
    ("DAMN.", "Kendrick Lamar", 2017),
    ("SOS", "SZA", 2022),
];

/// (title, album index, seconds)
const SONGS: [(&str, usize, u32); 24] = [
    ("Blinding Lights", 0, 200),
    ("Save Your Tears", 0, 215),
    ("Levitating", 1, 203),
    ("Don't Start Now", 1, 183),
    ("Good 4 U", 2, 178),
    ("drivers license", 2, 242),
    ("As It Was", 3, 167),
    ("Late Night Talking", 3, 177),
    ("Heat Waves", 4, 238),
    ("Tangerine", 4, 191),
    ("Kiss Me More", 5, 208),
    ("Need To Know", 5, 210),
    ("Happier Than Ever", 6, 298),
    ("NDA", 6, 195),
    ("The Less I Know The Better", 7, 216),
    ("Let It Happen", 7, 467),
    ("Do I Wanna Know?", 8, 272),
    ("R U Mine?", 8, 201),
    ("Get Lucky", 9, 369),
    ("Instant Crush", 9, 337),
    ("HUMBLE.", 10, 177),
    ("DNA.", 10, 185),
    ("Kill Bill", 11, 153),
    ("Snooze", 11, 201),
];

fn art(prefix: &str, i: usize, n: usize) -> Vec<Thumb> {
    vec![Thumb { url: format!("http://127.0.0.1:8099/{prefix}{}.png", i % n), width: 800, height: 800 }]
}

fn song(i: usize) -> Track {
    let (title, album, secs) = SONGS[i % SONGS.len()];
    let (album_name, artist, _) = ALBUMS[album];
    Track {
        id: format!("demo{i}"),
        title: title.into(),
        artists: vec![Link { name: artist.into(), id: Some(format!("UCdemo{album}")) }],
        album: Some(Link { name: album_name.into(), id: Some(format!("MPREdemo{album}")) }),
        duration: Some(secs),
        thumbs: art("a", album, 12),
        track_nr: Some((i / 2 % 12 + 1) as u16),
        explicit: matches!(title, "HUMBLE." | "DNA." | "Need To Know"),
        ..Track::default()
    }
}

fn songs(range: impl Iterator<Item = usize>) -> Vec<Track> {
    range.map(song).collect()
}

fn album_card(a: usize) -> Card {
    let (title, artist, year) = ALBUMS[a];
    Card {
        title: title.into(),
        subtitle: format!("Album • {artist} • {year}"),
        thumbs: art("a", a, 12),
        target: Target::Album(format!("MPREdemo{a}")),
        round: false,
        links: vec![Link { name: artist.into(), id: Some(format!("UCdemo{a}")) }],
    }
}

fn mix_card(i: usize, title: &str, sub: &str) -> Card {
    Card { title: title.into(), subtitle: sub.into(), thumbs: art("a", i, 12), target: Target::Playlist(format!("PLdemo{i}")), round: false, links: vec![] }
}

fn artist_card(i: usize) -> Card {
    let (_, artist, _) = ALBUMS[i];
    Card {
        title: artist.into(),
        subtitle: "Artist".into(),
        thumbs: art("p", i, 4),
        target: Target::Artist(format!("UCdemo{i}")),
        round: true,
        links: vec![],
    }
}

fn collection(a: usize) -> Collection {
    let (title, artist, year) = ALBUMS[a];
    let tracks: Vec<Track> = (0..SONGS.len()).filter(|i| SONGS[*i].1 == a).map(song).collect();
    let n = tracks.len();
    Collection {
        id: format!("MPREdemo{a}"),
        is_album: true,
        save_id: None,
        title: title.into(),
        subtitle: format!("Album • {artist} • {year}"),
        artists: vec![Link { name: artist.into(), id: Some(format!("UCdemo{a}")) }],
        description: Some(format!("{title} is the studio album by {artist}, released in {year}.")),
        thumbs: art("a", a, 12),
        tracks,
        set_ids: vec![None; n],
        count: Some(n as u64),
        owned: false,
        sorts: vec![],
    }
}

fn lyrics() -> LyricsSet {
    let text = [
        "I've been driving through the night",
        "Chasing city lights",
        "Every red light feels like a sign",
        "That you're still on my mind",
        "So tell me, are we running out of time",
        "Or is this the start of something right",
        "Hold me close until the morning comes",
        "We'll be dancing till the stars are gone",
        "I can see it in your eyes tonight",
        "Everything is going to be alright",
        "Turn the radio up and sing along",
        "Nothing here is ever going wrong",
    ];
    let mut t = 6_000;
    let mut lines = vec![];
    for s in text {
        let words: Vec<&str> = s.split(' ').collect();
        let each = 380;
        let parts = words
            .iter()
            .enumerate()
            .map(|(k, w)| Part { start: t + k as i32 * each, dur: each, text: if k + 1 < words.len() { format!("{w} ") } else { (*w).to_owned() }, bg: false })
            .collect();
        let dur = words.len() as i32 * each;
        lines.push(Line { start: t, dur, text: s.into(), parts, agent: Some("v1".into()), instrumental: false, translations: vec![], romanization: None, timed_roman: vec![] });
        t += dur + 600;
    }
    let l = Lyrics { lines, sync: Sync::Word, provider: Provider::BLyricsRich, language: Some("en".into()), songwriters: vec![] };
    LyricsSet { sources: vec![l] }
}

impl App {
    /// Called every frame; injects once, after the UI has had a few frames to start.
    pub(super) fn demo(&mut self, frame: u64) {
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if std::env::var_os("YTM_DEMO").is_none() || frame < 20 || DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let chips = ["Relax", "Energize", "Workout", "Commute", "Focus", "Party", "Sad", "Romance"]
            .iter()
            .map(|t| Chip { title: (*t).into(), params: Some((*t).into()), selected: false })
            .collect();
        let mixes = ["Chill Vibes", "Late Night Drive", "Gym Beats", "Focus Flow", "Summer Hits", "Throwback"];
        let shelves = vec![
            Shelf {
                title: "Listen again".into(),
                strapline: Some("GRAPE JUICE".into()),
                strap_thumb: None,
                own: false,
                kind: ShelfKind::Cards((0..8).map(album_card).collect()),
            },
            Shelf { title: "Quick picks".into(), strapline: None, strap_thumb: None, own: false, kind: ShelfKind::Songs { tracks: songs(0..12), rows: 4 } },
            Shelf {
                title: "Your mixes".into(),
                strapline: None,
                strap_thumb: None,
                own: false,
                kind: ShelfKind::Cards(mixes.iter().enumerate().map(|(i, m)| mix_card(i + 3, m, "Playlist • YouTube Music")).collect()),
            },
            Shelf { title: "Similar artists".into(), strapline: Some("BECAUSE YOU LISTENED TO".into()), strap_thumb: None, own: false, kind: ShelfKind::Cards((0..8).map(artist_card).collect()) },
        ];
        self.on_resp(Resp::Home(HomePage { chips, shelves, continuation: None }), 0.0);
        for a in 0..ALBUMS.len() {
            let id = format!("MPREdemo{a}");
            if let Some(start) = self.lists.load(&id, true, false) {
                self.on_resp(Resp::Collection { load: start.load, c: collection(a), more: false }, 0.0);
            }
        }
        self.on_resp(
            Resp::Library(Library {
                playlists: (0..8).map(|i| mix_card(i, ["Liked Music", "Road trip", "Study", "Workout", "Sunday", "Party", "Throwbacks", "Focus"][i], "Playlist • You")).collect(),
                albums: (0..12).map(album_card).collect(),
                podcasts: vec![],
                artists: (0..12).map(artist_card).collect(),
                playlists_failed: false,
                albums_failed: false,
                artists_failed: false,
            }),
            0.0,
        );
        self.on_resp(
            Resp::Search(SearchResults {
                query: "the weeknd".into(),
                scope: crate::ytm::Scope::default(),
                tracks: songs(0..6),
                videos: vec![],
                albums: (0..4).map(album_card).collect(),
                artists: (0..3).map(artist_card).collect(),
                playlists: vec![],
                podcasts: vec![],
                episodes: vec![],
            }),
            0.0,
        );
        self.play_list(songs(0..12), 0);
        self.on_resp(Resp::Lyrics { video_id: "demo0".into(), lyrics: lyrics() }, 0.0);
        match std::env::var("YTM_DEMO_VIEW").as_deref() {
            Ok("album") => self.page = Page::Album("MPREdemo0".into()),
            Ok("library") => self.page = Page::Library(LibTab::Albums),
            Ok("search") => self.page = Page::Search("the weeknd".into()),
            Ok("now") | Ok("lyrics") => self.np_open = true,
            _ => self.page = Page::Home,
        }
    }
}
