// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! FILE ▸ Metadata & cover...: the release data the exported files carry (artist, album, ISRC, lyrics, the cover).
//! The form is `project_forms::Form::Release`; what it keeps is `Command::SetRelease` (one undo step). Painted by
//! `views::release_form`.

use std::path::PathBuf;

use crate::app::App;
use crate::dialog::{spans, Answer, Body, Field, Kind, Reply, Then};
use crate::keys::{Key, NamedKey};
use crate::project_forms::{FHit, Form};
use os_session::control::command::Command;
use os_session::release::{self, IsrcState};

/// The fields' labels, by their places in the form.
pub const LABELS: [&str; 12] = [
    "Artist", "Featuring", "Album", "Track number", "Year", "Producers", "Composers", "Mix engineer", "Label", "Copyright", "ISRC", "Lyrics",
];
pub const TITLE: &str = "Metadata & cover";
pub const ISRC: usize = 10;
pub const LYRICS: usize = 11;
/// What stands for a line break while the lyrics are one line of text.
const BREAK: &str = " / ";

/// What the cover becomes when the form is accepted.
#[derive(Debug, Clone, PartialEq)]
pub enum Cover {
    /// As it is.
    Keep,
    /// None.
    Clear,
    /// This file's picture.
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseForm {
    pub fields: Vec<Field>,
    pub focus: usize,
    pub cover: Cover,
    pub square: bool,
    /// Keep artist, producer, label, ISRC prefix and copyright as the defaults of new projects.
    pub remember: bool,
    /// The cover now: kind, size in pixels, bytes.
    pub picture: Option<(&'static str, u32, u32, usize)>,
    /// The tempo and key the files get (read only).
    pub bpm: String,
    pub key: String,
    /// The lyrics as first shown, to tell whether they were touched.
    shown_lyrics: String,
    /// The text of each field as first shown.
    first: Vec<String>,
}

impl ReleaseForm {
    pub fn new(p: &os_model::Project) -> ReleaseForm {
        let r = &p.release;
        let t = release::tags_of(p);
        let lyrics = r.lyrics.replace("\r\n", "\n").replace('\n', BREAK);
        let texts = [
            r.artist.clone(),
            r.featuring.clone(),
            r.album.clone(),
            r.track_no.map(|n| n.to_string()).unwrap_or_default(),
            r.year.map(|n| n.to_string()).unwrap_or_default(),
            r.producers.clone(),
            r.composers.clone(),
            r.mix_engineer.clone(),
            r.label.clone(),
            r.copyright.clone(),
            r.isrc.clone(),
            lyrics.clone(),
        ];
        let fields = texts
            .iter()
            .map(|s| {
                let mut f = Field::default();
                f.set(s);
                f
            })
            .collect();
        let picture = r.cover.as_ref().and_then(|c| release::picture(c).map(|(m, w, h)| (m, w, h, c.len())));
        ReleaseForm {
            fields,
            focus: 0,
            cover: Cover::Keep,
            square: r.cover_square,
            remember: false,
            picture,
            bpm: p.tempo.map(|b| format!("{b:.2}")).unwrap_or_default(),
            key: t.key,
            shown_lyrics: lyrics,
            first: texts.to_vec(),
        }
    }

    /// What is wrong with the fields, if anything.
    pub fn problem(&self) -> Option<&'static str> {
        for (i, what) in [(3, "The track number is a whole number."), (4, "The year is four digits.")] {
            let t = self.fields[i].text.trim();
            if !t.is_empty() && t.parse::<u32>().is_err() {
                return Some(what);
            }
        }
        let y = self.fields[4].text.trim();
        if !y.is_empty() && y.len() != 4 {
            return Some("The year is four digits.");
        }
        let isrc = self.fields[ISRC].text.trim();
        // A prefix kept from the defaults (`PT-ABC`) is not an error until it is touched.
        (isrc != self.first[ISRC].trim() && release::isrc_state(isrc) == IsrcState::Invalid).then_some("The ISRC is CC-XXX-YY-NNNNN: two letters, three letters or digits, two digits, five digits.")
    }

    /// The defaults of new projects become this form's artist, producers, label, ISRC prefix and copyright.
    fn remember_defaults(&self) {
        let st = crate::settings_file::store();
        let mut d = release::Defaults::load(&st);
        let t = |i: usize| self.fields[i].text.trim().to_string();
        (d.artist, d.producer, d.label, d.copyright) = (t(0), t(5), t(8), t(9));
        if let Some(i) = release::isrc(&t(ISRC)) {
            d.isrc_prefix = i[..6].to_string();
        }
        d.save(&st);
    }

    /// Whether the cover is not square (a store wants 1:1).
    pub fn not_square(&self) -> bool {
        self.picture.is_some_and(|(_, w, h, _)| w != h)
    }

    /// The command that makes the project as the form says: only what changed.
    pub fn command(&self) -> Command {
        let text = |i: usize| (self.fields[i].text.trim() != self.first[i].trim()).then(|| self.fields[i].text.trim().to_string());
        let num = |i: usize| text(i).map(|t| t.parse::<u32>().unwrap_or(0));
        let lyrics = (self.fields[LYRICS].text != self.shown_lyrics).then(|| self.fields[LYRICS].text.replace(BREAK, "\n"));
        let cover = match &self.cover {
            Cover::Keep => None,
            Cover::Clear => Some(String::new()),
            Cover::File(p) => Some(p.to_string_lossy().into_owned()),
        };
        Command::SetRelease {
            artist: text(0),
            featuring: text(1),
            album: text(2),
            producers: text(5),
            composers: text(6),
            mix_engineer: text(7),
            label: text(8),
            copyright: text(9),
            isrc: text(ISRC),
            lyrics,
            track: num(3),
            year: num(4),
            cover,
            cover_square: Some(self.square),
        }
    }
}

fn top(app: &mut App) -> Option<&mut ReleaseForm> {
    match &mut app.state.dialogs.last_mut()?.body {
        Body::Project(Form::Release(f)) => Some(f),
        _ => None,
    }
}

impl App {
    /// FILE ▸ Metadata & cover...
    pub fn open_release(&mut self) {
        let f = ReleaseForm::new(&self.state.session.project);
        self.show_form(Body::Project(Form::Release(Box::new(f))));
    }

    pub fn release_form_click(&mut self, h: FHit) -> Option<Reply> {
        let f = top(self)?;
        match h {
            FHit::Field(i) => f.focus = usize::from(i).min(f.fields.len() - 1),
            FHit::Check(1) => f.remember = !f.remember,
            FHit::Check(_) => f.square = !f.square,
            FHit::Skip => {
                f.cover = Cover::Clear;
                f.picture = None;
            }
            FHit::Folder => {
                self.release_cover_pick();
                return None;
            }
            FHit::Main => return self.release_form_accept(),
            _ => {}
        }
        self.invalidate();
        None
    }

    fn release_form_accept(&mut self) -> Option<Reply> {
        let p = top(self)?.problem();
        match p {
            None => Some(Reply::Button(Answer::Ok)),
            Some(p) => {
                self.tell(Kind::Warning, TITLE, spans(&[p]));
                None
            }
        }
    }

    pub fn release_form_key(&mut self, key: &Key, ctrl: bool, alt: bool) -> Option<Reply> {
        match key {
            Key::Named(NamedKey::Escape) => return Some(Reply::Button(Answer::Cancel)),
            Key::Named(NamedKey::Enter) => return self.release_form_accept(),
            _ => {}
        }
        let f = top(self)?;
        let n = f.fields.len();
        match key {
            Key::Named(NamedKey::Tab) => {
                f.focus = (f.focus + 1) % n;
                f.fields[f.focus].select_all();
            }
            _ => {
                let i = f.focus;
                f.fields[i].key(key, ctrl, alt);
            }
        }
        self.invalidate();
        None
    }

    /// The picture button: a file dialog for a PNG or a JPEG.
    fn release_cover_pick(&mut self) {
        use crate::filedlg::{FileDlg, Mode};
        let start = self.state.session.path.as_deref().and_then(std::path::Path::parent).map(std::path::Path::to_path_buf);
        let dlg = FileDlg::new(Mode::Open, "Cover picture", "cover", Then::ReleaseCover).filter("Picture (PNG, JPEG)", &["png", "jpg", "jpeg"]).start(start.as_deref());
        self.file_dialog(dlg);
    }

    /// The picker chose `path`: it is the cover when it is a PNG or a JPEG of at most 16 MB.
    pub fn release_cover_chosen(&mut self, path: PathBuf) {
        let bad = |app: &mut App, why: &str| app.tell(Kind::Warning, TITLE, spans(&[why]));
        let Ok(meta) = std::fs::metadata(&path) else { return bad(self, "That file cannot be read.") };
        if meta.len() > 16 * 1024 * 1024 {
            return bad(self, "The cover is at most 16 MB.");
        }
        let Ok(bytes) = std::fs::read(&path) else { return bad(self, "That file cannot be read.") };
        let Some((m, w, h)) = release::picture(&bytes) else { return bad(self, "The cover is a PNG or a JPEG picture.") };
        if let Some(f) = top(self) {
            f.picture = Some((m, w, h, bytes.len()));
            f.cover = Cover::File(path);
        }
        self.invalidate();
    }

    pub fn release_form_closed(&mut self, f: ReleaseForm, reply: Reply) {
        if reply != Reply::Button(Answer::Ok) {
            return;
        }
        if f.remember {
            f.remember_defaults();
        }
        let c = f.command();
        if let Err(e) = crate::control_ui::command(&mut self.state, "Release metadata", None, vec![c]) {
            self.tell(Kind::Warning, TITLE, spans(&[e.as_str()]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(app: &mut App) -> &mut ReleaseForm {
        top(app).expect("the form is on top")
    }

    #[test]
    fn the_form_keeps_its_fields_and_undoes() {
        let mut app = App::new(None);
        app.open_release();
        {
            let f = form(&mut app);
            f.fields[0].set("Ana");
            f.fields[4].set("2026");
            f.fields[ISRC].set("pt-abc-26-00001");
            f.fields[LYRICS].set("one / two");
        }
        let reply = app.release_form_click(FHit::Main);
        assert_eq!(reply, Some(Reply::Button(Answer::Ok)));
        let Some(Body::Project(Form::Release(f))) = app.state.dialogs.pop().map(|m| m.body) else { panic!("form") };
        app.release_form_closed(*f, Reply::Button(Answer::Ok));
        let r = &app.state.session.project.release;
        assert_eq!((r.artist.as_str(), r.year, r.lyrics.as_str()), ("Ana", Some(2026), "one\ntwo"));
        assert_eq!(os_session::release::tags_of(&app.state.session.project).isrc, "PT-ABC-26-00001");
        crate::history_ui::undo(&mut app.state);
        assert!(app.state.session.project.release.artist.is_empty());
    }

    #[test]
    fn remembered_defaults_fill_new_projects() {
        let mut app = App::new(None);
        app.open_release();
        {
            let f = form(&mut app);
            f.fields[0].set("Ana");
            f.fields[8].set("Eros Records");
            f.fields[ISRC].set("PT-ABC-26-00001");
            f.remember = true;
        }
        app.release_form_click(FHit::Main);
        let Some(Body::Project(Form::Release(f))) = app.state.dialogs.pop().map(|m| m.body) else { panic!("form") };
        app.release_form_closed(*f, Reply::Button(Answer::Ok));
        let d = release::Defaults::load(&crate::settings_file::store());
        assert_eq!((d.artist.as_str(), d.label.as_str(), d.isrc_prefix.as_str()), ("Ana", "Eros Records", "PT-ABC"));
        let mut p = os_model::Project::default();
        d.apply(&mut p);
        assert_eq!(p.release.artist, "Ana");
        // The prefix alone does not stop the form.
        let mut q = os_model::Project::default();
        d.apply(&mut q);
        assert!(ReleaseForm::new(&q).problem().is_none());
    }

    #[test]
    fn a_bad_isrc_or_year_stops_accept() {
        let mut app = App::new(None);
        app.open_release();
        form(&mut app).fields[ISRC].set("nope");
        assert_eq!(app.release_form_click(FHit::Main), None);
        assert_eq!(app.state.dialogs.len(), 2, "a warning over the form");
    }

    #[test]
    fn the_cover_must_be_a_picture() {
        let mut app = App::new(None);
        app.open_release();
        let dir = std::env::temp_dir().join(format!("eros-cover-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("a.png");
        std::fs::write(&bad, b"not a picture").unwrap();
        app.release_cover_chosen(bad);
        assert_eq!(app.state.dialogs.len(), 2, "a warning over the form");
        std::fs::remove_dir_all(&dir).ok();
    }
}
