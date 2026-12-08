//! Wi-Fi: your network's access points and the networks nearby, with fake copies flagged.

use super::*;
use crate::wifi::{lookalike, Ap, WifiStatus, LEARN_DAYS};

/// Things on the Wi-Fi page that need a look (for the menu badge).
pub(super) fn warnings(s: &Shared) -> usize {
    let scan = &s.wifi_live.scan;
    let mut n = 0;
    for h in &s.wifi.home {
        n += h.aps.iter().filter(|k| !k.trusted && scan.nearby.iter().any(|a| a.bssid == k.bssid)).count();
        n += scan.nearby.iter().filter(|a| a.ssid == h.ssid && a.open && !h.open).count();
        n += scan.nearby.iter().filter(|a| a.ssid != h.ssid && lookalike(&a.ssid, &h.ssid)).count();
    }
    n
}

fn signal_text(sig: u8) -> String {
    let word = match sig {
        0 => return "\u{2014}".into(),
        1..=25 => "weak",
        26..=50 => "fair",
        51..=75 => "good",
        _ => "strong",
    };
    format!("{}% ({})", sig, word)
}

impl App {
    pub(super) fn wifi(&mut self, ui: &mut Ui, s: &mut Shared) {
        self.header(ui, s, "Wi-Fi", "Your Wi-Fi and the networks nearby, watched for fake copies", |_, _, _| {});
        let live = s.wifi_live.clone();
        match &live.status {
            WifiStatus::Working => {}
            WifiStatus::Starting => {
                ui.label(RichText::new("Looking at the Wi-Fi networks nearby\u{2026}").color(MUTED));
            }
            WifiStatus::NoWifi => {
                flow_card(ui, "WI-FI", |ui| {
                    ui.label("This computer isn't using Wi-Fi (or its Wi-Fi is switched off), so it can't see the networks nearby.");
                    ui.label(RichText::new("Fake-copy checks need a computer with Wi-Fi switched on. It doesn't have to be connected by Wi-Fi: a laptop on a cable with Wi-Fi turned on still sees the networks around it.").size(12.5).color(MUTED));
                });
            }
            WifiStatus::NeedsLocation => {
                flow_card(ui, "WI-FI", |ui| {
                    ui.label("Windows only lists nearby Wi-Fi networks to apps when Location is turned on (Wi-Fi names can reveal where you are).");
                    ui.label(RichText::new("Turn on Location services and \"Let desktop apps access your location\". HomeNet Watch doesn't use your location; Windows just asks for it before showing Wi-Fi networks.").size(12.5).color(MUTED));
                    ui.add_space(4.0);
                    if ui.button("Open Location settings").clicked() {
                        crate::util::open("ms-settings:privacy-location");
                    }
                });
            }
            WifiStatus::Unavailable(e) => {
                flow_card(ui, "WI-FI", |ui| {
                    ui.label("Couldn't read the Wi-Fi networks nearby.");
                    ui.label(RichText::new(e).size(12.0).color(FAINT));
                    if cfg!(all(unix, not(target_os = "macos"))) {
                        ui.label(RichText::new("On Linux this uses NetworkManager's nmcli tool.").size(12.0).color(MUTED));
                    }
                });
            }
        }
        if live.status != WifiStatus::Working && s.wifi.home.is_empty() {
            return;
        }
        let t = now();
        let scan = live.scan.clone();
        let mut trust: Option<(usize, String, bool)> = None;
        let mut forget_net: Option<usize> = None;
        let mut mark: Option<String> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // ── which one is yours? (a computer on a cable never joins it, so ask) ──
            if s.wifi.home.is_empty() {
                flow_card(ui, "WHICH ONE IS YOUR WI-FI?", |ui| {
                    ui.label("This computer isn't connected by Wi-Fi, so HomeNet Watch can't tell which network is yours. Click \"This is my Wi-Fi\" next to your network below.");
                    ui.label(RichText::new("If your router uses more than one name (for example one for 5 GHz), pick each of them. The access points using that name right now are taken as yours; you can change any of them afterwards.").size(12.5).color(MUTED));
                });
                ui.add_space(10.0);
            }
            // ── your Wi-Fi ──
            for (hi, h) in s.wifi.home.iter().enumerate() {
                let connected = scan.connected.as_ref().map(|c| c.ssid == h.ssid).unwrap_or(false);
                let learning = t - h.first_seen < LEARN_DAYS * 86400;
                flow_card(ui, "YOUR WI-FI", |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&h.ssid).size(18.0).strong());
                        pill(ui, if h.open { "No password" } else { h.security.as_str() }, if h.open { AMBER } else { GREEN });
                        if connected {
                            pill(ui, "Connected", BLUE);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Not my network").on_hover_text("Stop treating this as your Wi-Fi (for example a caf\u{e9} or a friend's network this computer joined)").clicked() {
                                forget_net = Some(hi);
                            }
                        });
                    });
                    if learning {
                        let left = ((h.first_seen + LEARN_DAYS * 86400 - t) as f32 / 86400.0).ceil() as i64;
                        ui.label(RichText::new(format!("Learning its access points: anything carrying this name in the next {} day{} is taken as yours. After that, new ones raise an alert.", left, if left == 1 { "" } else { "s" })).size(12.5).color(MUTED));
                    } else {
                        ui.label(RichText::new("Watching: a new access point with this name, an open copy, or a look-alike name raises an alert.").size(12.5).color(MUTED));
                    }
                    ui.add_space(6.0);
                    let mut aps = h.aps.clone();
                    aps.sort_by(|a, b| a.trusted.cmp(&b.trusted).then(b.last_seen.cmp(&a.last_seen)));
                    egui::Grid::new(("aps", hi)).num_columns(7).spacing([16.0, 6.0]).striped(false).show(ui, |ui| {
                        for head in ["Access point", "Status", "Made by", "Channel", "Signal now", "Last seen", ""] {
                            ui.label(RichText::new(head).size(12.0).color(MUTED));
                        }
                        ui.end_row();
                        for k in &aps {
                            let now_ap: Option<&Ap> = scan.nearby.iter().find(|a| a.bssid == k.bssid);
                            let here = scan.connected.as_ref().map(|c| c.bssid == k.bssid).unwrap_or(false);
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
                                ui.painter().circle_filled(r.center(), 4.0, if k.trusted { GREEN } else { RED });
                                ui.label(RichText::new(&k.bssid).monospace().size(12.5));
                                if here {
                                    ui.label(RichText::new("(this computer)").size(11.5).color(BLUE));
                                }
                            });
                            ui.label(RichText::new(if k.trusted { "Yours" } else { "Unfamiliar" }).size(12.5).strong().color(if k.trusted { GREEN } else { RED }));
                            let maker = crate::net::maker_from_mac(&k.bssid);
                            ui.label(RichText::new(if maker.is_empty() { "\u{2014}".to_string() } else { maker }).size(12.5).color(MUTED));
                            ui.label(if k.channel > 0 { k.channel.to_string() } else { "\u{2014}".into() });
                            ui.label(RichText::new(now_ap.map(|a| signal_text(a.signal)).unwrap_or_else(|| "out of range".into())).size(12.5).color(if now_ap.is_some() { TEXT } else { FAINT }));
                            ui.label(RichText::new(ago(Some(k.last_seen))).size(12.5).color(MUTED));
                            if k.trusted {
                                if ui.small_button("Not mine").on_hover_text("Mark it unfamiliar: you'll be warned if this computer connects through it").clicked() {
                                    trust = Some((hi, k.bssid.clone(), false));
                                }
                            } else if ui.button(RichText::new("It's mine").color(GREEN)).on_hover_text("A router, mesh unit or extender you own").clicked() {
                                trust = Some((hi, k.bssid.clone(), true));
                            }
                            ui.end_row();
                        }
                    });
                    if aps.is_empty() {
                        ui.label(RichText::new("No access points recorded yet (this system may hide their addresses).").size(12.0).color(FAINT));
                    }
                });
                ui.add_space(10.0);
            }

            // ── nearby networks ──
            let mut names: Vec<String> = scan.nearby.iter().map(|a| a.ssid.clone()).collect();
            names.sort();
            names.dedup();
            let homes: Vec<&crate::wifi::HomeNet> = s.wifi.home.iter().collect();
            let mut rows: Vec<(String, Vec<&Ap>, &'static str, Color32)> = names
                .into_iter()
                .map(|n| {
                    let aps: Vec<&Ap> = scan.nearby.iter().filter(|a| a.ssid == n).collect();
                    let home = homes.iter().find(|h| h.ssid == n);
                    let (flag, col) = if let Some(h) = home {
                        if aps.iter().any(|a| a.open && !h.open) {
                            ("Fake copy? (no password)", RED)
                        } else if aps.iter().any(|a| h.aps.iter().any(|k| k.bssid == a.bssid && !k.trusted)) {
                            ("Yours + unfamiliar access point", AMBER)
                        } else {
                            ("Yours", GREEN)
                        }
                    } else if homes.iter().any(|h| lookalike(&n, &h.ssid)) {
                        ("Look-alike of yours", RED)
                    } else if n.is_empty() {
                        ("Hidden name", FAINT)
                    } else {
                        ("", FAINT)
                    };
                    (n, aps, flag, col)
                })
                .collect();
            rows.sort_by(|a, b| {
                let rank = |c: Color32| if c == RED { 0 } else if c == AMBER { 1 } else if c == GREEN { 2 } else { 3 };
                rank(a.3).cmp(&rank(b.3)).then(b.1.iter().map(|x| x.signal).max().cmp(&a.1.iter().map(|x| x.signal).max()))
            });
            flow_card(ui, "NEARBY NETWORKS", |ui| {
                if live.last_scan > 0 {
                    ui.label(RichText::new(format!("{} networks in range, checked {}. Checked again every minute.", rows.len(), ago(Some(live.last_scan)))).size(12.5).color(MUTED));
                }
                ui.add_space(4.0);
                egui::Grid::new("nearby").num_columns(6).spacing([16.0, 6.0]).show(ui, |ui| {
                    for head in ["Name", "Security", "Signal", "Access points", "", ""] {
                        ui.label(RichText::new(head).size(12.0).color(MUTED));
                    }
                    ui.end_row();
                    for (n, aps, flag, col) in &rows {
                        ui.label(RichText::new(if n.is_empty() { "(hidden)" } else { n.as_str() }).strong().color(if *col == RED { RED } else { TEXT }));
                        // your own network shows its real security; the flag tells about an open copy
                        let open = match homes.iter().find(|h| &h.ssid == n) {
                            Some(h) => h.open,
                            None => aps.iter().any(|a| a.open),
                        };
                        let sec = homes.iter().find(|h| &h.ssid == n).map(|h| h.security.clone()).or_else(|| aps.iter().find(|a| !a.open).map(|a| a.security.clone())).unwrap_or_default();
                        ui.label(RichText::new(if open { "No password".to_string() } else { sec }).size(12.5).color(if open { AMBER } else { MUTED }));
                        ui.label(RichText::new(signal_text(aps.iter().map(|a| a.signal).max().unwrap_or(0))).size(12.5));
                        let chans: Vec<String> = {
                            let mut c: Vec<u32> = aps.iter().map(|a| a.channel).filter(|c| *c > 0).collect();
                            c.sort();
                            c.dedup();
                            c.iter().map(|c| c.to_string()).collect()
                        };
                        ui.label(RichText::new(format!("{}{}", aps.len(), if chans.is_empty() { String::new() } else { format!("  (channel {})", chans.join(", ")) })).size(12.5).color(MUTED));
                        if flag.is_empty() {
                            ui.label("");
                        } else {
                            pill(ui, flag, *col);
                        }
                        // not yours yet, has a name, and isn't a look-alike of yours: offer to pick it
                        if (flag.is_empty() || *col == FAINT) && !n.is_empty() {
                            if ui.small_button("This is my Wi-Fi").on_hover_text("Watch this network for fake copies").clicked() {
                                mark = Some(n.clone());
                            }
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
                if rows.is_empty() {
                    ui.label(RichText::new("No networks seen yet.").color(MUTED));
                }
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new(
                    "A fake copy (an \"evil twin\") uses your Wi-Fi's name to trick phones and laptops into joining it, so someone nearby can read what they send. \
                     Signs: a copy with no password, an access point you don't own carrying your name, or a name that only looks like yours.",
                )
                .size(12.0)
                .color(FAINT),
            );
        });
        if let Some((hi, bssid, yes)) = trust {
            if let Some(k) = s.wifi.home.get_mut(hi).and_then(|h| h.aps.iter_mut().find(|k| k.bssid == bssid)) {
                k.trusted = yes;
                s.dirty = true;
            }
        }
        if let Some(n) = mark {
            crate::wifi::mark_home(s, &n);
        }
        if let Some(hi) = forget_net {
            let h = s.wifi.home.remove(hi);
            s.wifi.not_mine.push(h.ssid);
            s.dirty = true;
        }
    }
}
