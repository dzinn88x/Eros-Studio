// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Lemon Studio: https://github.com/ItsAlphaNeon/Lemon-Studio

//! One processing block through shared memory: the host writes the input channels and rings, the helper processes and
//! rings back, the host reads the output channels. No allocation and one wake-up each way per block.

use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{Ordering, fence};
use std::time::Duration;

use crate::Gone;
use crate::bell::Bell;
use crate::shm::Shm;

/// MIDI events one block can carry (more are dropped, oldest kept).
pub const MAX_EVENTS: usize = 256;
/// Header: frame count (4), event count (4), then the events (8 bytes each: frame, three data bytes, one spare).
const HEADER: usize = 8 + 8 * MAX_EVENTS;

/// A MIDI event inside a block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Event {
    /// Frames into the block.
    pub frame: u32,
    pub data: [u8; 3],
}

/// The shape of the block, fixed when the helper is started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub inputs: u32,
    pub outputs: u32,
    pub max_frames: u32,
}

impl Shape {
    fn bytes(&self) -> usize {
        HEADER + 4 * self.max_frames as usize * (self.inputs + self.outputs) as usize
    }
}

/// One end of the audio channel (see [`Audio::host`], [`Audio::helper`]).
pub struct Audio {
    shm: Shm,
    bell: Bell,
    shape: Shape,
}

impl Audio {
    /// The DAW's end. Returns the descriptors the helper needs: the memory and its doorbell end.
    pub fn host(shape: Shape) -> io::Result<(Audio, OwnedFd, Bell)> {
        let shm = Shm::create(shape.bytes())?;
        let (mine, theirs) = Bell::pair()?;
        let fd = shm.duplicate_fd()?;
        Ok((Audio { shm, bell: mine, shape }, fd, theirs))
    }

    /// The helper's end, from what [`Audio::host`] gave.
    pub fn helper(shape: Shape, fd: OwnedFd, bell: Bell) -> io::Result<Audio> {
        Ok(Audio { shm: Shm::map(fd, shape.bytes())?, bell, shape })
    }

    fn input_ptr(&self, ch: usize) -> *mut f32 {
        unsafe { self.shm.as_ptr().add(HEADER).cast::<f32>().add(ch * self.shape.max_frames as usize) }
    }

    fn output_ptr(&self, ch: usize) -> *mut f32 {
        self.input_ptr(self.shape.inputs as usize + ch)
    }

    fn frames_cell(&self) -> *mut u32 {
        self.shm.as_ptr().cast()
    }

    fn events_cell(&self) -> *mut u32 {
        unsafe { self.shm.as_ptr().add(4).cast() }
    }

    fn event_ptr(&self, i: usize) -> *mut u8 {
        unsafe { self.shm.as_ptr().add(8 + 8 * i) }
    }

    /// Host: runs one block in the helper. `outputs` is overwritten. On `Err` the outputs are left silent and the
    /// helper should be considered dead (or hung: `Gone::Timeout`).
    pub fn process(&self, inputs: &[&[f32]], events: &[Event], outputs: &mut [&mut [f32]], timeout: Duration) -> Result<(), Gone> {
        let frames = outputs.first().map_or(0, |o| o.len()).min(self.shape.max_frames as usize);
        for (ch, o) in outputs.iter_mut().enumerate().take(self.shape.outputs as usize) {
            o[..frames].fill(0.0);
            let _ = ch;
        }
        for ch in 0..self.shape.inputs as usize {
            let dst = unsafe { std::slice::from_raw_parts_mut(self.input_ptr(ch), frames) };
            match inputs.get(ch) {
                Some(src) => dst.copy_from_slice(&src[..frames.min(src.len())]),
                None => dst.fill(0.0),
            }
        }
        let n = events.len().min(MAX_EVENTS);
        for (i, e) in events.iter().take(n).enumerate() {
            unsafe {
                self.event_ptr(i).cast::<u32>().write_unaligned(e.frame);
                std::ptr::copy_nonoverlapping(e.data.as_ptr(), self.event_ptr(i).add(4), 3);
            }
        }
        unsafe {
            self.events_cell().write_volatile(n as u32);
            self.frames_cell().write_volatile(frames as u32);
        }
        fence(Ordering::SeqCst);
        self.bell.ring()?;
        self.bell.wait(Some(timeout))?;
        fence(Ordering::SeqCst);
        for (ch, o) in outputs.iter_mut().enumerate().take(self.shape.outputs as usize) {
            let src = unsafe { std::slice::from_raw_parts(self.output_ptr(ch), frames) };
            o[..frames].copy_from_slice(src);
        }
        Ok(())
    }

    /// Helper: waits for the next block and runs `f(inputs, outputs)` on it, then answers. `Err(Gone::Peer)` when the
    /// DAW has ended: the helper should exit.
    pub fn serve(&self, mut f: impl FnMut(&[&[f32]], &[Event], &mut [&mut [f32]])) -> Result<(), Gone> {
        self.bell.wait(None)?;
        fence(Ordering::SeqCst);
        // The count comes from the other process: never trust it past the memory it was sized for.
        let frames = (unsafe { self.frames_cell().read_volatile() } as usize).min(self.shape.max_frames as usize);
        let ins: Vec<&[f32]> = (0..self.shape.inputs as usize).map(|c| unsafe { std::slice::from_raw_parts(self.input_ptr(c), frames) }).collect();
        let mut outs: Vec<&mut [f32]> = (0..self.shape.outputs as usize).map(|c| unsafe { std::slice::from_raw_parts_mut(self.output_ptr(c), frames) }).collect();
        for o in outs.iter_mut() {
            o.fill(0.0);
        }
        let n = (unsafe { self.events_cell().read_volatile() } as usize).min(MAX_EVENTS);
        let evs: Vec<Event> = (0..n)
            .map(|i| unsafe {
                let mut d = [0u8; 3];
                std::ptr::copy_nonoverlapping(self.event_ptr(i).add(4), d.as_mut_ptr(), 3);
                Event { frame: self.event_ptr(i).cast::<u32>().read_unaligned(), data: d }
            })
            .collect();
        f(&ins, &evs, &mut outs);
        fence(Ordering::SeqCst);
        self.bell.ring()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPE: Shape = Shape { inputs: 2, outputs: 2, max_frames: 256 };

    fn helper_thread(shape: Shape, fd: OwnedFd, bell: Bell) -> std::thread::JoinHandle<Result<(), Gone>> {
        std::thread::spawn(move || {
            let a = Audio::helper(shape, fd, bell).unwrap();
            loop {
                a.serve(|i, _, o| {
                    for ch in 0..2 {
                        for n in 0..i[ch].len() {
                            o[ch][n] = i[ch][n] * 0.5;
                        }
                    }
                })?;
            }
        })
    }

    #[test]
    fn blocks_go_through_the_helper_and_come_back_changed() {
        let (host, fd, bell) = Audio::host(SHAPE).unwrap();
        let t = helper_thread(SHAPE, fd, bell);
        let l: Vec<f32> = (0..128).map(|n| n as f32).collect();
        let r: Vec<f32> = (0..128).map(|n| -(n as f32)).collect();
        for _ in 0..50 {
            let (mut ol, mut or) = (vec![9.0; 128], vec![9.0; 128]);
            host.process(&[&l, &r], &[], &mut [&mut ol, &mut or], Duration::from_secs(2)).unwrap();
            assert_eq!(ol[10], 5.0);
            assert_eq!(or[10], -5.0);
        }
        drop(host);
        assert_eq!(t.join().unwrap(), Err(Gone::Peer), "the helper learns the DAW ended");
    }

    #[test]
    fn midi_events_travel_with_their_block() {
        let (host, fd, bell) = Audio::host(SHAPE).unwrap();
        let t = std::thread::spawn(move || {
            let a = Audio::helper(SHAPE, fd, bell).unwrap();
            while a
                .serve(|_, ev, o| {
                    // Report what arrived in the first output samples: the count, then each event's frame and key.
                    o[0][0] = ev.len() as f32;
                    for (i, e) in ev.iter().enumerate().take(4) {
                        o[0][1 + 2 * i] = e.frame as f32;
                        o[0][2 + 2 * i] = f32::from(e.data[1]);
                    }
                })
                .is_ok()
            {}
        });
        let (mut l, mut r) = (vec![0.0; 16], vec![0.0; 16]);
        let evs = [Event { frame: 3, data: [0x90, 60, 100] }, Event { frame: 9, data: [0x80, 61, 0] }];
        host.process(&[], &evs, &mut [&mut l, &mut r], Duration::from_secs(2)).unwrap();
        assert_eq!(&l[..5], &[2.0, 3.0, 60.0, 9.0, 61.0]);
        host.process(&[], &[], &mut [&mut l, &mut r], Duration::from_secs(2)).unwrap();
        assert_eq!(l[0], 0.0, "events do not repeat");
        let many = vec![Event::default(); MAX_EVENTS + 50];
        host.process(&[], &many, &mut [&mut l, &mut r], Duration::from_secs(2)).unwrap();
        assert_eq!(l[0], MAX_EVENTS as f32, "the extra events are dropped");
        drop(host);
        t.join().unwrap();
    }

    #[test]
    fn a_hung_helper_times_out_and_a_gone_one_is_reported_with_silence() {
        let (host, fd, bell) = Audio::host(SHAPE).unwrap();
        let mut out = vec![1.0; 64];
        // Nobody serves: timeout.
        assert_eq!(host.process(&[], &[], &mut [&mut out], Duration::from_millis(20)), Err(Gone::Timeout));
        assert!(out.iter().all(|&x| x == 0.0));
        // The helper's end closes: gone.
        drop((fd, bell));
        assert_eq!(host.process(&[], &[], &mut [&mut out], Duration::from_millis(200)), Err(Gone::Peer));
    }

    /// A helper process that dies of SIGSEGV in the middle of a block: the DAW (this process) gets `Gone::Peer`, silence
    /// in the outputs, and carries on.
    #[test]
    fn a_helper_process_that_segfaults_is_survived() {
        let (host, fd, bell) = Audio::host(SHAPE).unwrap();
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // Child: nothing but the serve loop and the crash (no allocation-heavy work after fork).
            let a = Audio::helper(SHAPE, fd, bell).unwrap();
            let mut blocks = 0;
            loop {
                let r = a.serve(|_, _, _| {
                    blocks += 1;
                    if blocks == 3 {
                        unsafe { std::ptr::null_mut::<u8>().write_volatile(1) };
                    }
                });
                if r.is_err() {
                    unsafe { libc::_exit(0) };
                }
            }
        }
        drop((fd, bell));
        let input = vec![1.0f32; 32];
        let mut out = vec![7.0f32; 32];
        let mut out2 = vec![7.0f32; 32];
        for _ in 0..2 {
            host.process(&[&input, &input], &[], &mut [&mut out, &mut out2], Duration::from_secs(5)).unwrap();
        }
        assert_eq!(host.process(&[&input, &input], &[], &mut [&mut out], Duration::from_secs(5)), Err(Gone::Peer));
        assert!(out.iter().all(|&x| x == 0.0), "a crashed block is silence");
        let mut status = 0;
        unsafe { libc::waitpid(pid, &mut status, 0) };
        assert!(libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGSEGV, "the helper really died of SIGSEGV");
    }
}
