use crate::api::{Client, Credentials, KeyKind, Revoked};
use crate::config::{self, Settings};
use crate::data::{Data, fetch};
use crate::review::{self, Cycle, Decision, Item, Kind, Rules};
use crate::theme::{self, Role, chip, dialog, field_label};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Show {
    All,
    Attention,
    Undecided,
}

pub enum Msg {
    Connected(Result<Client, String>),
    Loaded(Data),
    Applied(String, Result<Revoked, String>),
    Info(String),
    Error(String),
    Reload,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

pub struct Account {
    pub open: bool,
    pub key: String,
    pub error: Option<String>,
    pub busy: bool,
}

pub struct App {
    pub settings: Settings,
    pub client: Option<Arc<Mutex<Client>>>,
    pub account: Account,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub ctx: egui::Context,
    pub busy: usize,

    pub items: Vec<Item>,
    pub missing: Vec<String>,
    pub agent_count: usize,
    pub cycle: Cycle,
    pub rules: Rules,
    pub show: Show,
    pub kind: Option<Kind>,
    pub search: String,
    pub open: Option<String>,
    pub confirm_apply: bool,
    pub confirm_new: bool,
    pub log: Vec<(String, bool)>,
    pub toast: Option<Toast>,
    sized: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let settings = Settings::load();
        theme::apply(&cc.egui_ctx, settings.seed, settings.dark);
        let (tx, rx) = channel();
        let mut app = Self {
            settings,
            client: None,
            account: Account { open: false, key: String::new(), error: None, busy: false },
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            busy: 0,
            items: vec![],
            missing: vec![],
            agent_count: 0,
            cycle: config::load_cycle(),
            rules: Rules::default(),
            show: Show::All,
            kind: None,
            search: String::new(),
            open: None,
            confirm_apply: false,
            confirm_new: false,
            log: vec![],
            toast: None,
            sized: false,
        };
        let env_key = std::env::var("ONECLAW_API_KEY").ok().filter(|k| !k.trim().is_empty());
        match env_key.or_else(|| (app.settings.remember && !app.settings.api_key.is_empty()).then(|| app.settings.api_key.clone())) {
            Some(k) => app.connect(k, false),
            None => app.account.open = true,
        }
        app
    }

    pub fn info(&mut self, t: impl Into<String>) {
        self.toast = Some(Toast { text: t.into(), error: false, at: Instant::now() });
    }

    pub fn error(&mut self, t: impl Into<String>) {
        self.toast = Some(Toast { text: t.into(), error: true, at: Instant::now() });
    }

    pub fn connect(&mut self, key: String, from_form: bool) {
        if from_form {
            self.settings.api_key = if self.settings.remember { key.trim().to_string() } else { String::new() };
            self.settings.save();
        }
        self.account.busy = true;
        self.account.error = None;
        let creds = Credentials {
            base_url: std::env::var("ONECLAW_BASE_URL").unwrap_or_else(|_| self.settings.base_url.trim().to_string()),
            kind: if key.trim().starts_with("ocv_") { KeyKind::Agent } else { self.settings.kind },
            api_key: key.trim().to_string(),
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let mut c = Client::new(creds);
            let r = c.login().map(|_| c);
            let _ = tx.send(Msg::Connected(r));
            ctx.request_repaint();
        });
    }

    pub fn bg(&mut self, f: impl FnOnce(&mut Client) -> Vec<Msg> + Send + 'static) {
        let Some(c) = self.client.clone() else { return };
        self.busy += 1;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let msgs = f(&mut c.lock().unwrap());
            for m in msgs {
                let _ = tx.send(m);
            }
            let _ = tx.send(Msg::Info(String::new()));
            ctx.request_repaint();
        });
    }

    pub fn reload(&mut self) {
        self.bg(|c| match fetch(c) {
            Ok(d) => vec![Msg::Loaded(d)],
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn decide(&mut self, key: &str, d: Decision) {
        let e = self.cycle.entries.entry(key.to_string()).or_default();
        e.decision = if e.decision == d { Decision::Undecided } else { d };
        e.at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        config::save_cycle(&self.cycle);
    }

    pub fn set_note(&mut self, key: &str, note: String) {
        self.cycle.entries.entry(key.to_string()).or_default().note = note;
        config::save_cycle(&self.cycle);
    }

    /// take the suggestion for everything still undecided
    pub fn accept_suggestions(&mut self) {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        for i in self.items.iter().filter(|i| !i.inert) {
            let e = self.cycle.entries.entry(i.key.clone()).or_default();
            if e.decision == Decision::Undecided {
                e.decision = i.suggest();
                e.at = now.clone();
            }
        }
        config::save_cycle(&self.cycle);
    }

    pub fn apply(&mut self) {
        let todo: Vec<(String, Kind, String)> = review::to_apply(&self.items, &self.cycle).iter().map(|i| (i.key.clone(), i.kind, i.id.clone())).collect();
        self.bg(move |c| {
            let mut out: Vec<Msg> = todo.into_iter().map(|(key, kind, id)| Msg::Applied(key, crate::cli::revoke_one(c, kind, &id))).collect();
            out.push(Msg::Reload);
            out
        });
    }

    pub fn new_cycle(&mut self) {
        self.cycle = Cycle { started: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true), ..Default::default() };
        config::save_cycle(&self.cycle);
        self.log.clear();
        self.info("New review cycle started");
    }

    pub fn export(&mut self) {
        let r = review::report(&self.items, &self.cycle, &format!("{} agents", self.agent_count), chrono::Utc::now());
        let dir = directories::UserDirs::new().and_then(|u| u.download_dir().map(|d| d.to_path_buf()).or_else(|| Some(u.home_dir().to_path_buf()))).unwrap_or_else(|| ".".into());
        let p = dir.join(format!("1claw-access-review-{}.md", chrono::Local::now().format("%Y-%m-%d")));
        match std::fs::write(&p, r) {
            Ok(_) => {
                let shown = directories::UserDirs::new().and_then(|u| p.strip_prefix(u.home_dir()).ok().map(|r| format!("~/{}", r.display()))).unwrap_or_else(|| p.display().to_string());
                self.info(format!("Report saved to {shown}"));
            }
            Err(e) => self.error(e.to_string()),
        }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Connected(Ok(c)) => {
                self.client = Some(Arc::new(Mutex::new(c)));
                self.account = Account { open: false, key: String::new(), error: None, busy: false };
                self.reload();
            }
            Msg::Connected(Err(e)) => {
                self.account.busy = false;
                self.account.error = Some(e);
                self.account.open = true;
            }
            Msg::Loaded(d) => {
                self.items = d.items(self.rules);
                self.missing = d.missing.clone();
                self.agent_count = d.agents.len();
            }
            Msg::Applied(key, r) => {
                let name = self.items.iter().find(|i| i.key == key).map(|i| format!("{} {}", i.kind.label(), i.name)).unwrap_or(key.clone());
                match r {
                    Ok(x) => {
                        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                        self.cycle.entries.entry(key).or_default().applied = Some(if x == Revoked::Queued { "queued".into() } else { now });
                        self.log.push((format!("{} {name}", if x == Revoked::Queued { "queued for approval:" } else { "revoked:" }), false));
                    }
                    Err(e) => self.log.push((format!("failed: {name}: {e}"), true)),
                }
                config::save_cycle(&self.cycle);
            }
            Msg::Info(s) if s.is_empty() => self.busy = self.busy.saturating_sub(1),
            Msg::Info(s) => self.info(s),
            Msg::Error(e) => self.error(e),
            Msg::Reload => self.reload(),
        }
    }

    // --- chrome ---

    fn top_bar(&mut self, ctx: &egui::Context) {
        let sc = theme::scheme(ctx);
        egui::TopBottomPanel::top("top")
            .show_separator_line(false)
            .exact_height(60.0)
            .frame(sc.panel(sc.surface_container_low).inner_margin(Margin::symmetric(16, 0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    theme::icon_tile(ui, &sc, "🛡", 36.0);
                    ui.label(RichText::new("Access Review").size(19.0).color(sc.on_surface));
                    ui.label(RichText::new("for 1Claw").color(sc.on_surface_variant));
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button(RichText::new("🎨").size(16.0).color(sc.on_surface_variant), |ui| self.palette_menu(ui, ctx));
                        if self.client.is_some() {
                            let b = egui::Button::new(RichText::new("✔  1Claw connected").color(sc.on_success_container))
                                .fill(sc.success_container)
                                .corner_radius(CornerRadius::same(18))
                                .min_size(egui::vec2(0.0, 34.0));
                            if ui.add(b).clicked() {
                                self.account.open = true;
                            }
                            if ui.add(sc.text_button("⟳", sc.on_surface_variant)).on_hover_text("Reload (F5)").clicked() {
                                self.reload();
                            }
                        } else if ui.add(sc.filled("🔑  Connect 1Claw").min_size(egui::vec2(0.0, 36.0))).clicked() {
                            self.account.open = true;
                        }
                        if self.busy > 0 || self.account.busy {
                            ui.add(egui::Spinner::new().color(sc.primary));
                        }
                    });
                });
            });
    }

    fn palette_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let sc = theme::scheme(ctx);
        ui.label(RichText::new("Color").small().color(sc.on_surface_variant));
        ui.horizontal(|ui| {
            for (seed, name) in theme::SEEDS {
                let c = Color32::from_rgb(seed[0], seed[1], seed[2]);
                if theme::swatch(ui, c, *seed == self.settings.seed, sc.on_surface).on_hover_text(*name).clicked() {
                    self.settings.seed = *seed;
                    theme::apply(ctx, self.settings.seed, self.settings.dark);
                    self.settings.save();
                }
            }
        });
        ui.horizontal(|ui| {
            for (dark, lab) in [(false, "☀ Light"), (true, "🌙 Dark")] {
                if ui.selectable_label(self.settings.dark == dark, lab).clicked() {
                    self.settings.dark = dark;
                    theme::apply(ctx, self.settings.seed, dark);
                    self.settings.save();
                }
            }
        });
    }

    fn account_dialog(&mut self, ctx: &egui::Context) {
        if !self.account.open {
            return;
        }
        let sc = theme::scheme(ctx);
        let mut close = self.client.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut go = None;
        let mut disconnect = false;
        dialog(ctx, "1Claw account", |ui| {
            ui.set_width(430.0);
            if self.client.is_some() {
                ui.horizontal(|ui| {
                    chip(ui, &sc, "connected", Role::Success);
                    ui.label(RichText::new(format!("{} things to review", self.items.len())).color(sc.on_surface_variant));
                });
                ui.add_space(14.0);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(sc.filled("Done")).clicked() {
                        close = true;
                    }
                    if ui.add(sc.text_button("Disconnect", sc.error)).clicked() {
                        disconnect = true;
                    }
                });
                return;
            }
            ui.label(RichText::new("Use an owner or admin key (1ck_) so the review sees every agent and MCP connection in the org.").color(sc.on_surface_variant));
            ui.add_space(10.0);
            field_label(ui, &sc, "API key");
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.account.key)
                    .password(true)
                    .hint_text("1ck_... or ocv_...")
                    .margin(Margin::symmetric(14, 10))
                    .desired_width(f32::INFINITY),
            );
            ui.checkbox(&mut self.settings.remember, "Remember me")
                .on_hover_text("Keeps the key in the settings file (plain text, readable only by you).");
            egui::CollapsingHeader::new(RichText::new("Advanced").color(sc.on_surface_variant)).show(ui, |ui| {
                field_label(ui, &sc, "API base URL");
                ui.add(egui::TextEdit::singleline(&mut self.settings.base_url).margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
            });
            if let Some(e) = &self.account.error {
                ui.add_space(6.0);
                egui::Frame::new().fill(sc.error_container).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("⚠ {e}")).color(sc.on_error_container));
                });
            }
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = !self.account.key.trim().is_empty() && !self.account.busy;
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add_enabled(ok, sc.filled(if self.account.busy { "Connecting..." } else { "Connect" })).clicked() || enter) && ok {
                    go = Some(self.account.key.clone());
                }
            });
        });
        if let Some(k) = go {
            self.connect(k, true);
        }
        if disconnect {
            self.client = None;
            self.items.clear();
            self.settings.api_key.clear();
            self.settings.save();
        }
        if close {
            self.account.open = false;
            self.settings.save();
        }
    }

    fn snackbar(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.toast else { return };
        if t.at.elapsed() >= Duration::from_secs(if t.error { 8 } else { 5 }) {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let sc = theme::scheme(ctx);
        let (bg, fg) = if t.error { (sc.error_container, sc.on_error_container) } else { (sc.on_surface, sc.surface) };
        let mut dismiss = false;
        egui::Area::new(egui::Id::new("snackbar"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -20.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(16, 12)).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&t.text).color(fg));
                        ui.add_space(12.0);
                        if ui.add(sc.text_button("Dismiss", if t.error { sc.error } else { sc.primary_container })).clicked() {
                            dismiss = true;
                        }
                    });
                });
            });
        if dismiss {
            self.toast = None;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            self.handle(m);
        }
        if !self.sized {
            self.sized = true;
            let r = ctx.screen_rect();
            if r.width() < 800.0 || r.height() < 500.0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1240.0, 780.0)));
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.reload();
        }

        self.top_bar(ctx);
        crate::ui::show(self, ctx);
        self.account_dialog(ctx);
        self.snackbar(ctx);
    }
}
