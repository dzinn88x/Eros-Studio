// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! `.eskin` files (Eros Studio's design, EROS_THEME): a zip with a `skin.toml` and an `assets/` folder.
//!
//! `skin.toml` is a `.ethemes` file (`os_theme::ethemes`): its colours are the theme, and `[background] picture` names
//! a texture inside the zip (`assets/wood.png`). Opening a skin writes the texture into the user's `skins/<name>/`
//! folder and turns the skin into the `.flstheme` text the rest of the program keeps. Nothing else in the zip is run
//! or read: sprites and fonts are not supported yet, and files other than `skin.toml` and the one texture are ignored.
//!
//! The zip is untrusted: names with `..`, a root, a drive or a backslash are refused; the skin, the texture and the
//! count of entries have limits; the texture must be a PNG, JPEG or BMP of the size allowed.

use std::io::Read;
use std::path::{Path, PathBuf};

/// The largest `skin.toml` read.
pub const MAX_SKIN_TOML: u64 = 256 * 1024;
/// The largest texture taken from a skin.
pub const MAX_TEXTURE: u64 = 16 * 1024 * 1024;
/// The most entries a skin may hold (a bigger zip is refused before anything is read).
pub const MAX_ENTRIES: usize = 512;

/// Whether `name` is a path inside the zip and nothing else: relative, with `/` separators, no `..`, `.` or empty part.
pub fn safe_entry(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && !name.contains('\0')
        && name.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

fn is_image(name: &str) -> bool {
    let n = name.to_lowercase();
    [".png", ".jpg", ".jpeg", ".bmp"].iter().any(|e| n.ends_with(e))
}

/// Opens the skin at `path`, keeping its texture under `skins_dir/<name>/`: its name and its `.flstheme` text.
pub fn read(path: &Path, skins_dir: &Path) -> Result<(String, String), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("not a skin file: {e}"))?;
    if zip.len() > MAX_ENTRIES {
        return Err(format!("too many files in the skin ({} of {MAX_ENTRIES})", zip.len()));
    }
    for i in 0..zip.len() {
        let name = zip.by_index_raw(i).map_err(|e| e.to_string())?.name().map_err(|e| e.to_string())?.into_owned();
        if !safe_entry(name.trim_end_matches('/')) {
            return Err(format!("the skin has an unsafe path: {name:?}"));
        }
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let toml = {
        let f = zip.by_name("skin.toml").map_err(|_| "the skin has no skin.toml".to_string())?;
        let mut s = String::new();
        f.take(MAX_SKIN_TOML + 1).read_to_string(&mut s).map_err(|e| format!("skin.toml: {e}"))?;
        if s.len() as u64 > MAX_SKIN_TOML {
            return Err("skin.toml is too large".into());
        }
        s
    };
    let (name, mut theme) = os_theme::FlTheme::from_ethemes(&toml, &stem)?;
    let folder = crate::theme_library::clean_name(&name).ok_or("the skin needs a name")?;
    if !theme.back_picture.is_empty() {
        let pic = theme.back_picture.clone();
        if !safe_entry(&pic) || !is_image(&pic) {
            return Err(format!("the texture {pic:?} is not a PNG, JPEG or BMP inside the skin"));
        }
        let f = zip.by_name(&pic).map_err(|_| format!("the texture {pic:?} is not in the skin"))?;
        if f.size() > MAX_TEXTURE {
            return Err(format!("the texture {pic:?} is larger than {} MB", MAX_TEXTURE >> 20));
        }
        let mut bytes = Vec::new();
        f.take(MAX_TEXTURE + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_TEXTURE {
            return Err(format!("the texture {pic:?} is larger than {} MB", MAX_TEXTURE >> 20));
        }
        let dir: PathBuf = skins_dir.join(&folder);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Only the file's own name is used on disk.
        let file = dir.join(pic.rsplit('/').next().unwrap_or("texture"));
        std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
        theme.back_picture = file.to_string_lossy().into_owned();
    }
    Ok((name, theme.to_flstheme()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(dir: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let p = dir.join(name);
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        for (n, b) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
        p
    }

    #[test]
    fn entry_names() {
        for ok in ["skin.toml", "assets/wood.png", "a/b/c.png"] {
            assert!(safe_entry(ok), "{ok}");
        }
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "a//b", "./a", "C:/x", "a\\b", "a/./b"] {
            assert!(!safe_entry(bad), "{bad}");
        }
    }

    #[test]
    fn a_skin_opens_with_its_texture_and_bad_ones_are_refused() {
        let dir = std::env::temp_dir().join(format!("eros-eskin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let skins = dir.join("skins");
        let obsidian = os_theme::FlTheme::parse(os_theme::presets::text("Eros Obsidian").unwrap());
        let mut th = obsidian.clone();
        th.back_picture = "assets/wood.png".into();
        let toml = th.to_ethemes("Wood Test");
        let ok = zip_of(&dir, "wood.eskin", &[("skin.toml", toml.as_bytes()), ("assets/wood.png", b"PNGDATA"), ("extra/readme.txt", b"hi")]);
        let (name, text) = read(&ok, &skins).unwrap();
        assert_eq!(name, "Wood Test");
        let back = os_theme::FlTheme::parse(&text);
        assert_eq!(std::fs::read(&back.back_picture).unwrap(), b"PNGDATA");
        assert!(Path::new(&back.back_picture).starts_with(skins.join("Wood Test")));
        assert_eq!(back.selected, obsidian.selected);
        // A skin without a picture needs no assets.
        let plain = zip_of(&dir, "plain.eskin", &[("skin.toml", obsidian.to_ethemes("Plain").as_bytes())]);
        assert_eq!(read(&plain, &skins).unwrap().0, "Plain");
        // Refused: no skin.toml, a texture outside assets via `..`, a missing texture, a non-image texture, a traversal entry.
        assert!(read(&zip_of(&dir, "a.eskin", &[("x.txt", b"")]), &skins).unwrap_err().contains("skin.toml"));
        for pic in ["../evil.png", "assets/none.png", "assets/x.exe", "/abs.png"] {
            let mut t = obsidian.clone();
            t.back_picture = pic.into();
            let z = zip_of(&dir, "b.eskin", &[("skin.toml", t.to_ethemes("B").as_bytes()), ("assets/x.exe", b"MZ")]);
            assert!(read(&z, &skins).is_err(), "{pic}");
        }
        let z = zip_of(&dir, "c.eskin", &[("skin.toml", toml.as_bytes()), ("../evil.txt", b"x")]);
        assert!(read(&z, &skins).unwrap_err().contains("unsafe"));
        assert!(!dir.join("evil.txt").exists() && !skins.join("evil.txt").exists());
        assert!(read(&dir.join("missing.eskin"), &skins).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
