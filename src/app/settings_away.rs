//! Settings: running in the background, and alerts that reach you away from the computer.

use super::*;

impl App {
    pub(super) fn settings_away(&mut self, ui: &mut Ui, s: &mut Shared) {
        flow_card(ui, "RUNNING IN THE BACKGROUND", |ui| {
            tick_box(ui, &mut s.settings.keep_running, "Keep watching when I close the window");
            let how = if cfg!(any(windows, target_os = "macos")) {
                "Closing the window hides it; HomeNet Watch keeps checking and alerting. Open it again from its icon by the clock, where you can also quit."
            } else {
                "Closing the window minimises it; HomeNet Watch keeps checking and alerting. Starting it again brings the window back."
            };
            ui.label(RichText::new(how).size(12.0).color(MUTED));
            ui.add_space(6.0);
            let mut auto = self.autostart;
            if tick_box(ui, &mut auto, "Start HomeNet Watch when I sign in to this computer").changed() {
                match crate::background::set_autostart(auto) {
                    Ok(()) => {
                        self.autostart = auto;
                        self.toast = Some((if auto { "HomeNet Watch will start quietly in the background when you sign in." } else { "HomeNet Watch won't start by itself any more." }.into(), Instant::now()));
                    }
                    Err(e) => self.toast = Some((format!("Couldn't change that: {}", e), Instant::now())),
                }
            }
            ui.label(RichText::new("It starts hidden and keeps watching; your alerts reach you as pop-ups or on your phone.").size(12.0).color(MUTED));
            ui.add_space(6.0);
            let menu = crate::shortcut::menu_name();
            let mut listed = crate::shortcut::exists();
            let label = if cfg!(windows) { "Show HomeNet Watch in the Start menu (so Windows search finds it)".to_string() } else { format!("Show HomeNet Watch in the {}", menu) };
            if tick_box(ui, &mut listed, label).changed() {
                super::update_popup::start_shortcut(&self.checks, listed, ui.ctx().clone());
                s.settings.shortcut_offered = true;
                s.dirty = true;
            }
            super::checkup::show_result(ui, &self.checks, "shortcut");
            ui.label(RichText::new("If you move the program file later, untick and tick this again so the shortcut points to the new place.").size(12.0).color(MUTED));
            ui.add_space(6.0);
            if ui.button("⏻  Quit HomeNet Watch now").on_hover_text("Stops watching until you start it again").clicked() {
                super::quit_now(&self.shared);
            }
        });
        ui.add_space(12.0);

        self.phone_alerts_card(ui, s);
    }

    /// Phone alerts through ntfy: topic, QR code to subscribe, test and delivery check.
    fn phone_alerts_card(&mut self, ui: &mut Ui, s: &mut Shared) {
        let ctx = ui.ctx().clone();
        let checks = self.checks.clone();
        if self.scroll_to_phone > 0 {
            self.scroll_to_phone -= 1;
            ui.scroll_to_cursor(Some(Align::TOP));
            ui.ctx().request_repaint();
        }
        flow_card(ui, "PHONE ALERTS", |ui| {
            ui.label("Get alerts on your phone when you're away from this computer. They're sent by this computer, so HomeNet Watch needs to be running (it can run in the background).");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Send");
                ui.selectable_value(&mut s.settings.remote_min, 2, "critical alerts only (something went offline, a disk failed…)");
                ui.selectable_value(&mut s.settings.remote_min, 1, "warnings too");
            });
            tick_box(ui, &mut s.settings.quiet_remote, "Hold them back during quiet hours too");
            ui.add_space(8.0);
            tick_box(ui, &mut s.settings.ntfy_enabled, "Send alerts to my phone (with the free ntfy app)");
            if !s.settings.ntfy_enabled {
                return;
            }
            if s.settings.ntfy_topic.trim().is_empty() {
                s.settings.ntfy_topic = crate::notify::new_topic();
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                // QR code: scan with the phone to open this topic's page (shows the messages; copy the topic from there)
                let link = crate::notify::topic_link(&s.settings);
                if self.qr.as_ref().map(|q| q.0 != link).unwrap_or(true) {
                    self.qr = qr_texture(ui.ctx(), &link).map(|t| (link.clone(), t));
                }
                if let Some((_, tex)) = &self.qr {
                    ui.add(egui::Image::new(tex).fit_to_exact_size(vec2(150.0, 150.0))).on_hover_text(&link);
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new("Your topic").size(12.0).color(MUTED));
                    ui.add(egui::TextEdit::singleline(&mut s.settings.ntfy_topic).font(egui::TextStyle::Monospace).desired_width(330.0));
                    ui.horizontal(|ui| {
                        if ui.small_button("New easy-to-type topic").on_hover_text("Five everyday words; subscribe to the new one on your phone afterwards").clicked() {
                            s.settings.ntfy_topic = crate::notify::new_topic();
                        }
                        if ui.small_button("Copy").clicked() {
                            ui.ctx().copy_text(s.settings.ntfy_topic.clone());
                        }
                    });
                    let t = s.settings.ntfy_topic.trim();
                    if t.split('-').count() < 4 {
                        ui.label(RichText::new("This topic is hard to type on a phone. Click \"New easy-to-type topic\" for a five-word one, then subscribe to that.").size(12.0).color(AMBER));
                    }
                    ui.add_space(4.0);
                    for step in [
                        "1. Install the free ntfy app on your phone (App Store or Google Play).",
                        "2. In ntfy tap + (Subscribe to topic), type the topic exactly as shown above, and keep the server as ntfy.sh. On iPhone, allow notifications when asked.",
                        "   Or scan the QR code with your phone's camera: it opens your alerts page, where you can see the messages and copy the topic.",
                        "3. Click \"Send a test and check it\" below.",
                    ] {
                        ui.label(RichText::new(step).size(12.0));
                    }
                });
            });
            ui.label(RichText::new("The topic works like a password: anyone who knows it can read your alerts, so keep it to yourself.").size(11.5).color(FAINT));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Server").size(12.0).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut s.settings.ntfy_server).desired_width(220.0));
            });
            ui.add_space(4.0);
            if ui.button("Send a test and check it").on_hover_text("Sends a test, then asks the ntfy server whether it arrived on your topic").clicked() {
                let st = s.settings.clone();
                super::checkup::start(
                    &checks,
                    "ntfy",
                    move || {
                        crate::notify::send_ntfy(&st, "HomeNet Watch test", "If you can read this, alerts will reach your phone.", Severity::Info)?;
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        match crate::notify::check_delivery(&st, 5) {
                            Ok(n) if n > 0 => Ok("Sent, and ntfy's server has it on your topic. If your phone shows nothing, the phone is subscribed to a different topic: compare the spelling, or scan the QR code and subscribe again.".into()),
                            Ok(_) => Err("Sent, but ntfy's server doesn't show it on this topic yet. Try again in a minute.".into()),
                            Err(e) => Ok(format!("Sent. (Couldn't double-check delivery: {})", e)),
                        }
                    },
                    ctx.clone(),
                );
            }
            super::checkup::show_result(ui, &checks, "ntfy");
        });
    }
}

/// A QR code picture for `text` (black on white, with the usual quiet border).
fn qr_texture(ctx: &egui::Context, text: &str) -> Option<egui::TextureHandle> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let w = code.width();
    let colors = code.to_colors();
    let (scale, border) = (6usize, 4usize);
    let size = (w + border * 2) * scale;
    let mut img = egui::ColorImage::new([size, size], Color32::WHITE);
    for y in 0..w {
        for x in 0..w {
            if colors[y * w + x] == qrcode::Color::Dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let (px, py) = ((x + border) * scale + dx, (y + border) * scale + dy);
                        img.pixels[py * size + px] = Color32::BLACK;
                    }
                }
            }
        }
    }
    Some(ctx.load_texture("ntfy-qr", img, egui::TextureOptions::NEAREST))
}
