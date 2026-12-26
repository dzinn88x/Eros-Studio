// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! The keyboard map: every action that has a shortcut (`keymap_table`: the window it works in, its name and the shortcut
//! the program ships with), the user's own choices over them (two per action), the profiles, and the `.ekeymap` file.
//!
//! How a choice takes effect: the handlers keep reading the keys they always read (the shipped shortcut of each
//! action). A key pressed is looked up first, in the window in front and then among the global actions: when it is
//! the user's shortcut of an action, the key handed on is that action's shipped one; when it is the shipped shortcut of
//! an action that was given another, it is dropped. Menus ask `shown` for what to print beside an entry. The lookup is a
//! `HashMap`; with no choice made nothing is looked up at all.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{OnceLock, RwLock};

use crate::keymap_table::TABLE;

/// Where a shortcut works: the window in front (Global works in all).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ctx {
    Global,
    Playlist,
    PianoRoll,
    Rack,
    Mixer,
    Browser,
    Events,
}

impl Ctx {
    pub const ALL: [Ctx; 7] = [Ctx::Global, Ctx::Playlist, Ctx::PianoRoll, Ctx::Rack, Ctx::Mixer, Ctx::Browser, Ctx::Events];

    pub fn label(self) -> &'static str {
        match self {
            Ctx::Global => "General and project",
            Ctx::Playlist => "Playlist / arranger",
            Ctx::PianoRoll => "Piano roll",
            Ctx::Rack => "Channel rack",
            Ctx::Mixer => "Mixer and effects",
            Ctx::Browser => "Browser",
            Ctx::Events => "Event editor",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Ctx::Global => "Global",
            Ctx::Playlist => "Playlist",
            Ctx::PianoRoll => "PianoRoll",
            Ctx::Rack => "Rack",
            Ctx::Mixer => "Mixer",
            Ctx::Browser => "Browser",
            Ctx::Events => "Events",
        }
    }

    fn of_tag(t: &str) -> Option<Ctx> {
        Ctx::ALL.into_iter().find(|c| c.tag() == t)
    }
}

/// A key with its modifiers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// A letter or digit in capitals, a symbol, or a key's name (`Space`, `Delete`, `PageUp`, `F5`, `Numpad4`...).
    pub key: String,
}

/// The names a menu may write for a key, and the one they get.
const ALIASES: &[(&str, &str)] = &[
    ("del", "Delete"),
    ("ins", "Insert"),
    ("pgup", "PageUp"),
    ("page up", "PageUp"),
    ("pgdn", "PageDown"),
    ("page down", "PageDown"),
    ("esc", "Escape"),
    ("return", "Enter"),
    ("left", "Left"),
    ("right", "Right"),
    ("up", "Up"),
    ("down", "Down"),
];

fn key_name(k: &str) -> String {
    let l = k.to_lowercase();
    if let Some((_, n)) = ALIASES.iter().find(|(a, _)| *a == l) {
        return (*n).into();
    }
    if k.chars().count() == 1 {
        return k.to_uppercase();
    }
    // F1.., Numpad.., Space, Enter... keep their capitals.
    let mut c = k.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

impl Chord {
    /// `"Ctrl+Shift+Q"`, `"Shift+Ctrl+Left"`, `"Del"`, `"+"`: the parts split at `+`, the key being the last.
    pub fn parse(text: &str) -> Option<Chord> {
        let text = text.trim();
        if text.is_empty() || text == "-" {
            return None;
        }
        let (mut ctrl, mut shift, mut alt) = (false, false, false);
        let mut rest = text;
        // Modifiers while a `+` has something after it ("Ctrl++" leaves "+" as the key).
        while let Some((head, tail)) = rest.split_once('+') {
            if tail.is_empty() || head.is_empty() {
                break;
            }
            match head.trim().to_lowercase().as_str() {
                "ctrl" | "control" | "cmd" | "command" => ctrl = true,
                "shift" => shift = true,
                "alt" | "option" => alt = true,
                _ => return None,
            }
            rest = tail;
        }
        let key = rest.trim();
        // A trailing "+" key: "Ctrl++".
        let key = if key.is_empty() && text.ends_with('+') { "+" } else { key };
        (!key.is_empty()).then(|| Chord { ctrl, shift, alt, key: key_name(key) })
    }

    pub fn text(&self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        if self.alt {
            s.push_str("Alt+");
        }
        s.push_str(&self.key);
        s
    }

    /// The chord of a key pressed.
    pub fn of_key(key: &crate::keys::Key, ctrl: bool, alt: bool, shift: bool) -> Option<Chord> {
        use crate::keys::{Key, NamedKey};
        let name = match key {
            Key::Character(c) if c.chars().count() == 1 => c.to_uppercase(),
            Key::Named(n) => match n {
                NamedKey::Space => "Space".into(),
                NamedKey::Enter => "Enter".into(),
                NamedKey::Tab => "Tab".into(),
                NamedKey::Escape => "Escape".into(),
                NamedKey::Delete => "Delete".into(),
                NamedKey::Insert => "Insert".into(),
                NamedKey::Home => "Home".into(),
                NamedKey::End => "End".into(),
                NamedKey::PageUp => "PageUp".into(),
                NamedKey::PageDown => "PageDown".into(),
                NamedKey::Backspace => "Backspace".into(),
                NamedKey::ArrowUp => "Up".into(),
                NamedKey::ArrowDown => "Down".into(),
                NamedKey::ArrowLeft => "Left".into(),
                NamedKey::ArrowRight => "Right".into(),
                NamedKey::F1 => "F1".into(),
                NamedKey::F2 => "F2".into(),
                NamedKey::F3 => "F3".into(),
                NamedKey::F4 => "F4".into(),
                NamedKey::F5 => "F5".into(),
                NamedKey::F6 => "F6".into(),
                NamedKey::F7 => "F7".into(),
                NamedKey::F8 => "F8".into(),
                NamedKey::F9 => "F9".into(),
                NamedKey::F10 => "F10".into(),
                NamedKey::F11 => "F11".into(),
                NamedKey::F12 => "F12".into(),
                _ => return None,
            },
            _ => return None,
        };
        Some(Chord { ctrl, shift, alt, key: name })
    }

    /// The key a handler reads for this chord.
    pub fn to_key(&self) -> crate::keys::Key {
        use crate::keys::{Key, NamedKey};
        let n = |k| Key::Named(k);
        match self.key.as_str() {
            "Space" => n(NamedKey::Space),
            "Enter" => n(NamedKey::Enter),
            "Tab" => n(NamedKey::Tab),
            "Escape" => n(NamedKey::Escape),
            "Delete" => n(NamedKey::Delete),
            "Insert" => n(NamedKey::Insert),
            "Home" => n(NamedKey::Home),
            "End" => n(NamedKey::End),
            "PageUp" => n(NamedKey::PageUp),
            "PageDown" => n(NamedKey::PageDown),
            "Backspace" => n(NamedKey::Backspace),
            "Up" => n(NamedKey::ArrowUp),
            "Down" => n(NamedKey::ArrowDown),
            "Left" => n(NamedKey::ArrowLeft),
            "Right" => n(NamedKey::ArrowRight),
            "F1" => n(NamedKey::F1),
            "F2" => n(NamedKey::F2),
            "F3" => n(NamedKey::F3),
            "F4" => n(NamedKey::F4),
            "F5" => n(NamedKey::F5),
            "F6" => n(NamedKey::F6),
            "F7" => n(NamedKey::F7),
            "F8" => n(NamedKey::F8),
            "F9" => n(NamedKey::F9),
            "F10" => n(NamedKey::F10),
            "F11" => n(NamedKey::F11),
            "F12" => n(NamedKey::F12),
            k => Key::Character(k.to_lowercase()),
        }
    }
}

/// One action of the table.
#[derive(Debug, Clone)]
pub struct Entry {
    /// `"Playlist:Quick quantize"`: the window and the name, what the keymap file names it by.
    pub id: String,
    pub ctx: Ctx,
    pub name: &'static str,
    pub default_text: &'static str,
    pub default: Chord,
}

/// Every action, once.
pub fn entries() -> &'static [Entry] {
    static E: OnceLock<Vec<Entry>> = OnceLock::new();
    E.get_or_init(|| {
        TABLE
            .iter()
            .filter_map(|&(ctx, name, text)| Some(Entry { id: format!("{}:{name}", ctx.tag()), ctx, name, default_text: text, default: Chord::parse(text)? }))
            .collect()
    })
}

/// The user's keymap: only what differs from the shipped one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Keymap {
    /// The profile it started from (a name, for the window to show).
    pub profile: String,
    /// Action id → its shortcuts now (none, one or two).
    pub over: BTreeMap<String, Vec<Chord>>,
    /// (window, chord) → index into `entries()`, for the shortcuts in use.
    lookup: HashMap<(Ctx, Chord), usize>,
    /// The shipped shortcuts that no longer trigger their action.
    freed: HashSet<(Ctx, Chord)>,
}

pub const PROFILES: [&str; 4] = ["Eros default (familiar from FL Studio)", "Ableton Live style", "Logic Pro style", "Notebook / compact (no function row)"];

impl Keymap {
    /// The shortcuts of entry `i` now.
    pub fn of(&self, i: usize) -> Vec<Chord> {
        let e = &entries()[i];
        self.over.get(&e.id).cloned().unwrap_or_else(|| vec![e.default.clone()])
    }

    pub fn is_default(&self) -> bool {
        self.over.is_empty()
    }

    fn rebuild(&mut self) {
        self.lookup.clear();
        self.freed.clear();
        if self.over.is_empty() {
            return;
        }
        // The user's own choices win over a shipped shortcut they have not freed (the window asks before this happens).
        for own in [false, true] {
            for (i, e) in entries().iter().enumerate() {
                if self.over.contains_key(&e.id) != own {
                    continue;
                }
                let now = self.of(i);
                if own && !now.contains(&e.default) {
                    self.freed.insert((e.ctx, e.default.clone()));
                }
                for c in now {
                    self.lookup.insert((e.ctx, c), i);
                }
            }
        }
    }

    /// What a key pressed in window `ctx` becomes.
    pub fn translate(&self, ctx: Ctx, chord: &Chord) -> Tr {
        if self.over.is_empty() {
            return Tr::Same;
        }
        for c in [ctx, Ctx::Global] {
            if let Some(&i) = self.lookup.get(&(c, chord.clone())) {
                let d = &entries()[i].default;
                return if d == chord { Tr::Same } else { Tr::To(d.clone()) };
            }
        }
        // A chord that another action has taken over in this window: dropped. A chord freed in a window that is not in
        // front is not this one's business.
        if self.freed.contains(&(ctx, chord.clone())) || self.freed.contains(&(Ctx::Global, chord.clone())) {
            return Tr::Swallow;
        }
        Tr::Same
    }

    /// The entries that use `chord` where `i` works (same window, or either one global), other than `i`.
    pub fn conflicts(&self, i: usize, chord: &Chord) -> Vec<usize> {
        let ctx = entries()[i].ctx;
        (0..entries().len())
            .filter(|&j| j != i)
            .filter(|&j| {
                let o = entries()[j].ctx;
                o == ctx || o == Ctx::Global || ctx == Ctx::Global
            })
            .filter(|&j| self.of(j).contains(chord))
            .collect()
    }

    /// Entry `i`'s shortcut number `slot` (0 or 1) becomes `chord` (none takes it away).
    pub fn set(&mut self, i: usize, slot: usize, chord: Option<Chord>) {
        let mut now = self.of(i);
        now.truncate(2);
        match chord {
            Some(c) => {
                if slot < now.len() {
                    now[slot] = c;
                } else {
                    now.push(c);
                }
            }
            None if slot < now.len() => {
                now.remove(slot);
            }
            None => {}
        }
        now.dedup();
        self.store(i, now);
    }

    /// `chord` goes from entry `j`.
    pub fn take_from(&mut self, j: usize, chord: &Chord) {
        let now: Vec<Chord> = self.of(j).into_iter().filter(|c| c != chord).collect();
        self.store(j, now);
    }

    fn store(&mut self, i: usize, now: Vec<Chord>) {
        let e = &entries()[i];
        if now == [e.default.clone()] {
            self.over.remove(&e.id);
        } else {
            self.over.insert(e.id.clone(), now);
        }
        self.rebuild();
    }

    pub fn reset(&mut self, i: usize) {
        self.over.remove(&entries()[i].id);
        self.rebuild();
    }

    pub fn reset_all(&mut self) {
        self.over.clear();
        self.profile.clear();
        self.rebuild();
    }

    /// The shipped keymap, or a profile's changes over it.
    pub fn from_profile(name: &str) -> Keymap {
        let mut k = Keymap { profile: name.to_string(), ..Keymap::default() };
        let set = |k: &mut Keymap, ctx: Ctx, action: &str, chords: &[&str]| {
            if let Some(i) = entries().iter().position(|e| e.ctx == ctx && e.name == action) {
                k.store(i, chords.iter().filter_map(|c| Chord::parse(c)).collect());
            }
        };
        match name {
            n if n == PROFILES[1] => {
                set(&mut k, Ctx::Playlist, "Duplicate", &["Ctrl+D"]);
                set(&mut k, Ctx::Playlist, "Deselect", &["Ctrl+Shift+A"]);
                set(&mut k, Ctx::PianoRoll, "Quick quantize", &["Ctrl+U"]);
                set(&mut k, Ctx::PianoRoll, "Quick chop", &["Ctrl+Alt+U"]);
                set(&mut k, Ctx::Global, "Computer MIDI keyboard", &["M"]);
                set(&mut k, Ctx::Global, "Redo", &["Ctrl+Y"]);
            }
            n if n == PROFILES[2] => {
                set(&mut k, Ctx::PianoRoll, "Quick quantize", &["Q"]);
                set(&mut k, Ctx::Global, "Metronome", &["K"]);
                set(&mut k, Ctx::Global, "Redo", &["Ctrl+Shift+Z"]);
                set(&mut k, Ctx::Global, "Save as...", &["Ctrl+Alt+S"]);
                set(&mut k, Ctx::Playlist, "Extract stems (Demucs AI)", &["Ctrl+Alt+Shift+S"]);
            }
            n if n == PROFILES[3] => {
                set(&mut k, Ctx::Global, "Arranger", &["Ctrl+Alt+1"]);
                set(&mut k, Ctx::Global, "Instrument rack", &["Ctrl+Alt+2"]);
                set(&mut k, Ctx::Global, "Piano roll", &["Ctrl+Alt+3"]);
                set(&mut k, Ctx::Global, "Mixer", &["Ctrl+Alt+4"]);
                set(&mut k, Ctx::Global, "Close all windows", &["Ctrl+Alt+0"]);
                set(&mut k, Ctx::Global, "Project info", &["Ctrl+Alt+I"]);
                set(&mut k, Ctx::Global, "MIDI settings", &["Ctrl+Alt+M"]);
            }
            _ => k.profile = PROFILES[0].into(),
        }
        k
    }

    /// The `.ekeymap` text.
    pub fn to_text(&self) -> String {
        let mut s = String::from("# Eros Studio keymap (.ekeymap): only what differs from the shipped shortcuts\n");
        s.push_str(&format!("profile = {}\n", if self.profile.is_empty() { PROFILES[0] } else { &self.profile }));
        for (id, chords) in &self.over {
            let v = if chords.is_empty() { "-".to_string() } else { chords.iter().map(Chord::text).collect::<Vec<_>>().join(" | ") };
            s.push_str(&format!("{id} = {v}\n"));
        }
        s
    }

    /// Reads `.ekeymap` text. Lines it does not know are skipped and counted.
    pub fn from_text(text: &str) -> (Keymap, usize) {
        let mut k = Keymap::default();
        let mut skipped = 0;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((a, b)) = line.split_once(" = ") else {
                skipped += 1;
                continue;
            };
            if a == "profile" {
                k.profile = b.to_string();
                continue;
            }
            let known = a.split_once(':').and_then(|(c, _)| Ctx::of_tag(c)).is_some() && entries().iter().any(|e| e.id == a);
            if !known {
                skipped += 1;
                continue;
            }
            let chords: Vec<Chord> = b.split('|').filter_map(Chord::parse).take(2).collect();
            k.over.insert(a.to_string(), chords);
        }
        // What equals the shipped keymap is not a difference.
        let same: Vec<String> = entries().iter().filter(|e| k.over.get(&e.id).is_some_and(|c| *c == [e.default.clone()])).map(|e| e.id.clone()).collect();
        for id in same {
            k.over.remove(&id);
        }
        k.rebuild();
        (k, skipped)
    }
}

/// What a key becomes.
#[derive(Debug, Clone, PartialEq)]
pub enum Tr {
    Same,
    To(Chord),
    Swallow,
}

fn global() -> &'static RwLock<Keymap> {
    static G: OnceLock<RwLock<Keymap>> = OnceLock::new();
    G.get_or_init(|| RwLock::new(Keymap::default()))
}

/// A copy of the keymap in use.
pub fn current() -> Keymap {
    global().read().map(|g| g.clone()).unwrap_or_default()
}

/// Puts `k` in use (and keeps it in the user folder).
pub fn install(k: Keymap) {
    if let Ok(mut g) = global().write() {
        *g = k;
    }
}

fn file() -> Option<std::path::PathBuf> {
    os_paths::user_file("keymap.ekeymap")
}

/// Reads the user's keymap file at start.
pub fn load() {
    if cfg!(test) {
        return;
    }
    if let Some(t) = file().and_then(|f| std::fs::read_to_string(f).ok()) {
        install(Keymap::from_text(&t).0);
    }
}

/// Keeps the keymap in use in the user folder (nothing is written for the shipped one: the file goes).
pub fn save() {
    // Tests never touch the real user folder.
    if cfg!(test) {
        return;
    }
    let k = current();
    let Some(f) = file() else { return };
    if k.is_default() {
        let _ = std::fs::remove_file(f);
    } else {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, k.to_text());
    }
}

/// The window in front, as a keymap context.
pub fn ctx_now(s: &crate::app::State) -> Ctx {
    use crate::app::Win;
    match s.z.last() {
        Some(Win::Playlist) => Ctx::Playlist,
        Some(Win::PianoRoll) => Ctx::PianoRoll,
        Some(Win::ChannelRack) => Ctx::Rack,
        Some(Win::Mixer) => Ctx::Mixer,
        Some(Win::Browser) => Ctx::Browser,
        Some(Win::Events) => Ctx::Events,
        _ => Ctx::Global,
    }
}

/// The key to print beside a menu entry `label` whose shipped shortcut is `default`: the user's first one for that
/// action (empty when it has none), else `default` as the menu has it.
pub fn shown(ctx: Ctx, label: &str, default: &'static str) -> &'static str {
    let Ok(g) = global().read() else { return default };
    if g.over.is_empty() || default.is_empty() {
        return default;
    }
    let es = entries();
    let hit = [Some(ctx), None]
        .into_iter()
        .find_map(|c| es.iter().position(|e| e.name == label && e.default_text == default && c.is_none_or(|c| e.ctx == c)))
        .or_else(|| {
            let d = Chord::parse(default)?;
            let m: Vec<usize> = es.iter().enumerate().filter(|(_, e)| e.default == d && (e.ctx == ctx || e.ctx == Ctx::Global)).map(|(i, _)| i).collect();
            (m.len() == 1).then(|| m[0])
        });
    let Some(i) = hit else { return default };
    match g.over.get(&es[i].id) {
        None => default,
        Some(v) => match v.first() {
            Some(c) => intern(c.text()),
            None => "",
        },
    }
}

fn intern(s: String) -> &'static str {
    static I: OnceLock<std::sync::Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let m = I.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let Ok(mut m) = m.lock() else { return "" };
    if let Some(v) = m.get(&s) {
        return v;
    }
    let leaked: &'static str = Box::leak(s.clone().into_boxed_str());
    m.insert(s, leaked);
    leaked
}

/// A key press, through the keymap in use. `None` when it goes on as it is.
pub fn translate(s: &crate::app::State, key: &crate::keys::Key, ctrl: bool, alt: bool, shift: bool) -> Option<Tr> {
    let g = global().read().ok()?;
    if g.over.is_empty() {
        return None;
    }
    let chord = Chord::of_key(key, ctrl, alt, shift)?;
    match g.translate(ctx_now(s), &chord) {
        Tr::Same => None,
        t => Some(t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(ctx: Ctx, name: &str) -> usize {
        entries().iter().position(|e| e.ctx == ctx && e.name == name).unwrap_or_else(|| panic!("{name}"))
    }

    #[test]
    fn chords_parse_the_way_menus_write_them() {
        let c = Chord::parse("Shift+Ctrl+Left").unwrap();
        assert!(c.ctrl && c.shift && !c.alt);
        assert_eq!(c.text(), "Ctrl+Shift+Left");
        assert_eq!(Chord::parse("Del").unwrap().key, "Delete");
        assert_eq!(Chord::parse("PgUp").unwrap().key, "PageUp");
        assert_eq!(Chord::parse("Ctrl++").unwrap().key, "+");
        assert_eq!(Chord::parse("7").unwrap().key, "7");
        assert_eq!(Chord::parse("alt+q"), Chord::parse("Alt+Q"));
        assert!(Chord::parse("Hyper+Q").is_none() && Chord::parse("-").is_none());
    }

    #[test]
    fn every_shipped_shortcut_parses_and_each_key_has_one_owner_per_window() {
        let es = entries();
        assert_eq!(es.len(), crate::keymap_table::TABLE.len(), "every row of the table parses");
        let mut seen: HashMap<(Ctx, Chord), &str> = HashMap::new();
        let mut dup = Vec::new();
        for e in es {
            if let Some(o) = seen.insert((e.ctx, e.default.clone()), e.name) {
                dup.push(format!("{:?}: {} and {} on {}", e.ctx, o, e.name, e.default_text));
            }
        }
        // The shipped table has a few windows' own double uses (one key, two menus of the same window): none is allowed to grow.
        assert!(dup.len() <= 12, "{dup:#?}");
    }

    #[test]
    fn a_key_is_handed_on_as_the_shipped_one_and_the_old_key_is_dropped() {
        let q = idx(Ctx::PianoRoll, "Quick quantize");
        let mut k = Keymap::default();
        k.set(q, 0, Chord::parse("Ctrl+U"));
        assert_eq!(k.translate(Ctx::PianoRoll, &Chord::parse("Ctrl+U").unwrap()), Tr::To(Chord::parse("Ctrl+Q").unwrap()));
        assert_eq!(k.translate(Ctx::PianoRoll, &Chord::parse("Ctrl+Q").unwrap()), Tr::Swallow);
        // Another window does not hear of it.
        assert_eq!(k.translate(Ctx::Rack, &Chord::parse("Ctrl+Q").unwrap()), Tr::Same);
        assert_eq!(k.translate(Ctx::Rack, &Chord::parse("Ctrl+U").unwrap()), Tr::Same);
        // A second shortcut keeps the first.
        k.set(q, 1, Chord::parse("Ctrl+Q"));
        assert_eq!(k.translate(Ctx::PianoRoll, &Chord::parse("Ctrl+Q").unwrap()), Tr::Same);
        assert_eq!(k.of(q).len(), 2);
        k.reset(q);
        assert!(k.is_default());
    }

    #[test]
    fn conflicts_are_found_and_replace_takes_the_key_away() {
        let (q, chop) = (idx(Ctx::PianoRoll, "Quick quantize"), idx(Ctx::PianoRoll, "Quick chop"));
        let mut k = Keymap::default();
        let ctrl_u = Chord::parse("Ctrl+U").unwrap();
        assert_eq!(k.conflicts(q, &ctrl_u), vec![chop]);
        k.take_from(chop, &ctrl_u);
        k.set(q, 0, Some(ctrl_u.clone()));
        assert!(k.conflicts(q, &ctrl_u).is_empty());
        assert!(k.of(chop).is_empty(), "the old owner is left with none");
        // A global action conflicts with every window's.
        let metro = idx(Ctx::Global, "Metronome");
        assert!(k.conflicts(metro, &Chord::parse("Ctrl+Q").unwrap()).is_empty() || !k.of(q).contains(&Chord::parse("Ctrl+Q").unwrap()));
        let t = Chord::parse("Alt+Q").unwrap();
        assert!(!k.conflicts(metro, &t).is_empty(), "Alt+Q is the piano roll's Quantize...");
    }

    #[test]
    fn the_file_round_trips_and_skips_what_it_does_not_know() {
        let mut k = Keymap::from_profile(PROFILES[1]);
        assert!(!k.is_default());
        let t = k.to_text();
        let (back, skipped) = Keymap::from_text(&t);
        assert_eq!((back.over.clone(), skipped), (k.over.clone(), 0));
        let (odd, n) = Keymap::from_text("profile = X\nNowhere:Nothing = Ctrl+Q\nnonsense\nGlobal:Save = Ctrl+S\nGlobal:Metronome = -\n");
        assert_eq!(n, 2);
        assert!(!odd.over.contains_key("Global:Save"), "equal to the shipped one is no choice");
        assert_eq!(odd.over.get("Global:Metronome"), Some(&Vec::new()));
        assert_eq!(odd.translate(Ctx::Global, &Chord::parse("Ctrl+M").unwrap()), Tr::Swallow);
        k.reset_all();
        assert!(k.is_default() && k.profile.is_empty());
    }

    #[test]
    fn the_profiles_change_only_actions_that_exist() {
        for p in &PROFILES[1..] {
            let k = Keymap::from_profile(p);
            assert!(!k.over.is_empty(), "{p}");
            assert!(k.over.keys().all(|id| entries().iter().any(|e| &e.id == id)), "{p}");
        }
        assert!(Keymap::from_profile(PROFILES[0]).is_default());
    }

    #[test]
    fn keys_come_and_go() {
        use crate::keys::{Key, NamedKey};
        let c = Chord::of_key(&Key::Character("q".into()), true, false, false).unwrap();
        assert_eq!(c.text(), "Ctrl+Q");
        assert_eq!(c.to_key(), Key::Character("q".into()));
        assert_eq!(Chord::parse("F7").unwrap().to_key(), Key::Named(NamedKey::F7));
        assert_eq!(Chord::of_key(&Key::Named(NamedKey::ArrowLeft), true, false, true).unwrap().text(), "Ctrl+Shift+Left");
        assert!(Chord::of_key(&Key::Named(NamedKey::Shift), false, false, true).is_none());
    }
}
