//! Network map: devices around the router, grouped by room or type, with room boxes you
//! draw, text labels, a floor plan picture behind it, and saving it as PNG or SVG.

use super::*;
use crate::model::{MapLabel, MapZone};
use std::collections::HashMap;

/// Colours offered for room boxes.
pub(super) const ZONE_COLORS: [[u8; 3]; 7] = [[0x4C, 0x9A, 0xFF], [0x34, 0xC7, 0x7B], [0xE9, 0xB6, 0x3B], [0xF2, 0x99, 0x2E], [0xE8, 0x6E, 0xB5], [0xA7, 0x7B, 0xF3], [0x5B, 0xC0, 0xDE]];

/// What's being edited in the small map dialog.
#[derive(Clone)]
pub(super) struct MapEdit {
    pub label: bool,
    pub id: u64,
    pub text: String,
    pub color: [u8; 3],
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// One line on the map, kept for the SVG drawing.
struct Line {
    pts: Vec<egui::Pos2>,
    color: Color32,
    width: f32,
    dashed: bool,
}

/// Copy a picture in as the floor plan (saved as PNG in the data folder).
pub(super) fn set_floorplan(s: &mut Shared, path: &std::path::Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("couldn't read it: {}", e))?;
    let img = image::load_from_memory(&bytes).map_err(|_| "that isn't a PNG or JPEG picture".to_string())?;
    let img = if img.width() > 3000 || img.height() > 3000 { img.thumbnail(3000, 3000) } else { img };
    let _ = std::fs::create_dir_all(crate::model::data_dir());
    let name = format!("floorplan-{}.png", now());
    img.save(crate::model::data_dir().join(&name)).map_err(|e| format!("couldn't save it: {}", e))?;
    let old = std::mem::replace(&mut s.settings.map_floorplan, name);
    if !old.is_empty() {
        let _ = std::fs::remove_file(crate::model::data_dir().join(old));
    }
    s.dirty = true;
    Ok(())
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 4);
    for ch in data.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if ch.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if ch.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn save_path(ext: &str) -> std::path::PathBuf {
    // (tests save into a scratch folder instead of Documents)
    std::env::var_os("HNW_EXPORT_DIR").map(std::path::PathBuf::from).unwrap_or_else(crate::util::documents_dir).join(format!("HomeNet-Watch-map-{}.{}", chrono::Local::now().format("%Y%m%d-%H%M"), ext))
}

impl App {
    pub(super) fn map(&mut self, ui: &mut Ui, s: &mut Shared) {
        let mut relayout = false;
        self.header(ui, s, "Network map", "How your devices connect \u{b7} drag to move \u{b7} click for details", |_this, ui, s| {
            if ui.button("\u{2728}  Arrange automatically").on_hover_text("Puts devices back in their automatic places (room boxes, labels and the floor plan stay)").clicked() {
                relayout = true;
            }
            ui.add_space(8.0);
            for (v, l) in [(2u8, "Room"), (1, "Type"), (0, "None")] {
                if ui.selectable_label(s.settings.map_group == v, l).clicked() {
                    s.settings.map_group = v;
                    s.dirty = true;
                }
            }
            ui.label(RichText::new("Group by").color(MUTED));
        });
        if relayout {
            for d in s.devices.iter_mut() {
                d.map_pos = None;
            }
            s.dirty = true;
        }

        // tools
        let mut add_zone = false;
        let mut add_label = false;
        let mut save_svg = false;
        ui.horizontal_wrapped(|ui| {
            if ui.button("+  Room box").on_hover_text("Draw a box for a room; devices you drag into it get that room").clicked() {
                add_zone = true;
            }
            if ui.button("+  Label").on_hover_text("A note anywhere on the map").clicked() {
                add_label = true;
            }
            if ui.selectable_label(self.floor_panel, "Floor plan\u{2026}").clicked() {
                self.floor_panel = !self.floor_panel;
            }
            if tick_box(ui, &mut s.settings.map_lines, "Connection lines").changed() {
                s.dirty = true;
            }
            ui.separator();
            if ui.button("Save as picture (PNG)").on_hover_text("The part of the map on screen, as a picture in your Documents folder").clicked() {
                self.map_png_wait = Some(Instant::now());
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            if ui.button("Save as drawing (SVG)").on_hover_text("The whole map as a sharp drawing that opens in any web browser, in your Documents folder").clicked() {
                save_svg = true;
            }
            ui.add_space(10.0);
            for (l, c) in [("Online", GREEN), ("Slow / partial", AMBER), ("Offline", RED), ("Checking", BLUE), ("Paused", GRAY)] {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 16.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.5, c);
                ui.label(RichText::new(l).size(12.0).color(MUTED));
            }
        });
        if self.floor_panel {
            self.floor_plan_panel(ui, s);
        }
        // test pictures can ask for the drawing too
        if self.screenshot.is_some() && std::env::var_os("HNW_EXPORT_DIR").is_some() && self.frames == 90 {
            save_svg = true;
        }
        // a picture dropped on the window becomes the floor plan
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if let Some(p) = dropped.first() {
            self.toast = Some((
                match set_floorplan(s, p) {
                    Ok(()) => "Floor plan added. Drag devices onto their places.".into(),
                    Err(e) => format!("Couldn't use that picture: {}", e),
                },
                Instant::now(),
            ));
        }
        ui.add_space(6.0);

        // ── layout ──
        let router_id = s
            .gateway
            .and_then(|g| s.devices.iter().find(|d| d.ip == g && d.kind != DeviceKind::Internet))
            .or_else(|| s.devices.iter().find(|d| d.kind == DeviceKind::Router))
            .map(|d| d.id);
        let inet_id = s.devices.iter().find(|d| d.kind == DeviceKind::Internet).map(|d| d.id);
        let mut others: Vec<(u8, u32, u64)> = s.devices.iter().filter(|d| d.listed() && Some(d.id) != router_id && Some(d.id) != inet_id).map(|d| (d.kind as u8, u32::from(d.ip), d.id)).collect();
        others.sort();
        let others: Vec<u64> = others.into_iter().map(|x| x.2).collect();
        let auto: Vec<u64> = others.iter().cloned().filter(|id| s.device(*id).map(|d| d.map_pos.is_none()).unwrap_or(false)).collect();

        let avail = ui.available_size();
        let w = avail.x - 14.0;
        let margin = 24.0;
        let mut cols = (((w - 2.0 * margin) / 124.0).floor() as usize).max(2);
        if cols % 2 == 1 {
            cols -= 1;
        }
        // devices whose room has a box go inside it
        let zone_of = |d: &Device| s.settings.map_zones.iter().position(|z| !d.group.trim().is_empty() && z.name.trim().eq_ignore_ascii_case(d.group.trim()));
        let mut in_zone: Vec<Vec<u64>> = vec![vec![]; s.settings.map_zones.len()];
        let mut groups: Vec<(String, Vec<u64>)> = vec![];
        for id in &auto {
            let Some(d) = s.device(*id) else { continue };
            if let Some(zi) = zone_of(d) {
                in_zone[zi].push(*id);
                continue;
            }
            let key = match s.settings.map_group {
                1 => d.kind.label().to_string(),
                2 => if d.group.trim().is_empty() { "No room set".to_string() } else { d.group.trim().to_string() },
                _ => String::new(),
            };
            match groups.iter_mut().find(|g| g.0 == key) {
                Some(g) => g.1.push(*id),
                None => groups.push((key, vec![*id])),
            }
        }
        if s.settings.map_group == 2 {
            groups.sort_by(|a, b| (a.0 == "No room set", a.0.to_lowercase()).cmp(&(b.0 == "No room set", b.0.to_lowercase())));
        }
        let group_gap = if s.settings.map_group == 0 { 0.0 } else { 34.0 };
        let rows: usize = groups.iter().map(|g| (g.1.len() + cols - 1) / cols).sum();
        // room boxes sit above the automatic rows unless they were placed lower
        let zones_bottom = s.settings.map_zones.iter().map(|z| z.rect[1] + z.rect[3]).fold(0.0f32, f32::max);
        let (top_inet, top_router, row_h) = (58.0, 178.0, 106.0);
        let y0 = 318.0 + group_gap;
        let floor = self.floor_texture(ui.ctx(), &s.settings.map_floorplan);
        let floor_h = floor.as_ref().map(|(_, size)| w * size[1] as f32 / size[0].max(1) as f32).unwrap_or(0.0);
        let dragged_bottom = s.devices.iter().filter_map(|d| d.map_pos).map(|p| p[1] + 70.0).fold(0.0f32, f32::max);
        let labels_bottom = s.settings.map_labels.iter().map(|l| l.pos[1] + 30.0).fold(0.0f32, f32::max);
        let content_h = (y0 + rows as f32 * row_h + groups.len() as f32 * group_gap)
            .max(avail.y - 4.0)
            .max(dragged_bottom)
            .max(zones_bottom + 20.0)
            .max(labels_bottom)
            .max(floor_h);
        let cellw = (w - 2.0 * margin) / cols as f32;

        if add_zone {
            let id = s.take_id();
            let n = s.settings.map_zones.len();
            let y = 240.0 + (n as f32 * 30.0) % 200.0;
            s.settings.map_zones.push(MapZone { id, name: format!("Room {}", n + 1), color: ZONE_COLORS[n % ZONE_COLORS.len()], rect: [margin + 20.0 + (n as f32 * 40.0) % 300.0, y, 340.0, 230.0] });
            self.map_edit = Some(MapEdit { label: false, id, text: format!("Room {}", n + 1), color: ZONE_COLORS[n % ZONE_COLORS.len()] });
            s.dirty = true;
        }
        if add_label {
            let id = s.take_id();
            s.settings.map_labels.push(MapLabel { id, text: "Label".into(), pos: [w / 2.0 + 160.0, 90.0] });
            self.map_edit = Some(MapEdit { label: true, id, text: "Label".into(), color: [0, 0, 0] });
            s.dirty = true;
        }

        let mut clicked: Option<u64> = None;
        let mut drag: Option<(u64, egui::Pos2)> = None;
        let mut dropped_dev: Option<u64> = None;
        let mut zone_moves: Vec<(usize, [f32; 4])> = vec![];
        let mut label_moves: Vec<(usize, [f32; 2])> = vec![];
        let mut edit: Option<MapEdit> = None;
        let mut bg_clicked = false;
        let mut svg: Option<String> = None;
        let mut visible = egui::Rect::NOTHING;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let (rect, bg_resp) = ui.allocate_exact_size(vec2(w, content_h), Sense::click());
            visible = ui.clip_rect().intersect(rect);
            bg_clicked = bg_resp.clicked();
            let p = ui.painter_at(rect);
            p.rect(rect, 12.0, Color32::from_rgb(0x10, 0x17, 0x24), Stroke::new(1.0f32, BORDER), StrokeKind::Inside);
            if let Some((tex, _)) = &floor {
                let r = egui::Rect::from_min_size(rect.min, vec2(w, floor_h));
                let a = (s.settings.map_floorplan_opacity.clamp(0.1, 1.0) * 255.0) as u8;
                p.image(tex.id(), r, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha(a));
            } else {
                let step = 28.0;
                let mut gx = rect.left() + step;
                while gx < rect.right() {
                    let mut gy = rect.top() + step;
                    while gy < rect.bottom() {
                        p.circle_filled(pos2(gx, gy), 1.0, BORDER);
                        gy += step;
                    }
                    gx += step;
                }
            }

            // ── room boxes ──
            for (zi, z) in s.settings.map_zones.iter().enumerate() {
                let zr = egui::Rect::from_min_size(rect.min + vec2(z.rect[0], z.rect[1]), vec2(z.rect[2], z.rect[3]));
                let col = rgb(z.color);
                p.rect(zr, 10.0, col.gamma_multiply(0.10), Stroke::new(1.5f32, col.gamma_multiply(0.75)), StrokeKind::Inside);
                let bar = egui::Rect::from_min_size(zr.min, vec2(zr.width(), 26.0));
                p.text(bar.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, &z.name, FontId::proportional(13.5), col);
                let bar_resp = ui.interact(bar, ui.id().with(("zone", z.id)), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab).on_hover_text("Drag to move \u{b7} double-click to rename or delete");
                if bar_resp.dragged() {
                    let d = bar_resp.drag_delta();
                    zone_moves.push((zi, [(z.rect[0] + d.x).clamp(0.0, w - 60.0), (z.rect[1] + d.y).max(0.0), z.rect[2], z.rect[3]]));
                }
                if bar_resp.double_clicked() {
                    edit = Some(MapEdit { label: false, id: z.id, text: z.name.clone(), color: z.color });
                }
                let handle = egui::Rect::from_min_size(zr.max - vec2(16.0, 16.0), vec2(16.0, 16.0));
                for k in 0..3 {
                    let o = 4.0 + k as f32 * 4.0;
                    p.line_segment([pos2(zr.max.x - o, zr.max.y - 3.0), pos2(zr.max.x - 3.0, zr.max.y - o)], Stroke::new(1.2f32, col.linear_multiply(0.8)));
                }
                let h_resp = ui.interact(handle, ui.id().with(("zone-size", z.id)), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeNwSe);
                if h_resp.dragged() {
                    let d = h_resp.drag_delta();
                    zone_moves.push((zi, [z.rect[0], z.rect[1], (z.rect[2] + d.x).max(140.0), (z.rect[3] + d.y).max(100.0)]));
                }
            }

            // ── where everything goes ──
            let cx = rect.center().x;
            let mut pos: HashMap<u64, egui::Pos2> = HashMap::new();
            for d in &s.devices {
                if let Some(mp) = d.map_pos {
                    pos.insert(d.id, rect.min + vec2(mp[0], mp[1]));
                }
            }
            if let Some(id) = inet_id {
                pos.entry(id).or_insert(pos2(cx, rect.top() + top_inet));
            }
            if let Some(id) = router_id {
                pos.entry(id).or_insert(pos2(cx, rect.top() + top_router));
            }
            for (zi, ids) in in_zone.iter().enumerate() {
                let z = &s.settings.map_zones[zi];
                let zcols = (((z.rect[2] - 16.0) / 112.0).floor() as usize).max(1);
                for (i, id) in ids.iter().enumerate() {
                    let (row, col) = (i / zcols, i % zcols);
                    pos.insert(*id, rect.min + vec2(z.rect[0] + 64.0 + col as f32 * 112.0, z.rect[1] + 58.0 + row as f32 * 100.0));
                }
            }
            let mut headings: Vec<(String, f32)> = vec![];
            let mut row_base = 0usize;
            let rows_top = y0.max(zones_bottom + 80.0);
            for (gi, (label, ids)) in groups.iter().enumerate() {
                let gy = rect.top() + rows_top + row_base as f32 * row_h + gi as f32 * group_gap;
                if !label.is_empty() {
                    headings.push((format!("{}  \u{b7}  {}", label, ids.len()), gy - 72.0));
                }
                for (i, id) in ids.iter().enumerate() {
                    let row = i / cols;
                    let col = i % cols;
                    let in_row = (ids.len() - row * cols).min(cols);
                    let x0 = rect.left() + margin + (cols - in_row) as f32 * cellw / 2.0;
                    pos.insert(*id, pos2(x0 + (col as f32 + 0.5) * cellw, gy + row as f32 * row_h));
                }
                row_base += (ids.len() + cols - 1) / cols;
            }
            for (h, y) in &headings {
                let r = egui::Rect::from_min_size(pos2(rect.left() + margin - 6.0, *y - 11.0), vec2(w - 2.0 * margin + 12.0, 22.0));
                p.rect_filled(r, 6.0, CARD.linear_multiply(0.9));
                p.text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, h, FontId::proportional(12.5), GOLD);
            }
            let hub = router_id.and_then(|id| pos.get(&id).cloned()).unwrap_or(pos2(cx, rect.top() + top_router));

            // ── lines ──
            let mut lines: Vec<Line> = vec![];
            if s.settings.map_lines {
                if let (Some(id), Some(ip)) = (inet_id, inet_id.and_then(|id| pos.get(&id).cloned())) {
                    let down = s.device(id).map(|d| d.status == Status::Down).unwrap_or(false);
                    lines.push(Line { pts: vec![ip, hub], color: if down { RED } else { BLUE.linear_multiply(0.8) }, width: 3.0, dashed: down });
                }
                let mut ordered: Vec<&Device> = others.iter().filter_map(|id| s.device(*id)).collect();
                ordered.sort_by_key(|d| match d.status {
                    Status::Down => 3,
                    Status::Warning => 2,
                    Status::Paused => 0,
                    _ => 1,
                });
                for d in ordered {
                    let Some(pt) = pos.get(&d.id).cloned() else { continue };
                    let (c, wdt) = match d.status {
                        Status::Down => (RED.linear_multiply(0.85), 1.8f32),
                        Status::Warning => (AMBER.linear_multiply(0.7), 1.8),
                        Status::Paused => (GRAY.linear_multiply(0.5), 1.4),
                        _ => (Color32::from_rgb(0x2E, 0x50, 0x78), 1.6),
                    };
                    let bus_y = pt.y - 46.0;
                    let pts = if bus_y > hub.y + 20.0 { vec![hub, pos2(hub.x, bus_y), pos2(pt.x, bus_y), pt] } else { vec![hub, pt] };
                    lines.push(Line { pts, color: c, width: wdt, dashed: d.status == Status::Down });
                }
            }
            for l in &lines {
                if l.dashed {
                    p.extend(egui::Shape::dashed_line(&l.pts, Stroke::new(l.width, l.color), 7.0, 5.0));
                } else {
                    p.add(egui::Shape::line(l.pts.clone(), Stroke::new(l.width, l.color)));
                }
            }

            // ── devices ──
            let time = ui.input(|i| i.time) as f32;
            let max_chars = ((cellw - 10.0) / 6.8) as usize;
            for d in &s.devices {
                let Some(c) = pos.get(&d.id).cloned() else { continue };
                let big = Some(d.id) == router_id || Some(d.id) == inet_id;
                let r = if big { 30.0 } else { 21.0 };
                let node_rect = egui::Rect::from_center_size(c, vec2(r * 2.0, r * 2.0));
                let resp = ui.interact(node_rect, ui.id().with(("node", d.id)), Sense::click_and_drag());
                let col = status_color(d.status);
                let sel = self.selected == Some(d.id);
                if sel {
                    p.circle_filled(c, r + 9.0, BLUE.linear_multiply(0.2));
                }
                if d.status == Status::Down {
                    let pulse = (time * 3.0).sin() * 0.5 + 0.5;
                    p.circle_stroke(c, r + 4.0 + pulse * 4.0, Stroke::new(2.0f32, RED.linear_multiply(0.5 * (1.0 - pulse))));
                    ui.ctx().request_repaint();
                }
                p.circle_filled(c, r, if resp.hovered() { CARD_HI } else { CARD });
                p.circle_stroke(c, r, Stroke::new(if sel { 3.0f32 } else { 2.2 }, col));
                p.text(c, Align2::CENTER_CENTER, d.kind.icon(), FontId::proportional(if big { 24.0 } else { 16.0 }), TEXT);
                let badge = c + vec2(r * 0.72, -r * 0.72);
                p.circle_filled(badge, 5.0, col);
                p.circle_stroke(badge, 5.0, Stroke::new(1.5f32, BG));
                let limit = if big { 30 } else { max_chars.max(8) };
                let mut name = d.name.clone();
                if name.chars().count() > limit {
                    name = name.chars().take(limit - 1).collect::<String>() + "\u{2026}";
                }
                // a dark backing keeps names readable on a floor plan
                if floor.is_some() {
                    let g = p.layout_no_wrap(name.clone(), FontId::proportional(12.5), TEXT);
                    p.rect_filled(egui::Rect::from_center_size(c + vec2(0.0, r + 17.0), vec2(g.size().x + 10.0, 32.0)), 5.0, BG.linear_multiply(0.85));
                }
                p.text(c + vec2(0.0, r + 10.0), Align2::CENTER_CENTER, name, FontId::proportional(12.5), TEXT);
                let sub = if d.kind == DeviceKind::Internet { ms(d.latency) } else { format!("{} \u{b7} {}", d.ip, ms(d.latency)) };
                p.text(c + vec2(0.0, r + 25.0), Align2::CENTER_CENTER, sub, FontId::proportional(10.5), MUTED);
                let resp = resp.on_hover_text(format!(
                    "{}\n{} \u{b7} {}\n{} \u{b7} {}{}\nUptime {}",
                    d.name,
                    d.kind.label(),
                    d.ip,
                    d.status.label(),
                    ms(d.latency),
                    if d.group.trim().is_empty() { String::new() } else { format!("\nRoom: {}", d.group.trim()) },
                    d.uptime_pct().map(|v| format!("{:.1}%", v)).unwrap_or_else(|| "\u{2014}".into())
                ));
                if resp.dragged() {
                    let np = c + resp.drag_delta();
                    let np = pos2(np.x.clamp(rect.left() + 30.0, rect.right() - 30.0), np.y.clamp(rect.top() + 30.0, rect.bottom() - 40.0));
                    drag = Some((d.id, pos2(np.x - rect.left(), np.y - rect.top())));
                }
                if resp.drag_stopped() {
                    dropped_dev = Some(d.id);
                }
                if resp.clicked() {
                    clicked = Some(d.id);
                }
            }

            // ── labels ──
            for (li, l) in s.settings.map_labels.iter().enumerate() {
                let at = rect.min + vec2(l.pos[0], l.pos[1]);
                let g = p.layout_no_wrap(l.text.clone(), FontId::proportional(14.0), TEXT);
                let lr = egui::Rect::from_min_size(at, g.size() + vec2(16.0, 10.0));
                p.rect(lr, 6.0, CARD.linear_multiply(0.92), Stroke::new(1.0f32, BORDER), StrokeKind::Inside);
                p.galley(at + vec2(8.0, 5.0), g, TEXT);
                let resp = ui.interact(lr, ui.id().with(("label", l.id)), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab).on_hover_text("Drag to move \u{b7} double-click to change or delete");
                if resp.dragged() {
                    let d = resp.drag_delta();
                    label_moves.push((li, [(l.pos[0] + d.x).clamp(0.0, w - 40.0), (l.pos[1] + d.y).max(0.0)]));
                }
                if resp.double_clicked() {
                    edit = Some(MapEdit { label: true, id: l.id, text: l.text.clone(), color: [0, 0, 0] });
                }
            }
            if s.devices.len() <= 2 && s.scan.running {
                p.text(pos2(cx, rect.top() + y0), Align2::CENTER_CENTER, "Looking for devices\u{2026}", FontId::proportional(15.0), MUTED);
            }

            if save_svg {
                svg = Some(self.map_svg(s, rect, w, content_h, floor_h, &pos, &lines, router_id, inet_id));
            }
        });

        // ── apply what happened ──
        for (zi, r) in zone_moves {
            if let Some(z) = s.settings.map_zones.get_mut(zi) {
                z.rect = r;
            }
            s.dirty = true;
        }
        for (li, p) in label_moves {
            if let Some(l) = s.settings.map_labels.get_mut(li) {
                l.pos = p;
            }
            s.dirty = true;
        }
        if let Some((id, np)) = drag {
            if let Some(d) = s.device_mut(id) {
                d.map_pos = Some([np.x, np.y]);
            }
            s.dirty = true;
        }
        if let Some(id) = dropped_dev {
            // dropped inside a room box: it's in that room now
            let at = s.device(id).and_then(|d| d.map_pos);
            let zone = at.and_then(|p| s.settings.map_zones.iter().find(|z| p[0] >= z.rect[0] && p[0] <= z.rect[0] + z.rect[2] && p[1] >= z.rect[1] && p[1] <= z.rect[1] + z.rect[3]).map(|z| z.name.clone()));
            if let (Some(room), Some(d)) = (zone, s.device_mut(id)) {
                if !d.group.trim().eq_ignore_ascii_case(room.trim()) {
                    d.group = room.clone();
                    let msg = format!("{} is now in {}.", d.name, room);
                    s.dirty = true;
                    self.toast = Some((msg, Instant::now()));
                }
            }
        }
        if let Some(id) = clicked {
            self.selected = Some(id);
        } else if bg_clicked {
            self.selected = None;
        }
        if edit.is_some() {
            self.map_edit = edit;
        }
        if let Some(text) = svg {
            let path = save_path("svg");
            self.toast = Some((
                match std::fs::write(&path, text) {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(e) => format!("Couldn't save: {}", e),
                },
                Instant::now(),
            ));
        }
        self.map_png_save(ui.ctx(), visible);
        self.map_edit_dialog(ui.ctx(), s);
    }

    /// The floor plan picture as a texture (loaded once).
    fn floor_texture(&mut self, ctx: &egui::Context, name: &str) -> Option<(egui::TextureHandle, [usize; 2])> {
        if name.is_empty() {
            self.floor_tex = None;
            return None;
        }
        if self.floor_tex.as_ref().map(|t| t.0 != name).unwrap_or(true) {
            let img = image::open(crate::model::data_dir().join(name)).ok()?.to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            let tex = ctx.load_texture("floorplan", ci, egui::TextureOptions::LINEAR);
            self.floor_tex = Some((name.to_string(), tex, size));
        }
        self.floor_tex.as_ref().map(|t| (t.1.clone(), t.2))
    }

    fn floor_plan_panel(&mut self, ui: &mut Ui, s: &mut Shared) {
        flow_card(ui, "FLOOR PLAN", |ui| {
            ui.label("Put a picture of your home's layout behind the map (a PNG or JPEG: a drawing, a photo of a sketch, or a plan from your house documents), then drag devices to where they are.");
            ui.horizontal(|ui| {
                ui.label(RichText::new("Drag a picture onto this window, or type where it is:").size(12.5).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut self.floor_path).hint_text("C:\\Users\\you\\Pictures\\plan.png").desired_width(300.0));
                if ui.button("Use this picture").clicked() {
                    let p = std::path::PathBuf::from(self.floor_path.trim().trim_matches('"'));
                    self.toast = Some((
                        match set_floorplan(s, &p) {
                            Ok(()) => {
                                self.floor_path.clear();
                                "Floor plan added. Drag devices onto their places.".into()
                            }
                            Err(e) => format!("Couldn't use that picture: {}", e),
                        },
                        Instant::now(),
                    ));
                }
            });
            if !s.settings.map_floorplan.is_empty() {
                ui.horizontal(|ui| {
                    ui.label("Show it");
                    if ui.add(egui::Slider::new(&mut s.settings.map_floorplan_opacity, 0.1..=1.0).show_value(false).text("faint to strong")).changed() {
                        s.dirty = true;
                    }
                    if ui.button("Remove floor plan").clicked() {
                        let old = std::mem::take(&mut s.settings.map_floorplan);
                        let _ = std::fs::remove_file(crate::model::data_dir().join(old));
                        s.dirty = true;
                    }
                });
                ui.label(RichText::new("Tip: untick Connection lines for a cleaner look on a floor plan.").size(12.0).color(FAINT));
            }
        });
        ui.add_space(6.0);
    }

    /// Finish a "Save as picture": crop the window picture to the visible map.
    fn map_png_save(&mut self, ctx: &egui::Context, visible: egui::Rect) {
        let Some(asked) = self.map_png_wait else { return };
        let shot: Option<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        let Some(img) = shot else {
            if asked.elapsed().as_secs() > 5 {
                self.map_png_wait = None;
                self.toast = Some(("Couldn't take the picture. Try again.".into(), Instant::now()));
            }
            return;
        };
        self.map_png_wait = None;
        let ppp = ctx.pixels_per_point();
        let [iw, ih] = img.size;
        let x0 = ((visible.left() * ppp) as usize).min(iw);
        let y0 = ((visible.top() * ppp) as usize).min(ih);
        let x1 = ((visible.right() * ppp) as usize).min(iw);
        let y1 = ((visible.bottom() * ppp) as usize).min(ih);
        let (cw, ch) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
        let mut buf = image::RgbaImage::new(cw as u32, ch as u32);
        for y in 0..ch {
            for x in 0..cw {
                buf.put_pixel(x as u32, y as u32, image::Rgba(img.pixels[(y0 + y) * iw + x0 + x].to_array()));
            }
        }
        let path = save_path("png");
        self.toast = Some((
            match buf.save(&path) {
                Ok(()) => format!("Saved {}", path.display()),
                Err(e) => format!("Couldn't save: {}", e),
            },
            Instant::now(),
        ));
    }

    /// The whole map as an SVG drawing.
    #[allow(clippy::too_many_arguments)]
    fn map_svg(&self, s: &Shared, rect: egui::Rect, w: f32, h: f32, floor_h: f32, pos: &HashMap<u64, egui::Pos2>, lines: &[Line], router_id: Option<u64>, inet_id: Option<u64>) -> String {
        let o = rect.min;
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\" font-family=\"Segoe UI, Helvetica, Arial, sans-serif\">\n<rect width=\"{w:.0}\" height=\"{h:.0}\" rx=\"12\" fill=\"#101724\"/>\n"
        );
        if !s.settings.map_floorplan.is_empty() {
            if let Ok(bytes) = std::fs::read(crate::model::data_dir().join(&s.settings.map_floorplan)) {
                out.push_str(&format!(
                    "<image href=\"data:image/png;base64,{}\" x=\"0\" y=\"0\" width=\"{:.0}\" height=\"{:.0}\" opacity=\"{:.2}\"/>\n",
                    b64(&bytes),
                    w,
                    floor_h,
                    s.settings.map_floorplan_opacity
                ));
            }
        }
        for z in &s.settings.map_zones {
            let c = hex(rgb(z.color));
            out.push_str(&format!(
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"10\" fill=\"{c}\" fill-opacity=\"0.10\" stroke=\"{c}\" stroke-opacity=\"0.7\" stroke-width=\"1.5\"/>\n<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"13.5\" fill=\"{c}\">{}</text>\n",
                z.rect[0],
                z.rect[1],
                z.rect[2],
                z.rect[3],
                z.rect[0] + 10.0,
                z.rect[1] + 18.0,
                esc(&z.name)
            ));
        }
        for l in lines {
            let pts: Vec<String> = l.pts.iter().map(|p| format!("{:.1},{:.1}", p.x - o.x, p.y - o.y)).collect();
            out.push_str(&format!(
                "<polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"{:.2}\" stroke-width=\"{:.1}\"{}/>\n",
                pts.join(" "),
                hex(l.color),
                l.color.a() as f32 / 255.0,
                l.width,
                if l.dashed { " stroke-dasharray=\"7 5\"" } else { "" }
            ));
        }
        for d in &s.devices {
            let Some(c) = pos.get(&d.id) else { continue };
            let (x, y) = (c.x - o.x, c.y - o.y);
            let big = Some(d.id) == router_id || Some(d.id) == inet_id;
            let r = if big { 30.0 } else { 21.0 };
            let col = hex(status_color(d.status));
            out.push_str(&format!(
                "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{r}\" fill=\"#172131\" stroke=\"{col}\" stroke-width=\"2.2\"/>\n<text x=\"{x:.1}\" y=\"{:.1}\" font-size=\"{}\" text-anchor=\"middle\">{}</text>\n<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"5\" fill=\"{col}\" stroke=\"#0E141F\" stroke-width=\"1.5\"/>\n<text x=\"{x:.1}\" y=\"{:.1}\" font-size=\"12.5\" fill=\"#DCE3EE\" text-anchor=\"middle\">{}</text>\n<text x=\"{x:.1}\" y=\"{:.1}\" font-size=\"10.5\" fill=\"#8A97AB\" text-anchor=\"middle\">{}</text>\n",
                y + if big { 8.0 } else { 6.0 },
                if big { 22 } else { 15 },
                esc(d.kind.icon()),
                x + r * 0.72,
                y - r * 0.72,
                y + r + 14.0,
                esc(&d.name),
                y + r + 28.0,
                esc(&if d.kind == DeviceKind::Internet { ms(d.latency) } else { format!("{} \u{b7} {}", d.ip, ms(d.latency)) })
            ));
        }
        for l in &s.settings.map_labels {
            let width = 16.0 + l.text.chars().count() as f32 * 7.6;
            out.push_str(&format!(
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"27\" rx=\"6\" fill=\"#172131\" stroke=\"#253348\"/>\n<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"14\" fill=\"#DCE3EE\">{}</text>\n",
                l.pos[0],
                l.pos[1],
                width,
                l.pos[0] + 8.0,
                l.pos[1] + 18.5,
                esc(&l.text)
            ));
        }
        out.push_str(&format!(
            "<text x=\"{:.0}\" y=\"{:.0}\" font-size=\"11\" fill=\"#556276\" text-anchor=\"end\">HomeNet Watch by DDID \u{b7} {}</text>\n</svg>\n",
            w - 12.0,
            h - 10.0,
            chrono::Local::now().format("%Y-%m-%d %H:%M")
        ));
        out
    }

    /// Rename, recolour or delete a room box or label.
    fn map_edit_dialog(&mut self, ctx: &egui::Context, s: &mut Shared) {
        let Some(mut e) = self.map_edit.take() else { return };
        let mut keep = true;
        let mut delete = false;
        egui::Window::new(if e.label { "Label" } else { "Room box" })
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(if e.label { "Text" } else { "Room name (devices dropped in the box get this room)" });
                let r = ui.add(egui::TextEdit::singleline(&mut e.text).desired_width(280.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    keep = false;
                }
                if !e.label {
                    ui.horizontal(|ui| {
                        for c in ZONE_COLORS {
                            let (rr, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                            ui.painter().circle_filled(rr.center(), 9.0, rgb(c));
                            if c == e.color {
                                ui.painter().circle_stroke(rr.center(), 11.0, Stroke::new(2.0f32, TEXT));
                            }
                            if resp.clicked() {
                                e.color = c;
                            }
                        }
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Done").clicked() {
                        keep = false;
                    }
                    if ui.button(RichText::new("Delete").color(RED)).clicked() {
                        delete = true;
                        keep = false;
                    }
                });
            });
        // apply as you type
        if e.label {
            if delete {
                s.settings.map_labels.retain(|l| l.id != e.id);
            } else if let Some(l) = s.settings.map_labels.iter_mut().find(|l| l.id == e.id) {
                l.text = if e.text.trim().is_empty() { "Label".into() } else { e.text.clone() };
            }
        } else if delete {
            s.settings.map_zones.retain(|z| z.id != e.id);
        } else if let Some(z) = s.settings.map_zones.iter_mut().find(|z| z.id == e.id) {
            let old = z.name.clone();
            let new = if e.text.trim().is_empty() { "Room".to_string() } else { e.text.trim().to_string() };
            z.color = e.color;
            if old != new {
                z.name = new.clone();
                // devices in that room follow the new name
                for d in s.devices.iter_mut().filter(|d| d.group.trim().eq_ignore_ascii_case(old.trim())) {
                    d.group = new.clone();
                }
            }
        }
        s.dirty = true;
        if keep {
            self.map_edit = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches() {
        assert_eq!(super::b64(b"Man"), "TWFu");
        assert_eq!(super::b64(b"Ma"), "TWE=");
        assert_eq!(super::b64(b"M"), "TQ==");
        assert_eq!(super::esc("a<b & \"c\""), "a&lt;b &amp; &quot;c&quot;");
    }
}
