//! Project Aim's rules (github.com/ahmadhayyan/project-aim, MIT), with no Wayland or drawing code.
//!
//! Three red spheres on a wall 25 m in front of the player; a hit moves that target to a new random
//! spot. Score +100/size per hit, -(100/size)/5 per miss (integer, truncated like GDScript).
//!
//! Two modes: 2D (click the targets on the wallpaper with the normal cursor, no countdown) and 3D
//! (Project Aim's room, 5 s countdown, mixed big / normal / small targets). On top of the original:
//! a level per mode that rises when you do well (targets get smaller), and targets that shrink
//! during each round.

use std::time::{Duration, Instant};

use crate::math::{ray_sphere, Camera, Vec3};

pub const SCORE_HIT: f64 = 100.0;
pub const COUNTDOWN: Duration = Duration::from_secs(5);
pub const ROUND: Duration = Duration::from_secs(60);
pub const RESULTS: Duration = Duration::from_secs(15);
pub const FLASH: Duration = Duration::from_millis(90);
pub const RAY_LENGTH: f32 = 200.0;
pub const PITCH_LIMIT_DEG: f32 = 75.0;
pub const VFOV_DEG: f32 = 70.0;
/// Target placement area (Enemy/Target.gd): x in [-25, 25], y in [-2, 10], z = -25.
pub const TARGET_X: f32 = 25.0;
pub const TARGET_Y: (f32, f32) = (-2.0, 10.0);
pub const TARGET_Z: f32 = -25.0;

/// 3D target sizes: big, normal, small (a small one is worth more points).
pub const ROOM_SIZES: [f32; 3] = [1.5, 1.0, 0.6];
/// Targets are this much smaller at the end of a round than at the start.
pub const SHRINK: f32 = 0.25;
pub const MAX_LEVEL: u32 = 15;
/// Level up: at least this many hits with at least `UP_ACCURACY` %.
pub const GOAL_HITS: u32 = 100;
pub const UP_ACCURACY: f64 = 85.0;
/// Level down: under `DOWN_ACCURACY` %, or under 60% of the goal hits.
pub const DOWN_ACCURACY: f64 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// on the wallpaper with the normal cursor
    Desktop,
    /// Project Aim's 3D room, mouse captured
    Room,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Desktop, Mode::Room];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Desktop => "2D",
            Mode::Room => "3D",
        }
    }

    pub fn from_label(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.label().eq_ignore_ascii_case(s))
    }
}

/// Target size factor for a level: 10% smaller per level, never under 35%.
pub fn level_scale(level: u32) -> f32 {
    0.9f32.powi(level.saturating_sub(1) as i32).max(0.35)
}

/// The level after a finished round.
pub fn next_level(level: u32, r: &Results) -> u32 {
    if r.hits >= GOAL_HITS && r.accuracy >= UP_ACCURACY {
        (level + 1).min(MAX_LEVEL)
    } else if r.accuracy < DOWN_ACCURACY || r.hits < GOAL_HITS * 6 / 10 {
        level.saturating_sub(1).max(1)
    } else {
        level
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Idle,
    Countdown { until: Instant },
    Playing { until: Instant },
    Results { until: Instant },
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// degrees of turn per mouse count (Project Aim default 0.05)
    pub sens_deg: f32,
    /// target scale (Project Aim default 1.0)
    pub size: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Results {
    pub score: i64,
    pub hits: u32,
    pub shots: u32,
    pub accuracy: f64,
    pub kps: f64,
    pub avg_ttk_ms: Option<u32>,
    pub new_best: bool,
    pub mode: Mode,
    pub level: u32,
    pub next_level: u32,
}

impl Results {
    pub fn from_round(score: i64, hits: u32, shots: u32) -> Self {
        let stepify = |v: f64| (v * 100.0).round() / 100.0;
        let accuracy = if shots > 0 { stepify(hits as f64 / shots as f64 * 100.0) } else { 0.0 };
        let kps = stepify(hits as f64 / ROUND.as_secs_f64());
        let avg_ttk_ms = (hits > 0).then(|| (ROUND.as_secs_f64() / hits as f64 * 1000.0) as u32);
        Self { score, hits, shots, accuracy, kps, avg_ttk_ms, new_best: false, mode: Mode::Desktop, level: 1, next_level: 1 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shot {
    Hit(usize),
    Miss,
    Ignored,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transition {
    Started,
    Ended(Results),
    Dismissed,
}

pub struct Game {
    pub phase: Phase,
    pub mode: Mode,
    pub level: u32,
    pub targets: [Vec3; 3],
    /// size of each target relative to the round's base size (3D mixes big and small)
    pub sizes: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub score: i64,
    pub hits: u32,
    pub shots: u32,
    /// where the last hit target was, its radius, and when (for a short ring)
    pub flash: Option<(Vec3, f32, Instant)>,
    pub last: Option<Results>,
    pub settings: Settings,
    rng: u64,
}

impl Game {
    pub fn new(settings: Settings, seed: u64) -> Self {
        let mut g = Self {
            phase: Phase::Idle,
            mode: Mode::Desktop,
            level: 1,
            targets: [Vec3::default(); 3],
            sizes: [1.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            score: 0,
            hits: 0,
            shots: 0,
            flash: None,
            last: None,
            settings,
            rng: seed | 1,
        };
        for i in 0..3 {
            g.respawn(i);
        }
        g
    }

    /// Base target radius now: the size setting, made smaller by the level and by time in the round.
    pub fn scale(&self, now: Instant) -> f32 {
        let t = match self.phase {
            Phase::Playing { until } => 1.0 - until.saturating_duration_since(now).as_secs_f32() / ROUND.as_secs_f32(),
            _ => 0.0,
        };
        self.settings.size * level_scale(self.level) * (1.0 - SHRINK * t.clamp(0.0, 1.0))
    }

    pub fn radius(&self, i: usize, now: Instant) -> f32 {
        self.scale(now) * self.sizes[i]
    }

    fn next_f32(&mut self) -> f32 {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let v = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (v >> 40) as f32 / (1u64 << 24) as f32
    }

    fn rand_range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next_f32()
    }

    pub fn random_target(&mut self) -> Vec3 {
        Vec3::new(self.rand_range(-TARGET_X, TARGET_X), self.rand_range(TARGET_Y.0, TARGET_Y.1), TARGET_Z)
    }

    /// New spot (and in 3D a new size) for target `i`.
    pub fn respawn(&mut self, i: usize) {
        self.targets[i] = self.random_target();
        self.sizes[i] = match self.mode {
            Mode::Desktop => 1.0,
            Mode::Room => ROOM_SIZES[((self.next_f32() * 3.0) as usize).min(2)],
        };
    }

    /// Re-pick targets that `ok(position, radius)` rejects (e.g. off screen or under the conky widget).
    pub fn reroll(&mut self, now: Instant, ok: impl Fn(Vec3, f32) -> bool) {
        for i in 0..3 {
            for _ in 0..60 {
                if ok(self.targets[i], self.radius(i, now)) {
                    break;
                }
                self.respawn(i);
            }
        }
    }

    pub fn camera(&self, base: &Camera) -> Camera {
        Camera { yaw: self.yaw, pitch: self.pitch, ..*base }
    }

    pub fn in_round(&self) -> bool {
        matches!(self.phase, Phase::Countdown { .. } | Phase::Playing { .. })
    }

    /// 3D starts with Project Aim's countdown; 2D starts right away.
    pub fn start(&mut self, now: Instant, mode: Mode, level: u32) {
        self.mode = mode;
        self.level = level.clamp(1, MAX_LEVEL);
        self.phase = match mode {
            Mode::Room => Phase::Countdown { until: now + COUNTDOWN },
            Mode::Desktop => Phase::Playing { until: now + ROUND },
        };
        self.yaw = 0.0;
        self.pitch = 0.0;
        self.score = 0;
        self.hits = 0;
        self.shots = 0;
        self.flash = None;
        for i in 0..3 {
            self.respawn(i);
        }
    }

    pub fn abort(&mut self) {
        self.phase = Phase::Idle;
        self.yaw = 0.0;
        self.pitch = 0.0;
        self.flash = None;
    }

    /// Mouse motion in counts: right turns right, down looks down (Player.gd).
    pub fn look(&mut self, dx: f64, dy: f64) {
        if !self.in_round() {
            return;
        }
        let s = self.settings.sens_deg as f64;
        self.yaw -= (dx * s).to_radians() as f32;
        let lim = PITCH_LIMIT_DEG.to_radians();
        self.pitch = (self.pitch - (dy * s).to_radians() as f32).clamp(-lim, lim);
        self.yaw = self.yaw.rem_euclid(std::f32::consts::TAU);
    }

    /// 3D: shoot from the centre of the screen, where the crosshair is.
    pub fn shoot(&mut self, now: Instant, base: &Camera) -> Shot {
        let cam = self.camera(base);
        self.shoot_ray(now, cam.pos, cam.forward())
    }

    /// 2D: shoot through screen pixel (x, y) with the camera looking straight ahead,
    /// so the targets are exactly where they are drawn on the wallpaper.
    pub fn shoot_at(&mut self, now: Instant, base: &Camera, x: f32, y: f32) -> Shot {
        let d = Vec3::new((x - base.cx) / base.f, -(y - base.cy) / base.f, -1.0);
        self.shoot_ray(now, base.pos, d.scale(1.0 / d.len_sq().sqrt()))
    }

    fn shoot_ray(&mut self, now: Instant, origin: Vec3, dir: Vec3) -> Shot {
        if !matches!(self.phase, Phase::Playing { .. }) {
            return Shot::Ignored;
        }
        self.shots += 1;
        let hit = (0..3)
            .filter_map(|i| ray_sphere(origin, dir, self.targets[i], self.radius(i, now), RAY_LENGTH).map(|t| (i, t)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match hit {
            Some((i, _)) => {
                let r = self.radius(i, now);
                self.hits += 1;
                self.score = (self.score as f64 + SCORE_HIT / r as f64) as i64;
                self.flash = Some((self.targets[i], r, now));
                self.respawn(i);
                Shot::Hit(i)
            }
            None => {
                self.score = (self.score as f64 - SCORE_HIT / self.scale(now) as f64 / 5.0) as i64;
                Shot::Miss
            }
        }
    }

    /// Advance phases whose time is up.
    pub fn tick(&mut self, now: Instant, best_score: Option<i64>) -> Option<Transition> {
        match self.phase {
            Phase::Countdown { until } if now >= until => {
                self.phase = Phase::Playing { until: until + ROUND };
                Some(Transition::Started)
            }
            Phase::Playing { until } if now >= until => {
                let mut r = Results::from_round(self.score, self.hits, self.shots);
                r.new_best = best_score.map_or(true, |b| r.score > b);
                r.mode = self.mode;
                r.level = self.level;
                r.next_level = next_level(self.level, &r);
                self.last = Some(r);
                self.phase = Phase::Results { until: now + RESULTS };
                self.flash = None;
                Some(Transition::Ended(r))
            }
            Phase::Results { until } if now >= until => {
                self.dismiss();
                Some(Transition::Dismissed)
            }
            _ => None,
        }
    }

    pub fn dismiss(&mut self) {
        self.phase = Phase::Idle;
        self.yaw = 0.0;
        self.pitch = 0.0;
    }

    /// Time left on the clock shown in the HUD.
    pub fn remaining(&self, now: Instant) -> Duration {
        match self.phase {
            Phase::Countdown { until } | Phase::Playing { until } | Phase::Results { until } => until.saturating_duration_since(now),
            Phase::Idle => Duration::ZERO,
        }
    }

    /// When something on screen changes on its own (clock second, phase end, end of hit flash).
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let until = match self.phase {
            Phase::Countdown { until } | Phase::Playing { until } | Phase::Results { until } => until,
            Phase::Idle => return None,
        };
        let rem = until.saturating_duration_since(now).as_secs_f64();
        let mut next = until;
        if matches!(self.phase, Phase::Countdown { .. } | Phase::Playing { .. }) && rem > 0.0 {
            // the displayed whole seconds change when `rem` crosses an integer
            let k = rem.ceil() - 1.0;
            let at = until - Duration::from_secs_f64(k.max(0.0));
            if at > now {
                next = next.min(at);
            }
        }
        if let Some((_, _, t)) = self.flash {
            let end = t + FLASH;
            if end > now {
                next = next.min(end);
            }
        }
        Some(next)
    }
}

/// "MM:SS" with whole seconds rounded up, like Project Aim's timer label.
pub fn clock(d: Duration) -> String {
    let s = d.as_secs_f64().ceil() as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(size: f32) -> Game {
        Game::new(Settings { sens_deg: 0.05, size }, 42)
    }

    /// A 3D round at level 1 with all targets normal-sized, clock running from `now + COUNTDOWN`.
    fn play(g: &mut Game, now: Instant) {
        g.start(now, Mode::Room, 1);
        g.tick(now + COUNTDOWN, None);
        g.sizes = [1.0; 3];
        assert!(matches!(g.phase, Phase::Playing { .. }));
    }

    #[test]
    fn targets_stay_in_project_aim_area() {
        let mut g = game(1.0);
        for _ in 0..1000 {
            let t = g.random_target();
            assert!(t.x.abs() <= TARGET_X && t.y >= TARGET_Y.0 && t.y <= TARGET_Y.1 && t.z == TARGET_Z);
        }
    }

    #[test]
    fn scoring_matches_project_aim() {
        let base = Camera::new(1920, 1080, VFOV_DEG);
        let now = Instant::now();
        for (size, hit, miss) in [(1.0f32, 100i64, 20i64), (0.5, 200, 40), (2.0, 50, 10)] {
            let mut g = game(size);
            play(&mut g, now);
            g.targets[0] = Vec3::new(0.0, 2.0, -25.0); // straight ahead
            g.targets[1] = Vec3::new(20.0, 9.0, -25.0);
            g.targets[2] = Vec3::new(-20.0, 9.0, -25.0);
            assert_eq!(g.shoot(now, &base), Shot::Hit(0));
            assert_eq!(g.score, hit);
            g.targets[0] = Vec3::new(20.0, -1.0, -25.0); // nothing ahead now
            assert_eq!(g.shoot(now, &base), Shot::Miss);
            assert_eq!(g.score, hit - miss);
            assert_eq!((g.hits, g.shots), (1, 2));
        }
    }

    #[test]
    fn small_targets_score_more_and_shrink_with_level_and_time() {
        let now = Instant::now();
        let mut g = game(1.0);
        play(&mut g, now);
        let start = now + COUNTDOWN;
        g.sizes = [0.6, 1.0, 1.5];
        assert!(g.radius(0, start) < g.radius(1, start) && g.radius(1, start) < g.radius(2, start));
        // a quarter smaller by the end of the round
        assert!((g.scale(start + ROUND) - 0.75).abs() < 1e-3);
        g.level = 3;
        assert!((g.scale(start) - 0.81).abs() < 1e-3);
        assert_eq!(level_scale(50), 0.35);
        // hitting a small target is worth more
        let base = Camera::new(1920, 1080, VFOV_DEG);
        g.level = 1;
        g.targets[0] = Vec3::new(0.0, 2.0, -25.0);
        g.shoot(start, &base);
        assert_eq!(g.score, 166);
    }

    #[test]
    fn room_mixes_sizes_desktop_does_not() {
        let now = Instant::now();
        let mut g = game(1.0);
        let mut seen = Vec::new();
        for _ in 0..50 {
            g.start(now, Mode::Room, 1);
            seen.extend(g.sizes);
        }
        for s in ROOM_SIZES {
            assert!(seen.contains(&s), "{s} never picked");
        }
        g.start(now, Mode::Desktop, 1);
        assert_eq!(g.sizes, [1.0; 3]);
    }

    #[test]
    fn levels_go_up_and_down() {
        let r = |hits, shots| Results::from_round(0, hits, shots);
        assert_eq!(next_level(1, &r(130, 140)), 2, "the 130-hit 93% round levels up");
        assert_eq!(next_level(4, &r(100, 125)), 4, "80%: stay");
        assert_eq!(next_level(4, &r(80, 90)), 4, "too few hits to go up, enough to stay");
        assert_eq!(next_level(4, &r(50, 60)), 3, "too few hits");
        assert_eq!(next_level(4, &r(100, 200)), 3, "50% accuracy");
        assert_eq!(next_level(1, &r(0, 0)), 1);
        assert_eq!(next_level(MAX_LEVEL, &r(200, 200)), MAX_LEVEL);
    }

    #[test]
    fn score_can_go_negative_and_countdown_ignores_clicks() {
        let base = Camera::new(1920, 1080, VFOV_DEG);
        let now = Instant::now();
        let mut g = game(1.0);
        g.start(now, Mode::Room, 1);
        assert_eq!(g.shoot(now, &base), Shot::Ignored);
        g.tick(now + COUNTDOWN, None);
        g.targets = [Vec3::new(20.0, 9.0, -25.0); 3];
        g.shoot(now, &base);
        assert_eq!(g.score, -20);
    }

    #[test]
    fn results_and_best() {
        let r = Results::from_round(4200, 42, 50);
        assert_eq!(r.accuracy, 84.0);
        assert_eq!(r.kps, 0.7);
        assert_eq!(r.avg_ttk_ms, Some(1428));
        assert_eq!(Results::from_round(0, 0, 0).avg_ttk_ms, None);
        assert_eq!(Results::from_round(0, 0, 0).accuracy, 0.0);

        let now = Instant::now();
        let mut g = game(1.0);
        play(&mut g, now);
        g.score = 500;
        match g.tick(now + COUNTDOWN + ROUND, Some(400)) {
            Some(Transition::Ended(r)) => assert!(r.new_best && r.mode == Mode::Room && r.level == 1),
            other => panic!("{other:?}"),
        }
        let mut g = game(1.0);
        play(&mut g, now);
        g.score = 300;
        match g.tick(now + COUNTDOWN + ROUND, Some(400)) {
            Some(Transition::Ended(r)) => assert!(!r.new_best),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn desktop_click_hits_where_the_target_is_drawn() {
        let base = Camera::new(1920, 1080, VFOV_DEG);
        let now = Instant::now();
        let mut g = game(1.0);
        g.start(now, Mode::Desktop, 1);
        assert!(matches!(g.phase, Phase::Playing { .. }), "no countdown on the desktop");
        g.targets = [Vec3::new(10.0, 6.0, -25.0), Vec3::new(-20.0, 0.0, -25.0), Vec3::new(-20.0, 9.0, -25.0)];
        let (x, y, r) = base.project_sphere(g.targets[0], 1.0).unwrap();
        assert_eq!(g.shoot_at(now, &base, x + r * 0.8, y), Shot::Hit(0));
        assert_eq!(g.shoot_at(now, &base, x, y), Shot::Miss, "that target moved away");
        assert_eq!((g.hits, g.shots, g.score), (1, 2, 80));
    }

    #[test]
    fn pitch_is_clamped_and_look_needs_round() {
        let mut g = game(1.0);
        g.look(0.0, -100000.0);
        assert_eq!(g.pitch, 0.0, "no turning while idle");
        g.start(Instant::now(), Mode::Room, 1);
        g.look(0.0, -100000.0);
        assert!((g.pitch - 75f32.to_radians()).abs() < 1e-5);
        g.look(0.0, 200000.0);
        assert!((g.pitch + 75f32.to_radians()).abs() < 1e-5);
    }

    #[test]
    fn clock_and_deadlines() {
        assert_eq!(clock(Duration::from_millis(60_000)), "01:00");
        assert_eq!(clock(Duration::from_millis(59_001)), "01:00");
        assert_eq!(clock(Duration::from_millis(59_000)), "00:59");
        let now = Instant::now();
        let mut g = game(1.0);
        assert!(g.next_deadline(now).is_none());
        g.start(now, Mode::Room, 1);
        let d = g.next_deadline(now).unwrap() - now;
        assert!(d <= Duration::from_secs(1) && d > Duration::ZERO, "{d:?}");
    }
}
