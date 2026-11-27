//! Settings (~/.config/desktop-aim/config) and every finished round (~/.local/state/desktop-aim/history.tsv).
//! Small hand-written formats, so the program needs no serialization crates.

use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::game::{next_level, Mode, Results};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// "auto" (main screen) or an output name like "HDMI-A-1"
    pub output: String,
    /// Project Aim's slider value (0.01-2.0); turn per mouse count = value / 10 degrees
    pub sensitivity: f32,
    /// target scale, 0.1-2.0 (Project Aim default 1.0)
    pub target_size: f32,
    /// use unaccelerated mouse motion (like games do)
    pub raw_input: bool,
    /// lift the game above windows while a round runs
    pub round_on_top: bool,
    pub target_color: [u8; 3],
    pub crosshair_color: [u8; 3],
    pub sky_color: [u8; 3],
    /// opacity of the resting targets on the wallpaper (0-1)
    pub idle_alpha: f32,
    /// keep resting targets out of this rectangle (x, y, w, h), e.g. the conky widget
    pub avoid: Option<[i32; 4]>,
    pub font: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            output: "auto".into(),
            sensitivity: 0.5,
            target_size: 1.0,
            raw_input: true,
            round_on_top: true,
            target_color: [255, 0, 0],
            crosshair_color: [102, 255, 112],
            sky_color: [236, 227, 207],
            idle_alpha: 0.55,
            avoid: Some([1572, 64, 320, 482]),
            font: None,
        }
    }
}

const DEFAULT_FILE: &str = "\
# desktop-aim settings. Delete a line to use its default. Restart: systemctl --user restart desktop-aim
# Screen: auto = main screen (external monitor if connected, else the laptop), or a name like HDMI-A-1
output = auto
# Project Aim's sensitivity slider (0.01 - 2.0). 0.5 = 0.05 degrees per mouse count
sensitivity = 0.5
# Target size at level 1, 0.1 - 2.0. Smaller targets give more points per hit
target_size = 1.0
# 3D only: unaccelerated mouse movement during rounds (like games)
raw_input = true
# 3D only: show the round above your windows (Esc / right-click / Super ends it)
round_on_top = true
target_color = #ff0000
crosshair_color = #66ff70
sky_color = #ece3cf
# Opacity of the resting targets on the wallpaper (0 - 1)
idle_alpha = 0.55
# Keep resting targets out of this area: x, y, width, height (the conky widget). Empty = nowhere
avoid = 1572, 64, 320, 482
# font = /usr/share/fonts/TTF/OpenSans-Bold.ttf
";

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(fallback))
}

pub fn config_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("desktop-aim/config")
}

fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("desktop-aim")
}

pub fn history_path() -> PathBuf {
    state_dir().join("history.tsv")
}

fn parse_color(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([p(0)?, p(2)?, p(4)?])
}

impl Config {
    /// Read the config file, creating it with defaults on first run.
    pub fn load() -> Self {
        let path = config_path();
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(_) => {
                if let Some(dir) = path.parent() {
                    let _ = fs::create_dir_all(dir);
                }
                let _ = fs::write(&path, DEFAULT_FILE);
                Self::default()
            }
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut c = Self::default();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            // colours contain '#', so re-read those keys from the raw line
            let line = if raw.contains("_color") { raw.trim() } else { line };
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                eprintln!("desktop-aim: config line {} ignored: {raw}", n + 1);
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let ok = match k {
                "output" => {
                    c.output = if v.is_empty() { "auto".into() } else { v.to_string() };
                    true
                }
                "sensitivity" => v.parse().map(|x: f32| c.sensitivity = x.clamp(0.01, 2.0)).is_ok(),
                "target_size" => v.parse().map(|x: f32| c.target_size = x.clamp(0.1, 2.0)).is_ok(),
                "raw_input" => v.parse().map(|x| c.raw_input = x).is_ok(),
                "round_on_top" => v.parse().map(|x| c.round_on_top = x).is_ok(),
                "idle_alpha" => v.parse().map(|x: f32| c.idle_alpha = x.clamp(0.0, 1.0)).is_ok(),
                "target_color" => parse_color(v).map(|x| c.target_color = x).is_some(),
                "crosshair_color" => parse_color(v).map(|x| c.crosshair_color = x).is_some(),
                "sky_color" => parse_color(v).map(|x| c.sky_color = x).is_some(),
                "avoid" => {
                    if v.is_empty() {
                        c.avoid = None;
                        true
                    } else {
                        let n: Vec<i32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                        (n.len() == 4).then(|| c.avoid = Some([n[0], n[1], n[2], n[3]])).is_some()
                    }
                }
                "font" => {
                    c.font = Some(PathBuf::from(v));
                    true
                }
                _ => false,
            };
            if !ok {
                eprintln!("desktop-aim: config line {} ignored: {raw}", n + 1);
            }
        }
        c
    }

    pub fn sens_deg(&self) -> f32 {
        self.sensitivity / 10.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Best {
    pub score: i64,
    pub accuracy: f64,
    pub kps: f64,
    pub avg_ttk_ms: Option<u32>,
}

impl Best {
    /// The single best score the first version kept (best.json, from 3D rounds).
    fn load_legacy() -> Option<Self> {
        Self::parse(&fs::read_to_string(state_dir().join("best.json")).ok()?)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let field = |key: &str| -> Option<&str> {
            let start = text.find(&format!("\"{key}\""))?;
            let rest = &text[start + key.len() + 2..];
            let rest = rest[rest.find(':')? + 1..].trim_start();
            let end = rest.find([',', '}']).unwrap_or(rest.len());
            Some(rest[..end].trim())
        };
        Some(Self {
            score: field("score")?.parse().ok()?,
            accuracy: field("accuracy").and_then(|v| v.parse().ok()).unwrap_or(0.0),
            kps: field("kps").and_then(|v| v.parse().ok()).unwrap_or(0.0),
            avg_ttk_ms: field("avg_ttk").and_then(|v| v.parse().ok()),
        })
    }

    #[cfg(test)]
    fn to_json(&self) -> String {
        let ttk = self.avg_ttk_ms.map_or("null".to_string(), |v| v.to_string());
        format!(
            "{{\"score\":{},\"accuracy\":{:.2},\"kps\":{:.2},\"avg_ttk\":{}}}\n",
            self.score, self.accuracy, self.kps, ttk
        )
    }
}

/// One finished round (aborted rounds are not kept).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    /// unix time, seconds
    pub time: u64,
    pub mode: Mode,
    pub level: u32,
    pub score: i64,
    pub hits: u32,
    pub shots: u32,
}

impl Entry {
    pub fn from_results(r: &Results) -> Self {
        let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Self { time, mode: r.mode, level: r.level, score: r.score, hits: r.hits, shots: r.shots }
    }

    pub fn results(&self) -> Results {
        let mut r = Results::from_round(self.score, self.hits, self.shots);
        r.mode = self.mode;
        r.level = self.level;
        r.next_level = next_level(self.level, &r);
        r
    }

    fn line(&self) -> String {
        format!("{}\t{}\t{}\t{}\t{}\t{}\n", self.time, self.mode.label(), self.level, self.score, self.hits, self.shots)
    }

    fn parse(line: &str) -> Option<Self> {
        let f: Vec<&str> = line.split('\t').map(str::trim).collect();
        if f.len() != 6 {
            return None;
        }
        Some(Self {
            time: f[0].parse().ok()?,
            mode: Mode::from_label(f[1])?,
            level: f[2].parse().ok()?,
            score: f[3].parse().ok()?,
            hits: f[4].parse().ok()?,
            shots: f[5].parse().ok()?,
        })
    }
}

const HISTORY_HEADER: &str = "# desktop-aim rounds: unix time, mode, level, score, hits, shots\n";

/// Every finished round, oldest first. Levels and bests are worked out from it.
#[derive(Clone, Debug, Default)]
pub struct History {
    pub entries: Vec<Entry>,
}

impl History {
    pub fn load() -> Self {
        match fs::read_to_string(history_path()) {
            Ok(text) => Self::parse(&text),
            Err(_) => {
                // first run of this version: keep the old best score as the first 3D round
                let mut h = Self::default();
                if let Some(b) = Best::load_legacy() {
                    let hits = (b.kps * 60.0).round() as u32;
                    let shots = if b.accuracy > 0.0 { (hits as f64 * 100.0 / b.accuracy).round() as u32 } else { hits };
                    let time = fs::metadata(state_dir().join("best.json"))
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs());
                    h.add(Entry { time, mode: Mode::Room, level: 1, score: b.score, hits, shots });
                }
                h
            }
        }
    }

    pub fn parse(text: &str) -> Self {
        Self { entries: text.lines().filter(|l| !l.starts_with('#')).filter_map(Entry::parse).collect() }
    }

    /// Remember a round, appending it to the file.
    pub fn add(&mut self, e: Entry) {
        self.entries.push(e);
        let path = history_path();
        let res = (|| -> std::io::Result<()> {
            fs::create_dir_all(state_dir())?;
            let new = !path.exists();
            let mut f = fs::OpenOptions::new().create(true).append(true).open(&path)?;
            if new {
                f.write_all(HISTORY_HEADER.as_bytes())?;
            }
            f.write_all(e.line().as_bytes())
        })();
        if let Err(err) = res {
            eprintln!("desktop-aim: could not save the round to {}: {err}", path.display());
        }
    }

    pub fn rounds(&self, mode: Mode) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |e| e.mode == mode)
    }

    /// The level the next round starts at.
    pub fn level(&self, mode: Mode) -> u32 {
        self.rounds(mode).last().map_or(1, |e| e.results().next_level)
    }

    pub fn best(&self, mode: Mode) -> Option<&Entry> {
        self.rounds(mode).max_by_key(|e| e.score)
    }

    /// Scores of the last `n` rounds, oldest first.
    pub fn recent(&self, mode: Mode, n: usize) -> Vec<&Entry> {
        let all: Vec<&Entry> = self.rounds(mode).collect();
        all[all.len().saturating_sub(n)..].to_vec()
    }
}

/// First font that exists: the configured one, then Open Sans, then Noto Sans.
pub fn find_font(cfg: &Config) -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = cfg.font.iter().cloned().collect();
    for p in [
        "/usr/share/fonts/TTF/OpenSans-Bold.ttf",
        "/usr/share/fonts/open-sans/OpenSans-Bold.ttf",
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    ] {
        cands.push(PathBuf::from(p));
    }
    cands.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_parses_to_defaults() {
        assert_eq!(Config::parse(DEFAULT_FILE), Config::default());
    }

    #[test]
    fn config_values() {
        let c = Config::parse("output = HDMI-A-1\nsensitivity = 1.2\ntarget_color = #00ff00\navoid =\nbogus = 3\nraw_input = false\n");
        assert_eq!(c.output, "HDMI-A-1");
        assert_eq!(c.sensitivity, 1.2);
        assert!((c.sens_deg() - 0.12).abs() < 1e-6);
        assert_eq!(c.target_color, [0, 255, 0]);
        assert_eq!(c.avoid, None);
        assert!(!c.raw_input);
    }

    #[test]
    fn history_levels_and_best() {
        let e = |mode, level, score, hits, shots| Entry { time: 1, mode, level, score, hits, shots };
        let mut h = History::default();
        assert_eq!(h.level(Mode::Room), 1);
        h.entries.push(e(Mode::Room, 1, 12800, 130, 140)); // levels up
        h.entries.push(e(Mode::Desktop, 1, 3000, 40, 80)); // stays at 1 (can't go lower)
        assert_eq!(h.level(Mode::Room), 2);
        assert_eq!(h.level(Mode::Desktop), 1);
        h.entries.push(e(Mode::Room, 2, 9000, 90, 100));
        assert_eq!(h.level(Mode::Room), 2, "decent round: stay");
        assert_eq!(h.best(Mode::Room).unwrap().score, 12800);
        assert_eq!(h.recent(Mode::Room, 1)[0].score, 9000);
        // the file format reads back
        let text: String = h.entries.iter().map(|e| e.line()).collect();
        let back = History::parse(&format!("{HISTORY_HEADER}{text}garbage\n"));
        assert_eq!(back.entries, h.entries);
    }

    #[test]
    fn best_round_trip() {
        let b = Best { score: 4200, accuracy: 84.0, kps: 0.7, avg_ttk_ms: Some(1428) };
        assert_eq!(Best::parse(&b.to_json()), Some(b));
        let none = Best { avg_ttk_ms: None, ..b };
        assert_eq!(Best::parse(&none.to_json()), Some(none));
        assert_eq!(Best::parse("garbage"), None);
        // Project Aim's own data.json shape also reads
        assert_eq!(Best::parse(r#"{"score": -40, "accuracy": 0.0, "kps": 0.0, "avg_ttk": "-"}"#).unwrap().score, -40);
    }
}
