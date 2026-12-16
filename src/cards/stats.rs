//! System card: CPU, memory, disk and temperature as four equal panels.
//! It samples only while it is on screen (see `services::stats`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{glib, Align, Label, Orientation};

use crate::services::stats::{Sampler, Snapshot};

/// Fast enough to watch a build spike, slow enough to cost nothing.
const EVERY: Duration = Duration::from_secs(2);
/// CPU load at which the meter turns to the accent: something is busy.
const BUSY: f64 = 0.8;

struct Meter {
    value: Label,
    detail: Label,
    bar: gtk::ProgressBar,
}

impl Meter {
    fn new(parent: &gtk::Box, caption: &str) -> Self {
        let panel = gtk::Box::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["panel", "stat"])
            .hexpand(true)
            .build();
        panel.append(
            &Label::builder()
                .label(caption)
                .css_classes(["caps", "muted"])
                .xalign(0.0)
                .build(),
        );
        let value = Label::builder()
            .css_classes(["stat-value"])
            .xalign(0.0)
            .label("–")
            .build();
        let detail = Label::builder()
            .css_classes(["stat-detail"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let bar = gtk::ProgressBar::builder()
            .css_classes(["meter"])
            .valign(Align::End)
            .vexpand(true)
            .build();
        panel.append(&value);
        panel.append(&detail);
        panel.append(&bar);
        parent.append(&panel);
        Self { value, detail, bar }
    }

    fn set(&self, value: &str, detail: &str, fraction: f64) {
        self.value.set_label(value);
        self.detail.set_label(detail);
        self.bar.set_fraction(fraction);
        if fraction >= BUSY {
            self.bar.add_css_class("hot");
        } else {
            self.bar.remove_css_class("hot");
        }
    }
}

pub struct StatsCard {
    pub root: gtk::Box,
    cpu: Meter,
    mem: Meter,
    disk: Meter,
    temp: Meter,
}

impl StatsCard {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .homogeneous(true)
            .css_classes(["card", "stats-card"])
            .build();
        let card = Rc::new(Self {
            cpu: Meter::new(&root, "CPU"),
            mem: Meter::new(&root, "Memory"),
            disk: Meter::new(&root, "Disk"),
            temp: Meter::new(&root, "Temp"),
            root,
        });
        card.sample_while_mapped();
        card
    }

    /// The timer exists only between map and unmap, so a closed notch
    /// (or another card) costs no wakeups at all.
    fn sample_while_mapped(self: &Rc<Self>) {
        let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        let sampler: Rc<RefCell<Sampler>> = Rc::default();
        let (weak, t, s) = (Rc::downgrade(self), timer.clone(), sampler.clone());
        self.root.connect_map(move |_| {
            let Some(card) = weak.upgrade() else { return };
            card.show(&s.borrow_mut().sample());
            let (weak, s) = (weak.clone(), s.clone());
            let id = glib::timeout_add_local(EVERY, move || match weak.upgrade() {
                Some(card) => {
                    card.show(&s.borrow_mut().sample());
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            });
            if let Some(old) = t.replace(Some(id)) {
                old.remove();
            }
        });
        self.root.connect_unmap(move |_| {
            if let Some(id) = timer.take() {
                id.remove();
            }
        });
    }

    fn show(&self, s: &Snapshot) {
        match s.cpu {
            Some(cpu) => self.cpu.set(&percent(cpu), "all cores", cpu),
            None => self.cpu.set("–", "measuring…", 0.0),
        }
        self.mem.set(
            &percent(s.mem_fraction()),
            &format!(
                "{} / {}",
                gib(s.mem_used).trim_end_matches(" GB"),
                gib(s.mem_total)
            ),
            s.mem_fraction(),
        );
        self.disk.set(
            &percent(s.disk_fraction()),
            &format!("{} free", gib(s.disk_total.saturating_sub(s.disk_used))),
            s.disk_fraction(),
        );
        // Without a sensor, uptime fills the slot rather than a blank panel.
        match s.temp_c {
            Some(t) => self.temp.set(
                &format!("{t:.0}°"),
                &format!("up {}", uptime(s.uptime_secs)),
                // 30 °C idle .. 95 °C throttling.
                ((t - 30.0) / 65.0).clamp(0.0, 1.0),
            ),
            None => self.temp.set(&uptime(s.uptime_secs), "uptime", 0.0),
        }
    }
}

fn percent(f: f64) -> String {
    format!("{:.0}%", f * 100.0)
}

fn gib(bytes: u64) -> String {
    let g = bytes as f64 / (1u64 << 30) as f64;
    if g >= 100.0 {
        format!("{g:.0} GB")
    } else {
        format!("{g:.1} GB")
    }
}

fn uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else {
        format!("{h}h {m:02}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_reads_naturally() {
        assert_eq!(uptime(3 * 3600 + 5 * 60), "3h 05m");
        assert_eq!(uptime(2 * 86_400 + 7200), "2d 2h");
    }

    #[test]
    fn sizes_drop_decimals_when_large() {
        assert_eq!(gib(512 << 30), "512 GB");
        assert_eq!(gib(15 << 29), "7.5 GB");
    }
}
