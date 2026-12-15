use crate::app::{App, Show};
use crate::review::{self, Decision, Item, Kind, Sev};
use crate::theme::{self, Role, Scheme, chip, dialog, field_label, search_bar, segmented};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText};

fn pane(sc: &Scheme) -> egui::Frame {
    egui::Frame::new().fill(sc.surface_container_low).inner_margin(Margin { left: 0, right: 12, top: 0, bottom: 12 })
}

fn right_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), add);
}

fn kind_icon(k: Kind) -> &'static str {
    match k {
        Kind::Agent => "👤",
        Kind::Mcp => "🔌",
        Kind::Share => "🔗",
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let sc = theme::scheme(ctx);
    drawer(app, ctx, &sc);
    egui::CentralPanel::default().frame(pane(&sc)).show(ctx, |ui| {
        egui::Frame::new().fill(sc.surface).corner_radius(CornerRadius::same(24)).inner_margin(Margin::same(20)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            list(app, ui, &sc);
        });
    });
    apply_dialog(app, ctx, &sc);
    new_dialog(app, ctx, &sc);
}

fn drawer(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    egui::SidePanel::left("nav").resizable(false).show_separator_line(false).exact_width(260.0).frame(sc.panel(sc.surface_container_low).inner_margin(Margin::symmetric(14, 14))).show(ctx, |ui| {
        let live: Vec<&Item> = app.items.iter().filter(|i| !i.inert).collect();
        let decided = live.iter().filter(|i| review::decision(&app.cycle, i) != Decision::Undecided).count();
        field_label(ui, sc, "THIS REVIEW");
        ui.label(RichText::new(format!("{decided} of {} decided", live.len())).size(22.0).color(sc.on_surface));
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 10.0), egui::Sense::hover());
        ui.painter().rect_filled(r, CornerRadius::same(5), sc.surface_container_high);
        let f = if live.is_empty() { 0.0 } else { decided as f32 / live.len() as f32 };
        ui.painter().rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(r.width() * f, 10.0)), CornerRadius::same(5), sc.primary);
        ui.label(RichText::new(format!("started {}", app.cycle.started.get(..10).unwrap_or(""))).small().color(sc.on_surface_variant));
        ui.add_space(12.0);
        let mut pick = None;
        for (k, label) in [(None, "Everything"), (Some(Kind::Agent), "👤  Agents"), (Some(Kind::Mcp), "🔌  MCP connections"), (Some(Kind::Share), "🔗  Share links")] {
            let n = app.items.iter().filter(|i| k.is_none_or(|k| i.kind == k)).count();
            let att = app.items.iter().filter(|i| k.is_none_or(|k| i.kind == k) && i.needs_attention()).count();
            let text = if att > 0 { format!("{label}  ·  {n}  ·  {att} ⚑") } else { format!("{label}  ·  {n}") };
            if theme::nav_item(ui, sc, &text, app.kind == k, 42.0).clicked() {
                pick = Some(k);
            }
        }
        if let Some(k) = pick {
            app.kind = k;
        }
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(6.0);
        field_label(ui, sc, "RULES");
        ui.horizontal(|ui| {
            ui.label(RichText::new("stale after").small());
            if ui.add(egui::DragValue::new(&mut app.rules.stale_days).range(14..=365).suffix(" days")).changed() {
                app.reload();
            }
        });
        for m in &app.missing {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(format!("⚠ couldn't read {m}")).small().color(sc.error)).wrap());
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            if ui.add(sc.text_button("Start a new review", sc.primary)).clicked() {
                app.confirm_new = true;
            }
            if ui.add(sc.tonal("💾  Export report")).clicked() {
                app.export();
            }
        });
    });
}

fn list(app: &mut App, ui: &mut egui::Ui, sc: &Scheme) {
    let todo = review::to_apply(&app.items, &app.cycle).len();
    ui.horizontal(|ui| {
        segmented(ui, sc, &mut app.show, &[(Show::All, "All"), (Show::Attention, "Needs a look"), (Show::Undecided, "Undecided")]);
        let w = (ui.available_width() - 420.0).max(120.0);
        ui.allocate_ui(egui::vec2(w, 40.0), |ui| search_bar(ui, &mut app.search, "name, email, path"));
        right_row(ui, |ui| {
            if ui.add_enabled(todo > 0 && app.busy == 0, sc.danger(&format!("Revoke {todo}"))).clicked() {
                app.confirm_apply = true;
            }
            if ui.add(sc.tonal("Accept suggestions")).on_hover_text("keep anything fine, revoke anything unused for a long time; only fills undecided rows").clicked() {
                app.accept_suggestions();
            }
        });
    });
    ui.add_space(10.0);
    if app.items.is_empty() {
        ui.label(RichText::new(if app.client.is_some() { "Loading…" } else { "Connect a 1Claw key to start a review." }).color(sc.on_surface_variant));
        return;
    }
    let q = app.search.to_lowercase();
    let rows: Vec<Item> = app
        .items
        .iter()
        .filter(|i| app.kind.is_none_or(|k| i.kind == k))
        .filter(|i| match app.show {
            Show::All => true,
            Show::Attention => i.needs_attention(),
            Show::Undecided => !i.inert && review::decision(&app.cycle, i) == Decision::Undecided,
        })
        .filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q) || i.detail.to_lowercase().contains(&q))
        .cloned()
        .collect();
    let now = chrono::Utc::now();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for i in &rows {
            row(app, ui, sc, i, now);
            ui.add_space(6.0);
        }
        if !app.log.is_empty() {
            ui.add_space(8.0);
            field_label(ui, sc, "LAST APPLY");
            for (l, bad) in &app.log {
                ui.label(RichText::new(l).monospace().small().color(if *bad { sc.error } else { sc.success }));
            }
        }
    });
}

fn row(app: &mut App, ui: &mut egui::Ui, sc: &Scheme, i: &Item, now: chrono::DateTime<chrono::Utc>) {
    let d = review::decision(&app.cycle, i);
    let applied = app.cycle.entries.get(&i.key).and_then(|e| e.applied.clone());
    let fill = match (d, i.inert) {
        (_, true) => sc.surface_container_low,
        (Decision::Revoke, _) => theme::mix(sc.surface, sc.error_container, 0.45),
        (Decision::Keep, _) => theme::mix(sc.surface, sc.success_container, 0.3),
        _ => sc.surface_container_low,
    };
    let open = app.open.as_deref() == Some(&i.key);
    let mut toggle = false;
    let mut set = None;
    egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(16)).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(kind_icon(i.kind)).size(20.0));
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::Label::new(RichText::new(&i.name).strong().size(15.0).color(if i.inert { sc.outline } else { sc.on_surface })).sense(egui::Sense::click()));
                    toggle |= r.clicked();
                    chip(ui, sc, i.kind.label(), Role::Neutral);
                    for s in &i.signals {
                        chip(ui, sc, &s.text, match s.sev {
                            Sev::High => Role::Error,
                            Sev::Medium => Role::Tertiary,
                            Sev::Low => Role::Neutral,
                        });
                    }
                });
                let used = i.last_used.as_deref().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|t| format!(" · last used {} days ago", (now - t.with_timezone(&chrono::Utc)).num_days())).unwrap_or_default();
                ui.label(RichText::new(format!("{}{used}", i.detail)).small().color(sc.on_surface_variant));
            });
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if i.inert {
                    ui.label(RichText::new("nothing to do").small().color(sc.outline));
                    return;
                }
                if let Some(a) = &applied {
                    chip(ui, sc, if a == "queued" { "queued for approval" } else { "revoked" }, Role::Success);
                    return;
                }
                let sel = |on: bool, c: Color32| egui::Stroke::new(if on { 2.0f32 } else { 0.0f32 }, c);
                if ui.add(egui::Button::new(RichText::new("Revoke").color(if d == Decision::Revoke { sc.on_error } else { sc.error })).fill(if d == Decision::Revoke { sc.error } else { Color32::TRANSPARENT }).stroke(sel(d != Decision::Revoke, sc.error)).corner_radius(CornerRadius::same(18)).min_size(egui::vec2(86.0, 34.0))).clicked() {
                    set = Some(Decision::Revoke);
                }
                if ui.add(egui::Button::new(RichText::new("Keep").color(if d == Decision::Keep { sc.on_success_container } else { sc.on_surface })).fill(if d == Decision::Keep { sc.success_container } else { Color32::TRANSPARENT }).stroke(sel(d != Decision::Keep, sc.outline_variant)).corner_radius(CornerRadius::same(18)).min_size(egui::vec2(76.0, 34.0))).clicked() {
                    set = Some(Decision::Keep);
                }
                if d == Decision::Undecided {
                    let s = i.suggest();
                    ui.label(RichText::new(format!("suggest: {}", if s == Decision::Revoke { "revoke" } else { "keep" })).small().color(if s == Decision::Revoke { sc.error } else { sc.on_surface_variant }));
                }
            });
        });
        if open {
            let mut note = app.cycle.entries.get(&i.key).map(|e| e.note.clone()).unwrap_or_default();
            ui.add_space(4.0);
            if ui.add(egui::TextEdit::singleline(&mut note).hint_text("note for the report: why keep it, who owns it…").desired_width(f32::INFINITY)).changed() {
                app.set_note(&i.key, note);
            }
            ui.label(RichText::new(&i.key).monospace().small().color(sc.outline));
        }
    });
    if toggle {
        app.open = if open { None } else { Some(i.key.clone()) };
    }
    if let Some(d) = set {
        app.decide(&i.key, d);
    }
}

fn apply_dialog(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    if !app.confirm_apply {
        return;
    }
    let todo: Vec<(Kind, String)> = review::to_apply(&app.items, &app.cycle).iter().map(|i| (i.kind, i.name.clone())).collect();
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let mut go = false;
    dialog(ctx, "Revoke access?", |ui| {
        ui.set_width(460.0);
        ui.label(RichText::new("Agents are disabled (not deleted, so you can turn them back on), MCP connections are disconnected, and share links stop working.").color(sc.on_surface_variant));
        ui.add_space(8.0);
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for (k, n) in &todo {
                ui.label(RichText::new(format!("{}  {}  ({})", kind_icon(*k), n, k.label())).color(sc.on_surface));
            }
        });
        ui.add_space(12.0);
        right_row(ui, |ui| {
            go = ui.add(sc.danger(&format!("Revoke {}", todo.len()))).clicked();
            close |= ui.add(sc.text_button("Cancel", sc.primary)).clicked();
        });
    });
    if go {
        app.apply();
        close = true;
    }
    if close {
        app.confirm_apply = false;
    }
}

fn new_dialog(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    if !app.confirm_new {
        return;
    }
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let mut go = false;
    dialog(ctx, "Start a new review?", |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new("All decisions and notes are cleared. Export the report first if you need to keep it.").color(sc.on_surface_variant));
        ui.add_space(12.0);
        right_row(ui, |ui| {
            go = ui.add(sc.filled("Start fresh")).clicked();
            close |= ui.add(sc.text_button("Cancel", sc.primary)).clicked();
        });
    });
    if go {
        app.new_cycle();
        close = true;
    }
    if close {
        app.confirm_new = false;
    }
}
