//! Times in all the ways in which Home Assistant takes them.

use serde_json::Value;

/// How long something takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Time {
    seconds: f64,
}

impl Time {
    pub const NONE: Self = Self { seconds: 0. };

    /// `"00:05:00"`, `300` or `{ minutes: 5 }`, without templates.
    pub fn read(value: &Value) -> Option<Self> {
        let number = |value: &Value| value.as_f64().or_else(|| value.as_str()?.trim().parse().ok());
        let seconds = match value {
            Value::Object(parts) => {
                let mut sum = 0.;
                for (name, part) in parts {
                    let seconds = match name.as_str() {
                        "days" => 86400.,
                        "hours" => 3600.,
                        "minutes" => 60.,
                        "seconds" => 1.,
                        "milliseconds" => 0.001,
                        _ => return None,
                    };
                    sum += number(part)? * seconds;
                }
                sum
            }
            Value::String(text) if text.contains(':') => {
                let mut parts = text.split(':').map(|part| part.trim().parse::<f64>().ok());
                let (hours, minutes) = (parts.next()??, parts.next()??);
                let seconds = parts.next().unwrap_or(Some(0.))?;
                (hours * 60. + minutes) * 60. + seconds
            }
            other => number(other)?,
        };
        (seconds.is_finite() && seconds >= 0. && parts_are_whole(seconds)).then_some(Self { seconds })
    }

    pub fn is_none(self) -> bool {
        self.seconds == 0.
    }

    pub fn plus(self, other: Self) -> Self {
        Self { seconds: self.seconds + other.seconds }
    }

    pub fn seconds(self) -> f64 {
        self.seconds
    }

    fn unit(self) -> (f64, &'static str, &'static str) {
        match self.seconds {
            seconds if seconds >= 3600. && seconds % 3600. == 0. => (seconds / 3600., "h", "hour"),
            seconds if seconds >= 60. && seconds % 60. == 0. => (seconds / 60., "min", "minute"),
            seconds => (seconds, "s", "second"),
        }
    }

    /// Such as `5 min`.
    pub fn in_code(self) -> String {
        let (number, unit, _) = self.unit();
        format!("{number} {unit}")
    }

    pub fn in_words(self) -> String {
        let (number, _, unit) = self.unit();
        format!("{number} {unit}{}", if number == 1. { "" } else { "s" })
    }
}

/// Thousandths of a second are the shortest that there are.
fn parts_are_whole(seconds: f64) -> bool {
    ((seconds * 1000.).round() / 1000. - seconds).abs() < 1e-9
}

/// A time of day such as `07:00`. Nothing for one with seconds.
pub fn of_day(text: &str) -> Option<String> {
    let mut parts = text.trim().split(':').map(|part| part.parse::<u32>().ok());
    let (hours, minutes) = (parts.next()??, parts.next()??);
    let seconds = parts.next().unwrap_or(Some(0))?;
    (hours < 24 && minutes < 60 && seconds == 0 && parts.next().is_none()).then(|| format!("{hours:02}:{minutes:02}"))
}

/// The name of a day, as code has it.
pub fn weekday(short: &str) -> Option<&'static str> {
    WEEK.into_iter().find(|day| day[..3].eq_ignore_ascii_case(short))
}

pub const WEEK: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn times_are_read_in_every_way() {
        let read = |value| Time::read(&value).map(Time::in_code);
        assert_eq!(read(json!("00:05:00")).as_deref(), Some("5 min"));
        assert_eq!(read(json!("0:01:30")).as_deref(), Some("90 s"));
        assert_eq!(read(json!(7200)).as_deref(), Some("2 h"));
        assert_eq!(read(json!({ "minutes": 1, "milliseconds": 500 })).as_deref(), Some("60.5 s"));
        assert_eq!(read(json!("{{ x }}")), None);
        assert_eq!(read(json!(-5)), None);
        assert_eq!(Time::read(&json!("00:01")).unwrap().in_words(), "1 minute");
        assert_eq!((of_day("7:05:00").as_deref(), of_day("07:00:30")), (Some("07:05"), None));
        assert_eq!((weekday("wed"), weekday("x")), (Some("Wednesday"), None));
    }
}
