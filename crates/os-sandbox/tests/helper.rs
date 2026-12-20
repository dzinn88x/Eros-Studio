// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

#![cfg(unix)]

//! The helper process against a real CLAP plugin (the bundled Eros Sampler; `cargo run -p bundle-plugins` builds it).

use std::path::PathBuf;

use os_pluginipc::Gone;
use os_sandbox::{Remote, Spawn};

/// One test at a time: one of them kills every helper that is a child of this process.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn sampler() -> Option<PathBuf> {
    sampler_as("clap")
}

fn sampler_as(ext: &str) -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let own = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.parent()?.parent()?.to_path_buf()));
    own.into_iter().chain(["target-dev", "target"].map(|t| root.join(t))).map(|t| t.join("bundled").join(format!("Eros Sampler.{ext}"))).find(|p| p.exists())
}

fn start() -> Option<Remote> {
    let path = sampler()?;
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_eros-plugin-host"));
    let mut r = Remote::spawn(Spawn { helper: &helper, path: &path, id: "", rate: 48_000, max_frames: 512 }).expect("the helper loads the sampler");
    r.activate(None).expect("and activates it");
    Some(r)
}

fn block(r: &mut Remote) -> Result<(), Gone> {
    let (mut l, mut rt) = (vec![0.5f32; 256], vec![0.5f32; 256]);
    r.process(&[&[0.0; 256], &[0.0; 256]], &[], &mut [&mut l, &mut rt])
}

fn note(on: bool, key: u8) -> Vec<u8> {
    let mut b = Vec::new();
    let ev = if on { os_sandbox::events::Ev::NoteOn { key, velocity: 0.8 } } else { os_sandbox::events::Ev::NoteOff { key } };
    os_sandbox::events::encode(&mut b, 0, &ev);
    b
}

#[test]
fn a_plugin_runs_in_the_helper_and_keeps_its_state() {
    let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut r) = start() else { return };
    assert_eq!((r.inputs, r.outputs), (2, 2));
    let (mut l, mut rt) = (vec![0.0f32; 256], vec![0.0f32; 256]);
    r.process(&[], &note(true, 60), &mut [&mut l, &mut rt]).unwrap();
    for _ in 0..20 {
        block(&mut r).unwrap();
    }
    r.process(&[], &note(false, 60), &mut [&mut l, &mut rt]).unwrap();
    r.set_param(0, 0.25).unwrap();
    block(&mut r).unwrap();
    let state = r.save_state().unwrap();
    assert!(!state.is_empty(), "the plugin's state came back");
    r.load_state(&state).unwrap();
    assert_eq!(r.save_state().unwrap(), state, "and it survives a round trip");
    assert!(r.gone().is_none());
}

#[test]
fn a_crash_of_the_plugin_process_does_not_reach_the_daw() {
    let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut r) = start() else { return };
    block(&mut r).unwrap();
    // An abort in the plugin (`abort()`, a failed assertion in C++): what the in-process guard could never contain.
    // (A SIGSEGV sent with `kill` is swallowed by Rust's own handler; a real fault is covered by the pluginipc fork test.)
    unsafe { libc::kill(r.pid() as i32, libc::SIGABRT) };
    let (mut l, mut rt) = (vec![0.5f32; 256], vec![0.5f32; 256]);
    // The kill is asynchronous: blocks may still pass for a moment; the first failure must be `Peer`.
    let mut failed = None;
    for _ in 0..200 {
        if let Err(g) = r.process(&[&[0.0; 256], &[0.0; 256]], &[], &mut [&mut l, &mut rt]) {
            failed = Some(g);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(failed, Some(Gone::Peer));
    assert!(l.iter().chain(&rt).all(|&x| x == 0.0), "a block of a dead plugin is silence");
    assert_eq!(r.gone(), Some(Gone::Peer));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(r.crash_signal(), Some(libc::SIGABRT), "the helper really ended by the signal");
    // Later calls keep failing cleanly.
    assert!(block(&mut r).is_err());
    assert!(r.save_state().is_err());
}

#[test]
fn a_hung_plugin_is_given_up_on_and_killed() {
    let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut r) = start() else { return };
    block(&mut r).unwrap();
    unsafe { libc::kill(r.pid() as i32, libc::SIGSTOP) };
    // The signal is acted on asynchronously: wait until the process has really stopped.
    for _ in 0..500 {
        let st = std::fs::read_to_string(format!("/proc/{}/status", r.pid())).unwrap_or_default();
        if st.lines().any(|l| l.starts_with("State:") && l.contains("stopped")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(block(&mut r), Err(Gone::Timeout));
    assert_eq!(r.gone(), Some(Gone::Timeout));
}

#[test]
fn a_file_that_is_not_a_plugin_is_refused_with_a_reason() {
    let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_eros-plugin-host"));
    let bad = PathBuf::from("/nonexistent/plugin.clap");
    let e = Remote::spawn(Spawn { helper: &helper, path: &bad, id: "", rate: 48_000, max_frames: 512 }).err().expect("refused");
    assert!(!e.is_empty());
}

mod as_a_plugin {
    use super::*;

    fn remote_sampler() -> Option<os_host::SharedPlugin> {
        remote_sampler_as("clap")
    }

    fn library(ext: &str) -> Option<std::sync::Arc<dyn os_host::Library>> {
        let path = sampler_as(ext)?;
        Some(if ext == "vst3" { os_vst3::Module::load(&path).expect("load") } else { os_clap::Library::load(&path).expect("load") })
    }

    /// The same plugin in this process.
    fn local(ext: &str) -> Option<os_host::SharedPlugin> {
        let lib = library(ext)?;
        let id = lib.plugins()[0].id.clone();
        Some(os_host::Library::create(lib, &id).expect("create"))
    }

    /// What a plugin's state looks like for a sample: nih-plug's JSON, with a length in front for CLAP.
    fn state_for(ext: &str, json: &str) -> Vec<u8> {
        if ext == "vst3" {
            return json.as_bytes().to_vec();
        }
        let mut b = (json.len() as u64).to_le_bytes().to_vec();
        b.extend_from_slice(json.as_bytes());
        b
    }

    fn remote_sampler_as(ext: &str) -> Option<os_host::SharedPlugin> {
        let desc = library(ext)?.plugins()[0].clone();
        Some(os_sandbox::plugin::create(desc, PathBuf::from(env!("CARGO_BIN_EXE_eros-plugin-host"))).expect("created"))
    }

    #[test]
    fn it_plays_through_the_engine_traits_and_keeps_its_state() {
        let _one = super::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(shared) = remote_sampler() else { return };
        let mut p = shared.lock().unwrap();
        assert!(p.stopped().is_none());
        assert!(p.activate(48_000));
        assert!(p.activate(48_000), "the same rate again changes nothing");
        p.note_on(10, 60, 1.0);
        // Longer than one helper block: it is split.
        let (mut l, mut r) = (vec![1.0f32; 10_000], vec![1.0f32; 10_000]);
        p.process(48_000, &mut l, &mut r);
        p.note_off(0, 60);
        p.process(48_000, &mut l, &mut r);
        assert!(p.stopped().is_none());
        let state = p.save_state().expect("state");
        assert!(!state.is_empty());
        assert!(p.load_state(&state));
        assert_eq!(p.save_state().unwrap(), state);
        assert!(p.has_editor(), "the helper says the plugin has an editor");
    }

    #[test]
    fn a_crash_stops_it_quietly_and_it_keeps_its_last_state() {
        let _one = super::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(shared) = remote_sampler() else { return };
        let mut p = shared.lock().unwrap();
        assert!(p.activate(48_000));
        let attention = p.attention().unwrap();
        let before = attention.count();
        let state = p.save_state().unwrap();
        // The helper's process id is private to the instance: find it as our only child running the helper.
        let me = std::process::id();
        let kids = std::fs::read_dir("/proc").unwrap().filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()).filter(|&pid| {
            std::fs::read_to_string(format!("/proc/{pid}/status")).map(|s| s.contains(&format!("PPid:\t{me}\n")) && s.contains("eros-plugin-hos")).unwrap_or(false)
        });
        let pids: Vec<u32> = kids.collect();
        assert!(!pids.is_empty(), "the helper is a child of this process");
        for pid in &pids {
            unsafe { libc::kill(*pid as i32, libc::SIGKILL) };
        }
        let (mut l, mut r) = (vec![1.0f32; 256], vec![1.0f32; 256]);
        // The instrument plays silence once its helper is gone.
        for _ in 0..200 {
            p.process(48_000, &mut l, &mut r);
            if p.stopped().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(p.stopped().is_some());
        assert!(l.iter().chain(&r).all(|&x| x == 0.0));
        assert!(attention.count() > before, "the UI is told");
        // An effect passes the sound through.
        let (mut l, mut r) = (vec![0.25f32; 64], vec![0.5f32; 64]);
        p.process_fx(48_000, &mut l, &mut r);
        assert!(l.iter().all(|&x| x == 0.25) && r.iter().all(|&x| x == 0.5));
        assert_eq!(p.save_state().unwrap(), state, "the last state is still there");
        assert!(!p.activate(44_100), "a stopped instance is not started again");
    }

    fn its_parameters_are_listed_set_read_back_and_named_like_the_plugins_own_for(ext: &str) {
        let _one = super::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(shared) = remote_sampler_as(ext) else { return };
        // The same plugin loaded in this process, for comparison.
        let local = local(ext).unwrap();
        let (local, mut remote) = (local.lock().unwrap(), shared.lock().unwrap());
        assert!(remote.param_count() > 5, "the sampler has parameters");
        assert_eq!(remote.param_count(), local.param_count());
        for i in 0..local.param_count() {
            assert_eq!(remote.param_info(i), local.param_info(i), "parameter {i}");
        }
        let info = (0..remote.param_count()).filter_map(|i| remote.param_info(i)).find(|p| p.automatable && !p.read_only && p.steps == 0).expect("a continuous parameter");
        assert!(remote.set_param(info.id, 0.75));
        assert_eq!(remote.param_value(info.id), Some(0.75), "at once from what was set");
        remote.idle();
        let back = remote.param_value(info.id).unwrap();
        assert!((back - 0.75).abs() < 1e-6, "and still after the helper's own value is read: {back}");
        assert_eq!(remote.param_text(info.id, 0.75), local.param_text(info.id, 0.75), "the plugin's own text for it");
        assert!(!remote.set_param(0xDEAD_BEEF, 0.5), "an unknown id is refused");
        assert_eq!(remote.param_value(0xDEAD_BEEF), None);
    }

    #[test]
    fn its_parameters_are_listed_set_read_back_and_named_like_the_plugins_own() {
        its_parameters_are_listed_set_read_back_and_named_like_the_plugins_own_for("clap");
    }

    #[test]
    fn the_vst3_its_parameters_are_listed_set_read_back_and_named_like_the_plugins_own() {
        its_parameters_are_listed_set_read_back_and_named_like_the_plugins_own_for("vst3");
    }

    /// The editor of a plugin in the helper process opens inside a window of this process (needs a display: run under
    /// `xvfb-run`; skipped without one).
    #[cfg(target_os = "linux")]
    fn its_editor_opens_inside_the_daws_window_and_closes_for(ext: &str) {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass};
        let _one = super::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(shared) = remote_sampler_as(ext) else { return };
        let Ok((conn, screen)) = x11rb::connect(None) else {
            eprintln!("no X display; skipped");
            return;
        };
        let root = conn.setup().roots[screen].root;
        let win = conn.generate_id().unwrap();
        conn.create_window(0, win, root, 0, 0, 900, 700, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new()).unwrap();
        conn.map_window(win).unwrap();
        conn.flush().unwrap();
        let mut p = shared.lock().unwrap();
        assert!(p.has_editor());
        assert!(!p.editor_open() && p.editor_size().is_none());
        let size = p.open_editor(win as usize as *mut std::ffi::c_void, 1.0).expect("the editor opens in the helper");
        assert!(size.0 > 100 && size.1 > 100, "{size:?}");
        assert!(p.editor_open());
        std::thread::sleep(std::time::Duration::from_millis(800));
        let tree = conn.query_tree(win).unwrap().reply().unwrap();
        assert!(!tree.children.is_empty(), "the plugin, in another process, made a window inside ours");
        // A tick with the helper brings the size back.
        p.idle();
        assert_eq!(p.editor_size(), Some(size));
        p.close_editor();
        assert!(!p.editor_open() && p.editor_size().is_none());
        std::thread::sleep(std::time::Duration::from_millis(300));
        let tree = conn.query_tree(win).unwrap().reply().unwrap();
        assert!(tree.children.is_empty(), "closing removed it");
        // It can be opened again.
        assert!(p.open_editor(win as usize as *mut std::ffi::c_void, 1.0).is_ok());
        p.close_editor();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn its_editor_opens_inside_the_daws_window_and_closes() {
        its_editor_opens_inside_the_daws_window_and_closes_for("clap");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_vst3_its_editor_opens_inside_the_daws_window_and_closes() {
        its_editor_opens_inside_the_daws_window_and_closes_for("vst3");
    }

    /// What the engine does, done to the plugin in this process and to the same plugin in the helper, sounds the same.
    fn it_sounds_like_the_same_plugin_in_process_for(ext: &str) {
        let _one = super::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(shared) = remote_sampler_as(ext) else { return };
        let local = local(ext).unwrap();

        // A sample for both, through the plugin's state (nih-plug: JSON after a u64 length).
        let wav = std::env::temp_dir().join(format!("os-sandbox-parity-{}.wav", std::process::id()));
        let tone: Vec<f32> = (0..96_000).flat_map(|i| { let v = (i as f32 * 0.03).sin() * 0.5 + (i as f32 * 0.011).sin() * 0.25; [v, v * 0.8] }).collect();
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&wav).unwrap(), 48_000, &tone).unwrap();
        // nih-plug persists a field as a JSON string that holds the field's own JSON.
        let inner = format!("\"{}\"", wav.to_string_lossy().replace('\\', "\\\\"));
        let field = format!("\"{}\"", inner.replace('\\', "\\\\").replace('"', "\\\""));
        let json = format!("{{\"version\":\"0.0.1\",\"params\":{{}},\"fields\":{{\"sample-path\":{field}}}}}");
        let blob = state_for(ext, &json);

        let (mut a, mut b) = (local.lock().unwrap(), shared.lock().unwrap());
        assert!(a.load_state(&blob) && b.load_state(&blob));
        assert!(a.activate(48_000) && b.activate(48_000));
        // The plugin reads the file in the background.
        for _ in 0..30 {
            a.idle();
            b.idle();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // Both get the same calls in the same blocks: a note from the middle of the sample, a tuned one, a note off, a
        // call with a frame offset, then a long call (split by the helper) with a note ending inside it.
        let mut out = [(Vec::new(), Vec::new()), (Vec::new(), Vec::new())];
        let script = |p: &mut dyn os_host::Plugin, n: usize| {
            let mut l = vec![0.0f32; if n == 3 { 10_000 } else { 1000 }];
            let mut r = l.clone();
            match n {
                0 => p.note_on_from(100, 60, 0.9, 0.5),
                1 => {
                    p.note_on(0, 67, 0.6);
                    p.tune(300, 67, 1.5);
                }
                2 => p.note_off(250, 60),
                _ => p.note_off(7000, 67),
            }
            p.process(48_000, &mut l, &mut r);
            (l, r)
        };
        for n in 0..4 {
            let (x, y) = (script(&mut *a, n), script(&mut *b, n));
            out[0].0.extend(x.0);
            out[0].1.extend(x.1);
            out[1].0.extend(y.0);
            out[1].1.extend(y.1);
        }
        let _ = std::fs::remove_file(&wav);
        let loud = out[0].0.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(loud > 0.05, "the plugin in process made sound ({loud})");
        let diff = out[0].0.iter().zip(&out[1].0).chain(out[0].1.iter().zip(&out[1].1)).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
        assert!(diff < 1e-4, "the helper sounds like the plugin in process: biggest difference {diff} against a peak of {loud}");
        assert_eq!(a.active(), b.active());
    }

    #[test]
    fn it_sounds_like_the_same_plugin_in_process() {
        it_sounds_like_the_same_plugin_in_process_for("clap");
    }

    #[test]
    fn the_vst3_sounds_like_the_same_plugin_in_process() {
        it_sounds_like_the_same_plugin_in_process_for("vst3");
    }
}
