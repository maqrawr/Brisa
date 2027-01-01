//! El uso del plan de Claude, tal como lo cuenta Claude Code. Aquí solo se entiende el texto: nada de Windows ni de red.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limit {
    /// De 0 a 100.
    pub percent: f32,
    /// Segundos desde 1970.
    pub resets: Option<i64>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Usage {
    /// La ventana de cinco horas.
    pub session: Option<Limit>,
    pub week: Option<Limit>,
    /// Límites de un solo modelo, con su nombre.
    pub others: Vec<(String, Limit)>,
    pub read_at: i64,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Usage {
    /// Una ventana que ya se reinició vuelve a cero, aunque aún no haya datos nuevos.
    pub fn at(mut self, now: i64) -> Self {
        let renew = |l: &mut Limit| {
            if l.resets.is_some_and(|r| r <= now) {
                *l = Limit { percent: 0.0, resets: None };
            }
        };
        self.session.iter_mut().chain(&mut self.week).chain(self.others.iter_mut().map(|o| &mut o.1)).for_each(renew);
        self
    }

    fn known(self) -> Option<Self> {
        (self.session.is_some() || self.week.is_some()).then_some(self)
    }
}

/// Lo último que Claude Code guardó en `.claude.json`. Del archivo solo se mira esa parte.
pub fn from_cache(text: &str) -> Option<Usage> {
    #[derive(serde::Deserialize)]
    struct File {
        #[serde(rename = "cachedUsageUtilization")]
        cached: Option<Value>,
    }
    let cached = serde_json::from_str::<File>(text).ok()?.cached?;
    let all = cached.get("utilization")?;
    let limit = |v: &Value| {
        let percent = ["utilization", "percent", "used_percentage"].iter().find_map(|k| v.get(k)?.as_f64())? as f32;
        let resets = v.get("resets_at").and_then(|r| r.as_i64().or_else(|| iso(r.as_str()?)));
        Some(Limit { percent: percent.clamp(0.0, 100.0), resets })
    };
    let mut others: Vec<(String, Limit)> = Vec::new();
    let mut add = |name: String, limit: Limit| {
        if !others.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            others.push((name, limit));
        }
    };
    for v in all.get("limits").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(name), Some(l)) = (v.get("scope").and_then(first_text), limit(v)) {
            add(name, l);
        }
    }
    for (key, v) in all.as_object().into_iter().flatten() {
        if let (Some(model @ ("opus" | "sonnet" | "haiku" | "fable")), Some(l)) = (key.strip_prefix("seven_day_"), limit(v)) {
            add(model[..1].to_uppercase() + &model[1..], l);
        }
    }
    let read_at = cached.get("fetchedAtMs").and_then(Value::as_i64).unwrap_or(0) / 1000;
    Usage { session: all.get("five_hour").and_then(limit), week: all.get("seven_day").and_then(limit), others, read_at }.known()
}

/// El nombre legible dentro de `scope`, esté donde esté.
fn first_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("display_name").and_then(first_text).or_else(|| o.values().find_map(first_text)),
        _ => None,
    }
}

/// Lo que escribe `claude -p /usage`: líneas como `Current session: 34% used · resets 7pm`.
pub fn from_report(text: &str, now: i64) -> Option<Usage> {
    let mut out = Usage { read_at: now, ..Default::default() };
    for line in text.lines() {
        let Some((head, _)) = line.split_once("% used") else { continue };
        let digits = head.rfind(|c: char| !(c.is_ascii_digit() || c == '.')).map_or(0, |i| i + head[i..].chars().next().map_or(1, char::len_utf8));
        let Ok(percent) = head[digits..].parse::<f32>() else { continue };
        let limit = Limit { percent: percent.clamp(0.0, 100.0), resets: None };
        let name = head[..digits].trim_end_matches([' ', ':']).trim().to_lowercase();
        if name.contains("session") {
            out.session = Some(limit);
        } else if name.contains("all models") || (name.contains("week") && !name.contains('(')) {
            out.week = Some(limit);
        } else if let Some((_, model)) = name.split_once('(') {
            let model = model.trim_end_matches(')').trim_end_matches(" only");
            out.others.push((model.chars().take(1).flat_map(char::to_uppercase).chain(model.chars().skip(1)).collect(), limit));
        }
    }
    out.known()
}

/// `2026-12-24T18:30:00.123+00:00` en segundos desde 1970.
fn iso(text: &str) -> Option<i64> {
    let n = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let seconds = n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?;
    // Días desde 1970 con el año empezando en marzo: así febrero queda al final.
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let days = 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + day - 1 - 719_468;
    let zone = text[19..].trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.as_bytes().first() {
        Some(sign @ (b'+' | b'-')) => (if *sign == b'+' { 1 } else { -1 }) * (zone.get(1..3)?.parse::<i64>().ok()? * 3600 + zone.get(4..6)?.parse::<i64>().ok()? * 60),
        _ => 0,
    };
    Some(days * 86_400 + seconds - offset)
}

/// "2 h 10 min", "3 d 4 h".
pub fn span(seconds: i64) -> String {
    let minutes = (seconds.max(0) + 59) / 60;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, 0, _) => format!("{d} d"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_with_any_offset() {
        assert_eq!(iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso("2026-12-25T00:17:32Z"), Some(1_798_157_852));
        assert_eq!(iso("2026-12-24T18:17:32.5-06:00"), Some(1_798_157_852));
        assert_eq!(iso("2024-02-29T12:00:00.000000+00:00"), Some(1_709_208_000));
        assert_eq!(iso("mañana"), None);
    }

    #[test]
    fn the_saved_file() {
        let text = r#"{"oauthAccount":{"x":1},"cachedUsageUtilization":{"fetchedAtMs":1798157852000,"utilization":{
            "five_hour":{"utilization":42.5,"resets_at":"2026-12-25T02:00:00Z"},
            "seven_day":{"utilization":86,"resets_at":"2026-12-28T00:00:00Z"},
            "seven_day_opus":null,"seven_day_sonnet":{"utilization":3,"resets_at":null},
            "limits":[{"kind":"weekly_all","percent":86},{"kind":"weekly_scoped","percent":12,"scope":{"model":{"id":"x","display_name":"Opus"}}}]}}}"#;
        let u = from_cache(text).unwrap();
        assert_eq!(u.session.unwrap().percent, 42.5);
        assert_eq!(u.week.unwrap().percent, 86.0);
        assert_eq!(u.others.iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), ["Opus", "Sonnet"]);
        let later = u.at(iso("2026-12-25T03:00:00Z").unwrap());
        assert_eq!((later.session.unwrap().percent, later.week.unwrap().percent), (0.0, 86.0));
        assert_eq!(from_cache("{}"), None);
        assert_eq!(from_cache(r#"{"cachedUsageUtilization":{"utilization":{"five_hour":null}}}"#), None);
    }

    #[test]
    fn the_printed_report() {
        let text = "You are currently using your subscription\n\nCurrent session: 34% used · resets Dec 24, 7pm\nCurrent week (all models): 8.5% used · resets Dec 28\nCurrent week (Sonnet only): 0% used";
        let u = from_report(text, 5).unwrap();
        assert_eq!((u.session.unwrap().percent, u.week.unwrap().percent, u.read_at), (34.0, 8.5, 5));
        assert_eq!(u.others[0].0, "Sonnet");
        assert_eq!(from_report("Estimated cost: $0.00", 5), None);
    }

    #[test]
    fn spans() {
        assert_eq!([0, 61, 7200, 7800, 86_400 * 3 + 3600 * 4].map(span), ["0 min", "2 min", "2 h", "2 h 10 min", "3 d 4 h"]);
    }
}
