//! desktop-aim: Project Aim's aim drill (github.com/ahmadhayyan/project-aim, MIT) living on the
//! desktop wallpaper. Two resting balls cost no CPU; clicking one starts a round, played right on the
//! wallpaper with the normal cursor (2D) or in Project Aim's 3D room (3D).
//!
//!   desktop-aim                 run on the desktop (normally started by desktop-aim.service)
//!   desktop-aim --bench N       render N round frames off-screen and print the time per frame
//!   desktop-aim --dump DIR      write idle / countdown / playing / results images (room and desktop) (PPM) to DIR

mod app;
mod game;
mod math;
mod outputs;
mod persist;
mod render;
mod text;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use game::{Game, Mode, Phase, Settings, VFOV_DEG};
use math::Camera;
use persist::{find_font, Config, Entry, History};
use render::Scene;
use text::Text;

pub fn seed() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x9e37_79b9_7f4a_7c15)
}

pub fn settings(cfg: &Config) -> Settings {
    Settings { sens_deg: cfg.sens_deg(), size: cfg.target_size }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = Config::load();
    match args.first().map(String::as_str) {
        Some("--bench") => bench(&cfg, args.get(1).and_then(|n| n.parse().ok()).unwrap_or(1000)),
        Some("--dump") => dump(&cfg, args.get(1).map(String::as_str).unwrap_or(".")),
        Some("--stats") => stats(&History::load()),
        Some("-h" | "--help") => println!("usage: desktop-aim [--stats | --bench N | --dump DIR]"),
        _ => {
            if let Err(e) = app::run(cfg) {
                eprintln!("desktop-aim: {e}");
                std::process::exit(1);
            }
        }
    }
}

fn stats(hist: &History) {
    println!("history: {}", persist::history_path().display());
    for mode in Mode::ALL {
        let all: Vec<&Entry> = hist.rounds(mode).collect();
        println!("\n{}  ({} rounds)", mode.label(), all.len());
        if all.is_empty() {
            println!("  no rounds yet");
            continue;
        }
        let best = hist.best(mode).map_or(0, |e| e.score);
        println!("  level now: {}   best score: {best}", hist.level(mode));
        let avg = |es: &[&Entry]| {
            let n = es.len().max(1) as f64;
            let score = es.iter().map(|e| e.score as f64).sum::<f64>() / n;
            let acc = es.iter().map(|e| e.results().accuracy).sum::<f64>() / n;
            let hits = es.iter().map(|e| e.hits as f64).sum::<f64>() / n;
            format!("score {score:>7.0}   accuracy {acc:>5.1}%   hits {hits:>5.1}")
        };
        let last = &all[all.len().saturating_sub(10)..];
        let before = &all[all.len().saturating_sub(20)..all.len().saturating_sub(10)];
        println!("  last {:>2} rounds: {}", last.len(), avg(last));
        if !before.is_empty() {
            println!("  the {:>2} before: {}", before.len(), avg(before));
        }
        println!("  recent: level/score/accuracy");
        for e in &all[all.len().saturating_sub(5)..] {
            println!("    L{:<2} {:>7}  {:>6.2}%", e.level, e.score, e.results().accuracy);
        }
    }
}

fn bench(cfg: &Config, frames: u32) {
    let (w, h) = (1920u32, 1080u32);
    let base = Camera::new(w, h, VFOV_DEG);
    let text = find_font(cfg).and_then(|p| Text::load(&p));
    let hist = History::default();
    let mut game = Game::new(settings(cfg), seed());
    let now = Instant::now();
    game.start(now, Mode::Room, 1);
    game.tick(now + game::COUNTDOWN, None);
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let t0 = Instant::now();
    for i in 0..frames {
        game.look(3.0, if i % 200 < 100 { 1.0 } else { -1.0 }); // sweep around the room
        let s = Scene { cfg, game: &game, base: &base, hist: &hist, text: text.as_ref(), hover: None, now };
        render::draw_round(&mut buf, w, h, &s);
    }
    let per = t0.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    println!("{frames} frames at {w}x{h}: {per:.3} ms/frame ({:.0} fps max)", 1000.0 / per);
}

fn dump(cfg: &Config, dir: &str) {
    let (w, h) = (1920u32, 1080u32);
    let base = Camera::new(w, h, VFOV_DEG);
    let text = find_font(cfg).and_then(|p| Text::load(&p));
    // a made-up history: 3D improving over 8 rounds, 2D with a few rounds
    let mut hist = History::default();
    for (i, (score, hits, shots)) in [(6000, 70, 90), (7200, 80, 95), (6900, 78, 96), (8800, 92, 104), (9500, 101, 115), (10400, 105, 118), (11800, 118, 128), (12800, 130, 140)].into_iter().enumerate() {
        hist.entries.push(Entry { time: i as u64, mode: Mode::Room, level: 1 + (i as u32) / 4, score, hits, shots });
    }
    for (i, (score, hits, shots)) in [(5200, 60, 80), (6100, 70, 88)].into_iter().enumerate() {
        hist.entries.push(Entry { time: i as u64, mode: Mode::Desktop, level: 1, score, hits, shots });
    }
    let mut game = Game::new(settings(cfg), 7);
    let now = Instant::now();
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let _ = std::fs::create_dir_all(dir);
    let mut shot = |name: &str, game: &Game, hover: Option<usize>| {
        let s = Scene { cfg, game, base: &base, hist: &hist, text: text.as_ref(), hover, now };
        let over_bg = game.mode == Mode::Desktop || game.phase == Phase::Idle;
        match game.phase {
            Phase::Idle => render::draw_idle(&mut buf, w, h, &s),
            Phase::Countdown { .. } | Phase::Playing { .. } if game.mode == Mode::Desktop => render::draw_desktop_round(&mut buf, w, h, &s),
            Phase::Countdown { .. } | Phase::Playing { .. } => render::draw_round(&mut buf, w, h, &s),
            Phase::Results { .. } => render::draw_results(&mut buf, w, h, &s),
        }
        write_ppm(&format!("{dir}/{name}.ppm"), &buf, w, h, over_bg);
    };
    shot("1-idle", &game, Some(1));
    game.start(now, Mode::Room, 3);
    game.look(-400.0, -60.0);
    shot("2-countdown", &game, None);
    game.tick(now + game::COUNTDOWN, None);
    game.score = 1300;
    game.hits = 14;
    game.shots = 17;
    game.flash = Some((game.targets[1], game.radius(1, now), now));
    shot("3-playing", &game, None);
    game.phase = Phase::Playing { until: now + Duration::from_millis(1) };
    game.score = 13100;
    game.hits = 131;
    game.shots = 140;
    game.tick(now + Duration::from_millis(2), Some(12800));
    shot("4-results", &game, None);

    let mut game = Game::new(settings(cfg), 7);
    game.start(now, Mode::Desktop, 2);
    game.score = 900;
    game.hits = 10;
    game.shots = 12;
    game.flash = Some((game.targets[2], game.radius(2, now), now));
    game.respawn(2);
    shot("5-desktop-playing", &game, None);
    game.phase = Phase::Playing { until: now + Duration::from_millis(1) };
    game.tick(now + Duration::from_millis(2), Some(6100));
    shot("6-desktop-results", &game, None);
    println!("wrote {dir}/1-idle.ppm .. 6-desktop-results.ppm");
}

/// Premultiplied BGRA -> RGB PPM. Idle frames are composited over a dark grey stand-in wallpaper.
fn write_ppm(path: &str, buf: &[u8], w: u32, h: u32, over_bg: bool) {
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.reserve((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let (b, g, r, a) = (buf[i] as f32, buf[i + 1] as f32, buf[i + 2] as f32, buf[i + 3] as f32 / 255.0);
            let bg = if over_bg { 40.0 + 30.0 * (y as f32 / h as f32) } else { 0.0 };
            let k = if over_bg { 1.0 - a } else { 0.0 };
            out.extend_from_slice(&[(r + bg * k) as u8, (g + bg * k) as u8, (b + bg * k) as u8]);
        }
    }
    if let Err(e) = std::fs::write(path, out) {
        eprintln!("desktop-aim: {path}: {e}");
    }
}
