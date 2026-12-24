//! Port forwards: what's open to the internet through your router.

use super::*;
use crate::model::port_name;

impl App {
    pub(super) fn exposure(&mut self, ui: &mut Ui, s: &mut Shared) {
        let shared = self.shared.clone();
        let mut start: Option<bool> = None;
        let live = crate::exposure::LIVE.lock().unwrap().clone();
        self.header(ui, s, "Port forwards", "What's open to the internet through your router", |_, ui, _| {
            ui.add_enabled_ui(!live.running, |ui| {
                if ui.button("Full check (all ports)").on_hover_text("Knocks on all 65,535 ports. Takes a few minutes; some routers' security features notice it.").clicked() {
                    start = Some(true);
                }
                if ui.add(egui::Button::new(RichText::new("Check now").color(Color32::WHITE)).fill(Color32::from_rgb(0x2E, 0x6F, 0xD8))).clicked() {
                    start = Some(false);
                }
            });
        });
        if let Some(full) = start {
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = crate::exposure::check(&shared, full);
                ctx.request_repaint();
            });
        }
        let st = crate::exposure::state();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            flow_card(ui, "HOW THIS IS CHECKED", |ui| {
                ui.label("A port forward is a door from the internet into a device at home (a game server, a camera, a VPN). HomeNet Watch knocks on your outside address from inside your home; your router passes the knock on just as it would for a visitor from the internet (\"loopback\"). It also asks the router for the forwards programs opened by themselves (UPnP). Nothing is sent to any outside service.");
                ui.add_space(4.0);
                ui.label(RichText::new("Only TCP can be confirmed this way: forwards that are UDP only (some games, WireGuard) won't show. A few routers don't do loopback; then nothing shows here even if ports are forwarded. The quick check tries about 200 common ports plus any found before; use Full check once to find unusual ones.").size(12.5).color(MUTED));
            });
            ui.add_space(10.0);
            if live.running {
                flow_card(ui, if live.full { "FULL CHECK (ALL PORTS)" } else { "QUICK CHECK" }, |ui| {
                    ui.label(&live.message);
                    if live.total > 0 {
                        ui.add(egui::ProgressBar::new(live.done as f32 / live.total as f32).desired_width(420.0));
                    }
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                });
                ui.add_space(10.0);
            } else if !live.message.is_empty() {
                ui.label(RichText::new(&live.message).color(MUTED));
                ui.add_space(6.0);
            }

            let open: Vec<_> = st.ports.iter().filter(|e| !e.gone && !e.router_own).cloned().collect();
            let title = if st.last_check == 0 { "OPEN TO THE INTERNET".to_string() } else { format!("OPEN TO THE INTERNET ({})", open.len()) };
            let mut toggle: Option<(u16, bool)> = None;
            flow_card(ui, &title, |ui| {
                if st.last_check == 0 {
                    ui.label(RichText::new("Not checked yet. Click Check now.").color(MUTED));
                    return;
                }
                ui.label(RichText::new(format!("Your outside address {}, checked {}{}.", st.public_ip, ago(Some(st.last_check)), if st.last_full > 0 { format!(" (last full check {})", ago(Some(st.last_full))) } else { " (no full check yet)".into() })).size(12.5).color(MUTED));
                ui.add_space(6.0);
                if open.is_empty() {
                    ui.label(RichText::new("\u{2714} Nothing answered from the internet side.").color(GREEN));
                    ui.label(RichText::new("Either nothing is forwarded over TCP, or your router doesn't do loopback.").size(12.0).color(FAINT));
                    return;
                }
                egui::Grid::new("exposed").num_columns(5).spacing([18.0, 8.0]).show(ui, |ui| {
                    for h in ["Port", "What answers", "Goes to", "Open since", ""] {
                        ui.label(RichText::new(h).size(12.0).color(MUTED));
                    }
                    ui.end_row();
                    for e in &open {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, if e.expected { GREEN } else { AMBER });
                            ui.label(RichText::new(e.port.to_string()).strong());
                        });
                        ui.vertical(|ui| { ui.set_width(220.0); ui.add(egui::Label::new(if e.service.is_empty() { port_name(e.port).to_string() } else { e.service.clone() }).wrap()); });
                        ui.vertical(|ui| {
                            ui.set_width(420.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            if e.goes_to.is_empty() {
                                ui.label(RichText::new("a device at home (not known which)").color(MUTED));
                            } else {
                                ui.label(&e.goes_to);
                            }
                            if e.router_too {
                                ui.label(RichText::new("Your router also answers this port at home: it may be the router's own service rather than a forward.").size(11.5).color(FAINT));
                            }
                        });
                        ui.label(RichText::new(fmt_time(e.first_seen)).size(12.5).color(MUTED));
                        if e.expected {
                            if ui.small_button("Expected \u{2714}").on_hover_text("You said you know about this one. Click to undo.").clicked() {
                                toggle = Some((e.port, false));
                            }
                        } else if ui.small_button("I know about this").on_hover_text("Mark it as expected (a game server or VPN you run)").clicked() {
                            toggle = Some((e.port, true));
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some((p, yes)) = toggle {
                crate::exposure::set_expected(p, yes);
            }
            ui.add_space(10.0);

            flow_card(ui, "OPENED BY PROGRAMS (UPnP)", |ui| {
                match st.upnp_on {
                    None => {
                        ui.label(RichText::new("Not asked yet.").color(MUTED));
                    }
                    Some(false) => {
                        ui.label("Your router didn't answer, so UPnP is probably off. That's the safer setting: programs and consoles can't open doors by themselves.");
                    }
                    Some(true) if st.upnp.is_empty() => {
                        ui.label("UPnP is on, but no program has opened a port right now.");
                    }
                    Some(true) => {
                        ui.label(RichText::new("UPnP is on: these were opened by programs or consoles, not by you in the router's settings.").size(12.5).color(MUTED));
                        egui::Grid::new("upnp").num_columns(4).spacing([18.0, 6.0]).show(ui, |ui| {
                            for h in ["Outside port", "Goes to", "Program's description", ""] {
                                ui.label(RichText::new(h).size(12.0).color(MUTED));
                            }
                            ui.end_row();
                            for f in &st.upnp {
                                ui.label(format!("{} {}", f.ext_port, f.proto));
                                let who = s.devices.iter().find(|d| d.ip.to_string() == f.client).map(|d| format!("{} ({})", d.name, d.ip)).unwrap_or_else(|| f.client.clone());
                                ui.label(format!("{} port {}", who, f.int_port));
                                ui.label(if f.desc.is_empty() { "\u{2014}".to_string() } else { f.desc.clone() });
                                ui.label(RichText::new(if f.enabled { "" } else { "switched off" }).color(FAINT));
                                ui.end_row();
                            }
                        });
                    }
                }
            });
            ui.add_space(10.0);

            // the router's own services on the home side (from the network scan), to tell them apart
            let own: Vec<&crate::exposure::Exposed> = st.ports.iter().filter(|e| !e.gone && e.router_own).collect();
            let home: Vec<u16> = s.gateway.and_then(|g| s.devices.iter().find(|d| d.ip == g)).map(|r| r.open_ports_seen.clone()).unwrap_or_default();
            if !own.is_empty() || !home.is_empty() {
                flow_card(ui, "YOUR ROUTER'S OWN SERVICES (HOME SIDE)", |ui| {
                    let mut ports: Vec<u16> = own.iter().map(|e| e.port).chain(home.iter().cloned()).collect();
                    ports.sort();
                    ports.dedup();
                    for p in ports {
                        let what = own.iter().find(|e| e.port == p).map(|e| e.service.clone()).filter(|x| !x.is_empty()).unwrap_or_else(|| port_name(p).to_string());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(p.to_string()).monospace().color(MUTED));
                            ui.label(what);
                        });
                    }
                    ui.label(
                        RichText::new(
                            "These are the router itself answering devices inside your home: its settings pages, SSH for management, DNS, and on UniFi the controller and guest portal pages (8080, 8443, 8843, 8880). Knocking from inside reaches them on your outside address too, so they're listed here and not counted as port forwards; checked from the internet they're normally closed.",
                        )
                        .size(12.0)
                        .color(MUTED),
                    );
                });
                ui.add_space(10.0);
            }
            if tick_box(ui, &mut s.settings.exposure_auto, "Do a quick check by itself once a day (alerts when a new port opens)").changed() {
                s.dirty = true;
            }
        });
    }
}
