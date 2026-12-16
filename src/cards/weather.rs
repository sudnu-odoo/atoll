//! Weather card: the temperature large, then the day's range and the next
//! few hours. Renders `services::weather::Update`; no I/O here.

use gtk::prelude::*;
use gtk::{Align, Label, Orientation};

use crate::services::weather::{Forecast, Update};

const HOURS_SHOWN: usize = 5;

struct Hour {
    time: Label,
    icon: gtk::Image,
    temp: Label,
}

pub struct WeatherCard {
    pub root: gtk::Stack,
    icon: gtk::Image,
    temp: Label,
    condition: Label,
    place: Label,
    range: Label,
    feels: Label,
    humidity: Label,
    wind: Label,
    hours: Vec<Hour>,
    message: Label,
}

impl WeatherCard {
    pub fn new() -> Self {
        let root = gtk::Stack::builder()
            .css_classes(["card", "weather-card"])
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();

        // Left column: the reading itself.
        let icon = gtk::Image::builder()
            .css_classes(["weather-icon"])
            .pixel_size(40)
            .build();
        let temp = Label::builder().css_classes(["weather-temp"]).build();
        let now = gtk::Box::builder().spacing(12).build();
        now.append(&icon);
        now.append(&temp);
        let condition = Label::builder()
            .css_classes(["card-heading"])
            .xalign(0.0)
            .build();
        let place = Label::builder()
            .css_classes(["subtitle"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let left = gtk::Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .valign(Align::Center)
            .width_request(200)
            .build();
        left.append(&now);
        left.append(&condition);
        left.append(&place);

        // Right column: details, then the coming hours.
        let range = detail_label();
        let feels = detail_label();
        let humidity = detail_label();
        let wind = detail_label();
        let details = gtk::Box::builder().spacing(8).homogeneous(true).build();
        for (caption, value) in [
            ("Today", &range),
            ("Feels", &feels),
            ("Humidity", &humidity),
            ("Wind", &wind),
        ] {
            let b = gtk::Box::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .build();
            b.append(
                &Label::builder()
                    .label(caption)
                    .css_classes(["caps", "muted"])
                    .xalign(0.0)
                    .build(),
            );
            b.append(value);
            details.append(&b);
        }
        let strip = gtk::Box::builder()
            .homogeneous(true)
            .css_classes(["panel", "hours"])
            .build();
        let hours = (0..HOURS_SHOWN)
            .map(|_| {
                let col = gtk::Box::builder()
                    .orientation(Orientation::Vertical)
                    .spacing(4)
                    .build();
                let time = Label::builder().css_classes(["hour-time"]).build();
                let icon = gtk::Image::builder().pixel_size(18).build();
                let temp = Label::builder().css_classes(["hour-temp"]).build();
                col.append(&time);
                col.append(&icon);
                col.append(&temp);
                strip.append(&col);
                Hour { time, icon, temp }
            })
            .collect();
        let right = gtk::Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(16)
            .hexpand(true)
            .build();
        right.append(&details);
        right.append(&strip);

        let body = gtk::Box::builder().spacing(24).build();
        body.append(&left);
        body.append(&right);
        root.add_named(&body, Some("forecast"));

        let message = Label::builder()
            .label("Loading weather…")
            .css_classes(["muted"])
            .build();
        let empty = super::empty_state("atoll-cloud-symbolic", "");
        if let Some(old) = empty.last_child() {
            empty.remove(&old);
        }
        empty.append(&message);
        root.add_named(&empty, Some("message"));
        root.set_visible_child_name("message");

        Self {
            root,
            icon,
            temp,
            condition,
            place,
            range,
            feels,
            humidity,
            wind,
            hours,
            message,
        }
    }

    pub fn update(&self, update: &Update) {
        match update {
            Update::Unavailable(why) => {
                self.message.set_label(why);
                self.root.set_visible_child_name("message");
            }
            Update::Ready(f) => {
                self.show(f);
                self.root.set_visible_child_name("forecast");
            }
        }
    }

    fn show(&self, f: &Forecast) {
        self.icon.set_icon_name(Some(f.condition.icon(f.is_day)));
        self.temp.set_label(&degrees(f.temp));
        self.condition.set_label(f.condition.label());
        self.place.set_label(&f.place);
        self.range
            .set_label(&format!("{} / {}", degrees(f.high), degrees(f.low)));
        self.feels.set_label(&degrees(f.feels_like));
        self.humidity.set_label(&format!("{}%", f.humidity));
        self.wind.set_label(&format!("{:.0} km/h", f.wind_kmh));
        for (slot, hour) in self
            .hours
            .iter()
            .zip(f.hours.iter().map(Some).chain(std::iter::repeat(None)))
        {
            match hour {
                Some((h, t, c)) => {
                    slot.time.set_label(&format!("{h:02}:00"));
                    // Night hours get the moon; 6–18 is close enough here.
                    slot.icon.set_icon_name(Some(c.icon((6..18).contains(h))));
                    slot.temp.set_label(&degrees(*t));
                }
                None => {
                    slot.time.set_label("");
                    slot.icon.set_icon_name(None);
                    slot.temp.set_label("");
                }
            }
        }
    }
}

fn detail_label() -> Label {
    Label::builder()
        .css_classes(["detail-value"])
        .xalign(0.0)
        .build()
}

/// Whole degrees: a tenth of a degree is noise at a glance.
fn degrees(c: f64) -> String {
    format!("{:.0}°", c.round() + 0.0) // + 0.0 turns -0 into 0
}

#[cfg(test)]
mod tests {
    use super::degrees;

    #[test]
    fn no_negative_zero() {
        assert_eq!(degrees(-0.3), "0°");
        assert_eq!(degrees(21.6), "22°");
    }
}
