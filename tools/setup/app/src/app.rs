//! The window. Same look as the disc converter.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke, Vec2};

use crate::make::{self, Failure, Job, Stage, Target};
use crate::extras::{self, Kind};
use crate::{result, text};

const BACKGROUND: Color32 = Color32::from_rgb(0x0b, 0x12, 0x30);
const PANEL: Color32 = Color32::from_rgb(0x10, 0x19, 0x3d);
const CARD: Color32 = Color32::from_rgb(0x16, 0x21, 0x4c);
const BORDER: Color32 = Color32::from_rgb(0x2d, 0x3d, 0x7a);
const ACCENT: Color32 = Color32::from_rgb(0x3d, 0x7b, 0xf5);
const ACCENT_LIGHT: Color32 = Color32::from_rgb(0x7f, 0xaf, 0xff);
const TEXT: Color32 = Color32::from_rgb(0xe8, 0xee, 0xff);
const MUTED: Color32 = Color32::from_rgb(0x9f, 0xac, 0xd4);
const GOOD: Color32 = Color32::from_rgb(0x5f, 0xd3, 0x9a);
const BAD: Color32 = Color32::from_rgb(0xff, 0x80, 0x8c);

enum Disc {
    None,
    Checking,
    /// Language of the disc, as the generator names it.
    Good(&'static str),
    Refused(String),
}

/// What a file dialog is for.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Disc,
    Voices,
    Languages,
    Folder,
}

enum Build {
    Idle,
    Running { job: Box<Job>, cancel: Arc<AtomicBool>, stage: Stage, started: Instant },
    Done(Box<Job>),
    Failed(Box<Job>, Failure),
}

enum Message {
    Checked(PathBuf, Result<&'static str, String>),
    Image(PathBuf),
    ExtraImages(Vec<PathBuf>),
    ExtraChecked(PathBuf, Result<extras::Disc, String>),
    Folder(PathBuf),
    Progress(Stage),
    Finished(Result<(), Failure>),
}

struct App {
    lang: text::Ui,
    iso: Option<PathBuf>,
    disc: Disc,
    target: Target,
    out: PathBuf,
    copy_disc: bool,
    split: bool,
    keep_logs: bool,
    /// Optional discs, one for each language or for the voices.
    extras: Vec<extras::Disc>,
    /// Optional discs being checked.
    checking: usize,
    /// Name and problem of the last optional disc refused.
    extra_refused: Option<(String, String)>,
    /// Free bytes where the game goes, looked up when the folder changes.
    free: Option<u64>,
    build: Build,
    closing: bool,
    play_error: Option<String>,
    dialog_open: Arc<AtomicBool>,
    send: Sender<Message>,
    receive: Receiver<Message>,
}

/// Next to the program; on a Mac, in the home folder.
fn default_folder() -> PathBuf {
    // macOS runs a downloaded application from a hidden read-only place, and guards the usual folders.
    if let Some(home) = std::env::var_os("HOME").filter(|_| cfg!(target_os = "macos")) {
        return PathBuf::from(home).join("OpenFayth");
    }
    let program = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from));
    program.unwrap_or_else(|| PathBuf::from(".")).join("OpenFayth")
}

/// The chosen folder if it is empty or already holds a game; else a folder of its own inside, so that the files
/// are not mixed with others.
fn game_folder(chosen: PathBuf) -> PathBuf {
    let empty = std::fs::read_dir(&chosen).map(|mut d| d.next().is_none()).unwrap_or(false);
    let ours = chosen.file_name().is_some_and(|n| n == "OpenFayth") || ["OpenFayth.exe", "OpenFayth.app", "openfayth.ini", "play.bat", "play.sh", "launch.sh", result::APK, make::LOG].iter().any(|f| chosen.join(f).is_file());
    if empty || ours {
        chosen
    } else {
        chosen.join("OpenFayth")
    }
}

impl App {
    fn new(ctx: &egui::Context, images: Vec<PathBuf>) -> App {
        style(ctx);
        let window = ctx.clone();
        crate::update::ask(move || window.request_repaint());
        let (send, receive) = channel();
        let out = default_folder();
        let mut app = App {
            lang: text::Ui::system(),
            iso: None,
            disc: Disc::None,
            target: Target::here(),
            free: make::free_space(&out),
            out,
            copy_disc: false,
            split: true,
            keep_logs: false,
            extras: Vec::new(),
            checking: 0,
            extra_refused: None,
            build: Build::Idle,
            closing: false,
            play_error: None,
            dialog_open: Arc::default(),
            send,
            receive,
        };
        let mut images = images.into_iter();
        if let Some(image) = images.next() {
            app.check(ctx, image);
        }
        images.for_each(|image| app.check_extra(ctx, image));
        app
    }

    fn check(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.iso = Some(path.clone());
        self.disc = Disc::Checking;
        self.build = Build::Idle;
        let (send, ctx) = (self.send.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = openfayth_generator::check_disc(&path).map(|d| d.language).map_err(|e| e.to_string());
            let _ = send.send(Message::Checked(path, result));
            ctx.request_repaint();
        });
    }

    fn check_extra(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.checking += 1;
        self.extra_refused = None;
        self.build = Build::Idle;
        let (send, ctx, lang) = (self.send.clone(), ctx.clone(), self.lang.discs());
        std::thread::spawn(move || {
            let result = extras::check(&path).map_err(|p| lang.problem(&p));
            let _ = send.send(Message::ExtraChecked(path, result));
            ctx.request_repaint();
        });
    }

    /// True for a disc in the language of the game's own disc.
    fn is_game_language(&self, disc: &extras::Disc) -> bool {
        matches!((&self.disc, disc.kind), (Disc::Good(own), Kind::European(l)) if format!("{l:?}") == *own)
    }

    fn job(&self) -> Job {
        let mut job = Job::new(self.iso.clone(), self.target, self.out.clone());
        job.copy_disc = self.copy_disc && self.target == Target::Handheld;
        job.split = self.split;
        job.extras = self.extras.clone();
        job.keep_logs = self.keep_logs;
        job
    }

    fn start(&mut self, ctx: &egui::Context, only_extras: bool) {
        let mut job = self.job();
        job.only_extras = only_extras;
        let cancel = Arc::new(AtomicBool::new(false));
        self.play_error = None;
        self.build = Build::Running { job: Box::new(job.clone()), cancel: cancel.clone(), stage: Stage::Unpacking(0.0), started: Instant::now() };
        let (send, ctx) = (self.send.clone(), ctx.clone());
        std::thread::spawn(move || {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                make::run(&job, &cancel, &mut |stage| {
                    let _ = send.send(Message::Progress(stage));
                    ctx.request_repaint();
                })
            }));
            let done = done.unwrap_or_else(|_| Err(Failure::Finish("internal error".into())));
            let _ = send.send(Message::Finished(done.map(drop)));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.receive.try_recv() {
            match message {
                Message::Checked(path, result) => {
                    if self.iso.as_ref() == Some(&path) {
                        self.disc = match result {
                            Ok(language) => Disc::Good(language),
                            Err(e) => Disc::Refused(e),
                        };
                        let kept = self.extras.iter().filter(|d| !self.is_game_language(d)).cloned().collect();
                        self.extras = kept;
                    }
                }
                Message::Image(path) => self.check(ctx, path),
                Message::ExtraImages(paths) => paths.into_iter().for_each(|p| self.check_extra(ctx, p)),
                Message::ExtraChecked(path, result) => {
                    self.checking -= 1;
                    let refused = match result {
                        Ok(disc) if self.is_game_language(&disc) => self.lang.same_language().to_string(),
                        Ok(disc) => {
                            self.extras.retain(|d| d.kind != disc.kind);
                            self.extras.push(disc);
                            continue;
                        }
                        Err(problem) => problem,
                    };
                    self.extra_refused = Some((path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned(), refused));
                }
                Message::Folder(chosen) => {
                    let folder = game_folder(chosen);
                    self.free = make::free_space(&folder);
                    self.out = folder;
                    self.build = Build::Idle;
                }
                Message::Progress(new) => {
                    if let Build::Running { stage, .. } = &mut self.build {
                        *stage = new;
                    }
                }
                Message::Finished(result) => {
                    let Build::Running { job, .. } = std::mem::replace(&mut self.build, Build::Idle) else { continue };
                    self.build = match result {
                        Ok(()) => Build::Done(job),
                        Err(f) => Build::Failed(job, f),
                    };
                    self.free = make::free_space(&self.out);
                    if self.closing {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }
    }

    /// Native dialogs block: each one runs in its own thread.
    fn dialog(&self, ctx: &egui::Context, pick: Pick) {
        if self.dialog_open.swap(true, Ordering::SeqCst) {
            return;
        }
        let title = match pick {
            Pick::Folder => self.lang.output(),
            Pick::Voices => self.lang.choose_voices(),
            Pick::Disc | Pick::Languages => self.lang.choose(),
        };
        let (send, ctx, open) = (self.send.clone(), ctx.clone(), self.dialog_open.clone());
        let start = self.out.parent().map(Path::to_path_buf);
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new().set_title(title);
            let message = if pick == Pick::Folder {
                let dialog = match start {
                    Some(s) => dialog.set_directory(s),
                    None => dialog,
                };
                dialog.pick_folder().map(Message::Folder)
            } else {
                let dialog = dialog.add_filter("ISO", &["iso", "ISO"]).add_filter("*", &["*"]);
                if pick == Pick::Disc {
                    dialog.pick_file().map(Message::Image)
                } else {
                    dialog.pick_files().map(Message::ExtraImages)
                }
            };
            if let Some(m) = message {
                let _ = send.send(m);
            }
            open.store(false, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
            let p = ui.painter();
            p.circle_filled(rect.center(), 16.0, ACCENT);
            p.circle_stroke(rect.center(), 9.0, Stroke::new(2.0, TEXT));
            p.circle_filled(rect.center(), 2.5, TEXT);
            ui.add_space(4.0);
            ui.label(RichText::new("OpenFayth Setup").size(23.0).strong().color(TEXT));
        });
        ui.add_space(2.0);
        ui.add(egui::Label::new(RichText::new(self.lang.subtitle()).color(MUTED)).wrap());
        if let Some(version) = crate::update::newer() {
            if ui.link(RichText::new(format!("{} OpenFayth {version}", self.lang.update_available())).strong().color(ACCENT_LIGHT)).clicked() {
                open_folder(Path::new(crate::update::PAGE));
            }
        }
    }

    fn disc_card(&mut self, ui: &mut egui::Ui, hovering: bool) {
        let lang = self.lang;
        card(ui, if hovering { ACCENT_LIGHT } else { BORDER }, |ui| {
            ui.label(RichText::new(lang.disc_title()).size(17.0).strong().color(TEXT));
            ui.horizontal_wrapped(|ui| {
                if ui.button(lang.choose()).clicked() {
                    self.dialog(ui.ctx(), Pick::Disc);
                }
                ui.label(RichText::new(lang.drop_hint()).color(MUTED));
            });
            if let Some(iso) = &self.iso {
                let name = iso.file_name().unwrap_or(iso.as_os_str()).to_string_lossy();
                ui.add(egui::Label::new(RichText::new(name).color(TEXT)).truncate()).on_hover_text(iso.display().to_string());
            }
            match &self.disc {
                Disc::None => {}
                Disc::Checking => status(ui, MUTED, lang.checking_image()),
                Disc::Good(language) => status(ui, GOOD, &lang.disc_ok(language)),
                Disc::Refused(detail) => {
                    status(ui, BAD, lang.disc_refused());
                    ui.add(egui::Label::new(RichText::new(detail).small().color(MUTED)).wrap());
                }
            }
        });
    }

    fn where_card(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let before = self.target;
        card(ui, BORDER, |ui| {
            ui.label(RichText::new(lang.where_title()).size(17.0).strong().color(TEXT));
            for target in [Target::Windows, Target::Linux, Target::Mac, Target::Handheld, Target::Android] {
                // The application of a Mac is only made there.
                if target == Target::Mac && Target::here() != Target::Mac {
                    continue;
                }
                let mut label = lang.target(target).to_string();
                if target == Target::here() {
                    label = format!("{label} ({})", lang.this_computer());
                }
                ui.radio_value(&mut self.target, target, label);
            }
            if self.target == Target::Handheld {
                ui.checkbox(&mut self.copy_disc, lang.copy_disc());
                if self.copy_disc {
                    ui.indent("split", |ui| ui.checkbox(&mut self.split, lang.split_disc()));
                }
            }
        });
        // Another choice asks for another build.
        if self.target != before {
            self.build = Build::Idle;
        }
    }

    fn extras_card(&mut self, ui: &mut egui::Ui) {
        let (lang, discs) = (self.lang, self.lang.discs());
        let mut removed = None;
        card(ui, BORDER, |ui| {
            ui.label(RichText::new(lang.extras_title()).size(17.0).strong().color(TEXT));
            ui.add(egui::Label::new(RichText::new(lang.extras_hint()).color(MUTED)).wrap());
            ui.add_space(4.0);
            let mut line = |ui: &mut egui::Ui, disc: &extras::Disc, label: &str| {
                ui.horizontal(|ui| {
                    if ui.small_button("×").clicked() {
                        removed = Some(disc.kind);
                    }
                    status(ui, GOOD, &format!("{label} ({})", discs.size(disc.size)));
                })
                .response
                .on_hover_text(disc.path.display().to_string());
            };
            ui.label(RichText::new(lang.voices()).strong().color(TEXT));
            match self.extras.iter().find(|d| d.kind == Kind::Japanese) {
                Some(disc) => line(ui, disc, &disc.path.file_name().unwrap_or(disc.path.as_os_str()).to_string_lossy()),
                None => {
                    if ui.button(lang.choose_voices()).clicked() {
                        self.dialog(ui.ctx(), Pick::Voices);
                    }
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new(lang.text_languages()).strong().color(TEXT));
            if let Disc::Good(language) = &self.disc {
                status(ui, GOOD, &format!("{} ({})", lang.language(language), lang.from_your_disc()));
            }
            for disc in &self.extras {
                if let Kind::European(language) = disc.kind {
                    line(ui, disc, discs.language_name(language));
                }
            }
            if ui.button(lang.add_language()).clicked() {
                self.dialog(ui.ctx(), Pick::Languages);
            }
            if self.checking > 0 {
                status(ui, MUTED, lang.checking_image());
            }
            if let Some((name, problem)) = &self.extra_refused {
                status(ui, BAD, &format!("{name}: {problem}"));
            }
            if self.target == Target::Android && !self.extras.is_empty() {
                ui.add(egui::Label::new(RichText::new(lang.phone_extras()).color(MUTED)).wrap());
            }
        });
        if let Some(kind) = removed {
            self.extras.retain(|d| d.kind != kind);
            self.build = Build::Idle;
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let ctx = ui.ctx().clone();
        let running = matches!(self.build, Build::Running { .. });
        ui.label(RichText::new(lang.output()).color(MUTED).size(13.0));
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!running, egui::Button::new(lang.change())).clicked() {
                    self.dialog(&ctx, Pick::Folder);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let shown = self.out.display().to_string();
                    ui.add(egui::Label::new(RichText::new(&shown).color(TEXT)).truncate()).on_hover_text(shown.clone());
                });
            });
        });
        ui.add_space(8.0);
        let mut retry = None;
        let mut forget = false;
        match &self.build {
            Build::Running { cancel, stage, started, .. } => {
                let cancelling = cancel.load(Ordering::Relaxed);
                let label = if cancelling { lang.cancelling().to_string() } else { lang.stage(*stage) };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(lang.elapsed(started.elapsed().as_secs())).color(MUTED));
                    });
                });
                let fraction = stage.fraction();
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_height(22.0)
                        .corner_radius(CornerRadius::same(6))
                        .fill(ACCENT)
                        .animate(true)
                        .text(RichText::new(format!("{} %", (fraction * 100.0).floor() as u32)).color(TEXT)),
                );
                if !matches!(stage, Stage::Updating(_)) {
                    ui.add(egui::Label::new(RichText::new(lang.long_wait()).small().color(MUTED)).wrap());
                }
                ui.add_space(8.0);
                if ui.add_enabled_ui(!cancelling, |ui| wide(ui, lang.cancel(), CARD, BORDER)).inner.clicked() {
                    cancel.store(true, Ordering::Relaxed);
                }
                ctx.request_repaint_after(Duration::from_millis(500));
                return;
            }
            Build::Done(job) => {
                egui::Frame::new()
                    .fill(Color32::from_rgb(0x10, 0x33, 0x3a))
                    .stroke(Stroke::new(1.0, GOOD))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(lang.ready()).size(20.0).strong().color(GOOD));
                        ui.horizontal(|ui| {
                            if job.target == Target::here() && ui.button(lang.play()).clicked() {
                                self.play_error = match result::play(&job.out, job.target) {
                                    Ok(mut child) => {
                                        std::thread::spawn(move || child.wait());
                                        None
                                    }
                                    Err(e) => Some(e.to_string()),
                                };
                            }
                            if ui.button(lang.open_folder()).clicked() {
                                open_folder(&job.out);
                            }
                        });
                        if let Some(e) = &self.play_error {
                            status(ui, BAD, e);
                        }
                    });
                return;
            }
            Build::Failed(job, failure) => {
                let color = if matches!(failure, Failure::Cancelled) { MUTED } else { BAD };
                ui.add(egui::Label::new(RichText::new(lang.failure(failure)).color(color)).wrap());
                let log = job.log_file();
                if !matches!(failure, Failure::Cancelled) && log.is_file() {
                    ui.add(egui::Label::new(RichText::new(format!("{} {}", lang.full_log(), log.display())).small().color(MUTED)).wrap())
                        .on_hover_text(log.display().to_string());
                }
                ui.horizontal(|ui| {
                    if ui.button(lang.try_again()).clicked() {
                        retry = Some(job.only_extras);
                    }
                    if ui.button(lang.open_folder()).clicked() {
                        open_folder(&job.out);
                    }
                    if job.work.is_dir() && ui.button(lang.delete_temporary()).clicked() {
                        forget = true;
                    }
                });
                ui.add_space(6.0);
            }
            Build::Idle => {
                if let Some(free) = self.free {
                    let need = make::space_needed(&self.job());
                    let color = if free < need { BAD } else { MUTED };
                    ui.add(egui::Label::new(RichText::new(lang.space(need, free)).small().color(color)).wrap());
                }
                let ready = matches!(self.disc, Disc::Good(_)) && self.checking == 0 && self.free.is_none_or(|f| f >= make::space_needed(&self.job()));
                let fill = if ready { ACCENT } else { CARD };
                if ui.add_enabled_ui(ready, |ui| wide(ui, lang.create(), fill, fill)).inner.clicked() {
                    self.start(&ctx, false);
                }
                let present = self.out.join(self.target.program()).is_file() || self.out.join(result::launcher_name(self.target)).is_file();
                if present && !self.extras.is_empty() && self.checking == 0 && ui.button(lang.only_extras()).clicked() {
                    self.start(&ctx, true);
                }
            }
        }
        if forget {
            if let Build::Failed(job, _) = &self.build {
                let _ = make::remove_work(&job.work);
            }
            self.free = make::free_space(&self.out);
            self.build = Build::Idle;
        }
        if let Some(only_extras) = retry.filter(|&only| only || matches!(self.disc, Disc::Good(_))) {
            self.start(&ctx, only_extras);
        }
    }
}

fn card(ui: &mut egui::Ui, border: Color32, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui);
        });
}

fn status(ui: &mut egui::Ui, color: Color32, message: &str) {
    ui.horizontal_top(|ui| {
        let (dot, _) = ui.allocate_exact_size(Vec2::new(10.0, 18.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 4.5, color);
        ui.add(egui::Label::new(RichText::new(message).color(color)).wrap());
    });
}

/// A button across the window, its label centred.
fn wide(ui: &mut egui::Ui, label: &str, fill: Color32, border: Color32) -> egui::Response {
    let button = egui::Button::new(RichText::new(label).size(17.0).strong().color(TEXT))
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8));
    ui.add_sized([ui.available_width(), 42.0], button)
}

/// Opens a folder, or a page in the browser.
fn open_folder(folder: &Path) {
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    // Reap the child so that it does not linger.
    if let Ok(mut child) = std::process::Command::new(program).arg(folder).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals = egui::Visuals::dark();
        s.visuals.panel_fill = BACKGROUND;
        s.visuals.window_fill = PANEL;
        s.visuals.extreme_bg_color = Color32::from_rgb(0x07, 0x0c, 0x22);
        s.visuals.widgets.noninteractive.fg_stroke.color = TEXT;
        s.visuals.widgets.noninteractive.bg_stroke.color = BORDER;
        for w in [&mut s.visuals.widgets.inactive, &mut s.visuals.widgets.hovered, &mut s.visuals.widgets.active] {
            w.fg_stroke.color = TEXT;
            w.corner_radius = CornerRadius::same(6);
        }
        s.visuals.widgets.inactive.weak_bg_fill = BORDER;
        s.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x3a, 0x50, 0x9c);
        s.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT_LIGHT);
        s.visuals.widgets.active.weak_bg_fill = ACCENT;
        s.visuals.selection.bg_fill = ACCENT;
        s.spacing.button_padding = Vec2::new(14.0, 6.0);
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.interaction.selectable_labels = false;
        for (style, size) in [(egui::TextStyle::Body, 15.0), (egui::TextStyle::Button, 15.0), (egui::TextStyle::Small, 12.0)] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        let (dropped, hovering, close) = ctx.input(|i| {
            let dropped: Vec<PathBuf> = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
            (dropped, !i.raw.hovered_files.is_empty(), i.viewport().close_requested())
        });
        let running = matches!(self.build, Build::Running { .. });
        // The game's disc first, then the optional ones.
        for path in dropped.into_iter().filter(|_| !running) {
            if matches!(self.disc, Disc::None | Disc::Refused(_)) {
                self.check(&ctx, path);
            } else {
                self.check_extra(&ctx, path);
            }
        }
        // Closing during a build cancels it first, so that nothing keeps running.
        if close {
            if let Build::Running { cancel, .. } = &self.build {
                cancel.store(true, Ordering::Relaxed);
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }

        egui::Panel::bottom("footer")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(22, 14)))
            .show(ui, |ui| self.footer(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(Margin::symmetric(22, 16)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    self.header(ui);
                    ui.add_space(12.0);
                    let running = matches!(self.build, Build::Running { .. });
                    ui.add_enabled_ui(!running, |ui| {
                        self.disc_card(ui, hovering);
                        ui.add_space(8.0);
                        self.where_card(ui);
                        ui.add_space(8.0);
                        self.extras_card(ui);
                        ui.add_space(8.0);
                        card(ui, BORDER, |ui| {
                            ui.label(RichText::new(self.lang.logs_title()).size(17.0).strong().color(TEXT));
                            ui.checkbox(&mut self.keep_logs, self.lang.keep_logs());
                            ui.add(egui::Label::new(RichText::new(self.lang.logs_hint()).color(MUTED)).wrap());
                        });
                    });
                });
            });
    }
}

/// A plain disc drawn by the program.
fn icon() -> egui::IconData {
    const N: u32 = 64;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let d = (x as f32 - 31.5).hypot(y as f32 - 31.5);
            let c = if d > 31.0 { Color32::TRANSPARENT } else if d < 4.0 || (13.0..18.0).contains(&d) { TEXT } else { ACCENT };
            rgba.extend(c.to_array());
        }
    }
    egui::IconData { rgba, width: N, height: N }
}

/// winit stops the program if this library is missing from an X11 session: then leave the choice to it.
#[cfg(target_os = "linux")]
fn x11_keyboard_library() -> bool {
    #[link(name = "dl")]
    extern "C" {
        fn dlopen(file: *const std::ffi::c_char, mode: i32) -> *mut std::ffi::c_void;
    }
    const RTLD_NOW: i32 = 2;
    // SAFETY: a constant, nul-terminated name; the handle is deliberately kept.
    !unsafe { dlopen(c"libxkbcommon-x11.so.0".as_ptr(), RTLD_NOW) }.is_null()
}

pub fn run(images: Vec<PathBuf>) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OpenFayth Setup")
            .with_app_id("openfayth-setup")
            .with_inner_size([720.0, 860.0])
            .with_min_inner_size([620.0, 620.0])
            .with_icon(icon()),
        ..Default::default()
    };
    // Files can only be dropped on an X11 window (winit has no drag and drop on Wayland): use XWayland when present.
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) && x11_keyboard_library() {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_x11();
        }));
    }
    eframe::run_native("openfayth-setup", options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, images)))))
        .map_err(|e| e.to_string())
}
