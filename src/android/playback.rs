//! Android playback state (task 19): the queue, repeat and shuffle, the song playing, what
//! plays next and the radio that carries on at the end — the state half of the desktop's
//! `ui/playback.rs` (04 §6: ADAPT, "only the command source changes"). The commands are
//! the shared `Req`s, so nothing here is egui, JNI, Slint or the audio device.
//!
//! It is pure so the whole state machine runs in the host suite (02 §12): the methods return
//! the `Req`s to send and the generation to install, and the controller (which owns the
//! `Backend` and the `AudioHandle`) does the sending and the audio atomics. The queue engine
//! itself is the shared [`crate::queue::Queue`] the desktop already ran (moved out of `ui/`
//! in this task so both platforms run the same one).
//!
//! What it keeps between launches is the session file ([`FILE`], under `filesDir`): a
//! truncated copy of the queue around the song playing, so killing the app from recents and
//! opening it again comes back to the same queue at the same place (task 19's first
//! acceptance criterion). The file is not a secret, so it stays in `filesDir` and not in the
//! Keystore-wrapped `noBackupFilesDir` the vault uses (D16).

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::backend::Req;
use crate::model::{Target, Track};
use crate::queue::{Queue, Repeat};

/// The session file under `filesDir` a queue is saved to and restored from.
pub const FILE: &str = "queue.json";

/// A collection or artist asked to play, kept until its `Resp::PlayQueue` answers, so an
/// answer for something else (the user moved on) does not start it.
#[derive(Clone)]
struct Pending {
    target: Target,
    shuffled: bool,
}

/// The gapless next track staged into the engine behind the current generation (`stage_next`).
struct Staged {
    generation: u64,
    track: Track,
}

/// What is saved between launches so a killed app comes back to its queue at the same place.
#[derive(Serialize, Deserialize)]
struct Session {
    queue: Vec<Track>,
    index: usize,
    /// Shuffled: the order to go back to, so shuffle is still on after a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unshuffled: Option<Vec<String>>,
    /// Shuffled: the songs Smart shuffle mixed in, which shuffle going off takes out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mixed: Vec<String>,
    /// The repeat mode, as its declaration order (see [`repeat_code`]).
    #[serde(default)]
    repeat: u8,
    #[serde(default)]
    position_ms: u64,
    #[serde(default)]
    duration_ms: u64,
}

/// The state the controller reads for the now-playing UI (task 20): the song playing and
/// how the queue is set. The controller adds `playing` from the audio status, which this
/// state does not own.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct PlaybackView {
    pub has_queue: bool,
    /// The current song's YouTube id; the media session uses it to notice a track change
    /// (task 22) without comparing titles.
    pub track_id: String,
    pub title: String,
    pub artist: String,
    /// The album's name, for the media session's metadata (task 22); empty when none.
    pub album: String,
    /// A cover URL for the current song (the pipeline asks the CDN for a 640 px copy and
    /// the 64×64 blur from it), or `None` before a track.
    pub artwork: Option<String>,
    /// The engine is playing (set by the controller from `AudioStatus::playing`).
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub index: usize,
    pub len: usize,
    pub shuffled: bool,
    /// Repeat All or One: the button is lit.
    pub repeat_on: bool,
    /// Repeat One: the button shows the "1".
    pub repeat_one: bool,
    /// Task 25: the account has this song liked (false until a read or a write says
    /// otherwise), and the heart button exists at all (signed in, with a song).
    pub liked: bool,
    pub can_like: bool,
}

/// One song of the queue, in the shape the queue sheet binds (task 20).
#[derive(Clone, Debug, PartialEq)]
pub struct QueueItemView {
    pub title: String,
    pub artist: String,
    /// A 96 px cover URL for the row, or `None` when YouTube sent no artwork.
    pub artwork: Option<String>,
    /// This is the song playing: the sheet marks it.
    pub current: bool,
}

/// The Android play queue and everything around it. See the module doc.
pub struct Playback {
    queue: Queue,
    /// The generation of the play on screen; the engine's events carry it.
    generation: u64,
    gen_counter: u64,
    pending: Option<Pending>,
    /// A radio request is on the wire, so a second is not sent.
    radio_pending: bool,
    /// The last song ran out and radio's songs carry on when they come.
    ended: bool,
    staged: Option<Staged>,
    autoplay: bool,
    gapless: bool,
    hide_explicit: bool,
    /// Where to resume from when the current song is restored but not loaded yet.
    resume_at: Option<Duration>,
    duration_ms: u64,
}

impl Playback {
    pub fn new() -> Self {
        Self {
            queue: Queue::new(Repeat::Off),
            generation: 0,
            gen_counter: 0,
            pending: None,
            radio_pending: false,
            ended: false,
            staged: None,
            autoplay: true,
            gapless: true,
            hide_explicit: false,
            resume_at: None,
            duration_ms: 0,
        }
    }

    /// Applies the settings the queue depends on (task 17's file): autoplay's radio, gapless
    /// handoff, and whether explicit songs are hidden. Called at startup and on each change.
    pub fn set_settings(&mut self, autoplay: bool, gapless: bool, hide_explicit: bool) {
        self.autoplay = autoplay;
        self.gapless = gapless;
        if self.hide_explicit != hide_explicit {
            self.hide_explicit = hide_explicit;
            self.queue.hide_explicit = hide_explicit;
            self.queue.drop_explicit();
        }
    }

    /// The generation of the play on screen: the one the controller installs as `wanted_gen`.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The generation a staged gapless track was given, so the controller can clear it.
    pub fn staged(&self) -> Option<u64> {
        self.staged.as_ref().map(|s| s.generation)
    }

    /// Whether the queue has a song playing (or waiting to).
    pub fn playing_track(&self) -> Option<&Track> {
        self.queue.current()
    }

    /// Whether a play is still to be restored: the position a restored session waits at.
    pub fn resume_at(&self) -> Option<Duration> {
        self.resume_at
    }

    // ---------------------------------------------------------------- starting a queue

    /// The Play/Shuffle button of a collection or artist page: remember the target and
    /// whether it was shuffled, so the `Resp::PlayQueue` that answers starts it. The caller
    /// sends the `Req::PlayCollection` itself.
    pub fn begin(&mut self, target: Target, shuffled: bool) {
        self.pending = Some(Pending { target, shuffled });
    }

    /// The songs a `Req::PlayCollection` asked for are in. Starts them — shuffled or in
    /// order — and returns the `Req::Play` (and the prefetch that makes the next song
    /// instant). An answer for a target the user has moved on from is dropped.
    pub fn on_play_queue(&mut self, target: &Target, tracks: Vec<Track>) -> Vec<Req> {
        match self.pending.as_ref() {
            Some(p) if &p.target == target => {}
            _ => return Vec::new(),
        }
        let pending = self.pending.take().expect("checked above");
        let played = if pending.shuffled {
            self.queue.replace_shuffled(tracks, None)
        } else {
            self.queue.replace(tracks, 0, None)
        };
        if !played {
            return Vec::new();
        }
        self.start_current(Duration::ZERO, true)
    }

    /// Play a local list as the queue — the Library's Downloads (task 24). The songs are
    /// already on disk, so nothing is looked up; `start` is the tapped row. Plays are not
    /// reported: the phone may be offline, and a failed report is not a reason to stall the
    /// song. Returns the `Req::Play` and the prefetch.
    pub fn play_tracks(&mut self, tracks: Vec<Track>, start: usize) -> Vec<Req> {
        self.pending = None;
        if !self.queue.replace(tracks, start, None) {
            return Vec::new();
        }
        self.start_current(Duration::ZERO, false)
    }

    /// Next, or the end of a song: play the song after the current one. At the end of the
    /// queue with autoplay on, radio's next songs are asked for instead.
    pub fn next_track(&mut self) -> Vec<Req> {
        if !self.queue.advance() {
            return self.top_up();
        }
        self.start_current(Duration::ZERO, true)
    }

    /// Back to the song before the current one.
    pub fn prev(&mut self) -> Vec<Req> {
        if !self.queue.back() {
            return Vec::new();
        }
        self.start_current(Duration::ZERO, true)
    }

    /// The Shuffle button: on, or off putting the songs back in the order they had. The song
    /// playing goes on playing; only what comes next changes, so it is re-prefetched.
    pub fn toggle_shuffle(&mut self) -> Vec<Req> {
        self.queue.toggle_shuffle();
        self.clear_staged();
        self.prefetch_req().into_iter().collect()
    }

    /// The queue sheet's drag (task 20): song `from` let go on the row `to`. The song
    /// playing goes on playing wherever it lands; the prefetch follows the new next.
    /// `Queue::move_track` takes the gap between songs counted before the move, so a song
    /// moved down needs the gap after it. An out-of-range or no-op move returns nothing.
    pub fn move_to(&mut self, from: usize, to: usize) -> Vec<Req> {
        let len = self.queue.tracks.len();
        if from >= len || to >= len {
            return Vec::new();
        }
        let gap = if to > from { to + 1 } else { to };
        if !self.queue.move_track(from, gap) {
            return Vec::new();
        }
        self.clear_staged();
        self.prefetch_req().into_iter().collect()
    }

    /// The queue sheet's tap (task 20): play the song at `index`, starting it now.
    pub fn jump_to(&mut self, index: usize) -> Vec<Req> {
        if index >= self.queue.tracks.len() {
            return Vec::new();
        }
        self.queue.index = Some(index);
        self.start_current(Duration::ZERO, true)
    }

    /// The Repeat button: Off -> All -> One -> Off.
    pub fn cycle_repeat(&mut self) -> Repeat {
        self.queue.repeat = self.queue.repeat.next();
        self.clear_staged();
        self.queue.repeat
    }

    /// Every frame while playing: the song ran out. Repeat One replays it; otherwise the
    /// queue advances and radio carries on at the end.
    pub fn on_finished(&mut self, generation: u64) -> Vec<Req> {
        if generation != self.generation {
            return Vec::new();
        }
        if self.repeats_one() {
            return self.start_current(Duration::ZERO, false);
        }
        let reqs = self.next_track();
        self.ended = self.queue.at_end() && self.queue.fill.is_none();
        if self.ended {
            // The end may have been reached through `advance` returning false: ask now.
            let mut reqs2 = reqs;
            reqs2.extend(self.top_up());
            return reqs2;
        }
        reqs
    }

    /// The engine is near the end: stage the next track's decoder for gapless handoff.
    pub fn stage(&mut self, after: u64) -> Vec<Req> {
        if !self.gapless || after != self.generation {
            return Vec::new();
        }
        let Some(track) = self.queue.upcoming().cloned() else { return Vec::new() };
        let generation = self.alloc();
        let fallback_duration_ms = track.duration.map_or(0, |d| d as u64 * 1000);
        self.staged = Some(Staged { generation, track: track.clone() });
        vec![Req::StageNext { video_id: track.id, after, generation, song_of: None, fallback_duration_ms }]
    }

    /// The staged gapless track began playing seamlessly: advance the queue under it without
    /// opening the decoder again, and refresh what comes next.
    pub fn on_gapless_advanced(&mut self, generation: u64) -> Vec<Req> {
        let Some(staged) = self.staged.take().filter(|s| s.generation == generation) else {
            return Vec::new();
        };
        if !self.queue.advance() {
            return Vec::new();
        }
        self.queue.started();
        self.generation = generation;
        self.resume_at = None;
        self.ended = false;
        let mut reqs = vec![Req::GaplessStarted { video_id: staged.track.id.clone(), generation }];
        reqs.extend(self.top_up());
        if let Some(p) = self.prefetch_req() {
            reqs.push(p);
        }
        reqs
    }

    /// The radio a `Req::Radio` was asked for (autoplay's or Smart shuffle's). At the end of
    /// the queue the songs join it; Smart shuffle mixes them into what is still to come.
    pub fn on_radio(&mut self, seed: &str, tracks: Vec<Track>, smart: bool) -> Vec<Req> {
        if smart {
            if self.queue.shuffled() {
                self.queue.mix_in(tracks);
            }
            return Vec::new();
        }
        self.radio_pending = false;
        // For a queue since replaced: the one playing now gets its own.
        if !self.queue.tracks.iter().any(|t| t.id == seed) {
            return self.top_up();
        }
        let had = self.queue.tracks.len();
        self.queue.add_radio(seed, tracks);
        let grew = self.queue.tracks.len() > had;
        if std::mem::take(&mut self.ended) && grew {
            return self.next_track();
        }
        self.prefetch_req().into_iter().collect()
    }

    /// A play failed before the audio engine (a stream that would not resolve): the queue
    /// stays where it is, ready to try the song again. The controller logs the reason.
    pub fn on_play_error(&mut self, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        self.ended = self.queue.at_end();
        true
    }

    /// The prefetch for the song after the current one, when it is not staged already.
    pub fn prefetch(&self) -> Option<Req> {
        self.prefetch_req()
    }

    /// Play the current song from where a restored session left it (the mini player's Play
    /// on a queue that was not loaded yet). Empty when there is nothing waiting to resume.
    pub fn resume(&mut self) -> Vec<Req> {
        match self.resume_at.take() {
            Some(at) => self.start_current(at, false),
            None => Vec::new(),
        }
    }

    // --------------------------------------------------------------------- the session

    /// The session to save, or `None` when there is no song to come back to. `position_ms`
    /// and `duration_ms` come from the audio engine (this state holds neither).
    pub fn session_json(&self, position_ms: u64, duration_ms: u64) -> Option<String> {
        let (queue, index) = self.queue.saved()?;
        let session = Session {
            queue: queue.to_vec(),
            index,
            unshuffled: self.queue.saved_order(),
            mixed: self.queue.saved_mixed(),
            repeat: repeat_code(self.queue.repeat),
            position_ms,
            duration_ms,
        };
        serde_json::to_string(&session).ok()
    }

    /// Puts a saved session back, paused at its position without loading audio (a killed app
    /// comes back to the same queue, not to a song blaring out). Returns whether it took.
    pub fn restore(&mut self, json: &str) -> bool {
        let Ok(session) = serde_json::from_str::<Session>(json) else { return false };
        if session.queue.get(session.index).is_none() {
            return false;
        }
        self.queue.adopt(session.queue, session.index, session.unshuffled);
        self.queue.restore_mixed(session.mixed);
        self.queue.repeat = repeat_from_code(session.repeat);
        self.queue.hide_explicit = self.hide_explicit;
        self.generation = self.alloc();
        self.duration_ms = session.duration_ms;
        self.resume_at = Some(Duration::from_millis(session.position_ms));
        true
    }

    /// The current queue for the UI (task 20 binds it).
    pub fn view(&self, position_ms: u64) -> PlaybackView {
        let current = self.queue.current();
        PlaybackView {
            has_queue: current.is_some(),
            track_id: current.map_or_else(String::new, |t| t.id.clone()),
            title: current.map_or_else(String::new, |t| t.title.clone()),
            artist: current.map_or_else(String::new, |t| t.artist_line()),
            album: current.and_then(|t| t.album.as_ref()).map_or_else(String::new, |a| a.name.clone()),
            artwork: current.and_then(|t| crate::model::pick(&t.thumbs, 1024).map(|url| crate::model::sized(url, 1024))),
            playing: false,
            position_ms,
            duration_ms: self.duration_ms,
            index: self.queue.index.unwrap_or(0),
            len: self.queue.tracks.len(),
            shuffled: self.queue.shuffled(),
            repeat_on: self.queue.repeat != Repeat::Off,
            repeat_one: self.queue.repeat == Repeat::One,
            // The controller fills these from the heart's state (`Likes::view`); this
            // state does not own ratings (task 25).
            liked: false,
            can_like: false,
        }
    }

    /// The queue as the sheet draws it (task 20): every song, the one playing marked.
    /// The list is built on the UI thread from state only; no network and no audio.
    pub fn queue_items(&self) -> Vec<QueueItemView> {
        let current = self.queue.index;
        self.queue
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| QueueItemView {
                title: t.title.clone(),
                artist: t.artist_line(),
                artwork: crate::model::pick(&t.thumbs, crate::android::images::dp(48)).map(|url| crate::model::sized(url, crate::android::images::dp(48))),
                current: Some(i) == current,
            })
            .collect()
    }

    // ------------------------------------------------------------------------ internals

    /// The current song starts: returns the `Req::Play` (and the prefetch that follows).
    fn start_current(&mut self, at: Duration, report: bool) -> Vec<Req> {
        self.queue.started();
        self.clear_staged();
        self.resume_at = None;
        self.ended = false;
        let Some(track) = self.queue.current().cloned() else { return Vec::new() };
        self.generation = self.alloc();
        self.duration_ms = track.duration.map_or(0, |d| d as u64 * 1000);
        let generation = self.generation;
        let mut reqs = vec![Req::Play { video_id: track.id.clone(), generation, at, report, song_of: None, song: None }];
        reqs.extend(self.top_up());
        if let Some(p) = self.prefetch_req() {
            reqs.push(p);
        }
        reqs
    }

    /// Radio from the song playing, when autoplay is on and the queue is at its end. Only
    /// one is on the wire at a time; a playlist still coming in goes first.
    fn top_up(&mut self) -> Vec<Req> {
        if self.autoplay
            && !self.radio_pending
            && self.queue.fill.is_none()
            && self.queue.at_end()
            && self.queue.repeat != Repeat::All
            && let Some(t) = self.queue.current().cloned()
        {
            self.radio_pending = true;
            return vec![Req::Radio { seed: t.id, song_of: None, smart: false }];
        }
        Vec::new()
    }

    fn prefetch_req(&self) -> Option<Req> {
        let track = self.queue.upcoming()?;
        if self.staged.as_ref().is_some_and(|s| s.track.id == track.id) {
            return None;
        }
        Some(Req::Prefetch { video_id: track.id.clone(), song_of: None })
    }

    fn clear_staged(&mut self) {
        self.staged = None;
    }

    fn repeats_one(&self) -> bool {
        self.queue.repeat == Repeat::One && !self.queue.current().is_some_and(|t| self.hide_explicit && t.explicit)
    }

    fn alloc(&mut self) -> u64 {
        self.gen_counter += 1;
        self.gen_counter
    }
}

impl Default for Playback {
    fn default() -> Self {
        Self::new()
    }
}

/// The repeat mode as its declaration order, for the session file.
fn repeat_code(repeat: Repeat) -> u8 {
    repeat as u8
}

fn repeat_from_code(code: u8) -> Repeat {
    match code {
        1 => Repeat::All,
        2 => Repeat::One,
        _ => Repeat::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Target;

    fn track(id: &str) -> Track {
        Track { id: id.into(), title: format!("Song {id}"), artists: vec![crate::model::Link { name: "Artist".into(), id: None }], duration: Some(200), ..Default::default() }
    }

    fn songs(n: usize) -> Vec<Track> {
        (0..n).map(|i| track(&i.to_string())).collect()
    }

    /// The id the batch would play (its `Req::Play`), if any.
    fn played(reqs: &[Req]) -> Option<String> {
        reqs.iter().find_map(|r| match r {
            Req::Play { video_id, .. } => Some(video_id.clone()),
            _ => None,
        })
    }

    fn prefetch(reqs: &[Req]) -> Option<String> {
        reqs.iter().find_map(|r| match r {
            Req::Prefetch { video_id, .. } => Some(video_id.clone()),
            _ => None,
        })
    }

    fn started(p: &mut Playback, n: usize, shuffled: bool) -> Vec<Req> {
        p.begin(Target::Playlist("PL".into()), shuffled);
        p.on_play_queue(&Target::Playlist("PL".into()), songs(n))
    }

    #[test]
    fn a_queue_starts_and_prefetches_the_song_that_follows() {
        let mut p = Playback::new();
        let reqs = started(&mut p, 4, false);
        assert_eq!(played(&reqs).as_deref(), Some("0"));
        assert_eq!(prefetch(&reqs).as_deref(), Some("1"), "the next song is fetched ahead");
        // Next plays song 1 and prefetches song 2.
        let reqs = p.next_track();
        assert_eq!(played(&reqs).as_deref(), Some("1"));
        assert_eq!(prefetch(&reqs).as_deref(), Some("2"));
    }

    #[test]
    fn shuffle_plays_every_song_once_before_repeating() {
        let mut p = Playback::new();
        let first = started(&mut p, 40, false);
        assert_eq!(played(&first).as_deref(), Some("0"));
        p.toggle_shuffle();
        assert!(p.view(0).shuffled);
        // Walk the whole queue: every song once, none twice, then it stops (Repeat Off).
        let mut heard = vec![played(&first).unwrap()];
        while let Some(id) = played(&p.next_track()) {
            heard.push(id);
        }
        assert_eq!(heard.len(), 40, "every song plays before the queue runs out");
        let distinct: std::collections::HashSet<&String> = heard.iter().collect();
        assert_eq!(distinct.len(), 40, "no song repeats before the queue is exhausted");
    }

    #[test]
    fn turning_shuffle_off_puts_the_songs_back_in_order() {
        let mut p = Playback::new();
        started(&mut p, 8, true); // played shuffled
        assert!(p.view(0).shuffled);
        let playing = p.playing_track().unwrap().id.clone();
        p.toggle_shuffle();
        assert!(!p.view(0).shuffled);
        // The songs are back in the order they had, and the one playing stays playing.
        // (Checking the order, not advancing: a shuffled current song can legitimately
        // land last, where `next` would ask radio rather than play — which is correct.)
        let ids: Vec<String> = p.queue.tracks.iter().map(|t| t.id.clone()).collect();
        assert_eq!(ids, (0..8).map(|i| i.to_string()).collect::<Vec<_>>());
        assert_eq!(p.playing_track().unwrap().id, playing);
    }

    #[test]
    fn repeat_cycles_off_all_one_and_back() {
        let mut p = Playback::new();
        assert_eq!(p.cycle_repeat(), Repeat::All);
        assert_eq!(p.cycle_repeat(), Repeat::One);
        assert_eq!(p.cycle_repeat(), Repeat::Off);
    }

    #[test]
    fn at_the_end_autoplay_asks_for_radio() {
        let mut p = Playback::new();
        // A one-song queue is already at its end: starting it asks for radio to carry on.
        let reqs = started(&mut p, 1, false);
        assert!(reqs.iter().any(|r| matches!(r, Req::Radio { .. })), "autoplay tops the queue up");
        // A radio answer adds only new songs; the seed stays out.
        let _ = p.on_radio("0", vec![track("0"), track("x"), track("y")], false);
        let ids: Vec<&str> = p.queue.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["0", "x", "y"]);
        assert!(!p.radio_pending, "the answer clears the pending flag");
    }

    #[test]
    fn a_killed_app_comes_back_to_its_queue() {
        let mut p = Playback::new();
        started(&mut p, 30, false);
        p.toggle_shuffle();
        for _ in 0..5 {
            p.next_track();
        }
        let index_before = p.view(0).index;
        let id_before = p.playing_track().unwrap().id.clone();
        let json = p.session_json(1234, 200_000).expect("a queue is saved");

        // A fresh run of the app reads the file back.
        let mut restored = Playback::new();
        assert!(restored.restore(&json));
        assert!(restored.view(0).shuffled, "shuffle survives the restart");
        assert_eq!(restored.view(0).index, index_before);
        assert_eq!(restored.playing_track().unwrap().id, id_before, "the same song is on screen");
        assert_eq!(restored.resume_at(), Some(Duration::from_millis(1234)), "and at its place");
        // Turning shuffle off after a restart puts the songs back in order: the saved order
        // was kept.
        restored.toggle_shuffle();
        assert!(!restored.view(0).shuffled);
    }

    #[test]
    fn a_session_with_no_song_is_not_restored() {
        let mut p = Playback::new();
        assert!(!p.restore("{\"queue\":[],\"index\":0}"));
        assert!(!p.restore("not json"));
        assert!(!p.restore("{\"queue\":[{\"id\":\"a\"}],\"index\":5}"));
    }

    #[test]
    fn an_answer_for_another_target_does_not_start_it() {
        let mut p = Playback::new();
        p.begin(Target::Album("A".into()), false);
        let reqs = p.on_play_queue(&Target::Playlist("PL".into()), songs(3));
        assert!(reqs.is_empty(), "a #2 answer does not start over what was asked");
        assert!(p.playing_track().is_none());
    }

    #[test]
    fn the_queue_sheet_moves_a_song_and_keeps_the_one_playing() {
        let mut p = Playback::new();
        started(&mut p, 5, false);
        p.next_track(); // now playing "1"
        // Drag the first song down below the one playing (to index 2).
        let _ = p.move_to(0, 2);
        let ids: Vec<String> = p.queue.tracks.iter().map(|t| t.id.clone()).collect();
        assert_eq!(ids, ["1", "2", "0", "3", "4"]);
        assert_eq!(p.playing_track().unwrap().id, "1", "the song playing stays playing");
        assert!(p.move_to(1, 1).is_empty(), "a no-op move changes nothing");
        assert!(p.move_to(9, 0).is_empty(), "an out-of-range move changes nothing");
    }

    #[test]
    fn the_queue_sheet_marks_the_song_playing() {
        let mut p = Playback::new();
        started(&mut p, 3, false);
        let items = p.queue_items();
        assert_eq!(items.len(), 3);
        assert!(items[0].current, "the first song is the one playing");
        assert!(!items[1].current);
        assert_eq!(items[0].title, "Song 0");
    }

    #[test]
    fn a_queue_row_tap_plays_that_song() {
        let mut p = Playback::new();
        started(&mut p, 4, false);
        let reqs = p.jump_to(2);
        assert_eq!(played(&reqs).as_deref(), Some("2"));
        assert_eq!(p.playing_track().unwrap().id, "2");
        assert!(p.jump_to(9).is_empty(), "an out-of-range tap does nothing");
    }
}
