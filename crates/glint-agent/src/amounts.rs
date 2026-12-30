//! How the chat writes a time and a number of tokens.

use glint_platform::num::saturate;

/// A token count as the chat writes it: "148k", "1.2M", "950".
pub fn short_tokens(tokens: u64) -> String {
    match tokens {
        t if t >= 1_000_000 => {
            let m = t as f64 / 1_000_000.;
            if m >= 10. || (m * 10.).round() % 10. == 0. {
                format!("{}M", saturate::<u64>(m.round()))
            } else {
                format!("{m:.1}M")
            }
        }
        t if t >= 1_000 => format!("{}k", saturate::<u64>((t as f64 / 1000.).round())),
        t => t.to_string(),
    }
}

/// "5s", "2m 4s", "1h 3m".
pub fn format_duration(duration: std::time::Duration) -> String {
    let seconds = duration.as_secs();
    match seconds {
        0..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}
