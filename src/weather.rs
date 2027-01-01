//! Clima de open-meteo.com (gratis, sin cuenta). Solo se envían las coordenadas de la ciudad elegida.

use serde_json::Value;

use crate::config::{City, url_encode};

pub const FORECAST_HOST: &str = "api.open-meteo.com";
pub const CITY_HOST: &str = "geocoding-api.open-meteo.com";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Hour {
    pub label: String,
    pub sky: Sky,
    pub day: bool,
    pub degrees: i32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Weather {
    pub sky: Sky,
    pub text: &'static str,
    pub day: bool,
    pub degrees: i32,
    pub high: i32,
    pub low: i32,
    pub hours: Vec<Hour>,
}

pub fn forecast_path(city: &City, fahrenheit: bool) -> String {
    format!(
        "/v1/forecast?latitude={:.3}&longitude={:.3}&current=temperature_2m,weather_code,is_day&hourly=temperature_2m,weather_code,is_day\
         &daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=2&temperature_unit={}",
        city.latitude,
        city.longitude,
        if fahrenheit { "fahrenheit" } else { "celsius" }
    )
}

pub fn city_path(name: &str) -> String {
    format!("/v1/search?name={}&count=4&language=es&format=json", url_encode(name.trim()))
}

pub fn parse_cities(json: &str) -> Option<Vec<City>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let list = v["results"].as_array().map(Vec::as_slice).unwrap_or_default();
    let city = |c: &Value| {
        let detail: Vec<&str> = ["admin1", "country"].iter().filter_map(|k| c[*k].as_str()).collect();
        Some(City { name: c["name"].as_str()?.into(), detail: detail.join(", "), latitude: c["latitude"].as_f64()?, longitude: c["longitude"].as_f64()? })
    };
    Some(list.iter().filter_map(city).collect())
}

pub fn parse_forecast(json: &str) -> Option<Weather> {
    let v: Value = serde_json::from_str(json).ok()?;
    let round = |v: &Value| Some(v.as_f64()?.round() as i32);
    let now = &v["current"];
    let time = now["time"].as_str()?;
    let hourly = &v["hourly"];
    let times = hourly["time"].as_array()?;
    // Las horas vienen como "2026-12-24T15:00": el orden del texto es el del tiempo.
    let from = times.iter().rposition(|t| t.as_str().is_some_and(|t| t <= time)).unwrap_or(0);
    let hours = (from..times.len().min(from + 7))
        .filter_map(|i| {
            Some(Hour {
                label: if i == from { "Ahora".into() } else { times[i].as_str()?.split('T').nth(1)?.into() },
                sky: sky(hourly["weather_code"][i].as_i64()?).0,
                day: hourly["is_day"][i].as_i64() != Some(0),
                degrees: round(&hourly["temperature_2m"][i])?,
            })
        })
        .collect();
    let (sky, text) = sky(now["weather_code"].as_i64()?);
    Some(Weather {
        sky,
        text,
        day: now["is_day"].as_i64() != Some(0),
        degrees: round(&now["temperature_2m"])?,
        high: round(&v["daily"]["temperature_2m_max"][0])?,
        low: round(&v["daily"]["temperature_2m_min"][0])?,
        hours,
    })
}

/// Códigos del tiempo de la OMM.
fn sky(code: i64) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, "Despejado"),
        1 => (Sky::Partly, "Casi despejado"),
        2 => (Sky::Partly, "Algo nublado"),
        3 => (Sky::Cloudy, "Nublado"),
        45 | 48 => (Sky::Fog, "Niebla"),
        51..=57 => (Sky::Rain, "Llovizna"),
        61 | 80 => (Sky::Rain, "Lluvia ligera"),
        63 | 81 => (Sky::Rain, "Lluvia"),
        65..=67 | 82 => (Sky::Rain, "Lluvia fuerte"),
        71..=77 | 85 | 86 => (Sky::Snow, "Nieve"),
        95..=99 => (Sky::Storm, "Tormenta"),
        _ => (Sky::Cloudy, "Nublado"),
    }
}

#[cfg(any(test, feature = "wine"))]
pub fn sample() -> Weather {
    let times: Vec<String> = (0..48).map(|h| format!("\"2026-12-{}T{:02}:00\"", 24 + h / 24, h % 24)).collect();
    let list = |f: &dyn Fn(usize) -> String| (0..48).map(f).collect::<Vec<_>>().join(",");
    let json = format!(
        r#"{{"current":{{"time":"2026-12-24T12:15","temperature_2m":20.6,"weather_code":1,"is_day":1}},
        "hourly":{{"time":[{}],"temperature_2m":[{}],"weather_code":[{}],"is_day":[{}]}},
        "daily":{{"temperature_2m_max":[23.2,20],"temperature_2m_min":[13.8,9]}}}}"#,
        times.join(","),
        list(&|h| format!("{}", 10 + h % 24 / 2)),
        list(&|h| ["1", "0", "2", "3", "61", "95", "71"][h % 7].into()),
        list(&|h| ((7..18).contains(&(h % 24)) as u8).to_string()),
    );
    parse_forecast(&json).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forecast_starts_at_the_current_hour() {
        let w = sample();
        assert_eq!((w.degrees, w.high, w.low, w.text), (21, 23, 14, "Casi despejado"));
        assert_eq!(w.hours.len(), 7);
        assert_eq!((w.hours[0].label.as_str(), w.hours[1].label.as_str()), ("Ahora", "13:00"));
        assert!(w.hours[0].day && !w.hours[6].day);
    }

    #[test]
    fn bad_answers_are_not_a_forecast() {
        assert_eq!(parse_forecast("<html>"), None);
        assert_eq!(parse_forecast(r#"{"error":true}"#), None);
        assert_eq!(parse_cities("{}"), Some(vec![]));
    }

    #[test]
    fn cities_carry_their_region() {
        let c = parse_cities(r#"{"results":[{"name":"Mérida","latitude":20.97,"longitude":-89.62,"country":"México","admin1":"Yucatán"}]}"#).unwrap();
        assert_eq!((c[0].name.as_str(), c[0].detail.as_str()), ("Mérida", "Yucatán, México"));
        assert!(city_path("Mérida").contains("M%C3%A9rida"));
    }
}
