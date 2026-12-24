// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Release metadata (Eros Studio's design, EROS_METADATA): the defaults every new project starts with (artist, producer,
//! label, ISRC prefix, copyright: program settings, not project data), the ISRC check, what a cover picture is, and the
//! `Tags` an export writes into its file (`export`, `tagging`).

use std::sync::Arc;

use os_model::{Project, ReleaseMeta};

use crate::settings_file::SettingsStore;

/// The program's defaults for new projects (Settings ▸ Info).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Defaults {
    pub artist: String,
    pub producer: String,
    pub label: String,
    /// Country and registrant of an ISRC, such as `PT-ABC` (optional).
    pub isrc_prefix: String,
    pub copyright: String,
}

const KEYS: [&str; 5] = ["default_artist", "default_producer", "default_label", "default_isrc_prefix", "default_copyright"];

impl Defaults {
    pub fn load(st: &SettingsStore) -> Defaults {
        let g = |k: &str| st.get(k).unwrap_or_default().trim().to_string();
        Defaults { artist: g(KEYS[0]), producer: g(KEYS[1]), label: g(KEYS[2]), isrc_prefix: g(KEYS[3]), copyright: g(KEYS[4]) }
    }

    pub fn save(&self, st: &SettingsStore) {
        for (k, v) in KEYS.iter().zip([&self.artist, &self.producer, &self.label, &self.isrc_prefix, &self.copyright]) {
            st.write(k, v.trim());
        }
    }

    /// Fills the empty fields of a new project's release data and its author with these defaults; what the project
    /// has is left alone, and nothing changes the program's settings.
    pub fn apply(&self, p: &mut Project) {
        let r = &mut p.release;
        for (to, from) in [(&mut r.artist, &self.artist), (&mut r.producers, &self.producer), (&mut r.label, &self.label), (&mut r.copyright, &self.copyright)] {
            if to.is_empty() {
                to.clone_from(from);
            }
        }
        if r.isrc.is_empty() {
            r.isrc.clone_from(&self.isrc_prefix);
        }
        if p.info.author.as_deref().is_none_or(str::is_empty) && !self.artist.is_empty() {
            p.info.author = Some(self.artist.clone());
        }
    }
}

/// An ISRC as `CC-XXX-YY-NNNNN` when `s` is one (hyphens, spaces and case do not matter); `None` otherwise: two letters
/// of country, three letters or digits of registrant, two digits of year, five digits.
pub fn isrc(s: &str) -> Option<String> {
    let c: Vec<char> = s.chars().filter(|c| !matches!(c, '-' | ' ')).map(|c| c.to_ascii_uppercase()).collect();
    let ok = c.len() == 12
        && c[..2].iter().all(char::is_ascii_alphabetic)
        && c[2..5].iter().all(char::is_ascii_alphanumeric)
        && c[5..].iter().all(char::is_ascii_digit);
    ok.then(|| format!("{}-{}-{}-{}", c[..2].iter().collect::<String>(), c[2..5].iter().collect::<String>(), c[5..7].iter().collect::<String>(), c[7..].iter().collect::<String>()))
}

/// What a typed ISRC is: empty, valid, or a prefix still being typed / wrong (the editor shows which).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsrcState {
    Empty,
    Valid,
    Invalid,
}

pub fn isrc_state(s: &str) -> IsrcState {
    if s.trim().is_empty() {
        IsrcState::Empty
    } else if isrc(s).is_some() {
        IsrcState::Valid
    } else {
        IsrcState::Invalid
    }
}

/// A cover picture's kind and size, read from its header: `("image/png" | "image/jpeg", width, height)`; `None` for
/// anything else (WebP and the rest are not accepted).
pub fn picture(b: &[u8]) -> Option<(&'static str, u32, u32)> {
    if b.len() > 24 && b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let n = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        return Some(("image/png", n(16), n(20))).filter(|p| p.1 > 0 && p.2 > 0);
    }
    if b.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xff {
                i += 1;
                continue;
            }
            let m = b[i + 1];
            if m == 0xff {
                i += 1;
                continue;
            }
            // Markers without a length.
            if m == 0xd8 || (0xd0..=0xd7).contains(&m) || m == 0x01 {
                i += 2;
                continue;
            }
            let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
            // Start of frame (not the table markers DHT, JPG, DAC).
            if (0xc0..=0xcf).contains(&m) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
                let h = u32::from(u16::from_be_bytes([b[i + 5], b[i + 6]]));
                let w = u32::from(u16::from_be_bytes([b[i + 7], b[i + 8]]));
                return Some(("image/jpeg", w, h)).filter(|p| p.1 > 0 && p.2 > 0);
            }
            i += 2 + len.max(2);
        }
    }
    None
}

/// What an export writes into a file (the project's data, with the tempo and key it has at the time).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub featuring: String,
    pub album: String,
    pub track_no: Option<u32>,
    pub year: Option<u32>,
    pub genre: String,
    pub producers: String,
    pub composers: String,
    pub mix_engineer: String,
    pub label: String,
    pub copyright: String,
    pub isrc: String,
    pub lyrics: String,
    pub comment: String,
    pub bpm: f64,
    pub key: String,
    /// The cover: its bytes and kind.
    pub cover: Option<(Arc<Vec<u8>>, &'static str)>,
}

/// The key the piano roll's scale highlight names, as a tag writes it (`C`, `F#`, `Am`); empty when it names none.
pub fn key_text(p: &Project) -> String {
    const ROOTS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let Some(h) = p.scale_highlight.filter(|h| h.is_scale()) else { return String::new() };
    let name = os_model::SCALES[h.mode as usize].0;
    let root = ROOTS[h.root.rem_euclid(12) as usize];
    format!("{root}{}", if name.contains("Minor") { "m" } else { "" })
}

/// The tags of project `p`. Nothing is made up: an empty field stays empty and is not written.
pub fn tags_of(p: &Project) -> Tags {
    let r: &ReleaseMeta = &p.release;
    let t = |o: &Option<String>| o.clone().unwrap_or_default();
    let cover = r.cover.as_ref().and_then(|c| picture(c).map(|(m, _, _)| (c.clone(), m)));
    Tags {
        title: t(&p.info.title),
        artist: if r.artist.is_empty() { t(&p.info.author) } else { r.artist.clone() },
        featuring: r.featuring.clone(),
        album: r.album.clone(),
        track_no: r.track_no,
        year: r.year,
        genre: t(&p.info.genre),
        producers: r.producers.clone(),
        composers: r.composers.clone(),
        mix_engineer: r.mix_engineer.clone(),
        label: r.label.clone(),
        copyright: r.copyright.clone(),
        isrc: isrc(&r.isrc).unwrap_or_default(),
        lyrics: r.lyrics.clone(),
        comment: t(&p.info.comments),
        bpm: p.tempo.unwrap_or(0.0),
        key: key_text(p),
        cover,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isrc_is_checked_and_written_with_hyphens() {
        assert_eq!(isrc("ptabc2400123").as_deref(), Some("PT-ABC-24-00123"));
        assert_eq!(isrc("PT-ABC-24-00123").as_deref(), Some("PT-ABC-24-00123"));
        assert_eq!(isrc("PT ABC 24 00123").as_deref(), Some("PT-ABC-24-00123"));
        for bad in ["PT-ABC-24-0012", "1T-ABC-24-00123", "PT-AB!-24-00123", "PT-ABC-2A-00123", "PT-ABC-24-001234"] {
            assert_eq!(isrc(bad), None, "{bad}");
        }
        assert_eq!((isrc_state(""), isrc_state("pt-abc-24-00123"), isrc_state("PT-")), (IsrcState::Empty, IsrcState::Valid, IsrcState::Invalid));
    }

    #[test]
    fn a_picture_is_known_by_its_header() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(300u32.to_be_bytes());
        png.extend(200u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(picture(&png), Some(("image/png", 300, 200)));
        // SOI, an APP0 segment, then SOF0 (8 bits, 480 high, 640 wide).
        let mut jpg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 6, 0, 0, 0, 0, 0xff, 0xc0, 0, 17, 8];
        jpg.extend(480u16.to_be_bytes());
        jpg.extend(640u16.to_be_bytes());
        jpg.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        assert_eq!(picture(&jpg), Some(("image/jpeg", 640, 480)));
        assert_eq!(picture(b"RIFF....WEBP"), None);
        assert_eq!(picture(b""), None);
    }

    #[test]
    fn defaults_fill_new_projects_only_where_empty() {
        let st = SettingsStore::memory();
        let d = Defaults { artist: "Eros".into(), producer: "Eros P".into(), label: "Indie".into(), isrc_prefix: "PT-ABC".into(), copyright: "(c) Eros".into() };
        d.save(&st);
        assert_eq!(Defaults::load(&st), d);
        let mut p = Project::default();
        p.release.label = "Mine".into();
        d.apply(&mut p);
        assert_eq!((p.release.artist.as_str(), p.release.label.as_str(), p.info.author.as_deref()), ("Eros", "Mine", Some("Eros")));
        // Editing the project does not touch the settings.
        p.release.artist = "Other".into();
        assert_eq!(Defaults::load(&st).artist, "Eros");
    }

    #[test]
    fn tags_leave_out_what_is_missing() {
        let mut p = Project::default();
        p.info.title = Some("Song".into());
        p.info.author = Some("Me".into());
        p.release.isrc = "bad".into();
        p.release.cover = Some(Arc::new(b"not a picture".to_vec()));
        p.tempo = Some(128.0);
        let t = tags_of(&p);
        assert_eq!((t.title.as_str(), t.artist.as_str(), t.isrc.as_str(), t.bpm), ("Song", "Me", "", 128.0));
        assert!(t.cover.is_none(), "a file that is not a picture is not a cover");
        p.scale_highlight = Some(os_model::ScaleHighlight { mode: 0, root: 9 });
        assert_eq!(key_text(&p), "A");
    }

    #[test]
    #[allow(deprecated)]
    fn the_release_command_sets_checks_the_cover_and_undoes() {
        use crate::control::{By, Command, apply_in};
        let st = SettingsStore::memory();
        let mut s = crate::session::Session::new(crate::projects::default_project(&st), crate::transport::Transport::new(None), st);
        let dir = std::env::temp_dir().join(format!("eros-release-cmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(500u32.to_be_bytes());
        png.extend(500u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        std::fs::write(dir.join("front.png"), &png).unwrap();
        std::fs::write(dir.join("front.webp"), b"RIFF\0\0\0\0WEBPVP8 ").unwrap();
        let cmd = |j: serde_json::Value| -> Command { serde_json::from_value(j).unwrap() };
        let run = |s: &mut crate::session::Session, j| apply_in(s, &By::User, None, vec![cmd(j)]);
        run(&mut s, serde_json::json!({"op": "set_release", "artist": "Eros", "isrc": "PT-ABC-26-00001", "track": 2, "year": 2026, "cover": dir.join("front.png").to_string_lossy()})).unwrap();
        let r = s.project.release.clone();
        assert_eq!((r.artist.as_str(), r.track_no, r.year, r.cover_name.as_str()), ("Eros", Some(2), Some(2026), "front.png"));
        assert_eq!(r.cover.as_deref().map(Vec::len), Some(png.len()));
        let e = run(&mut s, serde_json::json!({"op": "set_release", "artist": "Changed", "cover": dir.join("front.webp").to_string_lossy()})).unwrap_err();
        assert!(e.contains("PNG or JPEG"), "{e}");
        assert_eq!(s.project.release.artist, "Eros", "a bad cover changes nothing");
        crate::history::undo_in(&mut s).unwrap();
        assert_eq!(s.project.release, ReleaseMeta::default(), "undo takes it all back");
        crate::history::redo_in(&mut s).unwrap();
        run(&mut s, serde_json::json!({"op": "set_release", "cover": "", "track": 0})).unwrap();
        assert!(s.project.release.cover.is_none() && s.project.release.track_no.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
