// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Lemon Studio: https://github.com/ItsAlphaNeon/Lemon-Studio
#![cfg(unix)]

//! The helper process against a real CLAP plugin (the bundled Eros Sampler; `cargo run -p bundle-plugins` builds it).

use std::path::PathBuf;

use os_pluginipc::Gone;
use os_sandbox::{Remote, Spawn};

/// One test at a time: one of them kills every helper that is a child of this process.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn sampler() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let own = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.parent()?.parent()?.to_path_buf()));
    own.into_iter().chain(["target-dev", "target"].map(|t| root.join(t))).map(|t| t.join("bundled").join("Eros Sampler.clap")).find(|p| p.exists())
}

fn start() -> Option<Remote> {
    let path = sampler()?;
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_eros-plugin-host"));
    Some(Remote::spawn(Spawn { helper: &helper, path: &path, id: "", rate: 48_000, max_frames: 512 }).expect("the helper loads the sampler"))
}

fn block(r: &mut Remote) -> Result<(), Gone> {
    let (mut l, mut rt) = (vec![0.5f32; 256], vec![0.5f32; 256]);
    r.process(&[&[0.0; 256], &[0.0; 256]], &mut [&mut l, &mut rt])
}

#[test]
fn a_plugin_runs_in_the_helper_and_keeps_its_state() {
    let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut r) = start() else { return };
    assert_eq!((r.inputs, r.outputs), (2, 2));
    r.midi(0, [0x90, 60, 100]);
    for _ in 0..20 {
        block(&mut r).unwrap();
    }
    r.midi(0, [0x80, 60, 0]);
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
        if let Err(g) = r.process(&[&[0.0; 256], &[0.0; 256]], &mut [&mut l, &mut rt]) {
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
        let path = sampler()?;
        let lib = os_clap::Library::load(&path).expect("load");
        let desc = lib.plugins[0].clone();
        Some(os_sandbox::plugin::create(desc, PathBuf::from(env!("CARGO_BIN_EXE_eros-plugin-host"))))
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
        assert!(!p.has_editor(), "no editor yet: said plainly");
        assert!(p.open_editor(std::ptr::null_mut(), 1.0).is_err());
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
}
