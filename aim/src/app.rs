//! Wayland side: a layer-shell surface on the main screen, just above the wallpaper.
//!
//! Idle: two start balls (2D and 3D) drawn once, input only over them, no timers, no frame
//! callbacks -> 0% CPU.
//! 2D round: stays on the wallpaper, the normal cursor (as a crosshair) clicks the targets;
//! redrawn only on a click, a clock second or the end of a hit flash.
//! 3D round: lifted to the Top layer, pointer locked, relative mouse motion turns the camera; a frame is
//! drawn only when something changed (motion, click, clock second, hit flash).

use std::time::{Duration, Instant};

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_pointer_constraints,
    delegate_registry, delegate_relative_pointer, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            EventLoop, LoopHandle, RegistrationToken,
        },
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
            Connection, Dispatch, QueueHandle, WEnum,
        },
        protocols::wp::{
            cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
            pointer_constraints::zv1::client::{
                zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1::Lifetime,
            },
            relative_pointer::zv1::client::zwp_relative_pointer_v1,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{cursor_shape::CursorShapeManager, PointerEvent, PointerEventKind, PointerHandler},
        pointer_constraints::{PointerConstraintsHandler, PointerConstraintsState},
        relative_pointer::{RelativeMotionEvent, RelativePointerHandler, RelativePointerState},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{
        slot::{Buffer, SlotPool},
        Shm, ShmHandler,
    },
};

use crate::{
    game::{Game, Mode, Phase, Results, Transition, VFOV_DEG},
    math::Camera,
    outputs::{choose, Candidate},
    persist::{find_font, Config, Entry, History},
    render::{self, Scene},
    text::Text,
};

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const KEY_ESC: u32 = 1;

struct Surf {
    layer: LayerSurface,
    w: u32,
    h: u32,
    configured: bool,
    on_top: bool,
}

pub struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    layer_shell_version: u32,
    rel_ptr_state: RelativePointerState,
    constraints: PointerConstraintsState,
    cursor_shape: Option<CursorShapeManager>,
    qh: QueueHandle<App>,
    loop_handle: LoopHandle<'static, App>,

    cfg: Config,
    hist: History,
    text: Option<Text>,
    game: Game,
    base: Camera,

    output: Option<wl_output::WlOutput>,
    surf: Option<Surf>,
    pool: Option<SlotPool>,
    bufs: Vec<Buffer>,
    buf_fmt: Option<wl_shm::Format>,
    buf_size: (u32, u32),
    frame_pending: bool,
    dirty: bool,

    pointer: Option<wl_pointer::WlPointer>,
    rel_ptr: Option<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
    shape_dev: Option<WpCursorShapeDeviceV1>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    lock: Option<zwp_locked_pointer_v1::ZwpLockedPointerV1>,
    enter_serial: u32,
    pointer_pos: (f64, f64),
    hover: Option<usize>,

    timer: Option<RegistrationToken>,
    in_timer: bool,
    closed_at: Vec<Instant>,
    exit: Option<i32>,
}

pub fn run(cfg: Config) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue).insert(loop_handle.clone()).map_err(|e| e.error.to_string())?;

    let layer_shell_version = globals
        .contents()
        .with_list(|l| l.iter().find(|g| g.interface == "zwlr_layer_shell_v1").map(|g| g.version))
        .unwrap_or(1)
        .min(4);

    let text = find_font(&cfg).and_then(|p| Text::load(&p));
    if text.is_none() {
        eprintln!("desktop-aim: no usable font found; the HUD will have no text");
    }
    let game = Game::new(crate::settings(&cfg), crate::seed());
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh)?,
        shm: Shm::bind(&globals, &qh)?,
        layer_shell: LayerShell::bind(&globals, &qh)?,
        layer_shell_version,
        rel_ptr_state: RelativePointerState::bind(&globals, &qh),
        constraints: PointerConstraintsState::bind(&globals, &qh),
        cursor_shape: CursorShapeManager::bind(&globals, &qh).ok(),
        qh,
        loop_handle,
        hist: History::load(),
        text,
        game,
        base: Camera::new(1920, 1080, VFOV_DEG),
        cfg,
        output: None,
        surf: None,
        pool: None,
        bufs: Vec::new(),
        buf_fmt: None,
        buf_size: (0, 0),
        frame_pending: false,
        dirty: false,
        pointer: None,
        rel_ptr: None,
        shape_dev: None,
        keyboard: None,
        lock: None,
        enter_serial: 0,
        pointer_pos: (0.0, 0.0),
        hover: None,
        timer: None,
        in_timer: false,
        closed_at: Vec::new(),
        exit: None,
    };

    loop {
        event_loop.dispatch(None, &mut app)?;
        if let Some(code) = app.exit {
            std::process::exit(code);
        }
    }
}

impl App {
    // ---------- which screen ----------

    fn reselect(&mut self, gone: Option<&wl_output::WlOutput>) {
        let outs: Vec<(wl_output::WlOutput, Candidate)> = self
            .output_state
            .outputs()
            .filter(|o| Some(o) != gone)
            .filter_map(|o| {
                let info = self.output_state.info(&o)?;
                let mode = info.modes.iter().find(|m| m.current).or_else(|| info.modes.first())?;
                let cand = Candidate { name: info.name.clone().unwrap_or_default(), size: mode.dimensions, refresh: mode.refresh_rate };
                Some((o, cand))
            })
            .collect();
        let cands: Vec<Candidate> = outs.iter().map(|o| o.1.clone()).collect();
        let pick = choose(&cands, &self.cfg.output);
        let want = pick.map(|i| outs[i].0.clone());
        if want == self.output {
            return;
        }
        if let Some(i) = pick {
            eprintln!("desktop-aim: using screen {}", cands[i].name);
        }
        if self.game.in_round() || matches!(self.game.phase, Phase::Results { .. }) {
            self.game.abort();
            self.release_round();
        }
        self.drop_surface();
        self.output = want;
        self.create_surface();
    }

    fn create_surface(&mut self) {
        if self.surf.is_some() {
            return;
        }
        let Some(output) = self.output.clone() else { return };
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Bottom, Some("desktop-aim"), Some(&output));
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1); // full screen, ignore panels
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if let Ok(empty) = Region::new(&self.compositor) {
            layer.set_input_region(Some(empty.wl_region())); // no clicks until targets are drawn
        }
        layer.commit();
        self.surf = Some(Surf { layer, w: 0, h: 0, configured: false, on_top: false });
    }

    fn drop_surface(&mut self) {
        if let Some(lock) = self.lock.take() {
            lock.destroy();
        }
        self.bufs.clear();
        self.pool = None;
        self.buf_fmt = None;
        self.surf = None;
        self.frame_pending = false;
        self.hover = None;
    }

    /// Keep the round's targets fully on screen and out of the avoided area (the conky widget).
    /// 3D rounds start looking straight ahead, so this is where they first appear there too.
    fn reroll_targets(&mut self) {
        let Some(s) = &self.surf else { return };
        let (w, h) = (s.w as f32, s.h as f32);
        let cam = Camera { yaw: 0.0, pitch: 0.0, ..self.base };
        let avoid = self.cfg.avoid;
        self.game.reroll(Instant::now(), |t, r| {
            let Some((x, y, rp)) = cam.project_sphere(t, r) else { return false };
            let pad = rp + 8.0;
            // below the HUD at the top
            let on_screen = x - pad >= 0.0 && y - pad >= 120.0 && x + pad <= w && y + pad <= h;
            let clear = avoid.map_or(true, |[ax, ay, aw, ah]| {
                let (ax, ay, aw, ah) = (ax as f32, ay as f32, aw as f32, ah as f32);
                x + pad < ax || x - pad > ax + aw || y + pad < ay || y - pad > ay + ah
            });
            on_screen && clear
        });
    }

    // ---------- drawing ----------

    fn ensure_buffers(&mut self, n: usize, fmt: wl_shm::Format) -> bool {
        let Some(s) = &self.surf else { return false };
        let (w, h) = (s.w, s.h);
        if self.bufs.len() == n && self.buf_fmt == Some(fmt) && self.buf_size == (w, h) {
            return true;
        }
        self.bufs.clear();
        self.pool = None;
        let stride = w as i32 * 4;
        let mut pool = match SlotPool::new(stride as usize * h as usize * n, &self.shm) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("desktop-aim: shm pool: {e}");
                return false;
            }
        };
        for _ in 0..n {
            match pool.create_buffer(w as i32, h as i32, stride, fmt) {
                Ok((b, _)) => self.bufs.push(b),
                Err(e) => {
                    eprintln!("desktop-aim: shm buffer: {e}");
                    self.bufs.clear();
                    return false;
                }
            }
        }
        self.pool = Some(pool);
        self.buf_fmt = Some(fmt);
        self.buf_size = (w, h);
        true
    }

    fn request_draw(&mut self) {
        if self.frame_pending {
            self.dirty = true;
        } else {
            self.draw_now();
        }
    }

    fn draw_now(&mut self) {
        let Some((w, h)) = self.surf.as_ref().filter(|s| s.configured).map(|s| (s.w, s.h)) else { return };
        let idle = matches!(self.game.phase, Phase::Idle);
        let desktop = self.game.mode == Mode::Desktop;
        let (n, fmt) = match (idle, desktop) {
            (true, _) => (1, wl_shm::Format::Argb8888),
            (false, true) => (2, wl_shm::Format::Argb8888),
            (false, false) => (2, wl_shm::Format::Xrgb8888),
        };
        if !self.ensure_buffers(n, fmt) {
            return;
        }
        let pool = self.pool.as_mut().expect("pool");
        let Some(idx) = self.bufs.iter().position(|b| b.canvas(pool).is_some()) else {
            // every buffer is still on screen: try again on the next frame
            self.dirty = true;
            self.wait_frame();
            return;
        };
        let canvas = self.bufs[idx].canvas(pool).expect("free buffer");
        let scene = Scene {
            cfg: &self.cfg,
            game: &self.game,
            base: &self.base,
            hist: &self.hist,
            text: self.text.as_ref(),
            hover: self.hover,
            now: Instant::now(),
        };
        match self.game.phase {
            Phase::Idle => render::draw_idle(canvas, w, h, &scene),
            Phase::Countdown { .. } | Phase::Playing { .. } if desktop => render::draw_desktop_round(canvas, w, h, &scene),
            Phase::Countdown { .. } | Phase::Playing { .. } => render::draw_round(canvas, w, h, &scene),
            Phase::Results { .. } => render::draw_results(canvas, w, h, &scene),
        }

        let surf = self.surf.as_ref().expect("surface");
        let surface = surf.layer.wl_surface();
        surface.damage_buffer(0, 0, w as i32, h as i32);
        if idle {
            if let Ok(input) = Region::new(&self.compositor) {
                for (_, x, y, r) in render::start_balls(w, h) {
                    let r = r + 6.0;
                    input.add((x - r) as i32, (y - r) as i32, (2.0 * r) as i32, (2.0 * r) as i32);
                    if debug() {
                        eprintln!("input region: ball at ({x:.0}, {y:.0}) r {r:.0} on a {w}x{h} surface");
                    }
                }
                surf.layer.set_input_region(Some(input.wl_region()));
            }
            surf.layer.set_opaque_region(None);
        } else {
            surf.layer.set_input_region(None); // whole surface: misses count too
            if desktop {
                surf.layer.set_opaque_region(None);
            } else if let Ok(opaque) = Region::new(&self.compositor) {
                opaque.add(0, 0, w as i32, h as i32);
                surf.layer.set_opaque_region(Some(opaque.wl_region()));
            }
            surface.frame(&self.qh, surface.clone());
            self.frame_pending = true;
        }
        if let Err(e) = self.bufs[idx].attach_to(surface) {
            eprintln!("desktop-aim: attach: {e:?}");
        }
        surf.layer.commit();
        self.dirty = false;
    }

    fn wait_frame(&mut self) {
        if self.frame_pending {
            return;
        }
        if let Some(s) = &self.surf {
            let surface = s.layer.wl_surface();
            surface.frame(&self.qh, surface.clone());
            s.layer.commit();
            self.frame_pending = true;
        }
    }

    // ---------- cursor ----------

    fn update_hover(&mut self) {
        if !matches!(self.game.phase, Phase::Idle) {
            return;
        }
        let (px, py) = (self.pointer_pos.0 as f32, self.pointer_pos.1 as f32);
        let Some((w, h)) = self.surf.as_ref().map(|s| (s.w, s.h)) else { return };
        let hit = render::start_balls(w, h)
            .iter()
            .position(|&(_, x, y, r)| (px - x).powi(2) + (py - y).powi(2) <= (r + 4.0).powi(2));
        if hit != self.hover {
            self.hover = hit;
            self.apply_cursor();
            self.request_draw();
        }
    }

    fn apply_cursor(&self) {
        let desktop = self.game.mode == Mode::Desktop;
        if desktop && self.game.in_round() {
            if let Some(dev) = &self.shape_dev {
                dev.set_shape(self.enter_serial, Shape::Crosshair);
            }
        } else if self.game.in_round() {
            if let Some(p) = &self.pointer {
                p.set_cursor(self.enter_serial, None, 0, 0); // hidden while aiming
            }
        } else if let Some(dev) = &self.shape_dev {
            dev.set_shape(self.enter_serial, if self.hover.is_some() { Shape::Crosshair } else { Shape::Default });
        }
    }

    // ---------- rounds ----------

    fn start_round(&mut self, mode: Mode) {
        if debug() {
            eprintln!("round: start {}", mode.label());
        }
        self.game.start(Instant::now(), mode, self.hist.level(mode));
        self.reroll_targets();
        self.hover = None;
        if mode == Mode::Desktop {
            return self.start_desktop_round();
        }
        if let Some(s) = &mut self.surf {
            if self.cfg.round_on_top && self.layer_shell_version >= 2 {
                s.layer.set_layer(Layer::Top);
                s.on_top = true;
            }
            s.layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        }
        self.request_draw();
        if let (Some(ptr), Some(s)) = (&self.pointer, &self.surf) {
            match self.constraints.lock_pointer(s.layer.wl_surface(), ptr, None, Lifetime::Oneshot, &self.qh) {
                Ok(lock) => {
                    if debug() {
                        eprintln!("round: pointer lock requested");
                    }
                    self.lock = Some(lock)
                }
                Err(e) => eprintln!("desktop-aim: pointer lock unavailable: {e}"),
            }
        }
        self.apply_cursor();
        self.arm_timer();
    }

    /// 2D: play right on the wallpaper. Windows stay above it and the mouse stays free.
    fn start_desktop_round(&mut self) {
        if let Some(s) = &mut self.surf {
            // on-demand focus (layer-shell v4) so Esc works after clicking; never steals it from windows
            if self.layer_shell_version >= 4 {
                s.layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
            }
        }
        self.request_draw();
        self.apply_cursor();
        self.arm_timer();
    }

    fn desktop_shot(&mut self) {
        let (x, y) = (self.pointer_pos.0 as f32, self.pointer_pos.1 as f32);
        if let crate::game::Shot::Hit(_) = self.game.shoot_at(Instant::now(), &self.base, x, y) {
            self.reroll_targets(); // the new spot must be on screen and clear of the conky widget
        }
        self.arm_timer(); // hit flash ends on its own
        self.request_draw();
    }

    /// Let go of the mouse and keyboard (round over or aborted).
    fn release_round(&mut self) {
        if let Some(lock) = self.lock.take() {
            lock.destroy();
        }
    }

    fn end_round(&mut self, r: Results) {
        self.release_round();
        self.hist.add(Entry::from_results(&r));
        self.apply_cursor();
    }

    fn to_idle(&mut self) {
        self.release_round();
        if let Some(s) = &mut self.surf {
            s.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            if s.on_top {
                s.layer.set_layer(Layer::Bottom);
                s.on_top = false;
            }
        }
        self.cancel_timer();
        self.frame_pending = false;
        self.update_hover();
        self.apply_cursor();
        self.draw_now();
    }

    fn abort_round(&mut self) {
        if debug() {
            eprintln!("round: aborted");
        }
        self.game.abort();
        self.to_idle();
    }

    fn dismiss_results(&mut self) {
        self.game.dismiss();
        self.to_idle();
    }

    fn on_escape(&mut self) {
        match self.game.phase {
            Phase::Countdown { .. } | Phase::Playing { .. } => self.abort_round(),
            Phase::Results { .. } => self.dismiss_results(),
            Phase::Idle => {}
        }
    }

    fn on_press(&mut self, button: u32) {
        match self.game.phase {
            Phase::Idle => {
                if button == BTN_LEFT {
                    if let (Some(i), Some(s)) = (self.hover, &self.surf) {
                        let mode = render::start_balls(s.w, s.h)[i].0;
                        self.start_round(mode);
                    }
                }
            }
            Phase::Countdown { .. } => {
                if button == BTN_RIGHT {
                    self.abort_round();
                }
            }
            Phase::Playing { .. } => {
                if button == BTN_RIGHT {
                    self.abort_round();
                } else if button == BTN_LEFT && self.game.mode == Mode::Desktop {
                    self.desktop_shot();
                } else if button == BTN_LEFT {
                    self.game.shoot(Instant::now(), &self.base);
                    self.arm_timer(); // hit flash ends on its own
                    self.request_draw();
                }
            }
            Phase::Results { .. } => self.dismiss_results(),
        }
    }

    // ---------- timer ----------

    fn arm_timer(&mut self) {
        if self.in_timer {
            return; // the running callback re-arms itself
        }
        self.cancel_timer();
        let Some(next) = self.game.next_deadline(Instant::now()) else { return };
        let token = self.loop_handle.insert_source(Timer::from_deadline(next), |_, _, app: &mut App| {
            app.in_timer = true;
            app.on_timer();
            app.in_timer = false;
            match app.game.next_deadline(Instant::now()) {
                Some(t) => TimeoutAction::ToInstant(t.max(Instant::now() + Duration::from_millis(1))),
                None => {
                    app.timer = None;
                    TimeoutAction::Drop
                }
            }
        });
        self.timer = token.ok();
    }

    fn cancel_timer(&mut self) {
        if self.in_timer {
            return; // dropped by the callback's return value
        }
        if let Some(t) = self.timer.take() {
            self.loop_handle.remove(t);
        }
    }

    fn on_timer(&mut self) {
        let best = self.hist.best(self.game.mode).map(|b| b.score);
        match self.game.tick(Instant::now(), best) {
            Some(Transition::Ended(r)) => self.end_round(r),
            Some(Transition::Dismissed) => {
                self.to_idle();
                return;
            }
            Some(Transition::Started) | None => {}
        }
        self.request_draw();
    }

    fn surface_closed(&mut self) {
        // COSMIC closes layer surfaces when it rebuilds the screen layout (right after login, when
        // a monitor changes). Recreate ours shortly after; give up after repeated failures so
        // systemd restarts the program.
        self.game.abort();
        self.drop_surface();
        self.cancel_timer();
        let now = Instant::now();
        self.closed_at.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        self.closed_at.push(now);
        if self.closed_at.len() > 5 {
            eprintln!("desktop-aim: surface keeps closing; exiting");
            self.exit = Some(1);
            return;
        }
        let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(1500)), |_, _, app: &mut App| {
            app.create_surface();
            TimeoutAction::Drop
        });
    }
}

// ---------- Wayland handlers ----------

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        if self.dirty {
            self.draw_now();
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.reselect(None);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.reselect(None);
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.reselect(Some(&output));
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.surface_closed();
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        let Some(s) = &mut self.surf else { return };
        let (mut w, mut h) = configure.new_size;
        if w == 0 || h == 0 {
            (w, h) = (1920, 1080);
        }
        let changed = !s.configured || (s.w, s.h) != (w, h);
        s.w = w;
        s.h = h;
        s.configured = true;
        if changed {
            self.base = Camera::new(w, h, VFOV_DEG);
            if self.game.in_round() {
                self.reroll_targets();
            }
        }
        self.request_draw();
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            if let Ok(p) = self.seat_state.get_pointer(qh, &seat) {
                self.rel_ptr = self.rel_ptr_state.get_relative_pointer(&p, qh).ok();
                self.shape_dev = self.cursor_shape.as_ref().map(|m| m.get_shape_device(&p, qh));
                self.pointer = Some(p);
            }
        }
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer {
            if let Some(d) = self.shape_dev.take() {
                d.destroy();
            }
            if let Some(r) = self.rel_ptr.take() {
                r.destroy();
            }
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
        if cap == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for ev in events {
            let ours = self.surf.as_ref().is_some_and(|s| s.layer.wl_surface() == &ev.surface);
            if debug() {
                eprintln!("pointer: {:?} at {:?} ours={ours}", ev.kind, ev.position);
            }
            if !ours {
                continue;
            }
            match ev.kind {
                PointerEventKind::Enter { serial } => {
                    self.enter_serial = serial;
                    self.pointer_pos = ev.position;
                    self.update_hover();
                    self.apply_cursor();
                }
                PointerEventKind::Leave { .. } => {
                    if matches!(self.game.phase, Phase::Idle) && self.hover.take().is_some() {
                        self.request_draw();
                    }
                }
                PointerEventKind::Motion { .. } => {
                    self.pointer_pos = ev.position;
                    self.update_hover();
                }
                PointerEventKind::Press { button, .. } => self.on_press(button),
                _ => {}
            }
        }
    }
}

impl RelativePointerHandler for App {
    fn relative_pointer_motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
        _: &wl_pointer::WlPointer,
        event: RelativeMotionEvent,
    ) {
        if !self.game.in_round() {
            return;
        }
        let (dx, dy) = if self.cfg.raw_input { event.delta_unaccel } else { event.delta };
        self.game.look(dx, dy);
        self.request_draw();
    }
}

impl PointerConstraintsHandler for App {
    fn confined(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_confined_pointer_v1::ZwpConfinedPointerV1, _: &wl_surface::WlSurface, _: &wl_pointer::WlPointer) {}
    fn unconfined(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_confined_pointer_v1::ZwpConfinedPointerV1, _: &wl_surface::WlSurface, _: &wl_pointer::WlPointer) {}
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_locked_pointer_v1::ZwpLockedPointerV1, _: &wl_surface::WlSurface, _: &wl_pointer::WlPointer) {
        if debug() {
            eprintln!("round: pointer LOCKED");
        }
    }
    fn unlocked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_locked_pointer_v1::ZwpLockedPointerV1, _: &wl_surface::WlSurface, _: &wl_pointer::WlPointer) {
        if debug() {
            eprintln!("round: pointer UNLOCKED");
        }
        // focus went elsewhere (Super, alt-tab, another window): stop the round
        if self.game.in_round() {
            self.abort_round();
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for App {
    fn event(app: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        // No keymap needed: only Escape matters, and its evdev key code is fixed.
        if let wl_keyboard::Event::Key { key: KEY_ESC, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } = event {
            app.on_escape();
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_relative_pointer!(App);
delegate_pointer_constraints!(App);
delegate_layer!(App);
delegate_registry!(App);

/// DESKTOP_AIM_DEBUG=1 logs pointer events and the clickable areas (to find out why clicks don't arrive).
fn debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DESKTOP_AIM_DEBUG").is_some())
}
