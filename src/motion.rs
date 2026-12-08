//! Hears the drop's motion from meniscus over its Unix socket.

use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub t_ms: u64,
    pub x: f32,
    pub y: f32,
    pub diameter: f32,
}

/// Parse `<window> <time ms> <x> <y> <diameter>`; the window number is ignored.
pub fn parse(line: &str) -> Option<Sample> {
    let mut it = line.split_whitespace();
    let _window: u32 = it.next()?.parse().ok()?;
    let t_ms = it.next()?.parse().ok()?;
    let x: f32 = it.next()?.parse().ok()?;
    let y: f32 = it.next()?.parse().ok()?;
    let diameter: f32 = it.next()?.parse().ok()?;
    if it.next().is_some() || ![x, y, diameter].iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(Sample {
        t_ms,
        x,
        y,
        diameter,
    })
}

/// Acceleration of the drop in diameters per second², from recent samples
/// (finite differences over the last three, each step at least 4 ms apart;
/// zero until three exist; samples older than 100 ms are dropped).
#[derive(Default)]
pub struct Kinematics {
    samples: Vec<Sample>,
}

const MIN_STEP_MS: u64 = 4;
const MAX_AGE_MS: u64 = 100;
/// Further than this between two samples is a jump, not motion.
const MAX_JUMP_DIAMETERS: f32 = 3.0;

impl Kinematics {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a sample. A jump of more than `MAX_JUMP_DIAMETERS` from the last
    /// one (the drop crossed onto another monitor, whose page coordinates
    /// start afresh) is not motion: the history starts again from it.
    pub fn push(&mut self, s: Sample) {
        if let Some(last) = self.samples.last() {
            let jump = (s.x - last.x).hypot(s.y - last.y);
            if jump > MAX_JUMP_DIAMETERS * s.diameter.max(last.diameter) {
                self.samples.clear();
            }
        }
        self.samples.push(s);
        if self.samples.len() > 64 {
            self.samples.drain(..32);
        }
    }

    pub fn accel(&self, now_ms: u64) -> (f32, f32) {
        let mut picked: Vec<Sample> = Vec::with_capacity(3);
        for s in self.samples.iter().rev() {
            if now_ms.saturating_sub(s.t_ms) > MAX_AGE_MS {
                break;
            }
            if picked.last().is_none_or(|p| p.t_ms >= s.t_ms + MIN_STEP_MS) {
                picked.push(*s);
                if picked.len() == 3 {
                    break;
                }
            }
        }
        let [a, b, c] = picked[..] else {
            return (0.0, 0.0);
        };
        let secs = |from: Sample, to: Sample| (to.t_ms - from.t_ms) as f32 / 1000.0;
        let (dt1, dt0) = (secs(c, b), secs(b, a));
        let vel = |p: Sample, q: Sample, dt: f32| ((q.x - p.x) / dt, (q.y - p.y) / dt);
        let (v1, v0) = (vel(c, b, dt1), vel(b, a, dt0));
        let dt = (dt0 + dt1) / 2.0;
        let d = a.diameter.max(f32::EPSILON);
        ((v0.0 - v1.0) / dt / d, (v0.1 - v1.1) / dt / d)
    }
}

/// Connect to `$XDG_RUNTIME_DIR/meniscus-motion.sock` in a thread that sends
/// each parsed sample to `send`; returns false if there is no socket.
pub fn listen(send: impl Fn(Sample) + Send + 'static) -> bool {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return false;
    };
    listen_at(&Path::new(&dir).join("meniscus-motion.sock"), send)
}

fn listen_at(path: &Path, send: impl Fn(Sample) + Send + 'static) -> bool {
    let Ok(stream) = UnixStream::connect(path) else {
        return false;
    };
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if let Some(s) = parse(&line) {
                send(s);
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixListener;

    fn s(t_ms: u64, x: f32, y: f32) -> Sample {
        Sample {
            t_ms,
            x,
            y,
            diameter: 30.0,
        }
    }

    #[test]
    fn parses_a_line() {
        assert_eq!(parse("0 1000 10.00 20.00 30.00"), Some(s(1000, 10.0, 20.0)));
    }

    #[test]
    fn garbage_is_none() {
        for l in [
            "",
            "hello",
            "0 1000 10 20",
            "0 1000 a b c",
            "0 1000 1 2 3 4",
        ] {
            assert_eq!(parse(l), None, "{l:?}");
        }
    }

    #[test]
    fn constant_velocity_has_no_accel() {
        let mut k = Kinematics::new();
        for i in 0..5 {
            k.push(s(1000 + i * 8, i as f32 * 4.0, 0.0));
        }
        let (ax, ay) = k.accel(1032);
        assert!(ax.abs() < 0.01 && ay.abs() < 0.01, "{ax} {ay}");
    }

    #[test]
    fn quadratic_motion_gives_its_accel() {
        // a = 2 diameters/s² = 60 px/s² on a 30 px drop; x = a t² / 2.
        let mut k = Kinematics::new();
        for i in 0..5u64 {
            let t = i as f32 * 0.008;
            k.push(s(1000 + i * 8, 0.5 * 60.0 * t * t, 0.0));
        }
        let (ax, _) = k.accel(1032);
        assert!((ax - 2.0).abs() < 0.2, "{ax}");
    }

    #[test]
    fn closely_spaced_samples_are_skipped() {
        let mut k = Kinematics::new();
        k.push(s(1000, 0.0, 0.0));
        k.push(s(1001, 0.0, 0.0));
        k.push(s(1002, 0.0, 0.0));
        assert_eq!(k.accel(1002), (0.0, 0.0));
    }

    #[test]
    fn a_jump_to_another_monitor_starts_afresh() {
        // Page-local coordinates: crossing onto the next monitor jumps x by
        // a page width in one sample. That is not motion.
        let mut k = Kinematics::new();
        for i in 0..4u64 {
            k.push(s(1000 + i * 8, 1800.0 + i as f32 * 4.0, 0.0));
        }
        k.push(s(1032, 16.0, 0.0));
        assert_eq!(k.accel(1032), (0.0, 0.0));
        // Steady motion from there reads as steady.
        for i in 1..3u64 {
            k.push(s(1032 + i * 8, 16.0 + i as f32 * 4.0, 0.0));
        }
        let (ax, ay) = k.accel(1048);
        assert!(ax.abs() < 0.01 && ay.abs() < 0.01, "{ax} {ay}");
        // A move within 3 diameters is still motion.
        k.push(s(1056, 16.0 + 8.0 + 80.0, 0.0));
        assert_ne!(k.accel(1056).0, 0.0);
    }

    #[test]
    fn stale_samples_read_zero() {
        let mut k = Kinematics::new();
        for i in 0..5u64 {
            let t = i as f32 * 0.008;
            k.push(s(1000 + i * 8, 30.0 * t * t, 0.0));
        }
        assert_ne!(k.accel(1032).0, 0.0);
        assert_eq!(k.accel(1232), (0.0, 0.0));
    }

    #[test]
    fn listen_without_socket_is_false() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!listen_at(&dir.path().join("meniscus-motion.sock"), |_| {}));
    }

    #[test]
    fn listen_delivers_samples() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meniscus-motion.sock");
        let server = UnixListener::bind(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(listen_at(&path, move |s| tx.send(s).unwrap()));
        let (mut conn, _) = server.accept().unwrap();
        conn.write_all(b"junk\n0 5 1.00 2.00 3.00\n").unwrap();
        let got = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert_eq!(
            got,
            Sample {
                t_ms: 5,
                x: 1.0,
                y: 2.0,
                diameter: 3.0
            }
        );
    }
}
