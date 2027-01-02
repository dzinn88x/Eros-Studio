# Feature status

The details behind the [Status](../README.md#status) table, area by area. Controls for anything
that is not implemented yet are greyed out in the application: hovering one says "not available yet", and
clicking it does nothing. Not everything missing has a control: many features of FL Studio are simply absent from the
menus, and a few controls look live but change nothing heard (the Release lanes of the piano roll and the graph
editor, the rack's Loop step channels / Loop all channels). The full, item-by-item roadmap lives on the
[Discord server](https://discord.gg/yC2uCuGs3M).

✅ usable · 🚧 partial · ❌ not available yet



## Browser: tempo and key badges, picture thumbnails (2026-12-22)

- Selecting a sample in the browser shows its tempo and key as badges beside the play button of the waveform panel ("128 BPM"
  or "One-Shot", "F# Minor"). They are found on a background thread (`crate::browser_detect`): an `.eaudio` file's header
  gives them, any other file is decoded and analysed with `os_dsp::analysis`; a sound under 2 s is a one-shot (no tempo).
  Results are kept in memory and in `browser-analysis.txt` in the user folder (up to 4000 files), keyed by path, length and
  modification time (not a content hash: hashing every file would cost more than it saves), so a file seen before shows
  its badges at once. Detecting a file in the `.eaudio` library also writes the result into its header.
- Selecting a PNG or JPEG shows its thumbnail, pixel size and file size in the info panel; a folder with `cover`, `folder`
  or `artwork` (PNG or JPEG) shows that picture (`crate::browser_image`: decoded on a thread, thumbnails up to 160 px, the last
  24 kept).
- `.eaudio` was already listed and drags like other samples.
- Tested: detection on a short A tone (one-shot, key A), a 120 BPM click track (tempo 120 or its half), `.eaudio` header
  reading, cache line round trips and bad lines, thumbnails of a PNG and of a file that is not a picture, folder cover
  finding; os-app browser tests; clippy clean. Not seen on screen: the badges' look, the thumbnail's place in the panel.
- Not done from the prompt: WebP, GIF and SVG pictures; "set as project cover", "use as wallpaper" and "use as pack cover"
  actions; the tabs (All, Projects, Audio, ...) and favourites for files (the browser keeps its own tabs and the plugin
  favourites); icons for formats that do not exist in this program (`.esynth`, `.ebass`, `.edrumkit`, `.evoice`, `.erythm`,
  `.emp`, `.esbundle`, `.emodule`, the Eros FX presets); a LRU texture cache beyond the thumbnails; a separate preview
  channel in the mixer beyond the existing preview track.

## Eros Sampler: `.eaudio` files (2026-12-22)

- `.eaudio` (`os_engine::eaudio`): header (name, rate, frames, the BPM and key found by `os_dsp::analysis` when
  compiled, a root note only when something knows it) + the audio. Default coding **`mdct1`, spectral compression**
  (`os_engine::spectral`, written for Eros Studio): mid/side, 2048-sample sine-window MDCT blocks, one flat quantiser
  step of 2^-13 (noise about -89 dBFS rms, whatever the sound), Rice coding in bands of 16 (empty bands cost 5 bits). It is
  lossy: the tests measure noise under 6e-5 rms and a file under a third of the raw size for a tone with a little noise;
  real music was not measured. `codec=f32le` (raw 32-bit float, exact) is still readable and writable (`Codec::Raw`).
- **No root note is invented** (the prompt's forced C5 was dropped on the owner's word). `root` is written only when known.
- **The Sampler plays the `.eaudio`.** Loading a file makes its copy at once, `<user folder>/eaudio/<name>-<hash of the
  path>.eaudio` (kept while it is not older than the file; the hash keeps two `kick.wav` apart), and plays it from memory
  (a file set to "Keep on disk" still streams from the original, as asked). The loop points and the format still come from the original
  file. The tempo and key are found afterwards on a thread and written into the copy's header without encoding the audio
  again. A file with no real path (a missing one, a `%FLStudioFactoryData%` placeholder) or whose copy cannot be made
  plays as before. Only the Sampler does this: playlist clips and the rest still read the original.
- **Inside the `.eros`:** saving an `.eros` writes the samples the channels use as `.eaudio` files in an `ERex` event
  (`EMBEDDED_AUDIO` = 208; an FLP keeps paths only). Opening takes them into `<user folder>/embedded/<hash>.eaudio` and the
  sample loader (`sample::load`, `SampleLibrary::resolve`) uses that copy for a path whose own file is not there. The
  original file wins when it exists, so a project on its own machine plays the original, not the compressed copy.
  Samples are encoded once per file and kept in memory, so a second save is quick; the first save of a project with many
  long samples takes as long as encoding them.
- Tested: os-engine (spectral round trip at a fine step > 120 dB, default step, silence/clicks/1..3000 frame sounds,
  corrupted and cut data give errors, no panics; eaudio exact raw round trip, bad headers, WAV compile); os-session: an
  `.eros` with a sample, original deleted, the copy loads through `sample::load` and `SampleLibrary`; clippy clean.
- Not done from the prompt: the sinusoidal + noise model and re-synthesis, dropping the decoded PCM from RAM (the Sampler
  decodes the `.eaudio` into memory), formant shift and math time-stretch, progress bar, the `[ .EAUDIO CORE ]` badge, export
  button, `.emodule` input. Samples that live only in a plugin's own state (not in a channel's path) are not embedded.
  The Sampler's analysis of a missing-original project was not tried in a real window; no listening test of the codec.

## Eros logo and icons (2026-12-21)

- `tools/logo/eros_icons.py` cuts the rounded tile out of `assets/icon/eros-studio-logo.png` and writes the app icon
  (`erosstudio.ico` 16-256 px, `erosstudio.png` 256 px, `erosstudio.icns` up to 1024 px) plus nightly copies, Linux
  hicolor PNGs 16-512 px, and document icons for `.eros` and `.eaudio` (`assets/icons/hicolor/*/mimetypes/`). The window,
  taskbar, exe resource and desktop entry already read those file names, so they now show the Eros logo.
- Done as committed files made by a script, not by a `build.rs` (no new build dependency; run the script when the logo changes).
- Tested: the script runs; icons checked by eye (app icon and both document icons); `cargo check -p erosstudio` builds.
- Not done: the `.car` macOS asset catalogs (need Xcode) are still the old art; the startup splash and About box still draw
  the old vector mark (`os-session/src/logo.rs`); the document icons and a MIME definition are not installed by the
  packaging yet, so `.eros` files do not get the icon in a file manager; not seen in a real window on any OS.

## Eros themes: Eros Obsidian, `.ethemes`, `.eskin` (2026-12-21)

- A new install starts in **Eros Obsidian** (dark, accents #FF2E4C / #D92682 / #7C4DFF). Also built in: Eros Midnight
  Violet and Eros Titanium (light). Lemon and Citrus stay as skins and the old themes stay listed. The surface
  Hue/Saturation/Lightness/Contrast of Obsidian were fitted numerically so the panel greys land on #1C202A / #0E1015.
- `.ethemes` (TOML, `format = 1`; `os_theme::ethemes`): the whole `.flstheme` (surface, key colours, meters, waves, clip
  note colours, grids, background, skin) in readable form. Read with a named error per bad key, unknown keys ignored,
  newer `format` refused. Settings ▸ Theme: **Export .ethemes** writes the applied theme (a loaded `.flstheme` too) to the
  themes folder; Load theme..., a file drop and the themes folder read `.ethemes`.
- `.eskin` (zip: `skin.toml` = an `.ethemes` file, `assets/` texture; `crate::eskin`): colours plus a wallpaper texture.
  Unsafe paths (`..`, absolute, drive, backslash), more than 512 entries, `skin.toml` > 256 KB, a texture > 16 MB or a
  non-image texture are refused.
- Tested: os-theme 27, os-app 1110 (incl. round trip of all 26 built-in themes, export/read-back, `.eskin` open and the
  refusals), os-session 197, watermark 4, clippy workspace clean.
- Not done: the shared `eros-ui-theme` crate and the Host Bridge (no Eros FX / instruments exist to use them), sprites /
  knob skins / fonts in a `.eskin`, async asset loading, double-click or drag from the side Browser (only Load theme...
  and drops on the window), a live-preview pane. Not tested by eye: the new theme's look, the new button's layout.

## Playlist track groups mirrored in the mixer (2026-12-21)

The playlist already had groups (Group with above track, Collapse group). Now a group track linked to a mixer track (Track mode ▸ Audio track) is that group's bus, and the mixer tracks its grouped audio tracks are linked to are its members (`group_mix.rs`). The track menu's "Route group to its mixer track" (on the group track or any member) sends every member to the bus alone and the bus to the master when it goes nowhere, as one undo step; a member that would make a loop (the mixer's own check) is left as it was and named in the message. In the mixer a bar sits under the numbers of the bus and its members, and the bus has a collapse button (▾/▸); it is the playlist's own collapse switch, so either side shows or hides the members' strips (the strips are hidden, not removed: they keep playing and keep their routing and effects).

Tested: `playlist_group_routes_through_its_mixer_bus_and_collapses` (groups found, routing, undo, loop refused, collapse from both sides, no bus), and the suites of os-app, os-session, watermark and notices, clippy. Not tested: delay compensation through a group bus with real plugins (the engine's existing compensation over routes applies, no group-specific test), by-eye layout of the bar and button, a project where the members are not next to the bus in the mixer (the bar then marks separate strips; strips are not moved), groups created by dragging tracks into a group (the playlist has no drag to group), routing that follows later link or grouping changes by itself (it is applied by the menu item, not automatically, so a late edit never changes a mixer without being asked).

## Channel Rack: pitch knob on every row (2026-12-20)

Each channel row has a pitch knob (a column of 17 px between the volume knob and the mixer box; none on automation-clip rows). It sets the channel's pitch (the same value as the plugin window's Pitch knob) over the channel's range (FL's default of ±2 st is kept, so existing projects sound the same; the Range menu sets ±12, ±24 or ±48): a drag moves it, Shift or Ctrl while dragging moves it a cent a pixel, the middle click resets it to 0, and the hint shows `Channel pitch: +3 st (+03 cents)`. The right-click menu has Reset, Up/Down one octave, Range (±12, ±24, ±48 st), the knob's Set..., Copy/Paste value and the automation items; the knob can be automated and linked to a controller (`chanpitch:<row>` in the remote settings). The range is kept in `.eros` files (`ERex` event 207, only for channels that do not have 2); an `.flp` has none. The pitch itself already reached the sample resampler, the realtime stretchers and the hosted plugins through the existing channel pitch.

Tested: `rack_pitch_knob_sets_pitch_range_and_saves` (set, text, reset, octaves inside the range, range menu, save and reopen), the rack window size test with the new column, all of os-app, os-session, os-engine, os-flp, watermark and notices, clippy. Not tested: the Shift/Ctrl cent drag and the middle click by hand, the mouse wheel on the knob (it moves 1/64 of the range per notch, not a semitone), Pitch Bend messages to VST3/CLAP slots (the plugin gets the pitch the way the plugin window's knob already gave it), by-eye layout.

## Mixer: unlimited effect slots (2026-12-20)

A mixer track has as many effect slots as it needs (the per-slot lists in the model and engine are `Vec`s of at least `os_model::SLOTS` = 10; the slot number is a `u8` in commands, automation targets and links, so 255 is the real top). The slot list shows ten at a time, with a scroll-bar (press or drag) and the mouse wheel over it; one empty slot always follows the last effect, so there is one to fill next. When a track has more slots than fit, Ctrl+wheel moves an effect (the wheel alone does that on a ten-slot track, as before). Delay compensation sums every slot; effects past the tenth are saved in an `.eros` file (`ERex` event 206 with their switch, mix, CPU switches, name and state), while an `.flp` keeps FL's ten per track (the others are left out of the `.flp`). Hosted plugin windows, edits, undo, track presets, the control plane (`add_effect`, `set_slot`, `move_effect`, `wrap_effects`) take any slot.

Tested: `mixer_slots_past_ten_scroll_and_take_effects`, `slots_past_ten_are_kept_in_eros_files_and_dropped_from_flps` (os-app), `slots_past_the_tenth_count_in_the_delay_compensation` (os-engine), and the other suites of os-app, os-session, os-engine, os-flp, os-model, notices, watermark; clippy on the workspace. Not tested: real VST3/CLAP effects in slots past the tenth, FL Studio opening an `.flp` written from such a project, the strip layouts other than the wide one (the narrow strip layouts show no slot list), by-eye GUI, the wheel's smoothness (one row per notch, no easing), and a project with hundreds of slots.

## Rebrand: names, crate, binary, headers (2026-12-20)

- The program crate is `crates/erosstudio` (binary `erosstudio`, the bridge `erosstudio-bridge32`), its icons, desktop
  entry and resource file are `erosstudio.*`; the installers, zips, registry type and CI names say Eros Studio; every
  user-visible "Lemon Studio" says "Eros Studio"; the official logo is `docs/assets/eros-studio-logo.png` (it is a
  JPEG with a .png name, as supplied) and `assets/icon/eros-studio-logo.png`, used by the README. File headers keep
  the `Copyright (C) 2026 ItsAlphaNeon` line (GPL) and say "a fork of Lemon Studio"; the README, THIRD-PARTY-NOTICES
  and the Windows version resource credit the Lemon Studio contributors.
- On purpose still named Lemon: the **Lemon design/skin** (kept as a classic look), the built-in plugins' names, ids,
  VST3 class ids and factory presets (changing them would break saved projects and presets), the `LEMON_*` build
  variables, the `os_flp::lemon` and `lemon_state` module names, and the `getlemonstudio.app` help links (the fork
  has no site of its own yet).
- Not done from the prompts: the Eros FX / Instruments suite, Eros Server / Connect / Spec / Live, `.eaudio` and the
  other formats (the theme, slots, pitch knob and track groups are in the sections above).
- Tested: `cargo check`/`clippy --workspace --all-targets` clean; os-app 1103, os-session 197, os-engine 398, os-flp 124,
  watermark, notices and packaging tests pass. Not run: a full `cargo test --workspace`, a release build, the CI
  workflows themselves.

Plugin names: every built-in "Lemon <plugin>" is now "Eros <plugin>" (display names, factory-preset folders and preset headers). The old names stay in `OLD_NAMES` (`plugins.rs`), so `.lemon`/`.eros`/`.flp` projects, presets and scripts that use them still resolve (`canonical_name`). Plugin ids (`org.lemonstudio.*`), VST3 class ids and the `LemonStudioColors` key are unchanged on purpose: they are identity bytes in saved projects. The "Lemon" skin stays as a theme. Tested: `cargo test -p os-session/os-app/os-engine/os-flp/os-model/notices/watermark`, `tools/package/test.sh`, clippy on the workspace. Not tested: full `cargo test --workspace`, loading old real-world projects by eye.

## Project files are `.eros` (2026-12-20)

- Save, Save as, Save new version, backups, templates and the Save as form write `.eros` (the container is still an
  FLP with Eros Studio's own chunks: `ERhd` first, `ERex` last; the saved-by text says "Eros Studio").
- Older `.lemon` files (chunks `LMhd`/`LMex`) and `.flp` files still open, from the Open dialog, the browser, drag and
  drop and the command line. Save on either never writes over it: it asks for a name and offers the same one with
  `.eros`; the saving writes the new chunks. Backups and templates with the old names are still found.
- The Windows file association registers `.eros` as well as `.lemon` and `.flp`.
- (2026-12-22, EROS_SAVE check) The Open dialog offers "All supported projects" (the default, `.eros` first in its label), "Eros Studio project (*.eros)",
  the old `.lemon` format and FL Studio's `.flp`. A typed name without an extension is saved as `.eros`. Tests added:
  `a_project_name_without_an_extension_gets_eros`, `an_eros_path_on_the_command_line_and_a_drop_open_the_project`.
  A drop with unsaved changes asks first (`ask_discard`, existing; not covered by a new test).
- Tested: `a_legacy_lemon_file_is_read_and_rewritten_as_eros` (os-flp), `legacy_lemon_projects_open_and_save_as_eros`
  and the renamed save tests (os-app); os-session and os-app suites pass. Not tested: the Windows registry writes
  (only their list), a double click from a file manager.

## 🚧 Step sequencing and patterns

- A layer channel's window has Random, Crossfade and In turn switches, a Fade slider (click to set the crossfade
  position; it is not draggable yet), Set children (the rack's selection) and Show children, each one undo step
  (`SetLayerChildren` in the control plane; the flags go through `set_misc` as `layer_random`, `layer_crossfade`,
  `layer_in_turn`, `layer_fade`). Tested in the interface and through the .flp writer; not heard by ear.
- Not yet: the
  Misc tab's arpeggiator, echo delay, gate, tracking and Full porta (greyed; Shift works: it delays the channel's notes by up to a
  step, set when the pattern is scheduled, so a change shows from the next pass); the graph editor's Ctrl, right
  and Alt gestures and its undo step. Filter groups exist (rack menu "Add filter group", Group selected); a new or cloned
  channel joins no group, so it is hidden while a group filter is on
- Channel rack with steps and mini piano rolls
- Swing and per-channel loops
- ADD ▸ Layer: a layer channel whose children are the channels selected in the rack; the rack's Create layer with
  selected channels does the same
- The rack's menu sets the selected channels' swing mix (0 to 100% or a typed value), turns their Truncate swing
  notes on or off (a swung note keeps its end, so it gets shorter) and gives them one colour (Color selected ▸
  All...); a channel's Cut itself gives it a cut group of its own, as the original does. One undo step each
- The mixer box's and the mute LED's right-click menus type in, copy, paste and set their value (a mixer track, on or
  off); Burn selected loops to pattern; Channel button width ▸ Custom (a typed percent); the options Auto switch
  display filter, Focus selected channel on playback, Mute removed steps (a removed step keeps its note, muted), Show
  complete piano roll preview, Show a mute button on the piano roll preview and the loop button's Always show advanced
  controls
- A channel's Receive notes from ▸ locks it to the computer keyboard or the Touch controller: their notes play it
  whichever channel is selected (a padlock on its name button; Unlock ends the lock; saved in `.lemon` projects)
- A channel's menu: Change icon... puts an icon on its name button (the same icon as its plugin window and clips, saved
  in `.lemon` projects); Show waveform preview draws a sampler or audio clip channel's sample across its name button; MIDI
  channel through (ticked by default) gives a hosted VST, VST 3 or CLAP instrument a MIDI device's notes on the MIDI
  channel they came on, and a recorded note takes that channel as its colour. The two checks are saved in `.lemon`
  projects
- A channel's Burn MIDI to ▸ Current pattern / New pattern writes the notes the channel generates from its notes in
  the current pattern: its Misc tab's arpeggiator and echo delay (worked out as the original plays them; switched off
  afterwards, since the engine does not play them yet), or the notes its CLAP or VST 3 instrument puts out (an
  arpeggiator or sequencer plugin, played the pattern offline). New pattern puts them into the next empty pattern.
  One undo step
- The rack's Restretch all (Ctrl+Alt+R) fits every stretched sample and audio clip to the project tempo at once
  (they follow the tempo by themselves too, also with tempo automation)
- The rack's knob, mixer box and LED menus: Edit automation in piano roll opens the piano roll on the channel volume
  or panning lane, the swing knob takes a song start value, and the mixer box and the LED link to a MIDI controller.
  The swing knob, the mixer box and the LED make automation clips ("Main swing", "<channel> - Target mixer track",
  "<channel> - Mute / solo"), open the event editor and take song start values, as the original's files keep them
- The mixer options' Link all parameters... links the current track's volume, pan, separation, equaliser, sends and
  slot mix levels to consecutive MIDI controllers in one go
- Options ▸ Detached takes the mixer or the channel rack out of the main window into a window of its own (to put it on
  another screen, say); unticked, it goes back where it was. Kept with the window layout, not in the project.
  A shortcut's popup or box shows in the window that has the keyboard; browser items (effects, generators, samples)
  drag from the main window onto the detached window and drop there; scroll-bar and knob drags hold the cursor in
  it; it stays above the main window on Windows, macOS and X11 (not under Wayland)
- Advanced looping (the loop button's third loop type): each row's loop box takes a loop point, Step, Beat or Bar,
  and the row loops at the end of its last used step rounded up to it
- Select unused channels and Purge unused audio clips (TOOLS menu and the rack's menu; purge asks first)
- Deleting channels or a pattern asks first, unless the box's Remember my choice was ticked or the question
  is turned off in General settings ▸ Hints and warnings ▸ Manage messages
- PATTERNS ▸ Quick render as audio clip: the current pattern rendered (as the export renders a pattern, with its
  progress panel) to a WAV in the data folder's `Rendered` folder and made a new audio clip channel named after it;
  Render and replace... also covers every clip of the pattern in the playlist with a clip of it and mutes the
  pattern clips. One undo step each. Render as audio clip... opens the Export form on the pattern first (folder,
  name, format and the other choices), then makes the channel the same way

## 🚧 Piano roll

- Not yet: in the ▸ Piano roll menu, FL's Open/Save score (.fsc), the MIDI clipboard, Insert current controller value, Turn
  into automation clip, Magic lasso, Quick-zoom 1 to 3, Time markers' time signature and key marker entries, and the
  View ▸ Grid, Content and Time submenus, Keyboard style and labels, Swap panels, Target control, Auto smoothing and
  Preview notes, Detached; note colours (the tab is greyed); toggles for slide and portamento notes (an opt-in hold
  gesture makes them); Riff machine, FL's Articulate dialog (the menu has staccato and portato presets), scripts;
  selecting by note group; a sound for the Release lane (the engine reads no release velocity)
- The ▸ button opens the Piano roll menu: File (MIDI import and export), Edit (Cut, Copy, Paste, Delete, Shift, Rotate,
  Transpose, Insert space, Delete space, Trim selection, Duplicate, Discard lengths, Mute, Unmute), Tools, Snap, Select
  (Deselect, All, Invert, Muted, Odd, Random one or more, By color, Overlapping, Stacked, Time around selection, previous and
  next time), Group, Zoom (in, out, far, on selection, fit notes), View (also the button above the vertical scroll bar, and
  Center) and Time markers (Add one, auto, two, one every 1/2/4/8 bars, Delete); Slice & insert space. Insert space moves the channel's notes from the time
  selection's start; Delete space removes the notes that start inside it, closes the gap and shortens a note running into it
- All eight tools plus Paint drum (N, the toolbar's + icon: as long as the snap, Alt half of it; a click on a note mutes or
  unmutes it, a right click deletes; Ctrl selects), with velocity and event lanes
- Quantize (FL's templates and Snap grids, sensitivity, four duration modes, levels), chop (FL's patterns, tied rows, levels, groups), glue, legato, strum,
  arpeggiate, flam, claw machine (trash, stretch, time distribution), flip, scale levels, limit (key / scale, range,
  transpose), LFO (sine, triangle or square into any event lane, Start to End ramps, a channel lane's control points)
  and randomize (a new melody from a key or scale, or random levels, each with its own seed)
- Vertical zoom and ghost channels; a double right-click on a ghost note opens its channel. Notes of one key that lie
  over each other show a stack of edges above the top one (Eros Studio's own)
- Resizable event panel: drag the splitter, double-click it to hide or show the panel (remembered)
- Pattern time markers, saved with the project
- Step edit (toolbar, OPTIONS menu, Ctrl+E): with the transport stopped, typing-keyboard and MIDI notes are
  written at the song position a chord at a time, one main-snap step long, and the position moves on a step; in
  SONG mode they go where the current pattern plays at the song position

## 🚧 Song arrangement

- Exist (checked in the code, `clip_props.rs` and its tests): per-clip pitch, pan and reverse (keys 7, 8, 9 and the Edit and
  clip menus), chop (by beat and others), merge of pattern clips, Make unique (pattern clips, audio clips), fade, tension
  and gain handle menus, track height (Alt+wheel).
- Not yet: a clip properties window, Make unique for automation clips. Consolidate and Export all playlist tracks render without
  hosted instruments and effects, so plugin channels come out silent (Consolidate still mutes the source clips)
- Playlist with pattern, audio and automation clips
- The playlist's bars, ruler and Bar snap follow the project's time signature; a time signature marker starts bars of
  its own length from where it sits
- Clips of one track that lie over each other show a stack of edges above the top one, as the piano roll's notes
  (Eros Studio's own)
- Tools as FL's: the wheel with the right button held picks the next tool (also in the piano roll); the Select tool's
  drag is a box wherever it starts (Ctrl adds, Shift toggles); a right click on empty grid clears the selection;
  Alt+click on a track's mute switch mutes its whole group, Alt+right-click solos it
- An automation clip's body lets the clips under it show through
- An audio clip's menu: Make unique (a copy of its channel) and Make unique as sample (the clip as heard, rendered to
  a new sample beside the project). A pattern clip opened from the arranger shows its first channel with notes
- Clip groups, markers and several arrangements
- Time markers with FL's actions (right-click a marker): Start, Loop, Marker loop, Marker skip and Marker pause
  play in SONG mode; exports start at the Start marker and jump at skips, and the clock's bars count from the Start
  marker. Move content left / right, Place loop
  (Shift+T), Add auto, Add one every, Add jump to next bar, time signature markers, and Delete or Change to marker
  loop in the time selection, Add two... (markers at the time selection's ends) and Add key marker (root and
  scale, saved as FL saves them). A click on a marker moves the song position there. A Stop recording marker ends
  recording in SONG mode, a Start recording marker after it resumes it. The playlist's snap has Events and Markers
  (clip edges or markers within 7 px)
- Quantize song jumps (the playlist's ▸ menu): while the song plays, a click in the ruler waits for the next beat,
  bar, or 2, 4 or 8 bars, then jumps there exactly on it
- Enable groups (toolbar, OPTIONS menu, Shift+Alt+G): turned off, grouped clips select and move one by one
- Track height, zoom and scroll saved with the project
- Audio tracks and instrument tracks, saved as FL saves them: the mixer track menu's Assign to new / Unassign from
  Audio track(s), the channel menu's Assign to new instrument track and the track menu's Track mode ▸ link a playlist
  track to a mixer track or a channel ("A" / "I" on the header, "I" on the rack's name button). An audio track's
  Track mode ▸ also has its options, as the original's: Select audio input ▸, Arm recording and Disarm recording act
  on its mixer track. Instrument track ▸ offers Use existing channel ▸ and the generators: a generator makes a new
  channel and the track its instrument track Audio clips placed or
  moved onto an audio track play through its mixer track, and recordings land on it; an instrument track takes no
  audio clips (a dropped one goes to the next free track below). The mixer's Select ▸ Channels and playlist tracks
  routed to this track also finds the linked tracks
- The clip source picker's item menu: Cut itself (the rack's, one undo step) and Edit sample..., which opens an audio
  clip's sample in Tesla on the master track
- Project picker (VIEW, Ctrl+F8 or the toolbar's project button): a menu of the patterns and channels; picking a
  pattern makes it current, picking a channel opens its window
- Song position slider in the toolbar: drag, click to step, right-click to jump, wheel; it follows playback
  (through the pattern in PAT mode)
- Auto scrolling (toolbar, OPTIONS menu): while playing, the playlist follows the playhead (the piano roll in
  pattern mode), continuously or a quarter page at a time (right-click on the button)
- Performance mode (Ctrl+P, the arranger's ▸ menu; Prepare for performance mode or TOOLS ▸ Set up for live
  performance asks first, then lays out the Marker settings' columns, 16 four bars apart by default, and a Start
  marker): a click on a clip before the Start marker launches it on its
  track, looping, from the next sync point (Shift queues, Alt at once); a right click or the track header stops it.
  Notes 0–119 on Settings ▸ MIDI's Performance mode MIDI channel launch the first 10 tracks' 12 columns (a key's
  release ends Hold & stop; notes 120–124 scroll the grid, outlined in the zone; while 127 is held, launches sync
  to the global snap). Ctrl+click on a zone clip launches a scene (a Scene stops the other tracks, a +Scene keeps them):
  its clip group's clips, else its column on its track group's tracks, else its whole column, as do notes while 125
  (Scene) or 126 (+Scene) is held (columns). A playing clip's zone clip is outlined and fills as it plays, and the
  track header can show the pass's progress (the ▸ menu's Performance clip / track progress; these checks, Ctrl+click triggers +Scene and Velocity picks
  sub-clips are saved in `.lemon` projects); the clock's bars are
  negative in the zone. Each track's Performance settings ▸ (Press, Motion, Trigger sync, Queue, Tolerant,
  Position sync) are saved as FL saves them. With Record armed, stopping the song writes what the launched tracks
  played after the Start marker as clips on their tracks (one undo step). A slot's later clips are sub-clips: the
  mouse plays them in turn, a MIDI note's velocity picks one (the ▸ menu's Velocity picks sub-clips), and Motion
  plays each slot's first clip. In Performance mode the typing keyboard launches slots as those notes do (the
  original's layout: 1–5, Q–T, A–G and Z–B are tracks 1–4, 6–0, Y–P, H–; and N–/ tracks 5–8, five columns; it
  follows the grid's scroll, and a key's release is the note's); its other note keys do nothing

## ✅ Mixing and routing

- Mixer tracks, sends, effect slots and meters
- Several tracks selected (Ctrl+click, or Ctrl+Shift+drag across strips, which adds to the selection) move their
  faders together, each by the same number of dB; Shift+wheel over a strip moves its track
- Polarity and stereo swap, main volume and main pitch
- Sidechain inputs: a project's Fruity Limiter slot listens to the track routed into its track that its sidechain
  number names (Sidechain to this track routes count), heard after that track's fader and delayed to line up
- CLAP and VST3 effects get a sidechain input too: pick it in the slot menu's Sidechain input submenu, which lists
  the tracks routed into the track. The choice is saved where FL saves it, and projects saved by FL play their
  plugins' sidechain and input choices as FL plays them
- The mixer track menu's Insert multiple... (type how many tracks to insert), Gradient color... (over the selected
  tracks) and File ▸ Render to wave file... (the Export form for the selected tracks, writing each track's output to
  its own file)
- The mixer track menu's Track routing ▸ routes or sidechains the other selected tracks into the track clicked (only,
  or besides their other routes), and an effect slot can be given a colour (Change color..., Random color), shown as a
  bar at the slot's edge and saved in `.lemon` projects, as are the names slots are given
- The mixer track menu's Group section: Separator (a gap before the strip), Create group... (names the track and puts
  separators around the selected tracks), Auto color group and Select ▸ Group; Dock to ▸ Left / Middle / Right keeps a
  strip after the master or at the right edge while the others scroll; Allow threaded processing off keeps the track
  on the rendering thread. All saved in the project as the original saves them
- Mixer track states: the track menu's File ▸ Save mixer track state keeps a track's levels, switches, equaliser and
  effects with their settings in the user folder's Mixer states; File ▸ Open mixer track state ▸ puts one on a track
  (it keeps its name and colour) and Insert from state ▸ inserts a new track from one. Eros Studio's own files
  (`.lemontrack`), not the original's
- Mixer options ▸ View ▸ Waveforms (Alt+W, also the title bar's button) draws each track's recent peaks as a scrolling
  waveform in place of its meter; Extra properties (the title bar's other button) shows or hides the polarity, swap
  and separation controls. Both saved in `.lemon` projects
- The mixer slot menu's Help opens the plugin's own help page (CLAP and VST3 plugins that name one; Eros Studio's
  own effects open the list of built-in effects), and Scaling ▸ sizes a hosted plugin's window: Main (the program's
  scale) or 100 % to 200 %, saved in `.lemon` projects
- Change icon... in the mixer track menu draws an icon under the track's name, and in the slot menu before the
  slot's name and on its plugin window; the icons move with their tracks and slots and are saved in `.lemon` projects. The slot menu's
  Link all parameters... links the effect's parameters to consecutive controllers, as its window menu's
- Containers (a first part of the original's Patcher, in Eros Studio's own form): the slot menu's Wrap in container
  moves the slot's effect into a container in the same slot, and Wrap all in container moves all of the track's
  effects into one container in that slot, in slot order. One undo step each. A container plays its effects one
  after the other, each with its own wet and dry levels (taken from the slot's mix knob and switch), and its delay
  is the sum of theirs, made up as any plugin's. The container keeps the slot's name, colour and icon. Its window
  (the slot menu's Container ▸ Edit list..., or opening the slot) lists the effects with a wet and a dry knob each
  (turned, typed in, reset, one undo step a turn; an automated level turns its knob), opens each effect's own
  plugin window, and moves, removes and adds effects (the effect list of an empty slot), one undo step each. An
  effect's window menu replaces or deletes it. Containers are saved in Lemon
  Studio's projects with their effects' settings. The effects inside are listed with their parameters in the
  browser's Effects (after their container), and their parameters' menu makes automation clips, controller links and
  event editors as a slot's effect's does; each level in the list has that menu too. A clip or link names the effect
  by its container's slot and its id in the container (at most 15 effects), so it follows the effect when the list
  is reordered, plays in playback and export, and is saved with the project. A member's window lists, steps, saves
  and loads its presets; its window edits and presets are undo steps, as a slot effect's are. Wrapping moves the
  clips, recorded pattern events and links on a wrapped effect's parameters onto its member, in the same undo step;
  the slot's own switch and mix stay the slot's (a slot whose mix a clip drives keeps it, its effect starting at wet
  100 %). A member window's menu sets the effect's own name, colour, icon and CPU switches (Auto-bypass when silent
  passes a silent effect by), one undo step each, shown in the container's window and the effect's window title and
  saved with the container. A project's Patcher slots open as containers when the patch is one plain serial chain of
  effects; other patches are kept and pass dry
- Instrument containers: the channel rack menu's Wrap in container (the original's Patcherize) moves a plugin
  channel's instrument, with its state, into a container on the channel, one undo step. The channel stays a channel
  (its name, steps, piano roll, mixer track, volume and pan); the container plays its notes through its plugins in
  order. Its window (a click on the channel's name button) lists them; Add plugin offers instruments and effects. An
  instrument starts at wet and dry 100 %, so a second one layers over the first, and an effect after them works on
  both. Members are automated, linked, typed in and undone as a slot container's are, named by the channel, listed in
  the browser's Generators after their channel, and saved in Lemon projects. Wrapping moves the instrument's clips
  and links onto its member; those on the channel's own knobs stay the channel's. Not yet: the graph editor's several
  outputs and note processors

## ✅ Plugin hosting

- CLAP, VST3 and VST2 instruments and effects, with their editors and saved state
- A plugin's right-click menu on a parameter offers "Create automation clip" (CLAP and VST3); a VST3 plugin that asks
  the host to show its menu gets one of Eros Studio's own menus, docked or detached
- The parameter menu (a parameter in the browser after "Browse parameters", TOOLS ▸ Last tweaked): create or edit
  the parameter's automation clip, link a controller, copy, paste, type in or set a value (a submenu of its steps, or
  its default and minimum to maximum), remove an initial value read from a file
- Not yet in the parameter menu: Init song with this position on a plugin parameter
- VST2 shells (one file offering several plugins); a VST2 plugin's state is saved in the layout FL Studio's projects use
- Multi-output instruments (CLAP, VST3, VST2): each extra output plays into a mixer track after the channel's own,
  picked from the plugin window menu's Outputs ▸, or all at once with Auto map outputs. Saved where FL Studio keeps
  output ports, and counted by delay compensation. Not yet: effects' extra outputs
- A plugin that crashes is stopped (its slot passes the sound through) instead of closing Eros Studio. On macOS
  and Linux this is new, and on macOS a crash in a plugin's editor still closes Eros Studio
- 32-bit VST2 plugins on Windows, through a bridge: each runs in a 32-bit helper process of its own (carried inside
  the program), with its editor, state, MIDI and automation; one that crashes goes silent and the app carries on
- Not yet: 32-bit VST3 and CLAP plugins, and Intel-only plugins on Apple silicon (they need a bridge)

## 🚧 Plugin delay compensation

- The delay a plugin reports (CLAP, VST3, VST2 and FL Studio's native plugins), as an instrument or in a mixer
  slot, is made up on every other path through the mixer, sends and a slot's dry part included, so everything
  meets in time
- An export starts late by the whole delay, so the file shows none and keeps its length; live playback skips the
  same amount, and the playhead follows what is heard
- The mixer tracks' input and output latency settings are read from projects, count as FL Studio counts them, and
  are saved back
- Automation of a mixer track or slot behind late audio waits for it, as in FL Studio
- A sidechain input waits for the slot it feeds, so it lines up with the audio there
- Mixer options ▸ Plugin delay compensation ▸ Automatic (on): unticked, plugins' delays are no longer made up, while
  the tracks' latency settings still are. Saved in `.lemon` projects
- The latency settings are edited from the input clock, the track latency combo and the strip's latency clock (right
  click): Reset, or a value typed in ms, samples or beats; the clocks turn orange when set

## ✅ Plugin management

- Plugin menus everywhere a plugin is added. F8 lists instruments and effects: an effect goes to the
  selected mixer track, an instrument to the bottom of the channel rack.
- A plugin manager in Settings with your own search folders
- A background scan at startup; each file is tried in a separate scanner process, so a broken plugin
  cannot take Eros Studio down
- Favourites and hidden plugins
- The browser's Favorites: right-click a file or a plugin ▸ Favorite; favorite rows show a star, and the Favorites
  tab lists favorite plugins, then files. A plugin's favorite is its plugin-manager star, also toggled by "Add to
  favourites" in plugin windows and mixer slots
- The browser's Plugin database: plugins by category, and by format under Installed; ADD ▸ Browse all installed
  plugins / Browse presets and the mixer's Plugin database entry open it
- Browser find (Ctrl+F): search finds files anywhere below the dropped folders and the data folder through a
  background index; Expand folders, the indexing options and Configure extra folders work, the options are kept
  between runs, and a × clears the search
- The browser's arrow keys, with the mouse over it: Up / Down select the row above / below, Right opens a folder and
  steps into it, Left closes it and goes to the parent; a sample the selection lands on plays, and Right plays it again
- One menu entry per plugin installed in several formats (VST3, CLAP, VST2: your preferred format wins)
- Presets in the plugin window's title bar: your own presets, then factory presets (compiled in for Eros Studio's
  own plugins), stepped with the arrows or the wheel; Save preset as..., Rename, Delete and Browse presets
- The mixer's slot menu lists the effect's presets and has Browse presets and Save preset as..., as its window
  menu does
- A/B compare in plugin windows and mixer slots: Copy to B, then Swap A / B swaps the two to
  compare them (one undo step; B is kept while the plugin is open, not in the project). Display preset
  name in preset selector hides or shows the preset's name in the window
- The plugin window's menu acts on its own channel (Piano roll, Delete..., Rename, color and icon..., Change color...,
  Random color) or effect slot (Replace ▸, Delete..., Rename, color and icon..., Change color..., Random color); an
  effect's window menu has no Piano roll or Channel column, as in the original
- Allow threaded processing and Auto-bypass when silent (the original's Smart disable) in a plugin's window menu and a
  mixer slot's menu: per plugin switches, one undo step each, saved in the project the way the original saves them.
  With Auto-bypass when silent on (and Audio settings ▸ CPU ▸ Auto-bypass when silent, on by default), a mixer slot
  stops running its effect once its input and output have been silent for a hold time (a second for the built-in
  effects, the whole delay line for Delay 3, four seconds for hosted plugins; never for the Peak and Formula
  Controllers) and runs it again as soon as sound reaches it; what is heard is the same. Switch auto-bypass for all
  plugins (TOOLS, the mixer's and the rack's options menus) turns it on for every plugin when one is off, and off for
  all when all are on. A plugin channel with the switch on stops running its instrument once it has had nothing to
  play (no note held or arriving, no controller message, parameter value or audio clip) and been silent for four
  seconds, and runs it again with the next one
- The plugin window's menu: Link all parameters... links every parameter of the plugin to consecutive MIDI
  controllers in one go (the MIDI learn box); Change icon... gives a channel or effect an icon, shown in its window's
  title, the playlist picker and its clips (saved in `.lemon` projects); Save channel state as... saves a channel with its plugin
  and settings into Channel presets, which Browse channel states opens in the browser, and dropping one adds the
  channel. The picker's Change icon... too
- Import of `.ospreset`, `.vstpreset` and VST2 `.fxp` / `.fxb` files (a bank goes into a folder of its own); a preset
  file dropped onto a plugin window, rack row or mixer slot loads there, and anywhere else adds its plugin

## ✅ Time-stretching

- All twelve stretch methods of sampler channels and audio clips, with the length and pitch rules
  projects expect
- Audio clips in the playlist take their length (and redraw their waveform) whenever the sampler's
  stretch settings, the channel pitch or the tempo change
- Playlist stretch mode (Shift+M)
- One open-source stretcher (Signalsmith Stretch) plays every method, so the sound differs from the
  original stretchers

## 🚧 Playback engine

- Renders whole ticks ahead of the audio device, so edits and busy moments do not leave gaps
- A plugin the interface is using is waited for briefly instead of skipped, and the interface only touches
  a plugin when it has work for it
- Cut groups, voice limits, mono and portamento glides
- Slide notes (silent; they glide the channel's sounding notes)
- Layer channels play their children
- The channel's level adjustments (volume multiplier, pan and mod X / Y offsets) and each note's own pan
  and mod X / Y reach the instrument
- Audio clips play at the sample's own level
- Audio clip fades follow the measured fade curve. Automatic crossfades (Project settings) fade overlapping
  audio clips on a track into each other and follow moves, the tempo and undo; the playlist draws each one
  as an X with a handle that bends both fades. Eros Sampler gives each clip its own fades, so two clips of
  one sample crossfade flat; another instrument on an audio clip channel shares one gain between overlapping
  clips, so their crossfade dips
- MP3 samples are placed as the original encoder output (the info frame plays as silence)
- The sampler's closing fades
- The sampler's voices change at tick starts, as the original's do: the channel's envelopes and LFOs step once per
  tick (the global LFO counts the song's ticks), and each voice's pitch, filter and gains are worked out there, the
  gains ramping over the tick by at most the original's step
- A fast resampler while playing, and the exact one for export
- Idle plugins are skipped; Stop ends every voice, also in hosted plugins
- Multi-core mixing: the mixer's tracks, the generator channels and chunks of the sampler's voices render on a
  pool of worker threads (the physical cores less one), along the routing's order, bit for bit as on one thread.
  Audio ▸ CPU's two switches, Multithreaded mixer processing and Multithreaded generator processing, turn each
  part on or off; dense projects render about 4.5 times faster on 8 cores

**CPU panel.** Shows the audio load, the voices playing (the engine's and every plugin's), memory and
dropouts: the count in a quiet colour, red for a few seconds after one cuts into sound, marked "!" once a plugin
has arrived late. Its right-click menu has refresh rates, a frames-per-second view and handle / thread / font
counts. Double-clicking it opens the plugin performance monitor: each plugin's processing time, peak, total
and voices, with sorting, find and freeze.

**Metronome.** The toolbar button, OPTIONS > Metronome or Ctrl+M: a click on every quarter note while playing,
accented as FL does (the first beat of each bar in 4/4 and 3/4), through the master track or the insert track that
Audio settings ▸ Mixer ▸ Metronome track picks (the count-in and the Tempo tapper's clicks too). Right-click the
button for five sounds and the volume (-12 to +12 dB; above 0 dB the click is soft-limited, not clipped). It is never in an export, and it is remembered between sessions. It follows the time-signature markers: the
arrangement's in SONG mode, the current pattern's in PAT mode, each marker starting a bar of its own beats.

**Tempo tapper.** VIEW > Tempo tapper, Ctrl+F5 or the kick drum button on the toolbar: click the pad (or press
a key on a MIDI keyboard, play a note on the typing keyboard, or press a Touch controller pad or key) in time. The average of the taps, in whole BPM, becomes the project tempo while Apply
tempo is on; the beat bar counts the taps in groups of four. Each tap clicks with the metronome's Tick sound,
the first of each four accented. Apply tempo is remembered between sessions. − nudge / nudge +, held while playing, run playback 2 % slower / faster
until let go (the tempo stays). Mute (silent through a count's first four taps while playing, with Apply tempo on) and now (silent for four bars) work: the engine's `set_tap_mute`; that reading of the hints is Eros Studio's, the spec gives only the hint texts. Not yet: Sync (drawn greyed out), nudging with the arrow keys.

**Closing windows.** VIEW > Close all windows (F12), Close all unfocused windows (Ctrl+F12: all but the one
in front) and Close all plugin windows (Alt+F12: channel settings and plugin editors); the browser stays.

**Arranging windows.** VIEW > Arrange windows: Realign (Shift+Ctrl+H) and Desktop (default) put the Playlist, Mixer,
Piano roll and Channel rack back as a new install has them; Desktop (alternate) floats the Playlist over the top of
the workspace with the Piano roll and Mixer side by side under it; Save custom layout keeps the current layout and
Custom brings it back. The Tablet layouts are greyed (they need the toolbar at the bottom). VIEW > Background > Set
image wallpaper... makes a PNG or JPEG picture the theme's workspace wallpaper; the HTML document and the background
colour are greyed. VIEW > Align all channel editors (Shift+F12) puts the channel window back right of the Channel
rack and cascades the docked plugin windows of rack channels from there, each title showing. HELP > Help index,
Tutorials ▸, Keyboard shortcuts, Troubleshooting and Eros Studio website open the website's pages in the web browser,
as does the toolbar's Help button; What's new and Report a bug open the GitHub releases and the bug report form, and
a built-in plugin's Help opens its page in the wiki. HELP > Diagnostics writes a plain-text report (build, system,
audio settings, plugins found, open project) to Diagnostics.txt in the user folder and opens it. HELP > About..., the
toolbar's logo and a right click on its Help button open the About page of the settings. TOOLS > Save MIDI clipboard
to browser writes the piano
roll's copied notes to a numbered MIDI file in the user folder's Clipboard files, which the browser then shows; Save
audio clipboard to browser does the same with the audio on the clipboard (what Tesla copies; Windows and macOS).
VIEW > Remote control opens the browser's Remote control section, one row per controller link.
TOOLS > Set up for live performance prepares the arranger for performance mode. TOOLS > Switch auto-bypass for all
plugins switches every plugin's Auto-bypass when silent.
TOOLS > Chord progression tool... (Eros Studio's design) asks for a progression, one chord a bar, as chord names
(C G Am F7 Dm/F) or numerals (I V vi IV, with "Am:" first for the key) and writes it into the piano roll's pattern
after its last note, as one undo step. TOOLS > Set keyboard focus of all plugins to ▸ Disabled keeps plugin editors
from taking typed keys, which then play and steer Eros Studio instead (Windows and macOS; saved in `.lemon` projects). TOOLS >
Lock all tracks to their clips locks each playlist track whose clips share one source to it, so Draw and Paint place
that source there whatever the current one is (a lock shows in the track header); Unlock all tracks from their
clips clears the locks. Both are one undo step, and the locks are saved in `.lemon` projects.
TOOLS > Set up for MIDI export asks first, then turns every sampler and instrument channel into a Eros MIDI Out
channel (MIDI channel 1, 2, 3 … in rack order, port 0, patch 1, on the master track, each with a cut group of its
own; names, places and notes kept), as one undo step that brings the channels and their instruments back.
Not yet (greyed in the menu bar): TOOLS > Control builder; VIEW > Script output.

**Window positions.** Where the windows were when Eros Studio closed comes back at the next start: the main
window (its place and size, and whether it was maximized; brought back onto a screen if its screen is gone) and the
Playlist, Mixer, Piano roll (floating, maximized or collapsed), Channel rack, Plugin performance monitor, Tempo tapper
and Touch controller. Kept with the program's settings, not the project. Which windows are open is not kept.

## 🚧 Automation

- Automation clips for channel, mixer and plugin parameters. Create automation clip selects the clip's channel and
  shows the channel rack's "Automation" group, as the original does; its undo takes the channel away again
- A clip drives every target it is linked to, including mixer slot switches and mix levels, track EQ, send
  levels, stereo separation, the channel's level adjustments, the main swing, a channel's mixer track and its switch
- The main swing moves the notes not started yet when it changes; a channel's voices go to its new mixer track from
  that tick; a channel switched off ends its sounding notes and starts no new ones until it is on again
- A pattern's control points drive mixer volumes, pans, separation, equalisers, slot switches and mix levels, the
  tempo, the main swing and plugin parameters, besides the channel's own settings, its mixer track and switch
  included (sends not yet)
- All thirteen curve shapes are walked exactly; values are taken one tick ahead and passed on only when
  they change
- A clip's range (its channel's MIN and MAX knobs, minimum above maximum turning the curve upside down) and its
  LFO (on / off, multiply or add, amount, speed, tension, skew, pulse width, and its own envelope) shape what it
  hands on, in the original's arithmetic; the clip's channel window sets them, each change an undo step, and
  projects keep every LFO field
- The event editor (Edit automation on a control's menu: channel volume and pan, the rack's swing knob, mixer box
  and LED, a mixer track's fader, pan and equaliser, the tempo, plugin parameters; not stereo separation, slot mix, sends
  or the main knobs) shows the control's events in the selected pattern as its level over time, in the setting's own unit: left
  drag draws freehand on the global snap, right drag a straight line, Paint (drawing off the snap), Erase,
  Interpolate (a drag lays the events under it on a straight line, right drag a smooth one), Select and Zoom (Z:
  a click zooms in about it, a drag on the stretch dragged over, a right click out) tools, the wheel scrolls and Ctrl+wheel zooms; its Edit menu has Cut, Copy, Paste, Select all, Select previous / next
  (Ctrl+Left / Right: the selection moves by its length), Delete, Duplicate (Ctrl+B), Insert space (Ctrl+Ins), Delete
  space (Ctrl+Del), Insert current controller value and Turn into automation clip, then Zoom in / out (PgUp / PgDn),
  Zoom on selection (Shift+5) and Relocate events (Paste makes room, Cut and Delete close the gap), and its Tools
  open the piano roll's Scale levels and LFO (Ctrl+L) dialogs on the control's events in the selection. Turn
  into automation clip moves the events into a new clip channel linked to the control, as the original does
  (the control's earlier value until the first event, then the events, a recorded ramp as one straight segment, ending
  on the last event). Each edit is an undo step
- Edit automation in a window, on the same menus, opens a second event editor window on that control, in front of
  the first, which keeps its control; a click on the one behind brings it in front, the editors share a clipboard, and
  closing one leaves the other (Eros Studio's design)
- The channel rack's knob menus: Edit automation clip... shows the clip that drives it,
  as on a plugin parameter, and Set... puts it at its default, the minimum, 25, 50 or 75% or the maximum, each listed
  with the knob's value there (one undo step). Mixer and toolbar knobs have a shorter menu without them
- The event editor's Edit menu also has Deselect and Trim selection (only the selection's events stay, moved to the
  start; one undo step), and Zoom has Zoom on all events
- The event editor's menu also has Snap (the global snap's entries), Time markers (Add one, Add two, Delete markers on
  the pattern's markers) and View ▸ Center (the play position in the middle; Eros Studio's design, like the piano
  roll's). Pattern undo steps now keep the time markers, so undoing a marker edit or Detect chords takes them back
  (it did not before); Detect chords makes no undo step when it adds nothing
- Not yet in the event editor: Auto smoothing (its behaviour is not in the specs), its File, Helpers and Target menus,
  Turn into automation clip's Sensitivity box, a detached window
- Not yet for clips: editing an automation clip's targets (ADD ▸ Automation clip makes a clip that can't be linked to
  anything), and an automation entry on stereo separation, slot mix, sends, main volume and main pitch

## 🚧 Project files

- Saves projects as `.lemon` files: Eros Studio's own format, laid out like an FLP with room for Eros Studio's own
  data (the channel, mixer track and slot icons, the slots' names and colours, Performance mode's ▸ menu checks, the
  mixer's Plugin delay compensation ▸ Automatic and View ▸ checks, plugin windows' Scaling ▸, the channels' waveform
  preview and MIDI channel through checks, the plugins' keyboard focus, the playlist tracks' locks and the channels'
  Receive notes from ▸ locks; saving to a `.flp` name leaves them out). The original is not expected to open them
- Opens `.lemon` files and `.flp` projects saved by FL Studio 10 and later, 25 and 26 included (older than 24.2:
  converted to the current layout as they open). A project opened
  from an FLP is never saved over: Save asks for a name, offering the FLP's name with `.lemon`. Backups, new versions,
  templates and zipped projects are `.lemon` too; FLP backups and templates still open. General ▸ System ▸
  Associate project files covers `.lemon` along with `.flp`. An opened FLP shows its channels' and mixer tracks' icons
  where Eros Studio has the same picture (drum, keys, microphone, wave, note, speaker, plug; the others show none);
  a `.lemon` save keeps the FLP's icon numbers and stores the icons shown beside them
- Projects saved by FL Studio 10 to 24.1 open too: they are converted to the current layout as they open (channel
  blocks, step sequencer dots as notes, playlist clip and track records, mixer places, send levels and slot
  markers, a 105-track mixer grown to 127) and are saved in that layout, as the original does with an older file.
  Fruity effects that an old project hosts through the plugin wrapper stay wrapped, and a 3x Osc saved before FL
  Studio 21 opens with its envelope and filter settings at their defaults
- Anything in a file that Eros Studio does not understand yet is kept and written back unchanged
- An opened project's samples load behind a progress panel, one file at a time or on up to 4 threads
  (General settings ▸ Advanced ▸ Threaded project sample loading)
- A save that writes a file over General settings ▸ Hints and warnings ▸ Project data size warning (100 MB
  unless changed) says how big the file is
- Data folders (Project settings): a project's own folder for its backups and copied samples, Copy used
  samples, Rename (the folder and the file), and the browser's Project data. The first save of a new project
  opens a Save as form that can make that folder (General ▸ Ask for data folder decides when; File ▸ New can
  open a New project form)
- FILE lists the ten projects last opened or saved (Alt+1 .. Alt+0), More ▸ the older ones, fifty in all
- File settings ▸ Backup: Autosave backs a changed project up at its interval into the user folder's
  `Projects/Backup` (or the data folder's `Backup`), keeping the newest Maximum (100 unless changed) per project;
  saving over a file keeps a copy of the old one there
- FILE ▸ Revert to last backup opens the project's newest backup (asking about unsaved changes first, as Open
  does); Save as template... keeps a copy in the user folder's `Templates`, and New from template ▸ starts an
  untitled project from one (or Empty); Save to new project folder... saves into a folder named after the project,
  which becomes its data folder; Delete unused files and save project (FILE and TOOLS) asks, then deletes the data
  folder's unused samples, recordings and renders and saves
- Still early: always work on copies and keep backups

## 🚧 Built-in instruments and effects

- This fork builds in Eros Sampler only. The other built-in plugins (Eros Trio, Citrus, Smith, Tesla, Eros Slicer,
  the Eros effects, Eros Drum Sampler, Eros SoundFont Player, Eros Drop and the rest) were removed: a project's
  slots that held them open as missing plugins, and the Audio editing section below no longer applies (the audio
  editor, its recording and the picker's Edit sample... say "not in this build")
- Eros Sampler, also available as a VST3 and CLAP bundle for other hosts
- The sampler plays a project's sample settings (start and length, the sample file's loop, the sample
  effects, the channel filter, declicking) and each note's own pan and filter offsets
- A file of 30 s or more loaded into a sampler channel turns its Keep on disk on (General settings ▸
  Advanced ▸ Auto keep long audio on disk)
- Keep on disk streams the sample from its file while it plays: only the first moments after each start point and a
  small buffer per voice stay in memory. It applies to uncompressed WAV and AIFF files played as they are; compressed
  files, the sample tools and effects, reverse and the Stretch / Stretch Pro methods keep the sample in memory, and
  the sampler says which ("in RAM" or "on disk"). Exports wait for the disk, so they sound exactly as from memory

## ✅ Audio editing

- Tesla, Eros Studio's audio editor and recorder (its counterpart to FL's Edison), sits in a mixer slot and is also
  a VST3 and CLAP plugin for other hosts. It records what reaches its slot (now, on input, while input is present,
  or while the song plays, for a set time or size), holds one sample with markers, regions and a loop, and edits it:
  cut, copy, paste, trim, silence, normalize, fades and declicks, reverse, channel tools, Amp, with undo
- WAV, AIFF and FLAC in; WAV out with Edison's chunks (markers, regions, loop), 24-bit too. Drag the sample or the
  selection out as a file, or send it to the playlist or the selected channel
- A project's Edison slots open as Tesla with their audio, and are saved back as Edison so the file still opens in
  FL Studio
- The toolbar's audio editor button and the mixer's Open audio editor show Tesla on the track; Open audio editor and
  record sets one up as an audio logger (records while the song plays, keeping the last 5 minutes); One-click audio
  recording and the Record button's question can record an input into the master track's Tesla; Remove all audio
  editor instances (mixer options, TOOLS) clears them after asking
- At its time limit Tesla keeps recording and holds the last minutes (a rolling log, as Edison)
- Tesla's Time stretch / pitch shift... (Alt+T, the tool grid's stretch button) changes the selection's pitch by up
  to 24 semitones either way and its length from a quarter to four times, with a preview, on Eros Studio's
  stretcher, with formant preservation (the formants kept, or moved by their own knob); the drum(loop) stretch comes
  later
- TOOLS ▸ Audio logger: on by default, it keeps the last 1 to 10 minutes of what the audio device plays (Settings ▸;
  the header shows the memory used); Dump to audio editor puts them, silence at either end left out, into a WAV in
  the Recorded folder and into the master track's Tesla
- Tesla draws panning, volume, stereo separation and all-purpose envelopes over the sample (the bottom bar's
  modes): drag, add and delete points, flip, normalize, add points at the selection or regions, cancel them all, and
  Mixdown amp envelopes (Ctrl+E) applies the first three to the audio, with undo
- Tesla's Convolution reverb... (Ctrl+R, the tool grid's reverb button) adds a reverb to the selection from a
  generated impulse (its decay set by a knob) or from what was copied, with dry and wet levels and the tail
- Tesla's Equalize... (Ctrl+Q), Blur... (Ctrl+B) and Clean up (denoise)... (Ctrl+U) work on the selection:
  Equalize draws a gain curve over the selection's spectrum, Blur smears each frequency over time by an impulse
  curve, and Clean up takes away noise matching a profile acquired from a noise-only selection (Acquire noise
  profile, Alt+U), with a declipper that redraws flattened tops; all three preview, and mix with the original
- Tesla slices: Regions > Auto-slice (dull, medium (Alt+S, the auto-slicing tool button) and sharp, with the
  transient detector Eros Slicer uses; small, medium and large grids at the sample's tempo), Detect beats (sets the
  tempo and makes a region per beat) and Zero-cross check all regions; the slices are regions, so a saved file opens
  in Eros Slicer with them
- Tesla's Send to new Eros Slicer channel (Tools > Sequencing, and the auto-slicing button's menu) puts the selection
  or the whole sample in a new Eros Slicer channel, sliced at its regions (auto-sliced when it has none); dragging
  the sample out of Tesla carries its regions too
- Tesla's Drum(loop) stretch... (Ctrl+T, the stretch button's right click) makes a loop longer or shorter by moving
  its slices (its regions, or the detected hits) apart or together, each keeping its sound; the gaps are filled with
  echo grains or a time-stretched slice, or left silent, under a tail fade
- Tesla's noise gating: Acquire noise threshold (Alt+N, from a noise-only selection, else -40 dBFS), Gate noise (the
  gate button's right click), Trim side noise (its left click) and Trim all noise & slice up (each sound left a
  region); the bottom bar's threshold button shows the threshold over the waveform
- Tesla's Clean up (Ctrl+U) has a declicker (with a sensitivity) that redraws clicks and pops, and the declipper has
  three modes (General, Digital for flat tops only, Soft) and a Safe mode; either one alone is enough to preview
- Tesla's envelope tools with a dialog, in an envelope mode: Scale levels..., Decimate points..., Filter..., Smooth
  up... and Create sequence... (steps over the selection), each with a preview
- Tesla's Regions > Detect pitch regions makes a region per held note, named after it
- Tesla's Regions > Set first downbeat starts bar 1 at the selection or cursor: the Bar : Beat : Tick ruler, grid
  slicing and Convert to score count from it
- Tesla's Tools > Convert to score and dump to piano roll puts the held notes of the selection into the selected
  channel's piano roll (current pattern), at the project's tempo
- Tesla's envelope points can be smooth (Alt+click one, or Tools > Turn all points smooth); the amp envelopes are
  heard while Tesla plays, before a mixdown; Scratch (envelope) plays the selection at the position the all-purpose
  envelope draws (bottom the start, top the end), and Edit > Paste mix (envelope) (Shift+Ctrl+V) mixes the clipboard
  in by it
- Tesla's volume envelope runs from silence to 200% (+6 dB) and its stereo separation envelope from double width at
  the bottom to mono at the top, as the original's manual gives them
- Tesla's Tools > Vocal denoise / isolator... keeps the voice (centred, harmonic, in the voice band, over the steady
  noise) and takes out the rest, or the other way round, by one MIX knob; Deverb... takes the late reverb out of the
  selection (General or Vocal) at a reverb time it measures there; both preview, with undo
- Tesla's Edit > Undo mix (envelope) ▸ mixes an earlier state of the sample back in by the all-purpose envelope (the
  top undoes, the bottom keeps the change)
- Not yet: Edit > Undo mix (spectral)

## ✅ Exporting audio

- FILE ▸ Export audio (Ctrl+R) and Export MP3 (Shift+Ctrl+R) open the Export form: a name and folder, then the song
  or the current pattern, the whole of it or the time selection, and the tail cut, rung out or wrapped to the start
- Several formats at once: WAV (16 or 24-bit, 32-bit float), FLAC (16 or 24-bit, levels 0-8), MP3 and OGG Vorbis
  (64-320 kbps)
- Sample rate (the device's, or 44.1-192 kHz by resampling the mix), stereo or mono (merged, left, right),
  interpolation from 2-point linear to 512-point sinc (for the engine's own voices and the converter after the mix; Lemon
  Sampler channels keep their own), triangular dither on integer formats, plugins' HQ mode
- Split mixer tracks into a stems folder (WAV and FLAC), with or without the master; insert and master effects can be
  left out
- WAV files can carry markers, loop points, note markers and the tempo (`cue `, `smpl`, `acid` chunks)
- The choices are remembered; the folder can open when the export is done
- Not on purpose: FL's online and sharing exports

## ✅ MIDI files

- FILE ▸ Import ▸ MIDI file... (or a .mid dropped on the window): the Import MIDI data form picks the tracks, the
  MIDI channels, the instrument (Eros Trio, Citrus, Eros Sampler or Eros SoundFont Player) and the options; a new
  project, or the file added to this one as one undo step. A channel per track (or per MIDI channel) with its notes,
  volume, pan and pitch bends, the tempo changes, time signatures and markers, in a channel group named after the file
- With Eros SoundFont Player, Accept asks for a SoundFont and every new channel plays it, at its track's General MIDI
  program and bank (MIDI channel 10 at the drum kit), or the nearest preset the font has. One preset per channel: a
  program change later in the track is not followed
- The modifier held while choosing the file picks whether the form shows (General ▸ Input ▸ Manage shortcuts, MIDI
  import window)
- FILE ▸ Export MIDI... (Shift+Ctrl+M): the current pattern, or the song's pattern clips, with a track per channel
- Eros MIDI Out (ADD ▸ MIDI Out, and a project's MIDI Out channels): a channel's notes go to the MIDI output devices
  whose Port (Settings ▸ MIDI) is the channel's port, on its MIDI channel, while Enable MIDI output is on; starting
  playback sends its pan, volume, pitch-bend range, bank and program, as its On reset settings say. Its window sets
  the channel, port, patch (with the General MIDI names), bank and its two checks; the file's MIDI Out state is kept
  byte for byte. Not yet: its knob pages and controllers, Map note color to MIDI channel, fine pitch as pitch bend,
  and recording what it sends into an exported MIDI file
- The piano roll's Tools menu: Import MIDI file... into its channel (replacing or blending), Export as MIDI file...
- Not yet: FL's FLEX mapping of the mod wheel and sustain pedal

## 🚧 Note input

- Mouse, computer keyboard and MIDI controllers; notes play the selected channel
- Touch controller (VIEW, Alt+F7 or the toolbar's touch button): 4 x 4 pads or a two-octave keyboard, played
  with the mouse, with octave steps
- Note recording (the toolbar's Record button): armed and playing, notes from the typing keyboard, MIDI or the Touch
  controller go into the current pattern, quantized to the main snap; a take replaces the notes that start inside it
  and is one undo step; in SONG mode a clip of the pattern is placed where none plays, and made longer when the
  take runs past it. A click or R (typing keyboard off) asks what to record (notes and automation, notes, automation,
  or audio into the playlist or the audio editor); armed, the whole button fills red. Right-click for the options
- Time selection loop: a piano roll (PAT) or playlist (SONG) time selection loops playback; armed with Loop record
  off it punches in and out (plays it once and stops back at its start)
- Score logger (TOOLS): every note played is kept for 30 minutes; Dump score log writes the last 2 to 30 minutes into
  the pattern at their real timing (Merge / Replace when it has notes); Clear log
- Automation recording: moves of a channel's volume and pan, a mixer track's fader, pan, stereo separation, equaliser
  and slot mix knobs, the tempo and any plugin parameter (in its own window) become the current pattern's control
  points while recording, each in its setting's own unit, as in the original
- Record options (toolbar, OPTIONS, Ctrl+I / Ctrl+P / Ctrl+B): Start on input (Play waits for the first note, which
  is recorded at the start), Recording precount (1 or 2 bars of metronome count-in, "REC IN n" on the clock; also
  set from the metronome's right-click menu) and Blend (a take keeps the notes it overlaps)
- Loop record (toolbar, OPTIONS): off, recording runs on past the pattern's or song's end and the pattern grows;
  on, playback loops and each pass is a take (one undo step) that replaces what the pass before recorded
- One-click audio recording (the toolbar's microphone, TOOLS): pick an input (an ASIO driver's inputs, else the
  system's input devices), the song plays with Record armed and precount, and on stop the take becomes a 32-bit WAV
  in the data folder's `Recorded` folder plus a new audio clip channel and clip where playback started; or, picked
  through Into the audio editor, the take goes into Tesla on the master track instead (see Audio editing)
- TOOLS ▸ Cancel recording: while recording, playback stops and the takes of that playback are undone (Redo brings
  them back)
- Recording into mixer tracks: arm tracks with their disk-record button or the track menu's Arm selected track(s)
  (arming turns Audio on in Record's filter); with Record armed, every armed track records while the song plays,
  taken at its record source (the input alone, with the mixer input, after the effects, after the EQ, after the
  fader). On stop each take is a WAV in the `Recorded` folder named after the track and, with the mixer menu's Disk
  recording ▸ Auto-create audio clips on, an audio clip channel on that track with its clip where the take started,
  the input's delay taken out (one undo step)
- Input monitoring: a track's input plays through it while armed, or always, per its Monitor external input setting

## 🚧 Undo

- One history for the whole project, with redo: Ctrl+Z, Ctrl+Alt+Z and the EDIT menu, which names the step
- Covers the piano roll, the playlist, step-sequencer edits and knob turns (channel, main, mixer panning and
  stereo separation, effect mix, send levels, swing), sample loads, the project's initial values, PATTERNS ▸ Split
  by channel and ADD's audio and automation clip channels
- The mixer: faders (a drag is one step, a typed value too), polarity and swap buttons, the equaliser graph,
  routing, colours, names, resets, effect slots (adding, removing, moving, naming, their lights, sidechain inputs),
  audio inputs and outputs, record source, monitoring, latency settings, and adding, moving, deleting and trimming
  tracks. A track's mute and solo make no step, as in FL Studio
- The channel rack: generators added, at the bottom or inserted higher up (the plugin picker, F8, ADD, Insert, a
  browser drop; undone, the instance is kept and comes back with a redo), Replace (with the old instrument's state),
  colours, names, cloning, moving, sorting, deleting (with notes, clips and the instruments'
  state), mixer track assignments, groups and Burn loops, and the PATTERNS menu's colours, names, inserting, cloning,
  moving and deleting
- FILE ▸ Import ▸ MIDI file into the open project
- The tempo (the toolbar's box; the tempo tapper's taps, one step per count), Settings ▸ Project's timebase (its
  ticks come back exactly), time signature, panning law, Play truncated notes in clips and Automatic crossfades, and Settings ▸ Info's boxes
- Plugin parameters Eros Studio sets ("Plugin parameter": Type in value, Set..., Paste value), and those changed in a
  plugin's own window: one step per gesture (mouse down to up on its knob), or per run of values from a plugin that
  sends them without one; mixer faders and parameters follow "Undo knob tweaks"
- Presets loaded into a plugin ("Plugin preset": its window's Presets box, ◀ ▶ and window menu, Import preset..., a
  preset file dropped on the window, its channel or its slot), one step each, by the owner's id so it follows moves:
  the undo brings back the plugin's state, the preset its window showed and the name the load gave its channel or
  slot; the redo the state as the undo found it. A preset that goes into an instance made for it is part of that
  step. Eros Studio's choice; the original's behaviour was not looked at
- Changes made through the control plane (see Scripting and assistants), named after the client that made them
- The browser's Current project ▸ History lists the steps from "Last reset"; undone steps are grey, and a click
  on one goes back or forward to it
- General settings ▸ Undo history: Maximum undo levels, Undo knob tweaks, Alternate undo mode, and showing the
  history in the browser, newest first if wanted
- Not yet: "Put undone recordings in the recycle bin", which waits for recording. A plugin's own undo inside its
  window is the plugin's, apart from the app's history; a state a plugin changes by itself without parameter edits
  (its own preset browser) makes no step, as the host is not told

## 🚧 Scripting and assistants

- The control plane ([control-plane.md](control-plane.md)): `--control <socket>` beside the window, `--serve` without
  one; JSON-RPC 2.0 over a Unix socket or a local port
- Reads the project (channels, mixer, patterns, notes, playlist, plugin parameters) with stable ids, and changes it
  with commands: one undo step per request, applied whole or not at all
- Read-only, propose-only (the user applies or discards each proposal) and edit levels; saving to a file asks the
  user while there is a window
- Events for every change, including edits in the interface
- Not yet: live commands to the playing engine, a native project format, rendering through it

## 🚧 Audio drivers

- WASAPI on Windows, in shared mode (with the shorter periods a device offers there, where Windows says) or
  exclusive mode (Settings > Audio ▸ Mode: Eros Studio alone on the device, at its own rate and down to its smallest
  period); a device that refuses exclusive mode plays in shared mode, and the page says why
- ASIO® on Windows: the installed drivers are in Settings > Audio's Output device list; every track has an output menu
  with the pairs of the driver's first 16 outputs, the master plays on the pair chosen for it, and Show ASIO panel opens
  the driver's own settings
- On Linux: the sound server (PulseAudio, or PipeWire through pipewire-pulse), ALSA directly, or JACK (Settings > Audio
  ▸ Mode ▸ JACK: a JACK client at the server's rate and buffer length, its ports connected to the system's; with no
  JACK server running it plays as in shared mode; one stereo pair, not yet tried against a running server)
- Core Audio on macOS
- Output device, sample rate and buffer length in Settings > Audio
- Auto close (Settings > Audio): the output closes while another program is in front, and a playing song pauses
  until Eros Studio is back in front
- A device that fails (unplugged, or a driver asking to be reset) is opened again; an ASIO driver that does not
  open gives way to the default device
- An ASIO driver's first 8 inputs open with its outputs (full duplex) for audio recording

<img alt="ASIO Compatible logo" src="../crates/os-app/asiosdk/logo/ASIO-compatible-logo-Steinberg-TM-BW.png" width="96">

ASIO is a registered trademark of Steinberg Media Technologies GmbH.

## 🚧 Platforms

- Windows 10 / 11
- Linux: X11, and Wayland through XWayland (see [Troubleshooting](https://getlemonstudio.app/wiki/reference/troubleshooting/))
- macOS 11 or newer, supported at the same level as Linux (see [Troubleshooting](https://getlemonstudio.app/wiki/reference/troubleshooting/))

## 🚧 Look and themes

- Two skins, picked in Settings ▸ Theme: Lemon (lemon on neutral greys, rounded-square controls) and Citrus (the
  look formerly called Classic)
- 25 built-in themes, your own themes and `.flstheme` files colour either skin; Settings ▸ Theme ▸ Adjustments edits
  the applied theme live with five knobs and eight colour circles, each with a colour picker
- A theme file's workspace picture (PNG or JPEG, on either design) and its playlist and piano roll grid line
  strength; not yet the HTML background, the event editor grid and the Option colour
- Eros Studio's own plugin editors are drawn in the Lemon design only, whatever design the app shows
- Smooth scrolling: the wheel and the scroll bars' arrows ease the editors' views (General settings ▸ Display ▸
  Smoothing, and Animation refresh rate for how often animations redraw)

## 🚧 Settings

- Every page is there: MIDI, Audio, Recording, General, File, Plugins, Theme, Project and Info. About 14 controls are
  still greyed (Mix in buffer switch, Triple buffer, Priority, Safe overloads, Playback tracking, Language, External
  tools, Troubleshooting and others), and 11 are only kept for now, with nothing reading them (Resampling quality, Align
  tick lengths and others); the program's choices are kept in `settings.txt` in the user folder
- General ▸ Input ▸ Manage shortcuts: the F8 keys (browser, plugin picker, plugin database) and the audio clip
  double-click can be swapped
- File ▸ Browser extra search folders: the folders added to the browser, renamed or replaced from here
- General ▸ Display ▸ High visibility: a white record dot, brighter channel names and light scroll bar thumbs
- General ▸ Display ▸ Toolbars scaling: the main window's top band at its own size; panels that don't fit
  leave an arrow
- General ▸ System ▸ Associate project files (Windows): `.lemon` and `.flp` files open with Eros Studio, for your user
  only, and unticking puts the previous program back
- Recording, Eros Studio's own page (the original has none): the recording filter, the Record button's options and
  quantize, Start on input and its checks, Loop record, Blend, Count-in and its length, Auto-create audio clips and
  the External input question's answer, each the same setting as the menu or button it is also set from, and where
  recordings go

## Plugin framework: nice-plug

Eros Sampler (the only bundled plugin) is built with nice-plug 0.4 instead of nih-plug. Differences that matter:
`initialize` is `activate`, the editor implements the new `Editor`/`EditorHandle` traits, and nice-plug does not
reactivate a plugin after a state load, so the host (`os-clap`) does it for the plugins it links. The Windows and macOS
editor paths were adapted by analogy and are not compile-checked here (Linux only: tests, clippy).

## VST3 hosting: the `vst3` crate

`os-vst3` uses the `vst3` crate (Rust bindings generated from the VST 3 headers, MIT or Apache-2.0) instead of the
GPL-3.0 `vst3-sys` git fork. Host objects are `vst3::Class` types in `ComWrapper`s; the test plug-in (`mock.rs`) is
written the same way. With nih-plug gone too, `Cargo.lock` has no git sources. Tested on Linux: `cargo test -p
os-vst3` (37 tests, including the built Eros Sampler bundle) and the whole workspace. Not tested: Windows and macOS
code paths, and third-party VST3 plug-ins (none are installed here). Three tests that needed the removed Parametric EQ
were deleted. CLAP hosting (`os-clap`) is still on its own CLAP bindings.

## Eros Studio: editor, name, tempo and key

- **The sampler's editor opens on Linux.** nice-plug's CLAP wrapper spawns the editor with no parent window (`create`) and
  parents it later (`set_parent`); the sampler refused a spawn without a parent, so `create` failed and no window
  opened. It now opens in `set_parent` (and takes the host's scale from `set_scale`). Test:
  `os-clap::lemon_sampler_editor_opens_on_x11` (needs a display: `xvfb-run cargo test -p os-clap`; it skips without one).
  Not tested by eye: how the window looks and reacts; only that it opens inside the host's window under Xvfb.
- **Name.** The program is "Eros Studio" and the sampler "Eros Sampler" everywhere the user reads it (window title,
  menus, messages, plugin name, bundle `Eros Sampler.clap/.vst3`). Unchanged on purpose: plugin ids (CLAP id, VST3
  class id), the user's folders, file types, copyright lines. A project, preset folder or script that says "Lemon
  Sampler" still finds the plugin (`plugins::OLD_NAMES`, `canonical_name`); `bundle-plugins` removes an old
  "Eros Sampler" bundle.
- **Tempo and key of a loaded sample** (`os-dsp::analysis`, `lemon-sampler::analysis`): found on a thread of their own
  after each load (`Shared::set_file`), kept by file path. Tempo: the beat finder (60..200 BPM) folded into 60..180;
  key: a chromagram against the Krumhansl-Schmuckler major and minor profiles. The sampler's window is titled
  `Eros Sampler — Guitar_Loop.wav (124.0 BPM · F# Minor)`, `(Analyzing…)` meanwhile, while the channel still has its
  default name. Tested on synthetic sounds only (scales, hits); not measured against real music, so a wrong answer
  on a real loop is possible.
- **PITCH knob menu:** *Apply to Piano Roll Scale* (the host sets Scale highlighting to Major or Minor Natural at that
  tonic; host link `ScaleToRoll`), *Fit Sample Pitch to Project Scale* (the fewest semitones, −6..+6, counting the
  relative key; the host keeps the roll's scale in `os_hostlink::project_scale`, read by the built-in plugin; only a
  Major or Minor Natural scale counts).
- **TIME knob menu:** *Detect Tempo*, *Sync Sample to Project BPM* (TIME = the sample's beats, from its detected tempo,
  at the project tempo; Resample becomes Auto), *Set Project Tempo to Sample* (host link `SetTempo`, one undo step),
  *Fit to Bars ▸ 1, 2, 4, 8, 16*.
- Windows host: the two new link messages are handled in `win32.rs` by analogy; not compiled here.
- `os-dsp`'s stretcher is the user's `astretch` (a git dependency, rev 4a778b3) with a `SendStretch` wrapper; so
  `Cargo.lock` has one git source again.

## Crash containment without C: step 1 (os-pluginipc)
Design in `docs/crash-guard-design.md` (option A, helper process per plugin; the Windows `guard.c` stays). Step 1 is the
transport only: `crates/os-pluginipc` (Unix): `Shm` (memfd / shm_open), `Bell` (socket-pair doorbell that reports a
dead peer), `Audio` (one block through shared memory, one wake-up each way, timeout), `msg` (control messages, bounded
and validated). Tested: 8 unit tests, including a forked helper that dies of SIGSEGV mid-block (the host gets
`Gone::Peer`, silence, and the child really ended by SIGSEGV). Step 2 (`crates/os-sandbox`): the program
`eros-plugin-host` loads a CLAP plugin (through `os-clap`) and serves the DAW over the os-pluginipc channels; `Remote`
is the DAW's side (spawn, process block, set parameter, MIDI note on/off, save/load state; a dead or hung helper gives
silence and `Gone`, a hung one is killed). Tested against the real bundled Eros Sampler in a real helper process
(`cargo test -p os-sandbox`, needs `cargo run -p bundle-plugins`): load, 20 blocks with a note, parameter, state round
trip; the helper killed with SIGABRT (DAW gets `Gone::Peer`, silence, signal seen); the helper stopped with SIGSTOP
(`Gone::Timeout`, helper killed); a missing file refused with a reason. A SIGSEGV sent by `kill` is swallowed by Rust's
own handler, so a real fault is covered by the forked test in os-pluginipc instead. Not done yet: the helper handles
only note on/off MIDI (no controllers, bend, transport, sidechain, extra outputs), no editor (needs embedding), VST3 and
VST2 loading, and nothing is wired into `os_host::Guarded`, so `guard_unix.c` is still what protects the app today.

## Crash containment without C: step 3 (the helper as a host Plugin, opt-in)
- MIDI now travels inside the audio block (`os_pluginipc::audio::Event`, up to 256 per block), so a note lands at its
  frame; the wire's `Midi` message is no longer used.
- `os_sandbox::plugin::RemotePlugin` implements `os_host::Plugin` (+ `Instrument`, `HostedEffect`): notes, blocks
  (split at 4096 frames), state (last known state kept; a helper restarts with it on a rate change), latency, `stopped()`
  and `attention()` when the helper dies (instrument = silence, effect = pass-through, like a contained crash).
- Wired in `os_session::plugins::LazyLibrary::create`: with `EROS_SANDBOX=1` a CLAP instrument/effect runs in
  `eros-plugin-host` (found by `EROS_PLUGIN_HOST` or next to the program) and is never loaded in the app. Off by default.
- Tested (`cargo test -p os-sandbox`, 6 tests, plus os-pluginipc 9): through the engine traits with the real Eros
  Sampler (note, 10 000-frame call, state round trip), helper SIGKILLed (silence, `stopped()`, attention raised, effect
  passes through, last state kept, no restart), SIGABRT, SIGSTOP hang (timeout, killed), bad file refused. `cargo clippy
  --workspace --all-targets` clean; os-session tests pass.
- Step 4: parameters. The helper lists them (`GetParams`), reads values (`GetValues`) and the plugin's own text for a
  value (`GetText`); `RemotePlugin` has `param_count/info/value/text` and `set_param` (the cache is refreshed on every UI
  tick through `idle`). The helper now starts when the plugin is created (48 kHz, restarted with its state if the rate
  differs), so the list exists before the engine activates it, and a plugin that fails to load is refused at creation like
  in process. Tested against the same plugin loaded in process: same parameter count and identical `ParamInfo` for every
  one, a set value read back, the same text, an unknown id refused (`cargo test -p os-sandbox`, 7 tests; os-pluginipc 9).
- Step 5: the editor. `OpenEditor{parent,scale}` / close / `Poll` (values, changes the plugin made itself, editor size,
  one round trip per UI tick through `idle`). The parent is the host window's X11 id (`area()`; the app runs on X11 /
  XWayland, so this holds under sway too), which means the same in both processes: the plugin builds its window in the
  helper as a child of ours. `RemotePlugin` has `has_editor`, `open_editor`, `editor_size`, `close_editor`,
  `take_param_events`. Tested under `xvfb-run`: the Eros Sampler's editor opened through the helper creates a child window
  in a window of the test process, reports its size, closes (the child is gone) and opens again; 8 tests in os-sandbox,
  9 in os-pluginipc. Not tested: by eye in the real app, a third-party plugin's editor, resizing by the plugin, keyboard
  focus into an editor in another process, an editor open while the helper crashes (the window would stay blank).
- Step 6: the engine's calls, not just notes. Every `Instrument` / `HostedEffect` call the engine makes (note on/off, note
  from a start point, note with levels, choke, voice start/gain/choke, tune, bend range, automation `param` with its frame
  offset, MIDI bytes, transport, reset) is queued by `RemotePlugin`, sent as bytes with the audio block it belongs to
  (split calls longer than 4096 frames keep each call at its frame; the transport goes with every block, moved to its
  start) and replayed on the real plugin in the helper before it processes. The helper answers each block with
  "sounding" and its voice count (`active()`, `voices()`), and reports its tuning/voice capabilities. Order fix found by
  the new parity test: a plugin must get its state *before* it is activated, so the helper now starts unactivated
  (`Load`), takes `SetState`, and starts serving on `Activate`; `RemotePlugin` follows the host's order (state, then
  activate) and restarts the helper with the plugin's state when the rate changes.
  Tested: the Eros Sampler with a real sample played through the engine traits in this process and in the helper (note
  from a start point, a tuned note, note offs at offsets, a call of 10 000 frames) gives the same samples, the biggest
  difference under 1e-4 against a peak of about 1.4; encode/decode of every call, block splitting, transport advance,
  dropping of calls that do not fit (`cargo test -p os-sandbox`: 9 integration + 5 unit; os-pluginipc 9).
  Not carried: `process_fx_keyed` (sidechain, the key is ignored), extra output ports, `channel_levels`, `channel_voicing`
  (Fruity records), `control_fx` (controller outputs), notes the plugin puts out.
- Step 7: VST 3. `eros-plugin-host` loads a `.vst3` bundle through `os-vst3` (by file extension) exactly like a CLAP file,
  and `RemotePlugin` / `LazyLibrary` accept both (`runs_here`: CLAP or VST 3, instrument or effect), so `EROS_SANDBOX=1`
  now covers VST 3 too. The parity, parameter and X11 editor tests run for both formats against the bundled Eros Sampler
  (`cargo test -p os-sandbox`: 12 integration tests, under `xvfb-run`; VST 3 state is the plugin's raw JSON, CLAP's has a
  length in front). Not tested: a third-party VST 3 plugin, VST 3 plugin context menus (`take_menu`), VST 3 editors that
  resize themselves, and VST 2 (not wanted: left on the in-process guard).
- Not done, so it stays opt-in: sidechain / extra output ports / notes the plugin puts out, plugin context menus, VST2, restart after a
  crash from the UI, packaging the helper next to the app. `guard_unix.c` is still what protects the default path.

### Sandbox is now the default (Linux and macOS)
Third-party CLAP and VST 3 instruments and effects run in `eros-plugin-host` unless `EROS_SANDBOX=0` (or `off`, `false`,
`no`). The built-in plugins (Eros Sampler and the other linked ones) are not affected. If the helper is not next to the
program (`cargo build -p erosstudio` alone does not build it: use `cargo build --release` for the workspace,
`cargo build -p erosstudio -p os-sandbox`, or `tools/run-sandbox.sh`; or set `EROS_PLUGIN_HOST`), the plugin loads in
the app as before and a line on stderr says so once. VST 2 and Windows keep the in-process signal guard. `guard_unix.rs`
stays for those paths and as the fallback. Tested: `enabled()` for every spelling, os-session tests, clippy. Not tested
with the app open and a third-party plugin: that is the next step on the user's side.

### `guard_unix.c` rewritten in Rust (`crates/os-host/src/guard_unix.rs`)
The C file is gone. `build.rs` no longer compiles anything on unix: `plugin_guard` is set for unix on x86-64 and AArch64
(Linux, macOS); `cc` is only used for `guard.c` on Windows MSVC. Same behaviour as before: handler for SIGSEGV, SIGBUS,
SIGILL, SIGFPE with `SA_ONSTACK`, only for hardware faults (`si_code > 0`; macOS below `0x10000`), anything else chained
to the previous handler or the default action; per-thread alternate stack when the thread has none; thread-local chain
of nested frames; same Windows-style codes. Difference in the mechanism: instead of `sigsetjmp`/`siglongjmp` (a function
that returns twice, which Rust does not support), two small naked assembly functions (`checkpoint_call`, `recover`)
save the callee-saved registers and the stack pointer, and the recovery returns 0 from that same call, so to Rust it is
an ordinary call that returns once. Limits unchanged: nothing unwinds, frames between the call and the fault are
abandoned without destructors; MXCSR/FPCR are not restored; targets other than x86-64/AArch64 unix get no containment.
Tested on Linux x86-64 (debug and release): memory error, illegal instruction, integer division by zero, nested calls,
crashes in a row, other Rust threads, a thread started with `pthread_create` (no Rust alternate stack), caller state
preserved after 50 crashes, a fault outside a guarded call still kills the process by signal, `after_crash`; os-sandbox
tests; workspace clippy clean. Not tested: macOS, AArch64 (assembly written, never run), a stack overflow inside a
guarded call.

### OGG Vorbis export removed (libvorbis was the last C code in the default build)
`vorbis_rs` (a wrapper around libvorbis, built from C source) is gone, with the `export-ogg` feature in `os-session`,
`os-app` and `erosstudio`, its CI line and its docs entry. The Export form has three formats (WAV, FLAC, MP3): the OGG
row, its bitrate combo and the `ogg_kbps` option are removed and the remaining combos renumbered (sample rate 4,
channels 5, resampling 6). Old settings load fine: the `export_formats` mask ignores the OGG bit (a mask with only OGG
falls back to the default) and `export_ogg` is no longer read or written. Reading OGG files is unchanged (symphonia,
pure Rust). Tested: `cargo clippy --workspace --all-targets` clean; `os-session` export tests (9) and `os-app`
export_form, pattern_render and mixer tests (108) pass; `notices` regenerated. Not run: the whole workspace test suite.
What C/C++ is left: `guard.c` and the ASIO SDK (`crates/os-app/asiosdk`), both Windows-only; system libraries
(ALSA, JACK, Wayland, X11) through `-sys` crates; `astretch` is still a git dependency (the one the user chose).

### Status audit (2026-12-19)
The "Not yet" lists were checked against the code for: filter groups, clip pitch/pan/reverse, chop, merge, Make unique,
fade and gain menus, track height, the Misc tab (gate, time shift, tracking, Full porta, arpeggiator and echo delay are
still drawn greyed), the piano roll toolbar and the tempo tapper (Sync and Mute are still greyed). The first four were
out of date and are corrected above. Not rechecked, so they may be stale too: the graph editor
gestures, the event editor menus, Init song with this position, effects' extra outputs, Tesla's spectral undo mix and the
FLEX mapping. An automated sweep of the whole list was cut short by a usage limit.

## Auto-link: new things get a mixer track of their own (EROS_AUTOLINK, part 2)

- A channel added to the rack (no explicit mixer track) takes the first mixer track nobody uses, else a new one, and the track takes the channel's name and colour. "Free" = untouched (no name, colour, effect, send, changed level), no channel plays through it, nothing sends to it, no audio track is linked to it (`os-session/src/autolink.rs`).
- A sample dropped on a Playlist track that plays through no mixer track gets one, named after the track (or after the file while the track has its default name), coloured like the track; the track is linked to it, so later drops on the same track share it. Renaming the track renames that mixer track while it still carries the track's old name, none, or the file name; a name the owner gave it stays.
- Undo/redo of these steps takes the mixer track along (`Taken::Pair`); the pattern-length-box rule of `adds_and_moves_undo_by_their_inverse` still holds.
- Tests: 5 in `autolink`; the rack test now expects distinct mixer tracks instead of "highest in use + 1". os-session 203 and os-app 1116 pass; clippy clean.
- Part 1 (owner chose "keep the 16 inserts, no limit"): the project template stays Master + 16 inserts; the mixer has no cap (`add_track_in` has none, `the_mixer_has_no_limit_of_tracks` adds 40 channels). Not checked by eye in the GUI.

## AUTO on the mixer: Auto-Mix and Auto-Master, heuristic (EROS_AUTOMX)

Built without ONNX, as the owner chose: no `ort`, no model files, no folder check, and no new plugins inserted.
- **AUTO button** on the mixer's title bar (after the layout combo) opens a floating window (`views/auto.rs`, `auto_ui.rs`): mode (direct / with a reference song), profile (Balanced, Pop, Trap, EDM, Rock), "Load reference song..." (the app's own file dialog), **Auto-Mix**, **Auto-Master**, a progress bar, status line, **Compare before / after (A/B)** and **Revert / clear AUTO**.
- **Analysis** (`os-session/src/automix.rs`): the samples the channels of each mixer track play are measured on a background thread (level while playing, share of lows and highs, stereo width). Auto-Mix sets each track's fader (toward a common level, bass up by profile), pan (bass and the loudest middle track centred, the rest alternating by brightness) and stereo separation (bass toward mono). Auto-Master sets the master fader from the estimated sum of the tracks (profile or reference level, estimated peak held under -1 dBFS).
- A reference song, when loaded, moves the master's target level and nudges bass/brightness.
- Each run is one undo step; each track has an **intensity** (0–100 % in 10 % cells, in the window's list, not on the strips) between the values before and the plan; A/B and revert write the values before.
- Tests: 6 in `automix`, 2 in `auto_ui` (full run with real WAVs, intensity, bypass, master, revert), 1 UI test for the button/window. os-app 1119 pass, clippy clean.
- **Not done / limits:** only what the mixer has (fader, pan, separation): no Parametric EQ / Press / Reverb / Stereo Enhancer / Limiter chain; the measure is of the channels' sample files, not a render of the mixer, so synth channels and clip edits are not heard; levels are estimates (RMS, not LUFS or true peak); intensity sliders are in the window, not on each strip; not checked by eye; reference .mp3 depends on the decoders the build has.

## Mixer presets: `.emp` (EROS_EMP)

- Mixer track states are now **Eros Mixer Presets, `.emp`** (`os-session/src/mixer_state.rs`, header `eros_mixer_preset`). Same content as before: name and colour, fader, pan, separation, polarity/swap, native EQ, and every effect slot (any number: plugin name, state, on/off, dry/wet, CPU switches).
- **Old `.lemontrack`** (header `lemon_mixer_track_state`, the only earlier extension this project wrote) is still listed under "Open mixer track state", opened, and dragged from the Browser; opening one says that saving makes a new `.emp` and the old file is never overwritten.
- **Save mixer track state** writes `<name>.emp` (a typed `.emp` is not doubled). New **Save mixer track state as...** opens the save dialog (filter "Eros Mixer Preset"; a name without an extension gets `.emp`).
- **Browser:** `.emp` and `.lemontrack` get the preset icon and are presets; dropping one on a mixer strip opens it on that track; right-click offers "Load onto selected mixer track".
- Tests: `an_old_state_opens_and_saving_makes_an_emp`, `mixer_presets_save_as_emp_and_old_ones_open`; the render-to-wave menu test index moved by one. os-session 203+, os-app 1120 pass, clippy clean.
- **Not done / limits:** AUTO intensity is not saved in a preset (it lives in the AUTO window, not on the track); no legacy mapping to "Eros FX" (that suite does not exist; slots keep their plugin names); no `.lmp`/`.lemonpreset` (never written by this project); the Open dialog for presets is still the Mixer states menu, not a file dialog; applying a preset uses the existing track-state path (the engine picks the change up on its next sync), not a new lock-free swap; the Browser only shows the "Mixer states" folder if the user adds it.

## Release metadata and cover (EROS_METADATA)

- **Data** (`os_model::ReleaseMeta`, `Project.release`): artist, featuring, album, track number, year, producers, composers, mix engineer, label, copyright, ISRC, lyrics, cover (PNG or JPEG bytes, kept inside the project), square-crop flag. Saved in the `.eros` file (event 209); an `.flp` save leaves it out; opening an FLP/`.lemon` is unchanged.
- **Form:** FILE ▸ **Metadata & cover...** (`release_form.rs`, `views/release_form.rs`): the fields, ISRC with a validity note (`CC-XXX-YY-NNNNN`, hyphens/case free), tempo and key shown from the project (read only), cover choose/remove with kind, size and a "not 1:1" note, "square crop" tick, and "use artist, producer, label and copyright for new projects". Accept is one undo step (`Command::SetRelease`, also on the control plane, op `set_release`). Lyrics are one line in the form, a line break shown as ` / `.
- **Defaults** (`release::Defaults`, settings keys `default_*`): new projects start with the remembered artist, producers, label, copyright, ISRC prefix and the author of Song info.
- **Export** writes tags into the mix file (not stems): MP3 ID3v2.4 (title, artist, album, track, year, genre, BPM, key, ISRC, copyright, publisher, composers, involved people, comment, lyrics, front cover), WAV (`LIST/INFO`, `bext`, `iXML`, `id3 ` with cover), FLAC (Vorbis comment + PICTURE). Empty fields are not written; nothing is invented. Tests decode the files again after tagging.
- Tests: release (5), tagging (4), `.eros` round trip, export tags, form tests (3 in `release_form`).
- **Not done / limits:** WebP is not accepted (PNG/JPEG only); the cover has no thumbnail in the form; the square crop flag is saved but export writes the cover as given (no crop yet); no drag of a cover from the Browser; defaults are set from the form's tick, not a Settings page; no Eros Voice/Server sync (not in this project); no `.eaudio` export exists. Not checked by eye in the GUI.

## Recording straight to `.eaudio` (EROS_REC, first part)

- **Disk recording ▸ Format ▸ `.eaudio (spectral)`** (4th choice of `prefs::REC_DEPTH`, also in Settings): the take of an armed mixer track is written as `<name>.eaudio` instead of a WAV. Loop-record passes keep the take's extension. The clip plays it (the sample loader reads `.eaudio` by its first bytes).
- **Streaming:** `os_engine::spectral::Encoder` codes the sound as frames arrive (two blocks in memory, bytes identical to `encode`), `os_engine::eaudio::Writer` puts them in `<file>.body` and writes the header (which names the frames) in front at the end. The capture thread already wrote the raw frames to a `.part` file on disk and still does, so a take of any length needs constant RAM; the audio thread is untouched (the ring buffer and the writer thread were there before). The raw `.part` file is still the size of a float WAV while the take goes on and is removed after the `.eaudio` is made.
- Tests: encoder = `encode` byte for byte (several lengths, odd chunk sizes), writer round trip equal to the whole-file decode, empty take makes no file, take with head and leading silence (`capture`), a take through the whole track-recording path (`track_rec_ui`), format submenu list.
- **Not done / limits (not started):** the Timbre Extractor and the visual `.eaudio` editor (f0 curve, harmonic spectrogram, selection, ADSR), `.esynth/.ebass/.edrum/.evoice` and their instruments (not in this project), "Stabilize pitch", the `[ REC -> .EAUDIO ]` button on the transport/Eros Wave, recording from the Sampler, and the forced `C5` root (dropped on the owner's word; no pitch is invented). Format choice is not per-track. Encoding is lossy (about -89 dBFS noise); raw takes remain available in the other formats. Not checked by eye or with a real microphone.

## Pin to Eros Sampler (EROS_SMARTVST, manual part)

- **Channel menu ▸ Pin to Eros Sampler (C5)** (greyed unless the channel plays a plug-in; `os-session/src/pin.rs`, `os-app/src/pin_ui.rs`): a copy of the project gets a pattern with one C5 note on that channel (3 s, the release rings out) and the channel's mixer track effects off; it is rendered by the export path with the progress panel; the render's end silence is cut and it becomes `<data folder>/Captured/<channel name>.eaudio` with **root note C5 (60)** — known here, because the probe note is C5. The channel then becomes an Eros Sampler channel on that file: `ReplaceInstrument` + `LoadSample` + the name back, **one undo step** ("Pin to Eros Sampler", the plug-in channel comes back). Notes, colour, mixer track, levels, pitch knob and automation stay (they belong to the channel row, which stays).
- Loading an `.eaudio` into a sampler channel now takes the root note from its header (before: C5 for any non-WAV).
- Tests: probe (one C5 note, project unchanged, only plug-in channels), compile (silence cut, root C5, unique names, silence is refused), the capture replacing the instrument and undoing, a silent plug-in is told and left as it was, a sampler channel is refused.
- **Not done:** the automatic capture ~1.5 s after a preset change, hibernation (suspending the plug-in's `process`), the "Fixar e fechar VST" button / closing the plug-in window pinning by itself, the `[ HIBERNATED -> .EAUDIO (C5) ]` badge and the CPU/RAM saving meter, "Capturados da Sessão" in the Browser, multi-pitch/velocity probes (one C5 note, one velocity only), embedding is the existing `.eros` sample embedding. **Not tested with a real VST3** (this fork has no built-in instrument but Eros Sampler, and the sandbox has no plug-in): the render path was tested with a channel whose instance is not hosted (silence → refused); the capture and the swap were tested with a made file. The probe plays one note, so a plug-in with round-robin, velocity layers or a long evolving sound is captured as that one note only. Insert effects of the track are not in the capture (the sampler channel plays through them).

## Eros Wave: audio and spectral editor (EROS_WAVE, core)

- **Edit sample...** on a Sampler channel (and the Playlist's sample edit) opens the floating **Eros Wave** window (`os-app/src/wave_ui.rs`, `views/wave.rs`; DSP in `os-dsp/src/wave.rs`). Views: Wave, Spectrogram, or both (wave over spectrogram). The spectrogram is a log frequency scale 20 Hz-20 kHz (FFT 4096, Hann, -100..0 dB) in the Eros Obsidian colours (black → violet → magenta → crimson → white), with a note/Hz ruler; wheel zooms in time, a mini-map moves the view.
- Selection: drag a rectangle (time, and frequency on the spectrogram). Edits: Trim, Cut, Silence, Reverse, Invert, Normalize, Fade in/out, De-Click, and **Erase** (spectral erase of the selected rectangle, STFT with soft edges). Undo/Redo (the last 64 whole-buffer snapshots).
- **Apply** writes `<data folder>/Edited/<name> (edited).wav` (32-bit float) and loads it into the channel as one undo step; **New channel** puts it in a new audio-clip channel instead. **Play** pre-listens the selection (or all) through the Browser preview.
- Tests: os-dsp wave 5 (edits, spectrogram, erase); os-app 3 unit tests (edits/undo/redo, erase needs a rectangle, spectrogram cache and zoom) and a UI test (open, drag a selection, Trim, Undo, Reverse, Apply, undo restores the sample path, close).
- **EROS_WAVEEDITOR additions (row 3 of the window):** **Profile** (learns the background noise from the selected stretch, at least 50 ms, FFT of both channels) and **Denoise** (spectral subtraction with a floor of 3-40 dB set by the `-`/`+`, gains smoothed over frequency and time; selection or all); **Stretch** (ratio x0.25-x4 in 5 % steps, pitch kept) and **Pitch** (-24..+24 semitones in half steps, length kept) with a **Formants** switch (on: the voice colour stays), done by the project's stretch engine (`wave::stretch_pitch`); all three run **on a thread of their own** with **Cancel** (the window and the audio stay free), land as one undo step and select the changed part. **Beats** draws the project's beats on the plot (`wave::beat_markers`). **To Synth**: the selection is resynthesised (`lego_tools::resynth`) into an Eros Synth channel (a preset it loads once the instance is hosted) and saved as `<name> (Resynth ...).esynth` in Edited. **To List**: the selection becomes a WAV in Edited and a clip on the Playlist at tick 0, on the track below the selected clip's (else the first). **Take**: opens the newest WAV of the Recorded folder, so a recording can be cleaned at once.
- Tests: os-dsp wave 9 (denoise cuts the profiled hiss and keeps a tone, leaves outside the range alone and a cancel changes nothing, stretch/pitch/formants/partial, beat markers); os-app `eros_wave_denoises_stretches_and_sends_to_synth_and_playlist` (Profile needed first, thread job, undo, ratio refused at x1, To Synth makes a channel that takes the graph, To List adds a clip). Found and fixed on the way: resynthesis crashed on a clip whose loudest frame was its last.
- **Not done:** recording inside Wave (the take is made by the existing track recording; there is no On Play record button or automatic beat markers while recording), real drag and drop onto the Playlist (a button instead), Send to Eros Voice (`.evoice`; there is no Eros Voice yet) and to `.eaudio`, undo is 64 whole-sound steps (not unlimited), harmonic grabber / spectral brush / lasso, the floating action bar. Pitch / stretch quality is that of the stretch engine, not listened to by ear; Denoise was only measured on made noise, not on a real voice.

## Extract stems (Demucs AI) (EROS_STEMS)

- **Playlist track menu ▸ Extract stems (Demucs AI)** and **Ctrl+Alt+S** (on the selected track): the track's clips render to `Stems/<track>/_mix.wav` (next to the project; the export's path, so hosted plug-ins and effects play), a thread splits it into **Vocals, Drums, Bass, Other** (`os-stems`, a Demucs/htdemucs `.onnx` model run by **tract**, pure Rust: no ONNX Runtime/C++, so no `ort`), with the percentage in the message bar, and `Stems/<track>/<Name>.wav` (32-bit float, the project's rate) are written.
- The model is `<data folder>/models/htdemucs.onnx`; when it is missing a file picker asks for the `.onnx` and a copy is kept there.
- Pipeline (`os-dsp/src/stems.rs`, `os-stems/src/lib.rs`): resample to 44.1 kHz (Lanczos-8) and back, mix normalised to zero mean/unit deviation (as the Demucs script does), segments of the model's own length with 25 % overlap added back with a smooth window, and for a hybrid model (two inputs) the STFT (4096/1024, frames centred hop/2 later, `cac` channels) in and the ISTFT of the spectral branch added to the time branch. The model's shapes are read from the file; the stems are named in htdemucs order.
- When it ends, **one undo step "Extract stems"**: four tracks inserted under the track, grouped with it and named after the stems, each with its stem as a clip at tick 0 (so they line up with the original) and a mixer track of its own (the existing auto-link), and the track's own clips muted. If the track already plays through a mixer track, the group is routed through it as a second undo step ("Route group to its bus").
- Tests: os-dsp 5 (resample, segments, overlap-add, cancel/bad answer, STFT round trip incl. shifted); os-stems 3 with two **made** ONNX models (a waveform one and a hybrid one with a spectral branch: its stems come back through STFT→model→ISTFT within 5e-3); os-app 3 (the thread's work writes the files and cancels; the track becomes a group and undoes; no clips says so).
- **Not tested with the real htdemucs model** (not available in the sandbox; its operators may not all be supported by tract, and tract on the CPU is slower than ONNX Runtime): the first run on a real model may show a load error that says which. Also not done: the entry on the clip's menu (only the track header's), a configurable shortcut (fixed Ctrl+Alt+S), a cancel button (the thread supports it, nothing in the UI calls it), GPU, stems that start at the track's first clip instead of tick 0, a bus made for a track that has none (link the track with Track mode ▸ Audio track, then "Route group"). Not checked by eye.

## Keyboard shortcuts editor (EROS_KEYMAPPER)

- **Options ▸ Keyboard shortcuts...** opens a floating window (`keymap_ui.rs`, `views/keymap.rs`): search by action name; **search by shortcut** (press a combination and the actions using it are listed); the windows down the left (All, General and project, Playlist/arranger, Piano roll, Channel rack, Mixer and effects, Browser, Event editor); each action with a first and a second shortcut: click one, press the new combination (modifiers + key, F1-F12 included; Esc cancels); the x removes it, Reset puts the shipped one back.
- **Conflicts**: a combination another action of the same window (or a global one) has asks Replace (the other loses it), Keep both, or Cancel.
- **Profiles** (one click): Eros default, Ableton Live style, Logic Pro style, Notebook / compact (the window keys on Ctrl+Alt+digits instead of F5-F12). The three others change a handful of actions each (they are approximations, not a copy of those programs' maps). **Import / Export** `.ekeymap` (text: `Window:Action = Ctrl+U | Ctrl+Alt+U`, only what differs from the shipped keys; unknown lines are skipped and counted). Kept in the user folder as `keymap.ekeymap`, read at start; the file is removed when the map is the shipped one. **Reset all**.
- **How it works** (`keymap.rs`, table in `keymap_table.rs`: 216 actions, from the menus and the keys the handlers read): handlers still read the shipped keys. `App::key` looks the key up first (a `HashMap`, nothing at all while the map is the shipped one): when it is the user's key of an action it is handed on as that action's shipped key, and when it is the shipped key of an action that was given another it is dropped. Menus (the popups and the menu bar) print the user's first key for each entry. The audio thread is not involved.
- Tests: 7 in `keymap` (parsing of the menus' spellings, the table, translate/swallow, conflicts and Replace, file round trip and skipped lines, profiles, key conversions) and a window test (search by name, capture, the dropped old key, the menu text, conflict → Replace, search by key, profile, reset).
- **Limits**: the table covers the actions that have a shortcut in a menu plus Space, Ctrl+Space, L, R and the piano roll's tool letters; **other keys read by the handlers (and the F8 family, which has its own Manage shortcuts window) are not in it**. A new shortcut is checked only against the table, not against keys that handlers read but are not listed. Keys that need the physical key (Shift+digit) are listed but a remapped Shift+digit may not reach its handler. Translation is skipped while text is typed in the playlist's text box or a find field, and the dialogs take their keys first. Text boxes elsewhere in the window were not each checked. No Cmd/Ctrl distinction beyond Ctrl in the table; no media or Numpad keys in the capture (the key list is the one the program reads: letters, digits, symbols, arrows, Home/End/PgUp/PgDn, Ins/Del, F1-F12, Space, Enter, Tab, Esc, Backspace); the Settings window has no page for it, the entry is in Options. Tooltips that print shortcuts were not found separately: only the menus follow. Not checked by eye.

## Eros Synth

Built-in modular synthesizer (spec: `EROS_SYNTH.md`, the "Lego" architecture), next to Eros Sampler. Done in phases; this
is phases 1 to 3 (engine, format, plugin, presets, editor, tools). The first, fixed-patch engine (`os-dsp/src/synth.rs`) is kept: old
`.esynth` format 1 files still open (converted to a graph).

- Engine `os-dsp/src/lego.rs`: a `Graph` of up to 32 sources, 32 processors and 32 modulators (pre-allocated, nothing
  allocated while playing) plus up to 128 modulation routes. Sources: oscillator (sine/triangle/saw/pulse/additive, PolyBLEP,
  1-7 voice unison, detune, spread, FM from another source) and noise; output pin All / Group A / Group B / Direct.
  Processors: 8 filter types incl. comb and formant, drive, bit crusher, stereo width; Serial or Parallel, input A / B / Sum.
  Modulators: LFO (Hz or tempo-synced beats, 5 shapes incl. random), envelope, 8 macros, velocity, key. Per-node Freeze
  (skipped, state kept). Output: gain, glide, amp ADSR, soft clipper, 1x/2x/4x oversampling (half-band FIR), dither.
  `Command` (Add/Remove/Move/Set/ToggleFreeze/Connect/Disconnect/SetMaster) edits a graph and keeps routes valid.
  `.esynth` format 2 text (7 categories); `factory()` has 18 graphs (the 14 old patches + 4 new).
- Plugin `plugins/eros-synth` (nice-plug, VST3 + CLAP): host parameters are the output section and 8 macros (18); the
  graph is the saved state (persisted `.esynth` text). `Shared::edit(Command)` hands a graph to the audio thread through a
  try-lock mailbox. `state_json(&Graph)` makes the state of a preset. 18 factory presets ship as state presets in
  `crates/os-session/factory-presets/Eros Synth/` (a test keeps them equal to the engine; `WRITE_EROS_PRESETS=1` rewrites).
- Tested: os-dsp lego 14 (routing, freeze, modulation, tempo sync, FM, commands, text round trip, old patches, extremes
  with every oversampling, aliasing lowered by oversampling, voice steal, graph swap), eros-synth 3, os-session lib 229
  (a graph loaded as host state darkens the note; presets load), clippy clean.
- Editor (phase 2, `plugins/eros-synth/src/editor.rs` on the new `os-panel::app` window shell; Linux and macOS, Windows
  hosts show their own parameter view): header with the output section, 8 macros (host parameters), Random / Init, an
  oscilloscope and CPU / voice meters (lock-free, written by the audio thread); three scrolling columns of cards with
  "+ add" buttons, freeze switch, move up/down, remove; knobs (drag, Shift fine, wheel, double-click reset) and chips (click
  next, right click back); drag a modulator's pin onto a knob to make a route (ring on the knob, a bar in the modulator's card
  for the amount, `x` removes it); a 3-octave keyboard that plays through the audio thread. Tests (editor 7): every host
  parameter has a control, nothing outside the window or overlapping, add/chip/freeze/remove reach the engine, knob drag /
  reset / wheel, pin-to-knob route and bar, keyboard and scroll, 39 random graphs sound and round-trip; the picture was
  looked at as a PNG. Not tried in a running host window, so mouse handling on the real X11 window is unchecked. Not in the
  editor yet: the additive wave's harmonic list, an in-editor preset browser, a spectrum view.
- Tools (phase 3, `os-dsp/src/lego_tools.rs`, library level, 5 tests): `resynth(samples, rate)` turns a clip into an additive
  graph (YIN pitch, FFT harmonics 1-16, ADSR from the loudness, pink noise for the non-harmonic part, a low-pass at the
  spectrum centroid, a suggested category; tested on a synthetic pluck: pitch within 4 Hz, harmonics near 1/k, played back at
  the clip's note within 6 Hz); `.emodule` (picked blocks with the routes among them: `module_of`, `module_text`,
  `module_from_text`, `insert_module`, refuses when it does not fit); `.esbundle` (`bundle_pack` / `bundle_unpack`, length
  prefixed, a cut file is refused); `.erythm` (`Rhythm` with `arp` Up/Down/UpDown, text round trip, offline `render`);
  `vibe(words, seed)`, a keyword generator (English and Portuguese words: warm, dark, bright, wide, evolving, dirty, pad,
  lead, pluck, bell, keys, noise; deterministic; no learned model). The editor has a **Vibe** button that tries the next sample
  phrase (tested).
- Not wired into the editor / plugin yet (no file dialog or text box there): resynthesis from a file, saving and loading
  modules, bundles and rhythm patterns, the side browser with search and waveform preview, an arpeggiator inside the plugin.
  Not planned: runtime SIMD dispatch (the graph is per sample), ONNX Vibe Craft (no model), theme sync. Not listened to by
  ear nor loaded in another host.

## Eros Bass

Built-in bass instrument (spec: `Instruments/EROS_BASS.md`), next to Eros Sampler and Eros Synth.

- Engine `os-dsp/src/bass.rs`, one monophonic voice with three engines: `808` (phase-locked sine / triangle, exponential
  pitch drop with amount, decay and curve, synthesized click, 2nd and 3rd harmonics), `Bass` (two PolyBLEP oscillators with
  1-5 voice unison, clean sine sub, ZDF ladder 24 dB or acid 18 dB filter with its own envelope and key tracking) and
  `Log Drum` (two-operator FM with 2:1 / 3:1 / 4:1 ratio, wood knock depth and decay, sub weight, body resonance).
  Common: glide (legato or always, linear or exponential), saturator (tube, tape, overdrive) that works only above the
  sub crossover (80-180 Hz, Linkwitz-Riley 4th order) so the fundamental stays clean, and everything under the crossover
  is mono. No allocation after `Bass::new`. `.ebass` text format (`Patch::to_text` / `from_text`), 16 factory presets
  in the 7 categories (808, Log Drum, Sub Bass, Reese & Wide Bass, Analog / Moog Bass, Acid / 303 Bass, FM / Pluck Bass).
- Plugin `plugins/eros-bass` (VST3 + CLAP, `linked`), 44 parameters, registered in `plugins::builtin()`; presets ship as
  `factory-presets/Eros Bass/<category>/<name>.ospreset` (a test keeps them equal to the engine's patches).
- Editor: the same knob and stepper window as Eros Synth, now a shared crate `crates/os-panel` (a `Layout` of cards;
  Linux and macOS). Eros Synth was moved onto it.
- Tested: os-dsp bass 9 (808 pitch drop and settle, sub mono and top wide, saturator adds harmonics and keeps the
  fundamental, log drum knock then ring, legato / always glide, every engine x filter x drive finite at the extremes, tail
  dies, text round trip, factory presets), eros-bass 5, os-panel 4, eros-synth 5, os-session lib 229, clippy clean.
- Not done: resynthesis from audio (`Audio -> .ebass`), "Send to Eros DrumPad" and its Chrome-style tab (there is no
  Eros DrumPad yet), piano-roll slide notes through the host link, SIMD dispatch, the low-frequency oscilloscope and the
  harmonics analyser, the `.ebass` browser (the Presets list has the categories as folders). Not listened to by ear.

## Eros DrumPad (EROS_DRUMPAD, phase 1: engine + plugin)

- `crates/os-dsp/src/drumpad.rs`: 16 pads (key 36 + n), 32 voices, per-pad volume/pan/pitch, start/end, fades, ADSR, LP/HP/BP filter, reverse,
  choke groups (+ cut itself), gate mode, sample-accurate note repeat (1/8, 1/16, 1/32, triplets, follows the tempo), 8 stereo outputs,
  `.edrumkit` text (`Kit::to_text/from_text`). 8 tests.
- `plugins/eros-drumpad`: VST3/CLAP, built in (`Eros DrumPad`). Host-automatable master gain and each pad's volume/pan/pitch; the rest of the kit is saved
  in the state as `.edrumkit` text with the samples' paths (read again on activation, never on the audio thread); multi-out (main + 7 stereo aux).
  3 tests (defaults, load -> audio thread -> saved text -> restore, editor pads and lights).
- Tested: `cargo test -p os-dsp drumpad`, `cargo test -p eros-drumpad --features linked`, os-session lib (229 pass), clippy clean.
- Phase 2 (editor, `plugins/eros-drumpad/src/editor.rs`, Linux/macOS): 4x4 grid (pad 1 bottom left, lights while a voice plays, outline of the sound),
  column of the selected pad (waveform with start/end, volume/pan/pitch as host params, start/end, fades, ADSR, filter, cutoff, reso, filter/repeat/group/cut-by/out chips,
  reverse/gate/cut-self), master gain, built-in file list (folders + wav/flac/ogg/mp3/aiff; double-click a pad or Load) since the repo has no file dialog. 5 editor tests.
  Picture checked by dumping the canvas (`EROS_DRUMPAD_PICTURE`); never opened in a real host window.
- Phase 3 (`crates/os-dsp/src/rack.rs` + editor): Chrome-style tab bar (Drums | up to 4 Bass/808/Log Drum tabs | +). A bass tab plays one Eros Bass patch
  (`os_dsp::bass`) on the 16 pads as 16 consecutive notes from a root (octave/note buttons), or as the notes of a scale ("Lock to scale"); "Scale
  highlighting" marks root / scale notes on the pads. Scales: chromatic, major, minor, dorian, phrygian, lydian, mixolydian, harmonic minor, pentatonics, blues.
  MIDI channel 1 = drums, channel n+1 = bass tab n (keys 36-51 map like the pads, other keys play as they are). `.drumsession` = kit + every tab (patch
  embedded as `.ebass` text) saved in the plugin state and by "Save session"; "Save kit" writes `.edrumkit`. The file list opens `.edrumkit`, `.ebass`,
  `.drumsession` and sounds; "+" / "Change sound" list Eros Bass's factory sounds by category and play one note when picked. Tests: rack 3, plugin 4, editor 7.
- NOT done: Scale Highlighting does NOT follow the Piano Roll (plugins get no scale from it, there is no Host Bridge): the scale is chosen in the tab.
  Eros Bass has no "Send to Eros DrumPad" button yet, so tabs open from the list, not automatically. The browser is a panel over the grid (not a retractable
  side panel), has no `.edrumkit` categories (Kick, Snare...) and no drag&drop; previews play only for bass sounds, not for drum samples.
  Never opened in a real host window; never heard.

## Eros Drum (EROS_DRUMSYNTH, phase 1: engine + plugin + audio -> .edrum + export to DrumPad)

- `crates/os-dsp/src/drumsynth.rs`: drum sounds from maths. `Patch` = category (Kick, 808, Snare, Clap, Hi-Hat, Open Hat, Cymbal, Tom, Perc, FX) + 18 numbers
  (tune, sweep, sweep time, decay, tone, click, drive, noise, cutoff, reso, body 2, bursts, spread, FM, metal, glide, volume, pan), saved as `.edrum` text.
  Engines: kick/808 (sine-triangle with pitch sweep, click, drive, melodic + glide), snare (two bodies + band-passed noise), clap (multi-burst noise),
  hat/cymbal (six inharmonic squares with FM through a ZDF filter), tom/perc (modal partials + cowbell squares). `DrumKit` = 16 patches, `.edrumkit`
  (`kind = synth`, name/author/genre, `by_category()`); 16 pads on keys 36+n, 8 stereo outputs, choke groups, a melodic 808 plays on the keys above the pads.
- `analyze(left, right, rate, name)`: a recording becomes a patch: category from length, pitch, spectral centroid / flatness, low-band share and burst
  count; tune, sweep, decay, cutoff, bursts set to match. Heuristic: tested on the engine's own sounds, not on real recordings.
- `plugins/eros-drum`: VST3/CLAP built in ("Eros Drum"); host-automatable master gain + each pad's volume/pan; kit in the state; `Shared::load_audio` (audio ->
  sound, off the audio thread), `Shared::export_to_drumpad` (renders every pad to WAV + writes an Eros DrumPad `.edrumkit` of samples, hats choke each
  other). Tests: engine 7, plugin 4; os-session lib 229 pass; clippy clean.
- Phase 2 (editor, `plugins/eros-drum/src/editor.rs`, Linux/macOS): 4x4 grid of pads that light while they sound, each with the shape of its sound drawn by the
  engine; column of the selected pad: type chip (changing it starts from that type's settings, keeps name/level/pan/out), the sound's shape with its length, only the
  knobs that matter for the type (drag, Shift fine, wheel, double-click resets), host volume/pan, Melodic, Choke, Out, Hear; "Audio..." / browser turns a recording
  into the sound on another thread (dot on the pad + "analysing" text); Save sound (`.edrum`), Save kit (`.edrumkit`, kits folder `~/.local/share/eros-studio/drumkits`),
  "-> DrumPad" (WAVs + sample kit under `for DrumPad/`). 6 editor tests, picture checked. The envelope is shown, not edited by dragging its points.
- NOT done: dragging points of the pitch/amplitude envelopes, automatic
  "send to open DrumPad" (no Host Bridge: export writes files instead), `.erythm` patterns, `.emodule` input, kit indexing in a default kits folder.
  Nothing heard or opened in a real host. The old Eros Drum Sampler stays (it was not removed).

## Eros Voice (EROS_VOICE, phase 1: formant voice engine + plugin)

Scope chosen with the user: a formant (source-filter) voice with notes and syllables, `.evoice` and voice extraction from a recording. NOT done, on purpose:
`.onnx` models (no runtime or models in the repo), neural cloning, text-to-speech in any language, anything that needs the Host Bridge.

- `crates/os-dsp/src/voice.rs`: glottal pulse (Rosenberg) + breath noise into five parallel formant filters whose frequencies glide between phonemes. Vowels a e i o u
  (+ open é ó), nasals m n, liquids l r, fricatives s x(ʃ) f h z j(ʒ) v, stops p t k b d g (closure, burst, aspiration). `Syllable::parse("chá")` reads Portuguese-like
  spelling (ch, lh, nh, ç, qu/gu, c/g before e/i, accents) into onset, vowel (as long as the note) and coda; `Syllable::lyric("la-la-lá mi ra")`.
  `Voicing`/`Profile` (`.evoice` text): formant shift (vocal tract size), breath, growl, bright, glottal opening, vibrato (free Hz or cycles per beat so it follows the tempo),
  glide, per-formant tract shape, bandwidth, speed. `Singer` = one voice, legato glide between notes. `render_phrase` for offline use.
  `extract(left, right, rate, name)`: LPC formants of the voiced frames (decimated to ~11 kHz, 12 poles), each frame matched to the closest reference vowel up to one scale
  (= formant shift) plus a per-formant shape; breathiness from the noisiness of the pitch periods (calibrated on the engine's own voice); brightness from spectral tilt. Audio not kept.
- `plugins/eros-voice`: VST3/CLAP built in. Every note-on sings the next syllable of the lyric (starts again at the end); 4 lead voices, each with up to 2 harmony voices
  (third, fifth, octave, triad, octave down), spread left/right with their own formant shift, detune and air. Host controls Formant / Breath / Growl / Bright are added to the profile;
  gain, harmony type and level. Profile and lyric are saved in the state; `Shared::voice_from_file` reads a recording's voice off the audio thread. Tempo from the transport.
- Tests: engine 6, plugin 6; os-session lib 229 pass; clippy clean.
- Caveat: it sounds like a formant synthesizer (a voice, not a human one); nothing was listened to. Extraction is a heuristic tested on the engine's own voice, not on real recordings.
- NOT done yet: the editor (Timbre tab, Sample tab with note blocks / lyrics / NewTone-style editing), `.erythm` note generator, background-voice arranger from the beat map, scale snapping from the project.

### Eros Voice, fase 2b: partitura (Sample tab, sem editor ainda)
- `os_dsp::voice_score`: `Score` (notas com início/duração em tempos, altura, velocidade, texto), escala + snap, `distribute_lyric`, notas-fantasma (terça/quinta da escala), gerador de fluxos (Pop, Balada, Rap, Trap, Reggaeton) por seed, formato texto `.escore`-like (`note = start len pitch vel text`). 4 testes.
- Plugin: `score` persistido no estado; `Shared::edit_score`/`score()`; a thread de áudio toca as notas sincronizadas com a posição em tempos do host (início/pulo de posição silencia, ataque/fim com offset de amostra). Nota sem texto usa a próxima sílaba da letra; harmonias valem também para a partitura. 7 testes.
- Testado: `cargo test -p os-dsp --lib voice` e `cargo test -p eros-voice --features linked`, clippy `-D warnings`. NÃO testado: reprodução da partitura num host real (o `process` com transporte só foi verificado por compilação e pela lógica do mailbox, não por áudio).

### Eros Voice, fase 3: editor (abas Timbre e Sample)
- Timbre: botões da voz (Formant, Breath, Growl, Bright, Open, Vib rate/depth, Glide, Gain), vibrato livre ou sincronizado (1/2/4 por tempo), offsets do host, harmonia + nível, navegador (gravação -> voz extraída em outra thread, `.evoice`), "Save voice" (`~/.local/share/eros-studio/voices`), letra a partir de `.txt`.
- Sample: grade de notas (duplo-clique cria, arrastar move início/altura com snap à escala, borda direita muda duração, botão direito apaga, roda = velocidade), notas-fantasma da harmonia, escala/tônica/snap/compassos, gerador (Pop, Balada, Rap, Trap, Reggaeton + seed), "Lyric -> notes", cursor do transporte.
- Limitação: a janela do editor não tem entrada de teclado; por isso a letra vem de arquivo `.txt` e não é digitada na nota.
- Testado: `cargo test -p eros-voice --features linked,editor` (12 ✓, `xvfb-run`), clippy `-D warnings`, `cargo check -p os-app --all-targets`, imagem das duas abas conferida. NÃO testado: janela em host real, mouse real, áudio ouvido.

### Eros Acoustic (EROS_ACOUSTIC), fase 1: cordas dedilhadas + corpo (sem samples)
- `os_dsp::acoustic`: guia de ondas por corda (linha de atraso, filtro de perda, 3 passa-tudo de dispersão para a rigidez do aço, afinação que desconta todos os atrasos), excitação em triângulo na posição da palheta (dureza/velocity, ruído de contato), saída tipo captador; instrumentos violão nylon/aço, guitarra limpa, baixo acústico (4 cordas), harpa (16 vozes), ukulele (afinação reentrante). Corpo: banco de 10 ressonadores modais (tipo, tamanho, madeira, posição do microfone) + ambiência (4 combs + 2 all-pass por canal). Tudo é alocado em `set_rate`.
- Performance via MIDI: notas simultâneas viram rasgueado nas cordas reais (busca de atribuição de cordas distintas até a casa 19, notas impossíveis são descartadas), direção Alternada/Baixo/Cima, velocity pendendo para graves/agudos; mão perto da posição anterior; keyswitches notas 12-16 (Normal, Palm mute, Harmônico, Slide, Legato); legato vira hammer-on/pull-off, Slide desliza com ruído de traste; pedal 64 = sustain; harmônico natural (só os harmônicos pares).
- Patch `.eacoustic` (texto, ~400 bytes), 12 patches de fábrica em categorias (Guitars, Bass, Harp & Ukulele) + pasta do usuário `~/.local/share/eros-studio/acoustic`.
- Plugin `plugins/eros-acoustic` (VST3/CLAP/linked): ganho, articulação, 8 offsets do host (Pick pos, Body size, Fret noise, Strum, Bright, Decay, Mic, Ambience), patch no estado. Editor: cordas vibrando (nível e altura reais de cada corda; a onda desenhada é ilustrativa), curva do corpo, knobs, instrumento/corpo/direção, navegador por categoria, salvar, "Hear note/chord".
- Testado: `cargo test -p os-dsp --lib acoustic` (9: afinação de 3 notas por instrumento com rigidez, saída finita e com decaimento para todos os instrumentos e articulações, atribuição de cordas, ordem do rasgueado para baixo e para cima, hammer-on/slide, keyswitch silencioso, palm mute, harmônico, corpo, abafamento e pedal, texto do patch), `cargo test -p eros-acoustic --features linked,editor` (7, com `xvfb-run`), clippy `-D warnings`, `cargo check -p os-app --all-targets`.
- NÃO testado: ouvir o som (os níveis do corpo/ambiência foram só conferidos por razões de RMS), host real, mouse real. NÃO feito: motores 2 (cordas friccionadas), 3 (piano, Rhodes, marimba) e 4 (sopros); Host Bridge e notas Slide do Piano Roll; SIMD com despacho em tempo de execução; integração com Eros Craft; palm mute etc. por nota do Piano Roll (só keyswitch/parâmetro).

### Eros Acoustic, fase 2: instrumentos percutidos (piano, Rhodes, marimba, vibrafone, kalimba)
- Piano: martelo (triângulo na posição de batida, dureza + velocity), 1/2/3 cordas por nota (desafinação "Unison"), rigidez, pedal CC64 que levanta os abafadores, ressonância por simpatia (as cordas liberadas pelo pedal respondem ao movimento da ponte; só as cordas que já estão soando, não as 88), tampo "grand piano". Rhodes (tine + oitava + sino, mais agudos com a velocity), marimba, vibrafone e kalimba por parciais decrescentes (síntese modal) com caixa de madeira. 24 vozes.
- Patch `.eacoustic` ganhou `unison` e `sympathetic` (arquivos antigos continuam válidos); categorias novas "Piano & Keys" e "Mallets" com 8 patches de fábrica; editor troca os knobs (Strike pos, Hammer, Key noise, Unison, Sympathetic) e esconde rasgueado/articulação nos percutidos.
- Também: removidas as alocações na thread de áudio de `flush`/`assign`/`spread` (agora arrays fixos).
- Testado: `cargo test -p os-dsp --lib acoustic` (14), `cargo test -p eros-acoustic --features linked,editor` (8), clippy `-D warnings`, `cargo check -p os-app --all-targets`.
- NÃO testado: ouvir o som; piano real tem decaimento em dois estágios (aftersound) e 88 cordas simpáticas, ainda não modelados; vibrafone sem motor de tremolo.

### Eros Acoustic, fase 3: cordas friccionadas (violino, viola, violoncelo, contrabaixo)
- Motor 2: duas linhas de atraso (arco-ponte e arco-pestana) com a fricção stick-slip do arco (tabela de atrito), perda na ponte, afinação que desconta o atraso do filtro; 8 vozes. Velocity = velocidade do arco, aftertouch (pressão do canal) = pressão do arco, roda de modulação CC1 = vibrato, vibrato com entrada gradual, ataque e soltura do arco, ruído de crina, modo Legato (nota sobreposta desliza no mesmo arco) ou Poly. Corpos "violin" e "cello"; patches "Strings" (7 de fábrica). Campos do patch reaproveitados: Release, Bow pos, Pressure, Bow noise, Attack, Vib depth, Vib rate.
- Testado: `cargo test -p os-dsp --lib acoustic` (18: altura de 3 notas por instrumento, nota que dura e some ao soltar, pressão e vibrato audíveis, legato = 1 voz, poly = 2, 9 notas finitas, texto dos patches), `cargo test -p eros-acoustic --features linked,editor` (9), clippy `-D warnings`, `cargo check -p os-app --all-targets`, `cargo test -p os-session --features test-util --lib` (229).
- NÃO testado: ouvir o som (o timbre do arco precisa de ajuste de ouvido), dedilhado/posições do braço, articulações (spiccato, pizzicato, tremolo), seções de orquestra (várias vozes por nota).

## Eros Acoustic, fase 4: sopros e metais

- Motor 4 em `crates/os-dsp/src/acoustic.rs`: `WindVoice` com guias de onda (tubo + jato/palheta/lábios). Flauta (jato), clarinete e sax (palheta), trompete (lábios como ressonador). Afinação calibrada empiricamente (`FLUTE_K`, `TRUMPET_K`, `FLUTE_B`).
- Mod wheel = vibrato, aftertouch = sopro, modo Legato/Poly; 7 patches de fábrica na categoria "Winds & Brass"; `.eacoustic` guarda os mesmos campos.
- Editor: knobs de sopro (Embouchure, Reed / lip, Breath, Attack, vibrato), chip Legato/Poly, categoria no navegador; audição com notas próprias.
- Testado: `cargo test -p os-dsp --lib acoustic` (21 ✓), `eros-acoustic` com xvfb (10 ✓), clippy -D warnings, `cargo check -p os-app --all-targets`, `os-session --features test-util --lib` (229 ✓).
- Não testado/limites: sem audição humana nem host real; a flauta é ruidosa e o fundamental nem sempre é a linha mais forte; o sax em dó central tem o pico no 2º harmônico; sem overblowing/chaves de registro nem surdinas.

## Eros Chopper (sampler e slicer)

- Motor em `crates/os-dsp/src/chopper.rs`: três modos. Classic (cromático, loop Forward/Ping-pong com crossfade, ADSR, filtro SVF ZDF, glide, mono/poly), One-Shot (som inteiro de qualquer tecla; fade in/out, reverse, gate), Slice (fatias nas teclas a partir de C2/36). Corte por transientes (detector do repo + zero-cross), por grade 1/4, 1/8, 1/16 no BPM do som, ou em partes iguais. Sync segue o BPM do host (a velocidade muda, e o tom junto). Texto `.echop`.
- Time-stretch e pitch-shift independentes: `retimed()` usa o stretcher já existente. Roda na thread do editor, não ao vivo. A mudança fica gravada no som (as fatias e o BPM do som se ajustam). "Fit to host" estica para o BPM do host. Pitch ± mantém o tamanho.
- Plugin `plugins/eros-chopper` (VST3/CLAP, embutido no app): parâmetros do host gain, volume, pan, pitch, cutoff. O resto vai no estado como `.echop`. Botão "To .eaudio" grava `<pasta de dados>/eros-studio/chopper/*.eaudio` (compilado pelo codec do repo). O som é carregado por `os_engine::sample::load` (também lê `.eaudio`).
- Editor: forma de onda com zoom (roda do mouse, Shift move), marcadores arrastáveis de start/end/loop/fades, fatias coloridas e numeradas (clique toca, arrastar move a linha, duplo clique corta, botão direito remove), cabeça de reprodução, lista de arquivos, Save .echop.
- Testado: `cargo test -p os-dsp --lib chopper` (14), `eros-chopper` com xvfb (12: plugin, estado, arquivos gravados, editor), clippy `-D warnings`, `cargo check -p os-app --all-targets`, `os-session --features test-util --lib`. Forma de onda vista numa imagem renderizada.
- **"Dump to Piano Roll": não existe canal para o Piano Roll do host (sem Host Bridge).** Em vez disso o botão "Slices to MIDI file" grava um `.mid` com as fatias em ordem nas suas teclas, para importar num pattern. Não testei a importação desse `.mid` no Eros Studio.
- Não feito/limites: não ouvi nada; sem janela real nem mouse real; stretch/pitch não são em tempo real (precisam de um clique e travam a janela por um instante em sons longos); Sync muda o tom junto com a velocidade; sem teclado de computador no editor (sem digitar o BPM; use o knob ou Detect BPM); o BPM detectado vem só do tamanho do loop (palpite de compassos 4/4).

## Eros Craft, fase 1: o gerador (`crates/os-craft`)

- Crate novo, sem dependências, em Rust puro. `Idea::generate(Settings)` escreve quatro camadas (acordes, melodia, baixo, bateria) a partir de gênero (8), emoção (6), compassos (4/8/16), complexidade (tríades, sétimas, nonas, jazz), tônica e escala (ou a escala escolhida pela emoção/gênero), BPM e semente. Mesma semente dá a mesma ideia.
- Acordes empilhados em terças nos graus da escala (nome e numeral romano, com voice leading entre acordes; strum nos gêneros suaves; dominante de virada nas formas longas). Melodia em frases de 4 compassos (A, B, A', cadência na tônica), apoiada nos tons do acorde. Baixo de cada gênero (808 seguindo o bumbo, log drum sincopado, offbeat de house, baixo andante no jazz, etc.). Bateria com as teclas do kit de fábrica do Eros Drum (36 em diante), swing por gênero, rolls de hat no trap, viradas no fim das frases.
- `regenerate(camada, semente)` reescreve uma camada e deixa as outras como estão (a base do cadeado e do dado por camada).
- Testado: `cargo test -p os-craft` (9 testes: todas as combinações de gênero × emoção × complexidade ficam dentro dos compassos, melodia sempre na escala, baixo começa na fundamental do acorde, 808 segue o bumbo, house tem 4 no chão, determinismo, nomes dos acordes) e clippy `-D warnings`.
- Não testado: nunca ouvi o resultado. Os padrões são os convencionais de cada gênero, escritos do zero, e não garantem boa musicalidade.
- Ainda não existe: a janela, o botão no Channel Rack, o "Aplicar" (criar canais e notas), a análise de referência, a audição, o cadeado e o arrastar-e-soltar. É o que vem nas fases seguintes.

## Eros Craft, fase 2: janela, botão e "Apply" (`crates/os-app/src/craft_ui.rs`, `views/craft.rs`)

- Botão "Eros Craft" na barra de título do Channel Rack (antes do knob de swing; no tamanho padrão do rack ele ocupa o lugar do nome "Instruments", que some). Abre a janela flutuante (`Win::Craft`): gênero, emoção, escala (Auto), complexidade dos acordes, tônica, compassos, BPM (Auto ou de 5 em 5), blocos da progressão com nome e numeral romano, e uma linha por camada com Lock, escolha do som e "Write again".
- Lock: "Generate" escreve uma ideia nova mas mantém as camadas travadas (travar os acordes mantém a progressão e reescreve melodia e baixo em cima dela). "Write again" reescreve só aquela camada.
- Sons por camada: acordes e melodia são presets de fábrica do Eros Synth, o baixo é preset de fábrica do Eros Bass, a bateria é o kit de fábrica do Eros Drum. A escolha automática depende de gênero, emoção e tipo de baixo (`auto_sound`); um teste confere que todo nome existe nas listas de fábrica.
- "Apply to the project": cria 4 canais ("Craft Chords/Melody/Bass/Drums"), cada um no seu insert, com o estado do plugin montado por `eros_synth::state_json` / `eros_bass::state_json` (novo). Escreve as notas no pattern atual (ticks convertidos pelo PPQ do projeto) e, opcionalmente, ajusta o tempo. São 3 passos de desfazer ("Add channel", "Eros Craft", "Tempo"), não um.
- Efeitos "que já existem": "Mixer effects" põe nos inserts os efeitos nativos do motor: Reeverb 2 nos acordes, Delay 3 + Reeverb 2 na melodia, Soft Clipper nos baixos 808 e de synth, Limiter na bateria. São os efeitos padrão, sem ajuste por gênero.
- Testado: `cargo test -p os-app --lib craft` (5 ✓: nomes de sons existem, som automático dentro da lista, camada travada sobrevive, ciclo; e um teste de app que clica o botão do rack, gera, aplica, confere 4 canais/nomes/estado/notas/inserts distintos e desfaz tudo), `cargo test -p eros-bass --features linked` (6 ✓), clippy `-D warnings` em os-app, os-craft e eros-bass. Janela vista numa captura renderizada.
- Não testado: nunca ouvi o resultado nem abri o app com janela/mouse reais; o estado da bateria vai vazio (o Eros Drum usa o kit de fábrica quando está vazio, confirmado só pelo código); os efeitos entram com os valores padrão.
- Não existe (e fica registrado): Eros FX suite (EQ/Reverb/Delay/Clipper próprios), Host Bridge, ONNX, sincronia de tema, análise de áudio de referência, audição dentro da janela, arrastar e soltar MIDI por camada.

## Eros Craft, fase 3: som de referência

- Botão "Reference sound..." na janela do Craft (e arrastar um áudio para cima da janela). O som é decodificado por `os_engine::sample::load` (WAV, FLAC, Ogg, MP3, AIFF, M4A, WavPack) e só os primeiros 60 s são analisados.
- Análise (`craft_ui::analyse_reference`): BPM por `os_dsp::analysis::tempo`, tonalidade e modo por `os_dsp::analysis::key` (Krumhansl), brilho (energia da primeira diferença sobre a energia do sinal) e nível RMS.
- `suggest`: o BPM escolhe o gênero (até 92 Lofi, 105 Pop/R&B, 116 Amapiano, 130 House, acima Trap/Drill) e o modo mais o brilho escolhem a emoção. São regras simples, não um classificador. O resultado preenche tônica, escala (maior/menor), BPM, gênero e emoção, e já gera uma ideia; tudo pode ser mudado depois à mão.
- Testado: `cargo test -p os-app --lib craft` (9 ✓): acorde de Lá menor sintético dá A menor, cliques a 100 bpm dão ~100 bpm, as regras de sugestão e um WAV gravado em disco que vira referência pelo caminho real de carregamento; clippy `-D warnings`.
- Não testado: música real (só sons sintéticos); o caminho do diálogo de arquivo e o do arrastar-e-soltar com mouse real (só a função que ambos chamam); a análise roda na thread da janela, então um arquivo longo pode travar a interface por um instante. O BPM vem do detector do repo, dobrado/dividido para 60..180, então meios/dobros de tempo são comuns. Não há análise do espectro para escolher os sons das camadas.

## Eros Craft, fase 4: "Listen" (audição dentro da janela)

- Botões "Listen" e "Stop". O "Listen" renderiza a ideia offline (`craft_audition::render`) com os mesmos motores dos canais (Lego do Eros Synth para acordes e melodia, Bass do Eros Bass, DrumSynth com o kit de fábrica), a 44,1 kHz, com ganho por camada, `tanh` como teto e 1,5 s de cauda. Grava `<temp>/eros-studio/craft-audition.wav` e toca uma vez no stream de prévias do app. Não adiciona canal nem mexe no projeto.
- Os efeitos de mixer do "Apply" não entram na audição (soa mais seco do que depois de aplicado). O mixer de ganhos é fixo.
- A renderização roda na thread da janela: uma ideia de 16 compassos pode travar a interface por um instante antes de tocar.
- Testado: `cargo test -p os-app --lib craft` (12 ✓: a ideia renderiza com o comprimento certo, finita, sem estouro e não silenciosa; cabeçalho do WAV; "Listen" grava o arquivo e não cria canal); clippy `-D warnings`.
- Não testado: nunca ouvi o resultado, nem que o stream de prévias realmente toca esse arquivo num dispositivo de áudio (o sandbox não tem); o caminho é o mesmo do clique em amostras do navegador.

## Eros Craft, fase 5: MIDI por camada

- Cada linha de camada tem um botão "MIDI": abre o diálogo de salvar e grava aquela camada como `.mid` (formato 0, 480 por semínima, tempo da ideia, bateria no canal 10). Isto no lugar do arrastar-e-soltar para fora da janela, que o app não tem para nenhuma outra janela; o arquivo pode ser arrastado para o app depois (o app já importa `.mid` soltos).
- Testado: `cargo test -p os-app --lib craft` (13 ✓: as quatro camadas gravam, leem de volta com `os_smf::read` e têm as mesmas notas, teclas e canais); clippy `-D warnings`.
- Não testado: o diálogo de salvar com mouse real e a importação desses `.mid` no Eros Studio (só a leitura por `os_smf`).

## Correção no Eros Craft: os efeitos de mixer não faziam nada

- Erro meu, achado ao começar a suíte de FX: `new_slot("Fruity Reeverb 2")` (e Delay 3, Soft Clipper, Limiter) devolvia um slot com estado vazio, e o motor só cria o efeito quando o estado é válido (`effects::from_slot` dá `None` com estado vazio). O botão "Mixer effects" do Craft criava slots que nunca tocavam.
- Agora `os_engine::effects::default_state(nome)` devolve o estado de fábrica desses quatro (o Delay 3 vem em ping-pong sincronizado em colcheia, com feedback e wet moderados, para o eco se ouvir) e `new_slot` o usa. Testes: `os-engine --lib default_state_tests` (3 ✓: o motor aceita o estado, estado vazio não cria efeito, reverb e delay deixam cauda, limiter e clipper seguram um sinal alto) e o teste do Craft agora confere que cada slot criado vira um efeito do motor.
- Também corrige qualquer outro lugar que adicionasse esses quatro efeitos por `new_slot`.
- Correção ao que eu tinha escrito antes: o app tem efeitos nativos no motor (`crates/os-engine/src/effects`: EQ paramétrico, Limiter, Reeverb 2, Delay 3, Soft Clipper, Fast Dist, Balance, Stereo Enhancer, Chorus, Flanger, Phaser, Love Philter, Maximus, etc., recriações dos efeitos do FL), só que `builtin_effects()` está vazio neste fork, então não existem como plugins "Eros ..." na lista. O que não existe é a suíte nova dos prompts (Eros EQ de 24 bandas, Comp, Limiter true peak, Reverb FDN, Delay, Saturn, Clipper...).

## Eros EQ, fase 1: o motor (`crates/os-dsp/src/eq24.rs`)

- Até 24 bandas. Tipos: Bell, Low/High Shelf, Low/High Cut, Notch, Band Pass, Tilt. Cortes com declives de 6, 12, 18, 24, 36, 48, 72 e 96 dB/oct (seções Butterworth em cascata; as de ordem ímpar levam uma seção de 1ª ordem). Cada banda age em Stereo, Left, Right, Mid ou Side. Banda dinâmica: o ganho se move até `dyn_range_db` conforme o nível do que a banda filtra passa do limiar. Solo de banda (ouve só o passa-banda dela). Auto gain (média da resposta em 30 Hz..16 kHz, com peso maior nos graves, suavizada). Resposta em dB por banda e total para o desenho da curva.
- Coeficientes e estados em `f64`, tamanhos fixos, nada alocado ao processar. Coeficientes refeitos a cada 32 amostras nas bandas dinâmicas.
- Testado (`cargo test -p os-dsp --lib eq24`, 10 ✓; clippy `-D warnings`): ganho do Bell medido num seno, -3 dB no corner e declive certo para os 8 declives, High Cut espelhado, shelves/tilt/notch/band pass, Left/Right/Mid/Side só mexem no seu lado, banda dinâmica quieta não muda e alta cai perto do alcance, auto gain, solo, 24 bandas juntas estáveis, corte a 20 Hz com 96 dB/oct limpo.
- **Não feito:** modo "Natural Phase" (só existe o de latência zero, IIR de fase mínima); analisador FFT, janela, o plugin com parâmetros `band_N_*` e o registro no app vêm nas próximas fases do EQ.

## Eros EQ, fase 2: o plugin `plugins/eros-eq` e o registro

- Plugin VST3/CLAP (`audio-effect`, estéreo) com o motor `os_dsp::eq24`. Parâmetros do host com nomes limpos para a automação e para o assistente AUTO do mixer: `band_1_on`, `band_1_type`, `band_1_freq`, `band_1_gain`, `band_1_q`, `band_1_slope`, `band_1_place`, `band_1_dyn_range`, `band_1_dyn_thresh`, até `band_24_*` (216 parâmetros), mais `auto_gain`, `output` e `solo` (0 = nenhuma banda, 1..24). As 24 bandas começam desligadas e espalhadas de 30 Hz a 18 kHz; o plugin zerado é plano.
- Registrado como efeito embutido (`builtin_effects()`, o nome "Eros EQ", `EROS_EQ`), com página de ajuda na lista de plugins.
- Testado: `cargo test -p eros-eq --features linked` (3 ✓: nomes e contagem dos parâmetros, defaults planos, uma banda ligada pelos parâmetros muda a resposta e o segundo `fill` não muda nada), `os-session --features test-util --lib` (230 ✓, incluindo um teste novo: o Eros EQ está entre os efeitos embutidos, não entre os instrumentos, inicia e guarda/recarrega o estado), clippy `-D warnings` em eros-eq, os-session e os-app.
- Não testado: áudio passando pelo plugin no host (só o motor e os parâmetros separados); não há editor ainda, então o host mostra a lista de parâmetros; `AUTO` do mixer não foi mexido para usar o Eros EQ.
- Faltam no EQ: a janela com o analisador FFT, clicar/arrastar na curva e o painel da banda; o modo Natural Phase; o link `effects/eros-eq` do site não existe.

## Eros EQ: Depth por banda (como o Spatial EQ da RiverFlux Audio)

- Pedido do usuário: um controle de profundidade por banda, como o do Spatial EQ da RiverFlux Audio. Descrição usada (a do [artigo no Bedroom Producers Blog](https://bedroomproducersblog.com/2026/11/23/riverflux-audio-spatial-eq/), não o plugin): num reforço, mais Depth deixa aquela parte do som mais larga e mais ao fundo, com reflexões curtas de sala; num corte, Depth tira o corte do centro e o leva para os lados (em 100 % o centro fica intacto). Não vi nem ouvi o plugin deles; a implementação é minha.
- Motor (`eq24`): `Band::depth` 0..1, só nas bandas em Stereo. O que a banda acrescenta (ou tira) é separado em centro e lados. Corte: o centro leva `(1 - depth)` do corte. Reforço: o centro direto cai até 50 %, e uma linha de 4 reflexões de 3 a 19 ms, diferentes à esquerda e à direita e com o topo suavizado, devolve o resto em largura. As linhas são alocadas ao criar e ao mudar a taxa, nunca ao processar.
- Plugin: `band_N_depth` (0..100 %); agora são 10 parâmetros por banda (243 no total).
- Testado (`os-dsp --lib eq24`, 13 ✓; `eros-eq`, 3 ✓; clippy `-D warnings`): corte com Depth 0 / 50 % / 100 % (centro cortado, menos cortado, intacto; lados com o corte inteiro), reforço com Depth deixa um som mono com lados e menos centro direto, Depth não tem efeito em bandas Left/Right/Mid/Side, 24 bandas com Depth juntas estáveis.
- Não feito: a vista 3D (largura estéreo por frequência, girável) é parte do analisador da janela do EQ, que ainda não existe; o valor exato de Depth não foi ouvido, os números (50 %, taps, ganhos) são escolhas minhas e podem precisar de ajuste de ouvido.

## Eros EQ, fase 3: editor com analisador FFT 2D/3D

- Janela própria do plugin (`plugins/eros-eq/src/editor.rs`, feature `editor`, ligada no `os-app`). Gráfico de resposta ±24 dB com o espectro antes/depois (FFT de 4096, 192 bandas), picos marcados, curva da banda selecionada e curva total.
- Vista 3D: cascata de 40 quadros, cor do centro (azul) ao lado (laranja) conforme a largura estéreo; arrastar roda, duplo clique repõe.
- Interação: duplo clique cria banda (LowCut abaixo de 35 Hz, HighCut acima de 16 kHz, senão Bell), arrastar move frequência e ganho, roda do rato muda o Q, botão direito remove, duplo clique no nó repõe o ganho. Painel com tipo, inclinação, colocação, Solo e os 6 botões (Frequency, Gain, Q, Dyn range, Dyn thresh, Depth). Chips 2D/3D, Freeze, Auto gain, Output.
- `os-panel`: `Logic::{begin,set,end,edit,default_of}` e `Vals::{to_plain,to_norm,plain}` passaram a públicos.
- Testado: 10 testes do plugin (`xvfb-run cargo test -p eros-eq --features linked,editor`), clippy `-D warnings` em eros-eq/os-panel, `cargo check -p os-app --all-targets`; capturas de 2D e 3D inspecionadas.
- Não testado: numa janela real dentro da DAW, com áudio real a tocar; o 3D é a minha interpretação (não vi o original).
- Em falta: modo Natural Phase, assistente AUTO ainda não usa o Eros EQ, página do site `effects/eros-eq`.

## Eros EQ, fase 4: Natural Phase (o EQ fica fechado)

- `os_dsp::eq24::Phase {Zero, Natural}`. Zero latency = biquads RBJ normais. Natural = Bell, shelves e Tilt desenhados com os polos do protótipo analógico e o numerador casado com a magnitude analógica em DC, na frequência da banda e no Nyquist (método de Vicanek). Continua IIR, sem latência. Cortes, Notch e Band Pass não mudam.
- Teste: bell de 12 kHz/+12 dB a 48 kHz, erro máximo face à curva analógica 0,71 dB no Natural contra 4,5 dB no RBJ. Mais dois testes: ganho na frequência da banda e estabilidade (bell/shelves/tilt, 5 combinações), e acordo com o modo Zero nos graves.
- Plugin: parâmetro `natural` (id estável, agora 244 parâmetros), chip "Zero latency/Natural phase" no editor.
- Limite honesto: não é a fase natural do Pro-Q (que usa FIR de correção); é a magnitude analógica com fase mínima. Não há modo de fase linear.
- AUTO: o Auto-Mix/Auto-Master de hoje só mexe em volume, pan e largura, nunca em EQ, por isso não há nada a ligar. Os parâmetros do Eros EQ têm os nomes pedidos (`band_N_freq`, `_gain`, `_q`, `_type`, `_dyn_range`...), testados.
- A página `effects/eros-eq` é do wiki externo do projeto, que não está neste repositório: o link existe, a página não.
