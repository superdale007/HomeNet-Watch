//! Settings: the web page (open HomeNet Watch from a phone or another computer at home).

use super::*;

impl App {
    pub(super) fn settings_web(&mut self, ui: &mut Ui, s: &mut Shared) {
        if self.scroll_to_web > 0 {
            self.scroll_to_web -= 1;
            ui.scroll_to_cursor(Some(Align::TOP));
            ui.ctx().request_repaint();
        }
        let mut set_now = false;
        flow_card(ui, "WEB PAGE", |ui| {
            ui.label("Open HomeNet Watch from your phone or another computer at home: a password-protected page with the dashboard, devices and alerts, and buttons to check or scan. It's built for the Raspberry Pi version, which has no window, but works here too.");
            ui.add_space(6.0);
            let has_pass = !s.settings.web_pass_hash.is_empty();
            ui.add_enabled_ui(has_pass, |ui| {
                if tick_box(ui, &mut s.settings.web_enabled, "Turn on the web page").changed() {
                    s.dirty = true;
                }
            });
            let st = crate::webui::STATUS.lock().unwrap().clone();
            if s.settings.web_enabled && has_pass {
                if let Some(p) = st.listening {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("\u{2714} On (port {}). Open:", p)).color(GREEN));
                        for a in crate::webui::addresses(s) {
                            if ui.link(&a).clicked() {
                                crate::util::open(&a);
                            }
                        }
                    });
                } else if let Some(e) = &st.error {
                    ui.label(RichText::new(format!("Not running: {}.", e)).color(AMBER));
                } else {
                    ui.label(RichText::new("Starting\u{2026}").color(MUTED));
                }
            } else if !has_pass {
                ui.label(RichText::new("Choose a password first.").color(AMBER));
            }
            ui.add_space(6.0);
            egui::Grid::new("web_grid").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label(if has_pass { "New password" } else { "Password" });
                ui.add(egui::TextEdit::singleline(&mut self.web_pass[0]).password(true).desired_width(200.0).hint_text("at least 8 characters"));
                ui.end_row();
                ui.label("Again");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.web_pass[1]).password(true).desired_width(200.0));
                    if ui.button(if has_pass { "Change password" } else { "Set password" }).clicked() {
                        set_now = true;
                    }
                });
                ui.end_row();
                ui.label("Port");
                if ui.add(egui::DragValue::new(&mut s.settings.web_port).range(1024..=65535)).changed() {
                    s.dirty = true;
                }
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Only devices inside your home network can open it, and only with the password (only a scrambled fingerprint of it is stored). The page isn't encrypted, so don't open it from shared or public Wi-Fi networks you don't trust. Windows may ask whether HomeNet Watch can accept connections: allow it for private networks.",
                )
                .size(11.5)
                .color(FAINT),
            );
        });
        if set_now {
            let msg = if self.web_pass[0] != self.web_pass[1] {
                "The two passwords don't match.".to_string()
            } else {
                match crate::webui::set_password(s, &self.web_pass[0]) {
                    Ok(()) => {
                        self.web_pass = [String::new(), String::new()];
                        "Password set. The web page is on.".to_string()
                    }
                    Err(e) => e,
                }
            };
            self.toast = Some((msg, Instant::now()));
        }
    }
}
