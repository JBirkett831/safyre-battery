//! The window's loop: read the battery, hear the drop move, draw the water.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    platform::wayland::WindowAttributesExtWayland,
    window::{Window, WindowId},
};

use crate::{
    battery::{self, Reading},
    draw::{Fill, MAX_BUBBLES, Renderer},
    gpu::Gpu,
    motion::{self, Kinematics, Sample},
    water::{COLUMNS, Water},
};

const POWER_SUPPLY: &str = "/sys/class/power_supply";
/// Read the battery this often.
const READ_EVERY: Duration = Duration::from_secs(10);
/// Longest frame time the water is stepped by.
const MAX_FRAME: f32 = 0.05;
/// `--demo-tilt`: this push (drop-diameters/s², to the right) for a second.
const DEMO_ACCEL: f32 = 30.0;
const DEMO_SECS: f32 = 1.0;

/// Whether the drop needs drawing every frame: the water is moving (and its
/// surface is drawn: not when empty or full), or bubbles rise while charging
/// (an empty drop has none).
pub fn needs_frames(water: &Water, reading: Option<Reading>) -> bool {
    (fill_shown(reading) == Fill::Surface && !water.settled())
        || reading.is_some_and(|r| r.charging && r.percent > 0)
}

/// What the water shows for a reading (no battery: empty).
fn fill_shown(reading: Option<Reading>) -> Fill {
    match reading.map(|r| r.percent) {
        None | Some(0) => Fill::Empty,
        Some(100..) => Fill::Full,
        Some(_) => Fill::Surface,
    }
}

/// Run the gauge until its window closes. `demo_tilt`: push the water
/// sideways for a second at start (for screenshots).
pub fn run(demo_tilt: bool) -> anyhow::Result<()> {
    let el = EventLoop::<Sample>::with_user_event().build()?;
    let proxy = el.create_proxy();
    // No meniscus socket: the water stays still.
    motion::listen(move |s| {
        let _ = proxy.send_event(s);
    });
    let battery = battery::find(Path::new(POWER_SUPPLY));
    let reading = battery.as_ref().and_then(|b| battery::read(b, None));
    let mut app = App {
        gpu: None,
        renderer: None,
        water: Water::new(reading.map_or(0.0, fill_of)),
        bubbles: Bubbles::default(),
        battery,
        reading,
        next_read: Instant::now() + READ_EVERY,
        kin: Kinematics::new(),
        clock: None,
        last_frame: None,
        demo: demo_tilt.then_some(None),
        error: None,
    };
    el.run_app(&mut app)?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The share of the drop a reading fills.
fn fill_of(r: Reading) -> f32 {
    f32::from(r.percent.min(100)) / 100.0
}

struct App {
    gpu: Option<Gpu>,
    renderer: Option<Renderer>,
    water: Water,
    bubbles: Bubbles,
    battery: Option<PathBuf>,
    reading: Option<Reading>,
    next_read: Instant,
    kin: Kinematics,
    /// meniscus's clock: the latest sample's time and when it arrived.
    clock: Option<(u64, Instant)>,
    /// When the last animation frame was drawn; None while idle.
    last_frame: Option<Instant>,
    /// `--demo-tilt`: Some(when the push started, once drawing began).
    demo: Option<Option<Instant>>,
    error: Option<anyhow::Error>,
}

impl App {
    fn window(&self) -> Option<&Window> {
        self.gpu.as_ref().map(|g| &g.window)
    }

    fn read_battery(&mut self) {
        if self.battery.is_none() {
            self.battery = battery::find(Path::new(POWER_SUPPLY));
        }
        let read = self
            .battery
            .as_ref()
            .and_then(|b| battery::read(b, self.reading));
        if read != self.reading {
            self.reading = read;
            // Only a real reading sets the level; no battery: empty.
            self.water.set_fill(read.map_or(0.0, fill_of));
        }
    }

    /// The drop's acceleration now, in drop-diameters/s².
    fn accel(&self, now: Instant) -> (f32, f32) {
        let mut a = self.clock.map_or((0.0, 0.0), |(t, at)| {
            let now_ms = t + now.saturating_duration_since(at).as_millis() as u64;
            self.kin.accel(now_ms)
        });
        if let Some(Some(start)) = self.demo
            && now.saturating_duration_since(start).as_secs_f32() < DEMO_SECS
        {
            a.0 += DEMO_ACCEL;
        }
        a
    }

    fn animating(&self, now: Instant) -> bool {
        needs_frames(&self.water, self.reading)
            || !self.bubbles.is_empty()
            || (fill_shown(self.reading) == Fill::Surface && self.accel(now) != (0.0, 0.0))
            || matches!(self.demo, Some(None))
    }

    /// Start drawing frames if something moves and we aren't already.
    fn kick(&mut self, now: Instant) {
        if self.last_frame.is_none()
            && self.animating(now)
            && let Some(w) = self.window()
        {
            w.request_redraw();
            self.last_frame = Some(now);
        }
    }

    fn draw(&mut self) {
        let now = Instant::now();
        if let Some(None) = self.demo {
            self.demo = Some(Some(now));
        }
        let dt = self.last_frame.map_or(0.0, |t| {
            now.saturating_duration_since(t)
                .as_secs_f32()
                .min(MAX_FRAME)
        });
        self.water.step(dt, self.accel(now));
        let charging = self.reading.is_some_and(|r| r.charging);
        self.bubbles.step(dt, self.water.heights(), charging);
        let fill = fill_shown(self.reading);
        let text = self
            .reading
            .map_or("—".to_string(), |r| format!("{}%", r.percent));
        let (Some(gpu), Some(renderer)) = (&self.gpu, &mut self.renderer) else {
            return;
        };
        let size = gpu.window.inner_size();
        renderer.draw(
            (size.width, size.height),
            self.water.heights(),
            fill,
            self.bubbles.positions(),
            &text,
        );
        gpu.window.pre_present_notify();
        gpu.present();
        let more = self.animating(now);
        if more && let Some(w) = self.window() {
            w.request_redraw();
        }
        self.last_frame = more.then_some(now);
    }
}

impl ApplicationHandler<Sample> for App {
    fn user_event(&mut self, _el: &ActiveEventLoop, s: Sample) {
        self.kin.push(s);
        self.clock = Some((s.t_ms, Instant::now()));
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Battery")
            .with_name("safyre-battery", "safyre-battery")
            .with_decorations(false)
            .with_transparent(true)
            .with_inner_size(LogicalSize::new(220.0, 220.0))
            .with_min_inner_size(LogicalSize::new(64.0, 64.0))
            .with_max_inner_size(LogicalSize::new(400.0, 400.0));
        match Gpu::create(el, attrs).and_then(|(gpu, gl)| Ok((gpu, Renderer::new(gl)?))) {
            Ok((gpu, renderer)) => {
                gpu.window.request_redraw();
                self.gpu = Some(gpu);
                self.renderer = Some(renderer);
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                if let Some(g) = &self.gpu {
                    g.resize(size.width, size.height);
                    g.window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(w) = self.window() {
                    w.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.draw(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_read {
            self.read_battery();
            self.next_read = now + READ_EVERY;
        }
        self.kick(now);
        el.set_control_flow(ControlFlow::WaitUntil(self.next_read));
    }
}

/// Bubbles rising through the water while charging.
#[derive(Default)]
struct Bubbles {
    /// x, y, radius (unit circle, +y up).
    list: Vec<[f32; 3]>,
    /// Rise speed (units/s) and wobble phase of each.
    motion: Vec<(f32, f32)>,
    /// Seconds until the next one.
    wait: f32,
    seed: u32,
}

impl Bubbles {
    fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    fn positions(&self) -> &[[f32; 3]] {
        &self.list
    }

    fn random(&mut self) -> f32 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Rise `dt` seconds; burst at the surface; new ones start at the
    /// bottom while `charging`.
    fn step(&mut self, dt: f32, heights: &[f32; COLUMNS], charging: bool) {
        let surface = |x: f32| {
            let f = ((x + 1.0) / 2.0 * (COLUMNS - 1) as f32).clamp(0.0, (COLUMNS - 1) as f32);
            let i = (f.floor() as usize).min(COLUMNS - 2);
            heights[i] + (heights[i + 1] - heights[i]) * (f - i as f32)
        };
        let mut i = 0;
        while i < self.list.len() {
            let (speed, phase) = &mut self.motion[i];
            *phase += dt * 7.0;
            let b = &mut self.list[i];
            b[1] += *speed * dt;
            b[0] += phase.cos() * 0.08 * dt;
            if b[1] + b[2] >= surface(b[0]) || b[0].hypot(b[1]) > 1.0 {
                self.list.swap_remove(i);
                self.motion.swap_remove(i);
            } else {
                i += 1;
            }
        }
        if !charging {
            self.wait = 0.0;
            return;
        }
        self.wait -= dt;
        if self.wait <= 0.0 && self.list.len() < MAX_BUBBLES {
            self.wait = 0.15 + 0.35 * self.random();
            let x = (self.random() - 0.5) * 1.2;
            let r = 0.02 + 0.035 * self.random();
            let y = -(1.0 - x * x).sqrt() + r + 0.04;
            if y + r < surface(x) {
                let speed = 0.25 + 0.3 * self.random();
                let phase = self.random() * std::f32::consts::TAU;
                self.list.push([x, y, r]);
                self.motion.push((speed, phase));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(charging: bool) -> Option<Reading> {
        Some(Reading {
            percent: 58,
            charging,
        })
    }

    #[test]
    fn still_water_not_charging_needs_no_frames() {
        let w = Water::new(0.58);
        assert!(!needs_frames(&w, reading(false)));
        assert!(!needs_frames(&w, None));
    }

    #[test]
    fn charging_needs_frames() {
        assert!(needs_frames(&Water::new(0.58), reading(true)));
        let empty = Some(Reading {
            percent: 0,
            charging: true,
        });
        assert!(!needs_frames(&Water::new(0.0), empty));
    }

    #[test]
    fn moving_water_needs_frames() {
        let mut w = Water::new(0.58);
        w.step(0.016, (5.0, 0.0));
        assert!(needs_frames(&w, reading(false)));
    }

    #[test]
    fn moving_water_that_is_not_drawn_needs_no_frames() {
        // Empty and full drops draw no surface: its motion is invisible.
        let mut w = Water::new(1.0);
        w.step(0.016, (5.0, 0.0));
        assert!(!w.settled());
        let at = |percent, charging| Some(Reading { percent, charging });
        assert!(!needs_frames(&w, at(100, false)));
        assert!(!needs_frames(&w, at(0, false)));
        assert!(!needs_frames(&w, None));
        // Bubbles while charging still rise in a full drop.
        assert!(needs_frames(&w, at(100, true)));
    }

    #[test]
    fn bubbles_rise_and_stay_in_the_water() {
        let w = Water::new(0.58);
        let mut b = Bubbles::default();
        for _ in 0..300 {
            b.step(0.016, w.heights(), true);
            assert!(b.list.len() <= MAX_BUBBLES);
            for p in &b.list {
                assert!(p[1] + p[2] < w.heights()[0] + 1e-3, "{p:?}");
            }
        }
        assert!(!b.is_empty());
        for _ in 0..600 {
            b.step(0.016, w.heights(), false);
        }
        assert!(b.is_empty());
    }

    #[test]
    fn fill_of_a_reading() {
        let r = |percent| Reading {
            percent,
            charging: false,
        };
        assert_eq!(fill_of(r(0)), 0.0);
        assert_eq!(fill_of(r(58)), 0.58);
        assert_eq!(fill_of(r(100)), 1.0);
    }
}
