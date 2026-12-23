// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Auto-Mix and Auto-Master (Eros Studio's design, EROS_AUTOMX), done with a plain analysis written for this program:
//! no neural model. The samples the channels of each mixer track play are measured (level, the share of low and of high
//! frequencies, stereo width), and a plan is made from the measures and a profile: each track's fader, pan and stereo
//! separation, and the master's fader. A reference song, when given, is measured the same way and moves the targets
//! toward its level and balance.
//!
//! What a plan changes is kept with the values before it (`Row`), so the intensity of each track (0..=1) can move it
//! between the two, a bypass switches the whole plan off and on, and a revert puts every value back.
//! The measuring is `analyse` (run off the interface thread by the caller); the rest is arithmetic on a few numbers.

use os_engine::sample::Sample;

use crate::control::{By, Command, apply_in};
use crate::session::Session;

/// A target sound (EROS_AUTOMX: Balanced, Pop/Modern, Trap/Hip-Hop, Electronic/EDM, Rock/Acoustic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Profile {
    #[default]
    Balanced,
    Pop,
    Trap,
    Edm,
    Rock,
}

impl Profile {
    pub const ALL: [Profile; 5] = [Profile::Balanced, Profile::Pop, Profile::Trap, Profile::Edm, Profile::Rock];

    pub fn label(self) -> &'static str {
        match self {
            Profile::Balanced => "Balanced",
            Profile::Pop => "Pop / Modern",
            Profile::Trap => "Trap / Hip-Hop",
            Profile::Edm => "Electronic / EDM",
            Profile::Rock => "Rock / Acoustic",
        }
    }

    /// Level the loudest-feeling tracks aim for (dBFS RMS of the track's own signal, after its fader).
    fn track_db(self) -> f64 {
        -19.0
    }

    /// How much louder (dB) the tracks that are mostly low frequencies sit.
    fn bass_boost(self) -> f64 {
        match self {
            Profile::Balanced => 1.5,
            Profile::Pop => 1.0,
            Profile::Trap => 4.0,
            Profile::Edm => 2.5,
            Profile::Rock => 0.5,
        }
    }

    /// How far to the sides the tracks go (0..=1).
    fn spread(self) -> f64 {
        match self {
            Profile::Balanced => 0.75,
            Profile::Pop => 0.65,
            Profile::Trap => 0.6,
            Profile::Edm => 0.85,
            Profile::Rock => 1.0,
        }
    }

    /// Level the sum of the tracks aims for before the master's own processing (dBFS RMS).
    fn mix_db(self) -> f64 {
        match self {
            Profile::Balanced => -16.0,
            Profile::Pop => -14.5,
            Profile::Trap => -13.0,
            Profile::Edm => -12.5,
            Profile::Rock => -15.0,
        }
    }
}

/// What the measuring of a sound found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Features {
    /// Level of the sound while it plays (dBFS RMS of the blocks that are not silent).
    pub rms_db: f64,
    /// Highest sample (dBFS).
    pub peak_db: f64,
    /// Share of the energy below about 200 Hz (0..=1).
    pub low: f64,
    /// Share of the energy above about 4 kHz (0..=1).
    pub high: f64,
    /// Side energy over mid energy (0 = mono).
    pub width: f64,
}

/// The longest stretch measured, in seconds from the start.
const MAX_SECS: usize = 90;

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-12).log10()
}

/// Measures a sample (`None` when it is silent or empty).
pub fn analyse(s: &Sample) -> Option<Features> {
    let rate = f64::from(s.rate.max(8000));
    let n = s.left.len().min(s.right.len()).min(MAX_SECS * s.rate.max(8000) as usize);
    if n < 64 {
        return None;
    }
    // One-pole low-pass filters at 200 Hz and 4 kHz split the energy in three bands.
    let a = |hz: f64| 1.0 - (-2.0 * std::f64::consts::PI * hz / rate).exp();
    let (a_lo, a_hi) = (a(200.0), a(4000.0));
    let (mut lo, mut hi) = (0.0f64, 0.0f64);
    let (mut e_low, mut e_high, mut e_all, mut e_mid, mut e_side) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let (mut peak, mut gate_sum, mut gate_n) = (0.0f64, 0.0f64, 0usize);
    let block = (rate * 0.1) as usize;
    let (mut b_sum, mut b_n) = (0.0f64, 0usize);
    for i in 0..n {
        let (l, r) = (f64::from(s.left[i]), f64::from(s.right[i]));
        let m = (l + r) * 0.5;
        let sd = (l - r) * 0.5;
        peak = peak.max(l.abs()).max(r.abs());
        lo += a_lo * (m - lo);
        hi += a_hi * (m - hi);
        e_low += lo * lo;
        e_high += (m - hi) * (m - hi);
        e_all += m * m;
        e_mid += m * m;
        e_side += sd * sd;
        b_sum += (l * l + r * r) * 0.5;
        b_n += 1;
        if b_n == block.max(1) {
            let p = b_sum / b_n as f64;
            // Blocks under -50 dBFS are silence between sounds and do not count.
            if db(p) > -50.0 {
                gate_sum += p;
                gate_n += 1;
            }
            (b_sum, b_n) = (0.0, 0);
        }
    }
    if gate_n == 0 || peak < 1e-5 {
        return None;
    }
    let total = e_all.max(1e-18);
    Some(Features {
        rms_db: db(gate_sum / gate_n as f64),
        peak_db: 20.0 * peak.max(1e-6).log10(),
        low: (e_low / total).clamp(0.0, 1.0),
        high: (e_high / total).clamp(0.0, 1.0),
        width: (e_side / e_mid.max(1e-18)).sqrt().clamp(0.0, 4.0),
    })
}

/// Puts the measures of the several samples of one track together (their powers add; the balances follow the power).
pub fn combine(parts: &[Features]) -> Option<Features> {
    let first = parts.first()?;
    let power: Vec<f64> = parts.iter().map(|f| 10f64.powf(f.rms_db / 10.0)).collect();
    let sum: f64 = power.iter().sum();
    let w = |get: fn(&Features) -> f64| parts.iter().zip(&power).map(|(f, p)| get(f) * p).sum::<f64>() / sum;
    let _ = first;
    Some(Features {
        rms_db: db(sum),
        peak_db: parts.iter().map(|f| f.peak_db).fold(f64::MIN, f64::max),
        low: w(|f| f.low),
        high: w(|f| f.high),
        width: w(|f| f.width),
    })
}

/// A mixer track measured: its number and what its samples sound like.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    pub track: u16,
    pub features: Features,
}

/// The fader, pan and stereo separation a plan gives a track (the units of `MixerTrack`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setting {
    pub volume: f64,
    pub pan: f64,
    pub stereo: f64,
}

/// A measured reference song: it moves the targets toward its level and balance.
pub type Reference = Features;

/// Fader position (0..=1, 0.8 = unity) that gives a track at `from_db` the level `to_db`.
fn fader_for(from_db: f64, to_db: f64, now: f64) -> f64 {
    let current = os_engine::laws::fader_gain(now).max(1e-6);
    // The measure is of the sample as the track gets it; the fader's own gain on top is what changes.
    let gain = 10f64.powf((to_db - from_db) / 20.0) / current.max(1e-6) * current;
    os_engine::laws::fader_of_gain(gain)
}

/// The settings for the measured tracks, in the order given (the master is not one of them: `master_plan`).
pub fn mix_plan(tracks: &[Measured], profile: Profile, reference: Option<&Reference>) -> Vec<(u16, Setting)> {
    let bass_extra = reference.map_or(0.0, |r| (r.low - 0.35) * 6.0);
    let high_cut = reference.map_or(0.0, |r| -(r.high - 0.15) * 6.0);
    let base = profile.track_db();
    // Panning: bass and the loudest middle track stay in the centre, the rest go out by brightness, alternating sides.
    let lead = tracks
        .iter()
        .filter(|t| t.features.low < 0.5)
        .max_by(|a, b| a.features.rms_db.total_cmp(&b.features.rms_db))
        .map(|t| t.track);
    let mut sides: Vec<&Measured> = tracks.iter().filter(|t| t.features.low < 0.5 && Some(t.track) != lead).collect();
    sides.sort_by(|a, b| b.features.high.total_cmp(&a.features.high).then(a.track.cmp(&b.track)));
    let spots = [0.55, -0.55, 0.9, -0.9, 0.3, -0.3, 0.75, -0.75];
    let spread = profile.spread();
    tracks
        .iter()
        .map(|t| {
            let f = &t.features;
            let bassy = f.low >= 0.5;
            let mut target = base;
            if bassy {
                target += profile.bass_extra_for(bass_extra);
            }
            if f.high > 0.3 {
                // Bright sounds sit a little behind.
                target -= 1.5 + high_cut.min(0.0).abs();
            }
            let pan = sides
                .iter()
                .position(|x| x.track == t.track)
                .map_or(0.0, |i| spots[i % spots.len()] * spread);
            let stereo = if bassy { 0.5 } else { 0.0 };
            (t.track, Setting { volume: fader_for(f.rms_db, target, 0.8), pan, stereo })
        })
        .collect()
}

impl Profile {
    fn bass_extra_for(self, reference: f64) -> f64 {
        self.bass_boost() + reference
    }
}

/// The master's fader: the mix of the planned tracks (their powers added, as if they were unrelated) goes to the
/// profile's level (or the reference's), held so its estimated peak stays under -1 dBFS.
pub fn master_plan(tracks: &[Measured], planned: &[(u16, Setting)], profile: Profile, reference: Option<&Reference>) -> Setting {
    let gain = |t: u16| {
        planned.iter().find(|(i, _)| *i == t).map_or(1.0, |(_, s)| os_engine::laws::fader_gain(s.volume))
    };
    let (mut power, mut peak_power) = (0.0f64, 0.0f64);
    for t in tracks {
        let g = gain(t.track);
        power += g * g * 10f64.powf(t.features.rms_db / 10.0);
        peak_power += g * g * 10f64.powf(t.features.peak_db / 10.0);
    }
    let mix_db = db(power);
    let peak_db = db(peak_power);
    let target = reference.map_or(profile.mix_db(), |r| r.rms_db.clamp(-24.0, -8.0));
    let change = (target - mix_db).min(-1.0 - peak_db);
    Setting { volume: os_engine::laws::fader_of_gain(10f64.powf(change / 20.0)), pan: 0.0, stereo: 0.0 }
}

/// What a run changed on one track: before, the plan, and how much of the way the track is (0..=1).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The track's id (what commands take) and number.
    pub id: u32,
    pub track: u16,
    pub name: String,
    pub before: Setting,
    pub plan: Setting,
    pub intensity: f64,
    pub master: bool,
}

/// `before` moved `k` of the way to `plan`.
pub fn blend(before: Setting, plan: Setting, k: f64) -> Setting {
    let k = k.clamp(0.0, 1.0);
    let mix = |a: f64, b: f64| a + (b - a) * k;
    Setting { volume: mix(before.volume, plan.volume), pan: mix(before.pan, plan.pan), stereo: mix(before.stereo, plan.stereo) }
}

fn current(s: &Session, track: u16) -> Option<(u32, String, Setting)> {
    let m = s.project.mixer.iter().find(|m| m.index == track)?;
    let name = m.name.clone().unwrap_or_else(|| if track == 0 { "Master".into() } else { format!("Insert {track}") });
    Some((m.id.0, name, Setting { volume: m.volume.unwrap_or(0.8), pan: m.pan.unwrap_or(0.0), stereo: m.stereo_separation.unwrap_or(0.0) }))
}

/// The rows a plan makes (tracks that are gone are left out), the master one marked.
pub fn rows(s: &Session, plan: &[(u16, Setting)], master: bool) -> Vec<Row> {
    plan.iter()
        .filter_map(|&(track, setting)| {
            let (id, name, before) = current(s, track)?;
            Some(Row { id, track, name, before, plan: setting, intensity: 1.0, master })
        })
        .collect()
}

fn set_track(row: &Row, k: f64) -> Command {
    let v = blend(row.before, row.plan, k);
    serde_json::from_value(serde_json::json!({
        "op": "set_track", "track": row.id, "volume": v.volume, "pan": v.pan, "stereo": v.stereo
    }))
    .expect("a set_track command")
}

/// Writes every row at its intensity (`bypass`: at 0, the values before) as one undo step named `step`.
pub fn apply(s: &mut Session, rows: &[Row], bypass: bool, step: &str) -> Result<(), String> {
    let cmds: Vec<Command> = rows.iter().filter(|r| s.project.mixer.iter().any(|m| m.id.0 == r.id)).map(|r| set_track(r, if bypass { 0.0 } else { r.intensity })).collect();
    if cmds.is_empty() {
        return Ok(());
    }
    apply_in(s, &By::User, Some(step), cmds).map(|_| ())
}

/// The mixer tracks that have samples to measure, with the sample files of their channels (as the project names them).
pub fn sources(s: &Session) -> Vec<(u16, Vec<String>)> {
    let mut out: Vec<(u16, Vec<String>)> = Vec::new();
    for c in &s.project.channels {
        let Some(p) = c.sample_path.as_deref().filter(|p| !p.is_empty()) else { continue };
        if c.mixer_track == 0 || !c.enabled {
            continue;
        }
        let file = crate::plugins::resolve_sample(&s.settings, p);
        match out.iter_mut().find(|(t, _)| *t == c.mixer_track) {
            Some((_, v)) => v.push(file),
            None => out.push((c.mixer_track, vec![file])),
        }
    }
    out.sort_by_key(|(t, _)| *t);
    out
}

/// Measures the files of each track (the work of the background thread); `step` is called after each file.
pub fn measure(sources: &[(u16, Vec<String>)], mut step: impl FnMut()) -> Vec<Measured> {
    let mut out = Vec::new();
    for (track, files) in sources {
        let parts: Vec<Features> = files
            .iter()
            .filter_map(|f| {
                let r = os_engine::sample::load_shared(std::path::Path::new(f)).ok().and_then(|s| analyse(&s));
                step();
                r
            })
            .collect();
        if let Some(features) = combine(&parts) {
            out.push(Measured { track: *track, features });
        }
    }
    out
}

/// Measures one file (a reference song).
pub fn measure_file(path: &std::path::Path) -> Option<Features> {
    let s = os_engine::sample::load_shared(path).ok()?;
    analyse(&s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, amp: f32, secs: f32, side: f32) -> Sample {
        let n = (rate as f32 * secs) as usize;
        let l: Vec<f32> = (0..n).map(|i| amp * (i as f32 * hz * std::f32::consts::TAU / rate as f32).sin()).collect();
        let r: Vec<f32> = l.iter().enumerate().map(|(i, v)| v * (1.0 - side) + side * 0.5 * (i % 7) as f32 * 0.01).collect();
        Sample { rate, left: l, right: r }
    }

    #[test]
    fn the_measure_finds_level_and_balance() {
        let low = analyse(&tone(44100, 80.0, 0.5, 1.0, 0.0)).unwrap();
        let high = analyse(&tone(44100, 8000.0, 0.5, 1.0, 0.0)).unwrap();
        assert!((low.rms_db - -9.0).abs() < 0.5, "a 0.5 sine is about -9 dBFS RMS: {}", low.rms_db);
        assert!(low.low > 0.8 && low.high < 0.1, "{low:?}");
        assert!(high.high > 0.35 && high.low < 0.1, "{high:?}");
        assert!(low.width < 0.05, "mono has no sides");
        assert!(analyse(&Sample { rate: 44100, left: vec![0.0; 44100], right: vec![0.0; 44100] }).is_none(), "silence");
    }

    fn m(track: u16, rms: f64, low: f64, high: f64) -> Measured {
        Measured { track, features: Features { rms_db: rms, peak_db: rms + 12.0, low, high, width: 0.2 } }
    }

    #[test]
    fn the_plan_levels_tracks_and_spreads_the_middle_ones() {
        let t = [m(1, -10.0, 0.8, 0.02), m(2, -30.0, 0.1, 0.1), m(3, -22.0, 0.1, 0.4), m(4, -24.0, 0.2, 0.2)];
        let plan = mix_plan(&t, Profile::Balanced, None);
        let get = |n: u16| plan.iter().find(|(i, _)| *i == n).unwrap().1;
        // The bass is centred and merged a little toward mono; the loudest of the others is the lead, in the centre.
        assert_eq!((get(1).pan, get(1).stereo), (0.0, 0.5));
        assert_eq!(get(3).pan, 0.0, "the loudest of the rest leads");
        assert!(get(2).pan != 0.0 && get(4).pan != 0.0 && get(2).pan.signum() != get(4).pan.signum(), "{plan:?}");
        // A quiet track gets a higher fader than a loud one.
        assert!(get(2).volume > get(1).volume, "{plan:?}");
        assert!(plan.iter().all(|(_, s)| (0.0..=1.0).contains(&s.volume) && s.pan.abs() <= 1.0));
    }

    #[test]
    fn profiles_and_reference_change_the_plan() {
        let t = [m(1, -10.0, 0.8, 0.02), m(2, -24.0, 0.1, 0.1)];
        let v = |p| mix_plan(&t, p, None)[0].1.volume;
        assert!(v(Profile::Trap) > v(Profile::Rock), "trap puts the bass up");
        let loud = Features { rms_db: -9.0, peak_db: -1.0, low: 0.3, high: 0.15, width: 0.3 };
        let quiet = Features { rms_db: -20.0, ..loud };
        let plan = mix_plan(&t, Profile::Pop, None);
        let a = master_plan(&t, &plan, Profile::Pop, Some(&loud)).volume;
        let b = master_plan(&t, &plan, Profile::Pop, Some(&quiet)).volume;
        assert!(a >= b, "a louder reference does not give a lower master: {a} {b}");
    }

    #[test]
    fn the_master_keeps_the_estimated_peak_under_minus_one() {
        let t = [m(1, -6.0, 0.5, 0.1), m(2, -6.0, 0.2, 0.2)];
        let plan = mix_plan(&t, Profile::Edm, None);
        let master = master_plan(&t, &plan, Profile::Edm, None);
        let g = |v: f64| os_engine::laws::fader_gain(v);
        let peak: f64 = t.iter().map(|x| {
            let s = plan.iter().find(|(i, _)| *i == x.track).unwrap().1;
            (g(s.volume) * g(master.volume)).powi(2) * 10f64.powf(x.features.peak_db / 10.0)
        }).sum();
        assert!(db(peak) <= -0.9, "{}", db(peak));
    }

    #[test]
    fn intensity_moves_between_before_and_plan() {
        let a = Setting { volume: 0.8, pan: 0.0, stereo: 0.0 };
        let b = Setting { volume: 0.4, pan: 0.5, stereo: 0.5 };
        assert_eq!(blend(a, b, 0.0), a);
        assert_eq!(blend(a, b, 1.0), b);
        let h = blend(a, b, 0.5);
        assert!((h.volume - 0.6).abs() < 1e-9 && (h.pan - 0.25).abs() < 1e-9);
    }

    #[test]
    #[allow(deprecated)]
    fn a_run_applies_as_one_undo_step_and_reverts() {
        let st = crate::settings_file::SettingsStore::memory();
        let mut s = Session::new(crate::projects::default_project(&st), crate::transport::Transport::new(None), st);
        s.control.settle(s.project.get_mut());
        let plan = [(1u16, Setting { volume: 0.5, pan: 0.4, stereo: 0.0 }), (0, Setting { volume: 0.7, pan: 0.0, stereo: 0.0 })];
        let mut rows = rows(&s, &plan, false);
        assert_eq!(rows.len(), 2);
        let steps = s.history.at();
        apply(&mut s, &rows, false, "Auto-Mix").unwrap();
        assert_eq!(s.history.at(), steps + 1);
        let t = |s: &Session, n: u16| s.project.mixer.iter().find(|m| m.index == n).map(|m| (m.volume, m.pan)).unwrap();
        assert_eq!(t(&s, 1), (Some(0.5), Some(0.4)));
        rows[0].intensity = 0.5;
        apply(&mut s, &rows, false, "Auto intensity").unwrap();
        assert!((t(&s, 1).0.unwrap() - 0.65).abs() < 1e-9, "half way from 0.8 to 0.5");
        apply(&mut s, &rows, true, "Auto bypass").unwrap();
        assert_eq!(t(&s, 1).0, Some(0.8), "bypass gives the values before");
    }
}
