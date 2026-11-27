//! Drawing with tiny-skia straight into the Wayland shm buffer.
//! The buffer is B,G,R,A in memory while tiny-skia writes R,G,B,A, so every colour is built with
//! red and blue swapped (`col`); no per-pixel conversion is needed.

use std::time::Instant;

use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, PixmapMut, Rect, Stroke, Transform};

use crate::{
    game::{clock, level_scale, Game, Mode, Phase, FLASH, GOAL_HITS, UP_ACCURACY},
    math::{Camera, Frustum, Vec3},
    persist::{Config, History},
    text::{Align, Text},
};

pub struct Scene<'a> {
    pub cfg: &'a Config,
    pub game: &'a Game,
    pub base: &'a Camera,
    pub hist: &'a History,
    pub text: Option<&'a Text>,
    pub hover: Option<usize>,
    pub now: Instant,
}

const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];
const GOLD: [u8; 3] = [235, 203, 139];
const GREEN: [u8; 3] = [163, 230, 140];
const RED: [u8; 3] = [240, 128, 128];

fn col(rgb: [u8; 3], a: f32) -> Color {
    Color::from_rgba8(rgb[2], rgb[1], rgb[0], (a.clamp(0.0, 1.0) * 255.0) as u8)
}

fn shade(rgb: [u8; 3], k: f32) -> [u8; 3] {
    rgb.map(|v| (v as f32 * k).clamp(0.0, 255.0) as u8)
}

fn paint(c: Color, aa: bool) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = aa;
    p
}

fn circle(x: f32, y: f32, r: f32) -> Option<Path> {
    PathBuilder::from_circle(x, y, r.max(0.5))
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

fn text_shadowed(s: &Scene, buf: &mut [u8], w: u32, h: u32, t: &str, x: f32, y: f32, px: f32, rgb: [u8; 3], a: f32, align: Align) {
    if let Some(tx) = s.text {
        tx.draw(buf, w, h, t, x + 1.0, y + 1.5, px, BLACK, a * 0.55, align);
        tx.draw(buf, w, h, t, x, y, px, rgb, a, align);
    }
}

/// The round's targets on screen with the camera looking straight ahead (where 2D draws them).
pub fn target_circles(game: &Game, base: &Camera, now: Instant) -> Vec<(f32, f32, f32)> {
    let cam = Camera { yaw: 0.0, pitch: 0.0, ..*base };
    (0..3).filter_map(|i| cam.project_sphere(game.targets[i], game.radius(i, now))).collect()
}

/// The two resting "start" balls in the middle of the wallpaper: 2D on the left, 3D on the right.
pub fn start_balls(w: u32, h: u32) -> [(Mode, f32, f32, f32); 2] {
    let (cx, cy, r) = (w as f32 / 2.0, h as f32 / 2.0, 34.0);
    [(Mode::Desktop, cx - 95.0, cy, r), (Mode::Room, cx + 95.0, cy, r)]
}

fn draw_target(pm: &mut PixmapMut, x: f32, y: f32, r: f32, rgb: [u8; 3], a: f32) {
    if let Some(p) = circle(x, y, r) {
        pm.fill_path(&p, &paint(col(rgb, a), true), FillRule::Winding, Transform::identity(), None);
        let mut st = Stroke::default();
        st.width = (r * 0.08).max(1.0);
        pm.stroke_path(&p, &paint(col(shade(rgb, 0.55), a), true), &st, Transform::identity(), None);
    }
    // a soft highlight so it reads as a sphere
    if let Some(p) = circle(x - r * 0.3, y - r * 0.32, r * 0.42) {
        pm.fill_path(&p, &paint(col(WHITE, a * 0.28), true), FillRule::Winding, Transform::identity(), None);
    }
}

/// The 2D start ball is flat with a white ring; the 3D one is a shaded sphere.
fn draw_flat_target(pm: &mut PixmapMut, x: f32, y: f32, r: f32, rgb: [u8; 3], a: f32) {
    if let Some(p) = circle(x, y, r) {
        pm.fill_path(&p, &paint(col(rgb, a), true), FillRule::Winding, Transform::identity(), None);
    }
    if let Some(p) = circle(x, y, r * 0.78) {
        let mut st = Stroke::default();
        st.width = (r * 0.09).max(1.5);
        pm.stroke_path(&p, &paint(col(WHITE, a * 0.85), true), &st, Transform::identity(), None);
    }
}

pub fn draw_idle(buf: &mut [u8], w: u32, h: u32, s: &Scene) {
    let balls = start_balls(w, h);
    {
        let Some(mut pm) = PixmapMut::from_bytes(buf, w, h) else { return };
        pm.fill(Color::TRANSPARENT);
        for (i, &(mode, x, y, r)) in balls.iter().enumerate() {
            let a = if s.hover == Some(i) { 0.95 } else { s.cfg.idle_alpha };
            match mode {
                Mode::Desktop => draw_flat_target(&mut pm, x, y, r, s.cfg.target_color, a),
                Mode::Room => draw_target(&mut pm, x, y, r, s.cfg.target_color, a),
            }
        }
    }
    for (i, &(mode, x, y, r)) in balls.iter().enumerate() {
        let hot = s.hover == Some(i);
        let a = if hot { 1.0 } else { (s.cfg.idle_alpha + 0.25).min(1.0) };
        text_shadowed(s, buf, w, h, mode.label(), x, y + 8.0, 22.0, WHITE, a, Align::Center);
        let best = s.hist.best(mode).map_or("-".to_string(), |b| b.score.to_string());
        let a = if hot { 0.95 } else { (s.cfg.idle_alpha + 0.1).min(1.0) };
        text_shadowed(s, buf, w, h, &format!("level {}", s.hist.level(mode)), x, y + r + 24.0, 14.0, WHITE, a, Align::Center);
        text_shadowed(s, buf, w, h, &format!("best {best}"), x, y + r + 42.0, 12.0, WHITE, a * 0.85, Align::Center);
    }
    let hint = match s.hover.map(|i| balls[i].0) {
        Some(Mode::Desktop) => "2D: hit the targets on your desktop with your mouse",
        Some(Mode::Room) => "3D: Project Aim's room, the mouse turns the camera",
        None => "aim trainer  ·  click a ball to start",
    };
    let a = if s.hover.is_some() { 0.95 } else { s.cfg.idle_alpha };
    text_shadowed(s, buf, w, h, hint, w as f32 / 2.0, balls[0].2 - balls[0].3 - 22.0, 14.0, WHITE, a, Align::Center);
}

/// Desktop mode round: the wallpaper stays visible; targets at full strength, HUD at the top.
/// The cursor is the compositor's crosshair, so moving the mouse needs no redraw.
pub fn draw_desktop_round(buf: &mut [u8], w: u32, h: u32, s: &Scene) {
    let cam = Camera { yaw: 0.0, pitch: 0.0, ..*s.base };
    {
        let Some(mut pm) = PixmapMut::from_bytes(buf, w, h) else { return };
        pm.fill(Color::TRANSPARENT);
        for &(x, y, r) in &target_circles(s.game, s.base, s.now) {
            draw_flat_target(&mut pm, x, y, r, s.cfg.target_color, 1.0);
        }
        draw_flash(&mut pm, &cam, s);
        hud_backdrop(&mut pm, w);
    }
    draw_hud(buf, w, h, s);
    text_shadowed(s, buf, w, h, "Esc or right-click: stop", w as f32 / 2.0, 104.0, 13.0, WHITE, 0.8, Align::Center);
}

fn hud_backdrop(pm: &mut PixmapMut, w: u32) {
    if let Some(p) = rounded_rect(w as f32 / 2.0 - 240.0, 16.0, 480.0, 64.0, 14.0) {
        pm.fill_path(&p, &paint(col([20, 23, 29], 0.55), true), FillRule::Winding, Transform::identity(), None);
    }
}

/// Countdown and Playing: the room, targets, crosshair and HUD.
pub fn draw_round(buf: &mut [u8], w: u32, h: u32, s: &Scene) {
    let cam = s.game.camera(s.base);
    let sky = s.cfg.sky_color;
    {
        let Some(mut pm) = PixmapMut::from_bytes(buf, w, h) else { return };
        pm.fill(col(sky, 1.0));
        draw_room(&mut pm, &cam, sky);
        draw_targets(&mut pm, &cam, s);
        draw_crosshair(&mut pm, w, h, s.cfg.crosshair_color);
        hud_backdrop(&mut pm, w);
    }
    draw_hud(buf, w, h, s);
    if let Phase::Countdown { .. } = s.game.phase {
        let n = s.game.remaining(s.now).as_secs_f64().ceil().max(1.0) as u64;
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        text_shadowed(s, buf, w, h, &n.to_string(), cx, cy - 70.0, 120.0, WHITE, 0.95, Align::Center);
        text_shadowed(s, buf, w, h, "GET READY  ·  look around with the mouse", cx, cy + 90.0, 18.0, WHITE, 0.9, Align::Center);
    }
    text_shadowed(s, buf, w, h, "Esc or right-click: stop", w as f32 / 2.0, h as f32 - 24.0, 13.0, WHITE, 0.6, Align::Center);
}

fn draw_room(pm: &mut PixmapMut, cam: &Camera, sky: [u8; 3]) {
    // Project Aim's room (Map/World.tscn): floor at y=-5, back wall z=-35 (y -5..15),
    // side walls x=+-35 (y -5..5), a low wall behind the player (y -5.5..-0.5).
    let v = |x, y, z| Vec3::new(x, y, z);
    let floor = shade(sky, 0.62);
    let wall = shade(sky, 0.86);
    let side = shade(sky, 0.76);
    let quads: [([Vec3; 4], [u8; 3]); 5] = [
        ([v(-35.0, -5.0, -35.0), v(35.0, -5.0, -35.0), v(35.0, -5.0, 35.0), v(-35.0, -5.0, 35.0)], floor),
        ([v(-35.0, -5.0, -35.0), v(35.0, -5.0, -35.0), v(35.0, 15.0, -35.0), v(-35.0, 15.0, -35.0)], wall),
        ([v(35.0, -5.0, -35.0), v(35.0, -5.0, 35.0), v(35.0, 5.0, 35.0), v(35.0, 5.0, -35.0)], side),
        ([v(-35.0, -5.0, -35.0), v(-35.0, -5.0, 35.0), v(-35.0, 5.0, 35.0), v(-35.0, 5.0, -35.0)], side),
        ([v(-35.0, -5.5, 35.0), v(35.0, -5.5, 35.0), v(35.0, -0.5, 35.0), v(-35.0, -0.5, 35.0)], side),
    ];
    // clip to the view (with a 2x guard band) so projected corners stay within the rasterizer's range
    let fr = Frustum::for_camera(cam, 2.0);
    for (quad, rgb) in quads {
        let view: Vec<Vec3> = quad.iter().map(|p| cam.to_view(*p)).collect();
        let clipped = fr.clip_polygon(&view);
        if clipped.len() < 3 {
            continue;
        }
        let mut pb = PathBuilder::new();
        for (i, p) in clipped.iter().enumerate() {
            let Some((x, y)) = cam.project(*p) else { continue };
            if i == 0 {
                pb.move_to(x, y)
            } else {
                pb.line_to(x, y)
            }
        }
        pb.close();
        if let Some(path) = pb.finish() {
            pm.fill_path(&path, &paint(col(rgb, 1.0), false), FillRule::Winding, Transform::identity(), None);
        }
    }
    // floor grid: cheap lines that make turning easy to see
    let mut pb = PathBuilder::new();
    let mut seg = |a: Vec3, b: Vec3| {
        if let Some((a, b)) = fr.clip_segment(cam.to_view(a), cam.to_view(b)) {
            if let (Some(pa), Some(pb2)) = (cam.project(a), cam.project(b)) {
                pb.move_to(pa.0, pa.1);
                pb.line_to(pb2.0, pb2.1);
            }
        }
    };
    let mut i = -30.0;
    while i <= 30.0 {
        seg(v(i, -5.0, -35.0), v(i, -5.0, 35.0));
        seg(v(-35.0, -5.0, i), v(35.0, -5.0, i));
        i += 10.0;
    }
    if let Some(path) = pb.finish() {
        let mut st = Stroke::default();
        st.width = 1.0;
        pm.stroke_path(&path, &paint(col(shade(floor, 0.8), 1.0), false), &st, Transform::identity(), None);
    }
}

fn draw_targets(pm: &mut PixmapMut, cam: &Camera, s: &Scene) {
    let mut order: Vec<(f32, Vec3, f32)> = (0..3).map(|i| (cam.to_view(s.game.targets[i]).z, s.game.targets[i], s.game.radius(i, s.now))).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0)); // far (more negative z) first
    for (_, t, r) in order {
        if let Some((x, y, rp)) = cam.project_sphere(t, r) {
            draw_target(pm, x, y, rp, s.cfg.target_color, 1.0);
        }
    }
    draw_flash(pm, cam, s);
}

/// A short white ring where the last target was hit.
fn draw_flash(pm: &mut PixmapMut, cam: &Camera, s: &Scene) {
    if let Some((pos, r, at)) = s.game.flash {
        let k = s.now.saturating_duration_since(at).as_secs_f32() / FLASH.as_secs_f32();
        if k < 1.0 {
            if let Some((x, y, rp)) = cam.project_sphere(pos, r) {
                if let Some(p) = circle(x, y, rp * (1.0 + 0.6 * k)) {
                    let mut st = Stroke::default();
                    st.width = 3.0;
                    pm.stroke_path(&p, &paint(col(WHITE, 1.0 - k), true), &st, Transform::identity(), None);
                }
            }
        }
    }
}

fn draw_crosshair(pm: &mut PixmapMut, w: u32, h: u32, rgb: [u8; 3]) {
    // Project Aim defaults: centre dot 2, line width 2, inner gap 5, line length 10
    let (cx, cy) = ((w / 2) as f32, (h / 2) as f32);
    let (lw, gap, len) = (2.0, 5.0, 10.0);
    let rects = [
        (cx - 1.0, cy - 1.0, 2.0, 2.0),
        (cx - gap - len, cy - lw / 2.0, len, lw),
        (cx + gap, cy - lw / 2.0, len, lw),
        (cx - lw / 2.0, cy - gap - len, lw, len),
        (cx - lw / 2.0, cy + gap, lw, len),
    ];
    for (x, y, rw, rh) in rects {
        // dark outline first so it shows on the light sky
        if let Some(r) = Rect::from_xywh(x - 1.0, y - 1.0, rw + 2.0, rh + 2.0) {
            pm.fill_rect(r, &paint(col(BLACK, 0.55), false), Transform::identity(), None);
        }
    }
    for (x, y, rw, rh) in rects {
        if let Some(r) = Rect::from_xywh(x, y, rw, rh) {
            pm.fill_rect(r, &paint(col(rgb, 1.0), false), Transform::identity(), None);
        }
    }
}

fn draw_hud(buf: &mut [u8], w: u32, h: u32, s: &Scene) {
    let Some(tx) = s.text else { return };
    let g = s.game;
    let acc = if g.shots > 0 { g.hits as f64 / g.shots as f64 * 100.0 } else { 0.0 };
    let time = match g.phase {
        Phase::Countdown { .. } => clock(crate::game::ROUND),
        _ => clock(g.remaining(s.now)),
    };
    let cx = w as f32 / 2.0;
    let level = format!("{} · {}", g.mode.label(), g.level);
    let cols = [
        (cx - 172.0, "SCORE", g.score.to_string()),
        (cx - 57.0, "TIME", time),
        (cx + 57.0, "ACCURACY", format!("{acc:.0}%")),
        (cx + 172.0, "LEVEL", level),
    ];
    for (x, label, value) in cols {
        tx.draw(buf, w, h, label, x, 38.0, 11.0, WHITE, 0.6, Align::Center);
        tx.draw(buf, w, h, &value, x, 68.0, 24.0, WHITE, 1.0, Align::Center);
    }
}

/// Results: the frozen room (or the wallpaper in 2D), dimmed, with this round against the best, the
/// level change and a chart of recent rounds.
pub fn draw_results(buf: &mut [u8], w: u32, h: u32, s: &Scene) {
    let Some(r) = s.game.last else { return };
    let cam = s.game.camera(s.base);
    let (pw, ph) = (680.0, 560.0);
    let (px, py) = ((w as f32 - pw) / 2.0, (h as f32 - ph) / 2.0);
    let recent = s.hist.recent(r.mode, 20);
    let chart = (px + 36.0, py + 410.0, pw - 72.0, 90.0);
    {
        let Some(mut pm) = PixmapMut::from_bytes(buf, w, h) else { return };
        if r.mode == Mode::Room {
            pm.fill(col(s.cfg.sky_color, 1.0));
            draw_room(&mut pm, &cam, s.cfg.sky_color);
        } else {
            pm.fill(Color::TRANSPARENT);
        }
        if let Some(full) = Rect::from_xywh(0.0, 0.0, w as f32, h as f32) {
            pm.fill_rect(full, &paint(col(BLACK, 0.45), false), Transform::identity(), None);
        }
        if let Some(p) = rounded_rect(px, py, pw, ph, 18.0) {
            pm.fill_path(&p, &paint(col([29, 34, 43], 0.96), true), FillRule::Winding, Transform::identity(), None);
        }
        draw_chart(&mut pm, chart, &recent.iter().map(|e| e.score).collect::<Vec<_>>());
    }
    let Some(tx) = s.text else { return };
    let mid = w as f32 / 2.0;
    tx.draw(buf, w, h, &format!("ROUND OVER  ·  {}", r.mode.label()), px + 36.0, py + 56.0, 30.0, WHITE, 1.0, Align::Left);
    if r.new_best {
        tx.draw(buf, w, h, "NEW BEST", px + pw - 36.0, py + 54.0, 20.0, GOLD, 1.0, Align::Right);
    }
    let ttk = |v: Option<u32>| v.map_or("-".to_string(), |v| format!("{v} ms"));
    let best = s.hist.best(r.mode).map(|e| e.results());
    let rows: [(&str, String, String); 4] = [
        ("Score", r.score.to_string(), best.map_or("-".into(), |b| b.score.to_string())),
        ("Accuracy", format!("{:.2}%", r.accuracy), best.map_or("-".into(), |b| format!("{:.2}%", b.accuracy))),
        ("Kills / sec", format!("{:.2}", r.kps), best.map_or("-".into(), |b| format!("{:.2}", b.kps))),
        ("Avg time to kill", ttk(r.avg_ttk_ms), best.map_or("-".into(), |b| ttk(b.avg_ttk_ms))),
    ];
    let (c1, c2, c3) = (px + 36.0, mid + 70.0, px + pw - 36.0);
    tx.draw(buf, w, h, "THIS ROUND", c2, py + 112.0, 12.0, WHITE, 0.55, Align::Right);
    tx.draw(buf, w, h, "BEST", c3, py + 112.0, 12.0, GOLD, 0.8, Align::Right);
    for (i, (label, now, best)) in rows.iter().enumerate() {
        let y = py + 160.0 + i as f32 * 44.0;
        tx.draw(buf, w, h, label, c1, y, 18.0, WHITE, 0.7, Align::Left);
        tx.draw(buf, w, h, now, c2, y, 22.0, WHITE, 1.0, Align::Right);
        tx.draw(buf, w, h, best, c3, y, 22.0, GOLD, 0.95, Align::Right);
    }
    // level
    let (lvl, lvl_rgb) = match r.next_level.cmp(&r.level) {
        std::cmp::Ordering::Greater => (format!("LEVEL UP  {} > {}  ·  targets {}% smaller", r.level, r.next_level, 10), GREEN),
        std::cmp::Ordering::Less => (format!("LEVEL DOWN  {} > {}  ·  targets bigger again", r.level, r.next_level), RED),
        std::cmp::Ordering::Equal => (format!("LEVEL {}  ·  next level: {} hits at {:.0}% accuracy", r.level, GOAL_HITS, UP_ACCURACY), WHITE),
    };
    tx.draw(buf, w, h, &lvl, c1, py + 358.0, 17.0, lvl_rgb, 0.95, Align::Left);
    let size = (level_scale(r.next_level) * s.cfg.target_size * 100.0).round();
    tx.draw(buf, w, h, &format!("next round: target size {size}%"), c3, py + 358.0, 13.0, WHITE, 0.55, Align::Right);
    let n = recent.len();
    let label = if n > 1 { format!("YOUR LAST {n} {} ROUNDS (score)", r.mode.label()) } else { "your progress shows here after more rounds".into() };
    tx.draw(buf, w, h, &label, c1, chart.1 - 10.0, 11.0, WHITE, 0.5, Align::Left);
    if let (Some(lo), Some(hi)) = (recent.iter().map(|e| e.score).min(), recent.iter().map(|e| e.score).max()) {
        if n > 1 {
            tx.draw(buf, w, h, &hi.to_string(), c3, chart.1 - 10.0, 11.0, WHITE, 0.5, Align::Right);
            tx.draw(buf, w, h, &lo.to_string(), c3, chart.1 + chart.3 + 14.0, 11.0, WHITE, 0.5, Align::Right);
        }
    }
    tx.draw(buf, w, h, &format!("{} hits from {} shots  ·  click or Esc to close", r.hits, r.shots), mid, py + ph - 22.0, 14.0, WHITE, 0.55, Align::Center);
}

/// A small line chart of scores (oldest left); the last point (this round) is gold.
fn draw_chart(pm: &mut PixmapMut, (x, y, w, h): (f32, f32, f32, f32), scores: &[i64]) {
    if let Some(r) = Rect::from_xywh(x, y + h, w, 1.0) {
        pm.fill_rect(r, &paint(col(WHITE, 0.15), false), Transform::identity(), None);
    }
    if scores.len() < 2 {
        return;
    }
    let (lo, hi) = (*scores.iter().min().unwrap_or(&0) as f32, *scores.iter().max().unwrap_or(&0) as f32);
    let span = (hi - lo).max(1.0);
    let pt = |i: usize, v: i64| (x + 8.0 + (w - 16.0) * i as f32 / (scores.len() - 1) as f32, y + h - 6.0 - (h - 12.0) * (v as f32 - lo) / span);
    let mut pb = PathBuilder::new();
    for (i, &v) in scores.iter().enumerate() {
        let (px, py) = pt(i, v);
        if i == 0 {
            pb.move_to(px, py)
        } else {
            pb.line_to(px, py)
        }
    }
    if let Some(path) = pb.finish() {
        let mut st = Stroke::default();
        st.width = 2.0;
        pm.stroke_path(&path, &paint(col([136, 192, 208], 0.9), true), &st, Transform::identity(), None);
    }
    for (i, &v) in scores.iter().enumerate() {
        let (px, py) = pt(i, v);
        let last = i == scores.len() - 1;
        if let Some(c) = circle(px, py, if last { 5.0 } else { 3.0 }) {
            pm.fill_path(&c, &paint(col(if last { GOLD } else { [136, 192, 208] }, 1.0), true), FillRule::Winding, Transform::identity(), None);
        }
    }
}
