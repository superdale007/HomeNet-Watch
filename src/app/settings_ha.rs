//! Settings: the Home Assistant connection (MQTT).

use super::*;

impl App {
    pub(super) fn settings_ha(&mut self, ui: &mut Ui, s: &mut Shared) {
        if self.scroll_to_ha > 0 {
            self.scroll_to_ha -= 1;
            ui.scroll_to_cursor(Some(Align::TOP));
            ui.ctx().request_repaint();
        }
        let checks = self.checks.clone();
        flow_card(ui, "HOME ASSISTANT", |ui| {
            ui.label("Share your devices, internet status, NAS stats and alerts with Home Assistant, so it can act on them: for example restart the modem's smart plug when the internet drops, or flash a light when an unknown device joins.");
            ui.add_space(6.0);
            if tick_box(ui, &mut s.settings.ha_enabled, "Connect to Home Assistant").changed() {
                s.dirty = true;
            }
            let st = crate::homeassistant::status();
            let (col, line) = if !s.settings.ha_enabled {
                (FAINT, "Off.".to_string())
            } else if st.connected {
                (
                    GREEN,
                    format!(
                        "\u{2714} Connected {}. Sharing {} devices.{}",
                        ago(Some(st.since)),
                        st.devices,
                        st.last_command.as_ref().map(|c| format!(" Last command: {}.", c)).unwrap_or_default()
                    ),
                )
            } else if let Some(e) = &st.error {
                (AMBER, format!("Not connected: {}. Trying again every 30 seconds.", e))
            } else if s.settings.ha_host.trim().is_empty() {
                (AMBER, "Enter your Home Assistant's address below.".to_string())
            } else {
                (MUTED, "Connecting\u{2026}".to_string())
            };
            ui.label(RichText::new(line).size(13.0).color(col));
            ui.add_space(6.0);
            egui::Grid::new("ha_grid").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("Address");
                ui.horizontal(|ui| {
                    if ui.add(egui::TextEdit::singleline(&mut s.settings.ha_host).hint_text("e.g. homeassistant.local or 192.168.1.20").desired_width(240.0)).changed() {
                        s.dirty = true;
                    }
                    ui.label("port");
                    if ui.add(egui::DragValue::new(&mut s.settings.ha_port).range(1..=65535)).changed() {
                        s.dirty = true;
                    }
                });
                ui.end_row();
                let found = crate::homeassistant::suggestions(s);
                if !found.is_empty() {
                    ui.label("");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Found on your network:").size(12.0).color(MUTED));
                        for (ip, name) in found.iter().take(4) {
                            if ui.small_button(format!("{} ({})", name, ip)).clicked() {
                                s.settings.ha_host = ip.clone();
                                s.dirty = true;
                            }
                        }
                    });
                    ui.end_row();
                }
                ui.label("User name");
                if ui.add(egui::TextEdit::singleline(&mut s.settings.ha_user).desired_width(240.0)).changed() {
                    s.dirty = true;
                }
                ui.end_row();
                ui.label("Password");
                if ui.add(egui::TextEdit::singleline(&mut s.settings.ha_pass).password(true).desired_width(240.0)).changed() {
                    s.dirty = true;
                }
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Test connection").clicked() {
                    let (h, p, u, pw) = (s.settings.ha_host.clone(), s.settings.ha_port, s.settings.ha_user.clone(), s.settings.ha_pass.clone());
                    super::checkup::start(&checks, "ha", move || crate::homeassistant::test(&h, p, &u, &pw), ui.ctx().clone());
                }
                super::checkup::show_result(ui, &checks, "ha");
            });
            ui.add_space(6.0);
            egui::CollapsingHeader::new("How to set it up in Home Assistant").id_salt("ha_help").show(ui, |ui| {
                for step in [
                    "1. In Home Assistant open Settings, Add-ons, Add-on store, and install and start \"Mosquitto broker\".",
                    "2. Open Settings, Devices & services. Home Assistant offers to set up MQTT: click Configure, then Submit.",
                    "3. Make a user for HomeNet Watch: Settings, People, Users, Add user (for example \"homenet\"). The Mosquitto add-on accepts Home Assistant users.",
                    "4. Type Home Assistant's address, that user name and password above, tick Connect, and click Test connection.",
                    "5. In Home Assistant open Settings, Devices & services, MQTT: HomeNet Watch and your devices appear by themselves.",
                ] {
                    ui.label(RichText::new(step).size(12.5));
                }
                ui.add_space(4.0);
                ui.label(RichText::new("What you get: an Online sensor and response time for every watched device; phones, tablets and laptops as home / away trackers; NAS processor, memory, temperature and storage; and a HomeNet Watch device with Internet, devices online and offline, alerts not seen, speed test results, a Monitoring switch, Scan network and Check all now buttons, and an Alert event (event.homenet_alert) to start automations from.").size(12.0).color(MUTED));
            });
            egui::CollapsingHeader::new("Advanced").id_salt("ha_adv").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Discovery prefix");
                    if ui.add(egui::TextEdit::singleline(&mut s.settings.ha_prefix).desired_width(160.0)).changed() {
                        s.dirty = true;
                    }
                    ui.label(RichText::new("leave as \"homeassistant\" unless you changed it in Home Assistant").size(12.0).color(FAINT));
                });
                ui.label(RichText::new(format!("This computer's id: {} (topics under homenet/{}/)", if s.settings.ha_id.is_empty() { "made when you connect" } else { s.settings.ha_id.as_str() }, s.settings.ha_id)).size(12.0).color(FAINT));
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Only your home network is involved: nothing goes to the internet. The connection isn't encrypted (normal for MQTT at home). The password is stored encrypted for your Windows account (on Mac and Linux, in a settings file only you can read). Turning this off removes HomeNet Watch's entities from Home Assistant.",
                )
                .size(11.5)
                .color(FAINT),
            );
        });
    }
}
