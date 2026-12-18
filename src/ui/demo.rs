//! Local screenshot demo (YTM_DEMO=1): fake Home, album and queue so the UI can be
//! rendered without YouTube Music. Art comes from http://127.0.0.1:8099/a<N>.png.
use super::{App, Page};
use crate::backend::{Collection, Resp};
use crate::model::{Card, Chip, Link, Shelf, ShelfKind, Target, Thumb, Track};
use crate::ytm::HomePage;

fn thumbs(i: usize) -> Vec<Thumb> {
    let url = format!("http://127.0.0.1:8099/a{}.png", i % 6);
    vec![Thumb { url, width: 640, height: 640 }]
}

fn track(i: usize, title: &str, artist: &str, album: &str, secs: u32) -> Track {
    Track {
        id: format!("demo{i}"),
        title: title.into(),
        artists: vec![Link { name: artist.into(), id: Some("UCdemo".into()) }],
        album: Some(Link { name: album.into(), id: Some("MPREdemo".into()) }),
        duration: Some(secs),
        thumbs: thumbs(i),
        ..Track::default()
    }
}

fn songs() -> Vec<Track> {
    vec![
        track(0, "Blinding Lights", "The Weeknd", "After Hours", 200),
        track(1, "Save Your Tears", "The Weeknd", "After Hours", 215),
        track(2, "Levitating", "Dua Lipa", "Future Nostalgia", 203),
        track(3, "Good 4 U", "Olivia Rodrigo", "SOUR", 178),
        track(4, "Starboy", "The Weeknd", "Starboy", 230),
        track(5, "Heat Waves", "Glass Animals", "Dreamland", 238),
        track(6, "As It Was", "Harry Styles", "Harry's House", 167),
        track(7, "Stay", "The Kid LAROI", "F*CK LOVE 3", 141),
    ]
}

fn cards(n: usize, kind: &str) -> Vec<Card> {
    (0..n)
        .map(|i| Card {
            title: format!("{kind} {}", i + 1),
            subtitle: ["Playlist • YouTube Music", "Album • The Weeknd", "Mix • Dua Lipa, Doja Cat"][i % 3].into(),
            thumbs: thumbs(i + 2),
            target: Target::Playlist(format!("PLdemo{i}")),
            round: false,
            links: vec![],
        })
        .collect()
}

impl App {
    /// Called every frame; injects once, after the UI has had a few frames to start.
    pub(super) fn demo(&mut self, frame: u64) {
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if std::env::var_os("YTM_DEMO").is_none() || frame < 20 || DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let chips = ["Relax", "Energize", "Workout", "Commute", "Focus", "Party"]
            .iter()
            .map(|t| Chip { title: (*t).into(), params: Some((*t).into()), selected: false })
            .collect();
        let shelves = vec![
            Shelf { title: "Listen again".into(), strapline: Some("GRAPE JUICE".into()), strap_thumb: None, own: false, kind: ShelfKind::Cards(cards(8, "Mix")) },
            Shelf { title: "Quick picks".into(), strapline: None, strap_thumb: None, own: false, kind: ShelfKind::Songs { tracks: songs(), rows: 4 } },
            Shelf { title: "Your mixes".into(), strapline: None, strap_thumb: None, own: false, kind: ShelfKind::Cards(cards(8, "Daily mix")) },
        ];
        self.on_resp(Resp::Home(HomePage { chips, shelves, continuation: None }), 0.0);
        let album = Collection {
            id: "MPREdemo".into(),
            is_album: true,
            save_id: None,
            title: "After Hours".into(),
            subtitle: "Album • The Weeknd • 2020".into(),
            artists: vec![Link { name: "The Weeknd".into(), id: Some("UCdemo".into()) }],
            description: None,
            thumbs: thumbs(2),
            tracks: songs(),
            set_ids: vec![None; 8],
            count: Some(8),
            owned: false,
            sorts: vec![],
        };
        self.on_resp(Resp::Collection { load: 0, c: album, more: false }, 0.0);
        self.play_list(songs(), 0);
        match std::env::var("YTM_DEMO_VIEW").as_deref() {
            Ok("album") => self.page = Page::Album("MPREdemo".into()),
            Ok("now") | Ok("lyrics") => self.np_open = true,
            _ => self.page = Page::Home,
        }
    }
}
