//! The question after a crash of the game: where it was, and whether to send a report (`stl_core::crashes`). Nothing leaves the computer
//! before "Send" is clicked, and what would be sent can be looked at first.

use super::*;
use crate::site_i18n::{t, ta};
use stl_core::bucket;
use stl_core::crashes::{self, Crash, New, Scrubber, Verdict};

#[derive(Default)]
enum Phase {
    #[default]
    Asking,
    /// the report is being made or sent
    Busy(Receiver<Result<(), Failure>>),
    Sent,
    /// (what to say, where a copy of the report was put)
    Failed(String, Option<PathBuf>),
}

struct Failure {
    /// the site does not take crash reports (now)
    closed: bool,
    text: String,
    copy: Option<PathBuf>,
}

pub struct Shown {
    crash: std::sync::Arc<Crash>,
    words: String,
    stop_asking: bool,
    phase: Phase,
    /// "See what is sent": the folder the report is being written to
    preview: Option<Receiver<Result<PathBuf, String>>>,
    preview_error: Option<String>,
}

#[derive(Default)]
pub struct CrashUi {
    looking: Option<Receiver<Option<Crash>>>,
    shown: Option<Shown>,
}

/// Looks for a new crash; one still being written is waited for, up to about half a minute.
fn look(data_dir: PathBuf, ask: bool, pause: Duration) -> Option<Crash> {
    std::thread::sleep(pause);
    for _ in 0..15 {
        match crashes::take_new(&data_dir, ask) {
            Ok(New::Crash(folder)) => return Some(crashes::read(&folder, &plugins::list().map(|p| p.0).unwrap_or_default())),
            Ok(New::Writing) => std::thread::sleep(Duration::from_secs(2)),
            Ok(New::None) | Err(_) => return None,
        }
    }
    None
}

fn make(c: &Crash, words: &str) -> anyhow::Result<crashes::Report> {
    crashes::report(c, words, stl_core::selfupdate::current_version(), &Scrubber::for_this_computer())
}

impl App {
    /// On the start of the window, and when the game has closed (`pause`: it may still be writing its report then).
    pub fn look_for_crash(&mut self, pause: Duration) {
        let Ok(g) = &self.game else { return };
        if self.crash.looking.is_some() || !self.running.is_empty() {
            return;
        }
        let (dir, ask) = (g.data_dir.clone(), self.store.ask_crash_reports != Some(false));
        let (tx, rx) = channel();
        self.crash.looking = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(look(dir, ask, pause));
        });
    }

    /// Development: the question for this crash folder (`--crash=<folder>`), without noting it as asked.
    pub fn show_crash(&mut self, folder: PathBuf) {
        let (tx, rx) = channel();
        self.crash.looking = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Some(crashes::read(&folder, &plugins::list().map(|p| p.0).unwrap_or_default())));
        });
    }

    pub fn drain_crash(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.crash.looking {
            match rx.try_recv() {
                Ok(found) => {
                    self.crash.looking = None;
                    // a question still open stays: the newer crash has been noted as asked, and its folder is there
                    if let (Some(c), None) = (found, &self.crash.shown) {
                        self.crash.shown = Some(Shown { crash: std::sync::Arc::new(c), words: String::new(), stop_asking: false, phase: Phase::Asking, preview: None, preview_error: None });
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.crash.looking = None,
                Err(_) => ctx.request_repaint_after(Duration::from_millis(500)),
            }
        }
        let lang = self.lang;
        let Some(s) = &mut self.crash.shown else { return };
        if let Phase::Busy(rx) = &s.phase {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    let _ = crashes::note(&s.crash.folder, "sent");
                    s.phase = Phase::Sent;
                }
                Ok(Err(f)) => {
                    let text = if f.closed { t(lang, "crash.closed").to_string() } else { ta(lang, "crash.failed", &[&f.text]) };
                    s.phase = Phase::Failed(text, f.copy);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => s.phase = Phase::Failed(ta(lang, "crash.failed", &["?"]), None),
                Err(_) => ctx.request_repaint_after(Duration::from_millis(200)),
            }
        }
        if let Some(rx) = &s.preview {
            match rx.try_recv() {
                Ok(r) => {
                    s.preview = None;
                    match r {
                        Ok(dir) => show_in_explorer(&mods::Place::Folder(dir)),
                        Err(e) => s.preview_error = Some(e),
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => s.preview = None,
                Err(_) => ctx.request_repaint_after(Duration::from_millis(200)),
            }
        }
    }

    pub fn crash_sheet(&mut self, ctx: &egui::Context) {
        let lang = self.lang;
        let Some(s) = &mut self.crash.shown else { return };
        let c = s.crash.clone();
        let (mut send, mut decline, mut close, mut look_at) = (false, false, false, false);
        let mut open_copy = None;
        egui::Modal::new(egui::Id::new("crash")).frame(Self::sheet_frame()).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(RichText::new(t(lang, "crash.title")).size(22.0).family(bold()));
            ui.label(RichText::new(if c.game_version.is_empty() { c.when.clone() } else { format!("{} · Stellaris {}", c.when, c.game_version) }).size(12.5).color(SECONDARY));
            ui.add_space(12.0);
            glass(ui, 12.0, 14.0, |ui| {
                let line = match &c.verdict {
                    Verdict::InPlugin(p) => ta(lang, "crash.in_plugin", &[p]),
                    Verdict::NearPlugin(m, p) => ta(lang, "crash.near_plugin", &[m, p]),
                    Verdict::InGame => t(lang, "crash.in_game").to_string(),
                    Verdict::InModule(m) => ta(lang, "crash.in_module", &[m]),
                    Verdict::Unknown => t(lang, "crash.unknown").to_string(),
                };
                ui.label(line);
                if c.code != 0 {
                    let place = c.place.as_ref().map(|p| format!(" · {p}")).unwrap_or_default();
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("0x{:08X} {}{place}", c.code, crashes::code_name(c.code))).size(12.0).color(SECONDARY));
                }
            });
            ui.add_space(12.0);
            match &s.phase {
                Phase::Sent => {
                    ui.label(RichText::new(t(lang, "crash.sent")).color(GREEN));
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = pill_button(ui, t(lang, "link.close"), ButtonStyle::Filled(BLUE), true).clicked();
                    });
                    return;
                }
                Phase::Busy(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t(lang, "crash.sending"));
                    });
                    return;
                }
                Phase::Asking | Phase::Failed(..) => {}
            }
            ui.label(t(lang, "crash.ask"));
            ui.add_space(4.0);
            ui.label(RichText::new(t(lang, "crash.holds")).size(12.5).color(SECONDARY));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                look_at = theme::text_link(ui, t(lang, "crash.see"), 13.0).clicked() && s.preview.is_none();
                if s.preview.is_some() {
                    ui.spinner();
                }
            });
            if let Some(e) = &s.preview_error {
                ui.label(RichText::new(e).size(12.5).color(RED));
            }
            ui.add_space(10.0);
            theme::text_field(ui, &mut s.words, t(lang, "crash.words"), 520.0);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                switch(ui, &mut s.stop_asking);
                ui.label(t(lang, "crash.never"));
            });
            if let Phase::Failed(text, copy) = &s.phase {
                ui.add_space(10.0);
                ui.label(RichText::new(text).size(12.5).color(RED));
                if let Some(p) = copy {
                    if theme::text_link(ui, t(lang, "crash.copy"), 13.0).clicked() {
                        open_copy = Some(p.clone());
                    }
                }
            }
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                send = pill_button(ui, t(lang, if matches!(s.phase, Phase::Failed(..)) { "crash.again" } else { "crash.send" }), ButtonStyle::Filled(BLUE), true).clicked();
                decline = pill_button(ui, t(lang, "crash.dont"), ButtonStyle::Plain(SECONDARY), true).clicked();
            });
        });
        if let Some(p) = open_copy {
            show_in_explorer(&mods::Place::File(p));
        }
        if look_at {
            let (tx, rx) = channel();
            s.preview = Some(rx);
            s.preview_error = None;
            let words = s.words.clone();
            std::thread::spawn(move || {
                let made = make(&c, &words).and_then(|r| {
                    let dir = crashes::preview_dir(&c.folder)?;
                    r.write_to(&dir)?;
                    Ok(dir)
                });
                let _ = tx.send(made.map_err(|e| format!("{e:#}")));
            });
        } else if send {
            let (tx, rx) = channel();
            let words = s.words.clone();
            s.phase = Phase::Busy(rx);
            std::thread::spawn(move || {
                let result = make(&c, &words).map_err(|e| Failure { closed: false, text: format!("{e:#}"), copy: None }).and_then(|r| {
                    r.send().map_err(|e| Failure {
                        closed: e.downcast_ref::<bucket::Stop>().is_some(),
                        text: format!("{e:#}"),
                        // the user meant to hand it over: a copy to attach somewhere else
                        copy: crashes::preview_dir(&c.folder).ok().map(|d| d.with_extension("zip")).filter(|p| r.save_zip(p).is_ok()),
                    })
                });
                let _ = tx.send(result);
            });
        }
        let stop = s.stop_asking;
        if decline {
            let _ = crashes::note(&s.crash.folder, "declined");
        }
        if decline || close {
            self.crash.shown = None;
            if stop {
                self.store.ask_crash_reports = Some(false);
                self.save();
            }
        }
    }

    /// The switch in Settings.
    pub fn crash_setting(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let mut ask = self.store.ask_crash_reports != Some(false);
        let mut changed = false;
        glass(ui, 16.0, 0.0, |ui| {
            let mut rows = Rows::new();
            rows.row(ui, 48.0, 46.0, false, |ui| {
                ui.label(t(lang, "crash.setting"));
            }, |ui| {
                changed = switch(ui, &mut ask).changed();
            });
        });
        theme::footnote(ui, t(lang, "crash.setting_hint"));
        if changed {
            self.store.ask_crash_reports = if ask { None } else { Some(false) };
            self.save();
        }
    }
}
