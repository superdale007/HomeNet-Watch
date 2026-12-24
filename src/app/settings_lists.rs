//! Settings: lookup lists (known-bad addresses and sites, device makers): update, fingerprints, undo.

use super::*;
use crate::lists::Kind;

impl App {
    pub(super) fn settings_lists(&mut self, ui: &mut Ui, s: &mut Shared) {
        if self.scroll_to_lists > 0 {
            self.scroll_to_lists -= 1;
            ui.scroll_to_cursor(Some(Align::TOP));
            ui.ctx().request_repaint();
        }
        let checks = self.checks.clone();
        let st = crate::lists::state();
        let mut undo: Option<Kind> = None;
        flow_card(ui, "LOOKUP LISTS", |ui| {
            ui.label("Lists HomeNet Watch checks against. They refresh from the internet; each download gets a fingerprint and is checked before it's used, and the previous version is kept so you can go back.");
            ui.add_space(6.0);
            egui::Grid::new("lists_grid").num_columns(5).spacing([18.0, 8.0]).show(ui, |ui| {
                for h in ["List", "Entries", "Updated", "Fingerprint", ""] {
                    ui.label(RichText::new(h).size(12.0).color(MUTED));
                }
                ui.end_row();
                for k in Kind::ALL {
                    let m = st.lists.get(&k).cloned().unwrap_or_default();
                    ui.vertical(|ui| {
                        ui.set_width(380.0);
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(k.title()).strong());
                        ui.label(RichText::new(k.about()).size(11.5).color(MUTED));
                        ui.label(RichText::new(format!("From {}", k.source_name())).size(11.0).color(FAINT));
                        if !m.note.is_empty() {
                            let col = if m.note.starts_with("Couldn't") || m.note.starts_with("Kept") { AMBER } else { FAINT };
                            ui.label(RichText::new(&m.note).size(11.0).color(col));
                        }
                    });
                    match &m.current {
                        Some(v) => {
                            ui.label(v.count.to_string());
                            ui.label(RichText::new(ago(Some(v.updated))).color(MUTED));
                            ui.label(RichText::new(v.sha256.chars().take(16).collect::<String>()).monospace().size(11.5).color(MUTED))
                                .on_hover_text(format!("SHA-256 of the downloaded file:\n{}", v.sha256));
                        }
                        None => {
                            ui.label(RichText::new("\u{2014}").color(FAINT));
                            ui.label(RichText::new("not downloaded yet").color(FAINT));
                            ui.label("");
                        }
                    }
                    if let Some(p) = &m.previous {
                        if ui.small_button("Undo").on_hover_text(format!("Go back to the version from {} ({} entries)", fmt_time(p.updated), p.count)).clicked() {
                            undo = Some(k);
                        }
                    } else {
                        ui.label("");
                    }
                    ui.end_row();
                }
                ui.vertical(|ui| {
                    ui.set_width(380.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new("Site categories").strong());
                    ui.label(RichText::new("Advertising, streaming, cloud and so on. Built in; updated with HomeNet Watch itself.").size(11.5).color(MUTED));
                });
                ui.label(RichText::new("built in").color(FAINT));
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("\u{27f3}  Update now").clicked() {
                    super::checkup::start(&checks, "lists", crate::lists::update_all, ui.ctx().clone());
                }
                super::checkup::show_result(ui, &checks, "lists");
            });
            if tick_box(ui, &mut s.settings.lists_auto, "Update the lists by themselves once a week").changed() {
                s.dirty = true;
            }
            ui.label(
                RichText::new("Downloading only fetches the lists; nothing about you or your network is sent. A download that looks broken, or shrinks to less than half, is held back and the version you have is kept.")
                    .size(11.5)
                    .color(FAINT),
            );
        });
        if let Some(k) = undo {
            self.toast = Some((
                match crate::lists::undo(k) {
                    Ok(()) => format!("{}: put back the earlier version.", k.title()),
                    Err(e) => format!("Couldn't go back: {}", e),
                },
                Instant::now(),
            ));
        }
    }
}
