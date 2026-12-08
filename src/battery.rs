//! Battery state from sysfs (`/sys/class/power_supply`).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub percent: u8,
    pub charging: bool,
}

/// The first system supply with type Battery under `dir` (normally
/// /sys/class/power_supply). Peripherals' batteries (`scope` Device, say a
/// mouse's) don't count. None if there is no battery.
pub fn find(dir: &Path) -> Option<PathBuf> {
    let mut supplies: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    supplies.sort();
    supplies.into_iter().find(|p| {
        text(&p.join("type")).as_deref() == Some("Battery")
            && text(&p.join("scope")).as_deref() != Some("Device")
    })
}

fn text(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_string())
}

/// Read one battery; `last` is returned for unreadable or garbled files.
pub fn read(battery: &Path, last: Option<Reading>) -> Option<Reading> {
    let parsed = (|| {
        let percent = text(&battery.join("capacity"))?
            .parse::<u32>()
            .ok()?
            .min(100) as u8;
        let charging = text(&battery.join("status"))? == "Charging";
        Some(Reading { percent, charging })
    })();
    parsed.or(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn supply(dir: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let p = dir.join(name);
        fs::create_dir_all(&p).unwrap();
        for (f, c) in files {
            fs::write(p.join(f), c).unwrap();
        }
        p
    }

    fn bat(capacity: &str, status: &str) -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = supply(
            d.path(),
            "BAT",
            &[
                ("type", "Battery\n"),
                ("capacity", capacity),
                ("status", status),
            ],
        );
        (d, p)
    }

    #[test]
    fn finds_battery_among_other_supplies() {
        let d = tempfile::tempdir().unwrap();
        supply(d.path(), "macsmc-ac", &[("type", "Mains\n")]);
        supply(d.path(), "tps6598x-source-psy-1-0038", &[("type", "USB\n")]);
        let b = supply(d.path(), "macsmc-battery", &[("type", "Battery\n")]);
        assert_eq!(find(d.path()), Some(b));
    }

    #[test]
    fn skips_peripheral_batteries() {
        let d = tempfile::tempdir().unwrap();
        supply(
            d.path(),
            "hid-aa:bb-battery",
            &[("type", "Battery\n"), ("scope", "Device\n")],
        );
        let b = supply(
            d.path(),
            "macsmc-battery",
            &[("type", "Battery\n"), ("scope", "System\n")],
        );
        assert_eq!(find(d.path()), Some(b));
    }

    #[test]
    fn no_battery_is_none() {
        let d = tempfile::tempdir().unwrap();
        supply(d.path(), "macsmc-ac", &[("type", "Mains\n")]);
        assert_eq!(find(d.path()), None);
        assert_eq!(find(&d.path().join("missing")), None);
    }

    #[test]
    fn reads_percent_and_charging() {
        let (_d, p) = bat("58\n", "Charging\n");
        assert_eq!(
            read(&p, None),
            Some(Reading {
                percent: 58,
                charging: true
            })
        );
    }

    #[test]
    fn clamps_over_100() {
        let (_d, p) = bat("101\n", "Full\n");
        assert_eq!(read(&p, None).unwrap().percent, 100);
    }

    #[test]
    fn other_statuses_are_not_charging() {
        for s in ["Full\n", "Discharging\n", "Not charging\n"] {
            let (_d, p) = bat("50\n", s);
            assert!(!read(&p, None).unwrap().charging, "{s}");
        }
    }

    #[test]
    fn missing_capacity_returns_last() {
        let d = tempfile::tempdir().unwrap();
        let p = supply(
            d.path(),
            "BAT",
            &[("type", "Battery\n"), ("status", "Charging\n")],
        );
        let r = Reading {
            percent: 40,
            charging: false,
        };
        assert_eq!(read(&p, Some(r)), Some(r));
    }

    #[test]
    fn garbled_capacity() {
        let (_d, p) = bat("abc", "Charging\n");
        assert_eq!(read(&p, None), None);
        let r = Reading {
            percent: 7,
            charging: true,
        };
        assert_eq!(read(&p, Some(r)), Some(r));
    }
}
