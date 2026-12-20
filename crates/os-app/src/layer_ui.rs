// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! A layer channel's controls in its window: Random, Crossfade, In turn, the crossfade position, Set children and
//! Show children (spec: audio/note-rules.md "Layer channels"; the layout is Eros Studio's own).

use crate::app::State;
use crate::control::command::Command;
use crate::misc::M;
use os_model::ChannelKind;

/// One layer setting of rack row `row`, as one undo step.
pub fn set(s: &mut State, row: usize, m: M, v: f32) {
    crate::mixer::track_ids(s);
    let Some(ch) = s.session.project.channels.get(row).filter(|c| c.kind == ChannelKind::Layer) else { return };
    let c = Command::SetMisc { channel: ch.id.0, values: [(m.key(), v)].into() };
    let name = if m == M::LayerFade { "Layer crossfade" } else { "Layer setting" };
    // A drag or repeated clicks on the slider join one step.
    if let Err(e) = crate::control_ui::command(s, name, None, vec![c]) {
        s.message = Some(e);
    }
}

/// Set children (`set`): the layer's children become the channels selected in the rack (the layer itself left out), in
/// rack order, as one undo step. Show children: the rack selects them. The message to show, if any.
pub fn children(s: &mut State, row: usize, set: bool) -> Option<String> {
    crate::mixer::track_ids(s);
    let ch = s.session.project.channels.get(row).filter(|c| c.kind == ChannelKind::Layer)?;
    if set {
        let kids: Vec<u32> = s.rack.sel.iter().filter(|&&r| r != row).filter_map(|&r| s.session.project.channels.get(r)).map(|c| c.id.0).collect();
        if kids.is_empty() {
            return Some("Select the children in the channel rack first".into());
        }
        let n = kids.len();
        let c = Command::SetLayerChildren { channel: ch.id.0, children: kids };
        return match crate::control_ui::command(s, "Set layer children", None, vec![c]) {
            Ok(_) => Some(format!("{n} child channel(s) set")),
            Err(e) => Some(e),
        };
    }
    let rows: std::collections::BTreeSet<usize> =
        s.session.project.channels.iter().enumerate().filter(|(_, c)| ch.layer_children.contains(&c.index)).map(|(r, _)| r).collect();
    if rows.is_empty() {
        return Some("This layer has no children".into());
    }
    s.rack.sel = rows;
    None
}
