// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! A plugin editor made from a layout: every parameter as a knob (decimals) or a stepper (choices and whole numbers), in
//! cards by section (Eros Synth and Eros Bass use it). Drag a knob up or down (Shift: fine), turn the wheel over it, double-click to reset it; click a stepper to
//! go to the next choice (right click: the one before). The window is a plain painted canvas (`os_ui`), opened through
//! `os_plugkit`'s window loop on Linux and macOS; Windows hosts show the host's own parameter view.

pub mod app;

use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::NativeSize;
use nice_plug::editor::{EditorHandle, SpawnedEditor};
use nice_plug::prelude::*;
use os_theme::Color;
use os_ui::{Canvas, Font, Rect};

const BG: Color = Color::rgb(0x1c1f24);
const CARD: Color = Color::rgb(0x262a31);
const EDGE: Color = Color::rgb(0x3a4049);
const TEXT: Color = Color::rgb(0xd9dde3);
const DIM: Color = Color::rgb(0x8b929d);
const ACCENT: Color = Color::rgb(0xf0a030);
const TRACK: Color = Color::rgb(0x14161a);

/// One control: the parameter id and its label.
pub type Ctl = (&'static str, &'static str);

/// One card: (row, left edge, title, controls).
pub type Section = (usize, f32, &'static str, &'static [Ctl]);

/// What an editor shows.
pub struct Layout {
    /// The window's size in logical px.
    pub size: (u32, u32),
    /// The plugin's name, in the top left corner.
    pub title: &'static str,
    /// The top of each row of cards.
    pub rows: &'static [f32],
    pub sections: &'static [Section],
}

const CELL: f32 = 60.0;
const CARD_H: f32 = 116.0;

/// One painted control the mouse can reach.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub id: &'static str,
    pub r: Rect,
    pub stepped: bool,
}

/// What the painter needs to know of a parameter.
pub struct Shown {
    pub norm: f32,
    pub text: String,
    /// A choice or a whole number: drawn as a stepper.
    pub stepped: bool,
}

/// Paints the whole editor and returns what can be hit.
pub fn paint(c: &mut Canvas, layout: &Layout, shown: &dyn Fn(&str) -> Option<Shown>, hover: Option<&str>) -> Vec<Hit> {
    c.clear(BG);
    let title = Font::new(14).bold();
    let small = Font::new(11);
    c.text(title, 14.0, 12.0, TEXT, layout.title);
    let mut hits = Vec::new();
    for (row, left, name, ctls) in layout.sections {
        let w = ctls.len() as f32 * CELL + 20.0;
        let card = Rect::new(*left, layout.rows[*row], w, CARD_H);
        c.fill_rrect(card, 6.0, CARD);
        c.stroke_rrect(card, 6.0, 1.0, EDGE);
        c.text(small, card.x + 10.0, card.y + 6.0, DIM, name);
        for (i, (id, label)) in ctls.iter().enumerate() {
            let cell = Rect::new(card.x + 10.0 + i as f32 * CELL, card.y + 22.0, CELL, 90.0);
            let Some(s) = shown(id) else { continue };
            let lit = hover == Some(*id);
            c.text_center(small, Rect::new(cell.x, cell.y, cell.w, 14.0), if lit { TEXT } else { DIM }, label);
            if s.stepped {
                let b = Rect::new(cell.x + 4.0, cell.y + 28.0, cell.w - 8.0, 26.0);
                c.fill_rrect(b, 4.0, if lit { EDGE } else { TRACK });
                c.stroke_rrect(b, 4.0, 1.0, if lit { ACCENT } else { EDGE });
                c.text_center(small, b, ACCENT, &s.text);
                hits.push(Hit { id, r: b, stepped: true });
            } else {
                let (cx, cy, r) = (cell.cx(), cell.y + 40.0, 18.0);
                c.fill_circle(cx, cy, r, TRACK);
                // 270 degrees of travel, from the lower left round the top to the lower right.
                let start = 0.75 * std::f32::consts::PI;
                let sweep = 1.5 * std::f32::consts::PI;
                c.arc(cx, cy, r - 2.0, start, sweep, 3.0, EDGE);
                c.arc(cx, cy, r - 2.0, start, sweep * s.norm.clamp(0.0, 1.0), 3.0, ACCENT);
                let a = start + sweep * s.norm.clamp(0.0, 1.0);
                c.line(cx + a.cos() * 5.0, cy + a.sin() * 5.0, cx + a.cos() * (r - 4.0), cy + a.sin() * (r - 4.0), 2.0, TEXT);
                c.text_center(small, Rect::new(cell.x, cell.y + 62.0, cell.w, 14.0), TEXT, &s.text);
                hits.push(Hit { id, r: Rect::new(cx - r, cy - r, 2.0 * r, 2.0 * r + 16.0), stepped: false });
            }
        }
    }
    hits
}

/// A knob's new normalized value after the mouse moved `dy` px up from where the drag began (negative: down).
pub fn dragged(start: f32, dy: f32, fine: bool) -> f32 {
    (start + dy / if fine { 1200.0 } else { 150.0 }).clamp(0.0, 1.0)
}

/// A stepper's next value: `steps` is the number of steps (choices - 1), `back` goes the other way, and it wraps.
pub fn stepped(norm: f32, steps: usize, back: bool) -> f32 {
    if steps == 0 {
        return norm;
    }
    let i = (norm * steps as f32).round() as i64;
    let n = steps as i64 + 1;
    let j = (i + if back { -1 } else { 1 }).rem_euclid(n);
    j as f32 / steps as f32
}

// ---------------------------------------------------------------------------------------------------------------
// Parameters as the window sees them

/// The parameters by id, with the editor's own edit shown at once until the host hands it back.
pub struct Vals {
    ptrs: HashMap<String, ParamPtr>,
    over: HashMap<String, f32>,
}

// SAFETY: a `ParamPtr` points into the plugin's `Arc<P>`, which the editor holds as long as it lives; the
// parameters are read and written through atomics.
unsafe impl Send for Vals {}

impl Vals {
    pub fn new(params: &impl Params) -> Vals {
        Vals { ptrs: params.param_map().into_iter().map(|(id, p, _)| (id, p)).collect(), over: HashMap::new() }
    }

    /// The parameter's plain value now (the editor's own edit included).
    pub fn plain(&self, id: &str) -> Option<f32> {
        self.norm(id).and_then(|n| self.to_plain(id, n))
    }

    pub fn norm(&self, id: &str) -> Option<f32> {
        self.over.get(id).copied().or_else(|| self.ptrs.get(id).map(|p| unsafe { p.unmodulated_normalized_value() }))
    }

    /// The parameter's plain value for a normalised one, and back.
    pub fn to_plain(&self, id: &str, norm: f32) -> Option<f32> {
        // SAFETY: see `Send`.
        self.ptrs.get(id).map(|p| unsafe { p.preview_plain(norm.clamp(0.0, 1.0)) })
    }

    pub fn to_norm(&self, id: &str, plain: f32) -> Option<f32> {
        // SAFETY: see `Send`.
        self.ptrs.get(id).map(|p| unsafe { p.preview_normalized(plain) })
    }

    pub fn shown(&self, id: &str) -> Option<Shown> {
        let p = self.ptrs.get(id)?;
        let norm = self.norm(id)?;
        // SAFETY: see `Send`.
        let (text, steps) = unsafe { (p.normalized_value_to_string(norm, true), p.step_count()) };
        Some(Shown { norm, text, stepped: steps.is_some() })
    }
}

/// The mouse and keyboard logic, apart from the window.
pub struct Logic {
    pub vals: Vals,
    ctx: Option<GuiContext>,
    pub hits: Vec<Hit>,
    drag: Option<(&'static str, f32, f32)>,
    pub hover: Option<&'static str>,
}

impl Logic {
    pub fn new(params: &impl Params, ctx: Option<GuiContext>) -> Logic {
        Logic { vals: Vals::new(params), ctx, hits: Vec::new(), drag: None, hover: None }
    }

    fn at(&self, x: f32, y: f32) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.r.contains(x, y))
    }

    /// A parameter edit by the editor's own code: begin, set (normalised, 0..1) as often as needed, end.
    pub fn begin(&self, id: &str) {
        if let (Some(p), Some(c)) = (self.vals.ptrs.get(id), &self.ctx) {
            // SAFETY: the pointer is one of the plugin's own parameters.
            unsafe { c.raw_begin_set_parameter(*p) };
        }
    }

    pub fn set(&mut self, id: &str, norm: f32) {
        let norm = norm.clamp(0.0, 1.0);
        self.vals.over.insert(id.to_string(), norm);
        if let (Some(p), Some(c)) = (self.vals.ptrs.get(id), &self.ctx) {
            // SAFETY: as above.
            unsafe { c.raw_set_parameter_normalized(*p, norm) };
        }
    }

    pub fn end(&self, id: &str) {
        if let (Some(p), Some(c)) = (self.vals.ptrs.get(id), &self.ctx) {
            // SAFETY: as above.
            unsafe { c.raw_end_set_parameter(*p) };
        }
    }

    /// Begin, set and end in one: a click.
    pub fn edit(&mut self, id: &str, norm: f32) {
        self.begin(id);
        self.set(id, norm);
        self.end(id);
    }

    fn steps(&self, id: &str) -> usize {
        // SAFETY: as above.
        self.vals.ptrs.get(id).and_then(|p| unsafe { p.step_count() }).unwrap_or(0)
    }

    pub fn default_of(&self, id: &str) -> f32 {
        // SAFETY: as above.
        self.vals.ptrs.get(id).map_or(0.0, |p| unsafe { p.default_normalized_value() })
    }

    /// A button went down at (x, y); true when the picture changes.
    pub fn down(&mut self, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        let Some(h) = self.at(x, y).cloned() else { return false };
        let n = self.vals.norm(h.id).unwrap_or(0.0);
        if h.stepped {
            let steps = self.steps(h.id);
            self.edit(h.id, stepped(n, steps, right));
        } else if dbl {
            let d = self.default_of(h.id);
            self.edit(h.id, d);
        } else if !right {
            self.begin(h.id);
            self.drag = Some((h.id, y, n));
        }
        true
    }

    pub fn moved(&mut self, x: f32, y: f32, fine: bool) -> bool {
        if let Some((id, y0, n0)) = self.drag {
            self.set(id, dragged(n0, y0 - y, fine));
            return true;
        }
        let now = self.at(x, y).map(|h| h.id);
        std::mem::replace(&mut self.hover, now) != now
    }

    pub fn up(&mut self) -> bool {
        let Some((id, _, _)) = self.drag.take() else { return false };
        self.end(id);
        true
    }

    pub fn wheel(&mut self, x: f32, y: f32, notches: f32, fine: bool) -> bool {
        let Some(h) = self.at(x, y).cloned() else { return false };
        let n = self.vals.norm(h.id).unwrap_or(0.0);
        if h.stepped {
            let steps = self.steps(h.id);
            let back = notches < 0.0;
            self.edit(h.id, if (n <= 0.0 && back) || (n >= 1.0 && !back) { n } else { stepped(n, steps, back) });
        } else {
            self.edit(h.id, (n + notches * if fine { 0.002 } else { 0.02 }).clamp(0.0, 1.0));
        }
        true
    }

    /// The host handed values back: the editor's own overrides are over (the drag in progress keeps its own).
    pub fn settle(&mut self) -> bool {
        if self.drag.is_some() || self.vals.over.is_empty() {
            return false;
        }
        self.vals.over.clear();
        true
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The nice-plug editor and its window

pub struct PanelEditor<P: Params> {
    params: Arc<P>,
    layout: &'static Layout,
    scale: Arc<AtomicU32>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    slot: os_plugkit::gui::Slot,
}

impl<P: Params> PanelEditor<P> {
    pub fn new(params: Arc<P>, layout: &'static Layout) -> PanelEditor<P> {
        PanelEditor {
            params,
            layout,
            scale: Arc::new(AtomicU32::new(1f32.to_bits())),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            slot: Default::default(),
        }
    }
}

struct Pending<P: Params> {
    params: Arc<P>,
    layout: &'static Layout,
    context: GuiContext,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    slot: os_plugkit::gui::Slot,
}

fn open_in<P: Params>(parent: ParentWindowHandle, scale: f32, p: Pending<P>) -> Result<Box<dyn Any + Send>, Box<dyn std::error::Error>> {
    Ok(match parent {
        #[cfg(target_os = "linux")]
        ParentWindowHandle::XlibWindow(window) => Box::new(gui::open(window as u32, scale, p.params, p.layout, p.context, &p.slot)),
        #[cfg(target_os = "linux")]
        ParentWindowHandle::XcbWindow(window) => Box::new(gui::open(window.get(), scale, p.params, p.layout, p.context, &p.slot)),
        #[cfg(target_os = "macos")]
        ParentWindowHandle::AppKitNsView(view) => {
            let view = view.as_ptr() as usize;
            let scale = os_plugkit::gui::backing_scale(view);
            Box::new(gui::open(view, scale, p.params, p.layout, p.context, &p.slot))
        }
        #[allow(unreachable_patterns)]
        _ => {
            let _ = (p.context, p.params, p.layout, scale);
            return Err("no editor window for this kind of parent window".into());
        }
    })
}

impl<P: Params> Editor for PanelEditor<P> {
    type Handle = PanelHandle<P>;

    fn spawn(
        &self,
        parent: Option<ParentWindowHandle>,
        _wait_for_parent: bool,
        fallback_scale_factor: Option<f64>,
        context: GuiContext,
        _host: Option<nice_plug::editor::HostMethods>,
    ) -> Result<SpawnedEditor<Self::Handle>, Box<dyn std::error::Error>> {
        if let Some(s) = fallback_scale_factor {
            self.scale.store((s as f32).to_bits(), Ordering::Relaxed);
        }
        let pending = Pending {
            params: self.params.clone(),
            layout: self.layout,
            context,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            slot: self.slot.clone(),
        };
        let (open, pending) = match parent {
            Some(parent) => (Some(open_in(parent, f32::from_bits(self.scale.load(Ordering::Relaxed)), pending)?), None),
            None => (None, Some(pending)),
        };
        Ok(SpawnedEditor {
            handle: PanelHandle {
                open: Mutex::new(open),
                pending: Mutex::new(pending),
                scale: self.scale.clone(),
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                slot: self.slot.clone(),
            },
            window: (),
        })
    }

    fn size(&self) -> NativeSize<u32> {
        let k = if cfg!(target_os = "macos") { 1.0 } else { f32::from_bits(self.scale.load(Ordering::Relaxed)).max(0.5) };
        NativeSize { width: (self.layout.size.0 as f32 * k).round() as u32, height: (self.layout.size.1 as f32 * k).round() as u32 }
    }
}

pub struct PanelHandle<P: Params> {
    open: Mutex<Option<Box<dyn Any + Send>>>,
    pending: Mutex<Option<Pending<P>>>,
    scale: Arc<AtomicU32>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    slot: os_plugkit::gui::Slot,
}

impl<P: Params> PanelHandle<P> {
    fn notify(&self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        os_plugkit::gui::notify(&self.slot);
    }
}

fn unsupported() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, "not supported by this editor")
}

impl<P: Params> EditorHandle for PanelHandle<P> {
    type Window = ();
    type Error = std::io::Error;

    fn run_until_closed(_window: Self::Window) -> Result<(), Self::Error> {
        Err(unsupported())
    }

    fn set_parent(&self, parent: ParentWindowHandle, _window: &Self::Window) -> Result<(), Self::Error> {
        let Some(pending) = self.pending.lock().unwrap().take() else { return Err(unsupported()) };
        let opened = open_in(parent, f32::from_bits(self.scale.load(Ordering::Relaxed)), pending).map_err(|e| std::io::Error::other(e.to_string()))?;
        *self.open.lock().unwrap() = Some(opened);
        Ok(())
    }

    fn set_fallback_scale_factor(&self, scale_factor: f64, _window: &Self::Window) -> Result<(), Self::Error> {
        self.scale.store((scale_factor as f32).to_bits(), Ordering::Relaxed);
        Ok(())
    }

    fn show(&self, _window: &Self::Window) -> Result<(), Self::Error> {
        Ok(())
    }

    fn hide(&self, _window: &Self::Window) -> Result<(), Self::Error> {
        Ok(())
    }

    fn set_size(&self, _new_size: NativeSize<u32>, _window: &Self::Window) -> Result<(), Self::Error> {
        Err(unsupported())
    }

    fn host_main_thread_callback(&self, _window: &Self::Window) {}

    fn param_value_changed(&self, _id: &str, _normalized_value: f32) {
        self.notify();
    }

    fn param_modulation_changed(&self, _id: &str, _modulation_offset: f32) {
        self.notify();
    }

    fn state_changed(&self) {
        self.notify();
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod gui {
    use std::sync::Arc;

    use nice_plug::context::gui::GuiContext;
    use os_plugkit::gui::{self as px, Button, Input, Window};
    use os_ui::Canvas;

    use super::{paint, Layout, Logic};
    struct Ed {
        win: Window,
        canvas: Canvas,
        buf: Vec<u32>,
        scale: f32,
        logic: Logic,
        layout: &'static Layout,
        dirty: bool,
    }

    pub fn open<P: nice_plug::prelude::Params>(parent: px::Parent, scale: f32, params: Arc<P>, layout: &'static Layout, ctx: GuiContext, slot: &px::Slot) -> Option<px::EditorThread> {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let dev = move |v: u32| (v as f32 * scale).round() as u32;
        px::spawn(parent, (dev(layout.size.0), dev(layout.size.1)), slot, move |win| {
            let Ok(canvas) = Canvas::new(dev(layout.size.0), dev(layout.size.1), scale) else { return };
            let logic = Logic::new(&params, Some(ctx));
            Ed { win, canvas, buf: Vec::new(), scale, logic, layout, dirty: true }.run();
        })
    }

    impl Ed {
        fn run(mut self) {
            while let Some(input) = self.win.next() {
                let fine = self.win.mods().1;
                match input {
                    Input::Expose => self.dirty = true,
                    Input::Tick => {
                        // A value the host changed (automation, a preset) shows too.
                        self.logic.settle();
                        self.dirty = true;
                    }
                    Input::Down { x, y, btn, dbl } => {
                        let (x, y) = (x / self.scale, y / self.scale);
                        self.dirty |= self.logic.down(x, y, btn == Button::Right, dbl && btn == Button::Left);
                    }
                    Input::Move { x, y } => {
                        let (x, y) = (x / self.scale, y / self.scale);
                        self.dirty |= self.logic.moved(x, y, fine);
                    }
                    Input::Up { .. } => self.dirty |= self.logic.up(),
                    Input::Leave => {
                        if !self.logic.dragging() {
                            self.dirty |= self.logic.moved(-1.0, -1.0, false);
                        }
                    }
                    Input::Wheel { x, y, notches } => {
                        let (x, y) = (x / self.scale, y / self.scale);
                        self.dirty |= self.logic.wheel(x, y, notches, fine);
                    }
                    _ => {}
                }
                if self.dirty && self.win.idle() {
                    self.paint();
                }
            }
        }

        fn paint(&mut self) {
            self.dirty = false;
            let vals = &self.logic.vals;
            self.logic.hits = paint(&mut self.canvas, self.layout, &|id| vals.shown(id), self.logic.hover);
            let (dw, dh) = ((self.layout.size.0 as f32 * self.scale).round() as u32, (self.layout.size.1 as f32 * self.scale).round() as u32);
            self.buf.resize((dw * dh) as usize, 0);
            self.canvas.copy_to_xrgb(&mut self.buf);
            self.win.blit(&self.buf, dw, dh);
        }
    }
}

/// What is wrong with `layout` for `params`, one line each (empty: a control for every parameter and no control without
/// one, nothing overlapping, nothing outside the window). For the plugins' own tests.
pub fn layout_problems(layout: &Layout, params: &impl Params) -> Vec<String> {
    let vals = Vals::new(params);
    let mut c = Canvas::new(layout.size.0, layout.size.1, 1.0).unwrap();
    let hits = paint(&mut c, layout, &|id| vals.shown(id), None);
    let mut bad = Vec::new();
    let ids: Vec<String> = params.param_map().into_iter().map(|(id, _, _)| id).collect();
    for id in &ids {
        if !hits.iter().any(|h| h.id == id) {
            bad.push(format!("no control for {id}"));
        }
    }
    if hits.len() != ids.len() {
        bad.push(format!("{} controls for {} parameters", hits.len(), ids.len()));
    }
    let area = Rect::new(0.0, 0.0, layout.size.0 as f32, layout.size.1 as f32);
    for (i, a) in hits.iter().enumerate() {
        if a.r.intersect(&area) != a.r {
            bad.push(format!("{} is outside the window", a.id));
        }
        for b in &hits[i + 1..] {
            if !a.r.intersect(&b.r).is_empty() {
                bad.push(format!("{} and {} overlap", a.id, b.id));
            }
        }
    }
    bad
}

/// The editor painted as xRGB pixels (for a look at it by eye, and for tests).
pub fn picture(layout: &Layout, params: &impl Params) -> Vec<u32> {
    let vals = Vals::new(params);
    let mut c = Canvas::new(layout.size.0, layout.size.1, 1.0).unwrap();
    paint(&mut c, layout, &|id| vals.shown(id), None);
    let mut px = vec![0u32; (layout.size.0 * layout.size.1) as usize];
    c.copy_to_xrgb(&mut px);
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Params)]
    struct Two {
        #[id = "knob"]
        knob: FloatParam,
        #[id = "pick"]
        pick: IntParam,
    }

    impl Default for Two {
        fn default() -> Two {
            Two { knob: FloatParam::new("Knob", 0.5, FloatRange::Linear { min: 0.0, max: 1.0 }), pick: IntParam::new("Pick", 1, IntRange::Linear { min: 0, max: 3 }) }
        }
    }

    static LAYOUT: Layout = Layout { size: (200, 160), title: "TEST", rows: &[40.0], sections: &[(0, 10.0, "ONE", &[("knob", "Knob"), ("pick", "Pick")])] };

    #[test]
    fn a_layout_is_checked_against_its_parameters() {
        let p = Two::default();
        assert_eq!(layout_problems(&LAYOUT, &p), Vec::<String>::new());
        static MISSING: Layout = Layout { size: (200, 160), title: "T", rows: &[40.0], sections: &[(0, 10.0, "ONE", &[("knob", "Knob")])] };
        assert!(layout_problems(&MISSING, &p).iter().any(|l| l.contains("no control for pick")));
        static OUT: Layout = Layout { size: (60, 60), title: "T", rows: &[40.0], sections: &[(0, 10.0, "ONE", &[("knob", "Knob"), ("pick", "Pick")])] };
        assert!(layout_problems(&OUT, &p).iter().any(|l| l.contains("outside")));
    }

    #[test]
    fn the_picture_is_not_blank() {
        let px = picture(&LAYOUT, &Two::default());
        let bg = px[0];
        assert!(px.iter().filter(|p| **p != bg).count() > 1000);
    }

    #[test]
    fn a_knob_follows_the_mouse_and_a_stepper_wraps() {
        assert!((dragged(0.5, 75.0, false) - 1.0).abs() < 1e-6);
        assert!(dragged(0.5, 15.0, true) < dragged(0.5, 15.0, false));
        assert_eq!(dragged(0.1, -100.0, false), 0.0);
        assert_eq!(stepped(0.0, 4, false), 0.25);
        assert_eq!(stepped(1.0, 4, false), 0.0);
        assert_eq!(stepped(0.0, 4, true), 1.0);
        assert_eq!(stepped(0.3, 0, false), 0.3);
    }

    #[test]
    fn clicking_and_dragging_edits_the_parameters() {
        let params = Two::default();
        let mut l = Logic::new(&params, None);
        let mut c = Canvas::new(200, 160, 1.0).unwrap();
        let vals = Vals::new(&params);
        l.hits = paint(&mut c, &LAYOUT, &|id| vals.shown(id), None);
        let at = |l: &Logic, id: &str| l.hits.iter().find(|h| h.id == id).map(|h| (h.r.cx(), h.r.cy())).unwrap();
        // A stepper goes to the next choice, and back on a right click.
        let (x, y) = at(&l, "pick");
        let before = l.vals.norm("pick").unwrap();
        assert!(l.down(x, y, false, false));
        assert!(l.vals.norm("pick").unwrap() > before);
        l.down(x, y, true, false);
        assert_eq!(l.vals.norm("pick"), Some(before));
        // A knob moves up with the mouse, and a double click puts it back.
        let (x, y) = at(&l, "knob");
        let n0 = l.vals.norm("knob").unwrap();
        l.down(x, y, false, false);
        assert!(l.dragging());
        l.moved(x, y - 30.0, false);
        l.up();
        assert!(l.vals.norm("knob").unwrap() > n0);
        l.down(x, y, false, true);
        assert!((l.vals.norm("knob").unwrap() - n0).abs() < 1e-6);
        l.wheel(x, y, 2.0, false);
        assert!(l.vals.norm("knob").unwrap() > n0);
        assert!(l.settle());
    }
}
