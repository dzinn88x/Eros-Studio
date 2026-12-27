// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! A plugin editor whose picture and mouse handling a plugin writes itself (an [`App`]): this is the window around it
//! (nice-plug editor, the X11 / macOS window loop). The [`App`] is made when the host opens the window and gets the
//! context it writes parameter edits through.

use std::any::Any;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::NativeSize;
use nice_plug::editor::{EditorHandle, SpawnedEditor};
use nice_plug::prelude::*;
use os_ui::Canvas;

/// What the window asks of a plugin's own editor. Positions are in logical px.
pub trait App: Send + 'static {
    /// The picture's size in logical px.
    fn size(&self) -> (u32, u32);
    /// Paints the whole picture.
    fn paint(&mut self, c: &mut Canvas);
    /// Something happened in the window; true when the picture changes.
    fn event(&mut self, ev: &Event) -> bool;
    /// Time passed (and the host may have changed parameters); true when the picture changes.
    fn tick(&mut self) -> bool;
}

/// A window event, in logical px.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Down { x: f32, y: f32, right: bool, dbl: bool, shift: bool },
    Up,
    Move { x: f32, y: f32, shift: bool },
    Wheel { x: f32, y: f32, notches: f32, shift: bool },
    Leave,
}

/// Makes the [`App`] when a window opens.
pub type Make = Arc<dyn Fn(GuiContext) -> Box<dyn App> + Send + Sync>;

pub struct AppEditor {
    size: (u32, u32),
    make: Make,
    scale: Arc<AtomicU32>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    slot: os_plugkit::gui::Slot,
}

impl AppEditor {
    pub fn new(size: (u32, u32), make: Make) -> AppEditor {
        AppEditor {
            size,
            make,
            scale: Arc::new(AtomicU32::new(1f32.to_bits())),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            slot: Default::default(),
        }
    }
}

struct Pending {
    make: Make,
    context: GuiContext,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    slot: os_plugkit::gui::Slot,
}

fn open_in(parent: ParentWindowHandle, scale: f32, p: Pending) -> Result<Box<dyn Any + Send>, Box<dyn std::error::Error>> {
    Ok(match parent {
        #[cfg(target_os = "linux")]
        ParentWindowHandle::XlibWindow(window) => Box::new(gui::open(window as u32, scale, p.make, p.context, &p.slot)),
        #[cfg(target_os = "linux")]
        ParentWindowHandle::XcbWindow(window) => Box::new(gui::open(window.get(), scale, p.make, p.context, &p.slot)),
        #[cfg(target_os = "macos")]
        ParentWindowHandle::AppKitNsView(view) => {
            let view = view.as_ptr() as usize;
            let scale = os_plugkit::gui::backing_scale(view);
            Box::new(gui::open(view, scale, p.make, p.context, &p.slot))
        }
        #[allow(unreachable_patterns)]
        _ => {
            let _ = (p.context, p.make, scale);
            return Err("no editor window for this kind of parent window".into());
        }
    })
}

impl Editor for AppEditor {
    type Handle = AppHandle;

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
            make: self.make.clone(),
            context,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            slot: self.slot.clone(),
        };
        let (open, pending) = match parent {
            Some(parent) => (Some(open_in(parent, f32::from_bits(self.scale.load(Ordering::Relaxed)), pending)?), None),
            None => (None, Some(pending)),
        };
        Ok(SpawnedEditor {
            handle: AppHandle {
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
        NativeSize { width: (self.size.0 as f32 * k).round() as u32, height: (self.size.1 as f32 * k).round() as u32 }
    }
}

pub struct AppHandle {
    open: Mutex<Option<Box<dyn Any + Send>>>,
    pending: Mutex<Option<Pending>>,
    scale: Arc<AtomicU32>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    slot: os_plugkit::gui::Slot,
}

impl AppHandle {
    fn notify(&self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        os_plugkit::gui::notify(&self.slot);
    }
}

fn unsupported() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, "not supported by this editor")
}

impl EditorHandle for AppHandle {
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
    use nice_plug::context::gui::GuiContext;
    use os_plugkit::gui::{self as px, Button, Input, Window};
    use os_ui::Canvas;

    use super::{App, Event, Make};

    pub fn open(parent: px::Parent, scale: f32, make: Make, ctx: GuiContext, slot: &px::Slot) -> Option<px::EditorThread> {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let mut app = make(ctx);
        let size = app.size();
        let dev = move |v: u32| (v as f32 * scale).round() as u32;
        px::spawn(parent, (dev(size.0), dev(size.1)), slot, move |win| {
            let Ok(canvas) = Canvas::new(dev(size.0), dev(size.1), scale) else { return };
            run(win, canvas, &mut *app, scale, size);
        })
    }

    fn run(mut win: Window, mut canvas: Canvas, app: &mut dyn App, scale: f32, size: (u32, u32)) {
        let mut buf: Vec<u32> = Vec::new();
        let mut dirty = true;
        while let Some(input) = win.next() {
            let shift = win.mods().1;
            let ev = match input {
                Input::Expose => {
                    dirty = true;
                    None
                }
                Input::Tick => {
                    dirty |= app.tick();
                    None
                }
                Input::Down { x, y, btn, dbl } => Some(Event::Down { x: x / scale, y: y / scale, right: btn == Button::Right, dbl: dbl && btn == Button::Left, shift }),
                Input::Move { x, y } => Some(Event::Move { x: x / scale, y: y / scale, shift }),
                Input::Up { .. } => Some(Event::Up),
                Input::Leave => Some(Event::Leave),
                Input::Wheel { x, y, notches } => Some(Event::Wheel { x: x / scale, y: y / scale, notches, shift }),
                _ => None,
            };
            if let Some(ev) = ev {
                dirty |= app.event(&ev);
            }
            if dirty && win.idle() {
                dirty = false;
                app.paint(&mut canvas);
                let (dw, dh) = ((size.0 as f32 * scale).round() as u32, (size.1 as f32 * scale).round() as u32);
                buf.resize((dw * dh) as usize, 0);
                canvas.copy_to_xrgb(&mut buf);
                win.blit(&buf, dw, dh);
            }
        }
    }
}
