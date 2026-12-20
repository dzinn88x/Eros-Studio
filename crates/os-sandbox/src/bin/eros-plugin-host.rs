// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! `eros-plugin-host`: runs one third-party plugin for the DAW (`os_sandbox::Remote`), so that a crash in the plugin
//! ends this process and not the DAW. It is started with the descriptors of its audio memory, doorbell and control
//! socket (`--fds=shm,bell,wire`) and the audio shape (`--shape=inputs,outputs,max_frames`). CLAP and VST 3.

#[cfg(not(unix))]
fn main() {
    eprintln!("eros-plugin-host: not available on this system");
    std::process::exit(2);
}

#[cfg(unix)]
fn main() {
    unix::run();
}

#[cfg(unix)]
mod unix {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use os_host::Kind;
    use os_sandbox::events::{Ev, Timed};
    use os_pluginipc::Gone;
    use os_pluginipc::audio::{Audio, Shape};
    use os_pluginipc::bell::Bell;
    use os_pluginipc::msg::{Msg, ParamChange, Wire};

    fn numbers<const N: usize>(arg: &str, name: &str) -> [u32; N] {
        let v = arg.strip_prefix(name).and_then(|s| s.strip_prefix('=')).unwrap_or_else(|| usage());
        let mut out = [0u32; N];
        let mut it = v.split(',');
        for o in out.iter_mut() {
            *o = it.next().and_then(|x| x.parse().ok()).unwrap_or_else(|| usage());
        }
        out
    }

    fn usage() -> ! {
        eprintln!("eros-plugin-host is started by Eros Studio (--fds=shm,bell,wire --shape=in,out,frames)");
        std::process::exit(2);
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.len() != 2 {
            usage();
        }
        let fds: [u32; 3] = numbers(&args[0], "--fds");
        let s: [u32; 3] = numbers(&args[1], "--shape");
        let shape = Shape { inputs: s[0], outputs: s[1], max_frames: s[2] };
        // The descriptors were left open for this process by the DAW.
        let (shm, bell, wire) = unsafe { (OwnedFd::from_raw_fd(fds[0] as i32), Bell::from_fd(OwnedFd::from_raw_fd(fds[1] as i32)), Wire::from_fd(OwnedFd::from_raw_fd(fds[2] as i32))) };
        os_clap::set_main_thread();

        let (path, class, rate) = match wire.recv(Some(Duration::from_secs(10))) {
            Ok(Msg::Load { path, class, rate }) => (path, class, rate),
            _ => std::process::exit(3),
        };
        let plugin = match load(Path::new(&path), &class) {
            Ok(p) => p,
            Err(why) => {
                let _ = wire.send(&Msg::Failed(why));
                std::process::exit(4);
            }
        };
        let (kind, latency, editor, caps) = {
            let p = plugin.lock().unwrap();
            (p.desc().kind, p.latency(), p.has_editor(), capabilities(&*p))
        };
        let audio = match Audio::helper(shape, shm, bell) {
            Ok(a) => a,
            Err(e) => {
                let _ = wire.send(&Msg::Failed(e.to_string()));
                std::process::exit(5);
            }
        };
        if wire.send(&Msg::Loaded { inputs: shape.inputs, outputs: shape.outputs, latency, editor, caps }).is_err() {
            std::process::exit(0);
        }

        let mut audio = Some(audio);

        // The main thread: control messages, and the plugin's own housekeeping while nothing arrives.
        loop {
            match wire.recv(Some(Duration::from_millis(10))) {
                Ok(Msg::SetParam { id, value }) => {
                    plugin.lock().unwrap().set_param(id, value);
                }
                Ok(Msg::GetState) => {
                    let state = plugin.lock().unwrap().save_state().unwrap_or_default();
                    if wire.send(&Msg::State(state)).is_err() {
                        break;
                    }
                }
                Ok(Msg::SetState(s)) => {
                    let mut p = plugin.lock().unwrap();
                    p.load_state(&s);
                }
                Ok(Msg::Activate) => {
                    if let Some(audio) = audio.take() {
                        let (latency, caps) = {
                            let mut p = plugin.lock().unwrap();
                            if !p.activate(rate) {
                                drop(p);
                                let _ = wire.send(&Msg::Failed("the plugin did not activate".into()));
                                std::process::exit(6);
                            }
                            (p.latency(), capabilities(&*p))
                        };
                        spawn_audio(audio, plugin.clone(), kind, rate);
                        if wire.send(&Msg::Loaded { inputs: shape.inputs, outputs: shape.outputs, latency, editor, caps }).is_err() {
                            break;
                        }
                    }
                }
                Ok(Msg::OpenEditor { parent, scale }) => {
                    let r = plugin.lock().unwrap().open_editor(parent as usize as *mut std::ffi::c_void, scale);
                    if wire.send(&Msg::EditorOpened(r)).is_err() {
                        break;
                    }
                }
                Ok(Msg::Editor { open: false }) => plugin.lock().unwrap().close_editor(),
                Ok(Msg::Poll(ids)) => {
                    let reply = {
                        let mut p = plugin.lock().unwrap();
                        p.idle();
                        let values = p.param_values(&ids).into_iter().map(|v| v.unwrap_or(f64::NAN)).collect();
                        let events = p
                            .take_param_events()
                            .into_iter()
                            .map(|e| match e {
                                os_host::ParamEvent::Begin(i) => ParamChange::Begin(i),
                                os_host::ParamEvent::Value(i, v) => ParamChange::Value(i, v),
                                os_host::ParamEvent::End(i) => ParamChange::End(i),
                            })
                            .collect();
                        Msg::Polled { values, events, size: p.editor_size() }
                    };
                    if wire.send(&reply).is_err() {
                        break;
                    }
                }
                Ok(Msg::GetParams) => {
                    let list = {
                        let p = plugin.lock().unwrap();
                        (0..p.param_count().min(os_pluginipc::msg::MAX_PARAMS)).filter_map(|i| p.param_info(i)).map(|i| wire_param(&i)).collect()
                    };
                    if wire.send(&Msg::Params(list)).is_err() {
                        break;
                    }
                }
                Ok(Msg::GetValues(ids)) => {
                    let v = plugin.lock().unwrap().param_values(&ids).into_iter().map(|v| v.unwrap_or(f64::NAN)).collect();
                    if wire.send(&Msg::Values(v)).is_err() {
                        break;
                    }
                }
                Ok(Msg::GetText { id, value }) => {
                    let t = plugin.lock().unwrap().param_text(id, value);
                    if wire.send(&Msg::Text(t)).is_err() {
                        break;
                    }
                }
                Ok(Msg::Bye) | Err(Gone::Peer) | Err(Gone::Garbled) => break,
                Ok(_) => {}
                Err(Gone::Timeout) => plugin.lock().unwrap().idle(),
            }
        }
        std::process::exit(0);
    }

    fn capabilities(p: &dyn os_host::Plugin) -> u32 {
        u32::from(os_engine::Instrument::tunes_by_bend(p))
            | u32::from(os_engine::Instrument::takes_tuning(p)) << 1
            | u32::from(os_engine::Instrument::voice_gains(p)) << 2
            | u32::from(os_engine::Instrument::voice_ends(p)) << 3
    }

    /// Serves audio blocks on a thread of its own, from now on.
    fn spawn_audio(audio: Audio, plugin: os_host::SharedPlugin, kind: Kind, rate: u32) {
        std::thread::spawn(move || {
            loop {
                let r = audio.serve(|ins, bytes, outs| {
                    let mut p = plugin.lock().unwrap();
                    let (l, r) = outs.split_at_mut(1);
                    let (l, r) = (&mut *l[0], &mut *r[0]);
                    let events = os_sandbox::events::decode(bytes);
                    match kind {
                        Kind::Instrument => {
                            replay_instrument(&mut *p, &events);
                            os_engine::Instrument::process(&mut *p, rate, l, r);
                            [u32::from(os_engine::Instrument::active(&*p)), os_engine::Instrument::voices(&*p) as u32, 0, 0]
                        }
                        _ => {
                            replay_effect(&mut *p, &events);
                            l.copy_from_slice(&ins[0][..l.len()]);
                            r.copy_from_slice(&ins[1.min(ins.len() - 1)][..r.len()]);
                            os_engine::HostedEffect::process_fx(&mut *p, rate, l, r);
                            [0; 4]
                        }
                    }
                });
                if let Err(Gone::Peer) | Err(Gone::Garbled) = r {
                    // The DAW ended: so does the helper.
                    std::process::exit(0);
                }
            }
        });
    }

    /// Makes the engine's calls on the plugin, as the engine would have in process.
    fn replay_instrument(p: &mut dyn os_host::Plugin, events: &[Timed]) {
        use os_engine::Instrument as I;
        for (o, e) in events {
            let o = *o;
            match e {
                Ev::NoteOn { key, velocity } => I::note_on(p, o, *key, *velocity),
                Ev::NoteOff { key } => I::note_off(p, o, *key),
                Ev::NoteOnFrom { key, velocity, start } => I::note_on_from(p, o, *key, *velocity, *start),
                Ev::NoteStart { key, velocity, start, levels } => I::note_start(p, o, *key, *velocity, *start, *levels),
                Ev::Choke { key } => I::choke(p, o, *key),
                Ev::VoiceStart { key, velocity, start, end, levels, voice } => I::voice_start(p, o, *key, *velocity, *start, *end, *levels, *voice),
                Ev::VoiceGain { voice, gain } => I::voice_gain(p, o, *voice, *gain),
                Ev::VoiceChoke { key, voice } => I::voice_choke(p, o, *key, *voice),
                Ev::Tune { key, semitones } => I::tune(p, o, *key, *semitones),
                Ev::BendRange(r) => I::set_bend_range(p, *r),
                Ev::Param { index, value } => I::param(p, o, *index, *value),
                Ev::Midi(d) => I::midi(p, o, *d),
                Ev::Transport(t) => I::transport(p, t),
                Ev::Reset => I::reset(p),
            }
        }
    }

    fn replay_effect(p: &mut dyn os_host::Plugin, events: &[Timed]) {
        use os_engine::HostedEffect as H;
        for (o, e) in events {
            match e {
                Ev::Param { index, value } => H::param_fx(p, *o, *index, *value),
                Ev::Transport(t) => H::transport_fx(p, t),
                Ev::Reset => H::reset_fx(p),
                // An effect takes no notes.
                _ => {}
            }
        }
    }

    fn wire_param(i: &os_host::ParamInfo) -> os_pluginipc::msg::WireParam {
        let flags = u8::from(i.automatable) | u8::from(i.read_only) << 1 | u8::from(i.hidden) << 2 | u8::from(i.bypass) << 3 | u8::from(i.enumerated) << 4;
        os_pluginipc::msg::WireParam { id: i.id, name: i.name.clone(), unit: i.unit.clone(), group: i.group.clone(), min: i.min, max: i.max, default: i.default, steps: i.steps, flags }
    }

    fn load(path: &Path, class: &str) -> Result<os_host::SharedPlugin, String> {
        let lib: Arc<dyn os_host::Library> = match path.extension().and_then(|e| e.to_str()) {
            Some("vst3") => os_vst3::Module::load(path)?,
            _ => os_clap::Library::load(path)?,
        };
        let id = if class.is_empty() { lib.plugins().first().map(|d| d.id.clone()).ok_or("the file has no plugins")? } else { class.to_owned() };
        os_host::Library::create(lib, &id)
    }
}
