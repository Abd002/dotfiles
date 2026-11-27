//! 3D math with Godot's conventions (what Project Aim uses): -Z is forward, +Y is up.
//! The camera turns with yaw (around Y) then pitch (around X), like Project Aim's player body + camera.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    pub fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
    pub fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
    pub fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn len_sq(self) -> f32 {
        self.dot(self)
    }
}

/// Anything closer to the camera than this is clipped away.
pub const NEAR: f32 = 0.05;

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// focal length in pixels
    pub f: f32,
    pub cx: f32,
    pub cy: f32,
}

impl Camera {
    /// Camera at Project Aim's player position (0, 2, 0) for a `w`×`h` screen and a vertical field of view.
    pub fn new(w: u32, h: u32, vfov_deg: f32) -> Self {
        let f = (h as f32 / 2.0) / (vfov_deg.to_radians() / 2.0).tan();
        Self { pos: Vec3::new(0.0, 2.0, 0.0), yaw: 0.0, pitch: 0.0, f, cx: w as f32 / 2.0, cy: h as f32 / 2.0 }
    }

    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(-sy * cp, sp, -cy * cp)
    }

    /// World point -> camera space (camera looks down -Z).
    pub fn to_view(&self, p: Vec3) -> Vec3 {
        let v = p.sub(self.pos);
        let (sy, cy) = self.yaw.sin_cos();
        let x1 = v.x * cy - v.z * sy;
        let z1 = v.x * sy + v.z * cy;
        let (sp, cp) = self.pitch.sin_cos();
        let y2 = v.y * cp + z1 * sp;
        let z2 = -v.y * sp + z1 * cp;
        Vec3::new(x1, y2, z2)
    }

    /// Camera-space point -> screen pixel, if it is in front of the camera.
    pub fn project(&self, v: Vec3) -> Option<(f32, f32)> {
        if v.z > -NEAR {
            return None;
        }
        let d = -v.z;
        Some((self.cx + self.f * v.x / d, self.cy - self.f * v.y / d))
    }

    /// Sphere -> screen circle (centre x, centre y, radius px).
    pub fn project_sphere(&self, c: Vec3, r: f32) -> Option<(f32, f32, f32)> {
        let v = self.to_view(c);
        let (sx, sy) = self.project(v)?;
        let rp = self.f * r / (v.len_sq() - r * r).max(1e-4).sqrt();
        Some((sx, sy, rp))
    }
}

/// The visible volume as five planes `n·p + d <= 0` (camera space): near, left, right, top, bottom.
/// `gx`/`gy` are the half-width/height of the screen in "x/(-z)" units, widened by a guard band so
/// edges are never visible, while projected points stay far inside the rasterizer's ±32k limit.
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [(Vec3, f32); 5],
}

impl Frustum {
    pub fn for_camera(cam: &Camera, guard: f32) -> Self {
        let gx = cam.cx / cam.f * guard;
        let gy = cam.cy / cam.f * guard;
        Self {
            planes: [
                (Vec3::new(0.0, 0.0, 1.0), NEAR),   // z <= -NEAR
                (Vec3::new(1.0, 0.0, gx), 0.0),     // x <= gx·(-z)
                (Vec3::new(-1.0, 0.0, gx), 0.0),    // -x <= gx·(-z)
                (Vec3::new(0.0, 1.0, gy), 0.0),     // y <= gy·(-z)
                (Vec3::new(0.0, -1.0, gy), 0.0),    // -y <= gy·(-z)
            ],
        }
    }

    /// Sutherland–Hodgman: clip a convex polygon (camera space) to the frustum.
    pub fn clip_polygon(&self, poly: &[Vec3]) -> Vec<Vec3> {
        let mut cur: Vec<Vec3> = poly.to_vec();
        for &(n, d) in &self.planes {
            if cur.len() < 3 {
                return Vec::new();
            }
            let dist = |p: Vec3| n.dot(p) + d;
            let mut out = Vec::with_capacity(cur.len() + 2);
            for i in 0..cur.len() {
                let (a, b) = (cur[i], cur[(i + 1) % cur.len()]);
                let (da, db) = (dist(a), dist(b));
                if db <= 0.0 {
                    if da > 0.0 {
                        out.push(lerp(a, b, da / (da - db)));
                    }
                    out.push(b);
                } else if da <= 0.0 {
                    out.push(lerp(a, b, da / (da - db)));
                }
            }
            cur = out;
        }
        cur
    }

    pub fn clip_segment(&self, mut a: Vec3, mut b: Vec3) -> Option<(Vec3, Vec3)> {
        for &(n, d) in &self.planes {
            let (da, db) = (n.dot(a) + d, n.dot(b) + d);
            match (da <= 0.0, db <= 0.0) {
                (true, true) => {}
                (false, false) => return None,
                (true, false) => b = lerp(a, b, da / (da - db)),
                (false, true) => a = lerp(a, b, da / (da - db)),
            }
        }
        Some((a, b))
    }
}

fn lerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    a.add(b.sub(a).scale(t))
}

/// Distance along the ray to the sphere, if the ray (unit direction `d`) hits it within `max_t`.
pub fn ray_sphere(o: Vec3, d: Vec3, c: Vec3, r: f32, max_t: f32) -> Option<f32> {
    let oc = c.sub(o);
    let t = oc.dot(d);
    if t < 0.0 || t > max_t {
        return None;
    }
    let d2 = oc.len_sq() - t * t;
    (d2 <= r * r).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn forward_maps_to_minus_z_in_view() {
        for (yaw, pitch) in [(0.0, 0.0), (0.7, 0.3), (-2.0, -1.1), (3.0, 1.2)] {
            let cam = Camera { yaw, pitch, ..Camera::new(1920, 1080, 70.0) };
            let v = cam.to_view(cam.pos.add(cam.forward()));
            assert!(close(v.x, 0.0) && close(v.y, 0.0) && close(v.z, -1.0), "{yaw} {pitch}: {v:?}");
        }
    }

    #[test]
    fn yaw_right_looks_at_plus_x() {
        // Godot: mouse right -> rotation.y decreases -> view turns toward +X
        let cam = Camera { yaw: -std::f32::consts::FRAC_PI_2, ..Camera::new(1920, 1080, 70.0) };
        let f = cam.forward();
        assert!(close(f.x, 1.0) && close(f.z, 0.0));
    }

    #[test]
    fn centre_projects_to_screen_centre() {
        let cam = Camera::new(1920, 1080, 70.0);
        let (x, y) = cam.project(cam.to_view(Vec3::new(0.0, 2.0, -25.0))).unwrap();
        assert!(close(x, 960.0) && close(y, 540.0));
        assert!(close(cam.f, 771.2), "focal {}", cam.f);
        // a point above the camera appears above the centre
        let (_, y2) = cam.project(cam.to_view(Vec3::new(0.0, 7.0, -25.0))).unwrap();
        assert!(y2 < 540.0);
    }

    #[test]
    fn behind_camera_is_not_projected() {
        let cam = Camera::new(1920, 1080, 70.0);
        assert!(cam.project(cam.to_view(Vec3::new(0.0, 2.0, 5.0))).is_none());
    }

    #[test]
    fn ray_hits_and_misses() {
        let o = Vec3::new(0.0, 2.0, 0.0);
        let d = Vec3::new(0.0, 0.0, -1.0);
        assert!(ray_sphere(o, d, Vec3::new(0.0, 2.0, -25.0), 1.0, 200.0).is_some());
        assert!(ray_sphere(o, d, Vec3::new(0.9, 2.0, -25.0), 1.0, 200.0).is_some());
        assert!(ray_sphere(o, d, Vec3::new(1.1, 2.0, -25.0), 1.0, 200.0).is_none());
        assert!(ray_sphere(o, d, Vec3::new(0.0, 2.0, 25.0), 1.0, 200.0).is_none(), "behind");
        assert!(ray_sphere(o, d, Vec3::new(0.0, 2.0, -250.0), 1.0, 200.0).is_none(), "too far");
    }

    #[test]
    fn frustum_clipping_keeps_everything_projectable() {
        let cam = Camera::new(1920, 1080, 70.0);
        let fr = Frustum::for_camera(&cam, 2.0);
        // the floor around the player, as Project Aim's room has it (camera inside the rectangle)
        let floor = [Vec3::new(-35.0, -7.0, -35.0), Vec3::new(35.0, -7.0, -35.0), Vec3::new(35.0, -7.0, 35.0), Vec3::new(-35.0, -7.0, 35.0)];
        let c = fr.clip_polygon(&floor);
        assert!(c.len() >= 3, "floor in view must survive");
        for p in c {
            let (x, y) = cam.project(p).expect("in front");
            assert!(x.abs() < 10_000.0 && y.abs() < 10_000.0, "projected far off-screen: {x} {y}");
        }
        // something entirely behind is dropped
        let behind = [Vec3::new(-1.0, 0.0, 5.0), Vec3::new(1.0, 0.0, 5.0), Vec3::new(0.0, 1.0, 6.0)];
        assert!(fr.clip_polygon(&behind).is_empty());
        assert!(fr.clip_segment(Vec3::new(0.0, -1.0, 5.0), Vec3::new(0.0, -1.0, -50.0)).is_some());
        assert!(fr.clip_segment(Vec3::new(0.0, -1.0, 5.0), Vec3::new(0.0, -1.0, 9.0)).is_none());
    }
}
