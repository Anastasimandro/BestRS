//! The Now Playing heart (task 25): reading the signed-in account's rating for the song
//! on screen, and liking or unliking it from the phone.
//!
//! This is the Android half of the desktop's `ui/ratings.rs` (04 §6: EXTRACT), reduced to
//! what a phone needs. The desktop draws ratings on every visible row, holds the unlike
//! button for a configurable time and dims disliked songs; none of that exists here (no
//! hover on touch, no row icons in v1). What is kept is the part the acceptance criteria
//! name: **the like is reflected instantly and persists**.
//!
//! - *Instantly:* [`Likes::toggle`] flips the local state before any request leaves, so
//!   the heart changes on the next frame and never waits for the network.
//! - *Persists:* the answer comes back from the account (`Resp::SongRating` on a song
//!   change, `Resp::Liked`/`Resp::LikedMany` on a write), so reopening the song or
//!   restarting the app shows what YouTube Music stored, not what this session did.
//!
//! The ordering rule the desktop's `Ratings` also has: **a tap outranks a read**. A read
//! still on the wire when the user taps is dropped, so a stale answer can never undo the
//! finger. Pure state — it returns the `Req`s and never touches the backend — so it is
//! compiled for the host and tested in the normal suite (02 §12).

use crate::backend::Req;
use crate::ytm::SongRating;

/// The heart's state for the song on screen. One song at a time: the Now Playing
/// overlay is the only surface with a like in v1.
#[derive(Default, Debug)]
pub struct Likes {
    /// The song this state is about, already reduced to the id a like is sent for (the
    /// music video when a song stands in for one, as the desktop's `rating_id` does).
    id: String,
    liked: bool,
    /// A read or a write has the truth for `id`; until then the heart shows "not liked"
    /// rather than asking on every frame.
    known: bool,
    /// The read's round: an answer for an older one is stale and dropped.
    round: u64,
    /// A read for `id` is on the wire.
    reading: bool,
    /// A write for `id` is on the wire. While it is, reads are dropped (the write's own
    /// answer confirms) and a failure rolls the heart back to what it was.
    writing: bool,
    /// The read failed (no session, timeout, refusal). Not asked again for this song:
    /// without this the bridge would re-ask every 33 ms tick until it succeeded.
    failed: bool,
}

impl Likes {
    pub fn new() -> Self {
        Self::default()
    }

    /// The song on screen changed (or the first one started): everything about the old
    /// one is forgotten, so the new heart starts from the account's own answer.
    fn focus(&mut self, id: &str) {
        if self.id != id {
            self.id = id.to_owned();
            self.liked = false;
            self.known = false;
            self.round = 0;
            self.reading = false;
            self.writing = false;
            self.failed = false;
        }
    }

    /// The song on screen: ask for its stored rating once. Returns the request to send,
    /// or `None` when there is nothing to ask — no song, signed out, already known, a
    /// read or a write on the wire, or the one retry this song gets already spent.
    pub fn ensure(&mut self, id: &str, signed_in: bool) -> Option<Req> {
        self.focus(id);
        if !signed_in || id.is_empty() || self.known || self.reading || self.writing || self.failed {
            return None;
        }
        self.round += 1;
        self.reading = true;
        Some(Req::SongRating { video_id: self.id.clone(), round: self.round })
    }

    /// The heart tapped: flip it at once (the next frame shows it) and send the like.
    /// Signed out or with no song, nothing happens — the button does not exist then.
    pub fn toggle(&mut self, id: &str, signed_in: bool) -> Option<Req> {
        self.focus(id);
        if !signed_in || id.is_empty() {
            return None;
        }
        self.liked = !self.liked;
        self.known = true;
        // A read still on the wire is now stale: its answer must not undo the tap.
        self.reading = false;
        self.writing = true;
        self.failed = false;
        Some(Req::Like { video_id: self.id.clone(), like: self.liked })
    }

    /// The account's rating for a song came back. Stale rounds, other songs and reads
    /// the tap cancelled are dropped; a missing answer is remembered as a failure so the
    /// same song is not asked again every frame.
    pub fn on_song_rating(&mut self, id: &str, round: u64, rating: Option<SongRating>) {
        if id != self.id || !self.reading || round != self.round {
            return;
        }
        self.reading = false;
        if self.writing {
            // The tap's own confirmation outranks this read.
            return;
        }
        match rating {
            Some(rating) => {
                self.liked = rating == SongRating::Like;
                self.known = true;
            }
            None => self.failed = true,
        }
    }

    /// YouTube Music took the like (or the unlike): the optimistic state is now the
    /// account's. Another song's confirmation is not this heart's business.
    pub fn on_liked(&mut self, id: &str, like: bool) {
        if id != self.id {
            return;
        }
        self.liked = like;
        self.known = true;
        self.writing = false;
    }

    /// The like was refused: the heart comes back to what it was before the tap, so the
    /// screen never claims a like the account does not have.
    pub fn on_liked_failed(&mut self, id: &str, like: bool) {
        if id != self.id || !self.writing {
            return;
        }
        self.liked = !like;
        self.writing = false;
    }

    /// What the button draws: whether the song is liked, and whether the button exists
    /// at all (signed in, with a song on screen).
    pub fn view(&self, current_id: &str, signed_in: bool) -> (bool, bool) {
        let can_like = signed_in && !current_id.is_empty();
        if current_id != self.id {
            return (false, can_like);
        }
        (self.liked && self.known, can_like)
    }
}

/// The id a like is sent for: the music video a song stands in for when it has one, so
/// the like lands where Liked Music lists it (the desktop's `rating_id`, kept identical).
pub fn rating_id(track: &crate::model::Track) -> String {
    track.stands_for.as_deref().filter(|id| !id.is_empty()).unwrap_or(&track.id).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_is_read_once_and_then_shows_the_accounts_answer() {
        let mut likes = Likes::new();
        match likes.ensure("song", true) {
            Some(Req::SongRating { video_id, round }) => {
                assert_eq!(video_id, "song");
                assert_eq!(round, 1);
            }
            _ => panic!("the first pass asks for the rating"),
        }
        assert!(likes.ensure("song", true).is_none(), "a read on the wire is not sent again");

        likes.on_song_rating("song", 1, Some(SongRating::Like));
        assert_eq!(likes.view("song", true), (true, true));
        assert!(likes.ensure("song", true).is_none(), "a known song is not asked again");
    }

    #[test]
    fn the_tap_is_shown_at_once_and_the_confirmation_keeps_it() {
        let mut likes = Likes::new();
        likes.ensure("song", true);
        match likes.toggle("song", true) {
            Some(Req::Like { video_id, like }) => {
                assert_eq!(video_id, "song");
                assert!(like, "the first tap likes");
            }
            _ => panic!("the tap sends a like"),
        }
        // Instant: the state is already the new one before any answer exists.
        assert_eq!(likes.view("song", true), (true, true), "reflected instantly");

        // A read that was already on the wire must not undo the tap...
        likes.on_song_rating("song", 1, Some(SongRating::Indifferent));
        assert!(likes.view("song", true).0, "a stale read cannot undo the tap");
        // ...and the account's own confirmation lands as it was.
        likes.on_liked("song", true);
        assert!(likes.view("song", true).0, "the account's confirmation lands");

        // The next tap unlikes, and the failure of that unlike brings the heart back.
        likes.toggle("song", true);
        assert!(!likes.view("song", true).0, "unliking is instant too");
        likes.on_liked_failed("song", false);
        assert!(likes.view("song", true).0, "a refused unlike comes back as liked");
    }

    #[test]
    fn a_read_that_fails_is_not_asked_again_for_the_same_song() {
        let mut likes = Likes::new();
        assert!(likes.ensure("song", true).is_some());
        likes.on_song_rating("song", 1, None);
        assert_eq!(likes.view("song", true), (false, true), "an unknown rating shows as not liked");
        assert!(likes.ensure("song", true).is_none(), "one retry per song, not one per frame");
        // A song change starts over.
        assert!(likes.ensure("other", true).is_some());
    }

    #[test]
    fn another_songs_answer_or_round_is_not_this_heart() {
        let mut likes = Likes::new();
        likes.ensure("song", true);
        likes.on_song_rating("other", 1, Some(SongRating::Like));
        assert!(!likes.view("song", true).0, "another song's rating is dropped");
        likes.on_song_rating("song", 9, Some(SongRating::Like));
        assert!(!likes.view("song", true).0, "a stale round is dropped");
        likes.on_song_rating("song", 1, Some(SongRating::Like));
        assert!(likes.view("song", true).0, "the current round lands");
        likes.on_liked("other", true);
        assert!(likes.view("song", true).0, "another song's write is dropped");
    }

    #[test]
    fn a_new_song_forgets_the_previous_heart() {
        let mut likes = Likes::new();
        likes.ensure("first", true);
        likes.on_song_rating("first", 1, Some(SongRating::Like));
        assert!(likes.view("first", true).0, "the old song's heart is known");

        assert!(likes.ensure("second", true).is_some(), "the new song is read");
        assert_eq!(likes.view("second", true), (false, true), "the old heart does not follow");
        // A late answer for the old song changes nothing.
        likes.on_song_rating("first", 1, Some(SongRating::Like));
        assert!(!likes.view("second", true).0, "the old song's rating does not follow");
    }

    #[test]
    fn signed_out_there_is_no_heart_and_no_request() {
        let mut likes = Likes::new();
        assert!(likes.ensure("song", false).is_none());
        assert!(likes.toggle("song", false).is_none());
        assert_eq!(likes.view("song", false), (false, false));
        assert_eq!(likes.view("", true), (false, false), "no song, no button");
        assert!(likes.ensure("", true).is_none());
    }

    #[test]
    fn the_like_goes_to_the_video_a_song_stands_in_for() {
        let song = crate::model::Track { id: "audio".into(), stands_for: Some("video".into()), ..Default::default() };
        assert_eq!(rating_id(&song), "video");
        let plain = crate::model::Track { id: "audio".into(), stands_for: None, ..Default::default() };
        assert_eq!(rating_id(&plain), "audio");
        let empty = crate::model::Track { id: "audio".into(), stands_for: Some(String::new()), ..Default::default() };
        assert_eq!(rating_id(&empty), "audio");
    }

    #[test]
    fn the_requests_are_the_ones_the_backend_answers() {
        let mut likes = Likes::new();
        assert!(matches!(likes.ensure("s", true), Some(Req::SongRating { .. })));
        likes.on_song_rating("s", 1, Some(SongRating::Indifferent));
        assert!(matches!(likes.toggle("s", true), Some(Req::Like { like: true, .. })));
    }
}
