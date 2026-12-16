//! Current weather and today's range from Open-Meteo (no account, no key).
//!
//! Sends only the place: the city name to the geocoder once, then its
//! coordinates to the forecast. Refreshes every 30 minutes, which is how
//! often Open-Meteo's model updates anyway.

use std::time::Duration;

use futures_util::future::{select, Either};
use serde::Deserialize;

const REFRESH: Duration = Duration::from_secs(30 * 60);
/// After a failure (offline, at login before Wi-Fi), try again sooner.
const RETRY: Duration = Duration::from_secs(2 * 60);
const TIMEOUT: Duration = Duration::from_secs(10);
const USER_AGENT: &str = concat!("Atoll/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug, PartialEq)]
pub struct Forecast {
    pub place: String,
    pub temp: f64,
    pub feels_like: f64,
    pub condition: Condition,
    pub is_day: bool,
    pub humidity: u32,
    pub wind_kmh: f64,
    pub high: f64,
    pub low: f64,
    /// The next few hours: (hour 0–23, temperature, condition).
    pub hours: Vec<(u32, f64, Condition)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Clear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

impl Condition {
    /// WMO weather interpretation codes, as Open-Meteo reports them.
    fn from_wmo(code: u32) -> Self {
        match code {
            0 | 1 => Self::Clear,
            2 => Self::PartlyCloudy,
            3 => Self::Cloudy,
            45 | 48 => Self::Fog,
            71..=77 | 85 | 86 => Self::Snow,
            95..=99 => Self::Storm,
            _ if code >= 51 => Self::Rain,
            _ => Self::Cloudy,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::PartlyCloudy => "Partly cloudy",
            Self::Cloudy => "Cloudy",
            Self::Fog => "Fog",
            Self::Rain => "Rain",
            Self::Snow => "Snow",
            Self::Storm => "Thunderstorm",
        }
    }

    pub fn icon(self, is_day: bool) -> &'static str {
        match self {
            Self::Clear if is_day => "atoll-sunny-symbolic",
            Self::Clear => "atoll-night-symbolic",
            Self::PartlyCloudy if is_day => "atoll-cloud-symbolic",
            Self::PartlyCloudy | Self::Cloudy => "atoll-cloudy-symbolic",
            Self::Fog => "atoll-fog-symbolic",
            Self::Rain => "atoll-rain-symbolic",
            Self::Snow => "atoll-snow-symbolic",
            Self::Storm => "atoll-storm-symbolic",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Ready(Forecast),
    /// Nothing to show yet, and why (shown on the card).
    Unavailable(String),
}

/// What the app tells the service: where, or `None` when the card is off
/// (then nothing is fetched).
pub type Command = Option<String>;

pub fn spawn(updates: async_channel::Sender<Update>) -> async_channel::Sender<Command> {
    let (tx, rx) = async_channel::unbounded::<Command>();
    let spawned = std::thread::Builder::new()
        .name("weather".into())
        .spawn(move || {
            let client = match reqwest::blocking::Client::builder()
                .timeout(TIMEOUT)
                .user_agent(USER_AGENT)
                .build()
            {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("weather disabled, no HTTP client: {e}");
                    return;
                }
            };
            async_io::block_on(run(&client, &rx, &updates));
        });
    if let Err(e) = spawned {
        tracing::warn!("cannot start weather thread: {e}");
    }
    tx
}

async fn run(
    client: &reqwest::blocking::Client,
    commands: &async_channel::Receiver<Command>,
    updates: &async_channel::Sender<Update>,
) {
    let mut city: Command = None;
    // Geocoding result for `city`, so refreshes skip the lookup.
    let mut place: Option<Place> = None;
    loop {
        let wait = match city.as_deref() {
            None => None,
            Some(name) => {
                if place.as_ref().is_none_or(|p| p.query != name) {
                    place = geocode(client, name);
                }
                let update = match &place {
                    None => Update::Unavailable(format!("Can't find \u{201c}{name}\u{201d}")),
                    Some(p) => match forecast(client, p) {
                        Some(f) => Update::Ready(f),
                        None => Update::Unavailable("Weather is offline".into()),
                    },
                };
                let ok = matches!(update, Update::Ready(_));
                if updates.send(update).await.is_err() {
                    return;
                }
                Some(if ok { REFRESH } else { RETRY })
            }
        };
        let next = match wait {
            // Off: sleep until told otherwise.
            None => commands.recv().await.ok(),
            Some(after) => {
                let recv = Box::pin(commands.recv());
                let timer = Box::pin(async_io::Timer::after(after));
                match select(recv, timer).await {
                    Either::Left((msg, _)) => msg.ok(),
                    Either::Right(_) => Some(city.clone()), // time to refresh
                }
            }
        };
        let Some(next) = next else { return };
        city = next.filter(|c| !c.trim().is_empty());
    }
}

struct Place {
    query: String,
    name: String,
    lat: f64,
    lon: f64,
}

#[derive(Deserialize)]
struct GeoResults {
    #[serde(default)]
    results: Vec<GeoResult>,
}

#[derive(Deserialize)]
struct GeoResult {
    name: String,
    latitude: f64,
    longitude: f64,
}

fn geocode(client: &reqwest::blocking::Client, query: &str) -> Option<Place> {
    let found: GeoResults = client
        .get("https://geocoding-api.open-meteo.com/v1/search")
        .query(&[("name", query), ("count", "1"), ("format", "json")])
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(|e| tracing::debug!("weather: geocoding failed: {e}"))
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())?;
    let r = found.results.into_iter().next()?;
    Some(Place {
        query: query.to_owned(),
        name: r.name,
        lat: r.latitude,
        lon: r.longitude,
    })
}

#[derive(Deserialize)]
struct Response {
    current: Current,
    hourly: Hourly,
    daily: Daily,
}

#[derive(Deserialize)]
struct Current {
    time: String,
    temperature_2m: f64,
    apparent_temperature: f64,
    relative_humidity_2m: f64,
    wind_speed_10m: f64,
    weather_code: u32,
    is_day: u8,
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<String>,
    temperature_2m: Vec<f64>,
    weather_code: Vec<u32>,
}

#[derive(Deserialize)]
struct Daily {
    temperature_2m_max: Vec<f64>,
    temperature_2m_min: Vec<f64>,
}

fn forecast(client: &reqwest::blocking::Client, place: &Place) -> Option<Forecast> {
    let (lat, lon) = (place.lat.to_string(), place.lon.to_string());
    let r: Response = client
        .get("https://api.open-meteo.com/v1/forecast")
        .query(&[
            ("latitude", lat.as_str()),
            ("longitude", lon.as_str()),
            (
                "current",
                "temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day",
            ),
            ("hourly", "temperature_2m,weather_code"),
            ("daily", "temperature_2m_max,temperature_2m_min"),
            ("timezone", "auto"),
            ("forecast_days", "2"),
        ])
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(|e| tracing::debug!("weather: forecast failed: {e}"))
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())?;
    Some(Forecast {
        place: place.name.clone(),
        temp: r.current.temperature_2m,
        feels_like: r.current.apparent_temperature,
        condition: Condition::from_wmo(r.current.weather_code),
        is_day: r.current.is_day == 1,
        humidity: r.current.relative_humidity_2m.round() as u32,
        wind_kmh: r.current.wind_speed_10m,
        high: *r.daily.temperature_2m_max.first()?,
        low: *r.daily.temperature_2m_min.first()?,
        hours: next_hours(&r.hourly, &r.current.time, 5),
    })
}

/// The `n` whole hours after `now` ("2026-12-16T14:15" → 15:00, 16:00...).
/// Times are local to the place, as asked with `timezone=auto`.
fn next_hours(h: &Hourly, now: &str, n: usize) -> Vec<(u32, f64, Condition)> {
    let this_hour = now.get(..13).unwrap_or(now);
    let start = h
        .time
        .iter()
        .position(|t| t.get(..13) == Some(this_hour))
        .map_or(0, |i| i + 1);
    (start..h.time.len())
        .take(n)
        .filter_map(|i| {
            let hour = h.time[i].get(11..13)?.parse().ok()?;
            Some((
                hour,
                *h.temperature_2m.get(i)?,
                Condition::from_wmo(*h.weather_code.get(i)?),
            ))
        })
        .collect()
}

/// A starting guess when no city is set: the city in the system's time
/// zone ("Asia/Ho_Chi_Minh" → "Ho Chi Minh"). Read locally; nothing is
/// looked up to guess it.
pub fn city_from_timezone() -> Option<String> {
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let zone = target.to_string_lossy();
    let city = zone.rsplit('/').next()?;
    if city.is_empty() || city.starts_with("UTC") || city.starts_with("GMT") {
        return None;
    }
    Some(city.replace('_', " "))
}

/// A fixed forecast for `ATOLL_SHOW=weather` screenshots.
pub fn sample() -> Update {
    Update::Ready(Forecast {
        place: "Ho Chi Minh City".into(),
        temp: 31.4,
        feels_like: 36.0,
        condition: Condition::PartlyCloudy,
        is_day: true,
        humidity: 66,
        wind_kmh: 12.0,
        high: 33.0,
        low: 25.0,
        hours: vec![
            (15, 32.0, Condition::PartlyCloudy),
            (16, 31.0, Condition::Rain),
            (17, 29.0, Condition::Storm),
            (18, 28.0, Condition::Cloudy),
            (19, 27.0, Condition::Clear),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wmo_codes_map_to_conditions() {
        assert_eq!(Condition::from_wmo(0), Condition::Clear);
        assert_eq!(Condition::from_wmo(3), Condition::Cloudy);
        assert_eq!(Condition::from_wmo(61), Condition::Rain);
        assert_eq!(Condition::from_wmo(73), Condition::Snow);
        assert_eq!(Condition::from_wmo(95), Condition::Storm);
    }

    #[test]
    fn next_hours_start_after_the_current_one() {
        let h = Hourly {
            time: (0..24).map(|i| format!("2026-12-16T{i:02}:00")).collect(),
            temperature_2m: (0..24).map(f64::from).collect(),
            weather_code: vec![0; 24],
        };
        let hours = next_hours(&h, "2026-12-16T14:15", 3);
        let got: Vec<u32> = hours.iter().map(|x| x.0).collect();
        assert_eq!(got, [15, 16, 17]);
    }
}
