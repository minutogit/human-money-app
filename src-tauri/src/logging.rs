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
}
