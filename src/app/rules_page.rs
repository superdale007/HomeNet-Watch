//! Alerts, My rules: build-your-own alert rules, written as a sentence.

use super::*;
use crate::rules::{hour_name, Cond, Days, Rule, Target};

impl App {
    pub(super) fn rules_tab(&mut self, ui: &mut Ui, s: &mut Shared) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            flow_card(ui, "MY RULES", |ui| {
                ui.label("Make your own alerts: pick a device, what should happen, and when. For example \"when the kids' tablet is online between 10 p.m. and 6 a.m. on school nights, tell my phone\".");
                ui.label(RichText::new("A rule alerts once when it comes true, then waits until it's no longer true (the device went offline, or the time window ended) before it can alert again.").size(12.0).color(MUTED));
                ui.add_space(8.0);
                if self.rule_edit.is_none() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(egui::Button::new(RichText::new("+  New rule").color(Color32::WHITE)).fill(Color32::from_rgb(0x2E, 0x6F, 0xD8))).clicked() {
                            self.rule_edit = Some(Rule::default());
                        }
                        ui.label(RichText::new("or start from an idea:").color(MUTED));
                        for (name, r) in crate::rules::templates(&s.devices) {
                            if ui.button(name).clicked() {
                                self.rule_edit = Some(r);
                            }
                        }
                    });
                }
            });
            ui.add_space(10.0);
            if self.rule_edit.is_some() {
                self.rule_editor(ui, s);
                ui.add_space(10.0);
            }
            let mut edit: Option<usize> = None;
            let mut delete: Option<usize> = None;
            let mut changed = false;
            let names: std::collections::HashMap<u64, String> = s.devices.iter().map(|d| (d.id, d.name.clone())).collect();
            let devices = s.devices.clone();
            if s.settings.rules.is_empty() && self.rule_edit.is_none() {
                ui.label(RichText::new("No rules yet.").color(MUTED));
            }
            for (i, r) in s.settings.rules.iter_mut().enumerate() {
                egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0f32, if r.fired.is_empty() { BORDER } else { severity_color(r.severity) })).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if tick_box(ui, &mut r.enabled, "").on_hover_text("Turn this rule on or off").changed() {
                            changed = true;
                        }
                        let (r_, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
                        ui.painter().circle_filled(r_.center(), 4.0, severity_color(r.severity));
                        ui.label(RichText::new(r.sentence(&devices)).size(14.0).color(if r.enabled { TEXT } else { FAINT }));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Delete").clicked() {
                                delete = Some(i);
                            }
                            if ui.small_button("Edit").clicked() {
                                edit = Some(i);
                            }
                        });
                    });
                    let mut facts = vec![format!("{} alert", r.severity.label())];
                    if r.times_fired > 0 {
                        facts.push(format!("alerted {} time{}, last {}", r.times_fired, if r.times_fired == 1 { "" } else { "s" }, ago(Some(r.last_fired))));
                    } else {
                        facts.push("hasn't alerted yet".into());
                    }
                    if !r.fired.is_empty() {
                        let who: Vec<String> = r.fired.iter().filter_map(|id| names.get(id).cloned()).collect();
                        facts.push(format!("true now for {}", who.join(", ")));
                    }
                    if !r.enabled {
                        facts.push("switched off".into());
                    }
                    ui.label(RichText::new(facts.join("  \u{00b7}  ")).size(12.0).color(MUTED));
                });
                ui.add_space(6.0);
            }
            if let Some(i) = edit {
                self.rule_edit = s.settings.rules.get(i).cloned();
            }
            if let Some(i) = delete {
                s.settings.rules.remove(i);
                changed = true;
            }
            if changed {
                s.dirty = true;
            }
        });
    }

    fn rule_editor(&mut self, ui: &mut Ui, s: &mut Shared) {
        let Some(mut r) = self.rule_edit.take() else { return };
        let mut keep = true;
        let devices = s.devices.clone();
        let title = if r.id == 0 { "NEW RULE" } else { "EDIT RULE" };
        flow_card(ui, title, |ui| {
            egui::Grid::new("rule_grid").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
                // who
                ui.label(RichText::new("When").strong());
                let mut groups: Vec<String> = devices.iter().map(|d| d.group.trim().to_string()).filter(|g| !g.is_empty()).collect();
                groups.sort();
                groups.dedup();
                let mut sorted: Vec<&Device> = devices.iter().collect();
                sorted.sort_by_key(|d| d.name.to_lowercase());
                egui::ComboBox::from_id_salt("rule_target").width(300.0).selected_text(target_label(&r.target, &devices)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut r.target, Target::AnyDevice, "Any device");
                    ui.separator();
                    for d in &sorted {
                        ui.selectable_value(&mut r.target, Target::Device(d.id), format!("{}  {}", d.kind.icon(), d.name));
                    }
                    ui.separator();
                    for k in DeviceKind::ALL {
                        if devices.iter().any(|d| d.kind == k) {
                            ui.selectable_value(&mut r.target, Target::Kind(k), format!("Any {}", k.label().to_lowercase()));
                        }
                    }
                    if !groups.is_empty() {
                        ui.separator();
                        for g in &groups {
                            ui.selectable_value(&mut r.target, Target::Group(g.clone()), format!("Anything in \"{}\"", g));
                        }
                    }
                });
                ui.end_row();

                // what
                ui.label("");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut r.cond, Cond::Online, "is online");
                    ui.selectable_value(&mut r.cond, Cond::Offline, "is offline");
                    ui.selectable_value(&mut r.cond, Cond::Slow, "responds slowly");
                    match r.cond {
                        Cond::Offline => {
                            ui.label("for more than");
                            ui.add(egui::DragValue::new(&mut r.minutes).range(1..=1440));
                            ui.label("minutes");
                        }
                        Cond::Slow => {
                            ui.label("slower than");
                            ui.add(egui::DragValue::new(&mut r.ms).range(5..=5000));
                            ui.label("ms");
                        }
                        Cond::Online => {}
                    }
                });
                ui.end_row();

                // when
                ui.label(RichText::new("Time").strong());
                ui.horizontal(|ui| {
                    tick_box(ui, &mut r.window, "only between");
                    ui.add_enabled_ui(r.window, |ui| {
                        hour_combo(ui, "rule_from", &mut r.from);
                        ui.label("and");
                        hour_combo(ui, "rule_to", &mut r.to);
                    });
                });
                ui.end_row();
                ui.label(RichText::new("Days").strong());
                ui.horizontal(|ui| {
                    for d in Days::ALL {
                        ui.selectable_value(&mut r.days, d, d.label());
                    }
                });
                ui.end_row();

                // how
                ui.label(RichText::new("Alert as").strong());
                ui.horizontal(|ui| {
                    for (sev, hint) in [
                        (Severity::Info, "Just recorded in the alert list"),
                        (Severity::Warning, "Shows a pop-up when the window isn't in front"),
                        (Severity::Critical, "Pop-up and sound; reaches your phone if you get critical alerts there"),
                    ] {
                        ui.selectable_value(&mut r.severity, sev, sev.label()).on_hover_text(hint);
                    }
                });
                ui.end_row();
                ui.label("");
                ui.vertical(|ui| {
                    tick_box(ui, &mut r.phone, "Also tell my phone (even during quiet hours)");
                    if r.phone && !s.settings.ntfy_enabled {
                        ui.label(RichText::new("Phone alerts are off: turn them on in Settings, Phone alerts.").size(12.0).color(AMBER));
                    }
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.label(RichText::new(r.sentence(&devices)).size(14.5).strong().color(GOLD));
            // what it would say right now
            let t = now();
            let now_true: Vec<String> = devices.iter().filter(|d| !d.paused && r.covers(d) && r.holds(d, t)).map(|d| d.name.clone()).collect();
            let covered = devices.iter().filter(|d| r.covers(d)).count();
            let in_time = {
                use chrono::{Datelike, Timelike};
                let l = chrono::Local::now();
                r.in_time(l.weekday().num_days_from_monday(), l.hour())
            };
            let state = if covered == 0 {
                "It doesn't cover any device yet.".to_string()
            } else if now_true.is_empty() {
                format!("Right now it isn't true for any of the {} device{} it covers.", covered, if covered == 1 { "" } else { "s" })
            } else if in_time {
                format!("Right now it's true for {}: saving it alerts straight away.", now_true.iter().take(5).cloned().collect::<Vec<_>>().join(", "))
            } else {
                format!("Right now it's true for {}, but outside its time.", now_true.iter().take(5).cloned().collect::<Vec<_>>().join(", "))
            };
            ui.label(RichText::new(state).size(12.0).color(MUTED));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(covered > 0, egui::Button::new(RichText::new("Save rule").color(Color32::WHITE)).fill(Color32::from_rgb(0x2E, 0x6F, 0xD8))).clicked() {
                    r.fired.clear();
                    if r.id == 0 {
                        r.id = s.take_id();
                        s.settings.rules.push(r.clone());
                    } else if let Some(x) = s.settings.rules.iter_mut().find(|x| x.id == r.id) {
                        // keep its history, take the new wording
                        let (times, last) = (x.times_fired, x.last_fired);
                        *x = r.clone();
                        x.times_fired = times;
                        x.last_fired = last;
                    }
                    s.dirty = true;
                    keep = false;
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        if keep {
            self.rule_edit = Some(r);
        }
    }
}

fn target_label(t: &Target, devices: &[Device]) -> String {
    match t {
        Target::AnyDevice => "Any device".into(),
        Target::Device(id) => devices.iter().find(|d| d.id == *id).map(|d| d.name.clone()).unwrap_or_else(|| "(removed device)".into()),
        Target::Kind(k) => format!("Any {}", k.label().to_lowercase()),
        Target::Group(g) => format!("Anything in \"{}\"", g),
    }
}

fn hour_combo(ui: &mut Ui, id: &str, h: &mut u32) {
    egui::ComboBox::from_id_salt(id).width(100.0).selected_text(hour_name(*h)).show_ui(ui, |ui| {
        for x in 0..24u32 {
            ui.selectable_value(h, x, hour_name(x));
        }
    });
}
