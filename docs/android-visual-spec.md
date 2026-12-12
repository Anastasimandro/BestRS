# Android visual spec (task 25b)

The desktop egui UI (`src/ui/*`, `theme.rs`, `preset.rs`) is the source of truth for
layout, spacing, type, density and component shapes. This table records the numbers the
Android Slint UI is matched against, and the mobile deviations that are deliberate.

The Android port has **no sidebar and no native top bar**: its shell is the bottom tab
bar plus safe-area insets (task 09). That is the only layout replacement; everything
inside a page aims to read like the desktop.

## Desktop numbers (logical px)

| Element | Desktop source | Value |
|---|---|---|
| Page side inset | live desktop measurement / `pages.rs` | 22 (20 in the page's own max-width rule) |
| Page top inset before content | `pages.rs` | 18 |
| Page bottom air | `pages.rs` | 40 |
| Page title | `page_title` | 34 bold |
| Section header | `AppLook.heading_px` / `heading_weight` | 24 bold |
| Gap under a section header | `shelf_header` | 12 |
| Card | `pages.rs` `CARD`, `widgets.rs` `card` | 180 × 238 (180 cover + 58 text) |
| Card gap | `cards_shelf` | 18 |
| Card title / subtitle | `CardLook.title_px`, `regular(13)` | 14.5 semibold / 13 |
| Song row | `RowLook::default` | 56 high, 40 thumb, 10 pad, 14 after thumb |
| Song row title / byline | `track_row` | 14.5 semibold / 13 |
| Chip | `ChipLook::default` | 34 high, 13.5 semibold, 14 side padding, 10 gap |
| Chip selected | `ChipStyle::Pill` | text colour fill, page-colour ink |
| Pill button | `pill_button` | 38 high, 14 semibold, 18 side padding |
| Icon button | `icon_button` | glyph + 16; bare at rest, halo on hover |
| Mini player bar | `chrome.bar_height`, `bar_radius`, `thumb_px` | 60 high, 50 radius, 40 thumb, 15 bold title |
| Now Playing title | `now_playing.title_px`, `title_align` | 25 bold, left |
| Album/playlist header | `pages.rs` collection | 232 art, 40 title, 26 gap |
| Artist hero | `pages.rs` artist | 34 % width (240–380 high), 58 bold name |
| Settings section heading | `section_heading` | 17 bold, primary text |
| Settings row title | `setting_row` | 14.5 semibold |
| Settings grid gap | `library` grid | 20 × 22 |

## Android mapping

| Desktop | Android |
|---|---|
| 34 page title | `Typography.large-title` 34 / 800 |
| 24 section header | `Typography.section-header` 24 / 800 |
| 14.5 card title | `Typography.card-title` 14.5 / 600 |
| 14.5 row title | `Typography.row-title` 14.5 / 600 |
| 13.5 chip | `Typography.chip-label` 13.5 / 600 |
| 15 bold bar title | `Typography.bar-title` 15 / 800 |
| 25 Now Playing title | `Typography.np-title` 25 / 800 |
| 40 collection title | `Typography.header-title` 40 / 800 |
| 180 × 238 card | `ShelfCard` / `LibCard` 180 × 238 at the 444 dp reference |
| 56 row | `TrackRow` / `DownloadRow` 56, 40 thumb, 10 pad, 14 gap |
| 34 chip | `Chip` 34 visible inside a 48 dp target |
| 38 pill | `TextButton` 38 visible inside a 48 dp target |
| bare icon | `IconButton` transparent at rest, halo on press |
| 60 floating bar | `MiniPlayer` 60, radius 30, 40 thumb |

## Refine identity (task 25b-ii)

- **Default preset** is now `apple-music-v3`: `DEFAULT_ID` in `src/android/theme.rs` and
  its own file colours (`#000000`, `#0a0a0a`, `#1e1e1e`) through the WCAG-safe
  derivation. `chrome.bar_color` is read into the new `Palette.bar` token.
- **All bold:** the preset's `app.all_bold` is read and written into
  `Typography.all-bold`; every interface role takes the ExtraBold cut (the bundled Inter
  has no 700), while Lyrics keeps the karaoke weights task 21 fixed.
- **Page backdrop:** the shell draws the current track's precomputed 64×64 blur behind
  every transparent page, then the preset's two scrims — horizontal
  `scrim_gradient` 0.45/0.15/0.45 and a vertical `page_dim` 0.25/0.55/0.88.
- **Liquid glass (Slint 1.19 `backdrop-blur`):** the floating bar is `Palette.bar` at
  85 % + 25 dp blur, a 1 dp white 8 % border and the preset's `bar_shadow`; the tab bar
  is the page colour at 72 % + 24 dp blur; the search and filter pills are 10 % fill +
  20 dp blur; the queue sheet is 92 % + 30 dp blur.
- **Cards and covers:** 1 dp white 15 % image outline (`card_look.image_outline`); the
  preset leaves the card shadow unset, so cards add none. The Now Playing and collection
  covers use radius 20 and the preset's soft shadow (`cover.radius`, `cover.shadow_blur`).
- **Player bar:** the 3 dp `progress_at: bottom` line is drawn from `Player.seek`.

## Intentional mobile deviations

1. **Bottom tab bar instead of the desktop sidebar.** The four roots are thumb-reachable;
   the page gets the sidebar's width back, which is why two 180 dp cards fit at 444 dp
   where the desktop at the same window width would fit one.
2. **Home keeps a large title.** The desktop Home starts at the mood chips, but the
   mobile pull-to-refresh strip needs a top band that is not a chip, and the title is the
   thumb-reachable anchor for the feed.
3. **Album/playlist art stays 120 dp (232 on the desktop).** At 444 dp a 232 dp cover
   plus the 40 dp title, byline and three actions do not fit one row; the title uses the
   desktop's 40 px role and the art is the recorded mobile compromise.
4. **Settings is one scroll of sections, not a category rail.** At 444 dp the desktop
   itself switches to a top chip row; the phone has no room for even that row beside the
   content, so the sections follow one another.
5. **Touch targets stay 48 dp** while the visible pill/chip is 34–38 dp; this is the
   desktop shape inside the platform's minimum hit area.
6. **Safe-area insets are added by the shell**, never baked into a page (10 §9); the
   desktop's fixed top/bottom air is not reproduced on top of them.
7. **Now Playing is a full-screen touch surface** (swipe down, queue sheet) rather than
   the desktop's panel; the cover, title and controls keep the desktop's type roles.
8. **Per-page animated artwork background is not rendered.** Slint has no custom shaders
   (D6); the precomputed blur is used on Now Playing and Lyrics, where the plan puts it
   (07 §3.4).

## Reference caveat (2026-12-12)

The desktop that was open for the measurements is the **installed release**
(`C:\Program Files\ytm-rs\ytm-rs.exe`), whose `app.ron` names `apple-music-v3`. Its
bundled Refine is **older than the repo's preset**: it draws a full-width 40 dp player
bar (the repo preset says floating, 60, radius 50) and its cards show no 1 dp outline.
The reference for 25b is the repo's `assets/themes/presets/apple-music-v3.json` plus the
plan (floating pill, glass, static blur, bold); a dev build of the desktop would be
needed for a true live Refine pair.

## Reference used in this pass

The desktop `ytm-rs` was measured live at **1200 × 768** (sidebar 240, page content 916):
gutter 22, chips 34, section header 24, card 180/18, row 56 with a 64 pitch, thumb 40.
That measurement, plus the source table above, is the reference for the shared language.

A **444 × 986** window could not be produced here: there is no desktop binary in the tree,
`05` §1 says the machine does not build, the `BESTRS_MOBILE` switch named in `11` §4 does
not exist in the code, and the panel is only 768 tall. A true side-by-side at the phone's
logical size remains for `25b-ii` onwards.