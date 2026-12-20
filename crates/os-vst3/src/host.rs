// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! The host-side COM objects a VST3 plug-in talks to: host application (and the messages / attribute lists it creates
//! for the plug-in), component handler, plug frame, memory stream, event list and parameter changes.
//!
//! Objects are `vst3` crate classes (`ComWrapper`): a pointer to the object as interface `I` comes from [`ComExt::raw`].
//! The context menus the component handler makes are in `context_menu`.
// spec: plugins/vst3-hosting.md (§4 setup, §5 processing, §6 editor, §7 parameters, §8 state, §9 context menus)

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use vst3::com_scrape_types::{Guid, Unknown};
use vst3::Steinberg::Vst::{
    IAttributeList, IAttributeListTrait, IComponentHandler, IComponentHandler3, IComponentHandlerTrait, IEventList, IEventListTrait, IHostApplication, IHostApplicationTrait,
    IMessage, IMessageTrait, IParamValueQueue, IParamValueQueueTrait, IParameterChanges, IParameterChangesTrait, ParamID, String128, TChar,
};
#[cfg(target_os = "linux")]
use vst3::Steinberg::Linux::{FileDescriptor, IEventHandler, IEventHandlerTrait, IRunLoop, IRunLoopTrait, ITimerHandler, ITimerHandlerTrait, TimerInterval};
use vst3::Steinberg::Vst::Event;
use vst3::Steinberg::{
    kInvalidArgument, kNoInterface, kResultFalse, kResultOk, tresult, FIDString, FUnknown, IBStream, IBStreamTrait, IPlugFrame, IPlugFrameTrait, IPlugView,
    IPlugViewTrait, ViewRect, TUID,
};
use vst3::{Class, ComRef, ComWrapper, Interface};


/// A host object we created: one reference, released when dropped.
pub type Com<T> = ComWrapper<T>;

/// What the rest of the crate does with a [`Com`].
pub trait ComExt<T> {
    /// The object itself.
    fn get(&self) -> &T;
    /// The object as a pointer to interface `I` (no reference handed over: valid while this lives; a callee that keeps
    /// it adds its own).
    fn raw<I: Interface>(&self) -> *mut I;
}

impl<T: Class + 'static> ComExt<T> for ComWrapper<T> {
    fn get(&self) -> &T {
        self
    }

    fn raw<I: Interface>(&self) -> *mut I {
        self.as_com_ref::<I>().map_or(std::ptr::null_mut(), |r| r.as_ptr())
    }
}

/// An id (`TUID`) as the bytes `Interface::IID` holds.
pub fn guid_of(id: *const TUID) -> Guid {
    // SAFETY: a `TUID` is 16 bytes.
    unsafe { *(id as *const Guid) }
}

/// Writes `s` into a `String128` (UTF-16, NUL terminated, cut to fit).
pub fn write_str128(dst: &mut String128, s: &str) {
    let mut n = 0;
    for c in s.encode_utf16().take(127) {
        dst[n] = c;
        n += 1;
    }
    dst[n] = 0;
}

/// A UTF-16 string up to its NUL.
pub fn from_utf16(s: &[TChar]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

/// What the plug-in told the host through the component handler and the plug frame (shared with the instance).
#[derive(Default)]
pub struct Shared {
    /// Edits of the plug-in's editor, for the app (`os_host::Plugin::take_param_events`).
    pub events: Mutex<Vec<os_host::ParamEvent>>,
    /// Values for the processor's next block (the plug-in's own edits and the host's).
    pub to_processor: Mutex<Vec<(u32, f64)>>,
    /// `restartComponent` flags not handled yet.
    pub restart: AtomicI32,
    /// Size the editor asked for (`resizeView`).
    pub size: Mutex<Option<(i32, i32)>>,
    /// Ids of the parameters that can be automated (`kCanAutomate`): their context menus get the host's entries.
    pub automatable: Mutex<Vec<u32>>,
    /// Parameters the host's "Create automation clip" entry was picked for, for the app.
    pub automate: Mutex<Vec<u32>>,
    /// The menu the plug-in asked the host to pop up (spec §9), with the host's references to its targets. Plug-in
    /// objects: used on the UI thread only.
    pub menu: Mutex<Option<crate::context_menu::Popup>>,
    /// Raised with everything above and when the audio thread leaves work for the UI thread.
    pub attention: Arc<os_host::Attention>,
    /// The crash guard the instance is called under, for its editor's run loop callbacks (Linux): a crash in one stops
    /// the instance like a crash in any other call.
    #[cfg(target_os = "linux")]
    pub guard: Arc<os_host::guard::Module>,
}

/// Most plug-in edits kept until the app takes them.
const MAX_EVENTS: usize = 4096;

impl Shared {
    pub fn push_value(&self, id: u32, v: f64) {
        if let Ok(mut q) = self.to_processor.lock() {
            match q.iter_mut().find(|e| e.0 == id) {
                Some(e) => e.1 = v,
                None => q.push((id, v)),
            }
        }
        self.attention.raise();
    }

    fn event(&self, e: os_host::ParamEvent) {
        if let Ok(mut v) = self.events.lock() {
            if v.len() < MAX_EVENTS {
                v.push(e);
            }
        }
        self.attention.raise();
    }
}

// ---- host application ----

pub struct HostApp {}

impl Class for HostApp {
    type Interfaces = (IHostApplication,);
}

impl HostApp {
    pub fn create() -> Com<HostApp> {
        ComWrapper::new(HostApp {})
    }
}

/// Hands `obj` (just created, one reference) out as the interface with id `iid`, dropping our reference.
unsafe fn hand_out<C: Class + 'static>(obj: ComWrapper<C>, iid: *mut TUID, out: *mut *mut c_void) -> tresult {
    let Some(unknown) = obj.to_com_ptr::<FUnknown>() else { return kNoInterface };
    match unsafe { <FUnknown as Unknown>::query_interface(unknown.as_ptr(), &guid_of(iid)) } {
        Some(p) => {
            unsafe { *out = p };
            kResultOk
        }
        None => kNoInterface,
    }
}

impl IHostApplicationTrait for HostApp {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        if name.is_null() {
            return kInvalidArgument;
        }
        write_str128(unsafe { &mut *name }, "Eros Studio");
        kResultOk
    }

    unsafe fn createInstance(&self, cid: *mut TUID, iid: *mut TUID, obj: *mut *mut c_void) -> tresult {
        if cid.is_null() || iid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            *obj = std::ptr::null_mut();
            if guid_of(cid) == IMessage::IID {
                return hand_out(ComWrapper::new(Message { id: RefCell::new(c"".to_owned()), attrs: AttributeList::create() }), iid, obj);
            }
            if guid_of(cid) == IAttributeList::IID {
                return hand_out(ComWrapper::new(AttributeList { map: RefCell::new(HashMap::new()) }), iid, obj);
            }
        }
        kNoInterface
    }
}

// ---- messages between a component and its separate controller ----

pub struct Message {
    id: RefCell<std::ffi::CString>,
    attrs: Com<AttributeList>,
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ptr()
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        if !id.is_null() {
            *self.id.borrow_mut() = unsafe { CStr::from_ptr(id) }.to_owned();
        }
    }

    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        self.attrs.raw()
    }
}

enum Attr {
    Int(i64),
    Float(f64),
    Str(Vec<u16>),
    Bin(Vec<u8>),
}

pub struct AttributeList {
    map: RefCell<HashMap<Vec<u8>, Attr>>,
}

impl Class for AttributeList {
    type Interfaces = (IAttributeList,);
}

impl AttributeList {
    fn create() -> Com<AttributeList> {
        ComWrapper::new(AttributeList { map: RefCell::new(HashMap::new()) })
    }
}

unsafe fn key(id: *const c_char) -> Option<Vec<u8>> {
    (!id.is_null()).then(|| unsafe { CStr::from_ptr(id) }.to_bytes().to_vec())
}

impl IAttributeListTrait for AttributeList {
    unsafe fn setInt(&self, id: *const c_char, value: i64) -> tresult {
        let Some(k) = (unsafe { key(id) }) else { return kInvalidArgument };
        self.map.borrow_mut().insert(k, Attr::Int(value));
        kResultOk
    }

    unsafe fn getInt(&self, id: *const c_char, value: *mut i64) -> tresult {
        match (unsafe { key(id) }).and_then(|k| match self.map.borrow().get(&k) {
            Some(Attr::Int(v)) => Some(*v),
            _ => None,
        }) {
            Some(v) if !value.is_null() => {
                unsafe { *value = v };
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    unsafe fn setFloat(&self, id: *const c_char, value: f64) -> tresult {
        let Some(k) = (unsafe { key(id) }) else { return kInvalidArgument };
        self.map.borrow_mut().insert(k, Attr::Float(value));
        kResultOk
    }

    unsafe fn getFloat(&self, id: *const c_char, value: *mut f64) -> tresult {
        match (unsafe { key(id) }).and_then(|k| match self.map.borrow().get(&k) {
            Some(Attr::Float(v)) => Some(*v),
            _ => None,
        }) {
            Some(v) if !value.is_null() => {
                unsafe { *value = v };
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    /// The string is NUL terminated.
    unsafe fn setString(&self, id: *const c_char, value: *const TChar) -> tresult {
        let Some(k) = (unsafe { key(id) }) else { return kInvalidArgument };
        if value.is_null() {
            return kInvalidArgument;
        }
        let mut s = Vec::new();
        let mut i = 0;
        loop {
            let c = unsafe { *value.add(i) };
            if c == 0 || i > 1 << 20 {
                break;
            }
            s.push(c);
            i += 1;
        }
        self.map.borrow_mut().insert(k, Attr::Str(s));
        kResultOk
    }

    /// `size` is the buffer size in bytes.
    unsafe fn getString(&self, id: *const c_char, value: *mut TChar, size: u32) -> tresult {
        let map = self.map.borrow();
        let Some(Attr::Str(s)) = (unsafe { key(id) }).and_then(|k| map.get(&k)) else { return kResultFalse };
        let cap = (size as usize / 2).saturating_sub(1);
        if value.is_null() || size < 2 {
            return kInvalidArgument;
        }
        let n = s.len().min(cap);
        for (i, &c) in s[..n].iter().enumerate() {
            unsafe { *value.add(i) = c };
        }
        unsafe { *value.add(n) = 0 };
        kResultOk
    }

    unsafe fn setBinary(&self, id: *const c_char, ptr: *const c_void, size: u32) -> tresult {
        let Some(k) = (unsafe { key(id) }) else { return kInvalidArgument };
        let data = if ptr.is_null() || size == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(ptr as *const u8, size as usize) }.to_vec() };
        self.map.borrow_mut().insert(k, Attr::Bin(data));
        kResultOk
    }

    /// The data stays owned by the list (valid while the attribute is unchanged).
    unsafe fn getBinary(&self, id: *const c_char, ptr: *mut *const c_void, size: *mut u32) -> tresult {
        let map = self.map.borrow();
        let Some(Attr::Bin(b)) = (unsafe { key(id) }).and_then(|k| map.get(&k)) else { return kResultFalse };
        if ptr.is_null() || size.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            *ptr = b.as_ptr() as *const c_void;
            *size = b.len() as u32;
        }
        kResultOk
    }
}

// ---- component handler ----

/// Also `IComponentHandler3`: context menus (`context_menu`).
pub struct Handler {
    pub(crate) shared: Arc<Shared>,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler, IComponentHandler3);
}

impl Handler {
    pub fn create(shared: Arc<Shared>) -> Com<Handler> {
        ComWrapper::new(Handler { shared })
    }
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        self.shared.event(os_host::ParamEvent::Begin(id));
        kResultOk
    }

    unsafe fn performEdit(&self, id: ParamID, value: f64) -> tresult {
        self.shared.event(os_host::ParamEvent::Value(id, value));
        // The processor learns every edit of the controller from the host.
        self.shared.push_value(id, value);
        os_host::wake();
        kResultOk
    }

    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        self.shared.event(os_host::ParamEvent::End(id));
        kResultOk
    }

    unsafe fn restartComponent(&self, flags: i32) -> tresult {
        self.shared.restart.fetch_or(flags, Ordering::AcqRel);
        self.shared.attention.raise();
        os_host::wake();
        kResultOk
    }
}

// ---- plug frame (editor resizes; on Linux the editor's run loop) ----

pub struct Frame {
    shared: Arc<Shared>,
    /// What the editor registered with the run loop (Linux): its handler or timer object and the run loop's token.
    /// Shared with the callbacks, which remove all of it after a crash.
    run: Arc<Mutex<Vec<(usize, u64)>>>,
}

#[cfg(target_os = "linux")]
impl Class for Frame {
    type Interfaces = (IPlugFrame, IRunLoop);
}

#[cfg(not(target_os = "linux"))]
impl Class for Frame {
    type Interfaces = (IPlugFrame,);
}

impl Frame {
    pub fn create(shared: Arc<Shared>) -> Com<Frame> {
        ComWrapper::new(Frame { shared, run: Arc::default() })
    }

    /// Drops what a closed editor left registered with the run loop (it should have unregistered in `removed`).
    pub fn clear_run_loop(&self) {
        let gone = self.run.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default();
        for (_, token) in gone {
            #[cfg(target_os = "linux")]
            os_host::runloop::remove(token);
            #[cfg(not(target_os = "linux"))]
            let _ = token;
        }
    }

    /// Removes the run loop entries of the handler or timer object at `key`.
    #[cfg(target_os = "linux")]
    fn unregister(&self, key: usize) {
        let Ok(mut run) = self.run.lock() else { return };
        run.retain(|&(k, token)| {
            if k == key {
                os_host::runloop::remove(token);
            }
            k != key
        });
    }

    /// Keeps a run loop registration of the handler or timer object at `key`.
    #[cfg(target_os = "linux")]
    fn keep(&self, key: usize, token: u64) {
        if let Ok(mut run) = self.run.lock() {
            run.push((key, token));
        }
    }
}

/// Runs `f`, a run loop callback into the editor, under the instance's guard (spec: plugins/plugin-formats.md, "Crash
/// containment"). Once the instance crashed (in `f` or anywhere else) the editor's run loop registrations `run` are
/// removed and the UI is told, which reports the stop and closes the editor.
#[cfg(target_os = "linux")]
fn guarded(shared: &Shared, run: &Mutex<Vec<(usize, u64)>>, f: impl FnOnce()) {
    if os_host::guard::call(&shared.guard, f).is_err() {
        let gone = run.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default();
        for (_, token) in gone {
            os_host::runloop::remove(token);
        }
        shared.attention.raise();
    }
}

/// Linux: plug-in editors have no message loop of their own; they hand the host their X11 connection's descriptor and
/// their timers (spec §6), and get the callbacks on the UI thread (`os_host::runloop`), under the instance's guard.
#[cfg(target_os = "linux")]
impl IRunLoopTrait for Frame {
    unsafe fn registerEventHandler(&self, h: *mut IEventHandler, fd: FileDescriptor) -> tresult {
        // The registration keeps its own reference to the handler.
        let Some(handler) = (unsafe { ComRef::from_raw(h) }).map(|r| r.to_com_ptr()) else { return kInvalidArgument };
        let key = h as usize;
        let (shared, run) = (self.shared.clone(), self.run.clone());
        let token = os_host::runloop::add_fd(fd, os_host::runloop::READ, move |fd, _| guarded(&shared, &run, || unsafe { handler.onFDIsSet(fd) }));
        self.keep(key, token);
        kResultOk
    }

    unsafe fn unregisterEventHandler(&self, h: *mut IEventHandler) -> tresult {
        self.unregister(h as usize);
        kResultOk
    }

    unsafe fn registerTimer(&self, t: *mut ITimerHandler, ms: TimerInterval) -> tresult {
        let Some(timer) = (unsafe { ComRef::from_raw(t) }).map(|r| r.to_com_ptr()) else { return kInvalidArgument };
        let key = t as usize;
        let (shared, run) = (self.shared.clone(), self.run.clone());
        let token = os_host::runloop::add_timer(std::time::Duration::from_millis(ms), move || guarded(&shared, &run, || unsafe { timer.onTimer() }));
        self.keep(key, token);
        kResultOk
    }

    unsafe fn unregisterTimer(&self, t: *mut ITimerHandler) -> tresult {
        self.unregister(t as usize);
        kResultOk
    }
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, view: *mut IPlugView, new_size: *mut ViewRect) -> tresult {
        if new_size.is_null() {
            return kInvalidArgument;
        }
        let r = unsafe { *new_size };
        if let Ok(mut s) = self.shared.size.lock() {
            *s = Some((r.right - r.left, r.bottom - r.top));
        }
        self.shared.attention.raise();
        // The host frame follows on its next tick; the view hears its new size now.
        if let Some(v) = unsafe { ComRef::from_raw(view) } {
            unsafe { v.onSize(new_size) };
        }
        os_host::wake();
        kResultOk
    }
}

// ---- memory stream (state) ----

/// Upper bound on an in-memory plugin state stream (256 MiB).
const MAX_STREAM_BYTES: usize = 256 * 1024 * 1024;

pub struct Stream {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
}

impl Class for Stream {
    type Interfaces = (IBStream,);
}

impl Stream {
    pub fn create(data: Vec<u8>) -> Com<Stream> {
        ComWrapper::new(Stream { data: RefCell::new(data), pos: Cell::new(0) })
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.data.borrow().clone()
    }

    pub fn rewind(&self) {
        self.pos.set(0);
    }
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buffer: *mut c_void, num_bytes: i32, num_bytes_read: *mut i32) -> tresult {
        if num_bytes < 0 || (num_bytes > 0 && buffer.is_null()) {
            return kInvalidArgument;
        }
        let data = self.data.borrow();
        let pos = self.pos.get().min(data.len());
        let n = (num_bytes as usize).min(data.len() - pos);
        if n > 0 {
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr().add(pos), buffer as *mut u8, n) };
        }
        self.pos.set(pos + n);
        if !num_bytes_read.is_null() {
            unsafe { *num_bytes_read = n as i32 };
        }
        kResultOk
    }

    unsafe fn write(&self, buffer: *mut c_void, num_bytes: i32, num_bytes_written: *mut i32) -> tresult {
        if num_bytes < 0 || (num_bytes > 0 && buffer.is_null()) {
            return kInvalidArgument;
        }
        let mut data = self.data.borrow_mut();
        let (pos, n) = (self.pos.get(), num_bytes as usize);
        let Some(end) = pos.checked_add(n).filter(|&end| end <= MAX_STREAM_BYTES) else {
            return kInvalidArgument;
        };
        if data.len() < end {
            data.resize(end, 0);
        }
        if n > 0 {
            unsafe { std::ptr::copy_nonoverlapping(buffer as *const u8, data.as_mut_ptr().add(pos), n) };
        }
        self.pos.set(end);
        if !num_bytes_written.is_null() {
            unsafe { *num_bytes_written = n as i32 };
        }
        kResultOk
    }

    unsafe fn seek(&self, pos: i64, mode: i32, result: *mut i64) -> tresult {
        let base = match mode {
            0 => Ok(0i64),
            1 => i64::try_from(self.pos.get()),
            2 => i64::try_from(self.data.borrow().len()),
            _ => return kInvalidArgument,
        };
        let Ok(base) = base else { return kInvalidArgument };
        let Some(to) = base.checked_add(pos) else { return kInvalidArgument };
        let to = to.max(0);
        let Ok(next) = usize::try_from(to) else { return kInvalidArgument };
        self.pos.set(next);
        if !result.is_null() {
            unsafe { *result = to };
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut i64) -> tresult {
        if pos.is_null() {
            return kInvalidArgument;
        }
        let Ok(cur) = i64::try_from(self.pos.get()) else { return kInvalidArgument };
        unsafe { *pos = cur };
        kResultOk
    }
}

// ---- event list (notes into the processor) ----

pub struct EventList {
    events: RefCell<Vec<Event>>,
}

impl Class for EventList {
    type Interfaces = (IEventList,);
}

impl EventList {
    pub fn create() -> Com<EventList> {
        ComWrapper::new(EventList { events: RefCell::new(Vec::with_capacity(256)) })
    }

    pub fn clear(&self) {
        self.events.borrow_mut().clear();
    }

    pub fn push(&self, e: Event) {
        self.events.borrow_mut().push(e);
    }

    /// The events added since the last call (a processor's output events), oldest first.
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

impl IEventListTrait for EventList {
    unsafe fn getEventCount(&self) -> i32 {
        self.events.borrow().len() as i32
    }

    unsafe fn getEvent(&self, index: i32, e: *mut Event) -> tresult {
        match self.events.borrow().get(index as usize) {
            Some(ev) if !e.is_null() => {
                unsafe { *e = *ev };
                kResultOk
            }
            _ => kInvalidArgument,
        }
    }

    unsafe fn addEvent(&self, e: *mut Event) -> tresult {
        if e.is_null() {
            return kInvalidArgument;
        }
        self.events.borrow_mut().push(unsafe { *e });
        kResultOk
    }
}

// ---- parameter changes (host -> processor, processor -> host) ----

pub struct ParamQueue {
    id: Cell<u32>,
    points: RefCell<Vec<(i32, f64)>>,
}

impl Class for ParamQueue {
    type Interfaces = (IParamValueQueue,);
}

impl ParamQueue {
    /// Adds a point in time order; a second point at the same offset replaces the first. Its index.
    fn insert(&self, sample_offset: i32, value: f64) -> i32 {
        let mut p = self.points.borrow_mut();
        let i = match p.iter().position(|q| q.0 >= sample_offset) {
            Some(i) if p[i].0 == sample_offset => {
                p[i].1 = value;
                i
            }
            Some(i) => {
                p.insert(i, (sample_offset, value));
                i
            }
            None => {
                p.push((sample_offset, value));
                p.len() - 1
            }
        };
        i as i32
    }
}

impl IParamValueQueueTrait for ParamQueue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }

    unsafe fn getPointCount(&self) -> i32 {
        self.points.borrow().len() as i32
    }

    unsafe fn getPoint(&self, index: i32, sample_offset: *mut i32, value: *mut f64) -> tresult {
        match self.points.borrow().get(index as usize) {
            Some(&(o, v)) if !sample_offset.is_null() && !value.is_null() => {
                unsafe {
                    *sample_offset = o;
                    *value = v;
                }
                kResultOk
            }
            _ => kInvalidArgument,
        }
    }

    unsafe fn addPoint(&self, sample_offset: i32, value: f64, index: *mut i32) -> tresult {
        let i = self.insert(sample_offset, value);
        if !index.is_null() {
            unsafe { *index = i };
        }
        kResultOk
    }
}

pub struct ParamChanges {
    /// Queue objects, reused block after block; the first `used` are this block's.
    queues: RefCell<Vec<Com<ParamQueue>>>,
    used: Cell<usize>,
}

impl Class for ParamChanges {
    type Interfaces = (IParameterChanges,);
}

impl ParamChanges {
    pub fn create() -> Com<ParamChanges> {
        ComWrapper::new(ParamChanges { queues: RefCell::new(Vec::new()), used: Cell::new(0) })
    }

    pub fn clear(&self) {
        for q in self.queues.borrow().iter().take(self.used.get()) {
            q.get().points.borrow_mut().clear();
        }
        self.used.set(0);
    }

    /// The queue of parameter `id` in this block (made when it has none): its position.
    fn slot(&self, id: u32) -> usize {
        let used = self.used.get();
        let mut qs = self.queues.borrow_mut();
        match qs.iter().take(used).position(|q| q.get().id.get() == id) {
            Some(i) => i,
            None => {
                if qs.len() == used {
                    // Room for an automation point every 64 frames of a full block.
                    qs.push(ComWrapper::new(ParamQueue { id: Cell::new(0), points: RefCell::new(Vec::with_capacity(72)) }));
                }
                qs[used].get().id.set(id);
                qs[used].get().points.borrow_mut().clear();
                self.used.set(used + 1);
                used
            }
        }
    }

    /// Adds a point (host side).
    pub fn add(&self, id: u32, offset: i32, value: f64) {
        let i = self.slot(id);
        self.queues.borrow()[i].get().insert(offset, value);
    }

    /// Each changed parameter's last value (what the processor reported), without allocating.
    pub fn for_each_last(&self, mut f: impl FnMut(u32, f64)) {
        let qs = self.queues.borrow();
        for q in qs.iter().take(self.used.get()) {
            if let Some(&(_, v)) = q.get().points.borrow().last() {
                f(q.get().id.get(), v);
            }
        }
    }
}

impl IParameterChangesTrait for ParamChanges {
    unsafe fn getParameterCount(&self) -> i32 {
        self.used.get() as i32
    }

    unsafe fn getParameterData(&self, index: i32) -> *mut IParamValueQueue {
        let qs = self.queues.borrow();
        match qs.get(index as usize).filter(|_| (index as usize) < self.used.get()) {
            Some(q) => q.raw(),
            None => std::ptr::null_mut(),
        }
    }

    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut i32) -> *mut IParamValueQueue {
        if id.is_null() {
            return std::ptr::null_mut();
        }
        let i = self.slot(unsafe { *id });
        if !index.is_null() {
            unsafe { *index = i as i32 };
        }
        self.queues.borrow()[i].raw()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;
    use std::sync::atomic::{AtomicBool, AtomicU32};

    /// An editor's timer object that reads a bad address while `fault` is set, as a crashing editor does.
    struct FaultyTimer {
        fault: Arc<AtomicBool>,
        ticks: Arc<AtomicU32>,
    }

    impl Class for FaultyTimer {
        type Interfaces = (ITimerHandler,);
    }

    impl ITimerHandlerTrait for FaultyTimer {
        unsafe fn onTimer(&self) {
            if self.fault.load(Relaxed) {
                // SAFETY: deliberately not: the read faults and the host's guard catches it.
                unsafe { std::ptr::read_volatile(std::ptr::dangling::<usize>()) };
            }
            self.ticks.fetch_add(1, Relaxed);
        }
    }

    /// A crash in an editor's run loop callback stops the instance like a crash in any other call: the editor's
    /// registrations are removed and it is never called again (spec: plugins/plugin-formats.md, "Crash containment").
    #[test]
    fn a_crash_in_an_editor_timer_stops_the_instance() {
        if !os_host::guard::contained() {
            return;
        }
        let shared = Arc::new(Shared::default());
        let frame = Frame::create(shared.clone());
        let (fault, ticks) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let timer = ComWrapper::new(FaultyTimer { fault: fault.clone(), ticks: ticks.clone() });
        let tick = || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            os_host::runloop::dispatch();
        };
        assert_eq!(unsafe { frame.get().registerTimer(timer.raw(), 1) }, kResultOk);
        tick();
        assert!(ticks.load(Relaxed) >= 1, "the timer runs");
        fault.store(true, Relaxed);
        tick();
        fault.store(false, Relaxed);
        assert_eq!(shared.guard.crashed(), Some(0xC000_0005));
        assert!(!os_host::runloop::active(), "its timer is removed");
        let before = ticks.load(Relaxed);
        tick();
        assert_eq!(ticks.load(Relaxed), before, "never called again");
    }
}
