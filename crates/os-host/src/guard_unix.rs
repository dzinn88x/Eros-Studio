// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Runs a call into hosted plugin code under a signal guard (macOS and Linux): the counterpart of `guard.c`, in Rust.
//!
//! A memory error, an invalid instruction or an arithmetic trap inside a plugin raises SIGSEGV, SIGBUS, SIGILL or
//! SIGFPE, whose default action ends the whole process. While a guarded call runs on a thread, this module's handler
//! jumps from the signal back to where that call started, and the call returns 0, so the host can stop that plugin
//! and carry on.
//!
//! The jump is not `longjmp`. [`checkpoint_call`] is a tiny assembly function (x86-64 and AArch64) that saves the
//! callee-saved registers and the stack pointer, calls the function, and returns 1; [`recover`] puts the stack pointer
//! back, and returns 0 *from that same function*. To its caller, `checkpoint_call` is an ordinary call that returns
//! once, with every callee-saved register as it was on entry, so no function in Rust "returns twice".
//!
//! What stays true of any jump out of a signal: it does not unwind. Everything between the guarded call and the fault
//! is abandoned as it was, without destructors: what those frames own leaks and a lock one holds stays held. Plugin
//! code is meant to be abandoned (the plugin is never called again); `guard.rs` says what the host does about the rest.
//! The floating-point control state (MXCSR, FPCR) is not restored either.
//!
//! A signal that is not a fault inside a guarded call (one on a thread without a guarded call, or one another process
//! or `raise` sent) goes to the handler that was installed before this one, or gets the default action.
//
// spec: plugins/plugin-formats.md ("Crash containment")

use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void};
use std::sync::{Once, OnceLock};

/// The Windows exception codes the host reports crashes by (`guard::describe`).
const ACCESS_VIOLATION: u32 = 0xC000_0005;
const ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;
const INTEGER_DIVIDE_BY_ZERO: u32 = 0xC000_0094;
const FLOAT_ERROR: u32 = 0xC000_0090;

// `si_code`s of SIGFPE (the `libc` crate does not export them; the values are those of `<signal.h>`).
const FPE_INTDIV: c_int = if cfg!(target_vendor = "apple") { 7 } else { 1 };
const FPE_FLTDIV: c_int = if cfg!(target_vendor = "apple") { 1 } else { 3 };

const SIGNALS: [c_int; 4] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE];

/// A guarded call running on this thread. Frames of nested calls are chained, innermost first.
struct Frame {
    /// The stack pointer [`checkpoint_call`] saved, which [`recover`] goes back to.
    sp: usize,
    prev: *mut Frame,
    /// The signal that ended the call, and what the system said about it.
    sig: c_int,
    sig_code: c_int,
}

thread_local! {
    /// The innermost guarded call on this thread. Const-initialised and without a destructor, so the signal handler
    /// may read it (no lazy allocation).
    static CURRENT: Cell<*mut Frame> = const { Cell::new(std::ptr::null_mut()) };
    /// This thread was checked for an alternate signal stack.
    static STACK_READY: Cell<bool> = const { Cell::new(false) };
    /// The alternate signal stack [`ensure_stack`] gave this thread, freed when the thread ends.
    static OWN_STACK: RefCell<Option<OwnStack>> = const { RefCell::new(None) };
}

/// What each of [`SIGNALS`] did before this module's handler was installed.
static PREVIOUS: OnceLock<[libc::sigaction; 4]> = OnceLock::new();
static INSTALLED: Once = Once::new();

/// Saves the callee-saved registers and the stack pointer (into `*slot`), calls `f(ctx)` and returns 1. When
/// [`recover`] is given the saved stack pointer it returns 0 from here instead, registers restored.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "C" fn checkpoint_call(f: extern "C" fn(*mut c_void), ctx: *mut c_void, slot: *mut usize) -> c_int {
    core::arch::naked_asm!(
        "push rbp",
        "push rbx",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "sub rsp, 8",
        "mov [rdx], rsp",
        "mov rax, rdi",
        "mov rdi, rsi",
        "call rax",
        "mov eax, 1",
        "add rsp, 8",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
    )
}

/// Makes the [`checkpoint_call`] that saved `sp` return 0. Never returns.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "C" fn recover(sp: usize) -> ! {
    core::arch::naked_asm!(
        "mov rsp, rdi",
        "xor eax, eax",
        "add rsp, 8",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
    )
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn checkpoint_call(f: extern "C" fn(*mut c_void), ctx: *mut c_void, slot: *mut usize) -> c_int {
    core::arch::naked_asm!(
        "sub sp, sp, #160",
        "stp x29, x30, [sp, #0]",
        "stp x19, x20, [sp, #16]",
        "stp x21, x22, [sp, #32]",
        "stp x23, x24, [sp, #48]",
        "stp x25, x26, [sp, #64]",
        "stp x27, x28, [sp, #80]",
        "stp d8, d9, [sp, #96]",
        "stp d10, d11, [sp, #112]",
        "stp d12, d13, [sp, #128]",
        "stp d14, d15, [sp, #144]",
        "mov x9, sp",
        "str x9, [x2]",
        "mov x9, x0",
        "mov x0, x1",
        "blr x9",
        "mov w0, #1",
        "ldp x29, x30, [sp, #0]",
        "ldp x19, x20, [sp, #16]",
        "ldp x21, x22, [sp, #32]",
        "ldp x23, x24, [sp, #48]",
        "ldp x25, x26, [sp, #64]",
        "ldp x27, x28, [sp, #80]",
        "ldp d8, d9, [sp, #96]",
        "ldp d10, d11, [sp, #112]",
        "ldp d12, d13, [sp, #128]",
        "ldp d14, d15, [sp, #144]",
        "add sp, sp, #160",
        "ret",
    )
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn recover(sp: usize) -> ! {
    core::arch::naked_asm!(
        "mov sp, x0",
        "mov w0, #0",
        "ldp x29, x30, [sp, #0]",
        "ldp x19, x20, [sp, #16]",
        "ldp x21, x22, [sp, #32]",
        "ldp x23, x24, [sp, #48]",
        "ldp x25, x26, [sp, #64]",
        "ldp x27, x28, [sp, #80]",
        "ldp d8, d9, [sp, #96]",
        "ldp d10, d11, [sp, #112]",
        "ldp d12, d13, [sp, #128]",
        "ldp d14, d15, [sp, #144]",
        "add sp, sp, #160",
        "ret",
    )
}

/// The signal was raised by the processor for the code that was running (not sent by `kill`, `raise` or the like).
fn from_fault(info: *const libc::siginfo_t) -> bool {
    if info.is_null() {
        return false;
    }
    // SAFETY: the system passes a valid `siginfo_t` to a handler installed with SA_SIGINFO.
    let code = unsafe { (*info).si_code };
    // SI_USER is 0 and SI_QUEUE, SI_TKILL and the others are negative on Linux; on macOS the codes of sent signals
    // are 0x10001 and up.
    if cfg!(target_vendor = "apple") { code > 0 && code < 0x10000 } else { code > 0 }
}

/// Hands `sig` on to what handled it before this module's handler, or to the default action.
///
/// # Safety
/// Called from the signal handler with the arguments it got.
unsafe fn chain(sig: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    if let (Some(prev), Some(i)) = (PREVIOUS.get(), SIGNALS.iter().position(|&s| s == sig)) {
        let old = &prev[i];
        if old.sa_flags & libc::SA_SIGINFO != 0 {
            if old.sa_sigaction != 0 {
                // SAFETY: a handler installed with SA_SIGINFO has this signature.
                let h: extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) = unsafe { std::mem::transmute(old.sa_sigaction) };
                h(sig, info, context);
                return;
            }
        } else if old.sa_sigaction == libc::SIG_IGN {
            return;
        } else if old.sa_sigaction != libc::SIG_DFL {
            // SAFETY: a plain handler has this signature.
            let h: extern "C" fn(c_int) = unsafe { std::mem::transmute(old.sa_sigaction) };
            h(sig);
            return;
        }
    }
    // The default action. A fault happens again as soon as the handler returns and then ends the process the usual
    // way (with a core dump where those are on); a sent signal is sent again, and arrives once the handler returns.
    // SAFETY: plain system calls with a zeroed, then filled `sigaction`.
    unsafe {
        let mut dfl: libc::sigaction = std::mem::zeroed();
        dfl.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut dfl.sa_mask);
        libc::sigaction(sig, &dfl, std::ptr::null_mut());
        if !from_fault(info) {
            libc::raise(sig);
        }
    }
}

extern "C" fn on_signal(sig: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    let frame = CURRENT.get();
    if !frame.is_null() && from_fault(info) {
        // SAFETY: `frame` is the live frame of a guarded call on this thread (below), and `info` is valid.
        unsafe {
            (*frame).sig = sig;
            (*frame).sig_code = (*info).si_code;
            CURRENT.set((*frame).prev);
            // `sigsetjmp(.., 1)` and `siglongjmp` would restore the signal mask; the handler runs with `sig` blocked,
            // and leaving it by a jump leaves it blocked, so unblock it here.
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, sig);
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
            recover((*frame).sp);
        }
    }
    // SAFETY: the handler's own arguments.
    unsafe { chain(sig, info, context) }
}

fn install() {
    // SAFETY: plain system calls; `previous` is filled by `sigaction` before it is read.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_signal as extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) as usize;
        sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        libc::sigemptyset(&mut sa.sa_mask);
        let mut previous: [libc::sigaction; 4] = std::mem::zeroed();
        for (i, &s) in SIGNALS.iter().enumerate() {
            libc::sigaction(s, &sa, &mut previous[i]);
        }
        let _ = PREVIOUS.set(previous);
    }
}

/// An alternate signal stack this module allocated for a thread.
struct OwnStack {
    mem: Box<[u8]>,
}

impl Drop for OwnStack {
    fn drop(&mut self) {
        // SAFETY: only disables the thread's alternate stack when it is still this one and not in use.
        unsafe {
            let mut cur: libc::stack_t = std::mem::zeroed();
            if libc::sigaltstack(std::ptr::null(), &mut cur) == 0
                && cur.ss_sp == self.mem.as_mut_ptr().cast()
                && cur.ss_flags & libc::SS_ONSTACK == 0
            {
                let mut off: libc::stack_t = std::mem::zeroed();
                off.ss_flags = libc::SS_DISABLE;
                libc::sigaltstack(&off, std::ptr::null_mut());
            }
        }
    }
}

/// Gives this thread an alternate signal stack when it has none, so that a fault from a stack overflow can still be
/// handled. Threads the Rust runtime starts already have one; threads a system audio API starts may not.
fn ensure_stack() {
    if STACK_READY.replace(true) {
        return;
    }
    // SAFETY: plain system calls; the stack is owned by a thread-local that outlives its use.
    unsafe {
        let mut cur: libc::stack_t = std::mem::zeroed();
        if libc::sigaltstack(std::ptr::null(), &mut cur) != 0 || cur.ss_flags & libc::SS_DISABLE == 0 {
            return;
        }
        let mut mem = vec![0u8; 128 * 1024].into_boxed_slice();
        let mut ss: libc::stack_t = std::mem::zeroed();
        ss.ss_sp = mem.as_mut_ptr().cast();
        ss.ss_size = mem.len();
        if libc::sigaltstack(&ss, std::ptr::null_mut()) == 0 {
            OWN_STACK.with(|s| *s.borrow_mut() = Some(OwnStack { mem }));
        }
    }
}

/// The exception code `guard.c` would report for the same crash.
fn code_of(sig: c_int, sig_code: c_int) -> u32 {
    match sig {
        libc::SIGILL => ILLEGAL_INSTRUCTION,
        libc::SIGFPE if sig_code == FPE_INTDIV || sig_code == FPE_FLTDIV => INTEGER_DIVIDE_BY_ZERO,
        libc::SIGFPE => FLOAT_ERROR,
        _ => ACCESS_VIOLATION,
    }
}

/// Calls `f(ctx)`. Returns 1 when it returned, or 0 with the crash's exception code in `code` when a fault ended it.
///
/// Between this frame and the fault, frames are abandoned without running any cleanup: `f` must not let a Rust panic
/// or a C++ exception unwind into this frame either (`guard.rs` catches panics before they get here).
///
/// # Safety
/// `f` must be safe to call with `ctx`, and nothing may unwind out of it.
pub unsafe fn guarded_call(f: extern "C" fn(*mut c_void), ctx: *mut c_void, code: &mut u32) -> i32 {
    INSTALLED.call_once(install);
    ensure_stack();
    let mut frame = Frame { sp: 0, prev: CURRENT.get(), sig: 0, sig_code: 0 };
    let frame_ptr: *mut Frame = &mut frame;
    CURRENT.set(frame_ptr);
    // SAFETY: `checkpoint_call` calls `f(ctx)` and stores its stack pointer in `frame.sp`; the handler (which
    // writes `frame`) only runs while this call is on the stack.
    let done = unsafe { checkpoint_call(f, ctx, &raw mut (*frame_ptr).sp) };
    if done != 0 {
        CURRENT.set(frame.prev);
        return 1;
    }
    // The handler already took this frame off the chain.
    // SAFETY: the handler wrote these through `frame_ptr`; read them as it left them.
    let (sig, sig_code) = unsafe { (std::ptr::read_volatile(&raw const (*frame_ptr).sig), std::ptr::read_volatile(&raw const (*frame_ptr).sig_code)) };
    *code = code_of(sig, sig_code);
    0
}
