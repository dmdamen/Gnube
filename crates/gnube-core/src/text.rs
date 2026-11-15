//! Numbers as people read them.

/// `65` → `1:05`, `3725` → `1:02:05`.
pub fn duration(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// `1536` → `1.5 KB` (decimal units, like GNOME Files).
pub fn bytes(n: u64) -> String {
    match n {
        1 => "1 byte".into(),
        0..1000 => format!("{n} bytes"),
        _ => scaled(n, &["KB", "MB", "GB", "TB"], " "),
    }
}

/// `1_234_567` → `1.2M views`.
pub fn views(n: u64) -> String {
    match n {
        1 => "1 view".into(),
        0..1000 => format!("{n} views"),
        _ => format!("{} views", scaled(n, &["K", "M", "B"], "")),
    }
}

/// `n` (at least 1000) in the largest unit that keeps it at or above 1.
fn scaled(n: u64, units: &[&str], gap: &str) -> String {
    let mut value = n as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < units.len() {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1}{gap}{}", units[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration(0), "0:00");
        assert_eq!(duration(65), "1:05");
        assert_eq!(duration(600), "10:00");
        assert_eq!(duration(3725), "1:02:05");
    }

    #[test]
    fn byte_sizes() {
        assert_eq!(bytes(999), "999 bytes");
        assert_eq!(bytes(1), "1 byte");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(12_300_000), "12.3 MB");
        assert_eq!(bytes(4_000_000_000), "4.0 GB");
    }

    #[test]
    fn view_counts() {
        assert_eq!(views(1), "1 view");
        assert_eq!(views(999), "999 views");
        assert_eq!(views(1_500), "1.5K views");
        assert_eq!(views(1_234_567), "1.2M views");
        assert_eq!(views(3_000_000_000), "3.0B views");
    }
}
