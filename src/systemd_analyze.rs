// SPDX-License-Identifier: GPL-3.0-or-later
//! Real `systemd-analyze` backend: runs the system tool and parses
//! its output into structured boot timing data.

use std::process::Command;
use std::time::Duration;

/// One unit's contribution to boot time (from `systemd-analyze blame`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameEntry {
    pub unit: String,
    pub duration: Duration,
}

/// Parsed `systemd-analyze` summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootSummary {
    pub total: Duration,
    /// Firmware→loader handoff time, when reported.
    pub firmware: Option<Duration>,
    pub loader: Option<Duration>,
    pub kernel: Option<Duration>,
    pub initrd: Option<Duration>,
    pub userspace: Option<Duration>,
}

/// One line of `systemd-analyze critical-chain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainEntry {
    pub unit: String,
    /// Time the unit became active/started (the `@` value).
    pub active_at: Option<Duration>,
    /// Time the unit itself took to start (the `+` value).
    pub took: Option<Duration>,
}

#[derive(Debug)]
pub enum AnalyzeError {
    Io(std::io::Error),
    Failed(String),
    Parse(String),
}

impl std::fmt::Display for AnalyzeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Failed(m) => write!(f, "systemd-analyze failed: {m}"),
            Self::Parse(m) => write!(f, "parse error: {m}"),
        }
    }
}

impl std::error::Error for AnalyzeError {}

impl From<std::io::Error> for AnalyzeError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

fn bin() -> String {
    std::env::var("SIGMAOS_SYSTEMD_ANALYZE").unwrap_or_else(|_| "systemd-analyze".into())
}

/// Whether systemd-analyze is available.
pub fn available() -> bool {
    Command::new(bin())
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn run(args: &[&str]) -> Result<String, AnalyzeError> {
    let out = Command::new(bin()).args(args).output()?;
    if !out.status.success() {
        return Err(AnalyzeError::Failed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Parse a duration token like "1.234s", "250ms", "2min", "500us".
pub fn parse_duration_token(s: &str) -> Option<Duration> {
    let (num, unit) = s.split_at(s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len()));
    let v: f64 = num.parse().ok()?;
    let ms = match unit {
        "ns" => return Some(Duration::from_nanos(v as u64)),
        "us" => return Some(Duration::from_micros(v as u64)),
        "ms" => v,
        "s" => v * 1000.0,
        "min" => v * 60_000.0,
        "h" => v * 3_600_000.0,
        _ => return None,
    };
    Some(Duration::from_millis(ms as u64))
}

/// `systemd-analyze blame` → per-unit durations, in printed order.
pub fn blame() -> Result<Vec<BlameEntry>, AnalyzeError> {
    parse_blame(&run(&["blame"])?)
}

/// Parse `systemd-analyze blame` output: `  1.234s unit.service`.
pub fn parse_blame(text: &str) -> Result<Vec<BlameEntry>, AnalyzeError> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let mut it = t.splitn(2, char::is_whitespace);
        let dur_s = it.next().unwrap_or("");
        let unit = it.next().unwrap_or("").trim();
        if unit.is_empty() {
            continue;
        }
        let dur = parse_duration_token(dur_s)
            .ok_or_else(|| AnalyzeError::Parse(format!("bad duration '{dur_s}'")))?;
        out.push(BlameEntry {
            unit: unit.to_string(),
            duration: dur,
        });
    }
    Ok(out)
}

/// `systemd-analyze` → boot phase breakdown.
pub fn summary() -> Result<BootSummary, AnalyzeError> {
    parse_summary(&run(&[])?)
}

/// Scan backwards from `pos` for the duration token preceding it.
fn duration_before(text: &str, pos: usize) -> Option<Duration> {
    let before = text[..pos].trim_end();
    // Strip a trailing '+' separator.
    let before = before.strip_suffix('+').unwrap_or(before).trim_end();
    // Duration token = trailing run of [0-9.] + unit letters.
    let start = before
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c.is_ascii_alphabetic()))
        .map(|i| i + 1)
        .unwrap_or(0);
    let tok = &before[start..];
    if tok.is_empty() || !tok.chars().next()?.is_ascii_digit() {
        return None;
    }
    parse_duration_token(tok)
}

/// Parse `systemd-analyze` summary:
/// `Startup finished in 4.812s (firmware) + 96ms (loader) + ... = 9.624s`
pub fn parse_summary(text: &str) -> Result<BootSummary, AnalyzeError> {
    let mut s = BootSummary {
        total: Duration::ZERO,
        firmware: None,
        loader: None,
        kernel: None,
        initrd: None,
        userspace: None,
    };
    // Total: "= 9.624s" at end of the startup line.
    for line in text.lines() {
        if let Some(eq) = line.rfind("= ") {
            let tail = line[eq + 2..].trim();
            if let Some(d) = parse_duration_token(tail.trim_end_matches('.')) {
                s.total = d;
            }
        }
        if !line.contains("Startup finished") {
            continue;
        }
        // Each "(name)" is preceded by its duration.
        let mut rest = line;
        while let Some(open) = rest.find('(') {
            let Some(close_rel) = rest[open..].find(')') else {
                break;
            };
            let name = rest[open + 1..open + close_rel].trim().to_string();
            // duration before the '(' within the whole line: use the
            // text preceding this '(' occurrence.
            let prefix_len = line.len() - rest.len() + open;
            if let Some(d) = duration_before(line, prefix_len) {
                match name.as_str() {
                    "firmware" => s.firmware = Some(d),
                    "loader" => s.loader = Some(d),
                    "kernel" => s.kernel = Some(d),
                    "initrd" => s.initrd = Some(d),
                    "userspace" => s.userspace = Some(d),
                    _ => {}
                }
            }
            rest = &rest[open + close_rel + 1..];
        }
    }
    Ok(s)
}

/// `systemd-analyze critical-chain` → ordered chain entries.
pub fn critical_chain() -> Result<Vec<ChainEntry>, AnalyzeError> {
    parse_critical_chain(&run(&["critical-chain"])?)
}

/// Parse critical-chain lines. Format per systemd docs:
/// `unit.service @ 5.678s` (activation time) and `+ 1.234s` (own time).
/// Tree-drawing chars prefix the line.
pub fn parse_critical_chain(text: &str) -> Result<Vec<ChainEntry>, AnalyzeError> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if t.is_empty() || t.starts_with("The time") {
            continue;
        }
        // Unit name = first token.
        let unit_end = t.find(char::is_whitespace).unwrap_or(t.len());
        let unit = t[..unit_end].trim_end_matches(':').to_string();
        if unit.is_empty() {
            continue;
        }
        let mut active_at = None;
        let mut took = None;
        let mut pending: Option<char> = None;
        for tok in t[unit_end..].split_whitespace() {
            // Detached marker: "@" or "+" followed by the duration token.
            if pending.is_none() && (tok == "@" || tok == "+") {
                pending = tok.chars().next();
                continue;
            }
            if let Some(v) = tok.strip_prefix('@') {
                if !v.is_empty() {
                    if let Some(d) = parse_duration_token(v) {
                        active_at = Some(d);
                    }
                }
            } else if let Some(v) = tok.strip_prefix('+') {
                if !v.is_empty() {
                    if let Some(d) = parse_duration_token(v) {
                        took = Some(d);
                    }
                }
            } else if let Some(marker) = pending.take() {
                if let Some(d) = parse_duration_token(tok) {
                    if marker == '@' {
                        active_at = Some(d);
                    } else {
                        took = Some(d);
                    }
                }
            }
        }
        if active_at.is_none() && took.is_none() {
            continue;
        }
        out.push(ChainEntry {
            unit,
            active_at,
            took,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_duration_token() {
        assert_eq!(
            parse_duration_token("1.234s"),
            Some(Duration::from_millis(1234))
        );
        assert_eq!(
            parse_duration_token("250ms"),
            Some(Duration::from_millis(250))
        );
        assert_eq!(parse_duration_token("2min"), Some(Duration::from_secs(120)));
        assert_eq!(
            parse_duration_token("500us"),
            Some(Duration::from_micros(500))
        );
        assert_eq!(parse_duration_token("bogus"), None);
    }

    #[test]
    fn test_parse_blame() {
        let text = "  1.234s NetworkManager.service\n  2.500s systemd-journald.service\n";
        let v = parse_blame(text).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].unit, "NetworkManager.service");
        assert_eq!(v[0].duration, Duration::from_millis(1234));
    }

    #[test]
    fn test_parse_summary() {
        let text = "Startup finished in 4.812s (firmware) + 96ms (loader) + 3.210s (kernel) + 456ms (initrd) + 1.050s (userspace) = 9.624s\n";
        let s = parse_summary(text).unwrap();
        assert_eq!(s.firmware, Some(Duration::from_millis(4812)));
        assert_eq!(s.loader, Some(Duration::from_millis(96)));
        assert_eq!(s.kernel, Some(Duration::from_millis(3210)));
        assert_eq!(s.initrd, Some(Duration::from_millis(456)));
        assert_eq!(s.userspace, Some(Duration::from_millis(1050)));
        assert_eq!(s.total, Duration::from_millis(9624));
    }

    #[test]
    fn test_parse_critical_chain() {
        let text =
            "The time when unit became active or started is printed after the \"@\" character.\n\
                    The time the unit took to start is printed after the \"+\" character.\n\
                    graphical.target @ 5.123s\n\
                    └─multi-user.target @ 5.100s\n\
                    \x20 └─foo.service @ 1.234s + 250ms\n";
        let v = parse_critical_chain(text).unwrap();
        assert_eq!(v.len(), 3);
        assert_eq!(v[2].unit, "foo.service");
        assert_eq!(v[2].active_at, Some(Duration::from_millis(1234)));
        assert_eq!(v[2].took, Some(Duration::from_millis(250)));
        assert_eq!(v[0].unit, "graphical.target");
    }
}
