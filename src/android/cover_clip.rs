//! Animated covers on Android: the short looping clips Apple Music shows in place of some
//! albums' covers. The lookup (`canvas::find`) and the player (`video::Loop`, OpenH264 on
//! the CPU) are the desktop's own; this module only runs them for the song on Now Playing
//! and returns each due frame as plain RGBA, so it never names Slint.
//!
//! Nothing is asked of Apple unless the listener turned the setting on: the caller does not
//! start a [`CoverClip`] otherwise.

use std::sync::{Arc, Mutex};

use crate::model::{Link, Track};
use crate::video::Loop;

/// One frame of a clip, straight RGBA8, row-major, ready for `slint::Image::from_rgba8`.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

/// What the lookup thread found: still looking, no clip, or the clip's playlist.
type Found = Arc<Mutex<Option<Option<String>>>>;

/// The clip of one song. Drop it when the song changes or the cover goes off screen: the
/// decoding thread stops with it.
pub struct CoverClip {
    id: String,
    side: u32,
    http: reqwest::Client,
    found: Found,
    player: Option<Loop>,
    /// No clip, or it failed: the still cover stays.
    settled: bool,
}

impl CoverClip {
    /// Starts looking for `track`'s clip. `side`: the cover's size in px, which picks the
    /// rendition and the frames' size (decoding costs about as much as the pixels).
    pub fn start(track: Track, side: u32) -> Self {
        let http = reqwest::Client::new();
        let found: Found = Arc::new(Mutex::new(None));
        let id = track.id.clone();
        let (lookup_http, slot) = (http.clone(), found.clone());
        let spawned = std::thread::Builder::new().name("cover clip lookup".into()).spawn(move || {
            let clip = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt.block_on(crate::canvas::find(&lookup_http, crate::android::platform::data_dir(), &track)),
                Err(e) => {
                    log::warn!("animated cover: no runtime: {e}");
                    None
                }
            };
            *slot.lock().unwrap() = Some(clip);
        });
        let settled = spawned.is_err();
        Self { id, side: side.max(64), http, found, player: None, settled }
    }

    /// The song this is for.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The frame due at `now` (s), if a newer one is. Paused, the clip holds.
    pub fn poll(&mut self, now: f64, playing: bool) -> Option<Rgba> {
        if self.settled {
            return None;
        }
        if self.player.is_none() {
            match self.found.lock().unwrap().clone() {
                None => return None,
                Some(None) => {
                    self.settled = true;
                    return None;
                }
                Some(Some(url)) => self.player = Some(Loop::start(url, self.http.clone(), self.side)),
            }
        }
        let player = self.player.as_mut()?;
        if player.failed() {
            self.player = None;
            self.settled = true;
            return None;
        }
        let frame = player.take_due(now, playing)?;
        let [width, height] = frame.image.size;
        let mut bytes = Vec::with_capacity(width * height * 4);
        for pixel in &frame.image.pixels {
            bytes.extend_from_slice(&pixel.to_array());
        }
        Some(Rgba { width: width as u32, height: height as u32, bytes })
    }
}

/// The track the lookup matches on, from the three strings Now Playing has: Apple's search
/// takes the title, the first artist and the album.
pub fn track_for_lookup(id: &str, title: &str, artist_line: &str, album: &str) -> Track {
    Track {
        id: id.to_owned(),
        title: title.to_owned(),
        artists: artist_line.split(", ").filter(|a| !a.is_empty()).map(|name| Link { name: name.to_owned(), id: None }).collect(),
        album: Some(album).filter(|a| !a.is_empty()).map(|name| Link { name: name.to_owned(), id: None }),
        ..Track::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lookup_track_has_the_first_artist_and_the_album() {
        let t = track_for_lookup("x", "Song", "A, B", "Album");
        assert_eq!(t.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        assert_eq!(t.album.map(|a| a.name), Some("Album".to_owned()));
        assert!(track_for_lookup("x", "Song", "", "").album.is_none());
    }
}
