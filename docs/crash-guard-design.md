# Plugin crash containment without C: design proposal (not implemented)

Status: proposal. Nothing here is built yet. Replaces `crates/os-host/src/guard_unix.c` (a SIGSEGV/SIGBUS/SIGILL/SIGFPE
handler that `siglongjmp`s out of a plugin call) and its C build step, so the project is 100% Rust.

## Why the current guard is a problem
- It is C, and it jumps over Rust frames without running destructors (leaked buffers, locks left held, `RefCell`
  borrows left taken). `guard.rs` documents the residual risks.
- Plugin code that installs its own signal handlers can switch it off; crashes on plugin-owned threads and heap
  corruption are not contained at all.
- A signal handler that longjmps is not async-signal-safe Rust; it is the main `unsafe` surface of `os-host`.

## Option A: one helper process per plugin (recommended)
`eros-plugin-host` is a small Rust binary. The DAW starts one per third-party plugin instance (or per plugin file).
The helper loads the VST3/CLAP/VST2 file, runs `process`, state and parameters; the DAW talks to it over:
- audio: a shared-memory ring (memfd / `shm_open`) holding the input and output blocks plus a futex/eventfd wake-up per
  block, so `process` needs no syscalls beyond the wake-up and stays real-time-safe on the DAW side;
- control (params, state, MIDI, latency, bypass): a Unix socketpair with a small length-prefixed binary protocol
  (`os-hostlink` already has command ids and a version handshake to extend);
- editor: the helper creates the plugin window and the DAW embeds it (X11 `XEmbed`/reparent; on Wayland the helper
  window is a separate toplevel, an honest limitation).
If the helper dies (any signal, abort, heap corruption, stack overflow, plugin-owned thread crash) the DAW sees the
socket close / `waitpid`, mutes that channel, shows "plugin crashed" and offers a restart that reloads saved state.
Nothing in the DAW process is ever abandoned mid-frame, so the soundness problems above disappear, and the C file and
`build.rs` go away. `unsafe` is limited to shared memory and the plugin FFI inside the helper.
Costs: one extra block of latency is avoidable (the DAW waits for the helper inside its own audio block), but the
IPC adds a context switch per block per plugin; CPU use rises a little; a lot of code to write (new crate, protocol,
shm ring, editor embedding, restart logic, tests). Built-in plugins (Eros Sampler) stay in-process, unguarded, as
they are our own code.

## Option B: keep in-process, but only in Rust
Rust signal handler + `sigsetjmp` through `libc`/`nix`. Not sound in Rust (`sigsetjmp` returning twice is UB-adjacent,
no stable support for `returns_twice`), same leaks as today. Not recommended.

## Option C: no containment on Linux
Delete the guard, a plugin crash ends the DAW. Smallest change, simplest, worst user experience; autosave/recovery
would have to carry the load.

## Suggested order if A is chosen
1. `os-pluginipc` crate: protocol + shm ring, tested with an in-process fake plugin (no real plugin needed).
2. `eros-plugin-host` binary: loads a CLAP plugin first (the VST3 and VST2 paths follow), process/state/params.
3. `Guarded` in `os-host` talks to it instead of calling the plugin; same public API so callers do not change.
4. Crash tests: a test plugin that SIGSEGVs / aborts / loops forever; the DAW must survive and report it.
5. Editor embedding on X11, then remove `guard_unix.c`, `guard.rs` signal parts and `build.rs`.
Each step compiles and is its own commit; the Windows SEH guard (`guard.c`) is left alone because the project
targets Linux/macOS first (Windows is C only for SEH; Option A would replace it too, later).

## What I need decided
Which option, and whether Windows' `guard.c` is in scope.
