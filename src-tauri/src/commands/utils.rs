use crate::models::{FrontendError, MnemonicLanguage, VoucherStandardInfo};
use crate::services::common::BUNDLED_VOUCHER_STANDARD_ENTRIES;
use crate::services::fs_helpers::{is_safe_filename_component, read_regular_file_bounded};
use crate::state::AppState;
use human_money_core::app_service::AppService;
use human_money_core::models::voucher_standard_definition::VoucherStandardDefinition;
use log::{debug, error, info, warn};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use tauri::Manager;

const MAX_STANDARD_TOML_BYTES: usize = 1024 * 1024;
const MAX_FRONTEND_LOG_MESSAGE_CHARS: usize = 2048;
const MAX_LATEST_LOGS_BYTES: usize = 512 * 1024;

#[tauri::command]
pub fn generate_mnemonic(
    word_count: u32,
    language: MnemonicLanguage,
) -> Result<String, FrontendError> {
    info!(
        "Generating a new {}-word mnemonic in language {:?}",
        word_count, language
    );
    let core_language = language.into();
    AppService::generate_mnemonic(word_count, core_language).map_err(FrontendError::from)
}

#[tauri::command]
pub fn validate_mnemonic(
    mnemonic: String,
    language: MnemonicLanguage,
) -> Result<(), FrontendError> {
    debug!("Validating mnemonic with language {:?}...", language);
    let core_language = language.into();
    AppService::validate_mnemonic(&mnemonic, core_language).map_err(FrontendError::from)
}

fn write_atomic_standard_toml(target_path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create standard directory: {}", e))?;
    }
    let tmp_path = target_path.with_extension(format!("toml.tmp.{}", uuid::Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed to write standard file: {}", e));
    }
    if let Err(e) = fs::rename(&tmp_path, target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed to install standard file: {}", e));
    }
    Ok(())
}

/// Seeds bundled standards on first run (`standards_dir` missing/empty) and safely updates
/// **only already-installed** bundled standards in-place when `logic_hash` matches and
/// `bundled.mutable.revision > installed.mutable.revision`. Explicitly deleted standards are
/// never recreated, and higher local revisions are never downgraded.
pub(crate) fn sync_bundled_standards_in_dir(
    standards_dir: &Path,
    bundled: &[(&str, &str)],
) -> Result<(), String> {
    let dir_exists = standards_dir.exists();
    let mut installed_by_uuid: HashMap<String, (std::path::PathBuf, String, u64)> = HashMap::new();
    let mut has_any_standard = false;

    if dir_exists {
        let entries = fs::read_dir(standards_dir).map_err(|e| {
            format!(
                "Could not read existing standards directory '{}': {}",
                standards_dir.display(),
                e
            )
        })?;
        for entry in entries.flatten() {
            let sub_path = entry.path();
            if !fs::symlink_metadata(&sub_path).is_ok_and(|m| m.file_type().is_dir()) {
                continue;
            }
            let toml_path = sub_path.join("standard.toml");
            if !toml_path.is_file() {
                continue;
            }
            has_any_standard = true;
            if let Ok(bytes) = read_regular_file_bounded(&toml_path, MAX_STANDARD_TOML_BYTES) {
                if let Ok(raw) = String::from_utf8(bytes) {
                    if let Ok((def, logic_hash)) = VoucherStandardDefinition::from_toml(&raw) {
                        installed_by_uuid.insert(
                            def.immutable.identity.uuid.clone(),
                            (toml_path, logic_hash, def.mutable.revision),
                        );
                    }
                }
            }
        }
    }

    if !dir_exists || !has_any_standard {
        fs::create_dir_all(standards_dir)
            .map_err(|e| format!("Failed to create standards directory in app data: {}", e))?;
        for &(slug, raw_toml) in bundled {
            if !is_safe_filename_component(slug) {
                continue;
            }
            write_atomic_standard_toml(&standards_dir.join(slug).join("standard.toml"), raw_toml)?;
        }
        return Ok(());
    }

    for &(_slug, raw_toml) in bundled {
        let Ok((bundled_def, bundled_logic_hash)) = VoucherStandardDefinition::from_toml(raw_toml)
        else {
            continue;
        };
        let uuid = &bundled_def.immutable.identity.uuid;
        if let Some((installed_path, installed_logic_hash, installed_rev)) =
            installed_by_uuid.get(uuid)
        {
            if *installed_logic_hash == bundled_logic_hash
                && bundled_def.mutable.revision > *installed_rev
            {
                write_atomic_standard_toml(installed_path, raw_toml)?;
            }
        }
    }

    Ok(())
}

#[tauri::command]
pub fn get_voucher_standards(
    app: tauri::AppHandle,
) -> Result<Vec<VoucherStandardInfo>, FrontendError> {
    debug!("Loading voucher standards from app data directory");

    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| FrontendError::from(e.to_string()))?;
    let standards_dir_in_data = app_data_dir.join("voucher_standards");

    sync_bundled_standards_in_dir(&standards_dir_in_data, BUNDLED_VOUCHER_STANDARD_ENTRIES)
        .map_err(FrontendError::from)?;

    let standards = load_voucher_standards_from_dir(&standards_dir_in_data)?;

    debug!(
        "Loaded {} voucher standard(s): {:?}",
        standards.len(),
        standards.iter().map(|s| &s.id).collect::<Vec<_>>()
    );
    Ok(standards)
}

pub(crate) fn load_voucher_standards_from_dir(
    standards_dir_in_data: &Path,
) -> Result<Vec<VoucherStandardInfo>, FrontendError> {
    let mut standards = Vec::new();
    let entries = fs::read_dir(standards_dir_in_data).map_err(|e| {
        FrontendError::from(format!(
            "Failed to read standards directory '{}': {}",
            standards_dir_in_data.display(),
            e
        ))
    })?;

    for entry in entries.flatten() {
        let path = entry.path();
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_dir()) {
            continue;
        }
        let Some(standard_id) = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_string)
        else {
            warn!("Skipping non-UTF-8 standard directory");
            continue;
        };
        if !is_safe_filename_component(&standard_id) {
            warn!("Skipping unsafe standard directory ID: '{}'", standard_id);
            continue;
        }
        let toml_path = path.join("standard.toml");
        if matches!(
            fs::symlink_metadata(&toml_path),
            Err(ref e) if e.kind() == std::io::ErrorKind::NotFound
        ) {
            continue;
        }
        let bytes = match read_regular_file_bounded(&toml_path, MAX_STANDARD_TOML_BYTES) {
            Ok(b) => b,
            Err(e) => {
                warn!(
                    "Skipping unreadable standard '{}': {}",
                    standard_id, e.message
                );
                continue;
            }
        };
        let content = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => {
                warn!("Skipping non-UTF-8 standard '{}': {}", standard_id, e);
                continue;
            }
        };
        let display_name = match human_money_core::models::voucher_standard_definition::VoucherStandardDefinition::from_toml(&content) {
            Ok((def, _)) => def.immutable.identity.name.clone(),
            Err(e) => {
                warn!("Skipping unparseable standard TOML for '{}': {}", standard_id, e);
                continue;
            }
        };

        standards.push(VoucherStandardInfo {
            id: standard_id,
            display_name,
            content,
        });
    }

    standards.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(standards)
}

#[tauri::command]
pub fn get_bip39_wordlist(language: MnemonicLanguage) -> Vec<&'static str> {
    debug!(
        "Fetching BIP-39 wordlist for language {:?} for frontend.",
        language
    );
    let core_language = language.into();
    AppService::get_mnemonic_wordlist(core_language)
}

pub(crate) fn sanitize_frontend_log_message(message: &str) -> String {
    message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_FRONTEND_LOG_MESSAGE_CHARS)
        .collect()
}

#[tauri::command]
pub async fn log_to_backend(level: String, message: String) -> Result<(), FrontendError> {
    let sanitized = sanitize_frontend_log_message(&message);
    match level.as_str() {
        "debug" => debug!("[Frontend]: {}", sanitized),
        "info" => info!("[Frontend]: {}", sanitized),
        "warn" => warn!("[Frontend]: {}", sanitized),
        "error" => error!("[Frontend]: {}", sanitized),
        _ => info!("[Frontend]: {}", sanitized),
    }
    Ok(())
}

#[tauri::command]
pub fn get_local_instance_id(app: tauri::AppHandle) -> Result<String, FrontendError> {
    crate::services::fs_helpers::resolve_or_create_local_instance_id(&app)
        .map_err(FrontendError::from)
}

fn read_log_tail_bounded_with_truncation(
    log_file_path: &Path,
    max_bytes: usize,
) -> Result<(String, bool), FrontendError> {
    let meta = match fs::symlink_metadata(log_file_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((String::new(), false)),
        Err(e) => {
            return Err(FrontendError::from(format!(
                "Failed to inspect log file: {}",
                e
            )))
        }
    };
    if !meta.file_type().is_file() {
        return Err(FrontendError::from(
            "Log file path is not a regular file".to_string(),
        ));
    }

    let mut file = fs::File::open(log_file_path)
        .map_err(|e| FrontendError::from(format!("Failed to read log file: {}", e)))?;
    let file_len = meta.len();
    let max_u64 = max_bytes as u64;
    let truncated = max_u64 > 0 && file_len > max_u64;
    if truncated {
        file.seek(SeekFrom::Start(file_len - max_u64))
            .map_err(|e| FrontendError::from(format!("Failed to seek log file: {}", e)))?;
    }

    let mut buf = Vec::new();
    file.take(max_u64.max(1))
        .read_to_end(&mut buf)
        .map_err(|e| FrontendError::from(format!("Failed to read log file: {}", e)))?;
    if max_bytes == 0 {
        return Ok((String::new(), file_len > 0));
    }

    let mut start = 0usize;
    if truncated {
        // Advance past any partial leading UTF-8 continuation bytes.
        while start < buf.len() && (buf[start] & 0b1100_0000) == 0b1000_0000 {
            start += 1;
        }
    }
    let text = String::from_utf8_lossy(&buf[start..]);
    if truncated {
        if let Some(nl_pos) = text.find('\n') {
            return Ok((text[nl_pos + 1..].to_string(), true));
        }
    }
    Ok((text.into_owned(), truncated))
}

pub(crate) fn read_log_tail_bounded(
    log_file_path: &Path,
    max_bytes: usize,
) -> Result<String, FrontendError> {
    read_log_tail_bounded_with_truncation(log_file_path, max_bytes).map(|(text, _)| text)
}

pub(crate) fn read_combined_log_tail_bounded(
    log_dir: &Path,
    base_name: &str,
    max_bytes: usize,
) -> Result<String, FrontendError> {
    if max_bytes == 0 {
        return Ok(String::new());
    }

    let active_path = log_dir.join(format!("{base_name}.log"));
    let (active_tail, active_truncated) =
        read_log_tail_bounded_with_truncation(&active_path, max_bytes)?;
    if active_truncated || active_tail.len() >= max_bytes {
        return Ok(active_tail);
    }

    let prefix = format!("{base_name}_");
    let mut rotated_candidates: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(log_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if let Some(suffix) = name
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(".log"))
            {
                if !suffix.is_empty() {
                    rotated_candidates.push((suffix.to_string(), path));
                }
            }
        }
    }
    rotated_candidates.sort_by(|a, b| a.0.cmp(&b.0));

    let Some((_, newest_rotated)) = rotated_candidates.pop() else {
        return Ok(active_tail);
    };

    if active_tail.is_empty() {
        return read_log_tail_bounded(&newest_rotated, max_bytes);
    }

    let remaining = max_bytes
        .saturating_sub(active_tail.len())
        .saturating_sub(1);
    if remaining == 0 {
        return Ok(active_tail);
    }
    let rotated_tail = read_log_tail_bounded(&newest_rotated, remaining)?;
    if rotated_tail.is_empty() {
        return Ok(active_tail);
    }

    let mut combined = String::with_capacity(rotated_tail.len() + active_tail.len() + 1);
    combined.push_str(&rotated_tail);
    if !rotated_tail.ends_with('\n') {
        combined.push('\n');
    }
    combined.push_str(&active_tail);
    Ok(combined)
}

#[tauri::command]
pub fn get_latest_logs(app: tauri::AppHandle) -> Result<String, FrontendError> {
    let log_dir = app
        .path()
        .app_log_dir()
        .map_err(|e| FrontendError::from(e.to_string()))?;
    let body = read_combined_log_tail_bounded(&log_dir, "human_money_app", MAX_LATEST_LOGS_BYTES)?;
    if body.is_empty() {
        return Ok(String::new());
    }
    let header = crate::logging::format_diagnostics_header(
        &app.package_info().version.to_string(),
        crate::logging::is_debug_logging_enabled(),
    );
    let compacted = crate::logging::compact_consecutive_log_entries(&body);
    Ok(format!("{}{}", header, compacted))
}

#[tauri::command]
pub fn get_debug_logging() -> bool {
    crate::logging::is_debug_logging_enabled()
}

#[tauri::command]
pub fn set_debug_logging(enabled: bool) -> bool {
    crate::logging::set_debug_logging_enabled(enabled)
}

pub(crate) fn peek_startup_launch_items_from_state(
    state: &AppState,
) -> Result<Vec<String>, FrontendError> {
    let guard = state
        .startup_launch_items
        .lock()
        .map_err(|_| FrontendError::from("Startup launch items unavailable".to_string()))?;
    Ok(guard.clone())
}

pub(crate) fn ack_startup_launch_item_from_state(
    state: &AppState,
    item: &str,
) -> Result<bool, FrontendError> {
    let mut guard = state
        .startup_launch_items
        .lock()
        .map_err(|_| FrontendError::from("Startup launch items unavailable".to_string()))?;
    if let Some(pos) = guard.iter().position(|existing| existing == item) {
        guard.remove(pos);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub fn peek_startup_launch_items(
    state: tauri::State<AppState>,
) -> Result<Vec<String>, FrontendError> {
    peek_startup_launch_items_from_state(&state)
}

#[tauri::command]
pub fn ack_startup_launch_item(
    item: String,
    state: tauri::State<AppState>,
) -> Result<bool, FrontendError> {
    ack_startup_launch_item_from_state(&state, &item)
}

#[cfg(test)]
mod launch_queue_tests {
    use super::{ack_startup_launch_item_from_state, peek_startup_launch_items_from_state};
    use crate::services::fs_helpers::TempDirGuard;
    use crate::test_support::{create_test_state, setup_test_app, temp_test_dir, ALICE_PHRASE};

    #[test]
    fn h9_peek_is_non_destructive_and_ack_removes_first_matching_fifo_item() {
        let dir_guard = TempDirGuard(temp_test_dir("h9_launch_queue"));
        let service = setup_test_app(&dir_guard.0, "Alice", ALICE_PHRASE, "pw123");
        let state = create_test_state(service);
        {
            let mut guard = state.startup_launch_items.lock().unwrap();
            *guard = vec![
                "humoco://pay?to=did:key:zAlice".to_string(),
                "/tmp/payment.transfer".to_string(),
            ];
        }

        // Peeking twice never clears the pending launch queue
        let first_peek = peek_startup_launch_items_from_state(&state).unwrap();
        let second_peek = peek_startup_launch_items_from_state(&state).unwrap();
        assert_eq!(first_peek.len(), 2);
        assert_eq!(first_peek, second_peek);

        // Acking removes only the acknowledged item in FIFO order
        assert!(ack_startup_launch_item_from_state(&state, &first_peek[0]).unwrap());
        assert!(!ack_startup_launch_item_from_state(&state, &first_peek[0]).unwrap());
        assert_eq!(
            peek_startup_launch_items_from_state(&state).unwrap(),
            vec!["/tmp/payment.transfer".to_string()]
        );

        assert!(ack_startup_launch_item_from_state(&state, "/tmp/payment.transfer").unwrap());
        assert!(peek_startup_launch_items_from_state(&state)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn s11_f7_standards_isolation_log_sanitization_and_bounded_tail() {
        let dir_guard = TempDirGuard(temp_test_dir("s11_f7_utils"));
        let dir = &dir_guard.0;
        let valid_toml = include_str!("../../../voucher_standards/minuto_v1/standard.toml");

        std::fs::create_dir_all(dir.join("zeta_std")).unwrap();
        std::fs::write(dir.join("zeta_std/standard.toml"), valid_toml).unwrap();

        std::fs::create_dir_all(dir.join("alpha_std")).unwrap();
        std::fs::write(dir.join("alpha_std/standard.toml"), valid_toml).unwrap();

        std::fs::create_dir_all(dir.join("broken_std")).unwrap();
        std::fs::write(dir.join("broken_std/standard.toml"), b"\xff\xfe\xfd").unwrap();

        std::fs::create_dir_all(dir.join("corrupt_toml")).unwrap();
        std::fs::write(dir.join("corrupt_toml/standard.toml"), "not = [valid").unwrap();

        std::fs::create_dir_all(dir.join("oversized_std")).unwrap();
        std::fs::write(
            dir.join("oversized_std/standard.toml"),
            vec![b'a'; super::MAX_STANDARD_TOML_BYTES + 64],
        )
        .unwrap();

        let loaded = super::load_voucher_standards_from_dir(dir).unwrap();
        let ids: Vec<&str> = loaded.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["alpha_std", "zeta_std"]);

        // Log message sanitization strips control/newlines and caps to 2048 chars
        let dirty = format!("ok\r\n[FAKE]: forged\x07 {}", "ä".repeat(2500));
        let clean = super::sanitize_frontend_log_message(&dirty);
        assert!(!clean.contains('\r'));
        assert!(!clean.contains('\n'));
        assert!(!clean.contains('\x07'));
        assert_eq!(clean.chars().count(), super::MAX_FRONTEND_LOG_MESSAGE_CHARS);

        // Log tail reading caps bytes cleanly on multi-byte lines
        let log_path = dir.join("app.log");
        let line = format!("LINE {}\n", "ä".repeat(400));
        let mut big = String::new();
        while big.len() < 1024 * 1024 {
            big.push_str(&line);
        }
        std::fs::write(&log_path, &big).unwrap();
        let tail = super::read_log_tail_bounded(&log_path, super::MAX_LATEST_LOGS_BYTES).unwrap();
        assert!(tail.len() <= super::MAX_LATEST_LOGS_BYTES);
        assert!(tail.ends_with(&line));
        assert!(tail.starts_with("LINE "));

        #[cfg(unix)]
        {
            let link_path = dir.join("link.log");
            std::os::unix::fs::symlink(&log_path, &link_path).unwrap();
            let link_err = super::read_log_tail_bounded(&link_path, super::MAX_LATEST_LOGS_BYTES)
                .expect_err("Symlink log path must be rejected");
            assert_eq!(link_err.message, "Log file path is not a regular file");
        }
    }

    #[test]
    fn test_read_log_tail_bounded_edge_cases() {
        let dir_guard = TempDirGuard(temp_test_dir("utils_read_log_tail_edges"));
        let dir = &dir_guard.0;

        assert_eq!(
            super::read_log_tail_bounded(&dir.join("missing.log"), 1024).unwrap(),
            ""
        );

        let dir_err = super::read_log_tail_bounded(dir, 1024)
            .expect_err("Directory path must be rejected as non-regular file");
        assert_eq!(dir_err.message, "Log file path is not a regular file");

        let exact_path = dir.join("exact.log");
        let content = "first\nsecond\n";
        std::fs::write(&exact_path, content).unwrap();
        assert_eq!(super::read_log_tail_bounded(&exact_path, 0).unwrap(), "");
        assert_eq!(
            super::read_log_tail_bounded(&exact_path, content.len()).unwrap(),
            content
        );

        let not_dir_err = super::read_log_tail_bounded(&exact_path.join("child.log"), 1024)
            .expect_err("Path under a regular file must fail metadata inspection");
        assert!(
            not_dir_err
                .message
                .starts_with("Failed to inspect log file:"),
            "unexpected error: {}",
            not_dir_err.message
        );

        // Slice offset lands inside a 2-byte 'ä' sequence before "\ntail\n".
        let utf8_path = dir.join("utf8.log");
        let utf8_body = format!("prefix\n{}\ntail\n", "ä".repeat(10));
        std::fs::write(&utf8_path, utf8_body.as_bytes()).unwrap();
        let tail_len = "\ntail\n".len();
        let cropped = super::read_log_tail_bounded(&utf8_path, tail_len + 3).unwrap();
        assert_eq!(cropped, "tail\n");

        // Without '\n', leading UTF-8 continuation bytes after seek must still be dropped.
        let no_nl_path = dir.join("utf8_no_nl.log");
        std::fs::write(&no_nl_path, "ä".repeat(5).as_bytes()).unwrap();
        let no_nl_cropped = super::read_log_tail_bounded(&no_nl_path, 5).unwrap();
        assert_eq!(no_nl_cropped, "ää");
    }

    #[test]
    fn test_read_combined_log_tail_bounded_merges_newest_rotated_file_and_ignores_symlinks() {
        let dir_guard = TempDirGuard(temp_test_dir("utils_combined_log_tail"));
        let dir = &dir_guard.0;

        assert_eq!(
            super::read_combined_log_tail_bounded(dir, "human_money_app", 256).unwrap(),
            ""
        );

        let older_rotated = dir.join("human_money_app_2026-11-28_09-00-00.log");
        let newer_rotated = dir.join("human_money_app_2026-11-28_10-00-00.log");
        let active = dir.join("human_money_app.log");
        std::fs::write(&older_rotated, "OLD_ENTRY\n").unwrap();
        std::fs::write(&newer_rotated, "ROTATED_1\nROTATED_2\n").unwrap();
        std::fs::write(&active, "ACTIVE_1\n").unwrap();

        #[cfg(unix)]
        {
            let link_rotated = dir.join("human_money_app_9999-12-31_23-59-59.log");
            std::os::unix::fs::symlink(&older_rotated, &link_rotated).unwrap();
        }

        let combined = super::read_combined_log_tail_bounded(dir, "human_money_app", 64).unwrap();
        assert!(combined.contains("ROTATED_1\nROTATED_2\n"));
        assert!(combined.ends_with("ACTIVE_1\n"));
        assert!(!combined.contains("OLD_ENTRY"));
        assert!(combined.len() <= 64);

        // When active file is truncated (even if active_tail.len() < max_bytes because a partial
        // leading line was stripped), rotated files must NEVER be stitched before the gap.
        std::fs::write(&newer_rotated, "ROT_2\n").unwrap();
        std::fs::write(&active, "ACTIVE_ENTRY_123456\n".repeat(5)).unwrap();
        let active_only =
            super::read_combined_log_tail_bounded(dir, "human_money_app", 50).unwrap();
        assert!(!active_only.contains("ROT_2"));
        assert!(active_only.len() <= 50);
        assert!(active_only.ends_with("ACTIVE_ENTRY_123456\n"));
    }

    fn render_signed_standard_toml(
        base_toml: &str,
        def: &human_money_core::models::voucher_standard_definition::VoucherStandardDefinition,
    ) -> String {
        let sig = &def.signature.as_ref().expect("signed standard").signature;
        base_toml
            .lines()
            .map(|line| {
                if line.starts_with("issuer_id = ") {
                    format!("issuer_id = \"{}\"", def.immutable.identity.issuer_id)
                } else if line.starts_with("unit = ") {
                    format!("unit = \"{}\"", def.immutable.blueprint.unit)
                } else if line.starts_with("revision = ") {
                    format!("revision = {}", def.mutable.revision)
                } else if line.starts_with("signature = ") {
                    format!("signature = \"{}\"", sig)
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_sync_bundled_standards_in_dir_lifecycle_invariants() {
        let dir_guard = TempDirGuard(temp_test_dir("utils_sync_bundled_standards"));
        let standards_dir = dir_guard.0.join("voucher_standards");

        let real_entry = super::BUNDLED_VOUCHER_STANDARD_ENTRIES[0];
        let (parsed_real, _) =
            human_money_core::models::voucher_standard_definition::VoucherStandardDefinition::from_toml(real_entry.1)
                .expect("bundled standard must parse");

        // Sign valid rev-1, rev-3, and rev-2 variants sharing the same UUID and immutable rules
        let (def_rev1, hash_rev1) =
            human_money_core::test_utils::create_custom_standard(&parsed_real, |s| {
                s.mutable.revision = 1;
            });
        let (def_rev3, hash_rev3) =
            human_money_core::test_utils::create_custom_standard(&parsed_real, |s| {
                s.mutable.revision = 3;
            });
        let (def_rev2, _hash_rev2) =
            human_money_core::test_utils::create_custom_standard(&parsed_real, |s| {
                s.mutable.revision = 2;
            });
        let toml_rev1 = render_signed_standard_toml(real_entry.1, &def_rev1);
        let toml_rev3 = render_signed_standard_toml(real_entry.1, &def_rev3);
        let toml_rev2 = render_signed_standard_toml(real_entry.1, &def_rev2);
        assert_eq!(
            def_rev1.immutable.identity.uuid,
            def_rev3.immutable.identity.uuid
        );
        assert_eq!(hash_rev1, hash_rev3);

        // 1. Fresh dir -> seeds bundled entries cleanly
        let second_entry = super::BUNDLED_VOUCHER_STANDARD_ENTRIES[1];
        let (parsed_second, _) =
            human_money_core::models::voucher_standard_definition::VoucherStandardDefinition::from_toml(second_entry.1)
                .unwrap();
        super::sync_bundled_standards_in_dir(
            &standards_dir,
            &[(real_entry.0, toml_rev1.as_str()), second_entry],
        )
        .unwrap();
        assert!(standards_dir
            .join(real_entry.0)
            .join("standard.toml")
            .is_file());
        assert!(standards_dir
            .join(second_entry.0)
            .join("standard.toml")
            .is_file());

        // 2. Delete second standard deliberately; keep first -> deleted standard stays deleted
        std::fs::remove_dir_all(standards_dir.join(second_entry.0)).unwrap();
        super::sync_bundled_standards_in_dir(
            &standards_dir,
            &[(real_entry.0, toml_rev1.as_str()), second_entry],
        )
        .unwrap();
        assert!(
            !standards_dir.join(second_entry.0).exists(),
            "explicitly deleted bundled standard '{}' ({}) must stay deleted",
            second_entry.0,
            parsed_second.immutable.identity.uuid
        );

        // 3. Matching logic_hash with newer bundled revision -> upgrades installed file in place
        super::sync_bundled_standards_in_dir(&standards_dir, &[(real_entry.0, toml_rev3.as_str())])
            .unwrap();
        let upgraded_raw =
            std::fs::read_to_string(standards_dir.join(real_entry.0).join("standard.toml"))
                .unwrap();
        let (upgraded_def, upgraded_hash) =
            human_money_core::models::voucher_standard_definition::VoucherStandardDefinition::from_toml(&upgraded_raw)
                .unwrap();
        assert_eq!(
            upgraded_def.immutable.identity.uuid,
            def_rev1.immutable.identity.uuid
        );
        assert_eq!(upgraded_hash, hash_rev1);
        assert_eq!(upgraded_def.mutable.revision, 3);

        // 4. Older bundled revision never downgrades installed higher revision
        super::sync_bundled_standards_in_dir(&standards_dir, &[(real_entry.0, toml_rev2.as_str())])
            .unwrap();
        let after_downgrade_raw =
            std::fs::read_to_string(standards_dir.join(real_entry.0).join("standard.toml"))
                .unwrap();
        let (after_downgrade_def, _) =
            human_money_core::models::voucher_standard_definition::VoucherStandardDefinition::from_toml(&after_downgrade_raw)
                .unwrap();
        assert_eq!(after_downgrade_def.mutable.revision, 3);

        // 5. Same UUID + higher revision but changed immutable rule (mismatched logic_hash) NEVER overwrites
        let (def_conflict, hash_conflict) =
            human_money_core::test_utils::create_custom_standard(&parsed_real, |s| {
                s.mutable.revision = 5;
                s.immutable.blueprint.unit = "HijackedUnit".to_string();
            });
        assert_ne!(hash_conflict, hash_rev1);
        let toml_conflict = render_signed_standard_toml(real_entry.1, &def_conflict);
        super::sync_bundled_standards_in_dir(
            &standards_dir,
            &[(real_entry.0, toml_conflict.as_str())],
        )
        .unwrap();
        let after_conflict_raw =
            std::fs::read_to_string(standards_dir.join(real_entry.0).join("standard.toml"))
                .unwrap();
        let (after_conflict_def, after_conflict_hash) =
            human_money_core::models::voucher_standard_definition::VoucherStandardDefinition::from_toml(&after_conflict_raw)
                .unwrap();
        assert_eq!(after_conflict_def.mutable.revision, 3);
        assert_eq!(after_conflict_hash, hash_rev1);
    }
}
