// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Picture thumbnails in the browser's info panel (Eros Studio's design, EROS_BROWSER): a PNG or JPEG file selected in
//! the tree shows its picture, its size in pixels and its file size.
//!
//! The picture is decoded on a thread of its own (`crate::wallpaper::read`, the decoder the wallpapers use) and cut down
//! to a thumbnail of at most `THUMB` pixels a side; the last `KEEP` thumbnails are kept (least recently asked for first
//! to go), so the panel never waits for a file it showed a moment ago. WebP, GIF and SVG are not read.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// The longest side of a thumbnail.
pub const THUMB: usize = 160;
const KEEP: usize = 24;

/// A picture cut down for the panel.
#[derive(Debug)]
pub struct Thumb {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    /// The picture's own size in pixels.
    pub full: (usize, usize),
}

enum Entry {
    Working,
    Ready(Arc<Thumb>),
    /// Not a picture this reads, or damaged.
    Failed,
}

fn cache() -> &'static Mutex<VecDeque<(PathBuf, u64, Entry)>> {
    static C: OnceLock<Mutex<VecDeque<(PathBuf, u64, Entry)>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Whether the browser shows a picture for `path` (by its extension).
pub fn is_picture(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// The cover picture of the folder `dir`: `cover`, `folder` or `artwork` as a PNG or JPEG, in any case.
pub fn cover_of(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| is_picture(p)).find(|p| {
        p.file_stem().is_some_and(|s| ["cover", "folder", "artwork"].iter().any(|n| s.eq_ignore_ascii_case(n)))
    })
}

fn len_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// The thumbnail of the picture at `path`: `Some` when it is ready, else `None` (a decode is started if this is the first
/// ask; the interface paints again when it is done). `failed`: whether the file turned out not to be a readable picture.
pub fn get(path: &Path) -> (Option<Arc<Thumb>>, bool) {
    let len = len_of(path);
    let Ok(mut c) = cache().lock() else { return (None, false) };
    if let Some(i) = c.iter().position(|(p, l, _)| p == path && *l == len) {
        // Asked for now: the newest.
        let e = c.remove(i).expect("position is in range");
        let out = match &e.2 {
            Entry::Ready(t) => (Some(t.clone()), false),
            Entry::Working => (None, false),
            Entry::Failed => (None, true),
        };
        c.push_back(e);
        return out;
    }
    c.retain(|(p, _, _)| p != path);
    while c.len() >= KEEP {
        c.pop_front();
    }
    c.push_back((path.to_path_buf(), len, Entry::Working));
    drop(c);
    let owned = path.to_path_buf();
    let spawned = std::thread::Builder::new().name("browser-image".into()).spawn(move || {
        let made = make(&owned);
        if let Ok(mut c) = cache().lock()
            && let Some(e) = c.iter_mut().find(|(p, l, _)| *p == owned && *l == len)
        {
            e.2 = made.map_or(Entry::Failed, |t| Entry::Ready(Arc::new(t)));
        }
        crate::browser_detect::notify();
    });
    if spawned.is_err()
        && let Ok(mut c) = cache().lock()
        && let Some(e) = c.iter_mut().find(|(p, _, _)| p == path)
    {
        e.2 = Entry::Failed;
    }
    (None, false)
}

fn make(path: &Path) -> Option<Thumb> {
    let (w, h, px) = crate::wallpaper::read(path)?;
    let k = (THUMB as f64 / w.max(h) as f64).min(1.0);
    let (tw, th) = (((w as f64 * k).round() as usize).max(1), ((h as f64 * k).round() as usize).max(1));
    let px = if (tw, th) == (w, h) { px } else { os_ui::resample(w, h, &px, tw, th) };
    Some(Thumb { w: tw, h: th, px, full: (w, h) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_gets_a_thumbnail_and_other_files_fail() {
        let dir = std::env::temp_dir().join(format!("eros-thumb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (400usize, 200usize);
        let mut pm = tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
        for (i, p) in pm.pixels_mut().iter_mut().enumerate() {
            let (r, g, b) = if (i % w) < 200 { (0xff, 0x2e, 0x4c) } else { (0x7c, 0x4d, 0xff) };
            *p = tiny_skia::ColorU8::from_rgba(r, g, b, 255).premultiply();
        }
        let png = dir.join("cover.png");
        std::fs::write(&png, pm.encode_png().unwrap()).unwrap();
        let bad = dir.join("fake.png");
        std::fs::write(&bad, b"not a picture").unwrap();
        assert!(is_picture(&png) && is_picture(Path::new("A.JPG")) && !is_picture(Path::new("a.wav")));
        let wait = |p: &Path| {
            let t0 = std::time::Instant::now();
            loop {
                let r = get(p);
                if r.0.is_some() || r.1 {
                    return r;
                }
                assert!(t0.elapsed().as_secs() < 20, "no result");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let (t, failed) = wait(&png);
        let t = t.expect("a thumbnail");
        assert!(!failed && t.full == (400, 200) && (t.w, t.h) == (160, 80) && t.px.len() == 160 * 80);
        assert_eq!((wait(&bad).0.is_none(), wait(&bad).1), (true, true));
        assert_eq!(cover_of(&dir), Some(png.clone()), "cover.png is the folder's cover");
        std::fs::rename(&png, dir.join("Other.PNG")).unwrap();
        assert_eq!(cover_of(&dir), None);
        std::fs::rename(dir.join("Other.PNG"), dir.join("Cover.PNG")).unwrap();
        assert_eq!(cover_of(&dir), Some(dir.join("Cover.PNG")), "in any case");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
