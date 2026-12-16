//! CPU, memory, disk and temperature, read straight from the kernel.
//!
//! There is no D-Bus signal for "CPU load changed", so this is the one place
//! that samples. The card calls `Sampler::sample` only while it is on
//! screen; a closed notch reads nothing. Reads of /proc and /sys are served
//! from kernel memory (no disk I/O), so they are safe on the UI thread.

use std::fs;
use std::path::PathBuf;

/// One reading, as plain numbers for the card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Busy share of all CPUs since the previous sample, 0.0–1.0.
    /// `None` on the first sample (a share needs two readings).
    pub cpu: Option<f64>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    /// Hottest CPU sensor in °C, when the machine exposes one.
    pub temp_c: Option<f64>,
    pub uptime_secs: u64,
}

impl Snapshot {
    pub fn mem_fraction(&self) -> f64 {
        fraction(self.mem_used, self.mem_total)
    }

    pub fn disk_fraction(&self) -> f64 {
        fraction(self.disk_used, self.disk_total)
    }
}

fn fraction(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64).clamp(0.0, 1.0)
    }
}

/// Keeps the previous CPU counters, so each sample reports the load since
/// the last one rather than since boot.
#[derive(Default)]
pub struct Sampler {
    last_cpu: Option<(u64, u64)>,
    temp_path: Option<Option<PathBuf>>,
}

impl Sampler {
    pub fn sample(&mut self) -> Snapshot {
        let cpu_now = fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| parse_cpu(&s));
        let cpu = match (self.last_cpu, cpu_now) {
            (Some((busy0, total0)), Some((busy1, total1))) if total1 > total0 => {
                Some((busy1.saturating_sub(busy0)) as f64 / (total1 - total0) as f64)
            }
            _ => None,
        };
        if cpu_now.is_some() {
            self.last_cpu = cpu_now;
        }
        let (mem_used, mem_total) = fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| parse_meminfo(&s))
            .unwrap_or_default();
        let (disk_used, disk_total) = disk_usage().unwrap_or_default();
        // The sensor's file doesn't move; finding it once is enough.
        let temp_path = self.temp_path.get_or_insert_with(find_cpu_sensor);
        let temp_c = temp_path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|milli| milli / 1000.0);
        let uptime_secs = fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
            .map_or(0, |s| s as u64);
        Snapshot {
            cpu: cpu.map(|c| c.clamp(0.0, 1.0)),
            mem_used,
            mem_total,
            disk_used,
            disk_total,
            temp_c,
            uptime_secs,
        }
    }
}

/// (busy, total) jiffies from the aggregate "cpu" line. Idle and iowait
/// count as not busy.
fn parse_cpu(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|f| f.parse().ok())
        .collect();
    if fields.len() < 5 {
        return None;
    }
    // Guest time is already counted in user/nice.
    let total: u64 = fields.iter().take(8).sum();
    let idle = fields[3] + fields[4];
    Some((total.saturating_sub(idle), total))
}

/// (used, total) bytes. "Used" is what the system can't hand back, the
/// same number GNOME's System Monitor shows: total minus available.
fn parse_meminfo(info: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        let line = info.lines().find(|l| l.starts_with(name))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    };
    let total = field("MemTotal:")?;
    let available = field("MemAvailable:")?;
    Some((total.saturating_sub(available), total))
}

/// The home partition, which is the one that fills up in practice.
fn disk_usage() -> Option<(u64, u64)> {
    use gtk::gio;
    use gtk::prelude::FileExt;
    let home = gtk::glib::home_dir();
    let info = gio::File::for_path(home)
        .query_filesystem_info("filesystem::size,filesystem::free", gio::Cancellable::NONE)
        .ok()?;
    let total = info.attribute_uint64("filesystem::size");
    let free = info.attribute_uint64("filesystem::free");
    (total > 0).then(|| (total.saturating_sub(free), total))
}

/// AMD's `k10temp` (Tctl) or Intel's `coretemp` (package), whichever the
/// machine has. Other sensors (NVMe, Wi-Fi) don't say how hot the CPU is.
fn find_cpu_sensor() -> Option<PathBuf> {
    let dirs = fs::read_dir("/sys/class/hwmon").ok()?;
    for dir in dirs.flatten() {
        let path = dir.path();
        let name = fs::read_to_string(path.join("name")).unwrap_or_default();
        if matches!(name.trim(), "k10temp" | "coretemp" | "zenpower") {
            let input = path.join("temp1_input");
            if input.exists() {
                return Some(input);
            }
        }
    }
    tracing::debug!("no CPU temperature sensor; the card shows uptime instead");
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_counts_idle_and_iowait_as_free() {
        let stat = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 2 3 4 5\n";
        assert_eq!(parse_cpu(stat), Some((150, 1000)));
    }

    #[test]
    fn memory_used_is_total_minus_available() {
        let info = "MemTotal: 1000 kB\nMemFree: 100 kB\nMemAvailable: 400 kB\n";
        assert_eq!(parse_meminfo(info), Some((600 * 1024, 1000 * 1024)));
    }

    #[test]
    fn fraction_of_nothing_is_zero() {
        assert_eq!(fraction(5, 0), 0.0);
    }
}
