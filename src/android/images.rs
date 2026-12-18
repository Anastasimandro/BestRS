//! The Android image pipeline (task 11): download, decode at screen size, cache in
//! memory and on disk, and the precomputed artwork blur of 07 §3.
//!
//! Slint has no custom shaders (D6), so a blur cannot be drawn: it is computed once, on
//! the backend's worker thread, and handed to Slint as a `slint::Image` by the cdylib.
//! This module never names Slint — it returns plain RGBA pixels — so it compiles for the
//! host too and its pure half (decode, blur) is tested in the normal suite (02 §12) while
//! the download/cache half is Android-only.
//!
//! Nothing here talks to the network on the UI thread: `get` only reads the cache and
//! asks the backend's runtime for the rest, exactly as `src/images.rs` does on the
//! desktop. The UI is repainted when `take_dirty` says a picture arrived.

use std::sync::atomic::{AtomicU32, Ordering};

use image::imageops::FilterType;

/// The screen's density in tenths (3.0 → 30), written once the window exists. Covers are
/// requested and decoded at the pixels they are drawn at, not at their size in dp: a
/// 152 dp card on a 3× phone needs ~456 px, and 144 looked soft.
static DENSITY_TENTHS: AtomicU32 = AtomicU32::new(30);

/// Records the window's scale factor for [`dp`].
pub fn set_density(scale: f32) {
    DENSITY_TENTHS.store((scale.clamp(1.0, 4.0) * 10.0).round() as u32, Ordering::Relaxed);
}

/// `len` device-independent pixels as physical pixels, at least 1 and at most 1280.
pub fn dp(len: u32) -> u32 {
    (len * DENSITY_TENTHS.load(Ordering::Relaxed)).div_ceil(10).clamp(1, 1280)
}

/// A decoded picture, ready for `slint::Image::from_rgba8`: straight RGBA8, row-major.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Decoded {
    /// Only the Android memory cache measures pictures; the host tests do not, so this
    /// is not compiled (and cannot warn as dead code) on the host.
    #[cfg(target_os = "android")]
    fn byte_size(&self) -> usize {
        self.rgba.len()
    }
}

/// Decodes `bytes` and centre-crops/rescales it to a square of `px` pixels, the size it
/// is drawn at. Asking the CDN for a matching size (`model::sized`) keeps the download
/// small; this step makes the decode deterministic whatever it answers with.
pub fn decode_at(bytes: &[u8], px: u32) -> Option<Decoded> {
    let image = image::load_from_memory(bytes).ok()?;
    let side = px.max(1);
    let resized = image.resize_to_fill(side, side, FilterType::Triangle).to_rgba8();
    Some(Decoded { width: resized.width(), height: resized.height(), rgba: resized.into_raw() })
}

/// The Now Playing background of 07 §3.3: downscale to 64×64, three horizontal+vertical
/// box-blur passes at radius 6, saturation ×1.4, darken 20 %. Cached per track by the
/// pipeline, so it costs nothing per frame. The album header and queue sheet reuse it.
pub fn blur(bytes: &[u8]) -> Option<Decoded> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(blur_pixels(&image))
}

fn blur_pixels(image: &image::RgbaImage) -> Decoded {
    const SIDE: usize = 64;
    let small = image::imageops::resize(image, SIDE as u32, SIDE as u32, FilterType::Triangle);
    let mut pixels: Vec<[f32; 3]> =
        small.pixels().map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    for _ in 0..3 {
        pixels = box_blur(&pixels, SIDE, 6);
    }
    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for pixel in pixels {
        // Luma-preserving saturation, then the 20 % darkening 07 §3.3 asks for: the
        // backdrop stays a colour instead of washing out to grey, and white text keeps
        // its contrast.
        let luma = 0.299 * pixel[0] + 0.587 * pixel[1] + 0.114 * pixel[2];
        for channel in pixel {
            let saturated = luma + (channel - luma) * 1.4;
            rgba.push((saturated * 0.8).clamp(0.0, 255.0) as u8);
        }
        rgba.push(255);
    }
    Decoded { width: SIDE as u32, height: SIDE as u32, rgba }
}

fn box_blur(source: &[[f32; 3]], side: usize, radius: usize) -> Vec<[f32; 3]> {
    let pass = |input: &[[f32; 3]], horizontal: bool| -> Vec<[f32; 3]> {
        let mut out = vec![[0.0f32; 3]; input.len()];
        for y in 0..side {
            for x in 0..side {
                let mut sum = [0.0f32; 3];
                for k in 0..=(2 * radius) {
                    let offset = k as isize - radius as isize;
                    let (sx, sy) = if horizontal {
                        ((x as isize + offset).clamp(0, side as isize - 1) as usize, y)
                    } else {
                        (x, (y as isize + offset).clamp(0, side as isize - 1) as usize)
                    };
                    for (total, value) in sum.iter_mut().zip(input[sy * side + sx]) {
                        *total += value;
                    }
                }
                let divisor = (2 * radius + 1) as f32;
                out[y * side + x] = [sum[0] / divisor, sum[1] / divisor, sum[2] / divisor];
            }
        }
        out
    };
    pass(&pass(source, true), false)
}

#[cfg(target_os = "android")]
mod pipeline {
    use std::collections::{HashMap, HashSet, VecDeque};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::{Decoded, blur, decode_at};
    use crate::backend::Backend;

    /// A failed download is tried again when it is next needed after this long.
    const RETRY_AFTER: Duration = Duration::from_secs(30);
    /// Originals up to this size are kept on disk, so the next launch shows them at once.
    const DISK_MAX_FILE: usize = 512 * 1024;
    /// The disk cache is trimmed to this, oldest first, at launch.
    const DISK_BUDGET: u64 = 128 * 1024 * 1024;
    /// Decoded pictures kept in memory. A 144 px cover is ~83 KB; this holds a few
    /// screens of cards without growing without bound.
    const MEMORY_BUDGET: usize = 96 * 1024 * 1024;
    /// A page full of covers does not ask for them all at once.
    const MAX_DOWNLOADS: usize = 6;

    struct State {
        ready: HashMap<(String, u32), Arc<Decoded>>,
        pending: HashSet<(String, u32)>,
        failed: HashMap<(String, u32), Instant>,
        /// Insertion order for the memory budget's oldest-first eviction.
        order: VecDeque<(String, u32)>,
        bytes: usize,
    }

    impl State {
        fn new() -> Self {
            Self { ready: HashMap::new(), pending: HashSet::new(), failed: HashMap::new(), order: VecDeque::new(), bytes: 0 }
        }
    }

    /// Downloads and caches artwork for the Slint pages (task 11). One instance lives on
    /// the UI thread; every network/decode job runs on the backend's runtime, and the
    /// cdylib polls `take_dirty` from its frame timer.
    pub struct ImagePipeline {
        backend: Backend,
        dir: PathBuf,
        state: Arc<Mutex<State>>,
        turns: Arc<tokio::sync::Semaphore>,
        dirty: Arc<AtomicBool>,
    }

    impl ImagePipeline {
        // `Backend` sits in the crate's private `backend` module, but its effective
        // visibility is crate-wide and only the cdylib constructs a pipeline.
        #[allow(private_interfaces)]
        pub fn new(backend: &Backend) -> Self {
            // `cacheDir/thumbs` is the folder task 03 already creates (the desktop's
            // `images.rs` uses the same name); the system may clear it at any time.
            let dir = crate::android::platform::cache_dir().join("thumbs");
            let _ = std::fs::create_dir_all(&dir);
            trim(&dir);
            Self {
                backend: backend.clone(),
                dir,
                state: Arc::new(Mutex::new(State::new())),
                turns: Arc::new(tokio::sync::Semaphore::new(MAX_DOWNLOADS)),
                dirty: Arc::new(AtomicBool::new(false)),
            }
        }

        /// A decoded picture if it is already in memory; otherwise starts its download
        /// and returns `None`. `px` is the drawn size; `0` asks for the 64×64 blur.
        pub fn get(&self, url: &str, px: u32) -> Option<Arc<Decoded>> {
            let key = (url.to_owned(), px);
            {
                let mut state = self.state.lock().unwrap();
                if let Some(ready) = state.ready.get(&key) {
                    return Some(ready.clone());
                }
                if state.pending.contains(&key) {
                    return None;
                }
                if let Some(failed) = state.failed.get(&key)
                    && failed.elapsed() < RETRY_AFTER
                {
                    return None;
                }
                state.failed.remove(&key);
                state.pending.insert(key.clone());
            }
            self.spawn_load(url.to_owned(), px);
            None
        }

        /// Whether a picture arrived since the last call. The cdylib repaints when true.
        pub fn take_dirty(&self) -> bool {
            self.dirty.swap(false, Ordering::Relaxed)
        }

        /// The disk cache file for `url` if it is already there (the original encoded
        /// bytes, which `BitmapFactory` reads), for the media notification's artwork (task
        /// 22). No network and no decode: the caller triggers the download with [`get`] and
        /// asks again on a later frame. `None` before the first download or when the file
        /// was too large to keep.
        pub fn cached_file(&self, url: &str) -> Option<PathBuf> {
            let file = disk_path(&self.dir, url);
            file.is_file().then_some(file)
        }

        fn spawn_load(&self, url: String, px: u32) {
            let backend = self.backend.clone();
            let state = self.state.clone();
            let dir = self.dir.clone();
            let turns = self.turns.clone();
            let dirty = self.dirty.clone();
            self.backend.spawn(async move {
                let _turn = turns.acquire().await;
                let file = disk_path(&dir, &url);
                let from_disk = match std::fs::read(&file) {
                    Ok(bytes) => {
                        // Touch it, so trimming drops pictures that are not used any more.
                        if let Ok(handle) = std::fs::File::options().write(true).open(&file) {
                            let _ = handle.set_modified(std::time::SystemTime::now());
                        }
                        Some(bytes)
                    }
                    Err(_) => None,
                };
                let bytes = match from_disk {
                    Some(bytes) => Some(bytes),
                    None => download(&backend, &url, &file).await,
                };
                let decoded = match bytes {
                    Some(bytes) => {
                        let result = if px == 0 {
                            tokio::task::spawn_blocking(move || blur(&bytes)).await
                        } else {
                            tokio::task::spawn_blocking(move || decode_at(&bytes, px)).await
                        };
                        match result {
                            Ok(image) => image,
                            Err(e) => {
                                log::warn!("images: decode task failed for {url}: {e}");
                                None
                            }
                        }
                    }
                    None => None,
                };
                let key = (url, px);
                {
                    let mut state = state.lock().unwrap();
                    state.pending.remove(&key);
                    match decoded {
                        Some(decoded) => {
                            let decoded = Arc::new(decoded);
                            state.bytes += decoded.byte_size();
                            state.ready.insert(key.clone(), decoded);
                            state.order.push_back(key.clone());
                            while state.bytes > MEMORY_BUDGET && state.order.len() > 1 {
                                let Some(old) = state.order.pop_front() else { break };
                                if old != key
                                    && let Some(removed) = state.ready.remove(&old)
                                {
                                    state.bytes -= removed.byte_size();
                                }
                            }
                        }
                        None => {
                            state.failed.insert(key, Instant::now());
                        }
                    }
                }
                dirty.store(true, Ordering::Relaxed);
            });
        }
    }

    async fn download(backend: &Backend, url: &str, file: &Path) -> Option<Vec<u8>> {
        let response = backend.http().get(url).send().await.ok()?;
        let response = match response.error_for_status() {
            Ok(response) => response,
            Err(e) => {
                log::debug!("images: {url}: {e}");
                return None;
            }
        };
        let bytes = match response.bytes().await {
            Ok(bytes) => bytes,
            Err(e) => {
                log::debug!("images: {url} body: {e}");
                return None;
            }
        };
        if bytes.len() <= DISK_MAX_FILE {
            let _ = std::fs::write(file, &bytes);
        }
        Some(bytes.to_vec())
    }

    /// Where `url` is kept on disk. Thumbnail URLs change when the picture does.
    fn disk_path(dir: &Path, url: &str) -> PathBuf {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        url.hash(&mut hash);
        dir.join(format!("{:016x}", hash.finish()))
    }

    /// Keeps the disk cache under its budget, dropping the least recently used files.
    fn trim(dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut files: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;
                Some((metadata.modified().ok()?, metadata.len(), entry.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|file| file.1).sum();
        files.sort();
        for (_, len, path) in files {
            if total <= DISK_BUDGET {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                total -= len;
            }
        }
    }
}

#[cfg(target_os = "android")]
pub use pipeline::ImagePipeline;

#[cfg(test)]
mod tests {
    use super::{blur, decode_at};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x % 255) as u8, (y % 255) as u8, 128, 255])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("encode test png");
        out.into_inner()
    }

    #[test]
    fn a_thumbnail_is_decoded_to_a_square_of_the_drawn_size() {
        let decoded = decode_at(&png(300, 200), 48).expect("decode");
        assert_eq!((decoded.width, decoded.height), (48, 48));
        assert_eq!(decoded.rgba.len(), 48 * 48 * 4);
    }

    #[test]
    fn a_background_is_sixty_four_square_and_darkened() {
        // A flat white cover: the triple box keeps it white, saturation changes nothing,
        // and darkening brings it to 255 × 0.8 ≈ 204.
        let white = image::RgbaImage::from_pixel(96, 96, image::Rgba([255, 255, 255, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(white)
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("encode");
        let decoded = blur(&out.into_inner()).expect("blur");
        assert_eq!((decoded.width, decoded.height), (64, 64));
        for pixel in decoded.rgba.as_chunks::<4>().0 {
            for channel in &pixel[..3] {
                assert!((200..=208).contains(channel), "darkened white: {pixel:?}");
            }
            assert_eq!(pixel[3], 255, "blur is opaque");
        }
    }

    #[test]
    fn something_that_is_not_an_image_is_refused() {
        assert!(decode_at(b"not an image", 48).is_none());
        assert!(blur(b"not an image").is_none());
    }
}