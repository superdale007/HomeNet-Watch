//! Pop-ups: "a new version is ready" (in the window and as a system notification),
//! and the one-time offer to add HomeNet Watch to the Start menu.

use super::*;

/// How often a running copy looks for a new version.
const RECHECK_SECS: u64 = 12 * 3600;

impl App {
    pub(super) fn popups(&mut self, ctx: &egui::Context, s: &mut Shared) {
        self.update_popup(ctx, s);
        self.shortcut_offer(ctx, s);
    }

    fn update_popup(&mut self, ctx: &egui::Context, s: &mut Shared) {
        // Keep looking while it runs for days in the background.
        if self.screenshot.is_none() && s.settings.check_updates && !crate::update::repo().is_empty() && self.last_update_check.elapsed().as_secs() >= RECHECK_SECS {
            self.last_update_check = Instant::now();
            self.update_later = false;
            crate::update::check(self.update.clone(), ctx.clone());
        }
        let up = self.update.lock().unwrap().clone();
        let Some(rel) = up.latest.clone() else { return };
        if !up.newer || rel.tag == s.settings.skip_update {
            return;
        }
        let ver = rel.tag.trim_start_matches(['v', 'V']).to_string();
        // A system notification once per version, when the window isn't in front.
        if s.settings.update_notified != rel.tag && !up.installed {
            if !s.window_active && s.settings.notify_desktop && self.screenshot.is_none() {
                crate::background::desktop_notify("HomeNet Watch update available", &format!("Version {} is ready to install. Open HomeNet Watch to update.", ver));
            }
            s.settings.update_notified = rel.tag.clone();
            s.dirty = true;
        }
        if self.update_later {
            return;
        }
        let mut install = false;
        let mut later = false;
        let mut skip = false;
        egui::Window::new("Update available")
            .collapsible(false)
            .resizable(false)
            .min_width(440.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_max_width(440.0);
                if up.installed {
                    ui.label(RichText::new(format!("\u{2714} Version {} is installed.", ver)).color(GREEN).strong());
                    ui.label("Restart HomeNet Watch to start using it. Your devices, settings and history carry over.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("Restart now").color(Color32::WHITE)).fill(Color32::from_rgb(0x2E, 0x6F, 0xD8))).clicked() {
                            crate::update::restart();
                        }
                        if ui.button("Later").clicked() {
                            later = true;
                        }
                    });
                    return;
                }
                ui.label(RichText::new(format!("HomeNet Watch {} is ready", ver)).size(16.0).strong().color(GOLD));
                ui.label(RichText::new(format!("You have version {}.", env!("CARGO_PKG_VERSION"))).color(MUTED));
                if !rel.notes.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new("WHAT'S NEW").size(11.0).color(FAINT).strong());
                    egui::ScrollArea::vertical().max_height(170.0).show(ui, |ui| {
                        let notes: String = rel.notes.chars().take(2000).collect();
                        ui.label(RichText::new(notes).size(12.5));
                    });
                }
                ui.add_space(8.0);
                if up.installing {
                    ui.add(egui::ProgressBar::new(up.progress).desired_width(380.0).text("Downloading and checking\u{2026}"));
                } else {
                    if let Some(e) = &up.error {
                        ui.label(RichText::new(e).color(AMBER));
                    }
                    ui.horizontal(|ui| {
                        if rel.asset_url.is_some() {
                            if ui.add(egui::Button::new(RichText::new("\u{2b07}  Install now").color(Color32::WHITE)).fill(Color32::from_rgb(0x2E, 0x6F, 0xD8))).clicked() {
                                install = true;
                            }
                        } else if ui.button("Open the download page").clicked() {
                            crate::util::open(&rel.page);
                        }
                        if ui.button("Remind me later").on_hover_text("Asks again next time HomeNet Watch starts, or in 12 hours").clicked() {
                            later = true;
                        }
                        if ui.button(RichText::new("Skip this version").color(MUTED)).on_hover_text("Don't ask about this version again (you can still install it from About)").clicked() {
                            skip = true;
                        }
                    });
                    ui.label(RichText::new("The download's fingerprint is checked against the published one before anything is replaced.").size(11.5).color(FAINT));
                }
            });
        if install {
            crate::update::install(self.update.clone(), ctx.clone());
        }
        if later {
            self.update_later = true;
        }
        if skip {
            s.settings.skip_update = rel.tag.clone();
            s.dirty = true;
        }
    }

    /// Once: offer a Start menu entry so the app can be found by searching.
    fn shortcut_offer(&mut self, ctx: &egui::Context, s: &mut Shared) {
        let test = self.page_arg.as_deref() == Some("start-menu");
        if self.screenshot.is_some() && !test {
            return;
        }
        if !self.shortcut_offer_open {
            // Ask after the window has settled, and not when it started hidden.
            if !test && (s.settings.shortcut_offered || !s.window_active || self.boot_frames < 30 || crate::shortcut::exists()) {
                return;
            }
            self.shortcut_offer_open = true;
        }
        let menu = crate::shortcut::menu_name();
        let mut close = false;
        let checks = self.checks.clone();
        egui::Window::new(format!("Add HomeNet Watch to the {}?", menu))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_max_width(440.0);
                let why = if cfg!(windows) {
                    "HomeNet Watch runs straight from its program file, so Windows search can't find it yet. A Start menu shortcut lets you open it like any other app."
                } else if cfg!(target_os = "macos") {
                    "HomeNet Watch runs straight from its program file, so Launchpad and Spotlight can't find it yet. An entry in your Applications folder lets you open it like any other app."
                } else {
                    "HomeNet Watch runs straight from its program file, so your app menu can't find it yet. A menu entry lets you open it like any other app."
                };
                ui.label(why);
                let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
                if exe.contains("downloads") || exe.contains("\\temp\\") || exe.contains("/tmp/") {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Tip: it's running from your Downloads folder. Move it to a permanent folder of your own first (for example Documents), because the shortcut points to where it is now.").size(12.5).color(AMBER));
                }
                ui.add_space(8.0);
                let done = checks.lock().unwrap().contains_key("shortcut");
                ui.horizontal(|ui| {
                    if !done {
                        if ui.add(egui::Button::new(RichText::new(format!("Add to the {}", menu)).color(Color32::WHITE)).fill(Color32::from_rgb(0x2E, 0x6F, 0xD8))).clicked() {
                            start_shortcut(&checks, true, ctx.clone());
                            s.settings.shortcut_offered = true;
                            s.dirty = true;
                        }
                        if ui.button("No thanks").clicked() {
                            s.settings.shortcut_offered = true;
                            s.dirty = true;
                            close = true;
                        }
                    } else if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                super::checkup::show_result(ui, &checks, "shortcut");
                ui.label(RichText::new("You can add or remove it any time in Settings, Running in the background.").size(11.5).color(FAINT));
            });
        if close {
            self.shortcut_offer_open = false;
        }
    }
}

/// Add or remove the menu entry in the background, reporting under the "shortcut" check.
pub(super) fn start_shortcut(checks: &checkup::Checks, add: bool, ctx: egui::Context) {
    checkup::start(
        checks,
        "shortcut",
        move || {
            if add {
                crate::shortcut::add().map(|_| match crate::shortcut::menu_name() {
                    "Start menu" => "Added. Type \"HomeNet\" in Windows search, or find it in the Start menu's app list (it can take a few seconds to appear).".to_string(),
                    "Applications folder" => "Added to your Applications folder. Find it in Launchpad or with Spotlight.".to_string(),
                    _ => "Added to your app menu.".to_string(),
                })
            } else {
                crate::shortcut::remove().map(|_| format!("Removed from the {}. The program itself is still where it was.", crate::shortcut::menu_name()))
            }
        },
        ctx,
    );
}
