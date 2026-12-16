// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Lemon Studio: https://github.com/ItsAlphaNeon/Lemon-Studio

//! The host side of CLAP's context-menu extension: when a plugin builds the right-click menu of one of its parameters it
//! asks the host for entries, and Lemon Studio adds "Create automation clip". A pick comes back through `perform` and is
//! handed to the app by `take_automation_requests` (parameter ids). The host never pops up menus for the plugin.
//!
// spec: plugins/plugin-parameters.md §6 (plugin knob menus); CLAP ext/context-menu.h

use std::ffi::{c_void, CStr};
use std::sync::atomic::Ordering;

use clap_sys::ext::context_menu::{
    clap_context_menu_builder, clap_context_menu_entry, clap_context_menu_target, clap_host_context_menu, CLAP_CONTEXT_MENU_ITEM_ENTRY,
    CLAP_CONTEXT_MENU_ITEM_SEPARATOR, CLAP_CONTEXT_MENU_TARGET_KIND_PARAM,
};
use clap_sys::host::clap_host;
use clap_sys::id::clap_id;

use crate::Plugin;

/// Action id of "Create automation clip".
const CREATE_AUTOMATION: clap_id = 1;
static CREATE_AUTOMATION_LABEL: &CStr = c"Create automation clip";

pub(crate) static HOST_CONTEXT_MENU: clap_host_context_menu =
    clap_host_context_menu { populate: Some(populate), perform: Some(perform), can_popup: Some(can_popup), popup: Some(popup) };

unsafe fn param_target(target: *const clap_context_menu_target) -> Option<clap_id> {
    if target.is_null() {
        return None;
    }
    let t = unsafe { *target };
    (t.kind == CLAP_CONTEXT_MENU_TARGET_KIND_PARAM).then_some(t.id)
}

unsafe extern "C" fn populate(_host: *const clap_host, target: *const clap_context_menu_target, builder: *const clap_context_menu_builder) -> bool {
    if builder.is_null() || unsafe { param_target(target) }.is_none() {
        return true;
    }
    let Some(add) = (unsafe { (*builder).add_item }) else { return false };
    let entry = clap_context_menu_entry { label: CREATE_AUTOMATION_LABEL.as_ptr(), is_enabled: true, action_id: CREATE_AUTOMATION };
    unsafe {
        add(builder, CLAP_CONTEXT_MENU_ITEM_SEPARATOR, std::ptr::null());
        add(builder, CLAP_CONTEXT_MENU_ITEM_ENTRY, &entry as *const clap_context_menu_entry as *const c_void)
    }
}

unsafe extern "C" fn perform(host: *const clap_host, target: *const clap_context_menu_target, action_id: clap_id) -> bool {
    let Some(id) = (unsafe { param_target(target) }).filter(|_| action_id == CREATE_AUTOMATION) else { return false };
    let Some(data) = (unsafe { crate::host_data(host) }) else { return false };
    if let Ok(mut q) = data.automate.lock() {
        q.push(id);
    }
    data.callback.store(true, Ordering::Release);
    unsafe { crate::attend(host) };
    true
}

unsafe extern "C" fn can_popup(_host: *const clap_host) -> bool {
    false
}

unsafe extern "C" fn popup(_host: *const clap_host, _target: *const clap_context_menu_target, _screen: i32, _x: i32, _y: i32) -> bool {
    false
}

impl Plugin {
    /// Parameter ids the plugin's menus asked to automate since the last call (main thread).
    pub(crate) fn automation_requests(&mut self) -> Vec<u32> {
        self.host_data.automate.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use clap_sys::ext::context_menu::CLAP_EXT_CONTEXT_MENU; // This code is a part of L e m o n S t u d i o.

    /// Collects the labels a builder was given.
    unsafe extern "C" fn add_item(b: *const clap_context_menu_builder, kind: u32, data: *const c_void) -> bool {
        let out = unsafe { &mut *((*b).ctx as *mut Vec<String>) };
        out.push(match kind {
            CLAP_CONTEXT_MENU_ITEM_ENTRY => unsafe { CStr::from_ptr((*(data as *const clap_context_menu_entry)).label) }.to_string_lossy().into_owned(),
            _ => "-".into(),
        });
        true
    }

}
