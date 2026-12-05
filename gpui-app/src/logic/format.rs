//! Sizes, counts, relative dates and short paths, the way the interface shows them (src/format.ts, es-UY).

/// Base 1024: «0 B», «1,5 KB», «54,6 GB», «238 GB» (no decimals from 100 on).
pub fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".into();
    }
    let mut unit = 0;
    let mut v = bytes as f64;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        return format!("{} B", v.round());
    }
    let mut decimals = if v >= 100.0 { 0 } else { 1 };
    // 1023,96 KB would round to «1.024 KB»: show it as the next unit instead.
    if round_to(v, decimals) >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
        decimals = 1;
    }
    format!("{} {}", format_number(v, decimals), UNITS[unit])
}

const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];

fn round_to(v: f64, decimals: usize) -> f64 {
    format!("{v:.decimals$}").parse().unwrap_or(v)
}

/// `n` with `decimals` decimals (trailing zeros dropped) and thousands always grouped, es-UY: «1.234,5».
fn format_number(n: f64, decimals: usize) -> String {
    let fixed = format!("{n:.decimals$}");
    let (int, frac) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let frac = frac.trim_end_matches('0');
    let mut grouped = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(ch);
    }
    if frac.is_empty() {
        grouped
    } else {
        format!("{grouped},{frac}")
    }
}

/// «896.109»
pub fn format_count(n: u64) -> String {
    format_number(n as f64, 0)
}

/// «hoy», «ayer», «hace 2 días», «hace 1 semana», «hace 5 meses», «hace 3 años». Calendar days, local time.
pub fn format_relative(mtime: i64, now: i64) -> String {
    // Rounding absorbs the 23 or 25 hour days of daylight saving changes.
    let days = ((day_start(now) - day_start(mtime)) as f64 / 86_400.0).round() as i64;
    let plural = |n: i64, one: &str, many: &str| if n == 1 { format!("hace 1 {one}") } else { format!("hace {n} {many}") };
    match days {
        d if d <= 0 => "hoy".into(),
        1 => "ayer".into(),
        d if d < 7 => format!("hace {d} días"),
        d if d < 30 => plural(d / 7, "semana", "semanas"),
        d if d < 365 => plural(d / 30, "mes", "meses"),
        d => plural(d / 365, "año", "años"),
    }
}

/// Local midnight of a unix time, in unix seconds.
fn day_start(unix: i64) -> i64 {
    let t = unix as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }
    tm.tm_hour = 0;
    tm.tm_min = 0;
    tm.tm_sec = 0;
    tm.tm_isdst = -1;
    unsafe { libc::mktime(&mut tm) as i64 }
}

/// The user folder becomes `~`: «/home/usuario/x» → «~/x». Unix paths compare exactly.
pub fn abbreviate_path(dir: &str, home: &str) -> String {
    let h = home.trim_end_matches('/');
    if h.is_empty() {
        return dir.into();
    }
    if dir == h {
        return "~".into();
    }
    match dir.strip_prefix(h) {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => dir.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_one_decimal_below_100_and_none_from_100() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1,5 KB");
        assert_eq!(format_size(58626355200), "54,6 GB");
        assert_eq!(format_size(255550554112), "238 GB");
    }

    #[test]
    fn size_whole_values_drop_the_decimal_and_units_never_show_1024() {
        assert_eq!(format_size(1024), "1 KB");
        assert_eq!(format_size(1024 * 1024 - 1), "1 MB");
        assert_eq!(format_size(2 * 1024u64.pow(4)), "2 TB");
    }

    #[test]
    fn count_groups_thousands_with_dots() {
        assert_eq!(format_count(896109), "896.109");
        assert_eq!(format_count(1234), "1.234");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1500000), "1.500.000");
    }

    /// 2026-11-25 15:00 local time, in unix seconds.
    fn now() -> i64 {
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = 2026 - 1900;
        tm.tm_mon = 10;
        tm.tm_mday = 25;
        tm.tm_hour = 15;
        tm.tm_isdst = -1;
        unsafe { libc::mktime(&mut tm) as i64 }
    }
    const DAY: i64 = 86400;

    #[test]
    fn relative_today_and_yesterday() {
        let now = now();
        assert_eq!(format_relative(now - 60, now), "hoy");
        assert_eq!(format_relative(now + 3600, now), "hoy");
        assert_eq!(format_relative(now - DAY, now), "ayer");
    }

    #[test]
    fn relative_days_weeks_months_and_years() {
        let now = now();
        assert_eq!(format_relative(now - 2 * DAY, now), "hace 2 días");
        assert_eq!(format_relative(now - 6 * DAY, now), "hace 6 días");
        assert_eq!(format_relative(now - 7 * DAY, now), "hace 1 semana");
        assert_eq!(format_relative(now - 21 * DAY, now), "hace 3 semanas");
        assert_eq!(format_relative(now - 31 * DAY, now), "hace 1 mes");
        assert_eq!(format_relative(now - 155 * DAY, now), "hace 5 meses");
        assert_eq!(format_relative(now - 366 * DAY, now), "hace 1 año");
        assert_eq!(format_relative(now - 3 * 366 * DAY, now), "hace 3 años");
    }

    #[test]
    fn abbreviate_replaces_the_user_folder() {
        let home = "/home/usuario";
        assert_eq!(abbreviate_path("/home/usuario/Escritorio", home), "~/Escritorio");
        assert_eq!(abbreviate_path("/home/usuario", home), "~");
        assert_eq!(abbreviate_path("/home/usuario/Escritorio", "/home/usuario/"), "~/Escritorio");
    }

    #[test]
    fn abbreviate_leaves_other_paths_alone() {
        let home = "/home/usuario";
        assert_eq!(abbreviate_path("/home/usuario2/Escritorio", home), "/home/usuario2/Escritorio");
        assert_eq!(abbreviate_path("/home/USUARIO/x", home), "/home/USUARIO/x", "Unix paths compare exactly");
        assert_eq!(abbreviate_path("/media/Fotos", home), "/media/Fotos");
        assert_eq!(abbreviate_path("/home/usuario/x", ""), "/home/usuario/x");
    }
}
