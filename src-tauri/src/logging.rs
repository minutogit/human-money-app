use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;

static DEBUG_LOGGING_ENABLED: AtomicBool = AtomicBool::new(false);
static PANIC_HOOK_ONCE: Once = Once::new();

const OWN_LOG_CRATES: &[&str] = &[
    env!("CARGO_CRATE_NAME"),
    "human_money_app",
    "human_money_core",
    "humoco_wot",
    "humoco_proto",
    "humoco_market",
];

pub fn is_debug_logging_enabled() -> bool {
    DEBUG_LOGGING_ENABLED.load(Ordering::Relaxed)
}

pub fn set_debug_logging_enabled(enabled: bool) -> bool {
    DEBUG_LOGGING_ENABLED.store(enabled, Ordering::Relaxed);
    log::info!(
        target: "human_money_app::logging",
        "Session debug logging {}",
        if enabled { "enabled" } else { "disabled" }
    );
    enabled
}

fn is_own_crate_target(target: &str) -> bool {
    OWN_LOG_CRATES.iter().any(|prefix| {
        target
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
    })
}

/// Filters log records so our own crates log `INFO` (or `DEBUG` when session debug mode is active)
/// while noisy third-party dependencies stay capped at `WARN`.
pub fn should_log_record(target: &str, level: log::Level, debug_enabled: bool) -> bool {
    if is_own_crate_target(target) {
        let max_level = if debug_enabled {
            log::Level::Debug
        } else {
            log::Level::Info
        };
        level <= max_level
    } else {
        level <= log::Level::Warn
    }
}

/// Compacts a Rust module target path into a short label for readable log lines.
pub fn compact_target(target: &str) -> &str {
    if target == "human_money_app" || target == env!("CARGO_CRATE_NAME") {
        return "app";
    }
    if let Some(rest) = target
        .strip_prefix("human_money_app::")
        .or_else(|| target.strip_prefix(concat!(env!("CARGO_CRATE_NAME"), "::")))
    {
        let mut rev = rest.rsplit("::");
        let last = rev.next().unwrap_or("app");
        if last == "mod" {
            return rev.next().unwrap_or("app");
        }
        return if last.is_empty() { "app" } else { last };
    }
    target.split("::").next().unwrap_or(target)
}

pub fn format_diagnostics_header(app_version: &str, debug_enabled: bool) -> String {
    format!(
        "# HuMoCo Diagnostics: app=v{} os={} arch={} debug={}\n",
        app_version,
        std::env::consts::OS,
        std::env::consts::ARCH,
        if debug_enabled { "on" } else { "off" }
    )
}

fn parse_log_line_header(line: &str) -> Option<(&str, &str, &str)> {
    let b = line.as_bytes();
    // Format: [YYYY-MM-DD HH:MM:SS][...
    const PATTERN: &[u8; 22] = b"[####-##-## ##:##:##][";
    if b.len() < PATTERN.len() {
        return None;
    }
    for (&byte, &pat) in b[..PATTERN.len()].iter().zip(PATTERN.iter()) {
        let valid = if pat == b'#' {
            byte.is_ascii_digit()
        } else {
            byte == pat
        };
        if !valid {
            return None;
        }
    }
    Some((&line[1..11], &line[12..20], &line[21..]))
}

struct LogGroup<'a> {
    first_date: &'a str,
    first_time: &'a str,
    last_date: &'a str,
    last_time: &'a str,
    rest: &'a str,
    continuations: Vec<&'a str>,
    count: usize,
}

fn flush_group(group: LogGroup<'_>, out_lines: &mut Vec<String>) {
    let header = if group.count == 1 {
        format!("[{} {}]{}", group.first_date, group.first_time, group.rest)
    } else if group.first_date == group.last_date && group.first_time == group.last_time {
        format!(
            "[{} {}]{} (x{})",
            group.first_date, group.first_time, group.rest, group.count
        )
    } else if group.first_date == group.last_date {
        format!(
            "[{} {} .. {}]{} (x{})",
            group.first_date, group.first_time, group.last_time, group.rest, group.count
        )
    } else {
        format!(
            "[{} {} .. {} {}]{} (x{})",
            group.first_date,
            group.first_time,
            group.last_date,
            group.last_time,
            group.rest,
            group.count
        )
    };
    out_lines.push(header);
    for cont in group.continuations {
        out_lines.push(cont.to_string());
    }
}

fn commit_entry<'a>(
    prev: &mut Option<LogGroup<'a>>,
    next: LogGroup<'a>,
    out_lines: &mut Vec<String>,
) {
    if let Some(p) = prev {
        if p.rest == next.rest && p.continuations == next.continuations {
            p.last_date = next.first_date;
            p.last_time = next.first_time;
            p.count += 1;
            return;
        }
    }
    if let Some(finished) = prev.replace(next) {
        flush_group(finished, out_lines);
    }
}

/// Collapses consecutive identical log entries (same level, target, message, and continuation
/// lines) into a single line showing the timestamp span and repeat count `(xN)`.
pub fn compact_consecutive_log_entries(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let ends_with_newline = raw.ends_with('\n');
    let mut out_lines: Vec<String> = Vec::new();
    let mut prev: Option<LogGroup<'_>> = None;
    let mut current: Option<LogGroup<'_>> = None;

    for line in raw.lines() {
        if let Some((date, time, rest)) = parse_log_line_header(line) {
            if let Some(entry) = current.take() {
                commit_entry(&mut prev, entry, &mut out_lines);
            }
            current = Some(LogGroup {
                first_date: date,
                first_time: time,
                last_date: date,
                last_time: time,
                rest,
                continuations: Vec::new(),
                count: 1,
            });
        } else if let Some(entry) = current.as_mut() {
            entry.continuations.push(line);
        } else {
            out_lines.push(line.to_string());
        }
    }

    if let Some(entry) = current.take() {
        commit_entry(&mut prev, entry, &mut out_lines);
    }
    if let Some(finished) = prev.take() {
        flush_group(finished, &mut out_lines);
    }

    let mut result = out_lines.join("\n");
    if ends_with_newline && !out_lines.is_empty() {
        result.push('\n');
    }
    result
}

struct PanicReentrancyGuard;

impl Drop for PanicReentrancyGuard {
    fn drop(&mut self) {
        IN_PANIC_HOOK.with(|flag| flag.set(false));
    }
}

thread_local! {
    static IN_PANIC_HOOK: Cell<bool> = const { Cell::new(false) };
}

/// Installs a global panic hook that records panic location and message into the log file
/// with reentrancy protection, then delegates to the previous panic hook.
pub fn install_panic_hook() {
    PANIC_HOOK_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let already_active = IN_PANIC_HOOK.with(|flag| {
                if flag.get() {
                    true
                } else {
                    flag.set(true);
                    false
                }
            });

            if !already_active {
                let _guard = PanicReentrancyGuard;
                let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
                    *s
                } else if let Some(s) = info.payload().downcast_ref::<String>() {
                    s.as_str()
                } else {
                    "<non-string panic>"
                };
                if let Some(loc) = info.location() {
                    log::error!(
                        target: "human_money_app::panic",
                        "PANIC at {}:{}:{}: {}",
                        loc.file(),
                        loc.line(),
                        loc.column(),
                        msg
                    );
                } else {
                    log::error!(target: "human_money_app::panic", "PANIC: {}", msg);
                }
            }

            prev(info);
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Level;

    struct DebugFlagGuard {
        initial: bool,
    }

    impl DebugFlagGuard {
        fn capture() -> Self {
            Self {
                initial: DEBUG_LOGGING_ENABLED.load(Ordering::Relaxed),
            }
        }
    }

    impl Drop for DebugFlagGuard {
        fn drop(&mut self) {
            DEBUG_LOGGING_ENABLED.store(self.initial, Ordering::Relaxed);
        }
    }

    #[test]
    fn should_log_record_enforces_crate_prefix_boundaries_and_debug_toggle() {
        let crate_fake = format!("{}_fake::module", env!("CARGO_CRATE_NAME"));
        // Own crates (including actual compiled library crate `module_path!()`) obey Info/Debug rules
        for target in [
            env!("CARGO_CRATE_NAME"),
            module_path!(),
            "human_money_app",
            "human_money_app::services::sync_coordinator",
            "human_money_app_lib::services::sync_coordinator",
            "human_money_core::wallet",
            "humoco_wot::graph",
            "humoco_proto::lock",
            "humoco_market::card",
        ] {
            assert!(should_log_record(target, Level::Error, false));
            assert!(should_log_record(target, Level::Warn, false));
            assert!(should_log_record(target, Level::Info, false));
            assert!(!should_log_record(target, Level::Debug, false));
            assert!(!should_log_record(target, Level::Trace, false));

            assert!(should_log_record(target, Level::Debug, true));
            assert!(!should_log_record(target, Level::Trace, true));
        }

        // Prefix boundary: "<crate>_fake" must NOT be treated as an own crate
        for third_party in [
            "reqwest::connect",
            "hyper::proto::h1",
            "tauri::app",
            "human_money_app_fake::module",
            crate_fake.as_str(),
        ] {
            assert!(should_log_record(third_party, Level::Error, false));
            assert!(should_log_record(third_party, Level::Warn, false));
            assert!(!should_log_record(third_party, Level::Info, false));
            assert!(!should_log_record(third_party, Level::Info, true));
            assert!(!should_log_record(third_party, Level::Debug, true));
        }
    }

    #[test]
    fn compact_target_formats_internal_and_external_targets() {
        assert_eq!(compact_target("human_money_app"), "app");
        assert_eq!(compact_target(env!("CARGO_CRATE_NAME")), "app");
        assert_eq!(compact_target(module_path!()), "tests");
        assert_eq!(
            compact_target("human_money_app::services::sync_coordinator"),
            "sync_coordinator"
        );
        assert_eq!(
            compact_target("human_money_app_lib::services::sync_coordinator"),
            "sync_coordinator"
        );
        assert_eq!(
            compact_target("human_money_app_lib::services::post_service::mod"),
            "post_service"
        );
        assert_eq!(
            compact_target("human_money_core::wallet::lifecycle"),
            "human_money_core"
        );
        assert_eq!(compact_target("humoco_wot::graph"), "humoco_wot");
    }

    #[test]
    fn format_diagnostics_header_contains_runtime_summary_without_paths() {
        let header_off = format_diagnostics_header("0.9.1", false);
        assert!(header_off.starts_with("# HuMoCo Diagnostics: app=v0.9.1 "));
        assert!(header_off.contains(&format!("os={}", std::env::consts::OS)));
        assert!(header_off.contains(&format!("arch={}", std::env::consts::ARCH)));
        assert!(header_off.contains("debug=off\n"));
        assert!(!header_off.contains('/'));

        let header_on = format_diagnostics_header("0.9.1", true);
        assert!(header_on.contains("debug=on\n"));
    }

    #[test]
    fn set_debug_logging_enabled_toggles_atomic_flag() {
        let guard = DebugFlagGuard::capture();
        assert_eq!(is_debug_logging_enabled(), guard.initial);
        assert!(set_debug_logging_enabled(true));
        assert!(is_debug_logging_enabled());
        assert!(!set_debug_logging_enabled(false));
        assert!(!is_debug_logging_enabled());
    }

    #[test]
    fn compact_log_entries_preserves_empty_and_single_entries() {
        assert_eq!(compact_consecutive_log_entries(""), "");
        assert_eq!(compact_consecutive_log_entries("\n"), "\n");

        let single = "[2026-12-07 14:01:24][INFO][settings_service] Getting split app config from cache...";
        assert_eq!(compact_consecutive_log_entries(single), single);

        let single_nl = format!("{single}\n");
        assert_eq!(compact_consecutive_log_entries(&single_nl), single_nl);
    }

    #[test]
    fn compact_log_entries_collapses_same_second_same_day_and_cross_day_runs() {
        let same_sec = concat!(
            "[2026-12-07 14:00:00][WARN][sync] retry\n",
            "[2026-12-07 14:00:00][WARN][sync] retry\n",
        );
        assert_eq!(
            compact_consecutive_log_entries(same_sec),
            "[2026-12-07 14:00:00][WARN][sync] retry (x2)\n"
        );

        let same_day = concat!(
            "[2026-12-07 14:01:24][INFO][settings_service] Getting split app config from cache...\n",
            "[2026-12-07 14:01:54][INFO][settings_service] Getting split app config from cache...\n",
            "[2026-12-07 14:02:24][INFO][settings_service] Getting split app config from cache...\n",
        );
        assert_eq!(
            compact_consecutive_log_entries(same_day),
            "[2026-12-07 14:01:24 .. 14:02:24][INFO][settings_service] Getting split app config from cache... (x3)\n"
        );

        let cross_day = concat!(
            "[2026-12-07 23:59:50][WARN][sync] timeout\n",
            "[2026-12-08 00:01:20][WARN][sync] timeout\n",
        );
        assert_eq!(
            compact_consecutive_log_entries(cross_day),
            "[2026-12-07 23:59:50 .. 2026-12-08 00:01:20][WARN][sync] timeout (x2)\n"
        );
    }

    #[test]
    fn compact_log_entries_preserves_chronological_order_when_interrupted() {
        let input = concat!(
            "[2026-12-07 14:01:00][INFO][app] A\n",
            "[2026-12-07 14:01:10][ERROR][app] B\n",
            "[2026-12-07 14:01:20][INFO][app] A\n",
        );
        assert_eq!(compact_consecutive_log_entries(input), input);
    }

    #[test]
    fn compact_log_entries_respects_multiline_continuation_equality() {
        let identical_multiline = concat!(
            "[2026-12-07 14:01:00][ERROR][app] PANIC\n",
            "  at detail line 1\n",
            "[2026-12-07 14:01:05][ERROR][app] PANIC\n",
            "  at detail line 1\n",
        );
        assert_eq!(
            compact_consecutive_log_entries(identical_multiline),
            "[2026-12-07 14:01:00 .. 14:01:05][ERROR][app] PANIC (x2)\n  at detail line 1\n"
        );

        let different_multiline = concat!(
            "[2026-12-07 14:01:00][ERROR][app] Validation failed:\n",
            "  reason A\n",
            "[2026-12-07 14:01:05][ERROR][app] Validation failed:\n",
            "  reason B\n",
        );
        assert_eq!(
            compact_consecutive_log_entries(different_multiline),
            different_multiline
        );
    }

    #[test]
    fn compact_log_entries_handles_non_header_utf8_invalid_timestamps_and_crlf() {
        // Leading unstructured + multi-byte UTF-8 lines must pass through safely without panic.
        let utf8_and_invalid = concat!(
            "unstructured preface\n",
            "[äöü12345678901234567890][INFO][x] msg\n",
            "[äöü12345678901234567890][INFO][x] msg\n",
            "[2026/12/07 14:01:24][INFO][x] bad slash\n",
            "[2026/12/07 14:01:25][INFO][x] bad slash\n",
            "[2026-12-0a 14:01:24][INFO][x] non-digit\n",
            "[2026-12-0a 14:01:25][INFO][x] non-digit\n",
            "[2026-12-07 14:01:24] [INFO][x] missing bracket\n",
            "[2026-12-07 14:01:24]\n",
        );
        assert_eq!(
            compact_consecutive_log_entries(utf8_and_invalid),
            utf8_and_invalid
        );

        // Minimal 22-byte header boundary + CRLF normalization.
        let crlf_min = "[2026-12-07 14:01:24][\r\n[2026-12-07 14:01:25][\r\n";
        assert_eq!(
            compact_consecutive_log_entries(crlf_min),
            "[2026-12-07 14:01:24 .. 14:01:25][ (x2)\n"
        );
    }
}
