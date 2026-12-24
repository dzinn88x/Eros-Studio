// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Eros Studio's own state saved in a `.lemon` file's `LMex` chunk, where an FLP has no place for it (Eros Studio's
//! design, spec: flp/lemon-format.md "LMex"): the icons chosen with Change icon..., the effect slots' names and colours,
//! Performance mode's settings, the mixer's Plugin delay compensation ▸ Automatic and View ▸ checks, the plugin windows'
//! Scaling ▸, the channels' Show waveform preview and MIDI channel through checks, Set keyboard focus of all plugins
//! to ▸, the playlist tracks' locks to their clips, the Receive notes from ▸ locks, and the features the project uses
//! that a version without them cannot play (`FEATURES`: a version opening a file that names one it does not know
//! says which parts it does not play). Each kind is one event; its
//! payload starts with a layout version (1), and numbers are little-endian. Save writes them all (empty ones too, so a
//! file saved again holds no stale state); an FLP target drops them with the rest of `LMex`. Open reads them back from
//! a `.lemon` file only; an FLP's icons come from its icon numbers instead.

#![allow(deprecated)] // writes the project directly (`crate::locked`; control-plane step 14 removes this)
use std::collections::BTreeSet;

use crate::plugins::Plugins;
use crate::icon::ICONS;
use os_flp::{Event, FlpFile, Value, lemon};

/// The payload layout written (the first byte of each event). A reader ignores an event with a layout it does not know.
pub const LAYOUT: u8 = 1;

/// Icon owner kinds in [`lemon::ICONS`].
const CHANNEL: u8 = 0;
const TRACK: u8 = 1;
const SLOT: u8 = 2;

/// Performance flags in [`lemon::PERFORMANCE`].
pub const CLIP_PROGRESS: u8 = 1;
pub const TRACK_PROGRESS: u8 = 2;
pub const PLUS_SCENE: u8 = 4;
pub const VELOCITY_SUBCLIPS: u8 = 8;

/// Mixer flags in [`lemon::MIXER`].
const PDC_AUTO: u8 = 1;
pub const WAVEFORMS: u8 = 2;
pub const EXTRA_PROPS: u8 = 4;

/// Channel flags in [`lemon::CHANNEL_CHECKS`].
pub const WAVE_PREVIEW: u8 = 1;
pub const MIDI_THROUGH: u8 = 2;

/// Clip sources in [`lemon::TRACK_LOCKS`].
const PATTERN: u8 = 0;
const CLIP_CHANNEL: u8 = 1;

/// The features a project can use that a Eros Studio without them cannot play: one is named here when it is added,
/// and [`used`] names it for a project that uses it. A build that opens a file naming one it does not know says so
/// (`unknown_features`).
pub const FEATURES: &[&str] = &[crate::clip_reverse::FEATURE];

/// The features of [`FEATURES`] that `s` uses.
fn used(s: &crate::session::Session) -> Vec<&'static str> {
    let mut v = Vec::new();
    if crate::clip_reverse::used(&s.project) {
        v.push(crate::clip_reverse::FEATURE);
    }
    v
}

/// The features `file` names that this version does not know: the parts of the project it does not play.
pub fn unknown_features(file: &os_flp::FlpFile) -> Vec<String> {
    let Some(d) = lemon::data(file, lemon::FEATURES).filter(|d| d.first() == Some(&LAYOUT)) else { return Vec::new() };
    let mut r = Reader(&d[1..]);
    let mut out = Vec::new();
    for _ in 0..r.u32().unwrap_or(0) {
        let Some(len) = r.u16() else { break };
        let Some(name) = r.take(usize::from(len)) else { break };
        let name = String::from_utf8_lossy(name).into_owned();
        if !FEATURES.contains(&name.as_str()) && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// [`lemon::FEATURES`]: a u32 count, then each name (u16 length, UTF-8). The features `s` uses, and those its file
/// names that this version does not know: their parts are kept through a save, so the names stay too.
fn features(s: &crate::session::Session) -> Event {
    let mut names: Vec<String> = used(s).into_iter().map(String::from).collect();
    if let Some(f) = &s.file {
        names.extend(unknown_features(f));
    }
    let mut b = start(names.len());
    for name in &names {
        let name = &name.as_bytes()[..name.len().min(usize::from(u16::MAX))];
        b.extend_from_slice(&(name.len() as u16).to_le_bytes());
        b.extend_from_slice(name);
    }
    Event::new(lemon::FEATURES, Value::var(b))
}

/// What of a `.lemon` file's own state is the interface's (`events_in`): its views' choices.
pub struct Looks<'a> {
    /// The mixer's View ▸ Waveforms and Extra properties.
    pub waveforms: bool,
    pub extra: bool,
    /// The channels (by id) that show a waveform preview, and those with MIDI channel through off.
    pub wave_preview: &'a BTreeSet<u32>,
    pub through_off: &'a BTreeSet<u32>,
    /// The playlist's Performance flags ([`lemon::PERFORMANCE`]).
    pub performance: u8,
    /// The rack's note locks (`rack::NoteSrc` order).
    pub note_lock: [Option<usize>; 2],
    /// TOOLS > Set keyboard focus of all plugins to ▸ (saved on Windows and macOS, where it applies).
    pub editor_keys: bool,
}

static NO_CHANNELS: BTreeSet<u32> = BTreeSet::new();

impl Looks<'static> {
    /// Without an interface (`--serve`): the choices an interface starts with.
    pub fn none() -> Looks<'static> {
        Looks {
            waveforms: false,
            extra: true,
            wave_preview: &NO_CHANNELS,
            through_off: &NO_CHANNELS,
            performance: CLIP_PROGRESS | VELOCITY_SUBCLIPS,
            note_lock: [None; 2],
            editor_keys: true,
        }
    }
}

/// `events` on the session, with the interface's choices `looks`.
pub fn events_in(s: &crate::session::Session, plugins: &Plugins, looks: &Looks) -> Vec<Event> {
    let mut v = vec![
        icons(s),
        slot_names(s),
        slot_colors(s),
        performance(looks),
        mixer(s, looks),
        scaling(s, plugins),
        channel_checks(s, looks),
    ];
    #[cfg(any(windows, target_os = "macos"))]
    v.push(Event::new(lemon::KEY_FOCUS, Value::var([LAYOUT, u8::from(looks.editor_keys)])));
    v.push(track_locks(s));
    v.push(crate::clip_reverse::event(&s.project));
    v.push(note_locks(looks));
    v.push(features(s));
    v.extend(extra_slots(s));
    v.extend(pitch_ranges(s));
    v.extend(embedded_audio(s));
    v.extend(release_event(&s.project));
    v.push(object_ids(s));
    v
}

/// `saved_form` on the session, with the interface's choices `looks`.
pub fn saved_form_in(s: &crate::session::Session, plugins: &Plugins, looks: &Looks) -> Vec<u8> {
    let mut b = Vec::new();
    for e in events_in(s, plugins, looks).into_iter().filter(|e| e.id != lemon::KEY_FOCUS && e.id != lemon::OBJECT_IDS && e.id != lemon::EMBEDDED_AUDIO && e.id != lemon::RELEASE)
    {
        b.push(e.id);
        b.extend_from_slice(e.data().unwrap_or_default());
    }
    b
}

/// `apply`, the session's half: what of a `.lemon` file's own state belongs to the project and its plugins (plugin
/// delay compensation, the editors' scaling, the playlist tracks' locks, icons, slot names and colours), or for an FLP
/// the icons its numbers stand for.
pub fn apply_session(s: &mut crate::session::Session, file: &FlpFile) {
    if !lemon::is_lemon(file) {
        from_flp(s);
        return;
    }
    let read = |id| lemon::data(file, id).filter(|d| d.first() == Some(&LAYOUT));
    if let Some(d) = read(lemon::PITCH_RANGES) {
        let mut r = Reader(&d[1..]);
        for _ in 0..r.u32().unwrap_or(0) {
            let (Some(n), Some(range)) = (r.u16(), r.u8()) else { break };
            if let Some(c) = s.project.get_mut().channels.get_mut(usize::from(n)) {
                c.misc.pitch_range = range.clamp(1, 48);
            }
        }
    }
    // The project's own copies of its samples, before anything loads them.
    os_engine::sample::clear_embedded();
    if let Some(d) = read(lemon::EMBEDDED_AUDIO)
        && let Some(dir) = os_paths::user_dir().map(|u| u.join("embedded"))
    {
        read_embedded_audio(&d[1..], &dir);
    }
    if let Some(d) = read(lemon::RELEASE) {
        s.project.get_mut().release = read_release(&d[1..]);
    }
    // The effects past FL's ten slots first: names, colours and ids below refer to them.
    if let Some(d) = read(lemon::EXTRA_SLOTS) {
        read_extra_slots(s, &d[1..]);
    }
    // Restore stable object ids first so downstream UI state and control-plane clients keep their references.
    if let Some(d) = read(lemon::OBJECT_IDS) {
        read_object_ids(s, &d[1..]);
    }
    if let Some(&flags) = read(lemon::MIXER).as_deref().and_then(|d| d.get(1)) {
        s.project.get_mut().pdc_off = flags & PDC_AUTO == 0;
    }
    if let Some(d) = read(lemon::SCALING) {
        let mut r = Reader(&d[1..]);
        for _ in 0..r.u32().unwrap_or(0) {
            let (Some(kind), Some(n), Some(k), Some(pct)) = (r.u8(), r.u16(), r.u8(), r.u16()) else { break };
            let key = match kind {
                CHANNEL => usize::from(n),
                SLOT => crate::plugins::fx_key(n, k),
                _ => continue,
            };
            if pct > 0 {
                s.plugins.editor_scales.insert(key, f32::from(pct) / 100.0);
            }
        }
    }
    if let Some(d) = read(lemon::TRACK_LOCKS) {
        let mut r = Reader(&d[1..]);
        for _ in 0..r.u32().unwrap_or(0) {
            let (Some(a), Some(t), Some(kind), Some(v)) = (r.u16(), r.u16(), r.u8(), r.u16()) else { break };
            let src = match kind {
                PATTERN => os_model::ClipSource::Pattern(v),
                CLIP_CHANNEL => os_model::ClipSource::Channel(v),
                _ => continue,
            };
            if let Some(tr) =
                s.project.get_mut().arrangements.get_mut(usize::from(a)).and_then(|a| a.tracks.get_mut(usize::from(t)))
            {
                tr.clip_lock = Some(src);
            }
        }
    }
    if let Some(d) = read(lemon::CLIP_PROPS) {
        crate::clip_reverse::read(s.project.get_mut(), &d[1..]);
    }
    if let Some(d) = read(lemon::ICONS) {
        read_icons(s, &d[1..]);
    }
    if let Some(d) = read(lemon::SLOT_NAMES) {
        let mut r = Reader(&d[1..]);
        for _ in 0..r.u32().unwrap_or(0) {
            let (Some(t), Some(k), Some(len)) = (r.u16(), r.u8(), r.u16()) else { break };
            let Some(text) = r.take(usize::from(len)) else { break };
            if let Some(v) = s
                .project
                .get_mut()
                .mixer
                .iter_mut()
                .find(|m| m.index == t)
                .and_then(|m| {
                    m.ensure_slots(usize::from(k) + 1);
                    m.slot_names.get_mut(usize::from(k))
                })
            {
                *v = Some(String::from_utf8_lossy(text).into_owned());
            }
        }
    }
    if let Some(d) = read(lemon::SLOT_COLORS) {
        let mut r = Reader(&d[1..]);
        for _ in 0..r.u32().unwrap_or(0) {
            let (Some(t), Some(k), Some(c)) = (r.u16(), r.u8(), r.take(3)) else { break };
            if let Some(v) = s
                .project
                .get_mut()
                .mixer
                .iter_mut()
                .find(|m| m.index == t)
                .and_then(|m| {
                    m.ensure_slots(usize::from(k) + 1);
                    m.slot_colors.get_mut(usize::from(k))
                })
            {
                *v = Some(os_model::Rgb::new(c[0], c[1], c[2]));
            }
        }
    }
}

/// The icons of an opened FLP: each channel's and mixer track's icon number (events 155 and 95) that has a picture in
/// the Change icon... list ([`crate::edit::playlist::FLP_ICONS`]). A `.lemon` file's icons are its own (event 193), so a
/// choice made in Eros Studio, None too, wins over the numbers its FLP events keep.
fn from_flp(s: &mut crate::session::Session) {
    let name = |i: crate::icon::Icon| ICONS.iter().find(|(_, x)| *x == i).map(|&(n, _)| n.to_string());
    s.project.write_if(|p| {
        let mut changed = false;
        for c in &mut p.channels {
            if let Some(n) = crate::edit::playlist::flp_icon(c.rack.icon).and_then(name) {
                c.lemon_icon = Some(n);
                changed = true;
            }
        }
        for m in &mut p.mixer {
            if let Some(n) = m.icon.and_then(|i| crate::edit::playlist::flp_icon(u32::from(i))).and_then(name) {
                m.lemon_icon = Some(n);
                changed = true;
            }
        }
        changed
    });
}

/// [`lemon::ICONS`]: a u32 count, then per icon its owner's kind (u8: 0 a channel, 1 a mixer track, 2 an effect slot),
/// number (u16: the channel's position in the rack, or the mixer track) and slot (u8, 0 unless an effect slot), and the
/// icon's name (u8 length, UTF-8; the names of the Change icon... menu). A channel is kept by its position, since the
/// file holds the channels in rack order and ids are not saved.
fn icons(s: &crate::session::Session) -> Event {
    let p = &s.project;
    // Only names this version knows (as the menu offers them).
    fn known(n: &Option<String>) -> Option<&str> {
        n.as_deref().filter(|n| ICONS.iter().any(|(x, _)| x == n))
    }
    let mut v: Vec<(u8, u16, u8, &str)> = Vec::new();
    for (i, c) in p.channels.iter().enumerate() {
        v.extend(known(&c.lemon_icon).map(|n| (CHANNEL, i as u16, 0, n)));
    }
    for m in &p.mixer {
        v.extend(known(&m.lemon_icon).map(|n| (TRACK, m.index, 0, n)));
        for (k, icon) in m.slot_icons.iter().enumerate() {
            v.extend(known(icon).map(|n| (SLOT, m.index, k as u8, n)));
        }
    }
    v.sort();
    let mut b = start(v.len());
    for (kind, n, k, name) in v {
        b.push(kind);
        b.extend_from_slice(&n.to_le_bytes());
        b.push(k);
        b.push(name.len() as u8);
        b.extend_from_slice(name.as_bytes());
    }
    Event::new(lemon::ICONS, Value::var(b))
}

fn read_icons(s: &mut crate::session::Session, d: &[u8]) {
    let mut r = Reader(d);
    for _ in 0..r.u32().unwrap_or(0) {
        let (Some(kind), Some(n), Some(k), Some(len)) = (r.u8(), r.u16(), r.u8(), r.u8()) else { break };
        let Some(name) = r.take(usize::from(len)) else { break };
        // A name this version does not know (one added later) is left out.
        let Some(&(name, _)) = ICONS.iter().find(|(nm, _)| nm.as_bytes() == name) else { continue };
        let p = s.project.get_mut();
        let to = match kind {
            CHANNEL => p.channels.get_mut(usize::from(n)).map(|c| &mut c.lemon_icon),
            TRACK => p.mixer.iter_mut().find(|m| m.index == n).map(|m| &mut m.lemon_icon),
            SLOT => p.mixer.iter_mut().find(|m| m.index == n).and_then(|m| m.slot_icons.get_mut(usize::from(k))),
            _ => continue,
        };
        if let Some(to) = to {
            *to = Some(name.to_string());
        }
    }
}

/// [`lemon::EMBEDDED_AUDIO`]: a u32 count, then per sample its path (u16 length, bytes) as the project names it and its
/// `.eaudio` file (u32 length, bytes). The samples the channels use that can be read; `None` when there are none.
fn embedded_audio(s: &crate::session::Session) -> Option<Event> {
    let mut seen = std::collections::HashSet::new();
    let mut entries: Vec<(&str, std::sync::Arc<Vec<u8>>)> = Vec::new();
    for path in s.project.channels.iter().filter_map(|c| c.sample_path.as_deref()).filter(|p| !p.trim().is_empty()) {
        if !seen.insert(path) || path.len() > usize::from(u16::MAX) {
            continue;
        }
        let file = crate::plugins::resolve_sample(&s.settings, path);
        // A sample that is only in this project's own copy is kept as that copy.
        let bytes = match os_engine::eaudio::embed_bytes(std::path::Path::new(&file)) {
            Ok(b) => b,
            Err(_) => match os_engine::sample::embedded(path).and_then(|f| std::fs::read(f).ok()) {
                Some(b) => std::sync::Arc::new(b),
                None => continue,
            },
        };
        entries.push((path, bytes));
    }
    if entries.is_empty() {
        return None;
    }
    let mut b = start(entries.len());
    for (path, bytes) in entries {
        b.extend_from_slice(&(path.len() as u16).to_le_bytes());
        b.extend_from_slice(path.as_bytes());
        b.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        b.extend_from_slice(&bytes);
    }
    Some(Event::new(lemon::EMBEDDED_AUDIO, Value::var(b)))
}

/// Takes the samples out of a [`lemon::EMBEDDED_AUDIO`] payload into `dir` (the user folder's `embedded`) (a file made
/// from its content, written once) and tells the sample loader which path each stands for.
fn read_embedded_audio(d: &[u8], dir: &std::path::Path) {
    let mut r = Reader(d);
    for _ in 0..r.u32().unwrap_or(0) {
        let Some(n) = r.u16() else { break };
        let Some(path) = r.take(usize::from(n)).and_then(|b| std::str::from_utf8(b).ok()) else { break };
        let Some(len) = r.u32() else { break };
        let Some(bytes) = r.take(len as usize) else { break };
        if let Ok(file) = os_engine::eaudio::extract(bytes, dir) {
            os_engine::sample::set_embedded(path, file);
        }
    }
}

/// [`lemon::RELEASE`]: the flags (1: square cover), the track number and the year (u32, 0 for none), the texts (artist,
/// featuring, album, producers, composers, mix engineer, label, copyright, ISRC, lyrics, cover file name; each a u32
/// length and bytes), then the cover picture (u32 length, bytes). `None` while the project has no release data.
fn release_event(p: &os_model::Project) -> Option<Event> {
    let r = &p.release;
    if *r == os_model::ReleaseMeta::default() {
        return None;
    }
    let mut b = vec![LAYOUT, u8::from(r.cover_square)];
    b.extend_from_slice(&r.track_no.unwrap_or(0).to_le_bytes());
    b.extend_from_slice(&r.year.unwrap_or(0).to_le_bytes());
    for t in [&r.artist, &r.featuring, &r.album, &r.producers, &r.composers, &r.mix_engineer, &r.label, &r.copyright, &r.isrc, &r.lyrics, &r.cover_name] {
        b.extend_from_slice(&(t.len() as u32).to_le_bytes());
        b.extend_from_slice(t.as_bytes());
    }
    let cover: &[u8] = r.cover.as_deref().map_or(&[], |c| c.as_slice());
    b.extend_from_slice(&(cover.len() as u32).to_le_bytes());
    b.extend_from_slice(cover);
    Some(Event::new(lemon::RELEASE, Value::var(b)))
}

/// The release data of a [`lemon::RELEASE`] payload without its layout byte (what is cut off stays empty).
fn read_release(d: &[u8]) -> os_model::ReleaseMeta {
    let mut r = Reader(d);
    let mut m = os_model::ReleaseMeta { cover_square: r.u8().unwrap_or(0) & 1 != 0, ..Default::default() };
    m.track_no = r.u32().filter(|&n| n > 0);
    m.year = r.u32().filter(|&n| n > 0);
    let mut text = || -> Option<String> {
        let n = r.u32()? as usize;
        Some(String::from_utf8_lossy(r.take(n)?).into_owned())
    };
    let mut fields: Vec<String> = Vec::new();
    for _ in 0..11 {
        match text() {
            Some(t) => fields.push(t),
            None => break,
        }
    }
    let mut it = fields.into_iter();
    for slot in [&mut m.artist, &mut m.featuring, &mut m.album, &mut m.producers, &mut m.composers, &mut m.mix_engineer, &mut m.label, &mut m.copyright, &mut m.isrc, &mut m.lyrics, &mut m.cover_name] {
        if let Some(t) = it.next() {
            *slot = t;
        }
    }
    if let Some(n) = r.u32() && let Some(bytes) = r.take(n as usize).filter(|b| !b.is_empty()) {
        m.cover = Some(std::sync::Arc::new(bytes.to_vec()));
    }
    m
}

/// [`lemon::PITCH_RANGES`]: a u32 count, then per channel with a range other than 2 its place (u16) and range (u8).
/// `None` when every channel has the default, so such projects save as before.
fn pitch_ranges(s: &crate::session::Session) -> Option<Event> {
    let v: Vec<(u16, u8)> = s
        .project
        .channels
        .iter()
        .enumerate()
        .filter(|(_, c)| c.misc.pitch_range != 2)
        .map(|(n, c)| (n as u16, c.misc.pitch_range))
        .collect();
    if v.is_empty() {
        return None;
    }
    let mut b = start(v.len());
    for (n, r) in v {
        b.extend_from_slice(&n.to_le_bytes());
        b.push(r);
    }
    Some(Event::new(lemon::PITCH_RANGES, Value::var(b)))
}

/// [`lemon::EXTRA_SLOTS`]: a u32 count, then per effect past slot 10 its mixer track (u16), slot (u8), switch (u8),
/// mix level (f64), CPU flags (u8: 1 threaded, 2 auto-bypass), plugin name (u16 length, UTF-8) and state (u32 length).
/// `None` when no track has one, so projects that keep to ten slots save as before.
fn extra_slots(s: &crate::session::Session) -> Option<Event> {
    let mut n = 0usize;
    let mut body = Vec::new();
    for m in &s.project.mixer {
        for (k, slot) in m.slots.iter().enumerate().skip(os_model::SLOTS) {
            let Some(p) = slot else { continue };
            let Ok(k) = u8::try_from(k) else { continue };
            let name = &p.name.as_bytes()[..p.name.len().min(usize::from(u16::MAX))];
            body.extend_from_slice(&m.index.to_le_bytes());
            body.push(k);
            body.push(u8::from(m.slot_on[usize::from(k)]));
            body.extend_from_slice(&m.slot_mix[usize::from(k)].to_le_bytes());
            let cpu = m.slot_cpu[usize::from(k)];
            body.push(u8::from(cpu.threaded) | u8::from(cpu.smart_disable) << 1);
            body.extend_from_slice(&(name.len() as u16).to_le_bytes());
            body.extend_from_slice(name);
            body.extend_from_slice(&(p.state.len() as u32).to_le_bytes());
            body.extend_from_slice(&p.state);
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    let mut b = start(n);
    b.extend(body);
    Some(Event::new(lemon::EXTRA_SLOTS, Value::var(b)))
}

/// Puts the effects [`extra_slots`] wrote back into their slots (a cut entry and the ones after it are left out).
fn read_extra_slots(s: &mut crate::session::Session, data: &[u8]) {
    let mut r = Reader(data);
    for _ in 0..r.u32().unwrap_or(0) {
        let (Some(t), Some(k), Some(on), Some(mix), Some(cpu), Some(len)) =
            (r.u16(), r.u8(), r.u8(), r.take(8), r.u8(), r.u16())
        else {
            break;
        };
        let Some(name) = r.take(usize::from(len)).map(|b| String::from_utf8_lossy(b).into_owned()) else { break };
        let Some(state) = r.u32().and_then(|n| r.take(n as usize)).map(<[u8]>::to_vec) else { break };
        let mix = f64::from_le_bytes(mix.try_into().unwrap_or_default());
        if let Some(m) = s.project.get_mut().mixer.iter_mut().find(|m| m.index == t) {
            let k = usize::from(k);
            m.ensure_slots(k + 1);
            m.slots[k] = Some(os_model::SlotPlugin { id: os_model::Id::NONE, name, state });
            m.slot_on[k] = on != 0;
            m.slot_mix[k] = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 1.0 };
            m.slot_cpu[k] = os_model::PluginCpu { threaded: cpu & 1 != 0, smart_disable: cpu & 2 != 0 };
        }
    }
}

/// [`lemon::SLOT_NAMES`]: a u32 count, then per slot its mixer track (u16), slot (u8) and name (u16 length, UTF-8).
fn slot_names(s: &crate::session::Session) -> Event {
    let mut v: Vec<((u16, u8), &String)> = Vec::new();
    for m in &s.project.mixer {
        v.extend(m.slot_names.iter().enumerate().filter_map(|(k, n)| Some(((m.index, k as u8), n.as_ref()?))));
    }
    v.sort();
    let mut b = start(v.len());
    for ((t, k), name) in v {
        let name = &name.as_bytes()[..name.len().min(usize::from(u16::MAX))];
        b.extend_from_slice(&t.to_le_bytes());
        b.push(k);
        b.extend_from_slice(&(name.len() as u16).to_le_bytes());
        b.extend_from_slice(name);
    }
    Event::new(lemon::SLOT_NAMES, Value::var(b))
}

/// [`lemon::SLOT_COLORS`]: a u32 count, then per slot its mixer track (u16), slot (u8) and colour (u8 red, green, blue).
pub fn slot_colors(s: &crate::session::Session) -> Event {
    let mut v: Vec<((u16, u8), &os_model::Rgb)> = Vec::new();
    for m in &s.project.mixer {
        v.extend(m.slot_colors.iter().enumerate().filter_map(|(k, c)| Some(((m.index, k as u8), c.as_ref()?))));
    }
    v.sort_by_key(|(k, _)| *k);
    let mut b = start(v.len());
    for ((t, k), c) in v {
        b.extend_from_slice(&t.to_le_bytes());
        b.extend_from_slice(&[k, c.r, c.g, c.b]);
    }
    Event::new(lemon::SLOT_COLORS, Value::var(b))
}

/// [`lemon::PERFORMANCE`]: one u8 of flags: 1 Performance clip progress, 2 Performance track progress, 4 Ctrl+click
/// triggers +Scene, 8 Velocity picks sub-clips.
pub fn performance(looks: &Looks) -> Event {
    Event::new(lemon::PERFORMANCE, Value::var([LAYOUT, looks.performance]))
}

/// [`lemon::MIXER`]: one u8 of flags: 1 Plugin delay compensation ▸ Automatic, 2 View ▸ Waveforms, 4 View ▸ Extra
/// properties.
pub fn mixer(s: &crate::session::Session, looks: &Looks) -> Event {
    let flags = [(!s.project.pdc_off, PDC_AUTO), (looks.waveforms, WAVEFORMS), (looks.extra, EXTRA_PROPS)];
    Event::new(lemon::MIXER, Value::var([LAYOUT, flags.iter().filter(|(on, _)| *on).fold(0, |f, (_, bit)| f | bit)]))
}

/// [`lemon::SCALING`]: a u32 count, then per plugin window its owner's kind (u8: 0 a channel, 2 an effect slot, as in
/// [`lemon::ICONS`]), number (u16: the channel's rack position, or the mixer track), slot (u8, 0 for a channel) and
/// scale (u16 percent). Windows at Main are not listed; a container's members are not kept.
fn scaling(s: &crate::session::Session, plugins: &Plugins) -> Event {
    let mut v = Vec::new();
    for (&key, &k) in &plugins.editor_scales {
        let pct = (k * 100.0).round() as u16;
        match crate::plugins::fx_of(key) {
            Some((t, slot)) => v.push((SLOT, t, slot, pct)),
            None if key < s.project.channels.len() => v.push((CHANNEL, key as u16, 0, pct)),
            None => {}
        }
    }
    v.sort();
    let mut b = start(v.len());
    for (kind, n, slot, pct) in v {
        b.push(kind);
        b.extend_from_slice(&n.to_le_bytes());
        b.push(slot);
        b.extend_from_slice(&pct.to_le_bytes());
    }
    Event::new(lemon::SCALING, Value::var(b))
}

/// [`lemon::CHANNEL_CHECKS`]: a u32 count, then per channel in rack order its position (u16) and flags (u8: 1 Show
/// waveform preview, 2 MIDI channel through).
fn channel_checks(s: &crate::session::Session, looks: &Looks) -> Event {
    let mut b = start(s.project.channels.len());
    for (i, c) in s.project.channels.iter().enumerate() {
        let mut flags = 0;
        if looks.wave_preview.contains(&c.id.0) {
            flags |= WAVE_PREVIEW;
        }
        if !looks.through_off.contains(&c.id.0) {
            flags |= MIDI_THROUGH;
        }
        b.extend_from_slice(&(i as u16).to_le_bytes());
        b.push(flags);
    }
    Event::new(lemon::CHANNEL_CHECKS, Value::var(b))
}

/// [`lemon::TRACK_LOCKS`]: a u32 count, then per locked playlist track its arrangement (u16, 0-based), track (u16,
/// 0-based) and source (u8: 0 a pattern, 1 an audio or automation channel; u16: the 1-based pattern number or the
/// channel's rack position).
fn track_locks(s: &crate::session::Session) -> Event {
    let mut v = Vec::new();
    for (a, arr) in s.project.arrangements.iter().enumerate() {
        for (t, tr) in arr.tracks.iter().enumerate() {
            match tr.clip_lock {
                Some(os_model::ClipSource::Pattern(p)) => v.push((a as u16, t as u16, PATTERN, p)),
                Some(os_model::ClipSource::Channel(c)) => v.push((a as u16, t as u16, CLIP_CHANNEL, c)),
                None => {}
            }
        }
    }
    let mut b = start(v.len());
    for (a, t, kind, n) in v {
        b.extend_from_slice(&a.to_le_bytes());
        b.extend_from_slice(&t.to_le_bytes());
        b.push(kind);
        b.extend_from_slice(&n.to_le_bytes());
    }
    Event::new(lemon::TRACK_LOCKS, Value::var(b))
}

/// [`lemon::NOTE_LOCKS`]: a u32 count, then per locked note source its kind (u8: 0 the computer keyboard, 1 the Touch
/// controller, as `rack::NoteSrc` orders them) and the channel's rack position (u16).
fn note_locks(looks: &Looks) -> Event {
    let locks: Vec<(u8, u16)> =
        looks.note_lock.iter().enumerate().filter_map(|(src, row)| Some((src as u8, (*row)? as u16))).collect();
    let mut b = start(locks.len());
    for (src, row) in locks {
        b.push(src);
        b.extend_from_slice(&row.to_le_bytes());
    }
    Event::new(lemon::NOTE_LOCKS, Value::var(b))
}

/// [`lemon::OBJECT_IDS`]: stable `os_model::Id` values for every channel, pattern (+ notes/controls), mixer track (+
/// effect slots), arrangement (+ clips/markers/playlist tracks), and automation (+ points).
fn object_ids(s: &crate::session::Session) -> Event {
    let p = &s.project;
    let mut b = vec![LAYOUT];
    let push_u32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let push_u16 = |b: &mut Vec<u8>, v: u16| b.extend_from_slice(&v.to_le_bytes());

    // Channels (rack order).
    push_u32(&mut b, p.channels.len() as u32);
    for c in &p.channels {
        push_u32(&mut b, c.id.0);
    }
    // Patterns (matched by pattern number on read) + notes & controls.
    push_u32(&mut b, p.patterns.len() as u32);
    for q in &p.patterns {
        push_u16(&mut b, q.number);
        push_u32(&mut b, q.id.0);
        push_u32(&mut b, q.notes.len() as u32);
        for n in &q.notes {
            push_u32(&mut b, n.id.0);
        }
        push_u32(&mut b, q.controls.len() as u32);
        for c in &q.controls {
            push_u32(&mut b, c.id.0);
        }
    }
    // Mixer tracks (matched by mixer track index) + occupied effect slots.
    push_u32(&mut b, p.mixer.len() as u32);
    for m in &p.mixer {
        push_u16(&mut b, m.index);
        push_u32(&mut b, m.id.0);
        let occupied: Vec<(u8, u32)> =
            m.slots.iter().enumerate().filter_map(|(k, sl)| Some((k as u8, sl.as_ref()?.id.0))).collect();
        b.push(occupied.len() as u8);
        for (k, id) in occupied {
            b.push(k);
            push_u32(&mut b, id);
        }
    }
    // Arrangements (in order) + clips, markers, playlist tracks.
    push_u32(&mut b, p.arrangements.len() as u32);
    for a in &p.arrangements {
        push_u32(&mut b, a.id.0);
        push_u32(&mut b, a.clips.len() as u32);
        for c in &a.clips {
            push_u32(&mut b, c.id.0);
        }
        push_u32(&mut b, a.markers.len() as u32);
        for mk in &a.markers {
            push_u32(&mut b, mk.id.0);
        }
        push_u32(&mut b, a.tracks.len() as u32);
        for tr in &a.tracks {
            push_u32(&mut b, tr.id.0);
        }
    }
    // Automations (in order) + points.
    push_u32(&mut b, p.automations.len() as u32);
    for au in &p.automations {
        push_u32(&mut b, au.points.len() as u32);
        for pt in &au.points {
            push_u32(&mut b, pt.id.0);
        }
    }
    Event::new(lemon::OBJECT_IDS, Value::var(b))
}

fn read_object_ids(s: &mut crate::session::Session, d: &[u8]) {
    let mut r = Reader(d);
    let set = |dst: &mut os_model::Id, v: u32| {
        if v != 0 {
            *dst = os_model::Id(v);
        }
    };
    {
        let p = s.project.get_mut();
        // Channels.
        let Some(n_ch) = r.u32() else { return };
        for i in 0..n_ch as usize {
            let Some(id) = r.u32() else { return };
            if let Some(c) = p.channels.get_mut(i) {
                set(&mut c.id, id);
            }
        }
        // Patterns + notes & controls.
        let Some(n_pat) = r.u32() else { return };
        for _ in 0..n_pat {
            let (Some(num), Some(pid), Some(n_notes)) = (r.u16(), r.u32(), r.u32()) else { return };
            let mut note_ids = Vec::with_capacity((n_notes as usize).min(1024));
            for _ in 0..n_notes {
                let Some(id) = r.u32() else { return };
                note_ids.push(id);
            }
            let Some(n_ctrl) = r.u32() else { return };
            let mut ctrl_ids = Vec::with_capacity((n_ctrl as usize).min(1024));
            for _ in 0..n_ctrl {
                let Some(id) = r.u32() else { return };
                ctrl_ids.push(id);
            }
            if let Some(q) = p.patterns.iter_mut().find(|q| q.number == num) {
                set(&mut q.id, pid);
                for (n, id) in q.notes.iter_mut().zip(note_ids) {
                    set(&mut n.id, id);
                }
                for (c, id) in q.controls.iter_mut().zip(ctrl_ids) {
                    set(&mut c.id, id);
                }
            }
        }
        // Mixer tracks + slots.
        let Some(n_mix) = r.u32() else { return };
        for _ in 0..n_mix {
            let (Some(idx), Some(mid), Some(n_slots)) = (r.u16(), r.u32(), r.u8()) else { return };
            let mut slot_ids = Vec::with_capacity(usize::from(n_slots));
            for _ in 0..n_slots {
                let (Some(k), Some(sid)) = (r.u8(), r.u32()) else { return };
                slot_ids.push((k, sid));
            }
            if let Some(m) = p.mixer.iter_mut().find(|m| m.index == idx) {
                set(&mut m.id, mid);
                for (k, sid) in slot_ids {
                    if let Some(Some(sl)) = m.slots.get_mut(usize::from(k)) {
                        set(&mut sl.id, sid);
                    }
                }
            }
        }
        // Arrangements + clips, markers, tracks.
        let Some(n_arr) = r.u32() else { return };
        for a_idx in 0..n_arr as usize {
            let (Some(aid), Some(n_clips)) = (r.u32(), r.u32()) else { return };
            let mut clip_ids = Vec::with_capacity((n_clips as usize).min(1024));
            for _ in 0..n_clips {
                let Some(id) = r.u32() else { return };
                clip_ids.push(id);
            }
            let Some(n_markers) = r.u32() else { return };
            let mut marker_ids = Vec::with_capacity((n_markers as usize).min(256));
            for _ in 0..n_markers {
                let Some(id) = r.u32() else { return };
                marker_ids.push(id);
            }
            let Some(n_tracks) = r.u32() else { return };
            let mut track_ids = Vec::with_capacity((n_tracks as usize).min(512));
            for _ in 0..n_tracks {
                let Some(id) = r.u32() else { return };
                track_ids.push(id);
            }
            if let Some(a) = p.arrangements.get_mut(a_idx) {
                set(&mut a.id, aid);
                for (c, id) in a.clips.iter_mut().zip(clip_ids) {
                    set(&mut c.id, id);
                }
                for (mk, id) in a.markers.iter_mut().zip(marker_ids) {
                    set(&mut mk.id, id);
                }
                for (tr, id) in a.tracks.iter_mut().zip(track_ids) {
                    set(&mut tr.id, id);
                }
            }
        }
        // Automations + points.
        let Some(n_auto) = r.u32() else { return };
        for au_idx in 0..n_auto as usize {
            let Some(n_pts) = r.u32() else { return };
            let mut pt_ids = Vec::with_capacity((n_pts as usize).min(1024));
            for _ in 0..n_pts {
                let Some(id) = r.u32() else { return };
                pt_ids.push(id);
            }
            if let Some(au) = p.automations.get_mut(au_idx) {
                for (pt, id) in au.points.iter_mut().zip(pt_ids) {
                    set(&mut pt.id, id);
                }
            }
        }
    }
    crate::control::ids::forget(&mut s.control.ids);
    s.control.ids.advance_past(&s.project);
    s.control.settle(s.project.get_mut());
}

/// A payload's layout version and entry count.
pub fn start(count: usize) -> Vec<u8> {
    let mut b = vec![LAYOUT];
    b.extend_from_slice(&(count as u32).to_le_bytes());
    b
}

/// Reads a payload front to back; `None` once it runs out (a cut entry and the ones after it are left out).
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

#[cfg(any(test, feature = "test-util"))]
mod tests {

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("os_lemon_state_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn object_ids_survive_lemon_save_and_reopen() {
        let d = dir("object_ids");
        let path = d.join("song.lemon");
        let st = crate::settings_file::SettingsStore::memory();
        let mut s = crate::session::Session::new(
            crate::projects::default_project(&st),
            crate::transport::Transport::new(None),
            st,
        );
        {
            let tpl = crate::projects::test_project().channels[0].clone();
            let p = s.project.get_mut();
            p.channels.push(tpl.clone());
            p.channels.push(tpl);
            p.patterns[0].notes.push(os_model::Note::step(0, 0));
            p.patterns[0].notes.push(os_model::Note::step(1, 96));
        }
        // Assign non-default high ids to prove restored ids come from the file, not fresh numbering.
        s.control.settle(s.project.get_mut());
        {
            let p = s.project.get_mut();
            p.channels[0].id = os_model::Id(77);
            p.channels[1].id = os_model::Id(88);
            p.patterns[0].id = os_model::Id(123);
            p.mixer[0].id = os_model::Id(456);
            p.patterns[0].notes[0].id = os_model::Id(crate::control::ids::PARTS + 42);
            p.patterns[0].notes[1].id = os_model::Id(crate::control::ids::PARTS + 99);
        }
        let (res, msg) = crate::project_io::save(&mut s, &path);
        assert!(res.is_ok(), "{msg}");

        let st2 = crate::settings_file::SettingsStore::memory();
        let mut reopened = crate::session::Session::new(
            crate::projects::default_project(&st2),
            crate::transport::Transport::new(None),
            st2,
        );
        let (file, proj, _) = crate::project_io::read(&path).unwrap();
        crate::project_io::open_in(&mut reopened, file.clone(), proj, path.clone());
        super::apply_session(&mut reopened, &file);

        assert_eq!(reopened.project.channels[0].id.0, 77);
        assert_eq!(reopened.project.channels[1].id.0, 88);
        assert_eq!(reopened.project.patterns[0].id.0, 123);
        assert_eq!(reopened.project.mixer[0].id.0, 456);
        assert_eq!(reopened.project.patterns[0].notes[0].id.0, crate::control::ids::PARTS + 42);
        assert_eq!(reopened.project.patterns[0].notes[1].id.0, crate::control::ids::PARTS + 99);
        // Newly allocated ids after reopen must sit strictly above all restored ids.
        assert!(reopened.control.ids.fresh().0 > 456);
        assert!(reopened.control.ids.part().0 > crate::control::ids::PARTS + 99);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A project keeps its samples inside itself: after the original files are gone, the paths still load, from the copies.
    #[test]
    fn samples_are_kept_inside_the_eros_file() {
        let d = dir("embedded_audio");
        let wav = d.join("Pluck_Note.wav");
        let pcm: Vec<f32> = (0..20_000).flat_map(|i| [(i as f32 * 0.07).sin() * 0.5, (i as f32 * 0.04).cos() * 0.3]).collect();
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&wav).unwrap(), 44100, &pcm).unwrap();
        let st = crate::settings_file::SettingsStore::memory();
        let mut s = crate::session::Session::new(crate::projects::default_project(&st), crate::transport::Transport::new(None), st);
        let path = wav.to_string_lossy().into_owned();
        let tpl = crate::projects::test_project().channels[0].clone();
        s.project.get_mut().channels.extend([tpl.clone(), tpl]);
        s.project.get_mut().channels[0].sample_path = Some(path.clone());
        s.project.get_mut().channels[1].sample_path = Some(d.join("gone.wav").to_string_lossy().into_owned());
        let file = d.join("song.eros");
        let (res, msg) = crate::project_io::save(&mut s, &file);
        assert!(res.is_ok(), "{msg}");
        let (read, _, _) = crate::project_io::read(&file).unwrap();
        let payload = os_flp::lemon::data(&read, os_flp::lemon::EMBEDDED_AUDIO).expect("the samples are in the file");
        // One sample only: the second path names no file.
        assert_eq!(u32::from_le_bytes(payload[1..5].try_into().unwrap()), 1);
        let raw = std::fs::metadata(&wav).unwrap().len();
        assert!(payload.len() as u64 * 2 < raw, "{} kept for {raw} of audio", payload.len());
        // The original goes; the project's copy stands in for it.
        std::fs::remove_file(&wav).unwrap();
        os_engine::sample::clear_embedded();
        assert!(os_engine::sample::load(&wav).is_err());
        super::read_embedded_audio(&payload[1..], &d.join("embedded"));
        let back = os_engine::sample::load(&wav).expect("the embedded copy loads");
        assert_eq!(back.frames(), 20_000);
        let mut lib = os_engine::SampleLibrary::new(None);
        assert_eq!(lib.get(&path).map(|s| s.frames()), Some(20_000));
        os_engine::sample::clear_embedded();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The release data and the cover are kept in an `.eros` file and come back; an FLP keeps none.
    #[test]
    fn release_data_and_cover_are_kept_inside_the_eros_file() {
        let d = dir("release_meta");
        let st = crate::settings_file::SettingsStore::memory();
        let mut s = crate::session::Session::new(crate::projects::default_project(&st), crate::transport::Transport::new(None), st);
        let cover = std::sync::Arc::new((0..5000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>());
        {
            let r = &mut s.project.get_mut().release;
            r.artist = "Eros".into();
            r.isrc = "PT-ABC-26-00001".into();
            r.lyrics = "line one\nline two".into();
            r.track_no = Some(4);
            r.year = Some(2026);
            r.cover_square = true;
            r.cover_name = "front.png".into();
            r.cover = Some(cover.clone());
        }
        let file = d.join("song.eros");
        let (res, msg) = crate::project_io::save(&mut s, &file);
        assert!(res.is_ok(), "{msg}");
        let (read, _, _) = crate::project_io::read(&file).unwrap();
        let st2 = crate::settings_file::SettingsStore::memory();
        let mut s2 = crate::session::Session::new(crate::projects::default_project(&st2), crate::transport::Transport::new(None), st2);
        super::apply_session(&mut s2, &read);
        let r = &s2.project.release;
        assert_eq!((r.artist.as_str(), r.isrc.as_str(), r.lyrics.as_str()), ("Eros", "PT-ABC-26-00001", "line one\nline two"));
        assert_eq!((r.track_no, r.year, r.cover_square, r.cover_name.as_str()), (Some(4), Some(2026), true, "front.png"));
        assert_eq!(r.cover.as_deref(), Some(&*cover));
        let _ = std::fs::remove_dir_all(&d);
    }
}
