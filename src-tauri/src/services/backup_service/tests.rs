use super::*;
use crate::models::{BackupDeltaContainer, MnemonicLanguage};
use crate::services::{common::normalize_sync_url, fs_helpers::record_profile_metadata_in_dir};
use chrono::Utc;
use human_money_core::{
    app_service::AppService,
    models::backup::{BackupProtection, BackupRestoreCredentials},
    AuthMethod, FileStorage,
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

struct TempDirGuard(PathBuf);

impl std::ops::Deref for TempDirGuard {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<Path> for TempDirGuard {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_test_dir(name: &str) -> TempDirGuard {
    let p = std::env::temp_dir().join(format!(
        "humoco_backup_test_{}_{}",
        name,
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&p).unwrap();
    TempDirGuard(p)
}

fn setup_test_app(dir: &Path, profile_name: &str, password: &str) -> AppService {
    let mut service = AppService::new(dir).unwrap();
    service
        .create_profile(
            profile_name,
            PHRASE,
            None,
            password,
            human_money_core::MnemonicLanguage::English,
            "device-test-1".into(),
            true,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
    service
}

fn export_backup_file_for_test(
    destination_path: &Path,
    protection: BackupProtection<'_>,
    password: Option<&str>,
    service: &mut AppService,
    custom_standards: HashMap<String, String>,
) -> Result<crate::models::FrontendBackupSummaryDto, FrontendError> {
    let mut exported =
        build_portable_backup_container_impl(protection, password, service, custom_standards)?;
    crate::services::fs_helpers::write_file_atomic(
        destination_path,
        exported.container_json.as_bytes(),
    )?;
    exported.summary.destination_path = destination_path.to_string_lossy().to_string();
    Ok(exported.summary)
}

#[test]
fn test_file_backup_roundtrip_mnemonic_and_password() {
    let base_dir = temp_test_dir("file_roundtrip");
    let wallet_dir = base_dir.join("wallet");
    let password = "TestPassword123!";
    let mut service = setup_test_app(&wallet_dir, "Alice Test", password);

    // 1. MnemonicOnly file export
    let mnemonic_export_file = base_dir.join("mnemonic_backup.hmcbackup");
    let mut custom_stds = HashMap::new();
    custom_stds.insert("test_std".to_string(), "name = 'Test Standard'".to_string());
    let summary1 = export_backup_file_for_test(
        &mnemonic_export_file,
        BackupProtection::MnemonicOnly,
        Some(password),
        &mut service,
        custom_stds.clone(),
    )
    .unwrap();
    assert!(summary1.total_blobs > 0);
    assert_eq!(summary1.custom_standard_count, 1);

    // Probe mnemonic backup
    let probe1 = probe_wallet_backup_impl(&mnemonic_export_file.to_string_lossy()).unwrap();
    assert_eq!(probe1.source_kind, "file");
    assert_eq!(probe1.protection_mode, "mnemonic");
    assert!(!probe1.supports_password_restore);
    assert!(probe1.supports_mnemonic_restore);
    assert_eq!(probe1.custom_standard_count, 1);

    // Inspect mnemonic backup
    let creds_mn = BackupRestoreCredentials::Mnemonic {
        phrase: PHRASE,
        passphrase: None,
        language: human_money_core::MnemonicLanguage::English,
    };
    let inspect1 = inspect_backup_with_collision_impl(
        &mnemonic_export_file,
        &creds_mn,
        &service,
        None,
        None,
        &HashMap::new(),
    )
    .unwrap();
    assert_eq!(inspect1.profile_name, "Alice Test");

    // Restore mnemonic backup into a new service
    let restore_dir1 = base_dir.join("restore_mnemonic");
    let mut restore_service1 = AppService::new(&restore_dir1).unwrap();
    let (outcome1, restored_name1, _) = restore_backup_impl(
        &mnemonic_export_file,
        creds_mn,
        "NewPassword456!",
        "inst_1".to_string(),
        &mut restore_service1,
    )
    .unwrap();
    assert_eq!(restored_name1, "Alice Test");
    assert!(outcome1.folder_name.starts_with("restore_"));

    // 2. CustomBackupPassword file export
    let pwd_export_file = base_dir.join("pwd_backup.hmcbackup");
    let backup_pwd = "MySecretBackupPassword!";
    let summary2 = export_backup_file_for_test(
        &pwd_export_file,
        BackupProtection::CustomBackupPassword(backup_pwd),
        Some(password),
        &mut service,
        custom_stds,
    )
    .unwrap();
    assert!(summary2.total_blobs > 0);

    // Probe password backup
    let probe2 = probe_wallet_backup_impl(&pwd_export_file.to_string_lossy()).unwrap();
    assert_eq!(probe2.protection_mode, "backup_password");
    assert!(probe2.supports_password_restore);
    assert!(probe2.supports_mnemonic_restore);

    // Inspect with password
    let creds_pwd = BackupRestoreCredentials::BackupPassword(backup_pwd);
    let inspect2 = inspect_backup_with_collision_impl(
        &pwd_export_file,
        &creds_pwd,
        &service,
        None,
        None,
        &HashMap::new(),
    )
    .unwrap();
    assert_eq!(inspect2.profile_name, "Alice Test");

    // Inspect with mnemonic (dual recovery slot!)
    let inspect2_mn = inspect_backup_with_collision_impl(
        &pwd_export_file,
        &BackupRestoreCredentials::Mnemonic {
            phrase: PHRASE,
            passphrase: None,
            language: human_money_core::MnemonicLanguage::English,
        },
        &service,
        None,
        None,
        &HashMap::new(),
    )
    .unwrap();
    assert_eq!(inspect2_mn.profile_name, "Alice Test");

    // Restore password backup
    let restore_dir2 = base_dir.join("restore_pwd");
    let mut restore_service2 = AppService::new(&restore_dir2).unwrap();
    let (_outcome2, restored_name2, _) = restore_backup_impl(
        &pwd_export_file,
        creds_pwd,
        "NewPassword789!",
        "inst_2".to_string(),
        &mut restore_service2,
    )
    .unwrap();
    assert_eq!(restored_name2, "Alice Test");
}

#[test]
fn test_differential_folder_sync_and_restore() {
    let base_dir = temp_test_dir("folder_diff");
    let wallet_dir = base_dir.join("wallet");
    let sync_dir = base_dir.join("sync_folder");
    let password = "TestPassword123!";
    let mut service = setup_test_app(&wallet_dir, "Bob Diff", password);

    // 1. Initial sync
    let summary1 = sync_backup_folder_impl(
        &sync_dir,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        false,
        &mut service,
        HashMap::new(),
    )
    .unwrap();
    assert!(summary1.changed_blobs > 0);
    assert!(sync_dir.join("manifest.enc").exists());
    assert!(sync_dir.join("blobs").exists());

    // Probe folder
    let probe = probe_wallet_backup_impl(&sync_dir.to_string_lossy()).unwrap();
    assert_eq!(probe.source_kind, "folder");
    assert_eq!(probe.protection_mode, "mnemonic");
    assert_eq!(probe.blob_count, summary1.total_blobs);

    // 2. Second sync with unchanged state -> 0 changed blobs!
    let summary2 = sync_backup_folder_impl(
        &sync_dir,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        false,
        &mut service,
        HashMap::new(),
    )
    .unwrap();
    assert_eq!(summary2.changed_blobs, 0);
    assert_eq!(summary2.deleted_blobs, 0);
    assert_eq!(summary2.total_blobs, summary1.total_blobs);

    // 3. Restore from folder
    let restore_dir = base_dir.join("restore_folder");
    let mut restore_service = AppService::new(&restore_dir).unwrap();
    let creds = BackupRestoreCredentials::Mnemonic {
        phrase: PHRASE,
        passphrase: None,
        language: human_money_core::MnemonicLanguage::English,
    };
    let (outcome, name, _) = restore_backup_impl(
        &sync_dir,
        creds,
        "NewPasswordFolder!",
        "inst_f".to_string(),
        &mut restore_service,
    )
    .unwrap();
    assert_eq!(name, "Bob Diff");
    assert!(outcome.folder_name.starts_with("restore_"));
}

#[test]
fn test_tampered_blob_hash_rejected_on_restore() {
    // Invariant: Restoring an untampered backup succeeds, whereas flipping any byte in a stored
    // blob must fail integrity verification with a Backup blob hash mismatch error.
    let base_dir = temp_test_dir("tamper_test");
    let wallet_dir = base_dir.join("wallet");
    let sync_dir = base_dir.join("sync_folder");
    let password = "TestPassword123!";
    let mut service = setup_test_app(&wallet_dir, "Tamper User", password);

    sync_backup_folder_impl(
        &sync_dir,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        false,
        &mut service,
        HashMap::new(),
    )
    .unwrap();

    // Positive baseline before tampering
    let make_creds = || BackupRestoreCredentials::Mnemonic {
        phrase: PHRASE,
        passphrase: None,
        language: human_money_core::MnemonicLanguage::English,
    };
    let mut ok_service = AppService::new(&base_dir.join("restore_ok")).unwrap();
    let (_, ok_name, _) = restore_backup_impl(
        &sync_dir,
        make_creds(),
        "NewPasswordOk!",
        "inst_ok".to_string(),
        &mut ok_service,
    )
    .expect("untampered backup folder baseline must restore");
    assert_eq!(ok_name, "Tamper User");

    // Tamper a concrete non-empty blob inside blobs/ without conditional skipping
    let blob_path = fs::read_dir(sync_dir.join("blobs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|p| p.is_file() && fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false))
        .expect("Expected at least one non-empty blob to tamper");
    let mut data = fs::read(&blob_path).unwrap();
    data[0] ^= 0xFF;
    fs::write(&blob_path, data).unwrap();

    // Attempt restore -> must fail with hash mismatch error
    let mut restore_service = AppService::new(&base_dir.join("restore_tampered")).unwrap();
    let err = restore_backup_impl(
        &sync_dir,
        make_creds(),
        "NewPasswordTamper!",
        "inst_t".to_string(),
        &mut restore_service,
    )
    .expect_err("tampered blob must be rejected on restore");
    assert!(
        err.message.contains("Backup blob hash mismatch"),
        "expected Backup blob hash mismatch, got: {}",
        err.message
    );
}

#[test]
fn test_auto_backup_usb_protection_folder_disconnected() {
    // Invariant: When auto_backup_enabled is true and backup_sync_folder points to a missing
    // drive/directory, run_auto_backup_sync_with_standards_impl MUST NOT create it, MUST mark
    // backup_dirty=true and return status="disconnected"; once present, it syncs and returns "ok".
    let base_dir = temp_test_dir("usb_protection");
    let non_existent_usb = base_dir.join("media").join("usb_token_offline");
    let password = "TestPassword123!";
    let mut service = setup_test_app(&base_dir.join("wallet"), "Alice USB", password);
    service.unlock_session(password, 3600).unwrap();
    let state = crate::test_support::create_test_state(service);
    {
        let mut s = state.lock_service().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.auto_backup_enabled = true;
                p.backup_protection_mode = Some("mnemonic".to_string());
                p.backup_sync_folder = Some(non_existent_usb.to_string_lossy().to_string());
            })
            .unwrap();
        state
            .mutate_internal_lifecycle(&mut s, Some(password), |lc| {
                lc.backup_dirty = false;
            })
            .unwrap();
    }

    let disconnected_dto = run_auto_backup_sync_with_standards_impl(&state, HashMap::new).unwrap();
    assert_eq!(disconnected_dto.status, "disconnected");
    assert!(disconnected_dto.backup_dirty);
    assert!(
        !non_existent_usb.exists(),
        "USB path must NOT be created by auto-backup when disconnected"
    );
    let lc_disconnected = state
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert!(lc_disconnected.backup_dirty);

    // Positive baseline: mount the USB directory -> auto-backup syncs cleanly and clears dirty flag
    fs::create_dir_all(&non_existent_usb).unwrap();
    let connected_dto = run_auto_backup_sync_with_standards_impl(&state, HashMap::new).unwrap();
    assert_eq!(connected_dto.status, "ok");
    assert!(!connected_dto.backup_dirty);
    let profile_folder = state
        .lock_service()
        .unwrap()
        .active_profile_folder_name()
        .unwrap();
    assert!(non_existent_usb
        .join(&profile_folder)
        .join("manifest.enc")
        .exists());
    assert!(connected_dto.changed_blobs.is_some_and(|c| c > 0));
}

#[test]
fn test_is_older_than_14_days() {
    assert!(is_older_than_14_days(&None));
    assert!(is_older_than_14_days(&Some(
        "invalid-timestamp".to_string()
    )));

    let recent = (Utc::now() - chrono::Duration::days(2)).to_rfc3339();
    assert!(!is_older_than_14_days(&Some(recent)));

    let old = (Utc::now() - chrono::Duration::days(16)).to_rfc3339();
    assert!(is_older_than_14_days(&Some(old)));
}

async fn export_and_finalize_restore_for_test(
    base_dir: &Path,
    tag: &str,
    src_svc: &mut AppService,
    password: &str,
) -> (crate::models::FrontendRestoreOutcomeDto, crate::AppState) {
    let bkp_file = base_dir.join(format!("{tag}.hmcbackup"));
    export_backup_file_for_test(
        &bkp_file,
        BackupProtection::MnemonicOnly,
        Some(password),
        src_svc,
        HashMap::new(),
    )
    .unwrap();
    let restore_dir = base_dir.join(format!("{tag}_restore"));
    let state = crate::test_support::create_test_state(AppService::new(&restore_dir).unwrap());
    let (outcome, _) = super::finalize_restored_wallet_and_reconcile_l2(
        &bkp_file,
        BackupRestoreCredentials::Mnemonic {
            phrase: PHRASE,
            passphrase: None,
            language: human_money_core::MnemonicLanguage::English,
        },
        password,
        format!("inst-{tag}"),
        None,
        &restore_dir,
        &base_dir.join(format!("{tag}_stds")),
        &base_dir.join(format!("{tag}_tmp")),
        &state,
        None,
    )
    .await
    .unwrap();
    (outcome, state)
}

#[tokio::test]
async fn test_restore_anchored_voucher_offline_sets_pending_l2_reconciliation_and_blocks_spend() {
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::humoco_proto::{
        encode_quarter,
        manifest::{AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy},
    };
    use human_money_core::models::profile::PublicProfile;
    use human_money_core::models::voucher::{NewVoucherData, ValueDefinition};
    use human_money_core::services::l2_gateway;

    // Invariant: Restoring a wallet containing an active L2-anchored voucher when its lock server
    // is unreachable MUST keep pending_restore_l2_reconciliation=true and fail spend gating,
    // whereas restoring an unanchored wallet clears pending_restore_l2_reconciliation=false.
    let base_dir = temp_test_dir("restore_pending_l2_reconcile");
    let password = "TestPassword123!";
    let std_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();

    // 1. Positive baseline: wallet with only unanchored (N=0) voucher clears reconciliation gate
    let mut svc_clean = setup_test_app(&base_dir.join("clean_src"), "Alice Clean", password);
    let clean_uid = svc_clean
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    svc_clean
        .create_new_voucher(
            &std_toml,
            NewVoucherData {
                creator_profile: PublicProfile {
                    id: Some(clean_uid),
                    ..Default::default()
                },
                nominal_value: ValueDefinition {
                    amount: "20".into(),
                    ..Default::default()
                },
                layer2_anchor: None,
                ..Default::default()
            },
            Some(password),
        )
        .unwrap();
    let (clean_outcome, clean_state) =
        export_and_finalize_restore_for_test(&base_dir, "clean", &mut svc_clean, password).await;
    assert_eq!(clean_outcome.active_voucher_queries_count, 0);
    assert_eq!(clean_outcome.restored_active_vouchers_count, 1);
    assert_eq!(
        clean_outcome.l2_reconciliation_status,
        "no_anchored_vouchers"
    );
    let clean_lc = clean_state
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert!(!clean_lc.pending_restore_l2_reconciliation);
    {
        let mut s = clean_state.lock_service().unwrap();
        crate::services::common::ensure_restore_l2_reconciled(&clean_state, &mut s, Some(password))
            .expect("unanchored restore must pass spend reconciliation gate");
    }

    // 2. Wallet with active L2-anchored voucher whose lock server refuses connection (offline)
    let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);

    let mut svc_l2 = setup_test_app(&base_dir.join("l2_src"), "Alice L2", password);
    let l2_uid = svc_l2.with_wallet(|w| w.get_user_id().to_string()).unwrap();
    let anchor_nonce = [44u8; 32];
    let creator_mig_pub = svc_l2
        .with_wallet_and_identity(|_, id| {
            l2_gateway::derive_anchor_mig_signing_key(id, &anchor_nonce)
                .map(|k| k.verifying_key().to_bytes())
        })
        .unwrap()
        .unwrap();
    let sk = SigningKey::from_bytes(&[77u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![crate::sync_client::signed_server_entry_for_test(
            format!("http://127.0.0.1:{}/sync.php", dead_port),
            format!("http://127.0.0.1:{}/d", dead_port),
            &sk,
            sk.verifying_key().to_bytes(),
            NominatedBy::Creator,
        )],
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    let anchor_id = manifest.rev1_anchor_id().unwrap();
    let mut ticket = GenesisTicket {
        anchor_id,
        retain_until_quarter: retain_q,
        issued_at: 1_760_000_000,
        lock_pub: sk.verifying_key().to_bytes(),
        sig: [0u8; 64],
        bound_root_slot: None,
    };
    ticket.sig = sk.sign(&ticket.digest()).to_bytes();
    svc_l2
        .register_l2_anchor_template_with_nonce(
            manifest,
            vec![ticket],
            Some(&anchor_nonce),
            Some(password),
        )
        .unwrap();
    svc_l2
        .create_new_voucher(
            &std_toml,
            NewVoucherData {
                creator_profile: PublicProfile {
                    id: Some(l2_uid),
                    ..Default::default()
                },
                nominal_value: ValueDefinition {
                    amount: "20".into(),
                    ..Default::default()
                },
                layer2_anchor: Some(anchor_id),
                ..Default::default()
            },
            Some(password),
        )
        .unwrap();

    let (l2_outcome, l2_state) =
        export_and_finalize_restore_for_test(&base_dir, "l2", &mut svc_l2, password).await;
    assert_eq!(l2_outcome.active_voucher_queries_count, 1);
    let l2_lc = l2_state
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert!(
        l2_lc.pending_restore_l2_reconciliation,
        "unreachable L2 server after restore must keep pending_restore_l2_reconciliation=true"
    );
    let mut s = l2_state.lock_service().unwrap();
    let gate_err =
        crate::services::common::ensure_restore_l2_reconciled(&l2_state, &mut s, Some(password))
            .expect_err("offline restored anchored wallet must fail spend reconciliation gate");
    assert!(
        gate_err
            .message
            .contains("Online-Sicherheitsabgleich erforderlich"),
        "unexpected gate error: {}",
        gate_err.message
    );
}

#[test]
fn test_compute_backup_status_dto_combined() {
    let mut policy = crate::settings::SecurityPolicy {
        backup_sync_folder: None,
        sync_backup_enabled: false,
        ..Default::default()
    };
    let mut lifecycle = crate::settings::InternalLifecycleState::default();

    // 1. Not configured
    let dto = super::compute_backup_status_dto(&policy, &lifecycle, false);
    assert_eq!(dto.status, "notConfigured");
    assert!(!dto.has_authorized_sync_backup_target);

    // 2. Sync backup only, up to date (< 14 days)
    policy.sync_backup_enabled = true;
    lifecycle.last_sync_backup_at = Some(chrono::Utc::now().to_rfc3339());
    lifecycle.backup_dirty = false;
    let dto = super::compute_backup_status_dto(&policy, &lifecycle, false);
    assert_eq!(dto.status, "ok");
    assert!(dto.sync_backup_enabled);
    assert!(dto.has_authorized_sync_backup_target);

    // 3. Pending dirty changes
    lifecycle.backup_dirty = true;
    let dto = super::compute_backup_status_dto(&policy, &lifecycle, false);
    assert_eq!(dto.status, "pending");

    // 4. Warning: outdated (> 14 days)
    lifecycle.backup_dirty = false;
    lifecycle.last_sync_backup_at = Some("2020-01-01T00:00:00Z".to_string());
    let dto = super::compute_backup_status_dto(&policy, &lifecycle, true);
    assert_eq!(dto.status, "warning");

    // 5. Local folder disconnected
    policy.backup_sync_folder = Some("/non/existent/path/for/humoco/test".to_string());
    policy.sync_backup_enabled = false;
    let dto = super::compute_backup_status_dto(&policy, &lifecycle, false);
    assert_eq!(dto.status, "disconnected");
}

#[test]
fn test_s07_2_compute_backup_status_dto_excludes_revoked_sync_targets() {
    let mut policy = crate::settings::SecurityPolicy {
        backup_sync_folder: None,
        sync_backup_enabled: true,
        market_selected_syncs: vec![crate::models::FrontendSyncDescriptor {
            write_url: "https://revoked-friend.example.org/sync.php".to_string(),
            read_url: "https://revoked-friend.example.org/d".to_string(),
            drop_pub: "11".repeat(32),
            status: "revoked".to_string(),
            ..Default::default()
        }],
        public_syncs: vec![crate::settings::StoredPublicSync {
            write_url: "https://revoked-pub.example.org/sync.php".to_string(),
            read_url: "https://revoked-pub.example.org/d".to_string(),
            drop_pub: "22".repeat(32),
            access_pubkey: "33".repeat(32),
            enabled: true,
            status: "revoked".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let lifecycle = crate::settings::InternalLifecycleState {
        last_sync_backup_at: None,
        ..Default::default()
    };

    let dto = super::compute_backup_status_dto(&policy, &lifecycle, false);
    assert!(
        !dto.has_authorized_sync_backup_target,
        "S07-2: revoked friend/public syncs must not count as authorized backup targets"
    );
    assert_eq!(dto.status, "notConfigured");

    // Adding a non-revoked active public sync makes target available
    policy.public_syncs.push(crate::settings::StoredPublicSync {
        write_url: "https://active-pub.example.org/sync.php".to_string(),
        read_url: "https://active-pub.example.org/d".to_string(),
        drop_pub: "44".repeat(32),
        access_pubkey: "55".repeat(32),
        enabled: true,
        status: "active".to_string(),
        ..Default::default()
    });
    let dto_active = super::compute_backup_status_dto(&policy, &lifecycle, false);
    assert!(dto_active.has_authorized_sync_backup_target);
}

#[test]
fn test_merge_backup_delta_into_base_and_mismatch() {
    let base_manifest = b"base-manifest-v1";
    let base_sha = super::sha256_hex(base_manifest);

    let mut base = crate::models::PortableBackupContainer {
        container_format: "humoco-app-backup-v1".to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        manifest_hex: human_money_core::hex::encode(base_manifest),
        blobs_hex: [
            ("keep.bin".to_string(), "aa".to_string()),
            ("remove.bin".to_string(), "bb".to_string()),
        ]
        .into_iter()
        .collect(),
        custom_standards: HashMap::new(),
    };

    let delta = crate::models::BackupDeltaContainer {
        container_format: "humoco-app-backup-delta-v1".to_string(),
        created_at: "2026-01-02T00:00:00Z".to_string(),
        base_manifest_sha256: base_sha,
        manifest_hex: human_money_core::hex::encode(b"manifest-v2"),
        put_blobs_hex: [("added.bin".to_string(), "cc".to_string())]
            .into_iter()
            .collect(),
        delete_blobs: vec!["remove.bin".to_string()],
        custom_standards: [("std1".to_string(), "toml".to_string())]
            .into_iter()
            .collect(),
    };

    super::merge_backup_delta_into_base(&mut base, &delta).expect("matching base must merge");
    assert_eq!(base.created_at, "2026-01-02T00:00:00Z");
    assert_eq!(
        base.manifest_hex,
        human_money_core::hex::encode(b"manifest-v2")
    );
    assert!(!base.blobs_hex.contains_key("remove.bin"));
    assert_eq!(
        base.blobs_hex.get("keep.bin").map(String::as_str),
        Some("aa")
    );
    assert_eq!(
        base.blobs_hex.get("added.bin").map(String::as_str),
        Some("cc")
    );
    assert_eq!(
        base.custom_standards.get("std1").map(String::as_str),
        Some("toml")
    );

    // Mismatching base_manifest_sha256 must be rejected
    let mut bad_delta = delta.clone();
    bad_delta.base_manifest_sha256 = "0000".to_string();
    let mismatch_err = super::merge_backup_delta_into_base(&mut base, &bad_delta)
        .expect_err("mismatching base_manifest_sha256 must fail");
    assert!(
        mismatch_err.contains("Backup delta base mismatch"),
        "unexpected delta mismatch error: {}",
        mismatch_err
    );

    // Mismatching base container_format must also be rejected
    let mut bad_base = base.clone();
    bad_base.container_format = "wrong-base-v99".to_string();
    let base_fmt_err = super::merge_backup_delta_into_base(&mut bad_base, &delta)
        .expect_err("unsupported base container format must fail");
    assert!(
        base_fmt_err.contains("Unsupported base backup container format: wrong-base-v99"),
        "unexpected base format error: {}",
        base_fmt_err
    );
}

struct SyncBackupMirrorHarness {
    _base_dir: TempDirGuard,
    base_dir_path: PathBuf,
    state: crate::AppState,
    server: crate::test_support::MockSyncServer,
    stealth_pk: String,
    read_url: String,
    base_slot_key: String,
    delta_slot_key: String,
}

async fn setup_base_delta_mirror_harness(name: &str, password: &str) -> SyncBackupMirrorHarness {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, MockSyncServer, ALICE_PHRASE,
    };
    let base_dir = temp_test_dir(name);
    let base_dir_path = base_dir.0.clone();
    let service = setup_sync_test_app(&base_dir.join("wallet"), "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);

    let (_admin_sk, admin_vk, _) = humoco_market::derive_drop_admin_keypair(&[0x42u8; 32], 0);
    let drop_pub = hex::encode(admin_vk.to_bytes());
    let server = MockSyncServer::start("alice_bkp".to_string(), drop_pub.clone()).await;

    let stealth_pk = {
        let s = state.service.lock().unwrap();
        let my_ed_sk = s
            .with_wallet_and_identity(|_w, id| id.signing_key.clone())
            .unwrap();
        humoco_market::derive_member_stealth_pubkey(&my_ed_sk, &drop_pub).unwrap()
    };
    server.members.lock().unwrap().push(stealth_pk.clone());

    let write_url = format!("{}/sync.php", server.base_url);
    let read_url = format!("{}/alice_bkp", server.base_url);
    let base_slot_key = format!("{}.backup", stealth_pk);
    let delta_slot_key = format!("{}.backup_delta", stealth_pk);

    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.sync_backup_enabled = true;
                policy.market_selected_syncs = vec![crate::models::FrontendSyncDescriptor {
                    write_url,
                    read_url: read_url.clone(),
                    drop_pub,
                    ..Default::default()
                }];
            })
            .unwrap();
    }

    SyncBackupMirrorHarness {
        _base_dir: base_dir,
        base_dir_path,
        state,
        server,
        stealth_pk,
        read_url,
        base_slot_key,
        delta_slot_key,
    }
}

#[tokio::test]
async fn test_sync_backup_small_vs_large_base_and_delta_restore() {
    use crate::test_support::ALICE_PHRASE;
    use rand::{rngs::OsRng, RngCore};

    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("sync_backup_base_delta_e2e", password).await;

    // 1. Small wallet (< 64 KiB compressed): repeated mutations overwrite Base, never create Delta
    let res1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res1.uploaded_to, 1, "errors: {:?}", res1.errors);
    assert_eq!(res1.padded_bytes, 65_536);
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.base_slot_key));
    assert!(!h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));

    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "small_key",
            b"small-v2",
            Some(password),
        )
        .unwrap();
    }
    let res2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res2.uploaded_to, 1, "errors: {:?}", res2.errors);
    assert_eq!(res2.padded_bytes, 65_536);
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.base_slot_key));
    assert!(!h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));

    // 2. Large wallet (>= 128 KiB padded Base): triggers fresh Base rollover
    let mut big_random = vec![0u8; 150 * 1024];
    OsRng.fill_bytes(&mut big_random);
    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "big_blob",
            &big_random,
            Some(password),
        )
        .unwrap();
    }
    let res3 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res3.uploaded_to, 1, "errors: {:?}", res3.errors);
    assert!(res3.padded_bytes >= 131_072);
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.base_slot_key));
    assert!(!h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));

    // 3. Small mutation after large Base -> uploads Delta slot & restores full merged state
    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "small_after_base",
            b"delta-payload",
            Some(password),
        )
        .unwrap();
    }
    let res4 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res4.uploaded_to, 1, "errors: {:?}", res4.errors);
    assert_eq!(res4.padded_bytes, 65_536);
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.base_slot_key));
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));

    let fetch_client = crate::sync_client::create_sync_http_client();
    let master_seed = {
        let s = h.state.service.lock().unwrap();
        s.with_wallet_and_identity(|_w, id| id.signing_key.to_bytes())
            .unwrap()
    };
    let merged_container = match super::fetch_and_merge_backup_slot_strict(
        &fetch_client,
        &h.read_url,
        &h.stealth_pk,
        &master_seed,
        None,
    )
    .await
    {
        super::RemoteBackupFetchOutcome::Ready(c) => c,
        other => panic!(
            "merged backup container must be fetched cleanly, got {:?}",
            match other {
                super::RemoteBackupFetchOutcome::Ready(_) => "Ready".to_string(),
                super::RemoteBackupFetchOutcome::BaseReadyWithUnreadableDelta {
                    delta_error,
                    ..
                } => delta_error,
                super::RemoteBackupFetchOutcome::UnsupportedFutureFormat(m)
                | super::RemoteBackupFetchOutcome::UnreadableLegacyOrCorrupt(m)
                | super::RemoteBackupFetchOutcome::TransientFailure(m) => m,
            }
        ),
    };
    let merged_bytes = serde_json::to_vec(&merged_container).unwrap();
    let staged_file = h.base_dir_path.join("merged_sync_restore.hmcbackup");
    crate::services::fs_helpers::write_file_atomic(&staged_file, &merged_bytes).unwrap();

    let restored_wallet_dir = h.base_dir_path.join("restored_wallet");
    let mut restored_service = AppService::new(&restored_wallet_dir).unwrap();
    let restore_creds = BackupRestoreCredentials::Mnemonic {
        phrase: ALICE_PHRASE,
        passphrase: None,
        language: human_money_core::MnemonicLanguage::English,
    };
    let (outcome, profile_name, _) = super::restore_backup_impl(
        &staged_file,
        restore_creds,
        password,
        "device-restored".to_string(),
        &mut restored_service,
    )
    .unwrap();
    assert_eq!(profile_name, "Alice");
    let mut verify_service = AppService::new(&restored_wallet_dir).unwrap();
    verify_service
        .login(
            &outcome.folder_name,
            password,
            false,
            "device-restored".to_string(),
        )
        .unwrap();
    assert_eq!(
        verify_service
            .load_blob(
                crate::state::StorageTier::Sealed,
                "big_blob",
                Some(password)
            )
            .unwrap(),
        big_random
    );
    assert_eq!(
        verify_service
            .load_blob(
                crate::state::StorageTier::Sealed,
                "small_after_base",
                Some(password)
            )
            .unwrap(),
        b"delta-payload"
    );
}

#[tokio::test]
async fn test_sync_backup_remote_base_wipe_heals_and_cleans_orphaned_delta() {
    use rand::{rngs::OsRng, RngCore};

    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("sync_backup_remote_wipe", password).await;

    let mut big_random = vec![0u8; 150 * 1024];
    OsRng.fill_bytes(&mut big_random);
    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "big_blob",
            &big_random,
            Some(password),
        )
        .unwrap();
    }
    let res_base = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert!(res_base.padded_bytes >= 131_072);

    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "small_after_base",
            b"delta-payload",
            Some(password),
        )
        .unwrap();
    }
    super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));

    // Remote Base wipe auto-recovery & orphaned Delta cleanup
    h.server.slots.lock().unwrap().remove(&h.base_slot_key);
    h.server.etags.lock().unwrap().remove(&h.base_slot_key);
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));

    let res_heal = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res_heal.uploaded_to, 1, "errors: {:?}", res_heal.errors);
    assert!(res_heal.padded_bytes >= 131_072);
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.base_slot_key));
    assert!(
        !h.server
            .slots
            .lock()
            .unwrap()
            .contains_key(&h.delta_slot_key),
        "orphaned delta slot must be deleted after Base re-upload"
    );
}

fn copy_dir_recursive_for_test(src: &std::path::Path, dst: &std::path::Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let dest_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive_for_test(&entry.path(), &dest_path);
        } else {
            fs::copy(entry.path(), &dest_path).unwrap();
        }
    }
}

async fn setup_authorized_backup_mirror(
    state: &crate::AppState,
    password: &str,
) -> crate::test_support::MockSyncServer {
    use crate::models::FrontendMemberPolicyDto;
    use crate::services::sync_engine::{finalize_sync_setup_impl, prepare_sync_setup_impl};
    use crate::test_support::MockSyncServer;

    let draft = prepare_sync_setup_impl(
        Some(FrontendMemberPolicyDto {
            direct_min: 2,
            hop2_enabled: true,
            bridge_min: 2,
            hop2_min: 2,
        }),
        Some(300),
        Some(256),
        None,
        None,
        Some(password.to_string()),
        state,
    )
    .unwrap();
    let server = MockSyncServer::start(draft.data_dir.clone(), draft.admin_pubkey.clone()).await;
    let fin = finalize_sync_setup_impl(
        server.base_url.clone(),
        None,
        Some(password.to_string()),
        state,
    )
    .await
    .unwrap();

    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.sync_backup_enabled = true;
                policy.market_selected_syncs = vec![fin.descriptor.clone()];
            })
            .unwrap();
        let admin_pub = server.admin_pubkey.lock().unwrap().clone();
        let write_url = format!("{}/sync.php", server.base_url);
        let read_url = format!("{}/{}", server.base_url, server.data_dir);
        let lock_key = server.lock_pubkey.to_ascii_lowercase();
        state
            .mutate_internal_lifecycle(&mut s, Some(password), |lc| {
                lc.l2_probe_cache.insert(
                    lock_key.clone(),
                    crate::sync_client::FrontendLockServerProbeResult {
                        write_url,
                        read_url,
                        drop_pub: admin_pub.clone(),
                        lock_pub: lock_key,
                        admin_pub,
                        delegation_valid: true,
                        waf_probe_passed: true,
                        selftest_passed: true,
                        key_leak_safe: true,
                        passed: true,
                        latency_ms: 5,
                        max_retention_quarter: 20304,
                        pow_base_bits: 8,
                        allow_pow_tickets: false,
                        ticket_pow_bits: 16,
                        inode_warning: false,
                        used_inodes: 0,
                        max_inodes: 1000,
                        probed_at_secs: 1_760_000_000,
                        delegation: None,
                        error: None,
                        max_entries_per_bucket: None,
                        max_entries_per_bound_bucket: None,
                    },
                );
            })
            .unwrap();
    }
    server
}

#[tokio::test]
async fn test_acknowledge_seal_sync_marks_wallet_synced() {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, ALICE_PHRASE,
    };
    use human_money_core::models::seal::SyncStatus;

    let base_dir = temp_test_dir("ack_seal_sync_marks_synced");
    let password = "TestPassword123!";
    let service = setup_sync_test_app(&base_dir.join("wallet"), "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);
    let server = setup_authorized_backup_mirror(&state, password).await;

    {
        let mut s = state.service.lock().unwrap();
        s.unlock_session(password, 3600).unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "seal_sync_check",
            b"initial-data",
            Some(password),
        )
        .unwrap();
        assert_eq!(s.get_seal_sync_status().unwrap(), SyncStatus::PendingUpload);
    }

    let res = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res.uploaded_to, 1, "errors: {:?}", res.errors);
    assert_eq!(server.slots.lock().unwrap().len(), 1);

    {
        let s = state.service.lock().unwrap();
        assert_eq!(s.get_seal_sync_status().unwrap(), SyncStatus::Synced);
    }
    let lc = state
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert!(!lc.pending_restore_l2_reconciliation);
    assert!(lc.wallet_sync_alert.is_none());
}

struct ClonedMirrorSetup {
    _base_dir: TempDirGuard,
    server: crate::test_support::MockSyncServer,
    wallet_b_dir: PathBuf,
    server_slots_after_a: HashMap<String, Vec<u8>>,
    server_etags_after_a: HashMap<String, String>,
}

async fn setup_advanced_mirror_with_v1_clone(name: &str, password: &str) -> ClonedMirrorSetup {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, ALICE_PHRASE,
    };

    let base_dir = temp_test_dir(name);
    let wallet_a_dir = base_dir.join("wallet_a");
    let wallet_b_dir = base_dir.join("wallet_b");

    let service_a = setup_sync_test_app(&wallet_a_dir, "Alice", ALICE_PHRASE, password);
    let state_a = create_test_state(service_a);
    let server = setup_authorized_backup_mirror(&state_a, password).await;

    let res_a1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state_a,
    )
    .await
    .unwrap();
    assert_eq!(res_a1.uploaded_to, 1, "errors: {:?}", res_a1.errors);

    // Clone Device A at v1 BEFORE A advances
    copy_dir_recursive_for_test(&wallet_a_dir, &wallet_b_dir);

    {
        let mut s = state_a.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "tx_step_1",
            b"state-a-2",
            Some(password),
        )
        .unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "tx_step_2",
            b"state-a-3",
            Some(password),
        )
        .unwrap();
    }
    let res_a2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state_a,
    )
    .await
    .unwrap();
    assert_eq!(res_a2.uploaded_to, 1, "errors: {:?}", res_a2.errors);
    let server_slots_after_a = server.slots.lock().unwrap().clone();
    let server_etags_after_a = server.etags.lock().unwrap().clone();

    ClonedMirrorSetup {
        _base_dir: base_dir,
        server,
        wallet_b_dir,
        server_slots_after_a,
        server_etags_after_a,
    }
}

#[tokio::test]
async fn test_sync_backup_stale_clone_aborts_upload_and_blocks_spend() {
    use crate::services::preflight::{run_value_outflow_preflight, ValueOutflowPreflight};
    use crate::test_support::create_test_state;

    // Invariant: An unmodified stale v1 clone detecting a newer remote backup MUST abort upload,
    // persist stale_local_backup alert + pending_restore_l2_reconciliation, and fail spend preflight.
    let password = "TestPassword123!";
    let setup = setup_advanced_mirror_with_v1_clone("sync_backup_stale_guard", password).await;

    let mut service_b_stale = AppService::new(&setup.wallet_b_dir).unwrap();
    let profiles_stale = service_b_stale.list_profiles().unwrap();
    service_b_stale
        .login(
            &profiles_stale[0].folder_name,
            password,
            false,
            "device-drops-test".to_string(),
        )
        .unwrap();
    let state_b_stale = create_test_state(service_b_stale);
    {
        let mut lc = state_b_stale
            .get_or_load_internal_lifecycle_locked(Some(password))
            .unwrap();
        lc.backup_dirty = true;
        let mut s = state_b_stale.service.lock().unwrap();
        crate::state::save_store(
            &mut s,
            crate::state::STORE_INTERNAL_LIFECYCLE,
            &lc,
            Some(password),
        )
        .unwrap();
        state_b_stale.set_cached_internal_lifecycle(Some(lc));

        // Positive baseline BEFORE stale sync detects remote advancement: spend preflight passes
        run_value_outflow_preflight(
            &state_b_stale,
            &mut s,
            Some(password),
            &ValueOutflowPreflight {
                require_restore_reconciled: true,
                check_known_offender_dids: &[],
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: None,
                preverified_anchor_manifest: None,
            },
        )
        .expect("baseline preflight must pass before stale clone sync");
    }

    let res_b_stale = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state_b_stale,
    )
    .await
    .unwrap();
    assert_eq!(res_b_stale.uploaded_to, 0);
    assert_eq!(
        *setup.server.slots.lock().unwrap(),
        setup.server_slots_after_a
    );
    assert_eq!(
        *setup.server.etags.lock().unwrap(),
        setup.server_etags_after_a
    );

    let lc_stale = state_b_stale
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert!(lc_stale.pending_restore_l2_reconciliation);
    assert_eq!(
        lc_stale.wallet_sync_alert.as_ref().map(|a| a.kind.as_str()),
        Some("stale_local_backup")
    );

    let spend_err = {
        let mut s = state_b_stale.service.lock().unwrap();
        run_value_outflow_preflight(
            &state_b_stale,
            &mut s,
            Some(password),
            &ValueOutflowPreflight {
                require_restore_reconciled: true,
                check_known_offender_dids: &[],
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: None,
                preverified_anchor_manifest: None,
            },
        )
    }
    .expect_err("stale clone must fail spend preflight after detecting newer remote backup");
    assert!(
        spend_err
            .message
            .contains("Online-Sicherheitsabgleich erforderlich"),
        "unexpected preflight error: {}",
        spend_err.message
    );
}

#[tokio::test]
async fn test_sync_backup_divergent_fork_aborts_upload_and_locks_seal() {
    use crate::test_support::create_test_state;
    use human_money_core::models::seal::SealLockReason;

    // Invariant: A diverged clone (local offline write after v1) attempting sync against newer
    // remote state MUST abort upload, record fork_detected, and persist SealLockReason::ForkDetected.
    let password = "TestPassword123!";
    let setup = setup_advanced_mirror_with_v1_clone("sync_backup_fork_guard", password).await;

    let mut service_b_fork = AppService::new(&setup.wallet_b_dir).unwrap();
    let profiles_fork = service_b_fork.list_profiles().unwrap();
    service_b_fork
        .login(
            &profiles_fork[0].folder_name,
            password,
            false,
            "device-drops-test".to_string(),
        )
        .unwrap();
    service_b_fork
        .save_blob(
            crate::state::StorageTier::Sealed,
            "tx_fork_b",
            b"state-b-fork",
            Some(password),
        )
        .unwrap();
    let state_b_fork = create_test_state(service_b_fork);

    let res_b_fork = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state_b_fork,
    )
    .await
    .unwrap();
    assert_eq!(res_b_fork.uploaded_to, 0);
    assert_eq!(
        *setup.server.slots.lock().unwrap(),
        setup.server_slots_after_a
    );

    let lc_fork = state_b_fork
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert!(lc_fork.pending_restore_l2_reconciliation);
    assert_eq!(
        lc_fork.wallet_sync_alert.as_ref().map(|a| a.kind.as_str()),
        Some("fork_detected")
    );
    let s = state_b_fork.service.lock().unwrap();
    assert_eq!(
        s.get_seal_lock_reason(Some(password)).unwrap(),
        Some(SealLockReason::ForkDetected)
    );
}

#[tokio::test]
async fn test_sync_backup_detects_server_rollback_with_signed_ack_and_heals() {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, ALICE_PHRASE,
    };

    let base_dir = temp_test_dir("sync_backup_server_rollback");
    let password = "TestPassword123!";
    let service = setup_sync_test_app(&base_dir.join("wallet"), "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);
    let server = setup_authorized_backup_mirror(&state, password).await;

    // 1. Upload v1 and snapshot server state
    let res1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res1.uploaded_to, 1, "errors: {:?}", res1.errors);
    let v1_slots = server.slots.lock().unwrap().clone();
    let v1_etags = server.etags.lock().unwrap().clone();

    // 2. Advance to v2 and sync -> server issues verified SlotAckReceipt
    {
        let mut s = state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "rollback_step_2",
            b"v2-data",
            Some(password),
        )
        .unwrap();
    }
    let res2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res2.uploaded_to, 1, "errors: {:?}", res2.errors);
    let v2_etags = server.etags.lock().unwrap().clone();
    assert_ne!(v1_etags, v2_etags);

    // 3. Roll back server storage & ETags to stale v1 and advance local wallet to v3
    *server.slots.lock().unwrap() = v1_slots;
    *server.etags.lock().unwrap() = v1_etags;
    {
        let mut s = state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "rollback_step_3",
            b"v3-data",
            Some(password),
        )
        .unwrap();
    }

    let res3 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res3.uploaded_to, 1, "mirror must heal via Base re-upload");
    assert_ne!(*server.etags.lock().unwrap(), v2_etags);

    let lc = state
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    let alert = lc
        .wallet_sync_alert
        .expect("server_rollback alert must be recorded");
    assert_eq!(alert.kind, "server_rollback");
    assert!(alert.has_signed_ack_proof);
}

#[tokio::test]
async fn test_sync_backup_wipe_alert_respects_server_ttl() {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, ALICE_PHRASE,
    };

    let base_dir = temp_test_dir("sync_backup_wipe_ttl");
    let password = "TestPassword123!";
    let service = setup_sync_test_app(&base_dir.join("wallet"), "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);
    let server = setup_authorized_backup_mirror(&state, password).await;

    // 1. Initial upload (mock server default ttl_days = 30)
    let res1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res1.uploaded_to, 1, "errors: {:?}", res1.errors);

    // 2. Wipe server slot WITHIN TTL -> must emit unexpected_data_loss and heal mirror
    server.slots.lock().unwrap().clear();
    server.etags.lock().unwrap().clear();
    {
        let mut s = state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "wipe_within_ttl",
            b"step-2",
            Some(password),
        )
        .unwrap();
    }
    let res2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res2.uploaded_to, 1, "errors: {:?}", res2.errors);
    let lc2 = state
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert_eq!(
        lc2.wallet_sync_alert.as_ref().map(|a| a.kind.as_str()),
        Some("unexpected_data_loss")
    );

    // 3. Clear alert, age base_uploaded_at past server ttl_days (7d), wipe again -> NO unexpected_data_loss
    *server.ttl_days.lock().unwrap() = 7;
    {
        let mut lc = lc2;
        lc.wallet_sync_alert = None;
        let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
        let mut s = state.service.lock().unwrap();
        crate::state::save_store(
            &mut s,
            crate::state::STORE_INTERNAL_LIFECYCLE,
            &lc,
            Some(password),
        )
        .unwrap();
        state.set_cached_internal_lifecycle(Some(lc));

        let mut bkp_state: crate::state::StoredBackupSyncState =
            crate::state::load_store_or_default(
                &mut s,
                crate::state::STORE_BACKUP_SYNC_STATE,
                Some(password),
            )
            .unwrap();
        for mirror in bkp_state.mirrors_by_write_url.values_mut() {
            mirror.base_uploaded_at = now_secs.saturating_sub(10 * 86_400);
        }
        crate::state::save_store(
            &mut s,
            crate::state::STORE_BACKUP_SYNC_STATE,
            &bkp_state,
            Some(password),
        )
        .unwrap();
    }

    server.slots.lock().unwrap().clear();
    server.etags.lock().unwrap().clear();
    {
        let mut s = state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "wipe_past_ttl",
            b"step-3",
            Some(password),
        )
        .unwrap();
    }
    let res3 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res3.uploaded_to, 1, "errors: {:?}", res3.errors);
    let lc3 = state
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert!(
        lc3.wallet_sync_alert.is_none(),
        "expired slot beyond ttl_days must not raise unexpected_data_loss alert: {:?}",
        lc3.wallet_sync_alert
    );
}

#[test]
fn test_preview_mnemonic_identity_collision_and_passphrase_isolation() {
    let base_dir = temp_test_dir("preview_collision");
    let wallet_dir = base_dir.join("wallet");
    let password = "TestPassword123!";
    let mut service = AppService::new(&wallet_dir).unwrap();
    service
        .create_profile(
            "Alice Root",
            PHRASE,
            None,
            password,
            human_money_core::MnemonicLanguage::English,
            "inst-1".to_string(),
            true,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();

    // Same secrets -> collides with Alice Root
    let root_preview = super::preview_mnemonic_identity_impl(
        PHRASE,
        None,
        Some(MnemonicLanguage::English),
        &wallet_dir,
        &service,
    )
    .unwrap();
    let coll = root_preview
        .local_collision
        .expect("root profile must collide");
    assert_eq!(coll.profile_name, "Alice Root");
    assert_eq!(coll.local_epoch, Some(0));
    assert_eq!(coll.local_tx_nonce, Some(0));
    assert!(!coll.is_locked_or_conflicted);

    // Same mnemonic with distinct BIP39 passphrase -> distinct user_id, NO collision
    let sub_preview = super::preview_mnemonic_identity_impl(
        PHRASE,
        Some("different-passphrase"),
        Some(MnemonicLanguage::English),
        &wallet_dir,
        &service,
    )
    .unwrap();
    assert!(sub_preview.user_id.starts_with("did:key:z"));
    assert_ne!(sub_preview.user_id, root_preview.user_id);
    assert!(sub_preview.local_collision.is_none());
}

#[tokio::test]
async fn test_probe_sync_backup_found_and_not_found() {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, MockSyncServer, ALICE_PHRASE,
    };

    let base_dir = temp_test_dir("probe_sync_backup_test");
    let wallet_dir = base_dir.join("wallet");
    let tmp_restore_dir = base_dir.join("tmp_restore");
    let password = "TestPassword123!";
    let service = setup_sync_test_app(&wallet_dir, "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);

    let (_admin_sk, admin_vk, _) = humoco_market::derive_drop_admin_keypair(&[0x55u8; 32], 0);
    let drop_pub = hex::encode(admin_vk.to_bytes());
    let server = MockSyncServer::start("alice_probe".to_string(), drop_pub.clone()).await;

    let stealth_pk = {
        let s = state.service.lock().unwrap();
        let my_ed_sk = s
            .with_wallet_and_identity(|_w, id| id.signing_key.clone())
            .unwrap();
        humoco_market::derive_member_stealth_pubkey(&my_ed_sk, &drop_pub).unwrap()
    };
    server.members.lock().unwrap().push(stealth_pk.clone());

    let write_url = format!("{}/sync.php", server.base_url);
    let read_url = format!("{}/alice_probe", server.base_url);

    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.sync_backup_enabled = true;
                policy.market_selected_syncs = vec![crate::models::FrontendSyncDescriptor {
                    write_url: write_url.clone(),
                    read_url: read_url.clone(),
                    drop_pub: drop_pub.clone(),
                    ..Default::default()
                }];
            })
            .unwrap();
    }

    // 1. Before any backup is uploaded -> status must be "not_found" + resolved_sync_targets populated
    let probe_dir_empty = base_dir.join("empty_wallet");
    let empty_state = create_test_state(AppService::new(&probe_dir_empty).unwrap());
    let not_found_res = super::probe_sync_backup_impl(
        vec![write_url.clone()],
        ALICE_PHRASE.to_string(),
        None,
        Some(MnemonicLanguage::English),
        &probe_dir_empty,
        &tmp_restore_dir,
        &empty_state,
    )
    .await
    .unwrap();
    assert_eq!(not_found_res.status, "not_found");
    assert_eq!(not_found_res.resolved_sync_targets.len(), 1);
    assert_eq!(not_found_res.resolved_sync_targets[0].drop_pub, drop_pub);

    // 2. Upload backup, then probe with only plain write_url (tests fetch_sync_info + stealth resolution!)
    let sync_res = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(sync_res.uploaded_to, 1);

    let found_res = super::probe_sync_backup_impl(
        vec![write_url.clone()],
        ALICE_PHRASE.to_string(),
        None,
        Some(MnemonicLanguage::English),
        &wallet_dir,
        &tmp_restore_dir,
        &state,
    )
    .await
    .unwrap();
    assert_eq!(found_res.status, "found");
    assert_eq!(found_res.matched_key_kind.as_deref(), Some("stealth"));
    assert!(found_res
        .staged_path
        .as_deref()
        .is_some_and(|p| Path::new(p).exists()));
    let inspection = found_res.inspection.expect("inspection must be populated");
    assert_eq!(inspection.profile_name, "Alice");
    let coll = inspection
        .local_collision
        .expect("found backup must report local profile collision");
    assert_eq!(coll.profile_name, "Alice");
    assert!(!coll.is_locked_or_conflicted);
}

#[tokio::test]
async fn test_replace_local_profile_and_reset_password_via_backup() {
    let base_dir = temp_test_dir("replace_and_pw_reset");
    let wallet_dir = base_dir.join("wallet");
    let standards_dir = base_dir.join("voucher_standards");
    let tmp_restore_dir = base_dir.join("tmp_restore");
    let old_pass = "OldPassword123!";
    let new_pass = "NewPassword456!";
    let bkp_pass = "BackupSecret789!";

    let mut service = setup_test_app(&wallet_dir, "Alice", old_pass);
    let original_folder = service.list_profiles().unwrap()[0].folder_name.clone();
    let alice_uid = service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let bkp_file = base_dir.join("alice.hmcbackup");
    export_backup_file_for_test(
        &bkp_file,
        BackupProtection::CustomBackupPassword(bkp_pass),
        Some(old_pass),
        &mut service,
        HashMap::new(),
    )
    .unwrap();
    service.logout();

    let state = crate::test_support::create_test_state(service);

    // 1. Reset local password via backup password on the bound device
    super::reset_local_password_via_backup_impl(
        &original_folder,
        &bkp_file,
        "password",
        Some(bkp_pass),
        None,
        None,
        None,
        new_pass,
        "device-test-1".to_string(),
        &wallet_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .unwrap();

    {
        let mut s = state.service.lock().unwrap();
        s.logout();
        let old_login_err = s
            .login(
                &original_folder,
                old_pass,
                false,
                "device-test-1".to_string(),
            )
            .expect_err("old password must be rejected after reset");
        assert!(
            old_login_err
                .to_string()
                .contains("Login failed (check password)"),
            "unexpected login error with old password: {}",
            old_login_err
        );
        s.login(
            &original_folder,
            new_pass,
            false,
            "device-test-1".to_string(),
        )
        .expect("new password must unlock wallet after reset");
        assert_eq!(
            s.with_wallet(|w| w.get_user_id().to_string()).unwrap(),
            alice_uid
        );
        s.logout();
    }

    // 2. Restore with replace_folder_name -> keeps clean name "Alice" and deletes original_folder
    let (outcome, _) = super::finalize_restored_wallet_and_reconcile_l2(
        &bkp_file,
        BackupRestoreCredentials::BackupPassword(bkp_pass),
        new_pass,
        "inst-replace".to_string(),
        Some(&original_folder),
        &wallet_dir,
        &standards_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .await
    .unwrap();

    assert_eq!(outcome.profile_name, "Alice");
    assert_ne!(outcome.folder_name, original_folder);
    assert!(!wallet_dir.join(&original_folder).exists());

    let remaining_profiles = {
        let s = state.service.lock().unwrap();
        s.list_profiles().unwrap()
    };
    assert_eq!(remaining_profiles.len(), 1);
    assert_eq!(remaining_profiles[0].profile_name, "Alice");
    assert_eq!(remaining_profiles[0].folder_name, outcome.folder_name);
}

#[tokio::test]
async fn test_sync_backup_respects_wifi_only_skip() {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, ALICE_PHRASE,
    };

    let base_dir = temp_test_dir("sync_backup_wifi_only_skip");
    let wallet_dir = base_dir.join("wallet");
    let password = "TestPassword123!";
    let service = setup_sync_test_app(&wallet_dir, "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);

    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.sync_backup_enabled = true;
            })
            .unwrap();
        state
            .mutate_ui_preferences(&mut s, Some(password), |prefs| {
                prefs.market_poll_wifi_only = true;
            })
            .unwrap();
    }

    let metered_res = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        Some(false),
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert!(metered_res.skipped_wifi_only);
    assert_eq!(metered_res.uploaded_to, 0);
    assert!(metered_res.errors.is_empty());

    let manual_res = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert!(!manual_res.skipped_wifi_only);
}

#[tokio::test]
async fn k3_reconcile_restored_wallet_honors_fork_alert_vs_honest_offline() {
    let base_dir = temp_test_dir("k3_restore_reconcile");
    let password = "TestPassword123!";
    let svc = crate::test_support::setup_test_app(
        &base_dir,
        "Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let state = crate::test_support::create_test_state(svc);

    // 1. Honest wallet without fork/stale alert and 0 anchored vouchers clears pending_restore_l2_reconciliation
    {
        let mut s = state.lock_service().unwrap();
        state
            .save_internal_lifecycle(
                &mut s,
                crate::settings::InternalLifecycleState {
                    pending_restore_l2_reconciliation: true,
                    wallet_sync_alert: None,
                    ..Default::default()
                },
                Some(password),
            )
            .unwrap();
    }
    let res_honest = super::reconcile_restored_wallet_l2_impl(Some(password.to_string()), &state)
        .await
        .unwrap();
    assert!(!res_honest.pending_restore_l2_reconciliation);

    // 2. Wallet with an active offline (N=0) voucher AND active stale_local_backup alert stays blocked
    {
        let ft_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let mut s = state.lock_service().unwrap();
        let creator = s.with_wallet(|w| w.profile.to_public_profile()).unwrap();
        let v_data = human_money_core::models::voucher::NewVoucherData {
            validity_duration: Some("P1Y".to_string()),
            non_redeemable_test_voucher: false,
            nominal_value: human_money_core::models::voucher::ValueDefinition {
                amount: "50.00".to_string(),
                unit: "FT".to_string(),
                ..Default::default()
            },
            collateral: None,
            creator_profile: creator,
            layer2_anchor: None,
            required_signatures: std::collections::BTreeMap::new(),
        };
        s.create_new_voucher(&ft_toml, v_data, Some(password))
            .unwrap();
        state
            .save_internal_lifecycle(
                &mut s,
                crate::settings::InternalLifecycleState {
                    pending_restore_l2_reconciliation: true,
                    wallet_sync_alert: Some(crate::settings::WalletSyncAlert {
                        kind: "stale_local_backup".to_string(),
                        mirror_write_url: "https://sync.example/sync.php".to_string(),
                        remote_epoch: Some(1),
                        remote_tx_nonce: Some(5),
                        local_epoch: 1,
                        local_tx_nonce: 2,
                        detected_at: "2026-11-20T00:00:00Z".to_string(),
                        has_signed_ack_proof: true,
                    }),
                    ..Default::default()
                },
                Some(password),
            )
            .unwrap();
    }
    let res_alert = super::reconcile_restored_wallet_l2_impl(Some(password.to_string()), &state)
        .await
        .unwrap();
    assert!(
        res_alert.pending_restore_l2_reconciliation,
        "K3: stale_local_backup / fork alert must keep pending_restore_l2_reconciliation locked when offline vouchers exist"
    );
}

#[tokio::test]
async fn s07_f14_container_format_and_sync_input_cap_enforced() {
    // Invariant: Container format parsers reject foreign version tags and probe_sync_backup_impl
    // enforces 1..=MAX_PROBE_SYNC_INPUTS bounds while valid containers/deltas pass.
    let base_dir = temp_test_dir("s07_f14_container_bounds");
    let mut src_svc = setup_test_app(&base_dir.join("src"), "Alice", "pw-src");
    let good_file = base_dir.join("good_format.hmcbackup");
    export_backup_file_for_test(
        &good_file,
        BackupProtection::MnemonicOnly,
        Some("pw-src"),
        &mut src_svc,
        HashMap::new(),
    )
    .unwrap();
    let probe_ok = probe_wallet_backup_impl(&good_file.to_string_lossy())
        .expect("valid v1 container format baseline must probe cleanly");
    assert_eq!(probe_ok.protection_mode, "mnemonic");

    let bad_file = base_dir.join("bad_format.hmcbackup");
    let container = PortableBackupContainer {
        container_format: "evil-backup-v99".to_string(),
        created_at: Utc::now().to_rfc3339(),
        manifest_hex: hex::encode(b"{}"),
        blobs_hex: HashMap::new(),
        custom_standards: HashMap::new(),
    };
    fs::write(&bad_file, serde_json::to_vec(&container).unwrap()).unwrap();
    let probe_err = probe_wallet_backup_impl(&bad_file.to_string_lossy())
        .expect_err("S07-F14: probe_wallet_backup_impl must reject unexpected container_format");
    assert!(
        probe_err
            .message
            .contains("Unsupported backup container format: evil-backup-v99"),
        "unexpected container_format error: {}",
        probe_err.message
    );

    let mut base = PortableBackupContainer {
        container_format: "humoco-app-backup-v1".to_string(),
        created_at: Utc::now().to_rfc3339(),
        manifest_hex: hex::encode(b"base"),
        blobs_hex: HashMap::new(),
        custom_standards: HashMap::new(),
    };
    let good_delta = BackupDeltaContainer {
        container_format: "humoco-app-backup-delta-v1".to_string(),
        created_at: Utc::now().to_rfc3339(),
        base_manifest_sha256: sha256_hex(b"base"),
        manifest_hex: hex::encode(b"mid"),
        put_blobs_hex: HashMap::new(),
        delete_blobs: vec![],
        custom_standards: HashMap::new(),
    };
    merge_backup_delta_into_base(&mut base, &good_delta)
        .expect("valid delta container format baseline must merge");

    let bad_delta = BackupDeltaContainer {
        container_format: "evil-delta-v99".to_string(),
        created_at: Utc::now().to_rfc3339(),
        base_manifest_sha256: sha256_hex(b"mid"),
        manifest_hex: hex::encode(b"new"),
        put_blobs_hex: HashMap::new(),
        delete_blobs: vec![],
        custom_standards: HashMap::new(),
    };
    let delta_err = merge_backup_delta_into_base(&mut base, &bad_delta)
        .expect_err("S07-F14: merge_backup_delta_into_base must reject unexpected delta format");
    assert!(
        delta_err.contains("Unsupported backup delta container format: evil-delta-v99"),
        "unexpected delta format error: {}",
        delta_err
    );

    let svc = AppService::new(&base_dir.join("w")).unwrap();
    let state = crate::test_support::create_test_state(svc);
    let empty_err = probe_sync_backup_impl(
        vec!["   ".to_string()],
        PHRASE.to_string(),
        None,
        Some(MnemonicLanguage::English),
        &base_dir.join("w"),
        &base_dir.join("tmp"),
        &state,
    )
    .await
    .expect_err("empty sync input list must be rejected");
    assert!(
        empty_err
            .message
            .contains("Sync-Dienst-Adresse darf nicht leer sein"),
        "unexpected empty sync input error: {}",
        empty_err.message
    );

    let too_many: Vec<String> = (0..33)
        .map(|i| format!("https://sync{}.example.org/sync.php", i))
        .collect();
    let cap_err = probe_sync_backup_impl(
        too_many,
        PHRASE.to_string(),
        None,
        Some(MnemonicLanguage::English),
        &base_dir.join("w"),
        &base_dir.join("tmp"),
        &state,
    )
    .await
    .expect_err("S07-F14: probe_sync_backup_impl must reject > 32 sync inputs");
    assert!(
        cap_err
            .message
            .contains("Too many sync inputs (33 > maximum 32)"),
        "unexpected cap error: {}",
        cap_err.message
    );
}

#[tokio::test]
async fn s07_f3_reset_password_via_backup_preserves_fork_lock_reason() {
    let base_dir = temp_test_dir("s07_f3_preserve_fork_lock");
    let wallet_dir = base_dir.join("wallet");
    let tmp_restore_dir = base_dir.join("tmp_restore");
    let old_pass = "OldPassword123!";
    let new_pass = "NewPassword456!";
    let bkp_pass = "BackupSecret789!";

    // Create profile WITHOUT retaining mnemonic so reset_local_password_via_backup takes the direct recovery branch
    let mut service = AppService::new(&wallet_dir).unwrap();
    service
        .create_profile(
            "Alice",
            PHRASE,
            None,
            old_pass,
            human_money_core::MnemonicLanguage::English,
            "device-f3".into(),
            false,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
    let folder_name = service.list_profiles().unwrap()[0].folder_name.clone();
    let bkp_file = base_dir.join("alice.hmcbackup");
    export_backup_file_for_test(
        &bkp_file,
        BackupProtection::CustomBackupPassword(bkp_pass),
        Some(old_pass),
        &mut service,
        HashMap::new(),
    )
    .unwrap();
    service
        .persist_seal_lock_reason(
            human_money_core::models::seal::SealLockReason::ForkDetected,
            Some(old_pass),
        )
        .unwrap();
    service.logout();

    let state = crate::test_support::create_test_state(service);
    let reset_err = super::reset_local_password_via_backup_impl(
        &folder_name,
        &bkp_file,
        "password",
        Some(bkp_pass),
        None,
        None,
        None,
        new_pass,
        "device-f3".to_string(),
        &wallet_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .unwrap_err();
    assert_eq!(
        reset_err.code, "error.security.walletLockedDueToFork",
        "S07-F3: fork-locked wallet must NOT silently unlock via backup-password reset"
    );
    assert!(
        !state.lock_service().unwrap().is_wallet_unlocked(),
        "S07-F3: failed login on fork-locked wallet must not leave an unlocked session"
    );

    let disk_storage = FileStorage::new(wallet_dir.join(&folder_name));
    let disk_seal = disk_storage
        .load_seal(&AuthMethod::Password(new_pass))
        .unwrap()
        .expect("persisted seal must exist under new password");
    assert_eq!(
        disk_seal.lock_reason,
        Some(human_money_core::models::seal::SealLockReason::ForkDetected),
        "S07-F3: reset_local_password_via_backup must preserve existing ForkDetected seal lock on disk"
    );
}

#[tokio::test]
async fn s07_f3_reset_password_via_backup_preserves_fork_lock_with_retained_mnemonic_and_mnemonic_mode(
) {
    let base_dir = temp_test_dir("s07_f3_preserve_fork_lock_mnemonic");
    let wallet_dir = base_dir.join("wallet");
    let tmp_restore_dir = base_dir.join("tmp_restore");
    let old_pass = "OldPassword123!";
    let pass_after_bkp = "NewPassword456!";
    let pass_after_mnemonic = "NewPassword789!";
    let bkp_pass = "BackupSecret789!";

    // Create profile WITH retaining mnemonic so `credential_mode = "password"` takes the mnemonic recovery branch.
    let mut service = AppService::new(&wallet_dir).unwrap();
    service
        .create_profile(
            "Alice",
            PHRASE,
            None,
            old_pass,
            human_money_core::MnemonicLanguage::English,
            "device-f3-mnemonic".into(),
            true,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
    let folder_name = service.list_profiles().unwrap()[0].folder_name.clone();
    let bkp_file = base_dir.join("alice.hmcbackup");
    export_backup_file_for_test(
        &bkp_file,
        BackupProtection::CustomBackupPassword(bkp_pass),
        Some(old_pass),
        &mut service,
        HashMap::new(),
    )
    .unwrap();
    service
        .persist_seal_lock_reason(
            human_money_core::models::seal::SealLockReason::ForkDetected,
            Some(old_pass),
        )
        .unwrap();
    let disk_storage = FileStorage::new(wallet_dir.join(&folder_name));
    let seal_before = disk_storage
        .load_seal(&AuthMethod::Password(old_pass))
        .unwrap()
        .expect("seal before reset must exist");
    service.logout();

    let state = crate::test_support::create_test_state(service);
    let err_bkp = super::reset_local_password_via_backup_impl(
        &folder_name,
        &bkp_file,
        "password",
        Some(bkp_pass),
        None,
        None,
        None,
        pass_after_bkp,
        "device-f3-mnemonic".to_string(),
        &wallet_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .unwrap_err();
    assert_eq!(err_bkp.code, "error.security.walletLockedDueToFork");
    assert!(!state.lock_service().unwrap().is_wallet_unlocked());
    let seal_after_bkp = disk_storage
        .load_seal(&AuthMethod::Password(pass_after_bkp))
        .unwrap()
        .expect("seal must be readable with new password after retained-mnemonic backup reset");
    assert_eq!(
        seal_after_bkp.lock_reason,
        Some(human_money_core::models::seal::SealLockReason::ForkDetected)
    );
    assert_eq!(
        seal_after_bkp.seal.payload.epoch,
        seal_before.seal.payload.epoch
    );

    let err_mnemonic = super::reset_local_password_via_backup_impl(
        &folder_name,
        &bkp_file,
        "mnemonic",
        None,
        Some(PHRASE),
        None,
        Some(crate::models::MnemonicLanguage::English),
        pass_after_mnemonic,
        "device-f3-mnemonic".to_string(),
        &wallet_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .unwrap_err();
    assert_eq!(err_mnemonic.code, "error.security.walletLockedDueToFork");
    assert!(!state.lock_service().unwrap().is_wallet_unlocked());
    let seal_after_mnemonic = disk_storage
        .load_seal(&AuthMethod::Password(pass_after_mnemonic))
        .unwrap()
        .expect("seal must be readable with new password after mnemonic reset");
    assert_eq!(
        seal_after_mnemonic.lock_reason,
        Some(human_money_core::models::seal::SealLockReason::ForkDetected)
    );
    assert_eq!(
        seal_after_mnemonic.seal.payload.epoch,
        seal_before.seal.payload.epoch
    );
}

#[tokio::test]
async fn s07_f7_f8_restore_rejects_metadata_spoof_replace_and_preserves_unrelated_tmp_restore_file()
{
    let base_dir = temp_test_dir("s07_f7_f8_restore_safety");
    let wallet_dir = base_dir.join("wallet");
    let standards_dir = base_dir.join("standards");
    let tmp_restore_dir = base_dir.join("tmp_restore");
    let pass = "TestPassword123!";

    let mut service = AppService::new(&wallet_dir).unwrap();
    service
        .create_profile(
            "Bob Victim",
            crate::test_support::BOB_PHRASE,
            None,
            pass,
            human_money_core::MnemonicLanguage::English,
            "inst-bob".into(),
            true,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
    let bob_folder = service.list_profiles().unwrap()[0].folder_name.clone();
    service.logout();

    // Create Alice in another dir and export a backup into a user folder whose name contains "tmp_restore"
    let alice_src_dir = base_dir.join("alice_src");
    let mut alice_svc = setup_test_app(&alice_src_dir, "Alice", pass);
    let alice_uid = alice_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let user_dir = base_dir.join("my_tmp_restore_backups");
    fs::create_dir_all(&user_dir).unwrap();
    let user_bkp = user_dir.join("alice.hmcbackup");
    export_backup_file_for_test(
        &user_bkp,
        BackupProtection::MnemonicOnly,
        Some(pass),
        &mut alice_svc,
        HashMap::new(),
    )
    .unwrap();

    // Poison profile_metadata.json so Bob's folder claims Alice's user_id!
    record_profile_metadata_in_dir(&wallet_dir, &bob_folder, Some(alice_uid)).unwrap();

    let state = crate::test_support::create_test_state(service);

    // 1. S07-F7: Attempting to replace Bob's folder using Alice's backup MUST fail (not silently keep or delete Bob!)
    let replace_err = super::finalize_restored_wallet_and_reconcile_l2(
        &user_bkp,
        BackupRestoreCredentials::Mnemonic {
            phrase: PHRASE,
            passphrase: None,
            language: human_money_core::MnemonicLanguage::English,
        },
        pass,
        "inst-f7".to_string(),
        Some(&bob_folder),
        &wallet_dir,
        &standards_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .await
    .expect_err("S07-F7: replacing another user's folder via poisoned profile_metadata.json must fail closed");
    assert!(
        replace_err
            .message
            .contains("cryptographic ownership could not be verified"),
        "unexpected metadata spoof replace error: {}",
        replace_err.message
    );
    assert!(
        wallet_dir.join(&bob_folder).exists(),
        "S07-F7: victim folder must NOT be deleted"
    );

    // 2. S07-F8: Restoring Alice cleanly must NOT delete user_bkp outside tmp_restore_dir
    let ok_res = super::finalize_restored_wallet_and_reconcile_l2(
        &user_bkp,
        BackupRestoreCredentials::Mnemonic {
            phrase: PHRASE,
            passphrase: None,
            language: human_money_core::MnemonicLanguage::English,
        },
        pass,
        "inst-f8".to_string(),
        None,
        &wallet_dir,
        &standards_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .await;
    assert!(ok_res.is_ok());
    assert!(
        user_bkp.exists(),
        "S07-F8: backup file outside tmp_restore_dir whose path contains 'tmp_restore' must NOT be deleted"
    );
}

#[tokio::test]
async fn s07_f10_f17_uncached_ack_rejected_no_tofu_and_timeout_zero_backup_status() {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, MockSyncServer, ALICE_PHRASE,
    };

    let base_dir = temp_test_dir("s07_f10_f17_no_tofu_timeout_zero");
    let wallet_dir = base_dir.join("wallet");
    let password = "TestPassword123!";
    let service = setup_sync_test_app(&wallet_dir, "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);

    // Configure an uncached mirror (no verified l2_probe_cache entry) -> SlotAckReceipt must NOT be accepted via TOFU!
    let (_admin_sk, admin_vk, _) = humoco_market::derive_drop_admin_keypair(&[0x77u8; 32], 0);
    let drop_pub = hex::encode(admin_vk.to_bytes());
    let server = MockSyncServer::start("no_tofu_bkp".to_string(), drop_pub.clone()).await;
    let stealth_pk = {
        let s = state.service.lock().unwrap();
        let sk = s
            .with_wallet_and_identity(|_w, id| id.signing_key.clone())
            .unwrap();
        humoco_market::derive_member_stealth_pubkey(&sk, &drop_pub).unwrap()
    };
    server.members.lock().unwrap().push(stealth_pk);

    let write_url = format!("{}/sync.php", server.base_url);
    let read_url = format!("{}/no_tofu_bkp", server.base_url);
    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.sync_backup_enabled = true;
                policy.market_selected_syncs = vec![crate::models::FrontendSyncDescriptor {
                    write_url: write_url.clone(),
                    read_url: read_url.clone(),
                    drop_pub: drop_pub.clone(),
                    ..Default::default()
                }];
                // Also add a revoked public sync that must be ignored
                policy.public_syncs = vec![crate::settings::StoredPublicSync {
                    write_url: "https://revoked.example.org/sync.php".to_string(),
                    read_url: "https://revoked.example.org/data".to_string(),
                    drop_pub: "99".repeat(32),
                    register_url: None,
                    access_pubkey: "88".repeat(32),
                    enabled: true,
                    authorized_channels: vec![],
                    status: "revoked".to_string(),
                    sunset_at: None,
                    revocation_reason: None,
                    replacement: None,
                    ..Default::default()
                }];
            })
            .unwrap();
    }

    let res = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res.uploaded_to, 1);
    assert_eq!(res.authorized_targets, 1);

    let stored_sync_state: crate::state::StoredBackupSyncState = {
        let mut s = state.service.lock().unwrap();
        crate::state::load_store_or_default(
            &mut s,
            crate::state::STORE_BACKUP_SYNC_STATE,
            Some(password),
        )
        .unwrap()
    };
    let norm_url = normalize_sync_url(&write_url);
    let mirror = stored_sync_state
        .mirrors_by_write_url
        .get(&norm_url)
        .expect("mirror state must be keyed by normalized write_url");
    assert!(
        mirror.last_slot_ack.is_none(),
        "S07-F10: uncached mirror SlotAckReceipt must NOT be accepted via TOFU"
    );

    // S07-F17: get_backup_status_impl must work under session_timeout_seconds == 0 with cached own_sync_descriptor
    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.session_timeout_seconds = 0;
                policy.market_selected_syncs.clear();
                policy.public_syncs.clear();
            })
            .unwrap();
        let own_admin = crate::state::StoredSyncAdmin {
            descriptor: humoco_market::DropDescriptor {
                write_url: write_url.clone(),
                read_url: read_url.clone(),
                slot_id: None,
                drop_pub: drop_pub.clone(),
            },
            sync_index: 0,
            data_dir: "no_tofu_bkp".to_string(),
            max_members: 50,
            max_total_storage_mb: 100,
            max_user_storage_mb: 10,
            policies: Default::default(),
            allow: vec![],
            last_members_hash: Default::default(),
            revocation: None,
        };
        crate::state::save_store(
            &mut s,
            crate::state::STORE_SYNC_ADMIN,
            &Some(own_admin),
            Some(password),
        )
        .unwrap();
    }

    let mut reloaded_svc = AppService::new(&wallet_dir).unwrap();
    let folder = reloaded_svc.list_profiles().unwrap()[0].folder_name.clone();
    reloaded_svc
        .login(&folder, password, false, "device-drops-test".to_string())
        .unwrap();
    let reloaded_state = create_test_state(AppService::new(&wallet_dir).unwrap());
    {
        reloaded_state
            .initialize_profile_session(&mut reloaded_svc, password)
            .unwrap();
        *reloaded_state.service.lock().unwrap() = reloaded_svc;
    }

    let status = super::get_backup_status_impl(&reloaded_state).unwrap();
    assert!(
        status.has_authorized_sync_backup_target,
        "S07-F17: get_backup_status_impl must read cached own_sync_descriptor under timeout == 0"
    );
}

#[tokio::test]
async fn s07_f1_reconcile_restored_wallet_blocks_clear_when_fork_alert_with_offline_and_anchored_vouchers(
) {
    use crate::test_support::{create_test_state, setup_test_app, ALICE_PHRASE};
    use human_money_core::humoco_proto::manifest::{AnchorAuthority, AnchorManifest, NominatedBy};
    use human_money_core::models::voucher::{NewVoucherData, ValueDefinition};

    let base_dir = temp_test_dir("s07_f1_fork_with_anchored_and_offline");
    let password = "TestPassword123!";
    let svc = setup_test_app(&base_dir, "Alice", ALICE_PHRASE, password);
    let state = create_test_state(svc);

    // Start a mock server acting as a healthy L2 static lock server for the anchored voucher
    let (admin_sk, admin_vk, _) = humoco_market::derive_drop_admin_keypair(&[0x55u8; 32], 0);
    let drop_pub = hex::encode(admin_vk.to_bytes());
    let server = crate::test_support::MockSyncServer::start("f1_l2".to_string(), drop_pub).await;
    let lock_pub_bytes =
        human_money_core::humoco_proto::decode_hex_fixed::<32>(&server.lock_pubkey).unwrap();

    let manifest = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![crate::sync_client::signed_server_entry_for_test(
            format!("{}/sync.php", server.base_url),
            format!("{}/f1_l2", server.base_url),
            &admin_sk,
            lock_pub_bytes,
            NominatedBy::Creator,
        )],
        authority: AnchorAuthority {
            creator_mig_pub: [0x22u8; 32],
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: 20294,
    };
    let anchor_id = manifest.rev1_anchor_id().unwrap();

    {
        let ft_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let mut s = state.lock_service().unwrap();
        let creator = s.with_wallet(|w| w.profile.to_public_profile()).unwrap();

        // 1. Active offline voucher (N=0)
        s.create_new_voucher(
            &ft_toml,
            NewVoucherData {
                validity_duration: Some("P1Y".to_string()),
                non_redeemable_test_voucher: false,
                nominal_value: ValueDefinition {
                    amount: "20.00".to_string(),
                    unit: "FT".to_string(),
                    ..Default::default()
                },
                collateral: None,
                creator_profile: creator.clone(),
                layer2_anchor: None,
                required_signatures: std::collections::BTreeMap::new(),
            },
            Some(password),
        )
        .unwrap();

        // 2. Active anchored voucher (N=1) with manifest stored in wallet
        s.update_l2_anchor_manifest(manifest, Some(password))
            .unwrap();
        s.create_new_voucher(
            &ft_toml,
            NewVoucherData {
                validity_duration: Some("P1Y".to_string()),
                non_redeemable_test_voucher: false,
                nominal_value: ValueDefinition {
                    amount: "30.00".to_string(),
                    unit: "FT".to_string(),
                    ..Default::default()
                },
                collateral: None,
                creator_profile: creator,
                layer2_anchor: Some(anchor_id),
                required_signatures: std::collections::BTreeMap::new(),
            },
            Some(password),
        )
        .unwrap();

        // 3. Set active fork_detected alert + ForkDetected seal lock + pending_restore_l2_reconciliation
        s.persist_seal_lock_reason(
            human_money_core::models::seal::SealLockReason::ForkDetected,
            Some(password),
        )
        .unwrap();
        state
            .save_internal_lifecycle(
                &mut s,
                crate::settings::InternalLifecycleState {
                    pending_restore_l2_reconciliation: true,
                    wallet_sync_alert: Some(crate::settings::WalletSyncAlert {
                        kind: "fork_detected".to_string(),
                        mirror_write_url: "https://sync.example.org/sync.php".to_string(),
                        remote_epoch: Some(1),
                        remote_tx_nonce: Some(4),
                        local_epoch: 1,
                        local_tx_nonce: 2,
                        detected_at: "2026-11-21T00:00:00Z".to_string(),
                        has_signed_ack_proof: true,
                    }),
                    ..Default::default()
                },
                Some(password),
            )
            .unwrap();
    }

    let res = super::reconcile_restored_wallet_l2_impl(Some(password.to_string()), &state)
        .await
        .unwrap();
    assert_eq!(res.active_voucher_queries_count, 1);
    assert!(
        res.pending_restore_l2_reconciliation,
        "S07-F1: fork alert + active offline voucher must keep pending_restore_l2_reconciliation locked even when anchored voucher resolves"
    );
    let seal_lock = state
        .lock_service()
        .unwrap()
        .get_seal_lock_reason(Some(password))
        .unwrap();
    assert_eq!(
        seal_lock,
        Some(human_money_core::models::seal::SealLockReason::ForkDetected),
        "S07-F1: ForkDetected seal lock must NOT be cleared while offline voucher is exposed"
    );
}

async fn setup_3way_backup_harness(
    dir_tag: &str,
    password: &str,
) -> (
    TempDirGuard,
    crate::AppState,
    crate::test_support::MockSyncServer,
    crate::test_support::MockSyncServer,
    crate::test_support::MockSyncServer,
    String,
) {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, MockSyncServer, ALICE_PHRASE,
    };
    use rand::{rngs::OsRng, RngCore};

    let base_dir = temp_test_dir(dir_tag);
    let service = setup_sync_test_app(&base_dir.join("wallet"), "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);

    let pk1 = crate::test_support::test_ed25519_pub_hex(0x61);
    let pk2 = crate::test_support::test_ed25519_pub_hex(0x62);
    let pk3 = crate::test_support::test_ed25519_pub_hex(0x63);

    let m1 = MockSyncServer::start("bkp1".to_string(), pk1.clone()).await;
    let m2 = MockSyncServer::start("bkp2".to_string(), pk2.clone()).await;
    let m3 = MockSyncServer::start("bkp3".to_string(), pk3.clone()).await;

    let my_ed_sk = {
        let s = state.service.lock().unwrap();
        s.with_wallet_and_identity(|_, id| id.signing_key.clone())
            .unwrap()
    };
    for (srv, pk) in [(&m1, &pk1), (&m2, &pk2), (&m3, &pk3)] {
        let stealth = humoco_market::derive_member_stealth_pubkey(&my_ed_sk, pk).unwrap();
        srv.members.lock().unwrap().push(stealth);
    }

    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.sync_backup_enabled = true;
                policy.market_selected_syncs = vec![
                    crate::models::FrontendSyncDescriptor {
                        write_url: format!("{}/sync.php", m1.base_url),
                        read_url: format!("{}/bkp1", m1.base_url),
                        drop_pub: pk1,
                        status: "active".to_string(),
                        ..Default::default()
                    },
                    crate::models::FrontendSyncDescriptor {
                        write_url: format!("{}/sync.php", m2.base_url),
                        read_url: format!("{}/bkp2", m2.base_url),
                        drop_pub: pk2,
                        status: "active".to_string(),
                        ..Default::default()
                    },
                    crate::models::FrontendSyncDescriptor {
                        write_url: format!("{}/sync.php", m3.base_url),
                        read_url: format!("{}/bkp3", m3.base_url),
                        drop_pub: pk3,
                        status: "active".to_string(),
                        ..Default::default()
                    },
                ];
            })
            .unwrap();

        let mut big_random = vec![0u8; 150 * 1024];
        OsRng.fill_bytes(&mut big_random);
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "large_wallet_data",
            &big_random,
            Some(password),
        )
        .unwrap();
    }

    let seal_hash = {
        let s = state.service.lock().unwrap();
        s.get_current_seal()
            .ok()
            .flatten()
            .and_then(|seal| seal.compute_hash().ok())
            .unwrap_or_default()
    };
    (base_dir, state, m1, m2, m3, seal_hash)
}

#[tokio::test]
async fn wave2_backup_3way_base_convergence_prevents_delta_ping_pong() {
    let password = "TestPassword123!";
    let (_base_dir, state, m1, m2, m3, _seal) =
        setup_3way_backup_harness("wave2_backup_3way_converge", password).await;

    let r1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(r1.uploaded_to, 3, "errors: {:?}", r1.errors);

    // Wipe m3's remote Base + mutate local state -> m3 forces Base; ALL 3 converge onto new base_sha256
    m3.slots.lock().unwrap().clear();
    m3.etags.lock().unwrap().clear();
    {
        let mut s = state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "after_wipe_delta",
            b"step-2",
            Some(password),
        )
        .unwrap();
    }
    let r2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(r2.uploaded_to, 3, "errors: {:?}", r2.errors);

    {
        let mut s = state.service.lock().unwrap();
        let st = crate::state::load_store_or_default(
            &mut s,
            crate::state::STORE_BACKUP_SYNC_STATE,
            Some(password),
        )
        .unwrap();
        let k1 = crate::services::common::normalize_sync_url(&format!("{}/sync.php", m1.base_url));
        let k2 = crate::services::common::normalize_sync_url(&format!("{}/sync.php", m2.base_url));
        let k3 = crate::services::common::normalize_sync_url(&format!("{}/sync.php", m3.base_url));
        let sha1 = st.mirrors_by_write_url[&k1].base_manifest_sha256.clone();
        let sha2 = st.mirrors_by_write_url[&k2].base_manifest_sha256.clone();
        let sha3 = st.mirrors_by_write_url[&k3].base_manifest_sha256.clone();
        assert_eq!(
            sha1, sha2,
            "m1 & m2 must converge onto identical base_sha256"
        );
        assert_eq!(
            sha2, sha3,
            "m2 & m3 must converge onto identical base_sha256"
        );
    }

    // Round 3 uses compact Delta cleanly without Base ping-pong
    {
        let mut s = state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "delta_after_converge",
            b"step-3",
            Some(password),
        )
        .unwrap();
    }
    let r3 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(r3.uploaded_to, 3, "errors: {:?}", r3.errors);
    assert!(r3.padded_bytes < 131_072);
}

#[tokio::test]
async fn wave2_backup_mirror3_head_error_keeps_backup_dirty() {
    let password = "TestPassword123!";
    let (_base_dir, state, _m1, _m2, mut m3, _seal) =
        setup_3way_backup_harness("wave2_backup_m3_head_err", password).await;

    let r1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(r1.uploaded_to, 3);

    m3._shutdown_tx
        .take()
        .expect("m3 shutdown channel must exist")
        .send(())
        .expect("m3 shutdown send must succeed");
    {
        let mut s = state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "mirror3_down_mut",
            b"step-4",
            Some(password),
        )
        .unwrap();
        let mut lc = state
            .get_or_load_internal_lifecycle(&mut s, Some(password))
            .unwrap();
        lc.backup_dirty = true;
        state
            .save_internal_lifecycle(&mut s, lc, Some(password))
            .unwrap();
    }
    let r2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(r2.uploaded_to, 2);
    assert!(!r2.errors.is_empty());
    let mut s = state.service.lock().unwrap();
    let lc = state
        .get_or_load_internal_lifecycle(&mut s, Some(password))
        .unwrap();
    assert!(
        lc.backup_dirty,
        "backup_dirty must remain true when Mirror #3 fails HEAD capability probe"
    );
}

#[tokio::test]
async fn wave5_backup_caps_authorized_mirrors_at_top3_with_fallthrough() {
    let password = "TestPassword123!";
    let (_base_dir, state, m1, m2, m3, _seal) =
        setup_3way_backup_harness("wave5_backup_top3_cap", password).await;
    let pk4 = crate::test_support::test_ed25519_pub_hex(0x64);
    let m4 = crate::test_support::MockSyncServer::start("bkp4".to_string(), pk4.clone()).await;
    let m4_write_url =
        humoco_market::canonicalize_write_url(&format!("{}/sync.php", m4.base_url)).unwrap();
    let acc4 = {
        let s = state.service.lock().unwrap();
        let id_ctx =
            crate::services::common::SyncIdentityContext::from_service(&s, Some(password)).unwrap();
        let (_, _, acc) =
            humoco_market::derive_public_drop_keypair(&id_ctx.master_seed, &m4_write_url).unwrap();
        acc
    };
    m4.members.lock().unwrap().push(acc4.clone());

    // Add a genuinely authorized 4th public sync -> total 4 eligible, must cap uploads at 3 (skipping m4)
    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.public_syncs.push(crate::settings::StoredPublicSync {
                    write_url: m4_write_url.clone(),
                    read_url: format!("{}/bkp4", m4.base_url),
                    drop_pub: pk4,
                    access_pubkey: acc4,
                    enabled: true,
                    authorized_channels: vec!["backup".to_string()],
                    status: "active".to_string(),
                    ..Default::default()
                });
            })
            .unwrap();
    }

    let res = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res.authorized_targets, 3);
    assert_eq!(res.uploaded_to, 3);
    assert!(!m1.slots.lock().unwrap().is_empty());
    assert!(!m2.slots.lock().unwrap().is_empty());
    assert!(!m3.slots.lock().unwrap().is_empty());
    assert!(
        m4.slots.lock().unwrap().is_empty(),
        "Standby #4 backup mirror must NOT receive uploads when Top-3 succeed"
    );

    // Revoke authorization on Mirror #1 -> fallthrough must promote authorized #4 to maintain 3-way redundancy
    m1.members.lock().unwrap().clear();
    {
        let mut s = state.service.lock().unwrap();
        let mut bstate = crate::state::load_store_or_default(
            &mut s,
            crate::state::STORE_BACKUP_SYNC_STATE,
            Some(password),
        )
        .unwrap();
        bstate.base_manifest_sha256 = None;
        bstate.mirrors_by_write_url.clear();
        crate::state::save_store(
            &mut s,
            crate::state::STORE_BACKUP_SYNC_STATE,
            &bstate,
            Some(password),
        )
        .unwrap();
    }
    let res2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(res2.authorized_targets, 3);
    assert_eq!(res2.uploaded_to, 3);
    assert!(
        !m4.slots.lock().unwrap().is_empty(),
        "Standby #4 backup mirror must receive fallthrough upload when Mirror #1 becomes unauthorized"
    );
}

#[test]
fn export_wallet_backup_file_requires_full_access_and_preserves_dirty_state() {
    let base_dir = temp_test_dir("export_wallet_full_gate_no_dirty_clear");
    let password = "TestPassword123!";
    let service = setup_test_app(&base_dir.join("wallet"), "Alice", password);
    let state = crate::test_support::create_test_state(service);

    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_internal_lifecycle(&mut s, Some(password), |lc| {
                lc.backup_dirty = true;
                lc.last_backup_at = None;
            })
            .unwrap();
        let folder = s.list_profiles().unwrap()[0].folder_name.clone();
        s.enable_secondary_auth(
            password,
            "123456",
            human_money_core::SecondaryScope::DailyPay,
        )
        .unwrap();
        s.logout();
        let mode = s
            .login_with_secondary(&folder, "123456", false, "device-test-1".into())
            .unwrap();
        assert_eq!(mode, human_money_core::AccessMode::DailyPay);
    }

    let daily_err = export_wallet_backup_file_with_standards_impl(
        crate::models::BackupProtectionMode::MnemonicOnly,
        None,
        Some("123456"),
        &state,
        HashMap::new(),
    )
    .unwrap_err();
    assert_eq!(daily_err.code, "error.auth.insufficientAccessMode");

    let exported = export_wallet_backup_file_with_standards_impl(
        crate::models::BackupProtectionMode::MnemonicOnly,
        None,
        Some(password),
        &state,
        HashMap::new(),
    )
    .unwrap();

    assert!(exported.summary.total_blobs > 0);
    assert!(exported.summary.destination_path.is_empty());
    let parsed = parse_portable_backup_container(exported.container_json.as_bytes())
        .expect("container_json must parse as valid humoco-app-backup-v1");
    assert_eq!(parsed.container_format, BACKUP_CONTAINER_FORMAT_V1);
    assert_eq!(parsed.blobs_hex.len(), exported.summary.total_blobs);

    let mut s = state.service.lock().unwrap();
    let lc = state
        .get_or_load_internal_lifecycle(&mut s, Some(password))
        .unwrap();
    assert!(
        lc.backup_dirty,
        "export_wallet_backup_file must NOT clear backup_dirty before frontend write succeeds"
    );
    assert_eq!(
        lc.last_backup_at, None,
        "export_wallet_backup_file must NOT set last_backup_at before frontend write succeeds"
    );
}

#[test]
fn mark_wallet_backup_exported_requires_full_access_and_clears_dirty_flag() {
    let base_dir = temp_test_dir("mark_exported_full_gate");
    let password = "TestPassword123!";
    let service = setup_test_app(&base_dir.join("wallet"), "Alice", password);
    let state = crate::test_support::create_test_state(service);

    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_internal_lifecycle(&mut s, Some(password), |lc| {
                lc.backup_dirty = true;
                lc.last_backup_at = None;
            })
            .unwrap();
        let folder = s.list_profiles().unwrap()[0].folder_name.clone();
        s.enable_secondary_auth(
            password,
            "123456",
            human_money_core::SecondaryScope::DailyPay,
        )
        .unwrap();
        s.logout();
        let mode = s
            .login_with_secondary(&folder, "123456", false, "device-test-1".into())
            .unwrap();
        assert_eq!(mode, human_money_core::AccessMode::DailyPay);
    }

    let daily_err = mark_wallet_backup_exported_impl(Some("123456"), &state).unwrap_err();
    assert_eq!(daily_err.code, "error.auth.insufficientAccessMode");

    {
        let mut s = state.service.lock().unwrap();
        let lc_before = state
            .get_or_load_internal_lifecycle(&mut s, Some(password))
            .unwrap();
        assert!(lc_before.backup_dirty);
        assert_eq!(lc_before.last_backup_at, None);
    }

    mark_wallet_backup_exported_impl(Some(password), &state).unwrap();

    let mut s = state.service.lock().unwrap();
    let lc_after = state
        .get_or_load_internal_lifecycle(&mut s, Some(password))
        .unwrap();
    assert!(!lc_after.backup_dirty);
    assert!(
        lc_after.last_backup_at.is_some(),
        "mark_wallet_backup_exported_impl must set last_backup_at after Full elevation"
    );
}

#[tokio::test]
async fn restore_n0_voucher_locks_pending_reconciliation_and_confirm_command_unlocks_active() {
    use human_money_core::models::profile::PublicProfile;
    use human_money_core::models::voucher::{NewVoucherData, ValueDefinition};
    use human_money_core::wallet::instance::VoucherStatus;

    let base_dir = temp_test_dir("restore_confirm_n0_unspent");
    let password = "TestPassword123!";
    let std_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();

    let mut svc = setup_test_app(&base_dir.join("src"), "Alice N0", password);
    let uid = svc.with_wallet(|w| w.get_user_id().to_string()).unwrap();
    let voucher = svc
        .create_new_voucher(
            &std_toml,
            NewVoucherData {
                creator_profile: PublicProfile {
                    id: Some(uid.clone()),
                    ..Default::default()
                },
                nominal_value: ValueDefinition {
                    amount: "25".into(),
                    ..Default::default()
                },
                layer2_anchor: None,
                ..Default::default()
            },
            Some(password),
        )
        .unwrap();
    let local_id = human_money_core::Wallet::calculate_local_instance_id(&voucher, &uid).unwrap();

    let (_outcome, restored_state) =
        export_and_finalize_restore_for_test(&base_dir, "restored", &mut svc, password).await;

    let status_before = restored_state
        .lock_service()
        .unwrap()
        .with_wallet(|w| w.get_voucher_instance(&local_id).unwrap().status.clone())
        .unwrap();
    assert_eq!(
        status_before,
        VoucherStatus::PendingReconciliation {
            has_l2_anchor: false,
            restore_status: human_money_core::wallet::instance::PendingRestoreStatus::Active,
        }
    );

    let next_status = {
        let mut s = restored_state.lock_service().unwrap();
        s.confirm_restored_voucher_unspent(&local_id, Some(password))
            .unwrap()
    };
    assert_eq!(next_status, VoucherStatus::Active);

    let status_after = restored_state
        .lock_service()
        .unwrap()
        .with_wallet(|w| w.get_voucher_instance(&local_id).unwrap().status.clone())
        .unwrap();
    assert_eq!(status_after, VoucherStatus::Active);
}

#[tokio::test]
async fn ws6_reconcile_restored_wallet_l2_requires_full_access_and_rejects_dailypay() {
    let dir = temp_test_dir("ws6_reconcile_full_gate");
    let master_pw = "MasterSecret99!";
    let pin = "654321";
    let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
        &dir,
        &human_money_core::test_utils::ACTORS.alice,
        "Alice",
        master_pw,
    );
    svc.unlock_session(master_pw, 600).unwrap();
    let folder = svc.list_profiles().unwrap()[0].folder_name.clone();
    svc.enable_secondary_auth(master_pw, pin, human_money_core::SecondaryScope::DailyPay)
        .unwrap();
    svc.logout();
    let mode = svc
        .login_with_secondary(&folder, pin, false, "test-id".into())
        .unwrap();
    assert_eq!(mode, human_money_core::AccessMode::DailyPay);

    let state = crate::test_support::create_test_state(svc);
    let err = super::reconcile_restored_wallet_l2_impl(None, &state)
        .await
        .expect_err("DailyPay PIN session without master password must be rejected");
    assert_eq!(err.code, "error.auth.insufficientAccessMode");

    let ok_res = super::reconcile_restored_wallet_l2_impl(Some(master_pw.to_string()), &state)
        .await
        .expect("explicit master password must authorize reconcile_restored_wallet_l2");
    assert!(!ok_res.pending_restore_l2_reconciliation);
}

#[tokio::test]
async fn test_10c_fork_alert_locks_expired_and_incomplete_and_reconcile_tracks_expired_offline() {
    let dir_guard = temp_test_dir("10c_fork_expired");
    let pw = "Pw10cFork!";
    let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
        &dir_guard.0,
        &human_money_core::test_utils::ACTORS.alice,
        "Alice10cApp",
        pw,
    );
    let uid = svc.with_wallet(|w| w.get_user_id().to_string()).unwrap();

    // Seed an offline (N=0) Expired voucher AND an offline Incomplete voucher + stale_local_backup alert.
    svc.create_new_voucher(
        &human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML,
        human_money_core::models::voucher::NewVoucherData {
            creator_profile: human_money_core::models::profile::PublicProfile {
                id: Some(uid.clone()),
                ..Default::default()
            },
            nominal_value: human_money_core::models::voucher::ValueDefinition {
                amount: "20.00".into(),
                ..Default::default()
            },
            validity_duration: Some("P1Y".into()),
            ..Default::default()
        },
        Some(pw),
    )
    .unwrap();
    svc.create_new_voucher(
        &human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML,
        human_money_core::models::voucher::NewVoucherData {
            creator_profile: human_money_core::models::profile::PublicProfile {
                id: Some(uid),
                ..Default::default()
            },
            nominal_value: human_money_core::models::voucher::ValueDefinition {
                amount: "30.00".into(),
                ..Default::default()
            },
            validity_duration: Some("P1Y".into()),
            ..Default::default()
        },
        Some(pw),
    )
    .unwrap();
    {
        let (w, _) = svc.get_unlocked_mut_for_test();
        let mut iter = w.voucher_store.vouchers.values_mut();
        iter.next().unwrap().status = human_money_core::VoucherStatus::Expired;
        iter.next().unwrap().status = human_money_core::VoucherStatus::Incomplete {
            reasons: vec![
                human_money_core::wallet::instance::ValidationFailureReason::RequiredSignatureMissing {
                    role_description: "guarantor".into(),
                },
            ],
        };
    }
    svc.flush_wallet_and_seal_for_test(Some(pw)).unwrap();
    let state = crate::test_support::create_test_state(svc);
    {
        let mut s = state.lock_service().unwrap();
        state
            .mutate_internal_lifecycle(&mut s, Some(pw), |lc| {
                lc.pending_restore_l2_reconciliation = true;
                lc.wallet_sync_alert = Some(crate::settings::WalletSyncAlert {
                    kind: "stale_local_backup".to_string(),
                    mirror_write_url: "https://sync.example.org/sync.php".to_string(),
                    remote_epoch: Some(1),
                    remote_tx_nonce: Some(2),
                    local_epoch: 1,
                    local_tx_nonce: 1,
                    detected_at: "2026-11-21T00:00:00Z".to_string(),
                    has_signed_ack_proof: false,
                });
            })
            .unwrap();
    }

    let res = super::reconcile_restored_wallet_l2_impl(Some(pw.to_string()), &state)
        .await
        .unwrap();
    assert!(
        res.pending_restore_l2_reconciliation,
        "#10c: stale_local_backup + offline Expired/Incomplete vouchers must keep pending_restore_l2_reconciliation locked"
    );
}

async fn spawn_static_404_http_server() -> (u16, tokio::task::JoinHandle<()>) {
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await;
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
            });
        }
    });
    (port, handle)
}

struct Mock404Setup {
    _dir: TempDirGuard,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    state: crate::state::AppState,
    lid: String,
}

impl Drop for Mock404Setup {
    fn drop(&mut self) {
        for h in &self.tasks {
            h.abort();
        }
    }
}

async fn setup_2of3_404_anchored_wallet(
    name: &str,
    pw: &str,
    set_fork_lock: bool,
    initial_pending_reconcile: bool,
) -> Mock404Setup {
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::humoco_proto::{
        encode_quarter, AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy,
    };
    use human_money_core::models::profile::PublicProfile;
    use human_money_core::models::voucher::{NewVoucherData, ValueDefinition};
    use human_money_core::services::l2_gateway;

    let dir_guard = temp_test_dir(name);
    let (p0, h0) = spawn_static_404_http_server().await;
    let (p1, h1) = spawn_static_404_http_server().await;

    let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p2_dead = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);

    let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
        &dir_guard.0,
        &human_money_core::test_utils::ACTORS.alice,
        "Alice2of3",
        pw,
    );
    let uid = svc.with_wallet(|w| w.get_user_id().to_string()).unwrap();
    let anchor_nonce = [88u8; 32];
    let creator_mig_pub = svc
        .with_wallet_and_identity(|_, id| {
            l2_gateway::derive_anchor_mig_signing_key(id, &anchor_nonce)
                .map(|k| k.verifying_key().to_bytes())
        })
        .unwrap()
        .unwrap();
    let retain_q = encode_quarter(2035, 4).unwrap();
    let sk0 = SigningKey::from_bytes(&[81u8; 32]);
    let sk1 = SigningKey::from_bytes(&[82u8; 32]);
    let sk2 = SigningKey::from_bytes(&[83u8; 32]);
    let lp0 = sk0.verifying_key().to_bytes();
    let lp1 = sk1.verifying_key().to_bytes();
    let se0 = crate::sync_client::signed_server_entry_for_test(
        format!("http://127.0.0.1:{p0}/sync.php"),
        format!("http://127.0.0.1:{p0}/d"),
        &sk0,
        lp0,
        NominatedBy::Creator,
    );
    let se1 = crate::sync_client::signed_server_entry_for_test(
        format!("http://127.0.0.1:{p1}/sync.php"),
        format!("http://127.0.0.1:{p1}/d"),
        &sk1,
        lp1,
        NominatedBy::Creator,
    );
    let se2 = crate::sync_client::signed_server_entry_for_test(
        format!("http://127.0.0.1:{p2_dead}/sync.php"),
        format!("http://127.0.0.1:{p2_dead}/d"),
        &sk2,
        sk2.verifying_key().to_bytes(),
        NominatedBy::Creator,
    );
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 2,
        servers: vec![se0.clone(), se1.clone(), se2],
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    let anchor_id = manifest.rev1_anchor_id().unwrap();
    let tickets: Vec<GenesisTicket> = [
        (&sk0, lp0),
        (&sk1, lp1),
        (&sk2, sk2.verifying_key().to_bytes()),
    ]
    .into_iter()
    .map(|(sk, lp)| {
        let mut t = GenesisTicket {
            anchor_id,
            retain_until_quarter: retain_q,
            issued_at: 1_760_000_000,
            lock_pub: lp,
            sig: [0u8; 64],
            bound_root_slot: None,
        };
        t.sig = sk.sign(&t.digest()).to_bytes();
        t
    })
    .collect();
    svc.register_l2_anchor_template_with_nonce(
        manifest.clone(),
        tickets,
        Some(&anchor_nonce),
        Some(pw),
    )
    .unwrap();
    svc.update_l2_anchor_manifest(manifest, Some(pw)).unwrap();
    svc.create_new_voucher(
        &human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML,
        NewVoucherData {
            creator_profile: PublicProfile {
                id: Some(uid),
                ..Default::default()
            },
            nominal_value: ValueDefinition {
                amount: "25.00".into(),
                ..Default::default()
            },
            layer2_anchor: Some(anchor_id),
            ..Default::default()
        },
        Some(pw),
    )
    .unwrap();
    let lid = svc
        .with_wallet(|w| w.voucher_store.vouchers.keys().next().unwrap().clone())
        .unwrap();
    if initial_pending_reconcile {
        let (w, _) = svc.get_unlocked_mut_for_test();
        w.voucher_store.vouchers.get_mut(&lid).unwrap().status =
            human_money_core::VoucherStatus::PendingReconciliation {
                has_l2_anchor: true,
                restore_status: human_money_core::wallet::instance::PendingRestoreStatus::Active,
            };
        svc.flush_wallet_and_seal_for_test(Some(pw)).unwrap();
    }
    if set_fork_lock {
        svc.persist_seal_lock_reason(
            human_money_core::models::seal::SealLockReason::ForkDetected,
            Some(pw),
        )
        .unwrap();
    }
    let state = crate::test_support::create_test_state(svc);
    {
        let mut s = state.lock_service().unwrap();
        let make_probe = |se: &human_money_core::humoco_proto::ServerEntry| {
            let lock_pub = hex::encode(se.lock_pub);
            let admin_pub = hex::encode(se.admin_pub);
            crate::sync_client::FrontendLockServerProbeResult {
                write_url: se.write_url.clone(),
                read_url: se.read_url.clone(),
                drop_pub: admin_pub.clone(),
                admin_pub: admin_pub.clone(),
                lock_pub: lock_pub.clone(),
                delegation_valid: true,
                waf_probe_passed: true,
                selftest_passed: true,
                key_leak_safe: true,
                passed: true,
                latency_ms: 1,
                max_retention_quarter: retain_q,
                pow_base_bits: 0,
                allow_pow_tickets: false,
                ticket_pow_bits: 0,
                inode_warning: false,
                used_inodes: 0,
                max_inodes: 1000,
                max_entries_per_bucket: None,
                max_entries_per_bound_bucket: None,
                probed_at_secs: 1_760_000_000,
                delegation: Some(crate::sync_client::SyncLockDelegationDto {
                    admin_pub,
                    lock_pub,
                    write_url: se.write_url.clone(),
                    read_url: se.read_url.clone(),
                    issued_at: se.locator_issued_at,
                    sig: hex::encode(se.locator_sig),
                }),
                error: None,
            }
        };
        state
            .mutate_internal_lifecycle(&mut s, Some(pw), |lc| {
                lc.pending_restore_l2_reconciliation = true;
                lc.l2_probe_cache
                    .insert(hex::encode(se0.lock_pub), make_probe(&se0));
                lc.l2_probe_cache
                    .insert(hex::encode(se1.lock_pub), make_probe(&se1));
                if set_fork_lock {
                    lc.wallet_sync_alert = Some(crate::settings::WalletSyncAlert {
                        kind: "fork_detected".to_string(),
                        mirror_write_url: "https://sync.example.org/sync.php".to_string(),
                        remote_epoch: Some(1),
                        remote_tx_nonce: Some(2),
                        local_epoch: 1,
                        local_tx_nonce: 1,
                        detected_at: "2026-11-21T00:00:00Z".to_string(),
                        has_signed_ack_proof: false,
                    });
                }
            })
            .unwrap();
    }
    Mock404Setup {
        _dir: dir_guard,
        tasks: vec![h0, h1],
        state,
        lid,
    }
}

#[tokio::test]
async fn test_10c_cleared_fork_inconclusive_404_keeps_restore_lock_and_returns_partial() {
    let pw = "Pw10cPartial!";
    let setup = setup_2of3_404_anchored_wallet("10c_cleared_fork_partial", pw, true, false).await;

    let res = super::reconcile_restored_wallet_l2_impl(Some(pw.to_string()), &setup.state)
        .await
        .unwrap();
    assert!(
        res.pending_restore_l2_reconciliation,
        "2-of-3 404 after ForkDetected clear is Inconclusive and MUST keep pending_restore_l2_reconciliation=true"
    );
    assert_eq!(res.l2_reconciliation_status, "partial");

    let s = setup.state.lock_service().unwrap();
    let v_status = s
        .with_wallet(|w| w.voucher_store.vouchers[&setup.lid].status.clone())
        .unwrap();
    assert!(
        matches!(
            v_status,
            human_money_core::VoucherStatus::PendingReconciliation {
                has_l2_anchor: true,
                restore_status: human_money_core::wallet::instance::PendingRestoreStatus::Active,
            }
        ),
        "voucher must transition to PendingReconciliation on partial 2-of-3 404, got {v_status:?}"
    );
}

#[tokio::test]
async fn test_10c_reconcile_if_pending_refuses_clear_when_anchored_pending_remains() {
    let pw = "Pw10cIfPending!";
    let setup = setup_2of3_404_anchored_wallet("10c_if_pending_partial", pw, false, true).await;
    let session = {
        let s = setup.state.lock_service().unwrap();
        setup.state.session_token_for_service(&s).unwrap()
    };

    let cleared = crate::services::l2_anchor_service::reconcile_restored_wallet_if_pending(
        &setup.state,
        &session,
        Some(pw),
    )
    .await
    .unwrap();
    assert!(
        !cleared,
        "reconcile_restored_wallet_if_pending must return false while PendingReconciliation {{ has_l2_anchor: true }} remains"
    );
    {
        let s = setup.state.lock_service().unwrap();
        assert!(
            crate::services::l2_anchor_service::has_pending_anchored_reconciliation_vouchers(&s),
            "helper must report true while PendingReconciliation {{ has_l2_anchor: true }} exists"
        );
    }
    let lc = setup
        .state
        .get_or_load_internal_lifecycle_locked(Some(pw))
        .unwrap();
    assert!(
        lc.pending_restore_l2_reconciliation,
        "global restore spend lock must remain true while anchored PendingReconciliation voucher remains"
    );
}

#[test]
fn sync_backup_folder_force_full_rejects_newer_manifest_and_mode_switch() {
    let base_dir = temp_test_dir("folder_rollback_guard");
    let wallet_dir = base_dir.join("wallet");
    let old_wallet_dir = base_dir.join("wallet_old");
    let sync_dir = base_dir.join("sync_folder");
    let password = "TestPassword123!";
    let mut service = setup_test_app(&wallet_dir, "Rollback Guard", password);

    let profiles = service.list_profiles().unwrap();
    let folder = profiles[0].folder_name.clone();

    // Recursive copy of wallet_dir while at initial tx_nonce
    fn copy_dir_all(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let dst_p = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir_all(&entry.path(), &dst_p);
            } else {
                fs::copy(entry.path(), dst_p).unwrap();
            }
        }
    }
    copy_dir_all(&wallet_dir, &old_wallet_dir);

    // Advance main service state (tx_nonce increases) and sync newer manifest to folder
    let ft_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
    let uid = service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    service
        .create_new_voucher(
            &ft_toml,
            human_money_core::NewVoucherData {
                nominal_value: human_money_core::ValueDefinition {
                    amount: "10.00".into(),
                    ..Default::default()
                },
                creator_profile: human_money_core::models::profile::PublicProfile {
                    id: Some(uid),
                    ..Default::default()
                },
                non_redeemable_test_voucher: true,
                ..Default::default()
            },
            Some(password),
        )
        .unwrap();
    sync_backup_folder_impl(
        &sync_dir,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        false,
        &mut service,
        HashMap::new(),
    )
    .unwrap();
    let newer_manifest_bytes = fs::read(sync_dir.join("manifest.enc")).unwrap();

    // Open stale copy at older tx_nonce and attempt force_full overwrite -> must reject fail-closed
    let mut old_service = AppService::new(&old_wallet_dir).unwrap();
    old_service
        .login(&folder, password, false, "device-test-1".to_string())
        .unwrap();
    let err = sync_backup_folder_impl(
        &sync_dir,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        true,
        &mut old_service,
        HashMap::new(),
    )
    .unwrap_err();
    assert!(
        err.message.to_lowercase().contains("newer")
            || err.message.to_lowercase().contains("rollback")
            || err.message.to_lowercase().contains("fork")
            || err.message.to_lowercase().contains("outdated"),
        "#13b: force_full folder sync must fail closed against newer remote manifest, got: {err:?}"
    );
    assert_eq!(
        fs::read(sync_dir.join("manifest.enc")).unwrap(),
        newer_manifest_bytes,
        "#13b: rejected force_full must not overwrite newer manifest.enc"
    );
}

#[test]
fn find_local_profile_collision_detects_when_multiple_integrity_siblings_exist() {
    let base_dir = temp_test_dir("multi_sibling_collision");
    let sync_dir = base_dir.join("sync_src");
    let password = "TestPassword123!";
    let mut service = setup_test_app(&base_dir, "Sibling A", password);
    let user_id = service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    sync_backup_folder_impl(
        &sync_dir,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        false,
        &mut service,
        HashMap::new(),
    )
    .unwrap();
    drop(service);

    // Restore a second local sibling into the SAME base_dir so 2 profiles hold valid integrity records for `user_id`
    let mut restore_svc = AppService::new(&base_dir).unwrap();
    let creds = BackupRestoreCredentials::Mnemonic {
        phrase: PHRASE,
        passphrase: None,
        language: human_money_core::MnemonicLanguage::English,
    };
    restore_backup_impl(
        &sync_dir,
        creds,
        password,
        "device-test-2".to_string(),
        &mut restore_svc,
    )
    .unwrap();
    drop(restore_svc);

    let svc = AppService::new(&base_dir).unwrap();
    let collision =
        find_local_profile_collision_impl(&base_dir, &svc, &user_id, None, &HashMap::new());
    assert_eq!(
        collision.as_ref().map(|c| c.user_id.as_str()),
        Some(user_id.as_str()),
        "#13b: multiple local profiles sharing integrity-verified user_id must still report collision"
    );
}

#[test]
fn test_e3_portable_and_folder_backup_blocked_when_seal_locked() {
    use human_money_core::models::seal::SealLockReason;

    let dir = temp_test_dir("e3_backup_lock");
    let pw = "PwE3BackupLock!";
    let init_wallet = |subdir: &str| {
        let wallet_dir = dir.join(subdir);
        let mut svc = AppService::new(&wallet_dir).unwrap();
        svc.create_profile(
            "AliceE3",
            PHRASE,
            None,
            pw,
            human_money_core::MnemonicLanguage::English,
            format!("dev-e3-app-{subdir}"),
            true,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
        svc.unlock_session(pw, 60).unwrap();
        svc
    };

    // Positive baseline: unlocked wallet exports both portable container & folder sync cleanly.
    let mut ok_svc = init_wallet("wallet_ok");
    crate::services::backup_service::local_io::build_portable_backup_container_impl(
        BackupProtection::MnemonicOnly,
        Some(pw),
        &mut ok_svc,
        HashMap::new(),
    )
    .expect("unlocked portable backup baseline must succeed");
    let ok_sync_dir = dir.join("sync_ok");
    crate::services::backup_service::local_io::sync_backup_folder_impl(
        &ok_sync_dir,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(pw),
        false,
        &mut ok_svc,
        HashMap::new(),
    )
    .expect("unlocked folder sync baseline must succeed");
    assert!(ok_sync_dir.join("manifest.enc").exists());

    let reasons = [
        (
            SealLockReason::ForkDetected,
            "error.security.walletLockedDueToFork",
            None,
        ),
        (
            SealLockReason::SupersededByHandover {
                target_epoch: 4,
                is_seed_recovery: false,
                detected_at: Utc::now().to_rfc3339(),
            },
            "error.security.supersededByHandover",
            Some("4"),
        ),
        (
            SealLockReason::ConcurrentCloneDetected {
                detected_at: Utc::now().to_rfc3339(),
            },
            "error.security.concurrentCloneDetected",
            None,
        ),
    ];

    for (idx, (reason, expected_code, expected_target_epoch)) in reasons.into_iter().enumerate() {
        let mut svc = init_wallet(&format!("wallet_locked_{idx}"));
        svc.persist_seal_lock_reason(reason, Some(pw)).unwrap();
        let port_err =
            crate::services::backup_service::local_io::build_portable_backup_container_impl(
                BackupProtection::MnemonicOnly,
                Some(pw),
                &mut svc,
                HashMap::new(),
            )
            .expect_err("locked wallet must block portable backup export");
        assert_eq!(port_err.code, expected_code);
        assert_eq!(
            port_err.details.get("targetEpoch").map(String::as_str),
            expected_target_epoch
        );

        let locked_sync_dir = dir.join(format!("sync_locked_{idx}"));
        let sync_err = crate::services::backup_service::local_io::sync_backup_folder_impl(
            &locked_sync_dir,
            "mnemonic",
            BackupProtection::MnemonicOnly,
            Some(pw),
            false,
            &mut svc,
            HashMap::new(),
        )
        .expect_err("locked wallet must block folder backup sync");
        assert_eq!(sync_err.code, expected_code);
        assert!(!locked_sync_dir.join("manifest.enc").exists());
        assert!(!locked_sync_dir.join("blobs").exists());
    }
}

struct PostGcSetup {
    _dir: TempDirGuard,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    state: crate::state::AppState,
    lid_gc: String,
    lid_fresh: String,
}

impl Drop for PostGcSetup {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

async fn setup_post_gc_and_fresh_anchored_wallet(pw: &str) -> PostGcSetup {
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::humoco_proto::{
        encode_quarter, AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy,
    };
    use human_money_core::models::profile::PublicProfile;
    use human_money_core::models::voucher::{NewVoucherData, ValueDefinition};
    use human_money_core::services::l2_gateway;

    let dir = temp_test_dir("e4_post_gc");
    let (p0, h0) = spawn_static_404_http_server().await;
    let (p1, h1) = spawn_static_404_http_server().await;
    let (p2, h2) = spawn_static_404_http_server().await;

    let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
        &dir.0,
        &human_money_core::test_utils::ACTORS.alice,
        "AlicePostGc",
        pw,
    );
    let uid = svc.with_wallet(|w| w.get_user_id().to_string()).unwrap();

    let mut register_anchor = |seed: u8,
                               nonce: &[u8],
                               retain_q: u16|
     -> (
        [u8; 32],
        Vec<human_money_core::humoco_proto::ServerEntry>,
        u16,
    ) {
        let cmig = svc
            .with_wallet_and_identity(|_, id| {
                l2_gateway::derive_anchor_mig_signing_key(id, nonce)
                    .map(|k| k.verifying_key().to_bytes())
            })
            .unwrap()
            .unwrap();
        let keys = [
            SigningKey::from_bytes(&[seed; 32]),
            SigningKey::from_bytes(&[seed + 1; 32]),
            SigningKey::from_bytes(&[seed + 2; 32]),
        ];
        let ports = [p0, p1, p2];
        let servers: Vec<_> = keys
            .iter()
            .zip(ports)
            .map(|(sk, p)| {
                crate::sync_client::signed_server_entry_for_test(
                    format!("http://127.0.0.1:{p}/sync.php"),
                    format!("http://127.0.0.1:{p}/d"),
                    sk,
                    sk.verifying_key().to_bytes(),
                    NominatedBy::Creator,
                )
            })
            .collect();
        let manifest = AnchorManifest {
            revision: 1,
            threshold: 2,
            servers: servers.clone(),
            authority: AnchorAuthority {
                creator_mig_pub: cmig,
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_580_000_000_000,
            retain_until_quarter: retain_q,
        };
        let aid = manifest.rev1_anchor_id().unwrap();
        let tickets: Vec<_> = keys
            .iter()
            .map(|sk| {
                let mut t = GenesisTicket {
                    anchor_id: aid,
                    retain_until_quarter: retain_q,
                    issued_at: 1_580_000_000,
                    lock_pub: sk.verifying_key().to_bytes(),
                    sig: [0u8; 64],
                    bound_root_slot: None,
                };
                t.sig = sk.sign(&t.digest()).to_bytes();
                t
            })
            .collect();
        svc.register_l2_anchor_template_with_nonce(
            manifest.clone(),
            tickets,
            Some(nonce),
            Some(pw),
        )
        .unwrap();
        svc.update_l2_anchor_manifest(manifest, Some(pw)).unwrap();
        (aid, servers, retain_q)
    };

    let (aid_gc, servers_gc, retain_q_gc) =
        register_anchor(11, b"gc-nonce", encode_quarter(2022, 1).unwrap());
    let (aid_fresh, servers_fresh, retain_q_fresh) =
        register_anchor(21, b"fresh-nonce", encode_quarter(2035, 4).unwrap());

    let v_gc = {
        struct MockTimeGuard;
        impl Drop for MockTimeGuard {
            fn drop(&mut self) {
                human_money_core::services::utils::set_mock_time(None);
            }
        }
        let _mock_time = MockTimeGuard;
        human_money_core::services::utils::set_mock_time(Some(
            "2020-02-01T00:00:00.000000Z".to_string(),
        ));
        svc.create_new_voucher(
            &human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML,
            NewVoucherData {
                creator_profile: PublicProfile {
                    id: Some(uid.clone()),
                    ..Default::default()
                },
                nominal_value: ValueDefinition {
                    amount: "10.00".into(),
                    ..Default::default()
                },
                layer2_anchor: Some(aid_gc),
                ..Default::default()
            },
            Some(pw),
        )
        .unwrap()
    };
    let v_fresh = svc
        .create_new_voucher(
            &human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML,
            NewVoucherData {
                creator_profile: PublicProfile {
                    id: Some(uid),
                    ..Default::default()
                },
                nominal_value: ValueDefinition {
                    amount: "20.00".into(),
                    ..Default::default()
                },
                layer2_anchor: Some(aid_fresh),
                ..Default::default()
            },
            Some(pw),
        )
        .unwrap();

    let (lid_gc, lid_fresh) = {
        let (w, _) = svc.get_unlocked_mut_for_test();
        let lid_gc = w
            .voucher_store
            .vouchers
            .iter()
            .find(|(_, i)| i.voucher.voucher_id == v_gc.voucher_id)
            .map(|(k, _)| k.clone())
            .unwrap();
        let lid_fresh = w
            .voucher_store
            .vouchers
            .iter()
            .find(|(_, i)| i.voucher.voucher_id == v_fresh.voucher_id)
            .map(|(k, _)| k.clone())
            .unwrap();
        w.voucher_store.vouchers.get_mut(&lid_gc).unwrap().status =
            human_money_core::VoucherStatus::PendingReconciliation {
                has_l2_anchor: true,
                restore_status: human_money_core::wallet::instance::PendingRestoreStatus::Expired,
            };
        w.voucher_store.vouchers.get_mut(&lid_fresh).unwrap().status =
            human_money_core::VoucherStatus::PendingReconciliation {
                has_l2_anchor: true,
                restore_status: human_money_core::wallet::instance::PendingRestoreStatus::Active,
            };
        svc.flush_wallet_and_seal_for_test(Some(pw)).unwrap();
        (lid_gc, lid_fresh)
    };

    let state = crate::test_support::create_test_state(svc);
    {
        let mut s = state.lock_service().unwrap();
        let make_probe = |se: &human_money_core::humoco_proto::ServerEntry, retain_q: u16| {
            let lock_pub = hex::encode(se.lock_pub);
            let admin_pub = hex::encode(se.admin_pub);
            crate::sync_client::FrontendLockServerProbeResult {
                write_url: se.write_url.clone(),
                read_url: se.read_url.clone(),
                drop_pub: admin_pub.clone(),
                admin_pub: admin_pub.clone(),
                lock_pub: lock_pub.clone(),
                delegation_valid: true,
                waf_probe_passed: true,
                selftest_passed: true,
                key_leak_safe: true,
                passed: true,
                latency_ms: 1,
                max_retention_quarter: retain_q,
                pow_base_bits: 0,
                allow_pow_tickets: false,
                ticket_pow_bits: 0,
                inode_warning: false,
                used_inodes: 0,
                max_inodes: 1000,
                max_entries_per_bucket: None,
                max_entries_per_bound_bucket: None,
                probed_at_secs: 1_760_000_000,
                delegation: Some(crate::sync_client::SyncLockDelegationDto {
                    admin_pub,
                    lock_pub,
                    write_url: se.write_url.clone(),
                    read_url: se.read_url.clone(),
                    issued_at: se.locator_issued_at,
                    sig: hex::encode(se.locator_sig),
                }),
                error: None,
            }
        };
        state
            .mutate_internal_lifecycle(&mut s, Some(pw), |lc| {
                lc.pending_restore_l2_reconciliation = true;
                for se in &servers_gc {
                    lc.l2_probe_cache
                        .insert(hex::encode(se.lock_pub), make_probe(se, retain_q_gc));
                }
                for se in &servers_fresh {
                    lc.l2_probe_cache
                        .insert(hex::encode(se.lock_pub), make_probe(se, retain_q_fresh));
                }
            })
            .unwrap();
    }

    PostGcSetup {
        _dir: dir,
        tasks: vec![h0, h1, h2],
        state,
        lid_gc,
        lid_fresh,
    }
}

#[tokio::test]
async fn restore_post_gc_anchored_voucher_stays_pending_reconciliation_then_unlocks_wallet_on_manual_confirm(
) {
    let pw = "PwE4PostGc!";

    // Ordering 1: reconcile first (post-GC stays PendingReconciliation, fresh becomes Active), then confirm post-GC -> unlocks wallet.
    let setup1 = setup_post_gc_and_fresh_anchored_wallet(pw).await;
    let res = crate::services::backup_service::restore::reconcile_restored_wallet_l2_impl(
        Some(pw.to_string()),
        &setup1.state,
    )
    .await
    .unwrap();
    assert_eq!(res.l2_reconciliation_status, "partial");
    assert!(res.pending_restore_l2_reconciliation);

    {
        let s = setup1.state.lock_service().unwrap();
        s.with_wallet(|w| {
            assert!(matches!(
                w.voucher_store.vouchers[&setup1.lid_fresh].status,
                human_money_core::VoucherStatus::Active
            ));
            assert!(matches!(
                w.voucher_store.vouchers[&setup1.lid_gc].status,
                human_money_core::VoucherStatus::PendingReconciliation {
                    has_l2_anchor: true,
                    ..
                }
            ));
        })
        .unwrap();
    }
    let next_status = crate::commands::vouchers::confirm_restored_voucher_unspent_impl(
        &setup1.lid_gc,
        Some(pw),
        &setup1.state,
    )
    .unwrap();
    assert_eq!(next_status, "expired");
    let lc1 = setup1
        .state
        .get_or_load_internal_lifecycle_locked(Some(pw))
        .unwrap();
    assert!(
        !lc1.pending_restore_l2_reconciliation,
        "manual confirm of sole remaining post-GC voucher MUST clear pending_restore_l2_reconciliation"
    );

    // Ordering 2: confirm post-GC first (lock stays true because fresh pending remains), then reconcile_if_pending clears cleanly without deadlocking on confirmed Expired voucher.
    let setup2 = setup_post_gc_and_fresh_anchored_wallet(pw).await;
    crate::commands::vouchers::confirm_restored_voucher_unspent_impl(
        &setup2.lid_gc,
        Some(pw),
        &setup2.state,
    )
    .unwrap();
    let lc2_mid = setup2
        .state
        .get_or_load_internal_lifecycle_locked(Some(pw))
        .unwrap();
    assert!(
        lc2_mid.pending_restore_l2_reconciliation,
        "spend lock must stay true while fresh anchored PendingReconciliation remains"
    );
    let session2 = {
        let s = setup2.state.lock_service().unwrap();
        setup2.state.session_token_for_service(&s).unwrap()
    };
    let cleared = crate::services::l2_anchor_service::reconcile_restored_wallet_if_pending(
        &setup2.state,
        &session2,
        Some(pw),
    )
    .await
    .unwrap();
    assert!(
        cleared,
        "reconcile_if_pending must clear lock once fresh pending resolves"
    );
    let lc2_end = setup2
        .state
        .get_or_load_internal_lifecycle_locked(Some(pw))
        .unwrap();
    assert!(!lc2_end.pending_restore_l2_reconciliation);
}

#[test]
fn k3_reset_local_password_via_backup_enforces_device_mismatch_and_integrity_gate() {
    let base_dir = temp_test_dir("k3_bkp_pw_reset_gates");
    let wallet_dir = base_dir.join("wallet");
    let tmp_restore_dir = base_dir.join("tmp_restore");
    let old_pass = "OldPassGates123!";
    let new_pass = "NewPassGates456!";
    let bkp_pass = "BkpPassGates789!";

    let mut service = AppService::new(&wallet_dir).unwrap();
    service
        .create_profile(
            "Alice",
            PHRASE,
            None,
            old_pass,
            human_money_core::MnemonicLanguage::English,
            "device-bound-k3".into(),
            false,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
    let folder = service.list_profiles().unwrap()[0].folder_name.clone();
    let bkp_file = base_dir.join("alice.hmcbackup");
    export_backup_file_for_test(
        &bkp_file,
        BackupProtection::CustomBackupPassword(bkp_pass),
        Some(old_pass),
        &mut service,
        HashMap::new(),
    )
    .unwrap();
    service.logout();

    let state = crate::test_support::create_test_state(service);

    // 1. Device mismatch MUST fail closed before modifying password or seal
    let mismatch_err = super::reset_local_password_via_backup_impl(
        &folder,
        &bkp_file,
        "password",
        Some(bkp_pass),
        None,
        None,
        None,
        new_pass,
        "device-other-intruder".to_string(),
        &wallet_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .expect_err("device mismatch must block local backup password reset");
    assert_eq!(mismatch_err.code, "error.auth.deviceMismatch");
    assert!(!state.lock_service().unwrap().is_wallet_unlocked());

    // 2. Missing/tampered local storage integrity on same device MUST fail closed (never silently re-signed)
    let integrity_path = wallet_dir.join(&folder).join("storage_integrity.json");
    std::fs::remove_file(&integrity_path).unwrap();
    let integrity_err = super::reset_local_password_via_backup_impl(
        &folder,
        &bkp_file,
        "password",
        Some(bkp_pass),
        None,
        None,
        None,
        new_pass,
        "device-bound-k3".to_string(),
        &wallet_dir,
        &tmp_restore_dir,
        &state,
        None,
    )
    .expect_err("missing/tampered storage integrity must fail closed");
    assert_eq!(integrity_err.code, "error.internal.unknown");
    assert!(
        integrity_err.message.contains("integrity verification"),
        "expected StorageError::IntegrityViolation message, got: {:?}",
        integrity_err
    );
    assert!(!state.lock_service().unwrap().is_wallet_unlocked());
}

#[test]
fn k3_local_backup_folder_and_file_export_pin_seal_hash_across_270_offline_mutations() {
    let base_dir = temp_test_dir("k3_local_backup_pin_270");
    let wallet_dir = base_dir.join("wallet");
    let backup_folder = base_dir.join("usb_backup");
    let password = "TestPassword123!";
    let mut service = setup_test_app(&wallet_dir, "Alice", password);

    // 1. Sync to local backup folder (e.g. USB drive) and export a portable backup file.
    super::sync_backup_folder_impl(
        &backup_folder,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        false,
        &mut service,
        HashMap::new(),
    )
    .expect("initial local backup folder sync must succeed");

    let resync_idempotent = super::sync_backup_folder_impl(
        &backup_folder,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        false,
        &mut service,
        HashMap::new(),
    )
    .expect("idempotent local backup folder sync must succeed");
    assert_eq!(
        resync_idempotent.changed_blobs, 0,
        "R3-3: immediate re-sync must report zero changed blobs"
    );

    // Advance by 1 mutation so the portable file export has a distinct seal hash from the folder backup.
    service
        .save_blob(
            crate::state::StorageTier::Sealed,
            "k3_pre_export",
            b"step-0",
            Some(password),
        )
        .unwrap();
    let exported = super::build_portable_backup_container_impl(
        BackupProtection::MnemonicOnly,
        Some(password),
        &mut service,
        HashMap::new(),
    )
    .expect("portable backup file export must succeed");
    let exported_container: super::PortableBackupContainer =
        serde_json::from_str(&exported.container_json).unwrap();
    let exported_manifest_bytes =
        human_money_core::hex::decode(&exported_container.manifest_hex).unwrap();

    // 2. Perform 270 offline sealed mutations (> MAX_RECENT_SEALS = 256) so both initial seal
    // hashes roll out of the `recent_seals` ring buffer.
    for i in 1..=270u32 {
        service
            .save_blob(
                crate::state::StorageTier::Sealed,
                "k3_offline_tick",
                &i.to_le_bytes(),
                Some(password),
            )
            .unwrap();
    }

    // 3. Both the older portable backup file and the older USB folder manifest must still be
    // recognized as `LocalIsNewer` (NOT `ForkDetected`), and re-syncing the folder must succeed.
    let export_report = service
        .inspect_mnemonic_backup_with_unlocked_identity(&exported_manifest_bytes)
        .expect("inspecting older exported backup manifest must succeed");
    assert_eq!(
        export_report.sync_state,
        Some(human_money_core::models::seal::SealSyncState::LocalIsNewer),
        "#6: portable backup file export must pin its seal hash so >256 offline mutations stay LocalIsNewer"
    );

    let resync = super::sync_backup_folder_impl(
        &backup_folder,
        "mnemonic",
        BackupProtection::MnemonicOnly,
        Some(password),
        false,
        &mut service,
        HashMap::new(),
    )
    .expect("#6: local backup folder re-sync must succeed after >256 offline mutations instead of ForkDetected");
    assert!(
        resync.total_blobs > 0,
        "re-synced backup folder must report non-empty blob inventory"
    );
}

#[tokio::test]
async fn r3_2_cloud_backup_partial_mirror_upload_pins_seal_hash_across_270_mutations() {
    use crate::test_support::{
        create_test_state, setup_test_app as setup_sync_test_app, ALICE_PHRASE,
    };
    use human_money_core::models::seal::SyncStatus;

    let base_dir = temp_test_dir("r3_2_partial_mirror_pin_270");
    let password = "TestPassword123!";
    let service = setup_sync_test_app(&base_dir.join("wallet"), "Alice", ALICE_PHRASE, password);
    let state = create_test_state(service);
    let server = setup_authorized_backup_mirror(&state, password).await;
    let (bad_port, bad_handle) = spawn_static_404_http_server().await;

    let good_desc = {
        let mut s = state.service.lock().unwrap();
        s.unlock_session(password, 3600).unwrap();
        let good = state
            .load_security_policy(&mut s, Some(password))
            .unwrap()
            .market_selected_syncs[0]
            .clone();
        let mut bad = good.clone();
        bad.write_url = format!("http://127.0.0.1:{bad_port}/sync.php");
        bad.read_url = format!("http://127.0.0.1:{bad_port}/data");
        state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.market_selected_syncs = vec![good.clone(), bad];
            })
            .unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "r3_2_seed",
            b"seed-data",
            Some(password),
        )
        .unwrap();
        good
    };

    // 1. Partial cloud upload: 1 mirror succeeds (`uploaded_to == 1`), 1 fails (`!clear_dirty`).
    let partial = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(partial.uploaded_to, 1);
    assert!(!partial.errors.is_empty());
    bad_handle.abort();

    // Capture the seal hash that was uploaded to `server` (`good_desc`) before >260 offline mutations.
    let uploaded_seal_hash = {
        let s = state.service.lock().unwrap();
        let folder = s.list_profiles().unwrap()[0].folder_name.clone();
        let storage =
            human_money_core::storage::FileStorage::new(base_dir.join("wallet").join(&folder));
        storage
            .load_seal(&human_money_core::storage::AuthMethod::Password(password))
            .unwrap()
            .unwrap()
            .seal
            .compute_hash()
            .unwrap()
    };

    // 2. Perform 270 offline sealed mutations (> MAX_RECENT_SEALS = 256) and verify pinned hash survives.
    {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.market_selected_syncs = vec![good_desc];
            })
            .unwrap();
        for i in 1..=270u32 {
            s.save_blob(
                crate::state::StorageTier::Sealed,
                "r3_2_offline_tick",
                &i.to_le_bytes(),
                Some(password),
            )
            .unwrap();
        }
        let folder = s.list_profiles().unwrap()[0].folder_name.clone();
        let storage =
            human_money_core::storage::FileStorage::new(base_dir.join("wallet").join(&folder));
        let pinned = storage
            .load_seal(&human_money_core::storage::AuthMethod::Password(password))
            .unwrap()
            .unwrap()
            .pinned_backup_hashes;
        assert!(
            pinned.contains(&uploaded_seal_hash),
            "R3-2: partial mirror upload (uploaded_to > 0 && !clear_dirty) must still pin uploaded seal hash"
        );
    }

    // 3. Re-syncing once healthy mirror recovers must succeed as Synced (never ForkDetected).
    let recovered = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(recovered.uploaded_to, 1, "errors: {:?}", recovered.errors);
    assert!(recovered.errors.is_empty());
    let s = state.service.lock().unwrap();
    assert_eq!(s.get_seal_sync_status().unwrap(), SyncStatus::Synced);
    let _ = server;
}

fn sha256_hex_bytes(data: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(data))
}

#[tokio::test]
async fn phase4b_h5_delta_exceeding_channel_limit_triggers_base_rollover_and_heterogeneous_mirrors()
{
    use rand::{rngs::OsRng, RngCore};

    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_h5_hetero", password).await;

    let (_admin_sk2, admin_vk2, _) = humoco_market::derive_drop_admin_keypair(&[0x43u8; 32], 0);
    let drop_pub2 = hex::encode(admin_vk2.to_bytes());
    let server2 =
        crate::test_support::MockSyncServer::start("alice_bkp2".to_string(), drop_pub2.clone())
            .await;
    let stealth_pk2 = {
        let s = h.state.service.lock().unwrap();
        let my_ed_sk = s
            .with_wallet_and_identity(|_w, id| id.signing_key.clone())
            .unwrap();
        humoco_market::derive_member_stealth_pubkey(&my_ed_sk, &drop_pub2).unwrap()
    };
    server2.members.lock().unwrap().push(stealth_pk2.clone());

    // Heterogeneous mirror limits:
    // Mirror 1 (h.server): 2 MiB backup, tight 64 KiB backup_delta
    // Mirror 2 (server2): 2 MiB backup, 512 KiB backup_delta
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup".to_string(), 2 * 1024 * 1024);
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 65_536);
    server2
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup".to_string(), 2 * 1024 * 1024);
    server2
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 512 * 1024);

    {
        let mut s = h.state.service.lock().unwrap();
        let mut big_base = vec![0u8; 300 * 1024];
        OsRng.fill_bytes(&mut big_base);
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "h5_big_base",
            &big_base,
            Some(password),
        )
        .unwrap();
        h.state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.market_selected_syncs
                    .push(crate::models::FrontendSyncDescriptor {
                        write_url: format!("{}/sync.php", server2.base_url),
                        read_url: format!("{}/alice_bkp2", server2.base_url),
                        drop_pub: drop_pub2,
                        ..Default::default()
                    });
            })
            .unwrap();
    }

    let r1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(r1.uploaded_to, 2, "errors: {:?}", r1.errors);
    assert!(r1.errors.is_empty());

    // 80 KiB incompressible mutation -> delta is 131,072B (> 65,536B on server1, <= 512 KiB on server2)
    {
        let mut s = h.state.service.lock().unwrap();
        let mut mut_blob = vec![0u8; 80 * 1024];
        OsRng.fill_bytes(&mut mut_blob);
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "h5_big_delta",
            &mut_blob,
            Some(password),
        )
        .unwrap();
    }

    let r2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(r2.uploaded_to, 2, "errors: {:?}", r2.errors);
    assert!(r2.errors.is_empty());

    // Both mirrors converge cleanly onto the new base without hitting HTTP 413 on Mirror 1's tight backup_delta limit
    assert!(!h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));
    let delta2_key = format!("{}.backup_delta", stealth_pk2);
    assert!(!server2.slots.lock().unwrap().contains_key(&delta2_key));
    let base2_key = format!("{}.backup", stealth_pk2);
    assert!(h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.base_slot_key));
    assert!(server2.slots.lock().unwrap().contains_key(&base2_key));
}

#[tokio::test]
async fn phase4b_h5_507_on_backup_delta_tags_backup_delta_channel() {
    use rand::{rngs::OsRng, RngCore};

    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_h5_507_delta", password).await;
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup".to_string(), 2 * 1024 * 1024);
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 512 * 1024);

    let write_url = {
        let mut s = h.state.service.lock().unwrap();
        h.state
            .initialize_profile_session(&mut s, password)
            .unwrap();
        let mut big = vec![0u8; 160 * 1024];
        OsRng.fill_bytes(&mut big);
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "h5_507_base",
            &big,
            Some(password),
        )
        .unwrap();
        h.state
            .load_security_policy(&mut s, Some(password))
            .unwrap()
            .market_selected_syncs[0]
            .write_url
            .clone()
    };
    let canon_url =
        crate::services::sync_engine::card_sync::canonical_own_sync_probe_key(&write_url);
    let r1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(r1.uploaded_to, 1, "errors: {:?}", r1.errors);

    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "h5_507_small",
            b"delta-tick",
            Some(password),
        )
        .unwrap();
    }
    h.server
        .fail_put_channels
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 507);

    let r2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(r2.uploaded_to, 0);
    assert!(r2.errors.iter().any(|e| e.contains("507")));

    assert!(h.state.quota_exceeded_sync_urls().contains(&canon_url));

    // Clearing "backup" must NOT clear the "backup_delta" 507 flag
    h.state
        .update_sync_quota_exceeded(&write_url, "backup", false);
    assert!(h.state.quota_exceeded_sync_urls().contains(&canon_url));

    // Clearing "backup_delta" clears the warning
    h.state
        .update_sync_quota_exceeded(&write_url, "backup_delta", false);
    assert!(!h.state.quota_exceeded_sync_urls().contains(&canon_url));
}

#[tokio::test]
async fn phase4b_h6_head_backup_delta_500_fails_closed_without_overwrite() {
    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_h6_head_delta_500", password).await;

    let r1 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(r1.uploaded_to, 1, "errors: {:?}", r1.errors);
    let orig_base = h
        .server
        .slots
        .lock()
        .unwrap()
        .get(&h.base_slot_key)
        .unwrap()
        .clone();

    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "h6_head_mut",
            b"v2",
            Some(password),
        )
        .unwrap();
    }
    h.server
        .fail_head_channels
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 500);

    let r2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(r2.uploaded_to, 0);
    assert!(r2
        .errors
        .iter()
        .any(|e| e.contains("Backup delta capability probe failed") && e.contains("500")));
    assert_eq!(
        h.server
            .slots
            .lock()
            .unwrap()
            .get(&h.base_slot_key)
            .unwrap(),
        &orig_base
    );
}

#[tokio::test]
async fn phase4b_h6_get_backup_delta_500_fails_closed_during_inspection() {
    use rand::{rngs::OsRng, RngCore};

    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_h6_get_delta_500", password).await;
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup".to_string(), 2 * 1024 * 1024);
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 512 * 1024);

    {
        let mut s = h.state.service.lock().unwrap();
        let mut big = vec![0u8; 160 * 1024];
        OsRng.fill_bytes(&mut big);
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "h6_get_base",
            &big,
            Some(password),
        )
        .unwrap();
    }
    assert_eq!(
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            HashMap::new(),
            &h.state,
        )
        .await
        .unwrap()
        .uploaded_to,
        1
    );
    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "h6_get_d",
            b"delta-1",
            Some(password),
        )
        .unwrap();
    }
    assert_eq!(
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            HashMap::new(),
            &h.state,
        )
        .await
        .unwrap()
        .uploaded_to,
        1
    );
    let orig_base = h
        .server
        .slots
        .lock()
        .unwrap()
        .get(&h.base_slot_key)
        .unwrap()
        .clone();

    // Force remote inspection by clearing cached backup sync state
    {
        let mut s = h.state.service.lock().unwrap();
        crate::state::save_store(
            &mut s,
            crate::state::STORE_BACKUP_SYNC_STATE,
            &crate::state::StoredBackupSyncState::default(),
            Some(password),
        )
        .unwrap();
    }
    h.server
        .fail_get_channels
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 500);

    let res = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res.uploaded_to, 0);
    assert!(res
        .errors
        .iter()
        .any(|e| e.contains("Inspection skipped") && e.contains("500")));
    assert_eq!(
        h.server
            .slots
            .lock()
            .unwrap()
            .get(&h.base_slot_key)
            .unwrap(),
        &orig_base
    );
}

#[tokio::test]
async fn phase4b_h6_companion_412_base_rollover_aborts_on_concurrent_delta() {
    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_h6_race_base", password).await;
    assert_eq!(
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            HashMap::new(),
            &h.state,
        )
        .await
        .unwrap()
        .uploaded_to,
        1
    );
    let orig_base = h
        .server
        .slots
        .lock()
        .unwrap()
        .get(&h.base_slot_key)
        .unwrap()
        .clone();

    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "race_base_mut",
            b"v2",
            Some(password),
        )
        .unwrap();
    }

    let (hit_rx, release_tx) = h.server.arm_method_pause_gate(Some("PUT"), "/sync.php");
    let state_arc = std::sync::Arc::new(h.state);
    let state_bg = std::sync::Arc::clone(&state_arc);
    let task = tokio::spawn(async move {
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            HashMap::new(),
            &state_bg,
        )
        .await
    });

    hit_rx.await.unwrap();
    // Concurrent delta appears after client ran HEAD + inspection
    let concurrent_delta = b"concurrent-delta-payload".to_vec();
    let cd_etag = format!("\"{}\"", sha256_hex_bytes(&concurrent_delta));
    h.server
        .slots
        .lock()
        .unwrap()
        .insert(h.delta_slot_key.clone(), concurrent_delta.clone());
    h.server
        .etags
        .lock()
        .unwrap()
        .insert(h.delta_slot_key.clone(), cd_etag);
    release_tx.send(true).unwrap();

    let res = task.await.unwrap().unwrap();
    assert_eq!(res.uploaded_to, 0);
    assert!(res.errors.iter().any(|e| e.contains("412")));
    assert_eq!(
        h.server
            .slots
            .lock()
            .unwrap()
            .get(&h.base_slot_key)
            .unwrap(),
        &orig_base
    );
    assert_eq!(
        h.server
            .slots
            .lock()
            .unwrap()
            .get(&h.delta_slot_key)
            .unwrap(),
        &concurrent_delta
    );
}

#[tokio::test]
async fn phase4b_h6_companion_412_delta_upload_aborts_on_concurrent_base() {
    use rand::{rngs::OsRng, RngCore};

    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_h6_race_delta", password).await;
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup".to_string(), 2 * 1024 * 1024);
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 512 * 1024);

    {
        let mut s = h.state.service.lock().unwrap();
        let mut big = vec![0u8; 160 * 1024];
        OsRng.fill_bytes(&mut big);
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "race_d_base",
            &big,
            Some(password),
        )
        .unwrap();
    }
    assert_eq!(
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            HashMap::new(),
            &h.state,
        )
        .await
        .unwrap()
        .uploaded_to,
        1
    );
    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "race_d_tick",
            b"v2",
            Some(password),
        )
        .unwrap();
    }

    let (hit_rx, release_tx) = h.server.arm_method_pause_gate(Some("PUT"), "/sync.php");
    let state_arc = std::sync::Arc::new(h.state);
    let state_bg = std::sync::Arc::clone(&state_arc);
    let task = tokio::spawn(async move {
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            HashMap::new(),
            &state_bg,
        )
        .await
    });

    hit_rx.await.unwrap();
    let concurrent_base = b"concurrent-new-base-from-other-device".to_vec();
    let cb_etag = format!("\"{}\"", sha256_hex_bytes(&concurrent_base));
    h.server
        .slots
        .lock()
        .unwrap()
        .insert(h.base_slot_key.clone(), concurrent_base.clone());
    h.server
        .etags
        .lock()
        .unwrap()
        .insert(h.base_slot_key.clone(), cb_etag);
    release_tx.send(true).unwrap();

    let res = task.await.unwrap().unwrap();
    assert_eq!(res.uploaded_to, 0);
    assert!(res.errors.iter().any(|e| e.contains("412")));
    assert_eq!(
        h.server
            .slots
            .lock()
            .unwrap()
            .get(&h.base_slot_key)
            .unwrap(),
        &concurrent_base
    );
    assert!(!h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));
}

#[tokio::test]
async fn phase4b_m1_seal_pinned_in_seal_enc_before_put_completes_and_survives_270_mutations() {
    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_m1_pre_pin", password).await;

    let (expected_seal_hash, wallet_profile_dir) = {
        let mut s = h.state.service.lock().unwrap();
        s.unlock_session(password, 3600).unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "m1_init",
            b"seed",
            Some(password),
        )
        .unwrap();
        let hash = s
            .get_current_seal()
            .unwrap()
            .unwrap()
            .compute_hash()
            .unwrap();
        let folder = s.list_profiles().unwrap()[0].folder_name.clone();
        (hash, h.base_dir_path.join("wallet").join(folder))
    };

    let (hit_rx, release_tx) = h.server.arm_method_pause_gate(Some("PUT"), "/sync.php");
    let state_arc = std::sync::Arc::new(h.state);
    let state_bg = std::sync::Arc::clone(&state_arc);
    let task = tokio::spawn(async move {
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            HashMap::new(),
            &state_bg,
        )
        .await
    });

    // While HTTP PUT is paused on the wire, seal.enc MUST ALREADY have the uploaded seal pinned!
    hit_rx.await.unwrap();
    let storage = human_money_core::storage::FileStorage::new(&wallet_profile_dir);
    let seal_record = storage
        .load_seal(&human_money_core::storage::AuthMethod::Password(password))
        .unwrap()
        .unwrap();
    let cur_seal_hash = seal_record.seal.compute_hash().unwrap();
    let pinned_before_put = seal_record.pinned_backup_hashes;
    assert!(
        pinned_before_put.contains(&cur_seal_hash),
        "M1: seal.enc must be pinned BEFORE PUT response returns (expected_before_sync={}, cur_seal={}, pinned={:?})",
        expected_seal_hash,
        cur_seal_hash,
        pinned_before_put
    );
    release_tx.send(true).unwrap();

    let res = task.await.unwrap().unwrap();
    assert_eq!(res.uploaded_to, 1, "errors: {:?}", res.errors);

    // Perform 270 offline mutations (> 256 ring capacity) and confirm re-sync stays Synced
    {
        let mut s = state_arc.service.lock().unwrap();
        for i in 1..=270u32 {
            s.save_blob(
                crate::state::StorageTier::Sealed,
                "m1_tick",
                &i.to_le_bytes(),
                Some(password),
            )
            .unwrap();
        }
    }
    let res2 = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state_arc,
    )
    .await
    .unwrap();
    assert_eq!(res2.uploaded_to, 1, "errors: {:?}", res2.errors);
    assert!(res2.errors.is_empty());
    let s = state_arc.service.lock().unwrap();
    assert_eq!(
        s.get_seal_sync_status().unwrap(),
        human_money_core::models::seal::SyncStatus::Synced
    );
}

#[tokio::test]
async fn phase4b_m5b_encrypted_slots_hide_custom_standards_and_decrypt_on_probe() {
    use rand::{rngs::OsRng, RngCore};

    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_m5b_confidential", password).await;
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup".to_string(), 2 * 1024 * 1024);
    h.server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("backup_delta".to_string(), 512 * 1024);

    let mut custom_standards = HashMap::new();
    custom_standards.insert(
        "secret_region".to_string(),
        "CONFIDENTIAL-RULE-42".to_string(),
    );

    {
        let mut s = h.state.service.lock().unwrap();
        let mut big = vec![0u8; 160 * 1024];
        OsRng.fill_bytes(&mut big);
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "m5b_big",
            &big,
            Some(password),
        )
        .unwrap();
    }
    let write_url = {
        let mut s = h.state.service.lock().unwrap();
        h.state
            .load_security_policy(&mut s, Some(password))
            .unwrap()
            .market_selected_syncs[0]
            .write_url
            .clone()
    };

    assert_eq!(
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            custom_standards.clone(),
            &h.state,
        )
        .await
        .unwrap()
        .uploaded_to,
        1
    );
    {
        let mut s = h.state.service.lock().unwrap();
        s.save_blob(
            crate::state::StorageTier::Sealed,
            "m5b_d",
            b"tick",
            Some(password),
        )
        .unwrap();
    }
    assert_eq!(
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            custom_standards,
            &h.state,
        )
        .await
        .unwrap()
        .uploaded_to,
        1
    );

    {
        let slots = h.server.slots.lock().unwrap();
        for key in [&h.base_slot_key, &h.delta_slot_key] {
            let raw = slots.get(key).unwrap();
            assert!(!raw
                .windows(b"custom_standards".len())
                .any(|w| w == b"custom_standards"));
            assert!(!raw
                .windows(b"CONFIDENTIAL-RULE-42".len())
                .any(|w| w == b"CONFIDENTIAL-RULE-42"));
        }
    }

    let tmp_restore = temp_test_dir("phase4b_m5b_probe_restore");
    let probe_res = super::probe_sync_backup_impl(
        vec![write_url],
        crate::test_support::ALICE_PHRASE.to_string(),
        None,
        Some(crate::models::MnemonicLanguage::English),
        &h.base_dir_path.join("other_dir"),
        &tmp_restore.0,
        &h.state,
    )
    .await
    .unwrap();
    let staged_path = probe_res
        .staged_path
        .expect("encrypted slots must probe/decrypt cleanly");
    assert_eq!(probe_res.inspection.unwrap().custom_standard_count, 1);
    assert!(std::path::Path::new(&staged_path).exists());
}

#[tokio::test]
async fn phase4b_m5b_legacy_unencrypted_own_backup_and_delta_upgrade_cleanly() {
    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_m5b_legacy_upgrade", password).await;

    let write_url = {
        let mut s = h.state.service.lock().unwrap();
        h.state
            .load_security_policy(&mut s, Some(password))
            .unwrap()
            .market_selected_syncs[0]
            .write_url
            .clone()
    };

    // Build legacy/unreadable HMBKP002 base & delta blobs containing bogus custom_standards
    let make_legacy_hmbkp002 = |payload_bytes: &[u8]| -> Vec<u8> {
        let mut blob = vec![0xAAu8; humoco_market::BACKUP_PAD_BLOCK_BYTES];
        blob[..8].copy_from_slice(humoco_market::BACKUP_SLOT_MAGIC);
        blob[8..12].copy_from_slice(&(payload_bytes.len() as u32).to_be_bytes());
        blob[12..12 + payload_bytes.len()].copy_from_slice(payload_bytes);
        blob
    };
    let legacy_base = make_legacy_hmbkp002(
        br#"{"container_format":"humoco-app-backup-v1","created_at":"2026-01-01T00:00:00Z","manifest_hex":"00","blobs_hex":{},"custom_standards":{"attacker_injected":"bad"}}"#,
    );
    let legacy_delta = make_legacy_hmbkp002(
        br#"{"container_format":"humoco-app-backup-delta-v1","created_at":"2026-01-01T00:00:00Z","base_manifest_sha256":"00","manifest_hex":"00","put_blobs_hex":{},"delete_blobs":[],"custom_standards":{"attacker_delta":"bad"}}"#,
    );
    {
        let mut slots = h.server.slots.lock().unwrap();
        let mut etags = h.server.etags.lock().unwrap();
        etags.insert(
            h.base_slot_key.clone(),
            format!("\"{}\"", sha256_hex_bytes(&legacy_base)),
        );
        slots.insert(h.base_slot_key.clone(), legacy_base);
        etags.insert(
            h.delta_slot_key.clone(),
            format!("\"{}\"", sha256_hex_bytes(&legacy_delta)),
        );
        slots.insert(h.delta_slot_key.clone(), legacy_delta);
    }

    // Must overwrite cleanly via CAS without deadlocking and without merging legacy custom_standards
    let res = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res.uploaded_to, 1, "errors: {:?}", res.errors);
    assert!(res.errors.is_empty());
    assert!(!h
        .server
        .slots
        .lock()
        .unwrap()
        .contains_key(&h.delta_slot_key));

    let tmp_restore = temp_test_dir("phase4b_m5b_legacy_probe");
    let probe_res = super::probe_sync_backup_impl(
        vec![write_url],
        crate::test_support::ALICE_PHRASE.to_string(),
        None,
        Some(crate::models::MnemonicLanguage::English),
        &h.base_dir_path.join("other_dir"),
        &tmp_restore.0,
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(probe_res.inspection.unwrap().custom_standard_count, 0);
}

#[tokio::test]
async fn phase4b_m5b_future_format_hmbkp003_hard_stops_without_overwriting_base_or_delta() {
    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("phase4b_m5b_future_stop", password).await;

    // Seed base legitimately first
    assert_eq!(
        super::sync_backup_with_standards_impl(
            Some(password.to_string()),
            None,
            HashMap::new(),
            &h.state,
        )
        .await
        .unwrap()
        .uploaded_to,
        1
    );

    // Case 1: Future HMBKP003 in backup_delta must hard-stop without touching server
    let mut future_delta = vec![0x77u8; humoco_market::BACKUP_PAD_BLOCK_BYTES];
    future_delta[..8].copy_from_slice(b"HMBKP003");
    {
        let mut s = h.state.service.lock().unwrap();
        crate::state::save_store(
            &mut s,
            crate::state::STORE_BACKUP_SYNC_STATE,
            &crate::state::StoredBackupSyncState::default(),
            Some(password),
        )
        .unwrap();
    }
    {
        let mut slots = h.server.slots.lock().unwrap();
        let mut etags = h.server.etags.lock().unwrap();
        etags.insert(
            h.delta_slot_key.clone(),
            format!("\"{}\"", sha256_hex_bytes(&future_delta)),
        );
        slots.insert(h.delta_slot_key.clone(), future_delta.clone());
    }
    let res_delta = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res_delta.uploaded_to, 0);
    assert!(res_delta
        .errors
        .iter()
        .any(|e| e.contains("unsupported") && e.contains("v3")));
    assert_eq!(
        h.server
            .slots
            .lock()
            .unwrap()
            .get(&h.delta_slot_key)
            .unwrap(),
        &future_delta
    );

    // Case 2: Future HMBKP003 directly in backup base slot must also hard-stop
    let mut future_base = vec![0x88u8; humoco_market::BACKUP_PAD_BLOCK_BYTES];
    future_base[..8].copy_from_slice(b"HMBKP003");
    {
        let mut slots = h.server.slots.lock().unwrap();
        let mut etags = h.server.etags.lock().unwrap();
        slots.remove(&h.delta_slot_key);
        etags.remove(&h.delta_slot_key);
        etags.insert(
            h.base_slot_key.clone(),
            format!("\"{}\"", sha256_hex_bytes(&future_base)),
        );
        slots.insert(h.base_slot_key.clone(), future_base.clone());
    }
    let res_base = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &h.state,
    )
    .await
    .unwrap();
    assert_eq!(res_base.uploaded_to, 0);
    assert!(res_base
        .errors
        .iter()
        .any(|e| e.contains("unsupported") && e.contains("v3")));
    assert_eq!(
        h.server
            .slots
            .lock()
            .unwrap()
            .get(&h.base_slot_key)
            .unwrap(),
        &future_base
    );
}

#[tokio::test]
async fn stale_clone_with_corrupt_delta_still_aborts_on_newer_valid_base() {
    use crate::test_support::create_test_state;

    // Invariant: A valid newer remote `backup` base MUST still trigger RemoteIsNewer abort even
    // when `backup_delta` fails AEAD/JSON verification — a corrupt delta must not discard `base`.
    let password = "TestPassword123!";
    let mut setup =
        setup_advanced_mirror_with_v1_clone("sync_backup_corrupt_delta_base_guard", password).await;

    let base_key = setup
        .server_slots_after_a
        .keys()
        .find(|k| !k.ends_with("backup_delta"))
        .expect("uploaded base backup slot")
        .clone();
    let delta_key = base_key
        .strip_suffix("backup")
        .map(|p| format!("{p}backup_delta"))
        .expect("derive backup_delta slot key");
    let valid_base_bytes = setup.server_slots_after_a[&base_key].clone();

    let mut corrupt_delta = vec![0xDEu8; humoco_market::BACKUP_PAD_BLOCK_BYTES];
    corrupt_delta[..8].copy_from_slice(b"HMBKP002");
    {
        let mut slots = setup.server.slots.lock().unwrap();
        let mut etags = setup.server.etags.lock().unwrap();
        etags.insert(
            delta_key.clone(),
            format!("\"{}\"", sha256_hex_bytes(&corrupt_delta)),
        );
        slots.insert(delta_key.clone(), corrupt_delta.clone());
    }
    setup.server_slots_after_a = setup.server.slots.lock().unwrap().clone();
    setup.server_etags_after_a = setup.server.etags.lock().unwrap().clone();

    let mut service_b_stale = AppService::new(&setup.wallet_b_dir).unwrap();
    let profiles_stale = service_b_stale.list_profiles().unwrap();
    service_b_stale
        .login(
            &profiles_stale[0].folder_name,
            password,
            false,
            "device-drops-test".to_string(),
        )
        .unwrap();
    let state_b_stale = create_test_state(service_b_stale);
    {
        let mut lc = state_b_stale
            .get_or_load_internal_lifecycle_locked(Some(password))
            .unwrap();
        lc.backup_dirty = true;
        let mut s = state_b_stale.service.lock().unwrap();
        crate::state::save_store(
            &mut s,
            crate::state::STORE_INTERNAL_LIFECYCLE,
            &lc,
            Some(password),
        )
        .unwrap();
        state_b_stale.set_cached_internal_lifecycle(Some(lc));
    }

    let res_b_stale = super::sync_backup_with_standards_impl(
        Some(password.to_string()),
        None,
        HashMap::new(),
        &state_b_stale,
    )
    .await
    .unwrap();
    assert_eq!(res_b_stale.uploaded_to, 0);
    assert_eq!(
        *setup.server.slots.lock().unwrap().get(&base_key).unwrap(),
        valid_base_bytes,
        "stale device must NOT overwrite newer valid backup base when backup_delta is corrupt"
    );
    assert_eq!(
        *setup.server.slots.lock().unwrap().get(&delta_key).unwrap(),
        corrupt_delta
    );
    let lc_stale = state_b_stale
        .get_or_load_internal_lifecycle_locked(Some(password))
        .unwrap();
    assert!(lc_stale.pending_restore_l2_reconciliation);
    assert_eq!(
        lc_stale.wallet_sync_alert.as_ref().map(|a| a.kind.as_str()),
        Some("stale_local_backup")
    );
}

#[tokio::test]
async fn probe_sync_backup_surfaces_unsupported_future_format_instead_of_not_found() {
    let password = "TestPassword123!";
    let h = setup_base_delta_mirror_harness("probe_future_format_err", password).await;

    let mut future_base = vec![0x88u8; humoco_market::BACKUP_PAD_BLOCK_BYTES];
    future_base[..8].copy_from_slice(b"HMBKP003");
    {
        let mut slots = h.server.slots.lock().unwrap();
        let mut etags = h.server.etags.lock().unwrap();
        etags.insert(
            h.base_slot_key.clone(),
            format!("\"{}\"", sha256_hex_bytes(&future_base)),
        );
        slots.insert(h.base_slot_key.clone(), future_base);
    }

    let tmp_restore = temp_test_dir("probe_future_format_err_tmp");
    let write_url = h.server.base_url.clone();
    let err = super::probe_sync_backup_impl(
        vec![write_url],
        crate::test_support::ALICE_PHRASE.to_string(),
        None,
        Some(crate::models::MnemonicLanguage::English),
        &h.base_dir_path.join("other_dir"),
        &tmp_restore.0,
        &h.state,
    )
    .await
    .expect_err(
        "restore probe must surface UnsupportedFutureFormat instead of reporting not_found",
    );
    assert!(
        err.message.contains("unsupported") && err.message.contains("v3"),
        "unexpected restore probe error: {}",
        err.message
    );
}
