// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The tags an export writes into its files (EROS_METADATA), written here from the standards' own descriptions, with no
//! library: ID3v2.4 (MP3, and inside WAV's `id3 ` chunk), RIFF `LIST`/`INFO`, `bext` and `iXML` (WAV), and FLAC's Vorbis
//! comment and picture blocks. An empty field is not written; the cover goes in as the front cover.

use crate::release::Tags;

fn syncsafe(n: usize) -> [u8; 4] {
    [(n >> 21) as u8 & 0x7f, (n >> 14) as u8 & 0x7f, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]
}

fn frame(id: &[u8; 4], body: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(id);
    out.extend_from_slice(&syncsafe(body.len()));
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(body);
}

/// A text frame in UTF-8 (encoding byte 3).
fn text_frame(id: &[u8; 4], text: &str, out: &mut Vec<u8>) {
    if text.is_empty() {
        return;
    }
    let mut b = vec![3];
    b.extend_from_slice(text.as_bytes());
    frame(id, &b, out);
}

/// The artist as players show it: with the guests when there are any.
fn artist_line(t: &Tags) -> String {
    match (t.artist.is_empty(), t.featuring.is_empty()) {
        (_, true) => t.artist.clone(),
        (true, false) => t.featuring.clone(),
        (false, false) => format!("{} feat. {}", t.artist, t.featuring),
    }
}

/// An ID3v2.4 tag (header, frames, no padding) with `TIT2 TPE1 TPE2 TALB TRCK TDRC TCON TBPM TKEY TSRC TCOP TPUB TCOM
/// TIPL COMM USLT APIC` for what `t` has. The text is UTF-8; the cover is the front cover.
pub fn id3v24(t: &Tags) -> Vec<u8> {
    let mut f = Vec::new();
    text_frame(b"TIT2", &t.title, &mut f);
    text_frame(b"TPE1", &artist_line(t), &mut f);
    text_frame(b"TPE2", &t.artist, &mut f);
    text_frame(b"TALB", &t.album, &mut f);
    if let Some(n) = t.track_no {
        text_frame(b"TRCK", &n.to_string(), &mut f);
    }
    if let Some(y) = t.year {
        text_frame(b"TDRC", &y.to_string(), &mut f);
    }
    text_frame(b"TCON", &t.genre, &mut f);
    if t.bpm > 0.0 {
        text_frame(b"TBPM", &format!("{}", t.bpm.round() as u32), &mut f);
    }
    text_frame(b"TKEY", &t.key, &mut f);
    text_frame(b"TSRC", &t.isrc, &mut f);
    text_frame(b"TCOP", &t.copyright, &mut f);
    text_frame(b"TPUB", &t.label, &mut f);
    text_frame(b"TCOM", &t.composers, &mut f);
    // Involved people: producer and mix engineer, as role/name pairs.
    let mut people = Vec::new();
    for (role, who) in [("producer", &t.producers), ("mix", &t.mix_engineer)] {
        if !who.is_empty() {
            people.push(role);
            people.push(who.as_str());
        }
    }
    if !people.is_empty() {
        let mut b = vec![3];
        for (i, s) in people.iter().enumerate() {
            if i > 0 {
                b.push(0);
            }
            b.extend_from_slice(s.as_bytes());
        }
        b.push(0);
        frame(b"TIPL", &b, &mut f);
    }
    // Comment and lyrics: encoding, language, empty description, text.
    for (id, text) in [(b"COMM", &t.comment), (b"USLT", &t.lyrics)] {
        if !text.is_empty() {
            let mut b = vec![3];
            b.extend_from_slice(b"und");
            b.push(0);
            b.extend_from_slice(text.as_bytes());
            frame(id, &b, &mut f);
        }
    }
    if let Some((pic, mime)) = &t.cover {
        // Encoding, MIME type, 0, picture type 3 (front cover), empty description, the picture.
        let mut b = vec![3];
        b.extend_from_slice(mime.as_bytes());
        b.extend_from_slice(&[0, 3, 0]);
        b.extend_from_slice(pic);
        frame(b"APIC", &b, &mut f);
    }
    let mut out = b"ID3\x04\x00\x00".to_vec();
    out.extend_from_slice(&syncsafe(f.len()));
    out.extend_from_slice(&f);
    out
}

/// An MP3 file with the tag in front of its frames.
pub fn mp3_with_tags(mp3: Vec<u8>, t: &Tags) -> Vec<u8> {
    let mut out = id3v24(t);
    out.extend_from_slice(&mp3);
    out
}

/// The chunks a WAV file gets for `t` (after its samples): `LIST`/`INFO`, `bext`, `iXML` and an `id3 ` chunk holding
/// the ID3 tag, as `(id, body)` pairs for the writer to pad and place.
pub fn wav_chunks(t: &Tags, rate: u32, frames: u64) -> Vec<([u8; 4], Vec<u8>)> {
    let mut out: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut info = b"INFO".to_vec();
    let year = t.year.map(|y| y.to_string()).unwrap_or_default();
    let track = t.track_no.map(|n| n.to_string()).unwrap_or_default();
    for (id, v) in [
        (b"INAM", t.title.clone()),
        (b"IART", artist_line(t)),
        (b"IPRD", t.album.clone()),
        (b"ICRD", year),
        (b"IGNR", t.genre.clone()),
        (b"ITRK", track),
        (b"ICMT", t.comment.clone()),
        (b"ICOP", t.copyright.clone()),
        (b"IENG", t.mix_engineer.clone()),
        (b"IMUS", t.composers.clone()),
        (b"ISRC", t.isrc.clone()),
        (b"ISFT", "Eros Studio".to_string()),
    ] {
        if v.is_empty() {
            continue;
        }
        let mut body = v.into_bytes();
        body.push(0);
        info.extend_from_slice(id);
        info.extend_from_slice(&(body.len() as u32).to_le_bytes());
        info.extend_from_slice(&body);
        if body.len() % 2 == 1 {
            info.push(0);
        }
    }
    out.push((*b"LIST", info));

    // Broadcast Wave: description (256), originator (32), reference (32), date, time, time reference, version, SMPTE
    // UMID (64), loudness values (10 bytes), reserved (180), no coding history.
    let mut bext = vec![0u8; 602];
    let put = |bext: &mut Vec<u8>, at: usize, max: usize, s: &str| {
        let b = s.as_bytes();
        let n = b.len().min(max);
        bext[at..at + n].copy_from_slice(&b[..n]);
    };
    let description = [t.title.as_str(), t.artist.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" - ");
    put(&mut bext, 0, 256, &description);
    put(&mut bext, 256, 32, if t.artist.is_empty() { "Eros Studio" } else { &t.artist });
    put(&mut bext, 288, 32, &t.isrc);
    if let Some(y) = t.year {
        put(&mut bext, 320, 10, &format!("{y:04}-01-01"));
    }
    bext[338..346].copy_from_slice(&0u64.to_le_bytes());
    bext[346..348].copy_from_slice(&1u16.to_le_bytes());
    out.push((*b"bext", bext));

    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<BWFXML>\n<IXML_VERSION>1.52</IXML_VERSION>\n");
    for (tag, v) in [("PROJECT", t.album.as_str()), ("NOTE", t.comment.as_str())] {
        if !v.is_empty() {
            x.push_str(&format!("<{tag}>{}</{tag}>\n", esc(v)));
        }
    }
    x.push_str(&format!("<SPEED><FILE_SAMPLE_RATE>{rate}</FILE_SAMPLE_RATE><AUDIO_BIT_DEPTH>0</AUDIO_BIT_DEPTH></SPEED>\n<USER>\n"));
    let _ = frames;
    for (tag, v) in [
        ("TITLE", t.title.clone()),
        ("ARTIST", artist_line(t)),
        ("PRODUCER", t.producers.clone()),
        ("COMPOSER", t.composers.clone()),
        ("MIX_ENGINEER", t.mix_engineer.clone()),
        ("LABEL", t.label.clone()),
        ("COPYRIGHT", t.copyright.clone()),
        ("ISRC", t.isrc.clone()),
        ("BPM", if t.bpm > 0.0 { format!("{}", t.bpm) } else { String::new() }),
        ("KEY", t.key.clone()),
    ] {
        if !v.is_empty() {
            x.push_str(&format!("<{tag}>{}</{tag}>\n", esc(&v)));
        }
    }
    x.push_str("</USER>\n</BWFXML>\n");
    out.push((*b"iXML", x.into_bytes()));

    // The same ID3 tag, with the cover, as players that show a WAV's picture read it.
    out.push((*b"id3 ", id3v24(t)));
    out
}

/// A FLAC file with a Vorbis comment block and, with a cover, a picture block after STREAMINFO (any it already had of
/// those are replaced). A file that is not FLAC comes back as it was.
pub fn flac_with_tags(flac: Vec<u8>, t: &Tags) -> Vec<u8> {
    if !flac.starts_with(b"fLaC") {
        return flac;
    }
    // The existing blocks.
    let mut blocks: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut i = 4;
    loop {
        let Some(h) = flac.get(i..i + 4) else { return flac };
        let (last, kind) = (h[0] & 0x80 != 0, h[0] & 0x7f);
        let len = (usize::from(h[1]) << 16) | (usize::from(h[2]) << 8) | usize::from(h[3]);
        let Some(body) = flac.get(i + 4..i + 4 + len) else { return flac };
        if kind != 4 && kind != 6 {
            blocks.push((kind, body.to_vec()));
        }
        i += 4 + len;
        if last {
            break;
        }
    }
    // Vorbis comment: vendor, then NAME=value entries (all little-endian lengths).
    let mut c = Vec::new();
    let vendor = b"Eros Studio";
    c.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    c.extend_from_slice(vendor);
    let mut entries: Vec<String> = Vec::new();
    for (k, v) in [
        ("TITLE", t.title.clone()),
        ("ARTIST", artist_line(t)),
        ("ALBUMARTIST", t.artist.clone()),
        ("ALBUM", t.album.clone()),
        ("TRACKNUMBER", t.track_no.map(|n| n.to_string()).unwrap_or_default()),
        ("DATE", t.year.map(|n| n.to_string()).unwrap_or_default()),
        ("GENRE", t.genre.clone()),
        ("BPM", if t.bpm > 0.0 { format!("{}", t.bpm.round() as u32) } else { String::new() }),
        ("KEY", t.key.clone()),
        ("ISRC", t.isrc.clone()),
        ("COPYRIGHT", t.copyright.clone()),
        ("ORGANIZATION", t.label.clone()),
        ("COMPOSER", t.composers.clone()),
        ("PRODUCER", t.producers.clone()),
        ("ENGINEER", t.mix_engineer.clone()),
        ("COMMENT", t.comment.clone()),
        ("LYRICS", t.lyrics.clone()),
    ] {
        if !v.is_empty() {
            entries.push(format!("{k}={v}"));
        }
    }
    c.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for e in &entries {
        c.extend_from_slice(&(e.len() as u32).to_le_bytes());
        c.extend_from_slice(e.as_bytes());
    }
    blocks.push((4, c));
    if let Some((pic, mime)) = &t.cover {
        let (_, w, h) = crate::release::picture(pic).unwrap_or((mime, 0, 0));
        let mut p = Vec::new();
        for v in [3u32, mime.len() as u32] {
            p.extend_from_slice(&v.to_be_bytes());
        }
        p.extend_from_slice(mime.as_bytes());
        p.extend_from_slice(&0u32.to_be_bytes());
        for v in [w, h, 24, 0, pic.len() as u32] {
            p.extend_from_slice(&v.to_be_bytes());
        }
        p.extend_from_slice(pic);
        blocks.push((6, p));
    }
    let mut out = b"fLaC".to_vec();
    let n = blocks.len();
    for (k, (kind, body)) in blocks.into_iter().enumerate() {
        // A block over 16 MiB cannot be held by the 3-byte length: the picture is dropped rather than a bad file made.
        if body.len() >= 1 << 24 {
            continue;
        }
        out.push(kind | if k + 1 == n { 0x80 } else { 0 });
        out.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(&body);
    }
    out.extend_from_slice(&flac[i..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn tags() -> Tags {
        Tags {
            title: "Song".into(),
            artist: "Me".into(),
            featuring: "You".into(),
            album: "EP".into(),
            track_no: Some(3),
            year: Some(2026),
            genre: "House".into(),
            producers: "Me".into(),
            composers: "Me & Co".into(),
            mix_engineer: "Mix".into(),
            label: "Indie".into(),
            copyright: "(c) 2026 Me".into(),
            isrc: "PT-ABC-26-00001".into(),
            lyrics: "la la\nla".into(),
            comment: "hello".into(),
            bpm: 128.0,
            key: "Am".into(),
            cover: Some((Arc::new(vec![0x89, b'P', b'N', b'G', 1, 2, 3]), "image/png")),
        }
    }

    /// The frames of an ID3v2.4 tag: (id, body).
    fn frames(tag: &[u8]) -> Vec<(String, Vec<u8>)> {
        assert_eq!(&tag[..5], b"ID3\x04\x00");
        let size = tag[6..10].iter().fold(0usize, |a, &b| a << 7 | usize::from(b));
        assert_eq!(tag.len(), 10 + size, "the size is the frames'");
        let mut v = Vec::new();
        let mut i = 10;
        while i < tag.len() {
            let id = String::from_utf8(tag[i..i + 4].to_vec()).unwrap();
            let n = tag[i + 4..i + 8].iter().fold(0usize, |a, &b| a << 7 | usize::from(b));
            v.push((id, tag[i + 10..i + 10 + n].to_vec()));
            i += 10 + n;
        }
        v
    }

    #[test]
    fn id3_carries_the_text_and_the_front_cover() {
        let f = frames(&id3v24(&tags()));
        let get = |id: &str| f.iter().find(|(i, _)| i == id).map(|(_, b)| b.clone());
        let text = |id: &str| String::from_utf8(get(id).unwrap()[1..].to_vec()).unwrap();
        assert_eq!((text("TIT2").as_str(), text("TPE1").as_str(), text("TPE2").as_str()), ("Song", "Me feat. You", "Me"));
        assert_eq!((text("TALB").as_str(), text("TRCK").as_str(), text("TDRC").as_str(), text("TCON").as_str()), ("EP", "3", "2026", "House"));
        assert_eq!((text("TBPM").as_str(), text("TKEY").as_str(), text("TSRC").as_str(), text("TCOP").as_str()), ("128", "Am", "PT-ABC-26-00001", "(c) 2026 Me"));
        let uslt = get("USLT").unwrap();
        assert_eq!(&uslt[1..5], b"und\0");
        assert_eq!(&uslt[5..], b"la la\nla");
        let apic = get("APIC").unwrap();
        assert_eq!(&apic[1..11], b"image/png\0");
        assert_eq!(apic[11], 3, "front cover");
        assert_eq!(&apic[13..], &[0x89, b'P', b'N', b'G', 1, 2, 3]);
        // Nothing for what is empty.
        let f = frames(&id3v24(&Tags { title: "Only".into(), ..Default::default() }));
        assert_eq!(f.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), ["TIT2"]);
    }

    #[test]
    fn a_wav_gets_info_bext_ixml_and_an_id3_chunk_with_the_cover() {
        let c = wav_chunks(&tags(), 44100, 1000);
        assert_eq!(c.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [*b"LIST", *b"bext", *b"iXML", *b"id3 "]);
        let list = &c[0].1;
        assert_eq!(&list[..4], b"INFO");
        let has = |id: &[u8], text: &str| list.windows(4).position(|w| w == id).is_some_and(|p| list[p + 8..].starts_with(text.as_bytes()));
        assert!(has(b"INAM", "Song") && has(b"IART", "Me feat. You") && has(b"ISRC", "PT-ABC-26-00001") && has(b"ICRD", "2026"));
        let bext = &c[1].1;
        assert_eq!(bext.len(), 602);
        assert!(bext.starts_with(b"Song - Me") && &bext[256..258] == b"Me");
        let xml = String::from_utf8(c[2].1.clone()).unwrap();
        assert!(xml.contains("<BPM>128</BPM>") && xml.contains("<KEY>Am</KEY>") && xml.contains("Me &amp; Co"), "{xml}");
        assert!(frames(&c[3].1).iter().any(|(i, _)| i == "APIC"));
    }

    #[test]
    fn flac_gets_comments_and_a_picture_after_streaminfo() {
        // fLaC, a STREAMINFO block (last), then a frame-looking byte string.
        let mut flac = b"fLaC".to_vec();
        flac.extend([0x80, 0, 0, 34]);
        flac.extend([7u8; 34]);
        flac.extend(b"FRAMES");
        let out = flac_with_tags(flac.clone(), &tags());
        assert!(out.ends_with(b"FRAMES") && out.starts_with(b"fLaC"));
        assert_eq!(out[4], 0, "STREAMINFO is no longer the last block");
        assert_eq!(&out[8..42], &[7u8; 34]);
        // Vorbis comment (type 4), then the picture (type 6, last).
        assert_eq!(out[42], 4);
        let len = (usize::from(out[43]) << 16) | (usize::from(out[44]) << 8) | usize::from(out[45]);
        let body = &out[46..46 + len];
        assert!(String::from_utf8_lossy(body).contains("ISRC=PT-ABC-26-00001") && String::from_utf8_lossy(body).contains("LYRICS=la la"));
        let p = 46 + len;
        assert_eq!(out[p], 6 | 0x80);
        let plen = (usize::from(out[p + 1]) << 16) | (usize::from(out[p + 2]) << 8) | usize::from(out[p + 3]);
        assert_eq!(&out[p + 4..p + 8], &3u32.to_be_bytes(), "front cover");
        assert_eq!(p + 4 + plen, out.len() - 6);
        // Not FLAC: unchanged.
        assert_eq!(flac_with_tags(b"nope".to_vec(), &tags()), b"nope");
    }

    #[test]
    fn mp3_gets_the_tag_first() {
        let out = mp3_with_tags(vec![0xff, 0xfb, 1, 2], &tags());
        let n = id3v24(&tags()).len();
        assert_eq!(&out[n..], &[0xff, 0xfb, 1, 2]);
    }
}
