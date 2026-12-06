//! vMix GT string parameter evaluation (`{0:DATETIMESTRING}`, `{0:ENDDATETIME|DATETIMESTRING}`)
//! and manual countdown timer formatting.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    /// 0 = Sunday .. 6 = Saturday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millis: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CountdownTimer {
    pub duration_secs: f64,
    pub remaining_secs: f64,
    pub running: bool,
    pub format: String,
}

impl CountdownTimer {
    pub fn new(duration_secs: f64, format: Option<&str>) -> Self {
        let clamped = duration_secs.max(0.0);
        Self {
            duration_secs: clamped,
            remaining_secs: clamped,
            running: false,
            format: format
                .filter(|value| !value.trim().is_empty())
                .unwrap_or("HH:mm:ss")
                .to_string(),
        }
    }

    pub fn tick(&mut self, dt: f64) {
        if self.running && dt > 0.0 {
            self.remaining_secs = (self.remaining_secs - dt).max(0.0);
            if self.remaining_secs <= 0.0 {
                self.running = false;
            }
        }
    }

    pub fn reset(&mut self) {
        self.remaining_secs = self.duration_secs;
        self.running = false;
    }
}

pub fn has_dynamic_tokens(template: &str) -> bool {
    template.contains("{0:")
}

pub fn evaluate_text(template: &str, now: DateTime, countdown: Option<&CountdownTimer>) -> String {
    if let Some(timer) = countdown
        && template.trim().is_empty()
    {
        return format_duration(timer.remaining_secs, &timer.format);
    }
    if !has_dynamic_tokens(template) {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len());
    let mut cursor = 0;
    while let Some(rel) = template[cursor..].find("{0:") {
        let start = cursor + rel;
        out.push_str(&template[cursor..start]);
        let spec_start = start + 3;
        if let Some(end_rel) = template[spec_start..].find('}') {
            let spec = &template[spec_start..spec_start + end_rel];
            if let Some((end_str, fmt)) = spec.split_once('|') {
                let remaining = remaining_until(now, end_str.trim());
                out.push_str(&format_duration(remaining, fmt));
            } else {
                out.push_str(&format_datetime(now, spec));
            }
            cursor = spec_start + end_rel + 1;
        } else {
            out.push_str(&template[start..]);
            return out;
        }
    }
    out.push_str(&template[cursor..]);
    out
}

pub fn format_datetime(dt: DateTime, pattern: &str) -> String {
    let mut out = String::new();
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            let rest = &pattern[i + 1..];
            if let Some(ch) = rest.chars().next() {
                out.push(ch);
                i += 1 + ch.len_utf8();
                continue;
            }
        }
        if b == b'\'' || b == b'"' {
            let quote = b;
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            out.push_str(&pattern[start..i]);
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        let run_start = i;
        while i < bytes.len() && bytes[i] == b {
            i += 1;
        }
        let len = i - run_start;
        match b {
            b'y' => match len {
                1 | 2 => out.push_str(&format!("{:02}", dt.year.rem_euclid(100))),
                _ => out.push_str(&format!("{:04}", dt.year)),
            },
            b'M' => match len {
                1 => out.push_str(&dt.month.to_string()),
                2 => out.push_str(&format!("{:02}", dt.month)),
                3 => out.push_str(month_short(dt.month)),
                _ => out.push_str(month_full(dt.month)),
            },
            b'd' => match len {
                1 => out.push_str(&dt.day.to_string()),
                2 => out.push_str(&format!("{:02}", dt.day)),
                3 => out.push_str(weekday_short(dt.weekday)),
                _ => out.push_str(weekday_full(dt.weekday)),
            },
            b'H' => {
                if len == 1 {
                    out.push_str(&dt.hour.to_string());
                } else {
                    out.push_str(&format!("{:02}", dt.hour));
                }
            }
            b'h' => {
                let h12 = match dt.hour % 12 {
                    0 => 12,
                    h => h,
                };
                if len == 1 {
                    out.push_str(&h12.to_string());
                } else {
                    out.push_str(&format!("{h12:02}"));
                }
            }
            b'm' => {
                if len == 1 {
                    out.push_str(&dt.minute.to_string());
                } else {
                    out.push_str(&format!("{:02}", dt.minute));
                }
            }
            b's' => {
                if len == 1 {
                    out.push_str(&dt.second.to_string());
                } else {
                    out.push_str(&format!("{:02}", dt.second));
                }
            }
            b'f' | b'F' => {
                let frac = match len {
                    1 => format!("{}", dt.millis / 100),
                    2 => format!("{:02}", dt.millis / 10),
                    _ => format!("{:03}", dt.millis),
                };
                out.push_str(&frac);
            }
            b't' => {
                let pm = dt.hour >= 12;
                if len == 1 {
                    out.push(if pm { 'P' } else { 'A' });
                } else {
                    out.push_str(if pm { "PM" } else { "AM" });
                }
            }
            _ => {
                out.push_str(&pattern[run_start..i]);
            }
        }
    }
    out
}

pub fn format_duration(seconds: f64, pattern: &str) -> String {
    let total_ms = (seconds.max(0.0) * 1000.0).floor() as u64;
    let millis = (total_ms % 1000) as u32;
    let total_secs = total_ms / 1000;
    let days = (total_secs / 86_400) as u32;
    let has_days = pattern.contains('d');
    let hours = if has_days {
        ((total_secs % 86_400) / 3600) as u32
    } else {
        (total_secs / 3600) as u32
    };
    let has_hours = pattern.contains('H') || pattern.contains('h');
    let minutes = if has_hours {
        ((total_secs % 3600) / 60) as u32
    } else {
        (total_secs / 60) as u32
    };
    let secs = (total_secs % 60) as u32;

    let mut out = String::new();
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            let rest = &pattern[i + 1..];
            if let Some(ch) = rest.chars().next() {
                out.push(ch);
                i += 1 + ch.len_utf8();
                continue;
            }
        }
        if b == b'\'' || b == b'"' {
            let quote = b;
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            out.push_str(&pattern[start..i]);
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        let run_start = i;
        while i < bytes.len() && bytes[i] == b {
            i += 1;
        }
        let len = i - run_start;
        match b {
            b'd' => {
                if len == 1 {
                    out.push_str(&days.to_string());
                } else {
                    out.push_str(&format!("{days:02}"));
                }
            }
            b'H' | b'h' => {
                if len == 1 {
                    out.push_str(&hours.to_string());
                } else {
                    out.push_str(&format!("{hours:02}"));
                }
            }
            b'm' => {
                if len == 1 {
                    out.push_str(&minutes.to_string());
                } else {
                    out.push_str(&format!("{minutes:02}"));
                }
            }
            b's' => {
                if len == 1 {
                    out.push_str(&secs.to_string());
                } else {
                    out.push_str(&format!("{secs:02}"));
                }
            }
            b'f' | b'F' => {
                let frac = match len {
                    1 => format!("{}", millis / 100),
                    2 => format!("{:02}", millis / 10),
                    _ => format!("{millis:03}"),
                };
                out.push_str(&frac);
            }
            _ => out.push_str(&pattern[run_start..i]),
        }
    }
    out
}

fn remaining_until(now: DateTime, target: &str) -> f64 {
    let Some(end) = parse_target_datetime(now, target) else {
        return 0.0;
    };
    let now_secs = datetime_to_epoch_secs(now);
    let end_secs = datetime_to_epoch_secs(end);
    (end_secs - now_secs).max(0.0)
}

fn parse_target_datetime(now: DateTime, raw: &str) -> Option<DateTime> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if let Some((year, month, day)) = parts.first().and_then(|token| parse_date(token)) {
        let time_str = parts[1..].join(" ");
        let (hour, minute, second) = if time_str.is_empty() {
            (0, 0, 0)
        } else {
            parse_time(&time_str)?
        };
        return Some(DateTime {
            year,
            month,
            day,
            weekday: 0,
            hour,
            minute,
            second,
            millis: 0,
        });
    }
    let (hour, minute, second) = parse_time(trimmed)?;
    Some(DateTime {
        year: now.year,
        month: now.month,
        day: now.day,
        weekday: now.weekday,
        hour,
        minute,
        second,
        millis: 0,
    })
}

fn parse_date(token: &str) -> Option<(i32, u32, u32)> {
    if let Some((y, rest)) = token.split_once('-') {
        let (m, d) = rest.split_once('-')?;
        return Some((y.parse().ok()?, m.parse().ok()?, d.parse().ok()?));
    }
    if let Some((a, rest)) = token.split_once('/') {
        let (b, c) = rest.split_once('/')?;
        let first: i32 = a.parse().ok()?;
        let second: u32 = b.parse().ok()?;
        let third: i32 = c.parse().ok()?;
        if first > 31 {
            return Some((first, second, third.try_into().ok()?));
        }
        return Some((third, first.try_into().ok()?, second));
    }
    None
}

fn parse_time(raw: &str) -> Option<(u32, u32, u32)> {
    let upper = raw.trim().to_ascii_uppercase();
    let (time_part, am_pm) = if let Some(stripped) = upper.strip_suffix("AM") {
        (stripped.trim(), Some(false))
    } else if let Some(stripped) = upper.strip_suffix("PM") {
        (stripped.trim(), Some(true))
    } else {
        (upper.as_str(), None)
    };
    let mut parts = time_part.split(':');
    let mut hour: u32 = parts.next()?.trim().parse().ok()?;
    let minute: u32 = parts
        .next()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let second: u32 = parts
        .next()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    if let Some(is_pm) = am_pm {
        if hour == 12 {
            hour = if is_pm { 12 } else { 0 };
        } else if is_pm && hour < 12 {
            hour += 12;
        }
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some((hour, minute, second))
}

fn datetime_to_epoch_secs(dt: DateTime) -> f64 {
    let days = days_from_civil(dt.year, dt.month, dt.day);
    (days as f64) * 86_400.0
        + (dt.hour as f64) * 3600.0
        + (dt.minute as f64) * 60.0
        + (dt.second as f64)
        + (dt.millis as f64) / 1000.0
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn month_short(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

fn month_full(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn weekday_short(weekday: u32) -> &'static str {
    match weekday {
        0 => "Sun",
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        6 => "Sat",
        _ => "",
    }
}

fn weekday_full(weekday: u32) -> &'static str {
    match weekday {
        0 => "Sunday",
        1 => "Monday",
        2 => "Tuesday",
        3 => "Wednesday",
        4 => "Thursday",
        5 => "Friday",
        6 => "Saturday",
        _ => "",
    }
}

#[cfg(unix)]
pub fn local_now() -> DateTime {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: isize,
        tm_zone: *const i8,
    }
    unsafe extern "C" {
        fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
    }
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
    let ptr = unsafe { localtime_r(&secs, tm.as_mut_ptr()) };
    if ptr.is_null() {
        return DateTime {
            year: 1970,
            month: 1,
            day: 1,
            weekday: 4,
            hour: 0,
            minute: 0,
            second: 0,
            millis,
        };
    }
    let tm = unsafe { tm.assume_init() };
    DateTime {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1).max(1) as u32,
        day: tm.tm_mday.max(1) as u32,
        weekday: tm.tm_wday.clamp(0, 6) as u32,
        hour: tm.tm_hour.clamp(0, 23) as u32,
        minute: tm.tm_min.clamp(0, 59) as u32,
        second: tm.tm_sec.clamp(0, 59) as u32,
        millis,
    }
}

#[cfg(windows)]
pub fn local_now() -> DateTime {
    #[repr(C)]
    struct SystemTimeWin {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
    }
    let mut st = SystemTimeWin {
        year: 1970,
        month: 1,
        day_of_week: 4,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe { GetLocalTime(&mut st) };
    DateTime {
        year: i32::from(st.year),
        month: u32::from(st.month),
        day: u32::from(st.day),
        weekday: u32::from(st.day_of_week).min(6),
        hour: u32::from(st.hour).min(23),
        minute: u32::from(st.minute).min(59),
        second: u32::from(st.second).min(59),
        millis: u32::from(st.milliseconds).min(999),
    }
}
