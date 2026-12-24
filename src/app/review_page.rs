//! New devices waiting for review: Add, Hide or Ignore.

use super::pages::{approve, hide};
use super::*;

impl App {
    pub(super) fn review_card(&mut self, ui: &mut Ui, s: &mut Shared) {
        let mut pending: Vec<&Device> = s.devices.iter().filter(|d| d.pending).collect();
        if pending.is_empty() {
            return;
        }
        pending.sort_by_key(|d| std::cmp::Reverse(d.first_seen));
        let ids: Vec<u64> = pending.iter().map(|d| d.id).collect();
        let mut act: Option<(u64, u8)> = None; // 0 add, 1 hide, 2 ignore
        let mut add_all = false;
        let mut open: Option<u64> = None;
        let title = format!("NEW DEVICES ({})", pending.len());
        egui::Frame::new().fill(CARD).stroke(Stroke::new(1.5f32, AMBER.gamma_multiply(0.7))).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&title).size(12.0).strong().color(AMBER));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pending.len() > 1 && ui.small_button("Add all").clicked() {
                        add_all = true;
                    }
                });
            });
            ui.label(RichText::new("Found since your last look. They're watched already; add the ones you want in your list and on the map, hide the ones you don't care about.").size(12.0).color(MUTED));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("review").max_height(230.0).show(ui, |ui| {
                for d in &pending {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 30.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.5, status_color(d.status));
                        ui.label(RichText::new(d.kind.icon()).size(16.0).color(MUTED));
                        ui.vertical(|ui| {
                            ui.set_width(380.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            if ui.link(RichText::new(&d.name).strong()).on_hover_text("Show its details").clicked() {
                                open = Some(d.id);
                            }
                            let mut facts = vec![d.ip.to_string(), d.kind.label().to_string()];
                            if !d.maker.is_empty() {
                                facts.push(d.maker.clone());
                            }
                            if let Some(m) = &d.mac {
                                facts.push(m.clone());
                            }
                            ui.label(RichText::new(facts.join(" \u{b7} ")).size(11.5).color(FAINT));
                            if !d.services.is_empty() {
                                let names: Vec<String> = d.services.iter().take(4).map(|x| x.name.clone()).collect();
                                ui.label(RichText::new(format!("Runs: {}", names.join(", "))).size(11.5).color(MUTED));
                            }
                        });
                        ui.label(RichText::new(format!("found {}", ago(Some(d.first_seen)))).size(12.0).color(MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Ignore").on_hover_text("Forget it for now; it's reported as new again if it comes back").clicked() {
                                act = Some((d.id, 2));
                            }
                            if ui.small_button("Hide").on_hover_text("Don't watch or list it (a guest's phone); you can bring it back from Hidden").clicked() {
                                act = Some((d.id, 1));
                            }
                            if ui.add(egui::Button::new(RichText::new("Add").color(Color32::WHITE)).fill(Color32::from_rgb(0x2E, 0x6F, 0xD8))).on_hover_text("Watch it and show it in your list and on the map").clicked() {
                                act = Some((d.id, 0));
                            }
                        });
                    });
                    ui.separator();
                }
            });
        });
        ui.add_space(10.0);
        if add_all {
            for d in s.devices.iter_mut().filter(|d| ids.contains(&d.id)) {
                approve(d);
            }
            s.dirty = true;
            self.toast = Some((format!("Added {} devices.", ids.len()), Instant::now()));
        }
        if let Some((id, what)) = act {
            let name = s.device(id).map(|d| d.name.clone()).unwrap_or_default();
            match what {
                0 => {
                    if let Some(d) = s.device_mut(id) {
                        approve(d);
                    }
                    self.selected = Some(id);
                    self.toast = Some((format!("Added {}. Give it a name and room in its details.", name), Instant::now()));
                }
                1 => {
                    if let Some(d) = s.device_mut(id) {
                        hide(d);
                    }
                    self.toast = Some((format!("Hid {}. Find it under Hidden to bring it back.", name), Instant::now()));
                }
                _ => {
                    s.devices.retain(|d| d.id != id);
                    if self.selected == Some(id) {
                        self.selected = None;
                    }
                    self.toast = Some((format!("Ignored {}.", name), Instant::now()));
                }
            }
            s.dirty = true;
        }
        if let Some(id) = open {
            self.selected = Some(id);
        }
    }
}
