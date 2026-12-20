// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! A test plug-in built into the test binary: a gain effect whose edit controller is a separate class, the layout most
//! VST 3 plug-ins use (Eros Studio's own bundles are single-component). It covers what those bundles do not reach:
//! a separate controller (connection points, setComponentState, its own state), messages created by the host,
//! parameter output of the processor, restart requests, context menus and the teardown order.
// spec: plugins/vst3-hosting.md

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use vst3::Steinberg::Vst::{
    BusDirection, BusInfo, IAttributeListTrait, IAudioProcessor, IAudioProcessorTrait, IComponent, IComponentHandler, IComponentHandler3,
    IComponentHandler3Trait, IComponentHandlerTrait, IComponentTrait, IConnectionPoint, IConnectionPointTrait, IContextMenu, IContextMenuTarget,
    IContextMenuTargetTrait, IEditController, IEditControllerTrait, IHostApplication, IHostApplicationTrait, IMessage, IMessageTrait, IParamValueQueueTrait, IParameterChangesTrait, IoMode, MediaType,
    ParamID, ParameterInfo, ProcessData, ProcessSetup, RoutingInfo, SpeakerArrangement, String128, TChar,
};
use vst3::Steinberg::{
    kInvalidArgument, kNoInterface, kNotImplemented, kResultFalse, kResultOk, tresult, FIDString, FUnknown, IBStream, IBStreamTrait, IPlugView, IPluginBaseTrait,
    IPluginFactory, IPluginFactory2, IPluginFactory2Trait, IPluginFactoryTrait, PClassInfo, PClassInfo2, PFactoryInfo, TBool, TUID,
};
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface};

use crate::host::Com;

pub const COMPONENT_CID: TUID = tuid(*b"OSTestGainComp\0\x01");
pub const CONTROLLER_CID: TUID = tuid(*b"OSTestGainCtrl\0\x02");

const fn tuid(b: [u8; 16]) -> TUID {
    let mut t = [0 as c_char; 16];
    let mut i = 0;
    while i < 16 {
        t[i] = b[i] as c_char;
        i += 1;
    }
    t
}

/// Parameters: gain (-24..+24 dB), mode (three choices), peak (read only, reported by the processor), and an extra
/// one that appears after a "titles changed" restart.
pub const GAIN: u32 = 7;
pub const MODE: u32 = 8;
pub const PEAK: u32 = 9;
pub const EXTRA: u32 = 10;

/// What the test plug-in saw, shared with the test.
#[derive(Default)]
pub struct Probe {
    /// Calls in order ("comp.initialize", "ctrl.set_component_state 0.5", ...).
    pub log: Mutex<Vec<String>>,
    /// Plug-in objects alive.
    pub live: AtomicI32,
    pub latency: AtomicU32,
    /// The controller has the extra parameter.
    pub extra: AtomicBool,
    /// Gain points the processor received (offset, value), in order.
    pub gain_points: Mutex<Vec<(i32, f64)>>,
    /// The controller object, for simulating edits in its editor.
    pub controller: AtomicUsize,
    /// Each process call's context: (state, tempo, project time in quarter notes, in samples, bar start, cycle end).
    pub contexts: Mutex<Vec<(u32, f64, f64, i64, f64, f64)>>,
}

impl Probe {
    fn log(&self, s: impl Into<String>) {
        self.log.lock().unwrap().push(s.into());
    }

    pub fn logged(&self, prefix: &str) -> Vec<String> {
        self.log.lock().unwrap().iter().filter(|l| l.starts_with(prefix)).cloned().collect()
    }

    /// The controller (valid while the instance lives).
    pub fn controller(&self) -> &Controller {
        let p = self.controller.load(Ordering::Acquire);
        assert_ne!(p, 0, "no controller yet");
        // SAFETY: set when the controller was created; tests use it only while the instance holds it.
        unsafe { &*(p as *const Controller) }
    }
}

/// Counts a plug-in object as alive until it is freed.
pub struct Live(Arc<Probe>);

impl Live { // This code is a part of L e m o n S t u d i o.
    fn new(p: &Arc<Probe>) -> Live {
        p.live.fetch_add(1, Ordering::AcqRel);
        Live(p.clone())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Logs a line when its object is freed.
pub struct Freed(Arc<Probe>, &'static str);

impl Drop for Freed {
    fn drop(&mut self) {
        self.0.log(self.1);
    }
}

fn copy_c(dst: &mut [c_char], s: &str) {
    for (d, b) in dst.iter_mut().zip(s.bytes().chain(std::iter::once(0))) {
        *d = b as c_char;
    }
}

fn copy_w(dst: &mut [TChar], s: &str) {
    for (d, c) in dst.iter_mut().zip(s.encode_utf16().chain(std::iter::once(0))) {
        *d = c;
    }
}

unsafe fn read_f64(s: *mut IBStream) -> Option<f64> {
    let s = unsafe { ComRef::from_raw(s) }?;
    let mut b = [0u8; 8];
    let mut n = 0;
    (unsafe { s.read(b.as_mut_ptr() as *mut c_void, 8, &mut n) } == kResultOk && n == 8).then(|| f64::from_le_bytes(b))
}

unsafe fn write_bytes(s: *mut IBStream, b: &[u8]) -> tresult {
    let Some(s) = (unsafe { ComRef::from_raw(s) }) else { return kInvalidArgument };
    let mut n = 0;
    unsafe { s.write(b.as_ptr() as *mut c_void, b.len() as i32, &mut n) }
}

/// Hands a new object out as the interface with id `iid`, dropping our reference.
unsafe fn hand_out<C: Class + 'static>(obj: ComWrapper<C>, iid: FIDString, out: *mut *mut c_void) -> tresult {
    use vst3::com_scrape_types::{Guid, Unknown};
    let Some(unknown) = obj.to_com_ptr::<FUnknown>() else { return kNoInterface };
    match unsafe { <FUnknown as Unknown>::query_interface(unknown.as_ptr(), &*(iid as *const Guid)) } {
        Some(p) => {
            unsafe { *out = p };
            kResultOk
        }
        None => kNoInterface,
    }
}

fn cid_is(cid: FIDString, want: &TUID) -> bool {
    unsafe { *(cid as *const TUID) == *want }
}

// ---- factory ----

pub struct Factory {
    probe: Arc<Probe>,
}

impl Class for Factory {
    type Interfaces = (IPluginFactory2,);
}

impl Factory {
    /// A factory pointer as `GetPluginFactory` returns it (one reference for the caller).
    pub fn create(probe: &Arc<Probe>) -> *mut c_void {
        let f = ComWrapper::new(Factory { probe: probe.clone() });
        f.to_com_ptr::<IPluginFactory>().expect("a factory").into_raw() as *mut c_void
    }
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        let info = unsafe { &mut *info };
        copy_c(&mut info.vendor, "Test Vendor");
        kResultOk
    }

    unsafe fn countClasses(&self) -> i32 {
        2
    }

    unsafe fn getClassInfo(&self, index: i32, info: *mut PClassInfo) -> tresult {
        let info = unsafe { &mut *info };
        let (cid, cat, name) = match index {
            0 => (COMPONENT_CID, "Audio Module Class", "Test Gain"),
            1 => (CONTROLLER_CID, "Component Controller Class", "Test Gain Controller"),
            _ => return kInvalidArgument,
        };
        info.cid = cid;
        info.cardinality = 0x7FFF_FFFF;
        copy_c(&mut info.category, cat);
        copy_c(&mut info.name, name);
        kResultOk
    }

    unsafe fn createInstance(&self, cid: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        unsafe {
            *obj = std::ptr::null_mut();
            if cid_is(cid, &COMPONENT_CID) {
                return hand_out(Component::new(&self.probe), iid, obj);
            }
            if cid_is(cid, &CONTROLLER_CID) {
                let c = Controller::new(&self.probe);
                self.probe.controller.store(&*c as *const Controller as usize, Ordering::Release);
                return hand_out(c, iid, obj);
            }
        }
        kNoInterface
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: i32, info: *mut PClassInfo2) -> tresult {
        let info = unsafe { &mut *info };
        let (cid, cat, name, sub) = match index {
            0 => (COMPONENT_CID, "Audio Module Class", "Test Gain", "Fx|Dynamics"),
            1 => (CONTROLLER_CID, "Component Controller Class", "Test Gain Controller", ""),
            _ => return kInvalidArgument,
        };
        info.cid = cid;
        info.cardinality = 0x7FFF_FFFF;
        copy_c(&mut info.category, cat);
        copy_c(&mut info.name, name);
        copy_c(&mut info.subCategories, sub);
        copy_c(&mut info.version, "1.2.3");
        kResultOk
    }
}

// ---- component (processor) ----

pub struct Component {
    probe: Arc<Probe>,
    host: RefCell<Option<ComPtr<IHostApplication>>>,
    peer: RefCell<Option<ComPtr<IConnectionPoint>>>,
    /// Normalized gain: 0.5 = 0 dB, output = input * 2 * gain.
    gain: Cell<f64>,
    _live: Live,
}

impl Class for Component {
    type Interfaces = (IComponent, IAudioProcessor, IConnectionPoint);
}

impl Component {
    fn new(probe: &Arc<Probe>) -> Com<Component> {
        ComWrapper::new(Component { probe: probe.clone(), host: RefCell::new(None), peer: RefCell::new(None), gain: Cell::new(0.5), _live: Live::new(probe) })
    }

    /// Tells the controller something through a message the host creates.
    unsafe fn send(&self, id: &CStr, latency: i64) {
        let (Some(host), Some(peer)) = (self.host.borrow().clone(), self.peer.borrow().clone()) else { return };
        let mut obj: *mut c_void = std::ptr::null_mut();
        unsafe {
            let mid = IMessage::IID.as_ptr() as *mut TUID;
            if host.createInstance(mid, mid, &mut obj) != kResultOk {
                return;
            }
            let Some(msg) = ComPtr::<IMessage>::from_raw(obj as *mut IMessage) else { return };
            msg.setMessageID(id.as_ptr());
            if let Some(a) = ComRef::from_raw(msg.getAttributes()) {
                a.setInt(c"latency".as_ptr(), latency);
            }
            peer.notify(msg.as_ptr());
        }
    }
}

impl IPluginBaseTrait for Component {
    unsafe fn initialize(&self, context: *mut FUnknown) -> tresult {
        let host = unsafe { ComRef::from_raw(context) }.and_then(|u| u.cast::<IHostApplication>());
        self.probe.log(format!("comp.initialize host={}", host.is_some()));
        *self.host.borrow_mut() = host;
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        self.probe.log("comp.terminate");
        *self.host.borrow_mut() = None;
        kResultOk
    }
}

impl IComponentTrait for Component {
    unsafe fn getControllerClassId(&self, tuid: *mut TUID) -> tresult {
        unsafe { *tuid = CONTROLLER_CID };
        kResultOk
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kNotImplemented
    }

    unsafe fn getBusCount(&self, type_: MediaType, _dir: BusDirection) -> i32 {
        // One stereo audio input and output, no event buses.
        i32::from(type_ == 0)
    }

    unsafe fn getBusInfo(&self, type_: MediaType, dir: BusDirection, index: i32, info: *mut BusInfo) -> tresult {
        if type_ != 0 || index != 0 {
            return kInvalidArgument;
        }
        let info = unsafe { &mut *info };
        info.mediaType = 0;
        info.direction = dir;
        info.channelCount = 2;
        copy_w(&mut info.name, if dir == 0 { "In" } else { "Out" });
        info.busType = 0;
        info.flags = 1;
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _in_info: *mut RoutingInfo, _out_info: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(&self, type_: MediaType, dir: BusDirection, index: i32, state: TBool) -> tresult {
        self.probe.log(format!("comp.activate_bus {type_} {dir} {index} {state}"));
        kResultOk
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        self.probe.log(format!("comp.set_active {state}"));
        if state != 0 {
            unsafe { self.send(c"activated", i64::from(self.probe.latency.load(Ordering::Acquire))) };
        }
        kResultOk
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        match unsafe { read_f64(state) } {
            Some(g) => {
                self.gain.set(g);
                self.probe.log(format!("comp.set_state {g}"));
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        unsafe { write_bytes(state, &self.gain.get().to_le_bytes()) }
    }
}

impl IAudioProcessorTrait for Component {
    unsafe fn setBusArrangements(&self, inputs: *mut SpeakerArrangement, num_ins: i32, outputs: *mut SpeakerArrangement, num_outs: i32) -> tresult {
        let ok = num_ins == 1 && num_outs == 1 && unsafe { *inputs == 3 && *outputs == 3 };
        self.probe.log(format!("comp.set_bus_arrangements {ok}"));
        if ok { kResultOk } else { kResultFalse }
    }

    unsafe fn getBusArrangement(&self, _dir: BusDirection, index: i32, arr: *mut SpeakerArrangement) -> tresult {
        if index != 0 {
            return kInvalidArgument;
        }
        unsafe { *arr = 3 };
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, symbolic_sample_size: i32) -> tresult {
        if symbolic_sample_size == 0 { kResultOk } else { kResultFalse }
    }

    unsafe fn getLatencySamples(&self) -> u32 {
        self.probe.latency.load(Ordering::Acquire)
    }

    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        let s = unsafe { &*setup };
        self.probe.log(format!("comp.setup_processing {} {} {}", s.sampleRate, s.maxSamplesPerBlock, s.symbolicSampleSize));
        kResultOk
    }

    unsafe fn setProcessing(&self, state: TBool) -> tresult {
        self.probe.log(format!("comp.set_processing {state}"));
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let d = unsafe { &mut *data };
        if !d.processContext.is_null() {
            let c = unsafe { &*d.processContext };
            let e = (c.state, c.tempo, c.projectTimeMusic, c.projectTimeSamples, c.barPositionMusic, c.cycleEndMusic);
            self.probe.contexts.lock().unwrap().push(e);
        }
        let mut points: Vec<(i32, f64)> = Vec::new();
        unsafe {
            if let Some(pc) = ComRef::from_raw(d.inputParameterChanges) {
                for i in 0..pc.getParameterCount() {
                    let Some(q) = ComRef::from_raw(pc.getParameterData(i)) else { continue };
                    let id = q.getParameterId();
                    for k in 0..q.getPointCount() {
                        let (mut o, mut v) = (0, 0.0);
                        if q.getPoint(k, &mut o, &mut v) == kResultOk && id == GAIN {
                            points.push((o, v));
                        }
                    }
                }
            }
        }
        self.probe.gain_points.lock().unwrap().extend_from_slice(&points);
        let n = d.numSamples.max(0) as usize;
        let mut peak = 0f32;
        let mut g = self.gain.get();
        if n > 0 && d.numInputs == 1 && d.numOutputs == 1 {
            unsafe {
                let (ib, ob) = (&*d.inputs, &*d.outputs);
                for c in 0..2 {
                    let i = std::slice::from_raw_parts(*ib.__field0.channelBuffers32.add(c), n);
                    let o = std::slice::from_raw_parts_mut(*ob.__field0.channelBuffers32.add(c), n);
                    let (mut gc, mut p) = (self.gain.get(), 0);
                    for s in 0..n {
                        while p < points.len() && points[p].0 as usize <= s {
                            gc = points[p].1;
                            p += 1;
                        }
                        o[s] = i[s] * 2.0 * gc as f32;
                        peak = peak.max(o[s].abs());
                    }
                    g = gc;
                }
            }
        }
        if let Some(&(_, v)) = points.last() {
            g = v;
        }
        self.gain.set(g);
        if n > 0 {
            unsafe {
                if let Some(out) = ComRef::from_raw(d.outputParameterChanges) {
                    let mut index = 0;
                    if let Some(q) = ComRef::from_raw(out.addParameterData(&PEAK, &mut index)) {
                        q.addPoint(0, f64::from(peak.min(1.0)), &mut index);
                    }
                }
            }
        }
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> u32 {
        0
    }
}

impl IConnectionPointTrait for Component {
    unsafe fn connect(&self, other: *mut IConnectionPoint) -> tresult {
        self.probe.log("comp.connect");
        *self.peer.borrow_mut() = unsafe { ComRef::from_raw(other) }.map(|r| r.to_com_ptr());
        kResultOk
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        self.probe.log("comp.disconnect");
        *self.peer.borrow_mut() = None;
        kResultOk
    }

    unsafe fn notify(&self, _message: *mut IMessage) -> tresult {
        kResultOk
    }
}

// ---- edit controller ----

pub struct Controller {
    probe: Arc<Probe>,
    handler: RefCell<Option<ComPtr<IComponentHandler>>>,
    peer: RefCell<Option<ComPtr<IConnectionPoint>>>,
    /// gain, mode, peak, extra (normalized).
    values: RefCell<[f64; 4]>,
    _live: Live,
}

impl Class for Controller {
    type Interfaces = (IEditController, IConnectionPoint);
}

impl Controller {
    fn new(probe: &Arc<Probe>) -> Com<Controller> {
        ComWrapper::new(Controller {
            probe: probe.clone(),
            handler: RefCell::new(None),
            peer: RefCell::new(None),
            values: RefCell::new([0.5, 0.0, 0.0, 0.0]),
            _live: Live::new(probe),
        })
    }

    fn slot(id: u32) -> Option<usize> {
        (GAIN..=EXTRA).contains(&id).then(|| (id - GAIN) as usize)
    }

    pub fn value(&self, id: u32) -> f64 {
        Self::slot(id).map_or(-1.0, |i| self.values.borrow()[i])
    }

    /// A knob turned in the editor: begin, value, end through the component handler.
    pub fn user_edit(&self, id: u32, v: f64) {
        if let Some(i) = Self::slot(id) {
            self.values.borrow_mut()[i] = v;
        }
        let h = self.handler.borrow().clone().expect("a component handler");
        unsafe {
            h.beginEdit(id);
            h.performEdit(id, v);
            h.endEdit(id);
        }
    }

    pub fn restart(&self, flags: i32) {
        let h = self.handler.borrow().clone().expect("a component handler");
        unsafe { h.restartComponent(flags) };
    }

    /// The component handler as `IComponentHandler3` (spec §9).
    pub fn handler3(&self) -> Option<ComPtr<IComponentHandler3>> {
        self.handler.borrow().as_ref()?.cast::<IComponentHandler3>()
    }

    /// A right-click in the editor: the host's menu for parameter `id` (`None`: not on a parameter), with the
    /// plug-in's reference.
    pub fn context_menu(&self, id: Option<u32>) -> ComPtr<IContextMenu> {
        let h = self.handler3().expect("IComponentHandler3");
        let param = id.as_ref().map_or(std::ptr::null(), |i| i as *const u32);
        let menu = unsafe { h.createContextMenu(std::ptr::null_mut::<IPlugView>(), param) };
        unsafe { ComPtr::from_raw(menu) }.expect("a menu")
    }
}

// ---- the plug-in's context-menu target ----

/// What the plug-in's own menu entries call: logs each executed tag, and its freeing.
pub struct MenuTarget {
    probe: Arc<Probe>,
    _freed: Freed,
    _live: Live,
}

impl Class for MenuTarget {
    type Interfaces = (IContextMenuTarget,);
}

impl MenuTarget {
    /// A new target with the plug-in's one reference.
    pub fn create(probe: &Arc<Probe>, name: &'static str) -> ComPtr<IContextMenuTarget> {
        let t = ComWrapper::new(MenuTarget { probe: probe.clone(), _freed: Freed(probe.clone(), name), _live: Live::new(probe) });
        t.to_com_ptr::<IContextMenuTarget>().expect("a target")
    }
}

impl IContextMenuTargetTrait for MenuTarget {
    unsafe fn executeMenuItem(&self, tag: i32) -> tresult {
        self.probe.log(format!("target.execute {tag}"));
        kResultOk
    }
}

impl IPluginBaseTrait for Controller {
    unsafe fn initialize(&self, context: *mut FUnknown) -> tresult {
        self.probe.log(format!("ctrl.initialize host={}", !context.is_null()));
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        self.probe.log("ctrl.terminate");
        *self.handler.borrow_mut() = None;
        kResultOk
    }
}

impl IEditControllerTrait for Controller {
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        match unsafe { read_f64(state) } {
            Some(g) => {
                self.values.borrow_mut()[0] = g;
                self.probe.log(format!("ctrl.set_component_state {g}"));
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        // "MODE" + the mode value.
        let Some(s) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let mut b = [0u8; 12];
        let mut n = 0;
        unsafe { s.read(b.as_mut_ptr() as *mut c_void, 12, &mut n) };
        if n != 12 || &b[..4] != b"MODE" {
            return kResultFalse;
        }
        let m = f64::from_le_bytes(b[4..].try_into().unwrap());
        self.values.borrow_mut()[1] = m;
        self.probe.log(format!("ctrl.set_state {m}"));
        kResultOk
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let mut b = b"MODE".to_vec();
        b.extend_from_slice(&self.values.borrow()[1].to_le_bytes());
        unsafe { write_bytes(state, &b) }
    }

    unsafe fn getParameterCount(&self) -> i32 {
        if self.probe.extra.load(Ordering::Acquire) { 4 } else { 3 }
    }

    unsafe fn getParameterInfo(&self, index: i32, info: *mut ParameterInfo) -> tresult {
        if index < 0 || index >= unsafe { self.getParameterCount() } {
            return kInvalidArgument;
        }
        let info = unsafe { &mut *info };
        let (id, title, units, steps, default, flags) = match index {
            0 => (GAIN, "Gain", "dB", 0, 0.5, 1),
            1 => (MODE, "Mode", "", 2, 0.0, 1 | 8),
            2 => (PEAK, "Peak", "", 0, 0.0, 2),
            _ => (EXTRA, "Extra", "%", 0, 0.0, 1),
        };
        info.id = id;
        copy_w(&mut info.title, title);
        copy_w(&mut info.shortTitle, title);
        copy_w(&mut info.units, units);
        info.stepCount = steps;
        info.defaultNormalizedValue = default;
        info.unitId = 0;
        info.flags = flags;
        kResultOk
    }

    unsafe fn getParamStringByValue(&self, id: ParamID, value: f64, string: *mut String128) -> tresult {
        let s = match id {
            GAIN => format!("{:.1}", -24.0 + 48.0 * value),
            MODE => ["Soft", "Hard", "Clip"][((value * 2.0).round() as usize).min(2)].to_string(),
            _ => format!("{value:.2}"),
        };
        copy_w(unsafe { &mut *string }, &s);
        kResultOk
    }

    unsafe fn getParamValueByString(&self, _id: ParamID, _string: *mut TChar, _value: *mut f64) -> tresult {
        kNotImplemented
    }

    unsafe fn normalizedParamToPlain(&self, id: ParamID, value: f64) -> f64 {
        match id {
            GAIN => -24.0 + 48.0 * value,
            MODE => value * 2.0,
            _ => value,
        }
    }

    unsafe fn plainParamToNormalized(&self, id: ParamID, plain: f64) -> f64 {
        match id {
            GAIN => (plain + 24.0) / 48.0,
            MODE => plain / 2.0,
            _ => plain,
        }
    }

    unsafe fn getParamNormalized(&self, id: ParamID) -> f64 {
        self.value(id).max(0.0)
    }

    unsafe fn setParamNormalized(&self, id: ParamID, value: f64) -> tresult {
        match Self::slot(id) {
            Some(i) => {
                self.values.borrow_mut()[i] = value;
                kResultOk
            }
            None => kInvalidArgument,
        }
    }

    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        self.probe.log(format!("ctrl.set_component_handler {}", !handler.is_null()));
        *self.handler.borrow_mut() = unsafe { ComRef::from_raw(handler) }.map(|r| r.to_com_ptr());
        kResultOk
    }

    unsafe fn createView(&self, _name: FIDString) -> *mut IPlugView {
        std::ptr::null_mut()
    }
}

impl IConnectionPointTrait for Controller {
    unsafe fn connect(&self, other: *mut IConnectionPoint) -> tresult {
        self.probe.log("ctrl.connect");
        *self.peer.borrow_mut() = unsafe { ComRef::from_raw(other) }.map(|r| r.to_com_ptr());
        kResultOk
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        self.probe.log("ctrl.disconnect");
        *self.peer.borrow_mut() = None;
        kResultOk
    }

    unsafe fn notify(&self, message: *mut IMessage) -> tresult {
        let Some(m) = (unsafe { ComRef::from_raw(message) }) else { return kInvalidArgument };
        unsafe {
            let id = CStr::from_ptr(m.getMessageID()).to_string_lossy().into_owned();
            let mut latency = -1;
            if let Some(a) = ComRef::from_raw(m.getAttributes()) {
                a.getInt(c"latency".as_ptr(), &mut latency);
            }
            self.probe.log(format!("ctrl.notify {id} {latency}"));
        }
        kResultOk
    }
}
