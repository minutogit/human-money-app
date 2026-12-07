#![cfg(test)]

mod invariants;
mod servers;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use human_money_core::app_service::AppService;
use human_money_core::models::backup::BackupRestoreCredentials;
use human_money_core::models::secure_container::{ContainerConfig, PrivacyMode};
use human_money_core::test_utils::{REGULAR_TEST_STANDARD, REGULAR_TEST_STANDARD_TOML};
use human_money_core::{MnemonicLanguage, ProfileCreationOrigin};
use humoco_market::{sign_member_request_direct, sign_member_request_stealth};

use crate::commands::l2::create_guarantor_claim_bundle_impl;
use crate::commands::vouchers::{
    create_detached_signature_response_bundle_impl, create_new_voucher_impl,
    create_signing_request_bundle_impl, open_voucher_signing_request_impl,
};
use crate::intent_reconciliation::reconcile_due_intents_with_password;
use crate::l2_lifecycle::run_lifecycle_tick_with_now;
use crate::models::{
    BackupProtectionMode, CardFieldVisibility, FieldAudience, FrontendCollateralData,
    FrontendContact, FrontendCreatorData, FrontendMemberPolicyDto, FrontendNewVoucherData,
    FrontendSaveMyMarketProfileRequest, FrontendSourceTransfer, FrontendSyncDescriptor,
    FrontendUserProfile, NominalValueData, ReceiveCommitMode,
};
use crate::services::backup_service::{
    export_wallet_backup_file_with_standards_impl, finalize_restored_wallet_and_reconcile_l2,
    reconcile_restored_wallet_l2_impl, sync_backup_with_standards_impl,
};
use crate::services::balance_service::{get_voucher_details_impl, get_voucher_summaries_impl};
use crate::services::common::{load_all_standard_tomls, BUNDLED_VOUCHER_STANDARD_ENTRIES};
use crate::services::fs_helpers::TempDirGuard;
use crate::services::l2_anchor_service::{check_voucher_l2_status_impl, refresh_lock_servers_impl};
use crate::services::market_service::{save_my_market_profile_impl, set_card_published_impl};
use crate::services::post_service::{
    confirm_pending_post_payment_impl, deposit_transfer_to_post_impl, get_post_inbox_summary_impl,
    sync_post_channels_with_options_impl,
};
use crate::services::sync_engine::starter_sync::connect_sync_candidates_impl;
use crate::services::sync_engine::{
    discover_available_syncs_impl, finalize_sync_setup_impl, prepare_sync_setup_impl,
    probe_contact_syncs_impl, probe_public_sync_impl, save_public_sync_impl,
    set_selected_upload_syncs_with_options_impl, sync_channel_members_impl,
    sync_market_channels_with_options,
};
use crate::services::transfer_service::{create_transfer_bundle_impl, receive_bundle_impl};
use crate::state::RequiredAccess;
use crate::sync_client::{self, LockTicketAuth};
use crate::AppState;

use invariants::{ChaosRunSummary, DoubleSpendRecord, InvariantTracker, UnauthorizedProbeRecord};
use servers::{LiveSyncServer, ServerFlavor, ServerPermissionTier};

const CHAOS_PW: &str = "ChaosTestPassword#2026";
const FIXED_TEST_PHRASES: [&str; 5] = [
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about", // 0 Alice
    "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong", // 1 Bernd
    "legal winner thank year wave sausage worth useful legal winner thank yellow", // 2 Charlie
    "letter advice cage absurd amount doctor acoustic avoid letter advice cage above", // 3 Marta
    "vessel ladder alter error federal sibling chat ability sun glass valve picture", // 4 Fiona
];

fn deterministic_phrase(idx: usize) -> String {
    if let Some(p) = FIXED_TEST_PHRASES.get(idx) {
        return (*p).to_string();
    }
    let mut entropy = [0u8; 16];
    entropy[0] = (idx as u8).wrapping_mul(37).wrapping_add(17);
    entropy[15] = idx as u8;
    bip39::Mnemonic::from_entropy(&entropy)
        .expect("valid 16-byte BIP39 entropy")
        .to_string()
}

struct MockTimeReset;
impl Drop for MockTimeReset {
    fn drop(&mut self) {
        human_money_core::services::utils::set_mock_time(None);
    }
}

#[derive(Clone)]
struct SplitMix64(u64);
impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn gen_range(&mut self, upper_exclusive: usize) -> usize {
        assert!(upper_exclusive > 0);
        (self.next_u64() % (upper_exclusive as u64)) as usize
    }
    fn gen_bool(&mut self, numerator: u64, denominator: u64) -> bool {
        (self.next_u64() % denominator) < numerator
    }
}

struct WalletNode {
    name: &'static str,
    did: String,
    phrase: String,
    gender: &'static str,
    state: AppState,
    profile_dir: PathBuf,
    server_idx: Option<usize>,
    stale_backup_paths: Vec<PathBuf>,
    device_b_states: Vec<(String, AppState, PathBuf)>,
}

fn copy_wallet_dir_without_locks(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| format!("readdir {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == ".wallet.lock" || name_str.ends_with(".lock") {
            continue;
        }
        let s_path = entry.path();
        let d_path = dst.join(&name);
        if s_path.is_dir() {
            copy_wallet_dir_without_locks(&s_path, &d_path)?;
        } else {
            fs::copy(&s_path, &d_path)
                .map_err(|e| format!("copy {} -> {}: {e}", s_path.display(), d_path.display()))?;
        }
    }
    Ok(())
}

/// Drop order matters strictly:
/// 1) `wallets` + `test_only_offender` close files/stores
/// 2) `servers` stop and wait on PHP/Rust child processes (closing `.redb` handles)
/// 3) `_root_dir` cleans up the entire temporary directory
/// 4) `_mock_time_reset` resets thread-local mock time
struct ChaosUniverse {
    seed: u64,
    swapped: bool,
    wallets: Vec<WalletNode>,
    test_only_offender: WalletNode,
    servers: Vec<LiveSyncServer>,
    standards: HashMap<String, String>,
    regio_toml: String,
    minuto_toml: String,
    freetaler_toml: String,
    tracker: InvariantTracker,
    rng: SplitMix64,
    bound_root_slots_seen: Vec<(usize, [u8; 32], u16, [u8; 32])>, // (server_idx, anchor_id, q, root_slot)
    _root_dir: TempDirGuard,
    _mock_time_reset: MockTimeReset,
}

fn build_signed_regio_chaos_toml() -> Result<String, String> {
    let _ = &REGULAR_TEST_STANDARD;
    Ok(REGULAR_TEST_STANDARD_TOML.clone())
}

fn create_wallet_node(
    root: &Path,
    idx: usize,
    name: &'static str,
    phrase: String,
    gender: &'static str,
    server_idx: Option<usize>,
    origin: ProfileCreationOrigin,
) -> Result<WalletNode, String> {
    let profile_dir = root.join(format!("wallet_{idx}_{name}"));
    fs::create_dir_all(&profile_dir).map_err(|e| format!("create wallet dir: {e}"))?;
    let mut service = AppService::new(&profile_dir).map_err(|e| format!("AppService::new: {e}"))?;
    service
        .create_profile(
            name,
            &phrase,
            None,
            CHAOS_PW,
            MnemonicLanguage::English,
            format!("chaos-device-{name}"),
            true,
            origin,
        )
        .map_err(|e| format!("create_profile {name}: {e}"))?;
    let did = service
        .with_wallet(|w| w.get_user_id().to_string())
        .map_err(|e| format!("get_user_id {name}: {e}"))?;
    let state = AppState::new(service);
    {
        let mut s = state
            .lock_service()
            .map_err(|e| format!("lock {name}: {e:?}"))?;
        state
            .initialize_profile_session(&mut s, CHAOS_PW)
            .map_err(|e| format!("init session {name}: {e:?}"))?;
    }
    Ok(WalletNode {
        name,
        did,
        phrase,
        gender,
        state,
        profile_dir,
        server_idx,
        stale_backup_paths: Vec::new(),
        device_b_states: Vec::new(),
    })
}

fn make_contact(
    did: &str,
    name: &str,
    trust_level: Option<u8>,
    syncs: Vec<FrontendSyncDescriptor>,
) -> FrontendContact {
    FrontendContact {
        did: did.to_string(),
        profile: FrontendUserProfile {
            id: Some(did.to_string()),
            first_name: Some(name.to_string()),
            ..Default::default()
        },
        tags: Vec::new(),
        added_at: Utc::now().to_rfc3339(),
        notes: None,
        trust_level,
        desired_hops: None,
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs,
        cosigner_veto_pub: None,
    }
}

fn solo_policy() -> FrontendMemberPolicyDto {
    FrontendMemberPolicyDto {
        direct_min: 4,
        hop2_enabled: false,
        bridge_min: 4,
        hop2_min: 4,
    }
}

fn trusted_circle_policy() -> FrontendMemberPolicyDto {
    FrontendMemberPolicyDto {
        direct_min: 2,
        hop2_enabled: false,
        bridge_min: 3,
        hop2_min: 3,
    }
}

fn public_club_policy() -> FrontendMemberPolicyDto {
    FrontendMemberPolicyDto {
        direct_min: 1,
        hop2_enabled: true,
        bridge_min: 1,
        hop2_min: 2,
    }
}

async fn publish_wallet_profile(w: &WalletNode) -> Result<(), String> {
    let req = FrontendSaveMyMarketProfileRequest {
        profile: FrontendUserProfile {
            first_name: Some(w.name.to_string()),
            gender: Some(w.gender.to_string()),
            geo: vec!["52.52:13.41:25".to_string()],
            service_offer: Some(format!("{} services", w.name)),
            ..Default::default()
        },
        visibility: CardFieldVisibility {
            gender: FieldAudience::Everyone,
            ..Default::default()
        },
        skills: Vec::new(),
        max_hops: 2,
        validity_years: 2,
        allow_inquiries: true,
        published: Some(true),
    };
    save_my_market_profile_impl(req, Some(CHAOS_PW.to_string()), &w.state)
        .map_err(|e| format!("save_my_market_profile {}: {}", w.name, e.message))?;
    set_card_published_impl(true, Some(CHAOS_PW.to_string()), &w.state)
        .await
        .map_err(|e| format!("set_card_published {}: {}", w.name, e.message))?;
    Ok(())
}

struct NewVoucherSpec<'a> {
    creator_idx: usize,
    amount: &'a str,
    unit: &'a str,
    validity: &'a str,
    is_test: bool,
    cosigner_dids: Vec<String>,
    required_signatures: BTreeMap<String, u32>,
    explicit_offline_only: bool,
}

struct CosignedVoucherSpec {
    creator_idx: usize,
    cosigners: Vec<(usize, &'static str)>,
    std_toml: String,
    unit: &'static str,
    amount: &'static str,
    validity: &'static str,
    is_test: bool,
    roles: BTreeMap<String, u32>,
}

struct UnauthProbeMeta<'a> {
    round: usize,
    actor: &'a str,
    server: &'a str,
    kind: &'static str,
    action_key: &'static str,
    allow_bad_request_or_conflict: bool,
}

impl ChaosUniverse {
    async fn bootstrap(seed: u64, swapped: bool) -> Result<Self, String> {
        let root_path = std::env::temp_dir().join(format!(
            "humoco_chaos_{}_{}_{}",
            seed,
            if swapped { "swapped" } else { "default" },
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root_path).map_err(|e| format!("create root dir: {e}"))?;
        let root_dir = TempDirGuard(root_path);
        fs::create_dir_all(root_dir.0.join("backups"))
            .map_err(|e| format!("create backups dir: {e}"))?;

        let regio_toml = build_signed_regio_chaos_toml()?;
        let standards = load_all_standard_tomls(None, None);
        let minuto_toml = BUNDLED_VOUCHER_STANDARD_ENTRIES
            .iter()
            .find(|(slug, _)| *slug == "minuto_v1")
            .map(|(_, s)| (*s).to_string())
            .ok_or_else(|| "missing bundled minuto_v1".to_string())?;
        let freetaler_toml = BUNDLED_VOUCHER_STANDARD_ENTRIES
            .iter()
            .find(|(slug, _)| *slug == "freetaler_v1")
            .map(|(_, s)| (*s).to_string())
            .ok_or_else(|| "missing bundled freetaler_v1".to_string())?;

        let specs = [
            ("Alice", "2", Some(0usize)),
            ("Bernd", "1", Some(1usize)),
            ("Charlie", "1", Some(2usize)),
            ("Marta", "2", Some(3usize)),
            ("Fiona", "2", Some(4usize)),
            ("Eve", "2", None),
        ];

        let mut wallets = Vec::with_capacity(specs.len());
        for (idx, (name, gender, srv_idx)) in specs.iter().enumerate() {
            wallets.push(create_wallet_node(
                &root_dir.0,
                idx,
                name,
                deterministic_phrase(idx),
                gender,
                *srv_idx,
                ProfileCreationOrigin::Fresh,
            )?);
        }
        let test_only_offender = create_wallet_node(
            &root_dir.0,
            6,
            "EveTest",
            deterministic_phrase(6),
            "2",
            None,
            ProfileCreationOrigin::Fresh,
        )?;

        // Server topology:
        // S1: Alice PrivateSolo (PHP)
        // S2: Bernd TrustedCircle (Rust) - trusts Charlie & Marta, NOT Alice or Eve
        // S3: Charlie TrustedCircle (PHP) - trusts Alice & Bernd, NOT Eve
        // S4: Marta PublicClub (Rust) - PoW public registration + PoW lock tickets
        // S5: Fiona PublicClub (PHP) - PoW lock tickets + honest members
        let server_specs = [
            (
                "s1_alice_solo",
                0usize,
                ServerFlavor::Php,
                ServerPermissionTier::PrivateSolo,
                solo_policy(),
            ),
            (
                "s2_bernd_circle",
                1usize,
                ServerFlavor::Rust,
                ServerPermissionTier::TrustedCircle,
                trusted_circle_policy(),
            ),
            (
                "s3_charlie_circle",
                2usize,
                ServerFlavor::Php,
                ServerPermissionTier::TrustedCircle,
                trusted_circle_policy(),
            ),
            (
                "s4_marta_club",
                3usize,
                ServerFlavor::Rust,
                ServerPermissionTier::PublicClub,
                public_club_policy(),
            ),
            (
                "s5_fiona_club",
                4usize,
                ServerFlavor::Php,
                ServerPermissionTier::PublicClub,
                public_club_policy(),
            ),
        ];

        let mut servers = Vec::with_capacity(server_specs.len());
        for (s_name, owner_idx, base_flavor, tier, policy) in server_specs {
            let flavor = if swapped {
                base_flavor.flipped()
            } else {
                base_flavor
            };
            let draft = prepare_sync_setup_impl(
                Some(policy.clone()),
                Some(300),
                Some(64),
                Some(25),
                Some(0),
                Some(CHAOS_PW.to_string()),
                &wallets[owner_idx].state,
            )
            .map_err(|e| format!("prepare_sync_setup {s_name}: {}", e.message))?;

            let srv = LiveSyncServer::start(servers::ServerStartParams {
                root_dir: &root_dir.0,
                seed,
                name: s_name,
                owner_idx,
                flavor,
                tier,
                admin_pubkey: &draft.admin_pubkey,
                data_dir_name: &draft.data_dir,
            })
            .await?;

            finalize_sync_setup_impl(
                srv.write_url.clone(),
                None,
                Some(CHAOS_PW.to_string()),
                &wallets[owner_idx].state,
            )
            .await
            .map_err(|e| format!("finalize_sync_setup {s_name}: {}", e.message))?;

            servers.push(srv);
        }

        // Helper closure to build a descriptor for server i
        let srv_desc = |i: usize| FrontendSyncDescriptor {
            write_url: servers[i].write_url.clone(),
            read_url: servers[i].read_url.clone(),
            slot_id: None,
            drop_pub: servers[i].admin_pubkey.clone(),
            last_seen_at: None,
            last_error_at: None,
            fail_count: 0,
            status: "active".to_string(),
            last_probed_at: None,
            sunset_at: None,
            revocation_reason: None,
            replacement: None,
        };

        // Add asymmetric WoT contacts via save_contact_with_options:
        // Note: Bernd (1) specifically does NOT trust Alice (0) -> Alice has NO write/ticket right on S2!
        let contact_edges: Vec<(usize, usize, Option<u8>, Vec<usize>)> = vec![
            // Alice knows Bernd (1), Charlie (2), Marta (3), Fiona (4)
            (0, 1, Some(1), vec![1]),
            (0, 2, Some(2), vec![2]),
            (0, 3, Some(2), vec![3]),
            (0, 4, Some(2), vec![4]),
            // Bernd trusts Charlie (3), Marta (2), Fiona (2); explicitly NOT Alice or Eve!
            (1, 2, Some(3), vec![2]),
            (1, 3, Some(2), vec![3]),
            (1, 4, Some(2), vec![4]),
            // Charlie trusts Alice (2), Bernd (3), Marta (2), Fiona (2)
            (2, 0, Some(2), vec![0]),
            (2, 1, Some(3), vec![1]),
            (2, 3, Some(2), vec![3]),
            (2, 4, Some(2), vec![4]),
            // Marta trusts Alice (2), Bernd (2), Charlie (2), Fiona (2)
            (3, 0, Some(2), vec![0]),
            (3, 1, Some(2), vec![1]),
            (3, 2, Some(2), vec![2]),
            (3, 4, Some(2), vec![4]),
            // Fiona trusts Alice (2), Bernd (2), Charlie (2), Marta (2)
            (4, 0, Some(2), vec![0]),
            (4, 1, Some(2), vec![1]),
            (4, 2, Some(2), vec![2]),
            (4, 3, Some(2), vec![3]),
        ];
        for (owner, peer, lvl, peer_srvs) in contact_edges {
            let peer_did = wallets[peer].did.clone();
            let peer_name = wallets[peer].name;
            let syncs: Vec<FrontendSyncDescriptor> = peer_srvs.into_iter().map(&srv_desc).collect();
            let contact = make_contact(&peer_did, peer_name, lvl, syncs);
            let mut svc = wallets[owner]
                .state
                .lock_service()
                .map_err(|e| format!("lock: {e:?}"))?;
            wallets[owner]
                .state
                .save_contact_with_options(&mut svc, contact, Some(CHAOS_PW), false)
                .map_err(|e| format!("save_contact {owner}->{peer}: {e}"))?;
        }

        // Push server channel member lists for S1..S5
        for w in wallets.iter().take(5) {
            sync_channel_members_impl(Some(CHAOS_PW), &w.state)
                .await
                .map_err(|e| format!("sync_channel_members {}: {}", w.name, e.message))?;
        }

        // Connect honest wallets to PublicClub S4 (via real PoW registration when Rust, or probe+save when PHP) & S5,
        // and connect Eve + EveTest ONLY to PublicClub S4/S5 (never closed S1/S2/S3).
        let rust_club_idx = if servers[3].flavor == ServerFlavor::Rust {
            3
        } else {
            4
        };
        let php_club_idx = if servers[3].flavor == ServerFlavor::Php {
            3
        } else {
            4
        };

        // Honest wallets (0..5) connect to the Rust club via PoW and PHP club via probe+save;
        // Eve (5) and EveTest also register on Rust club via real PoW!
        for w in wallets.iter().chain(std::iter::once(&test_only_offender)) {
            connect_sync_candidates_impl(
                vec![servers[rust_club_idx].write_url.clone()],
                Vec::new(),
                false,
                Some(CHAOS_PW.to_string()),
                &w.state,
                None,
            )
            .await
            .map_err(|e| format!("connect PoW club for {}: {}", w.name, e.message))?;
        }

        // Honest wallets (0..5) also add the PHP PublicClub as public sync (Fiona trusts them in member list)
        for (idx, w) in wallets.iter().take(5).enumerate() {
            if idx == servers[php_club_idx].owner_idx {
                continue;
            }
            let info = probe_public_sync_impl(
                servers[php_club_idx].write_url.clone(),
                Some(CHAOS_PW.to_string()),
                &w.state,
            )
            .await
            .map_err(|e| format!("probe php club for {}: {}", w.name, e.message))?;
            save_public_sync_impl(
                info.write_url,
                info.read_url,
                info.drop_pub,
                info.register_url,
                true,
                Some(CHAOS_PW.to_string()),
                &w.state,
            )
            .await
            .map_err(|e| format!("save php club for {}: {}", w.name, e.message))?;
        }

        // Publish market profiles (generates active cosigner_veto_pub & signed market cards),
        // upload cards, probe contact syncs, select upload syncs, and refresh lock probes!
        for w in wallets.iter().take(5) {
            publish_wallet_profile(w).await?;
            let own_srv_idx = w.server_idx.unwrap();
            let mut selected = vec![srv_desc(own_srv_idx)];
            if own_srv_idx != rust_club_idx {
                selected.push(srv_desc(rust_club_idx));
            }
            if selected.len() < 3 && own_srv_idx != php_club_idx {
                selected.push(srv_desc(php_club_idx));
            }
            set_selected_upload_syncs_with_options_impl(
                selected,
                None,
                None,
                Some(CHAOS_PW.to_string()),
                &w.state,
            )
            .await
            .map_err(|e| format!("set_selected_upload_syncs {}: {}", w.name, e.message))?;
        }

        // Sync market channels twice so everyone pulls peer cards + cosigner_veto_pubs, then refresh lock servers
        for _ in 0..2 {
            for w in wallets.iter().take(5) {
                sync_market_channels_with_options(
                    Some(true),
                    Some(true),
                    Some(false),
                    Some(CHAOS_PW.to_string()),
                    &w.state,
                )
                .await
                .map_err(|e| format!("sync_market_channels {}: {}", w.name, e.message))?;
            }
        }
        for w in wallets.iter().take(5) {
            probe_contact_syncs_impl(true, Some(CHAOS_PW.to_string()), &w.state)
                .await
                .map_err(|e| format!("probe_contact_syncs {}: {}", w.name, e.message))?;
            discover_available_syncs_impl(Some(CHAOS_PW.to_string()), &w.state)
                .await
                .map_err(|e| format!("discover_available_syncs {}: {}", w.name, e.message))?;
            refresh_lock_servers_impl(Some(CHAOS_PW.to_string()), &w.state)
                .await
                .map_err(|e| format!("refresh_lock_servers {}: {}", w.name, e.message))?;
        }
        for w in [&wallets[5], &test_only_offender] {
            publish_wallet_profile(w).await?;
            refresh_lock_servers_impl(Some(CHAOS_PW.to_string()), &w.state)
                .await
                .map_err(|e| format!("refresh_lock_servers {}: {}", w.name, e.message))?;
        }

        let honest_dids: HashSet<String> = wallets.iter().take(5).map(|w| w.did.clone()).collect();
        let test_did = test_only_offender.did.clone();

        Ok(Self {
            seed,
            swapped,
            wallets,
            test_only_offender,
            servers,
            standards,
            regio_toml,
            minuto_toml,
            freetaler_toml,
            tracker: InvariantTracker::new(honest_dids, test_did),
            rng: SplitMix64::new(seed),
            bound_root_slots_seen: Vec::new(),
            _root_dir: root_dir,
            _mock_time_reset: MockTimeReset,
        })
    }

    fn all_wallet_refs(&self) -> Vec<(&str, &AppState, &str)> {
        let mut out = Vec::new();
        for w in &self.wallets {
            out.push((w.name, &w.state, CHAOS_PW));
            for (b_name, b_state, _) in &w.device_b_states {
                out.push((b_name.as_str(), b_state, CHAOS_PW));
            }
        }
        out.push((
            self.test_only_offender.name,
            &self.test_only_offender.state,
            CHAOS_PW,
        ));
        out
    }

    fn active_server_count(&mut self) -> usize {
        let mut count = 0;
        for s in &mut self.servers {
            if s.is_running() {
                count += 1;
            }
        }
        count
    }

    async fn restart_all_servers(&mut self) {
        for srv in &mut self.servers {
            if !srv.is_running() {
                srv.restart().await.unwrap_or_else(|e| {
                    panic!("SEED={}: failed restarting {}: {e}", self.seed, srv.name)
                });
            }
        }
    }

    fn make_new_voucher_data(&self, spec: NewVoucherSpec<'_>) -> FrontendNewVoucherData {
        let NewVoucherSpec {
            creator_idx,
            amount,
            unit,
            validity,
            is_test,
            cosigner_dids,
            required_signatures,
            explicit_offline_only,
        } = spec;
        let w = &self.wallets[creator_idx];
        FrontendNewVoucherData {
            nominal_value: NominalValueData {
                amount: amount.to_string(),
                unit: unit.to_string(),
            },
            creator: FrontendCreatorData {
                first_name: Some(w.name.to_string()),
                gender: Some(w.gender.to_string()),
                geo: vec!["52.52:13.41:25".to_string()],
                ..Default::default()
            },
            validity_duration: Some(validity.to_string()),
            non_redeemable_test_voucher: is_test,
            collateral: if unit == "Minuto" {
                FrontendCollateralData {
                    amount: amount.to_string(),
                    unit: "Minuto".to_string(),
                    abbreviation: "Minuto".to_string(),
                }
            } else {
                FrontendCollateralData {
                    amount: String::new(),
                    unit: String::new(),
                    abbreviation: String::new(),
                }
            },
            layer2_anchor: None,
            allow_offline_only: true,
            expected_committee: None,
            force_reprobe: false,
            explicit_offline_only,
            required_signatures,
            cosigner_dids,
        }
    }

    fn record_bound_root_slot_from_details(
        &mut self,
        creator_idx: usize,
        det: &crate::models::FrontendVoucherDetails,
    ) {
        if let (Some(aid_hex), Some(init_tx)) = (
            det.voucher.layer2_anchor.as_deref(),
            det.voucher.transactions.first(),
        ) {
            let manifest_opt = self.wallets[creator_idx]
                .state
                .lock_service()
                .ok()
                .and_then(|s| {
                    s.with_wallet(|w| w.profile.l2_anchor_manifests.get(aid_hex).cloned())
                        .ok()
                        .flatten()
                });
            if let (Ok(aid), Ok(ds), Some(manifest)) = (
                human_money_core::humoco_proto::decode_hex_fixed::<32>(aid_hex),
                human_money_core::services::crypto::decode_bs58_fixed::<32>(
                    &init_tx.t_id,
                    "init.t_id",
                ),
                manifest_opt,
            ) {
                let root_slot = human_money_core::humoco_proto::derive_slot(&aid, &ds);
                for srv in &manifest.servers {
                    if let Some(s_idx) = self
                        .servers
                        .iter()
                        .position(|s| s.write_url == srv.write_url)
                    {
                        self.bound_root_slots_seen.push((
                            s_idx,
                            aid,
                            manifest.retain_until_quarter,
                            root_slot,
                        ));
                    }
                }
            }
        }
    }

    async fn action_create_unbound(&mut self, round: usize) {
        let creator_idx = self.rng.gen_range(5);
        let amount = ["20.00", "50.00", "100.00"][self.rng.gen_range(3)];
        let offline_only = self.rng.gen_bool(1, 6);
        let data = self.make_new_voucher_data(NewVoucherSpec {
            creator_idx,
            amount,
            unit: "Taler",
            validity: "P1Y",
            is_test: false,
            cosigner_dids: Vec::new(),
            required_signatures: BTreeMap::new(),
            explicit_offline_only: offline_only,
        });
        let res = create_new_voucher_impl(
            self.regio_toml.clone(),
            data,
            Some(CHAOS_PW.to_string()),
            &self.wallets[creator_idx].state,
        )
        .await;
        match res {
            Ok(det) => {
                self.tracker.record_action(
                    round,
                    "create_unbound",
                    format!(
                        "{} minted {} Taler (anchored={})",
                        self.wallets[creator_idx].name,
                        amount,
                        det.voucher.layer2_anchor.is_some()
                    ),
                );
            }
            Err(e) => {
                self.tracker.record_action(
                    round,
                    "create_unbound_err",
                    format!("{} mint err: {}", self.wallets[creator_idx].name, e.message),
                );
            }
        }
    }

    async fn action_create_cosigned(&mut self, round: usize) {
        let mode = self.rng.gen_range(3);
        let CosignedVoucherSpec {
            creator_idx,
            cosigners,
            std_toml,
            unit,
            amount,
            validity,
            is_test,
            roles,
        } = match mode {
            // Minuto requires 1 male ("1") + 1 female ("2") guarantor
            0 => {
                let c = 0usize; // Alice creates with Bernd (1, male) + Marta (3, female) or Charlie (2, male) + Fiona (4, female)
                let (m_idx, f_idx) = if self.rng.gen_bool(1, 2) {
                    (1usize, 3usize)
                } else {
                    (2usize, 4usize)
                };
                let mut req = BTreeMap::new();
                req.insert("guarantor".to_string(), 2);
                CosignedVoucherSpec {
                    creator_idx: c,
                    cosigners: vec![(m_idx, "guarantor"), (f_idx, "guarantor")],
                    std_toml: self.minuto_toml.clone(),
                    unit: "Minuto",
                    amount: "60",
                    validity: "P5Y",
                    is_test: false,
                    roles: req,
                }
            }
            // RegularTaler (real non-test) with guarantor
            1 => {
                let c = self.rng.gen_range(5);
                let cs = (c + 1) % 5;
                let role = "guarantor";
                let mut req = BTreeMap::new();
                req.insert(role.to_string(), 1);
                CosignedVoucherSpec {
                    creator_idx: c,
                    cosigners: vec![(cs, role)],
                    std_toml: self.regio_toml.clone(),
                    unit: "Taler",
                    amount: "40.00",
                    validity: "P1Y",
                    is_test: false,
                    roles: req,
                }
            }
            // FreeTaler test voucher with optional guarantor
            _ => {
                let c = self.rng.gen_range(5);
                let cs = (c + 1) % 5;
                let mut req = BTreeMap::new();
                req.insert("guarantor".to_string(), 1);
                CosignedVoucherSpec {
                    creator_idx: c,
                    cosigners: vec![(cs, "guarantor")],
                    std_toml: self.freetaler_toml.clone(),
                    unit: "Taler",
                    amount: "25.00",
                    validity: "P1Y",
                    is_test: true,
                    roles: req,
                }
            }
        };

        let cosigner_dids: Vec<String> = cosigners
            .iter()
            .map(|(idx, _)| self.wallets[*idx].did.clone())
            .collect();
        let data = self.make_new_voucher_data(NewVoucherSpec {
            creator_idx,
            amount,
            unit,
            validity,
            is_test,
            cosigner_dids,
            required_signatures: roles,
            explicit_offline_only: false,
        });

        let Ok(mut det) = create_new_voucher_impl(
            std_toml,
            data,
            Some(CHAOS_PW.to_string()),
            &self.wallets[creator_idx].state,
        )
        .await
        else {
            self.tracker.record_action(
                round,
                "create_cosigned_err",
                format!("{} draft create err", self.wallets[creator_idx].name),
            );
            return;
        };

        for (cs_idx, role) in cosigners {
            let cs_did = self.wallets[cs_idx].did.clone();
            let req_bytes = {
                let mut svc = self.wallets[creator_idx].state.lock_service().unwrap();
                let probe_cache = self.wallets[creator_idx]
                    .state
                    .get_or_load_internal_lifecycle(&mut svc, Some(CHAOS_PW))
                    .ok()
                    .map(|lc| lc.l2_probe_cache);
                create_signing_request_bundle_impl(
                    &det.local_instance_id,
                    ContainerConfig::TargetDid(cs_did, PrivacyMode::CleartextRouting),
                    probe_cache.as_ref(),
                    Some(CHAOS_PW),
                    &svc,
                )
            };
            let req_bytes = match req_bytes {
                Ok(b) => b,
                Err(e) => {
                    self.tracker.record_action(
                        round,
                        "create_cosigned_sig_err",
                        format!("req_bytes err: {}", e.message),
                    );
                    continue;
                }
            };
            let opened = {
                let svc = self.wallets[cs_idx].state.lock_service().unwrap();
                open_voucher_signing_request_impl(&req_bytes, Some(CHAOS_PW), &svc)
            };
            let opened = match opened {
                Ok(o) => o,
                Err(e) => {
                    self.tracker.record_action(
                        round,
                        "create_cosigned_sig_err",
                        format!("open err: {}", e.message),
                    );
                    continue;
                }
            };
            let signer_profile = FrontendUserProfile {
                id: Some(self.wallets[cs_idx].did.clone()),
                first_name: Some(self.wallets[cs_idx].name.to_string()),
                gender: Some(self.wallets[cs_idx].gender.to_string()),
                ..Default::default()
            };
            let creator_did = self.wallets[creator_idx].did.clone();
            let sig_res = create_detached_signature_response_bundle_impl(
                opened.voucher,
                role.to_string(),
                Some(signer_profile),
                ContainerConfig::TargetDid(creator_did, PrivacyMode::CleartextRouting),
                Some(CHAOS_PW.to_string()),
                opened.anchor_manifest_json,
                opened.anchor_delegations_json,
                Some(format!("Signed at round {round}")),
                None,
                &self.wallets[cs_idx].state,
            )
            .await;
            let sig_bytes = match sig_res {
                Ok(b) => b,
                Err(e) => {
                    self.tracker.record_action(
                        round,
                        "create_cosigned_sig_err",
                        format!("sign err ({}): {}", self.wallets[cs_idx].name, e.message),
                    );
                    continue;
                }
            };
            let attach_res = {
                let mut svc = self.wallets[creator_idx].state.lock_service().unwrap();
                svc.process_and_attach_signature(&sig_bytes, &self.standards, None, Some(CHAOS_PW))
            };
            match attach_res {
                Ok(_) => {
                    if let Ok(updated) = get_voucher_details_impl(
                        det.local_instance_id.clone(),
                        &self.wallets[creator_idx].state,
                    ) {
                        det = updated;
                    }
                }
                Err(e) => {
                    self.tracker.record_action(
                        round,
                        "create_cosigned_sig_err",
                        format!("attach err: {e}"),
                    );
                }
            }
        }
        self.record_bound_root_slot_from_details(creator_idx, &det);
        self.tracker.record_action(
            round,
            "create_cosigned",
            format!(
                "{} created cosigned {} status={} sigs={}",
                self.wallets[creator_idx].name,
                unit,
                det.status,
                det.voucher.signatures.len()
            ),
        );
    }

    fn pick_active_voucher(
        &mut self,
        wallet_idx: usize,
        want_test: Option<bool>,
        exclude_creator: Option<&str>,
        only_creator: Option<&str>,
    ) -> Option<(String, String, String, bool)> {
        let summaries =
            get_voucher_summaries_impl(want_test, &self.wallets[wallet_idx].state).ok()?;
        let mut candidates: Vec<_> = summaries
            .into_iter()
            .filter(|s| s.status == "active")
            .filter(|s| exclude_creator.is_none_or(|c| s.creator_id != c))
            .filter(|s| only_creator.is_none_or(|c| s.creator_id == c))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        // Wallet summary order is HashMap-backed; sort by deterministic content fields (never random UUID).
        candidates.sort_by(|a, b| {
            (
                a.is_test_voucher,
                &a.unit,
                &a.current_amount,
                &a.creator_id,
                a.transaction_count,
                a.signatures_count,
                a.has_layer2_anchor,
                &a.valid_until,
            )
                .cmp(&(
                    b.is_test_voucher,
                    &b.unit,
                    &b.current_amount,
                    &b.creator_id,
                    b.transaction_count,
                    b.signatures_count,
                    b.has_layer2_anchor,
                    &b.valid_until,
                ))
        });
        let chosen = &candidates[self.rng.gen_range(candidates.len())];
        Some((
            chosen.local_instance_id.clone(),
            chosen.current_amount.clone(),
            chosen.creator_id.clone(),
            chosen.is_test_voucher,
        ))
    }

    fn compute_split_amount(&mut self, full: &str) -> String {
        let do_split = self.rng.gen_bool(1, 2);
        if let Ok(val) = full.trim().parse::<f64>() {
            if val >= 4.0 && do_split {
                let part = (val / 2.0).floor();
                if full.contains('.') {
                    return format!("{part:.2}");
                }
                return format!("{}", part as i64);
            }
        }
        full.to_string()
    }

    async fn receive_bundle_with_offline_confirm(
        bundle_bytes: Vec<u8>,
        standards: &HashMap<String, String>,
        commit_mode: ReceiveCommitMode,
        recipient_state: &AppState,
    ) -> Result<crate::models::ReceiveSuccessPayload, crate::models::FrontendError> {
        let res = receive_bundle_impl(
            None,
            bundle_bytes.clone(),
            standards.clone(),
            Some(CHAOS_PW.to_string()),
            false,
            Some(commit_mode),
            None,
            recipient_state,
        )
        .await;
        if commit_mode == ReceiveCommitMode::OnlineVerify {
            if let Ok(ref p) = res {
                let is_uncommitted_offline = p.newly_committed == Some(false)
                    && p.checkout_verdict
                        .as_ref()
                        .is_some_and(|v| v.outcome == "OfflineOnly");
                if is_uncommitted_offline {
                    return receive_bundle_impl(
                        None,
                        bundle_bytes,
                        standards.clone(),
                        Some(CHAOS_PW.to_string()),
                        false,
                        Some(ReceiveCommitMode::ForceTrustOffline),
                        p.purchase_id.clone(),
                        recipient_state,
                    )
                    .await;
                }
            }
        }
        res
    }

    async fn action_transfer_or_post(&mut self, round: usize) {
        let sender_idx = self.rng.gen_range(6); // include Eve receiving/sending normal txs too
        let Some((lid, full_amt, creator_id, _)) =
            self.pick_active_voucher(sender_idx, None, None, None)
        else {
            self.action_create_unbound(round).await;
            return;
        };
        let mut recipient_idx = self.rng.gen_range(6);
        if recipient_idx == sender_idx {
            recipient_idx = (sender_idx + 1) % 6;
        }
        if sender_idx < 5 && recipient_idx == 5 && creator_id == self.wallets[5].did {
            recipient_idx = (sender_idx + 1) % 5;
        }
        let send_amt = self.compute_split_amount(&full_amt);
        let post_roll = self.rng.gen_bool(1, 4);
        let use_post = sender_idx < 5 && recipient_idx < 5 && post_roll;
        let recipient_did = self.wallets[recipient_idx].did.clone();
        let sender_name = self.wallets[sender_idx].name.to_string();

        let created = create_transfer_bundle_impl(
            None,
            recipient_did,
            vec![FrontendSourceTransfer {
                local_instance_id: lid,
                amount_to_send: send_amt.clone(),
            }],
            Some(format!("chaos-r{round}")),
            Some(sender_name),
            self.standards.clone(),
            Some(false),
            Some(false),
            Some(false),
            Some(CHAOS_PW.to_string()),
            &self.wallets[sender_idx].state,
        )
        .await;

        let Ok(bundle_res) = created else {
            self.tracker.record_action(
                round,
                "transfer_err",
                format!(
                    "{}->{} transfer rejected",
                    self.wallets[sender_idx].name, self.wallets[recipient_idx].name
                ),
            );
            return;
        };

        if use_post {
            let dep = deposit_transfer_to_post_impl(
                bundle_res.bundle_id.clone(),
                Some(CHAOS_PW.to_string()),
                &self.wallets[sender_idx].state,
            )
            .await;
            let _ = sync_post_channels_with_options_impl(
                None,
                Some(true),
                Some(&self.standards),
                false,
                Some(CHAOS_PW.to_string()),
                &self.wallets[recipient_idx].state,
            )
            .await;
            if let Ok(summary) = get_post_inbox_summary_impl(
                Some(CHAOS_PW.to_string()),
                &self.wallets[recipient_idx].state,
            ) {
                for p in summary.pending_tolerance_payments {
                    let _ = confirm_pending_post_payment_impl(
                        None,
                        p.msg_id,
                        Some(CHAOS_PW.to_string()),
                        &self.wallets[recipient_idx].state,
                    )
                    .await;
                }
            }
            let post_key = if dep.is_ok() {
                "transfer_post"
            } else {
                "transfer_post_err"
            };
            self.tracker.record_action(
                round,
                post_key,
                format!(
                    "{}->{} amt={} ok={}",
                    self.wallets[sender_idx].name,
                    self.wallets[recipient_idx].name,
                    send_amt,
                    dep.is_ok()
                ),
            );
            return;
        }

        let commit_mode = if self.active_server_count() < 3 {
            ReceiveCommitMode::ForceTrustOffline
        } else {
            ReceiveCommitMode::OnlineVerify
        };
        let recv = Self::receive_bundle_with_offline_confirm(
            bundle_res.bundle_data,
            &self.standards,
            commit_mode,
            &self.wallets[recipient_idx].state,
        )
        .await;
        let split_key = if recv.is_ok() {
            "transfer_split"
        } else {
            "transfer_split_err"
        };
        self.tracker.record_action(
            round,
            split_key,
            format!(
                "{}->{} amt={} recv_ok={}",
                self.wallets[sender_idx].name,
                self.wallets[recipient_idx].name,
                send_amt,
                recv.is_ok()
            ),
        );
    }

    async fn action_redeem(&mut self, round: usize) {
        // Pick an active non-test voucher created by an honest participant (wallets[..5], excluding
        // designated attacker Eve at index 5 so random chaos redeems never archive one half of
        // an active double-spend back to the attacker before final verification) and send it back
        // to its creator.
        let attacker_did = self.wallets[5].did.clone();
        for holder_idx in 0..5 {
            let holder_did = self.wallets[holder_idx].did.clone();
            if let Ok(summaries) =
                get_voucher_summaries_impl(Some(false), &self.wallets[holder_idx].state)
            {
                let mut candidates: Vec<_> = summaries
                    .into_iter()
                    .filter(|s| s.status == "active")
                    .filter(|s| s.creator_id != holder_did && s.creator_id != attacker_did)
                    .collect();
                candidates.sort_by(|a, b| {
                    (
                        a.is_test_voucher,
                        &a.unit,
                        &a.current_amount,
                        &a.creator_id,
                        a.transaction_count,
                        a.signatures_count,
                        a.has_layer2_anchor,
                        &a.valid_until,
                    )
                        .cmp(&(
                            b.is_test_voucher,
                            &b.unit,
                            &b.current_amount,
                            &b.creator_id,
                            b.transaction_count,
                            b.signatures_count,
                            b.has_layer2_anchor,
                            &b.valid_until,
                        ))
                });
                if !candidates.is_empty() {
                    let chosen = &candidates[self.rng.gen_range(candidates.len())];
                    let (lid, amt, creator_did) = (
                        chosen.local_instance_id.clone(),
                        chosen.current_amount.clone(),
                        chosen.creator_id.clone(),
                    );
                    if let Some(creator_idx) =
                        self.wallets[..5].iter().position(|w| w.did == creator_did)
                    {
                        let created = create_transfer_bundle_impl(
                            None,
                            creator_did,
                            vec![FrontendSourceTransfer {
                                local_instance_id: lid,
                                amount_to_send: amt.clone(),
                            }],
                            Some("chaos-redeem".to_string()),
                            Some(self.wallets[holder_idx].name.to_string()),
                            self.standards.clone(),
                            Some(false),
                            Some(false),
                            Some(false),
                            Some(CHAOS_PW.to_string()),
                            &self.wallets[holder_idx].state,
                        )
                        .await;
                        if let Ok(bundle) = created {
                            let recv = Self::receive_bundle_with_offline_confirm(
                                bundle.bundle_data,
                                &self.standards,
                                ReceiveCommitMode::OnlineVerify,
                                &self.wallets[creator_idx].state,
                            )
                            .await;
                            let key = if recv.is_ok() { "redeem" } else { "redeem_err" };
                            self.tracker.record_action(
                                round,
                                key,
                                format!(
                                    "{}->{} amt={} ok={}",
                                    self.wallets[holder_idx].name,
                                    self.wallets[creator_idx].name,
                                    amt,
                                    recv.is_ok()
                                ),
                            );
                            return;
                        }
                    }
                }
            }
        }
        self.action_transfer_or_post(round).await;
    }

    async fn action_guarantor_claim(&mut self, round: usize) {
        for holder_idx in 0..5 {
            let mut summaries =
                match get_voucher_summaries_impl(Some(false), &self.wallets[holder_idx].state) {
                    Ok(s) => s,
                    Err(_) => continue,
                };
            summaries.sort_by(|a, b| {
                (
                    &a.unit,
                    &a.current_amount,
                    &a.creator_id,
                    a.transaction_count,
                    a.signatures_count,
                    a.has_layer2_anchor,
                    &a.valid_until,
                )
                    .cmp(&(
                        &b.unit,
                        &b.current_amount,
                        &b.creator_id,
                        b.transaction_count,
                        b.signatures_count,
                        b.has_layer2_anchor,
                        &b.valid_until,
                    ))
            });
            for s in summaries.into_iter().filter(|x| x.status == "active") {
                if let Ok(det) = get_voucher_details_impl(
                    s.local_instance_id.clone(),
                    &self.wallets[holder_idx].state,
                ) {
                    let guarantor_sig = det.voucher.signatures.iter().find(|sig| {
                        sig.role == "guarantor" && sig.signer_id != self.wallets[holder_idx].did
                    });
                    if let Some(gsig) = guarantor_sig {
                        let g_did = gsig.signer_id.clone();
                        if let Some(g_idx) = self.wallets.iter().position(|w| w.did == g_did) {
                            let std_toml = self
                                .standards
                                .get(&det.voucher.voucher_standard.uuid)
                                .cloned()
                                .unwrap_or_else(|| self.regio_toml.clone());
                            let claim = create_guarantor_claim_bundle_impl(
                                None,
                                s.local_instance_id,
                                g_did,
                                det.current_amount.clone(),
                                std_toml,
                                Some(format!("chaos-claim-r{round}")),
                                Some(false),
                                Some(CHAOS_PW.to_string()),
                                &self.wallets[holder_idx].state,
                            )
                            .await;
                            if let Ok(dto) = claim {
                                let recv = receive_bundle_impl(
                                    None,
                                    dto.bundle_data,
                                    self.standards.clone(),
                                    Some(CHAOS_PW.to_string()),
                                    false,
                                    Some(ReceiveCommitMode::OnlineVerify),
                                    None,
                                    &self.wallets[g_idx].state,
                                )
                                .await;
                                let claim_key = if recv.is_ok() {
                                    "guarantor_claim"
                                } else {
                                    "guarantor_claim_err"
                                };
                                self.tracker.record_action(
                                    round,
                                    claim_key,
                                    format!(
                                        "{} claims from {} ok={}",
                                        self.wallets[holder_idx].name,
                                        self.wallets[g_idx].name,
                                        recv.is_ok()
                                    ),
                                );
                                return;
                            }
                        }
                    }
                }
            }
        }
        self.action_create_cosigned(round).await;
    }

    async fn action_time_jump_lifecycle(&mut self, round: usize) {
        let variant = self.rng.gen_range(3);
        let wall_now = Utc::now();

        match variant {
            // Variant 0: Inside 180-day courtesy grace (minted 400d ago with P1Y -> expired 35d ago; deletable_at still in future!)
            0 => {
                let mint_time = wall_now - ChronoDuration::days(400);
                let target_voucher_id = {
                    let _guard = MockTimeReset;
                    human_money_core::services::utils::set_mock_time(Some(
                        mint_time.to_rfc3339_opts(SecondsFormat::Micros, true),
                    ));
                    let data = self.make_new_voucher_data(NewVoucherSpec {
                        creator_idx: 0, // Alice
                        amount: "15.00",
                        unit: "Taler",
                        validity: "P1Y",
                        is_test: false,
                        cosigner_dids: Vec::new(),
                        required_signatures: BTreeMap::new(),
                        explicit_offline_only: true, // historical offline voucher avoids wall-clock L2 timestamp skew
                    });
                    let det = create_new_voucher_impl(
                        self.regio_toml.clone(),
                        data,
                        Some(CHAOS_PW.to_string()),
                        &self.wallets[0].state,
                    )
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "SEED={}: time_jump_grace historical mint failed: {}",
                            self.seed, e.message
                        )
                    });
                    let v_id = det.voucher.voucher_id.clone();
                    // Transfer to Charlie (2) 300 days ago (before expiry)
                    let tx_time = wall_now - ChronoDuration::days(300);
                    human_money_core::services::utils::set_mock_time(Some(
                        tx_time.to_rfc3339_opts(SecondsFormat::Micros, true),
                    ));
                    let b = create_transfer_bundle_impl(
                        None,
                        self.wallets[2].did.clone(),
                        vec![FrontendSourceTransfer {
                            local_instance_id: det.local_instance_id,
                            amount_to_send: "15.00".to_string(),
                        }],
                        None,
                        Some("Alice".to_string()),
                        self.standards.clone(),
                        Some(false),
                        Some(false),
                        Some(false),
                        Some(CHAOS_PW.to_string()),
                        &self.wallets[0].state,
                    )
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "SEED={}: time_jump_grace historical transfer failed: {}",
                            self.seed, e.message
                        )
                    });
                    receive_bundle_impl(
                        None,
                        b.bundle_data,
                        self.standards.clone(),
                        Some(CHAOS_PW.to_string()),
                        false,
                        Some(ReceiveCommitMode::ForceTrustOffline),
                        None,
                        &self.wallets[2].state,
                    )
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "SEED={}: time_jump_grace historical receive failed: {}",
                            self.seed, e.message
                        )
                    });
                    v_id
                };
                // Back at wall-clock now (expired 35d ago < 180d grace): locate exact voucher on Charlie
                let charlie_sums = get_voucher_summaries_impl(Some(false), &self.wallets[2].state)
                    .expect("charlie summaries");
                let (lid, det_c) = charlie_sums
                    .into_iter()
                    .find_map(|s| {
                        get_voucher_details_impl(
                            s.local_instance_id.clone(),
                            &self.wallets[2].state,
                        )
                        .ok()
                        .filter(|d| d.voucher.voucher_id == target_voucher_id)
                        .map(|d| (s.local_instance_id, d))
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "SEED={}: historical voucher {target_voucher_id} missing on Charlie",
                            self.seed
                        )
                    });
                assert!(
                    det_c.is_expired && det_c.can_courtesy_redeem,
                    "SEED={}: expected 35d-expired voucher inside courtesy grace (expired={}, can_courtesy={})",
                    self.seed,
                    det_c.is_expired,
                    det_c.can_courtesy_redeem
                );
                // 3rd-party transfer to Marta MUST be rejected with voucherNotActive
                let third_party = create_transfer_bundle_impl(
                    None,
                    self.wallets[3].did.clone(),
                    vec![FrontendSourceTransfer {
                        local_instance_id: lid.clone(),
                        amount_to_send: det_c.current_amount.clone(),
                    }],
                    None,
                    None,
                    self.standards.clone(),
                    Some(false),
                    Some(false),
                    Some(false),
                    Some(CHAOS_PW.to_string()),
                    &self.wallets[2].state,
                )
                .await;
                let tp_err = third_party.err().unwrap_or_else(|| {
                    panic!(
                        "SEED={}: 3rd-party transfer of expired voucher MUST fail",
                        self.seed
                    )
                });
                assert_eq!(
                    tp_err.code, "error.validation.voucherNotActive",
                    "SEED={}: unexpected error code for expired 3rd-party transfer: {:?}",
                    self.seed, tp_err
                );
                // Courtesy redeem back to Alice MUST succeed
                let rb = create_transfer_bundle_impl(
                    None,
                    self.wallets[0].did.clone(),
                    vec![FrontendSourceTransfer {
                        local_instance_id: lid,
                        amount_to_send: det_c.current_amount,
                    }],
                    None,
                    Some("Charlie".to_string()),
                    self.standards.clone(),
                    Some(false),
                    Some(false),
                    Some(false),
                    Some(CHAOS_PW.to_string()),
                    &self.wallets[2].state,
                )
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "SEED={}: courtesy redeem send inside 180d grace failed: {}",
                        self.seed, e.message
                    )
                });
                let recv_ok = receive_bundle_impl(
                    None,
                    rb.bundle_data,
                    self.standards.clone(),
                    Some(CHAOS_PW.to_string()),
                    false,
                    Some(ReceiveCommitMode::ForceTrustOffline),
                    None,
                    &self.wallets[0].state,
                )
                .await;
                assert!(
                    recv_ok.is_ok(),
                    "SEED={}: courtesy redeem inside 180d grace failed: {:?}",
                    self.seed,
                    recv_ok.err()
                );
                self.tracker.record_action(
                    round,
                    "time_jump_grace",
                    "verified expired 3rd-party block + courtesy redeem inside 180d grace".into(),
                );
            }
            // Variant 1: Past 180d grace (minted 600d ago with P1Y -> expired 235d ago) -> redeem MUST be blocked cleanly
            1 => {
                let mint_time = wall_now - ChronoDuration::days(600);
                let target_voucher_id = {
                    let _guard = MockTimeReset;
                    human_money_core::services::utils::set_mock_time(Some(
                        mint_time.to_rfc3339_opts(SecondsFormat::Micros, true),
                    ));
                    let data = self.make_new_voucher_data(NewVoucherSpec {
                        creator_idx: 2, // Charlie
                        amount: "12.00",
                        unit: "Taler",
                        validity: "P1Y",
                        is_test: false,
                        cosigner_dids: Vec::new(),
                        required_signatures: BTreeMap::new(),
                        explicit_offline_only: true, // offline-only historical voucher
                    });
                    let det = create_new_voucher_impl(
                        self.regio_toml.clone(),
                        data,
                        Some(CHAOS_PW.to_string()),
                        &self.wallets[2].state,
                    )
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "SEED={}: >180d historical mint failed: {}",
                            self.seed, e.message
                        )
                    });
                    let v_id = det.voucher.voucher_id.clone();
                    let tx_time = wall_now - ChronoDuration::days(500);
                    human_money_core::services::utils::set_mock_time(Some(
                        tx_time.to_rfc3339_opts(SecondsFormat::Micros, true),
                    ));
                    let b = create_transfer_bundle_impl(
                        None,
                        self.wallets[3].did.clone(),
                        vec![FrontendSourceTransfer {
                            local_instance_id: det.local_instance_id,
                            amount_to_send: "12.00".to_string(),
                        }],
                        None,
                        None,
                        self.standards.clone(),
                        Some(false),
                        Some(false),
                        Some(false),
                        Some(CHAOS_PW.to_string()),
                        &self.wallets[2].state,
                    )
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "SEED={}: >180d historical transfer failed: {}",
                            self.seed, e.message
                        )
                    });
                    receive_bundle_impl(
                        None,
                        b.bundle_data,
                        self.standards.clone(),
                        Some(CHAOS_PW.to_string()),
                        false,
                        Some(ReceiveCommitMode::ForceTrustOffline),
                        None,
                        &self.wallets[3].state,
                    )
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "SEED={}: >180d historical receive failed: {}",
                            self.seed, e.message
                        )
                    });
                    v_id
                };
                // Wall-clock now: past 180d grace
                let summaries = get_voucher_summaries_impl(Some(false), &self.wallets[3].state)
                    .expect("marta summaries");
                let (lid, det_m) = summaries
                    .into_iter()
                    .find_map(|s| {
                        get_voucher_details_impl(s.local_instance_id.clone(), &self.wallets[3].state)
                            .ok()
                            .filter(|d| d.voucher.voucher_id == target_voucher_id)
                            .map(|d| (s.local_instance_id, d))
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "SEED={}: >180d historical voucher {target_voucher_id} missing on Marta",
                            self.seed
                        )
                    });
                assert!(
                    det_m.is_expired && det_m.expired_days > 180 && !det_m.can_courtesy_redeem,
                    "SEED={}: >180d expired voucher must have is_expired=true, expired_days>180, can_courtesy_redeem=false (got expired={}, days={}, courtesy={})",
                    self.seed,
                    det_m.is_expired,
                    det_m.expired_days,
                    det_m.can_courtesy_redeem
                );
                let res = create_transfer_bundle_impl(
                    None,
                    self.wallets[2].did.clone(),
                    vec![FrontendSourceTransfer {
                        local_instance_id: lid,
                        amount_to_send: det_m.current_amount,
                    }],
                    None,
                    None,
                    self.standards.clone(),
                    Some(false),
                    Some(false),
                    Some(false),
                    Some(CHAOS_PW.to_string()),
                    &self.wallets[3].state,
                )
                .await;
                let past_err = res.err().unwrap_or_else(|| {
                    panic!("SEED={}: redeem past 180d grace MUST be blocked", self.seed)
                });
                assert_eq!(
                    past_err.code, "error.validation.voucherNotActive",
                    "SEED={}: unexpected error code past 180d grace: {:?}",
                    self.seed, past_err
                );
                self.tracker.record_action(
                    round,
                    "time_jump_past_grace",
                    "verified >180d post-expiry block without false KnownOffender".into(),
                );
            }
            // Variant 2: Run server Lock-GC at current timestamp + forward clock check
            _ => {
                let s_idx = self.rng.gen_range(self.servers.len());
                // Run GC at current real timestamp (should NOT purge active valid anchors) and assert healthy execution
                let now_secs = Utc::now().timestamp().max(0) as u64;
                let gc_out = self.servers[s_idx]
                    .run_lock_gc(now_secs)
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "SEED={}: run_lock_gc on {} failed: {e}",
                            self.seed, self.servers[s_idx].name
                        )
                    });
                {
                    let _guard = MockTimeReset;
                    let future = wall_now + ChronoDuration::days(10);
                    human_money_core::services::utils::set_mock_time(Some(
                        future.to_rfc3339_opts(SecondsFormat::Micros, true),
                    ));
                    get_voucher_summaries_impl(None, &self.wallets[0].state).unwrap_or_else(|e| {
                        panic!(
                            "SEED={}: forward-clock voucher summary failed: {}",
                            self.seed, e.message
                        )
                    });
                }
                self.tracker.record_action(
                    round,
                    "time_jump_gc",
                    format!("server={} gc={gc_out}", self.servers[s_idx].name),
                );
            }
        }
    }

    async fn action_backup_restore_split_brain(&mut self, round: usize) {
        let w_idx = self.rng.gen_range(5);
        // 1) Export a stale snapshot (and also run sync_backup on honest server)
        let _ = sync_backup_with_standards_impl(
            Some(CHAOS_PW.to_string()),
            Some(true),
            self.standards.clone(),
            &self.wallets[w_idx].state,
        )
        .await;

        let exported = export_wallet_backup_file_with_standards_impl(
            BackupProtectionMode::MnemonicOnly,
            None,
            Some(CHAOS_PW),
            &self.wallets[w_idx].state,
            self.standards.clone(),
        );
        let Ok(exported) = exported else {
            self.tracker
                .record_action(round, "backup_err", "export failed".into());
            return;
        };
        let b_path = self
            ._root_dir
            .0
            .join("backups")
            .join(format!("{}_r{round}.hmcbackup", self.wallets[w_idx].name));
        if fs::write(&b_path, exported.container_json.as_bytes()).is_err() {
            return;
        }
        self.wallets[w_idx].stale_backup_paths.push(b_path.clone());

        // 2) Spend a voucher AFTER taking the backup so the backup becomes genuinely STALE!
        let mut spent_voucher_id: Option<String> = None;
        let mut spent_local_id: Option<String> = None;
        let mut spent_tip_tid: Option<String> = None;
        let mut spent_was_anchored = false;
        let mut post_backup_spend_l2_locked = false;
        if let Some((lid, amt, _, _)) = self.pick_active_voucher(w_idx, Some(false), None, None) {
            let rec_idx = (w_idx + 1) % 5;
            spent_local_id = Some(lid.clone());
            if let Ok(det) = get_voucher_details_impl(lid.clone(), &self.wallets[w_idx].state) {
                spent_voucher_id = Some(det.voucher.voucher_id);
                spent_tip_tid = det.voucher.transactions.last().map(|t| t.t_id.clone());
                spent_was_anchored = det.voucher.layer2_anchor.is_some();
            }
            if let Ok(bundle) = create_transfer_bundle_impl(
                None,
                self.wallets[rec_idx].did.clone(),
                vec![FrontendSourceTransfer {
                    local_instance_id: lid,
                    amount_to_send: amt,
                }],
                None,
                Some(self.wallets[w_idx].name.to_string()),
                self.standards.clone(),
                Some(false),
                Some(false),
                Some(false),
                Some(CHAOS_PW.to_string()),
                &self.wallets[w_idx].state,
            )
            .await
            {
                let dispatch_confirmed = bundle.l2_dispatch.iter().any(|d| d.status == "confirmed");
                let recv = Self::receive_bundle_with_offline_confirm(
                    bundle.bundle_data,
                    &self.standards,
                    ReceiveCommitMode::OnlineVerify,
                    &self.wallets[rec_idx].state,
                )
                .await;
                let recv_confirmed = recv.as_ref().is_ok_and(|p| {
                    p.newly_committed == Some(true)
                        && p.checkout_verdict
                            .as_ref()
                            .is_some_and(|v| v.outcome == "Confirmed")
                });
                post_backup_spend_l2_locked = dispatch_confirmed || recv_confirmed;
            }
        }

        // 3) Spawn Device B from stale backup OR SeedOnlyRecovery
        let use_seed_only = self.rng.gen_bool(1, 3);
        let dev_b_dir = self._root_dir.0.join(format!(
            "devB_{}_r{round}_{}",
            self.wallets[w_idx].name,
            if use_seed_only { "seed" } else { "stale" }
        ));
        if fs::create_dir_all(&dev_b_dir).is_err() {
            return;
        }
        let dev_b_name = format!("{}-DevB-r{round}", self.wallets[w_idx].name);

        if use_seed_only {
            let mut svc = match AppService::new(&dev_b_dir) {
                Ok(s) => s,
                Err(_) => return,
            };
            if svc
                .create_profile(
                    &dev_b_name,
                    &self.wallets[w_idx].phrase,
                    None,
                    CHAOS_PW,
                    MnemonicLanguage::English,
                    format!("devB-seed-r{round}"),
                    true,
                    ProfileCreationOrigin::SeedOnlyRecovery,
                )
                .is_err()
            {
                return;
            }
            let dev_b_state = AppState::new(svc);
            {
                let mut s = dev_b_state.lock_service().unwrap();
                let _ = dev_b_state.initialize_profile_session(&mut s, CHAOS_PW);
            }
            // Reconcile restored wallet & keep Device B under invariant monitoring
            let _ =
                reconcile_restored_wallet_l2_impl(Some(CHAOS_PW.to_string()), &dev_b_state).await;
            self.wallets[w_idx]
                .device_b_states
                .push((dev_b_name, dev_b_state, dev_b_dir));
            self.tracker.record_action(
                round,
                "backup_seed_only_recovery",
                format!(
                    "{} spawned SeedOnlyRecovery epoch=1 device",
                    self.wallets[w_idx].name
                ),
            );
            return;
        }

        let wallet_data_dir = dev_b_dir.join("wallet_data");
        let standards_dir = dev_b_dir.join("standards");
        let tmp_restore_dir = dev_b_dir.join("tmp_restore");
        let _ = fs::create_dir_all(&wallet_data_dir);
        let _ = fs::create_dir_all(&standards_dir);
        let _ = fs::create_dir_all(&tmp_restore_dir);
        let Ok(svc) = AppService::new(&wallet_data_dir) else {
            return;
        };
        let dev_b_state = AppState::new(svc);
        let phrase = self.wallets[w_idx].phrase.clone();
        let creds = BackupRestoreCredentials::Mnemonic {
            phrase: &phrase,
            passphrase: None,
            language: MnemonicLanguage::English,
        };
        let res = finalize_restored_wallet_and_reconcile_l2(
            &b_path,
            creds,
            CHAOS_PW,
            format!("devB-stale-r{round}"),
            None,
            &wallet_data_dir,
            &standards_dir,
            &tmp_restore_dir,
            &dev_b_state,
            None,
        )
        .await;

        let (outcome, _session) = res.unwrap_or_else(|e| {
            panic!(
                "SEED={}: stale backup restore for {} failed: {}",
                self.seed, self.wallets[w_idx].name, e.message
            )
        });
        // If servers reconciled L2 cleanly for an anchored voucher branch that was already locked/spent
        // post-backup, Device B MUST NOT hold that exact branch (`local_instance_id` / tip `t_id`) as `active`.
        // Sibling split branches sharing the same `voucher_id` with an unspent tip legitimately stay `active`.
        if spent_was_anchored
            && post_backup_spend_l2_locked
            && outcome.l2_reconciliation_status == "reconciled"
        {
            if let Some(ref v_id) = spent_voucher_id {
                let sums = get_voucher_summaries_impl(Some(false), &dev_b_state)
                    .expect("device B summaries");
                for s in sums {
                    if let Ok(det) =
                        get_voucher_details_impl(s.local_instance_id.clone(), &dev_b_state)
                    {
                        let same_branch = spent_local_id.as_deref()
                            == Some(s.local_instance_id.as_str())
                            || (det.voucher.voucher_id == *v_id
                                && spent_tip_tid.is_some()
                                && det.voucher.transactions.last().map(|t| t.t_id.as_str())
                                    == spent_tip_tid.as_deref());
                        if same_branch && s.status == "active" {
                            let target = (w_idx + 2) % 5;
                            let spend_res = create_transfer_bundle_impl(
                                None,
                                self.wallets[target].did.clone(),
                                vec![FrontendSourceTransfer {
                                    local_instance_id: s.local_instance_id,
                                    amount_to_send: det.current_amount,
                                }],
                                None,
                                None,
                                self.standards.clone(),
                                Some(false),
                                Some(false),
                                Some(false),
                                Some(CHAOS_PW.to_string()),
                                &dev_b_state,
                            )
                            .await;
                            assert!(
                                spend_res.is_err(),
                                "LAW 2 VIOLATION (SEED={} round={}): reconciled stale Device B allowed spending already-spent anchored voucher {v_id} (tip={:?})!",
                                self.seed,
                                round,
                                spent_tip_tid,
                            );
                        }
                    }
                }
            }
        }
        self.wallets[w_idx]
            .device_b_states
            .push((dev_b_name, dev_b_state, dev_b_dir));

        self.tracker.record_action(
            round,
            "backup_stale_restore",
            format!(
                "{} tested stale backup restore + handover lock",
                self.wallets[w_idx].name
            ),
        );
    }

    async fn action_double_spend_attack(&mut self, round: usize) {
        // Alternate between Real Double-Spend by Eve (5) and Test-Only Double-Spend by EveTest
        let is_test_ds = self.rng.gen_bool(1, 3);
        let (attacker_name, attacker_dir, attacker_did, attacker_state, std_toml, unit) =
            if is_test_ds {
                (
                    self.test_only_offender.name,
                    self.test_only_offender.profile_dir.clone(),
                    self.test_only_offender.did.clone(),
                    &self.test_only_offender.state,
                    self.freetaler_toml.clone(),
                    "Taler",
                )
            } else {
                (
                    self.wallets[5].name,
                    self.wallets[5].profile_dir.clone(),
                    self.wallets[5].did.clone(),
                    &self.wallets[5].state,
                    self.regio_toml.clone(),
                    "Taler",
                )
            };

        // Attacker mints a fresh voucher (50% offline-only, 50% online-anchored), then clones the
        // pre-spend wallet directory to simulate a second attacker device with identical active state!
        let offline_roll = self.rng.gen_bool(1, 2);
        let offline_only = is_test_ds || offline_roll;
        let data = FrontendNewVoucherData {
            nominal_value: NominalValueData {
                amount: "30.00".to_string(),
                unit: unit.to_string(),
            },
            creator: FrontendCreatorData {
                first_name: Some(attacker_name.to_string()),
                gender: Some("2".to_string()),
                geo: vec!["52.52:13.41:25".to_string()],
                ..Default::default()
            },
            validity_duration: Some("P1Y".to_string()),
            non_redeemable_test_voucher: is_test_ds,
            collateral: FrontendCollateralData {
                amount: String::new(),
                unit: String::new(),
                abbreviation: String::new(),
            },
            layer2_anchor: None,
            allow_offline_only: true,
            expected_committee: None,
            force_reprobe: false,
            explicit_offline_only: offline_only,
            required_signatures: BTreeMap::new(),
            cosigner_dids: Vec::new(),
        };

        let Ok(det) =
            create_new_voucher_impl(std_toml, data, Some(CHAOS_PW.to_string()), attacker_state)
                .await
        else {
            self.tracker
                .record_action(round, "ds_mint_err", "attacker mint failed".into());
            return;
        };

        let clone_dir = self
            ._root_dir
            .0
            .join(format!("ds_clone_{attacker_name}_r{round}"));
        if copy_wallet_dir_without_locks(&attacker_dir, &clone_dir).is_err() {
            return;
        }
        let mut clone_svc = match AppService::new(&clone_dir) {
            Ok(s) => s,
            Err(_) => {
                let _ = fs::remove_dir_all(&clone_dir);
                return;
            }
        };
        if let Ok(profiles) = clone_svc.list_profiles() {
            if let Some(p) = profiles.first() {
                if let Err(e) = clone_svc.login(
                    &p.folder_name,
                    CHAOS_PW,
                    false,
                    format!("chaos-device-{attacker_name}"),
                ) {
                    self.tracker.record_action(
                        round,
                        "double_spend_send_err",
                        format!("clone login failed: {e}"),
                    );
                    let _ = fs::remove_dir_all(&clone_dir);
                    return;
                }
            }
        }
        let clone_state = AppState::new(clone_svc);
        {
            let mut s = clone_state.lock_service().unwrap();
            let _ = clone_state.initialize_profile_session(&mut s, CHAOS_PW);
        }

        // Two honest victims (e.g. Charlie=2 and Marta=3)
        let rec_a = 2usize;
        let rec_b = 3usize;
        let rec_a_did = self.wallets[rec_a].did.clone();
        let rec_b_did = self.wallets[rec_b].did.clone();

        // Spend concurrently via tokio::join! to stress parallel L2 race AND offline double-spend!
        let lid_clone = det.local_instance_id.clone();
        let (res_a, res_b) = tokio::join!(
            create_transfer_bundle_impl(
                None,
                rec_a_did,
                vec![FrontendSourceTransfer {
                    local_instance_id: det.local_instance_id.clone(),
                    amount_to_send: "30.00".to_string(),
                }],
                None,
                Some(attacker_name.to_string()),
                self.standards.clone(),
                Some(false),
                Some(false),
                Some(false),
                Some(CHAOS_PW.to_string()),
                attacker_state,
            ),
            create_transfer_bundle_impl(
                None,
                rec_b_did,
                vec![FrontendSourceTransfer {
                    local_instance_id: lid_clone,
                    amount_to_send: "30.00".to_string(),
                }],
                None,
                Some(attacker_name.to_string()),
                self.standards.clone(),
                Some(false),
                Some(false),
                Some(false),
                Some(CHAOS_PW.to_string()),
                &clone_state,
            )
        );
        drop(clone_state);
        let _ = fs::remove_dir_all(&clone_dir);

        let (bundle_a, bundle_b) = match (res_a, res_b) {
            (Ok(a), Ok(b)) => (a, b),
            (ra, rb) => {
                let err_msg = format!(
                    "send err: a={:?} b={:?}",
                    ra.err().map(|e| e.message),
                    rb.err().map(|e| e.message)
                );
                self.tracker
                    .record_action(round, "double_spend_send_err", err_msg);
                return;
            }
        };

        let commit_mode = if det.voucher.layer2_anchor.is_some() && self.active_server_count() >= 3
        {
            ReceiveCommitMode::OnlineVerify
        } else {
            ReceiveCommitMode::ForceTrustOffline
        };

        let (recv_a, recv_b) = tokio::join!(
            receive_bundle_impl(
                None,
                bundle_a.bundle_data.clone(),
                self.standards.clone(),
                Some(CHAOS_PW.to_string()),
                false,
                Some(commit_mode),
                None,
                &self.wallets[rec_a].state,
            ),
            receive_bundle_impl(
                None,
                bundle_b.bundle_data.clone(),
                self.standards.clone(),
                Some(CHAOS_PW.to_string()),
                false,
                Some(commit_mode),
                None,
                &self.wallets[rec_b].state,
            )
        );

        let is_known_offender_err = |res: &Result<
            crate::models::ReceiveSuccessPayload,
            crate::models::FrontendError,
        >|
         -> bool {
            res.as_ref()
                .is_err_and(|e| e.message.contains("is a known offender"))
        };

        if commit_mode == ReceiveCommitMode::ForceTrustOffline {
            if is_test_ds {
                assert!(
                    recv_a.is_ok(),
                    "SEED={} r{round}: ForceTrustOffline test double-spend recv_a failed unexpectedly: {:?}",
                    self.seed,
                    recv_a.err()
                );
                assert!(
                    recv_b.is_ok(),
                    "SEED={} r{round}: ForceTrustOffline test double-spend recv_b failed unexpectedly: {:?}",
                    self.seed,
                    recv_b.err()
                );
            } else {
                assert!(
                    recv_a.is_ok() || is_known_offender_err(&recv_a),
                    "SEED={} r{round}: ForceTrustOffline double-spend recv_a failed unexpectedly: {:?}",
                    self.seed,
                    recv_a.err()
                );
                assert!(
                    recv_b.is_ok() || is_known_offender_err(&recv_b),
                    "SEED={} r{round}: ForceTrustOffline double-spend recv_b failed unexpectedly: {:?}",
                    self.seed,
                    recv_b.err()
                );
            }
        }

        let is_l2_rejected = |res: &Result<
            crate::models::ReceiveSuccessPayload,
            crate::models::FrontendError,
        >|
         -> bool {
            matches!(
                res,
                Ok(payload)
                    if payload
                        .checkout_verdict
                        .as_ref()
                        .is_some_and(|v| v.outcome.starts_with("Quarantined"))
            )
        };

        let blocked_as_known_offender =
            !is_test_ds && (is_known_offender_err(&recv_a) || is_known_offender_err(&recv_b));

        let caught_at_l2 = !is_test_ds
            && commit_mode == ReceiveCommitMode::OnlineVerify
            && det.voucher.layer2_anchor.is_some()
            && (is_l2_rejected(&recv_a) || is_l2_rejected(&recv_b));

        let fork_point_prev_hash = det
            .voucher
            .transactions
            .first()
            .expect("minted voucher has init tx")
            .t_id
            .clone();

        let rec = DoubleSpendRecord {
            round,
            voucher_id: det.voucher.voucher_id,
            fork_point_prev_hash,
            offender_did: attacker_did,
            branch_a_bundle: bundle_a.bundle_data,
            branch_b_bundle: bundle_b.bundle_data,
            recipient_a_idx: rec_a,
            recipient_b_idx: rec_b,
            is_test_voucher: is_test_ds,
            caught_at_l2,
            caught_via_sst_or_proof: blocked_as_known_offender,
        };
        if is_test_ds {
            self.tracker.test_double_spends.push(rec);
            self.tracker.record_action(
                round,
                "double_spend_test_only",
                "EveTest double-spent freetaler_v1".into(),
            );
        } else {
            self.tracker.real_double_spends.push(rec);
            self.tracker.record_action(
                round,
                "double_spend_real",
                format!(
                    "Eve double-spent (anchored={}, caught_l2={caught_at_l2}, recv_a={}, recv_b={})",
                    det.voucher.layer2_anchor.is_some(),
                    recv_a.is_ok(),
                    recv_b.is_ok()
                ),
            );
        }
    }

    fn record_unauthorized_http_rejection<T>(
        &mut self,
        meta: UnauthProbeMeta<'_>,
        res: Result<T, crate::sync_client::SyncClientError>,
    ) {
        let UnauthProbeMeta {
            round,
            actor,
            server,
            kind,
            action_key,
            allow_bad_request_or_conflict,
        } = meta;
        assert!(
            res.is_err(),
            "LAW 4 VIOLATION (SEED={}): {actor} unauthorized {kind} succeeded on server {server}!",
            self.seed
        );
        let status = res.err().and_then(|e| e.http_status()).unwrap_or_else(|| {
            panic!(
                "LAW 4 (SEED={}): expected HTTP rejection for {kind} on running server {server}, got transport/non-HTTP error",
                self.seed
            )
        });
        let valid = if allow_bad_request_or_conflict {
            matches!(status, 400 | 401 | 403 | 409)
        } else {
            matches!(status, 401 | 403)
        };
        assert!(
            valid,
            "LAW 4 (SEED={}): unexpected HTTP status {status} for unauthorized {kind} on {server}",
            self.seed
        );
        self.tracker
            .unauthorized_probes
            .push(UnauthorizedProbeRecord {
                round,
                actor: actor.into(),
                server: server.into(),
                kind,
                rejected_status: Some(status),
            });
        self.tracker.record_action(
            round,
            action_key,
            format!("{actor} {kind} on {server} rejected ({status})"),
        );
    }

    async fn action_unauthorized_probe(&mut self, round: usize) {
        // Ensure servers are running for auth boundary checks
        let client = sync_client::create_sync_probe_client();
        let probe_kind = self.rng.gen_range(4);

        match probe_kind {
            // 0: Eve (5) tries PUT on closed S1 (Alice Solo) / S2 (Bernd Circle) / S3 (Charlie Circle)
            0 => {
                let s_idx = self.rng.gen_range(3); // S1, S2, S3
                if !self.servers[s_idx].is_running() {
                    return;
                }
                let write_url = self.servers[s_idx].write_url.clone();
                let drop_pub = self.servers[s_idx].admin_pubkey.clone();
                let srv_name = self.servers[s_idx].name.clone();
                let master_seed_and_sk = {
                    let svc = self.wallets[5].state.lock_service().unwrap();
                    let ctx = crate::services::common::SyncIdentityContext::from_service(
                        &svc,
                        Some(CHAOS_PW),
                    )
                    .unwrap();
                    (ctx.master_seed, ctx.my_ed_sk)
                };
                let (master_seed, ed_sk) = master_seed_and_sk;
                let ts = sync_client::current_unix_timestamp();
                let nonce = hex::encode([0xabu8; 16]);
                let payload = b"unauthorized-probe-payload";
                let signed = if self.rng.gen_bool(1, 2) {
                    sign_member_request_stealth(
                        &ed_sk, &drop_pub, "PUT", "card", ts, &nonce, payload,
                    )
                    .unwrap()
                } else {
                    let (r_sk, _, _) =
                        humoco_market::derive_public_drop_keypair(&master_seed, &write_url)
                            .unwrap();
                    sign_member_request_direct(&r_sk, "PUT", "card", ts, &nonce, payload).unwrap()
                };
                let res =
                    sync_client::put_slot(&client, &write_url, &signed, "card", payload, None)
                        .await;
                self.record_unauthorized_http_rejection(
                    UnauthProbeMeta {
                        round,
                        actor: "Eve",
                        server: &srv_name,
                        kind: "put_slot",
                        action_key: "unauth_put_rejected",
                        allow_bad_request_or_conflict: false,
                    },
                    res,
                );
            }
            // 1: Alice (0) tries unbound ?lock_ticket on Bernd's closed S2 (where Alice is NOT trusted!)
            1 => {
                if !self.servers[1].is_running() {
                    return;
                }
                let alice_sk = {
                    let svc = self.wallets[0].state.lock_service().unwrap();
                    crate::services::common::SyncIdentityContext::from_service(&svc, Some(CHAOS_PW))
                        .unwrap()
                        .my_ed_sk
                };
                let srv_name = self.servers[1].name.clone();
                let write_url = self.servers[1].write_url.clone();
                let drop_pub = self.servers[1].admin_pubkey.clone();
                let lock_pub = human_money_core::humoco_proto::decode_hex_fixed::<32>(
                    &self.servers[1].lock_pubkey,
                )
                .unwrap();
                let auth = LockTicketAuth::Stealth {
                    wallet_ed_sk: alice_sk,
                    drop_pub_hex: drop_pub,
                };
                let aid = [0x42u8; 32];
                let q = human_money_core::humoco_proto::encode_quarter(2028, 4).unwrap();
                let res = sync_client::request_genesis_ticket(
                    &client, &write_url, lock_pub, &aid, q, auth,
                )
                .await;
                self.record_unauthorized_http_rejection(
                    UnauthProbeMeta {
                        round,
                        actor: "Alice",
                        server: &srv_name,
                        kind: "lock_ticket_unbound",
                        action_key: "unauth_ticket_rejected",
                        allow_bad_request_or_conflict: false,
                    },
                    res,
                );
            }
            // 2: Bound-root-slot 2nd-voucher abuse attempt (reusing a previously recorded bound_root_slot with a DIFFERENT anchor_id)
            2 => {
                let Some((s_idx, orig_aid, orig_q, root_slot)) =
                    self.bound_root_slots_seen.first().copied()
                else {
                    self.tracker.record_action(
                        round,
                        "unauth_bound_skip",
                        "no bound slot yet".into(),
                    );
                    return;
                };
                if !self.servers[s_idx].is_running() {
                    return;
                }
                let srv_name = self.servers[s_idx].name.clone();
                let write_url = self.servers[s_idx].write_url.clone();
                let drop_pub = self.servers[s_idx].admin_pubkey.clone();
                let lock_pub = human_money_core::humoco_proto::decode_hex_fixed::<32>(
                    &self.servers[s_idx].lock_pubkey,
                )
                .unwrap();
                let mut bogus_aid = orig_aid;
                bogus_aid[0] ^= 0xff;
                let eve_sk = {
                    let svc = self.wallets[5].state.lock_service().unwrap();
                    crate::services::common::SyncIdentityContext::from_service(&svc, Some(CHAOS_PW))
                        .unwrap()
                        .my_ed_sk
                };
                let res = sync_client::request_genesis_ticket_with_slot(
                    &client,
                    &write_url,
                    lock_pub,
                    &bogus_aid,
                    orig_q,
                    LockTicketAuth::Stealth {
                        wallet_ed_sk: eve_sk,
                        drop_pub_hex: drop_pub,
                    },
                    Some(root_slot),
                )
                .await;
                self.record_unauthorized_http_rejection(
                    UnauthProbeMeta {
                        round,
                        actor: "Eve",
                        server: &srv_name,
                        kind: "lock_ticket_bound_reuse",
                        action_key: "unauth_bound_reuse_rejected",
                        allow_bad_request_or_conflict: true,
                    },
                    res,
                );
            }
            // 3: Unauthorized ?lock_freeze propose with fake/unauthenticated signature on closed server
            _ => {
                let s_idx = 1usize; // Bernd S2
                if !self.servers[s_idx].is_running() {
                    return;
                }
                let srv_name = self.servers[s_idx].name.clone();
                let write_url = self.servers[s_idx].write_url.clone();
                let body = serde_json::json!({
                    "action": "propose",
                    "anchor_id": hex::encode([0x11u8; 32]),
                    "proposal": {
                        "anchor_id": hex::encode([0x11u8; 32]),
                        "from_revision": 1,
                        "to_revision": 2,
                        "threshold": 1,
                        "servers": [],
                        "retain_until_quarter": 8159,
                        "issued_at": 1_700_000_000u64,
                        "authority": {
                            "creator_mig_pub": hex::encode([0x22u8; 32]),
                            "cosigner_mig_pubs": []
                        },
                        "sigs": []
                    }
                });
                let res = sync_client::post_lock_freeze_action(&client, &write_url, &body).await;
                self.record_unauthorized_http_rejection(
                    UnauthProbeMeta {
                        round,
                        actor: "Eve",
                        server: &srv_name,
                        kind: "lock_freeze_unauthorized",
                        action_key: "unauth_freeze_rejected",
                        allow_bad_request_or_conflict: true,
                    },
                    res,
                );
            }
        }
    }

    async fn run_lifecycle_tick_for_wallet(
        state: &AppState,
    ) -> Result<(), crate::models::FrontendError> {
        let (session, _) =
            state.authorize_and_begin_session_secret(RequiredAccess::Unlocked, Some(CHAOS_PW))?;
        let client = sync_client::create_sync_probe_client();
        let now_secs = sync_client::current_unix_timestamp();
        let _ =
            run_lifecycle_tick_with_now(state, &session, &client, now_secs, true, Some(CHAOS_PW))
                .await?;
        Ok(())
    }

    async fn action_outage_restart_and_lifecycle(&mut self, round: usize) {
        // Flip 1 or 2 servers down/up, run intent reconciliation + lifecycle ticks
        let s_idx = self.rng.gen_range(self.servers.len());
        if self.servers[s_idx].is_running() && self.active_server_count() > 2 {
            self.servers[s_idx].stop();
            self.tracker.record_action(
                round,
                "server_stop",
                format!("stopped {}", self.servers[s_idx].name),
            );
        } else {
            let _ = self.servers[s_idx].restart().await;
            self.tracker.record_action(
                round,
                "server_restart",
                format!("restarted {}", self.servers[s_idx].name),
            );
        }

        // Run parallel reconciliation + lifecycle tick on 2 honest wallets
        let w_a = self.rng.gen_range(5);
        let w_b = (w_a + 1) % 5;
        let _ = tokio::join!(
            reconcile_due_intents_with_password(&self.wallets[w_a].state, Some(CHAOS_PW), true),
            Self::run_lifecycle_tick_for_wallet(&self.wallets[w_b].state),
        );
        self.tracker.record_action(
            round,
            "lifecycle_and_reconcile",
            format!(
                "reconcile={} + tick={}",
                self.wallets[w_a].name, self.wallets[w_b].name
            ),
        );
    }

    async fn run_rounds(&mut self, rounds: usize) {
        for round in 1..=rounds {
            // Re-seed deterministically per round so concurrent tokio::join! tie-breaks
            // in one round never cascade RNG drift into later rounds.
            self.rng =
                SplitMix64::new(self.seed ^ (round as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93));
            // Weighted random draw across all chaos categories
            let roll = self.rng.gen_range(100);
            match roll {
                0..=11 => self.action_create_unbound(round).await,
                12..=23 => self.action_create_cosigned(round).await,
                24..=47 => self.action_transfer_or_post(round).await,
                48..=57 => self.action_redeem(round).await,
                58..=65 => self.action_guarantor_claim(round).await,
                66..=74 => self.action_time_jump_lifecycle(round).await,
                75..=82 => self.action_backup_restore_split_brain(round).await,
                83..=89 => self.action_double_spend_attack(round).await,
                90..=94 => self.action_unauthorized_probe(round).await,
                _ => self.action_outage_restart_and_lifecycle(round).await,
            }

            // Periodically bring all servers back up so pending L2 intents can settle
            if round % 8 == 0 {
                self.restart_all_servers().await;
                for w in &self.wallets {
                    let _ =
                        reconcile_due_intents_with_password(&w.state, Some(CHAOS_PW), true).await;
                }
            }

            // Check round invariants (Law 1 balance sanity, Law 2 zero false KnownOffender, Law 3b test-voucher isolation)
            for w in &self.wallets {
                self.tracker
                    .assert_wallet_balances_healthy(self.seed, round, w.name, &w.state);
            }
            let wallet_iter = self
                .wallets
                .iter()
                .map(|w| (w.name, &w.state))
                .chain(
                    self.wallets
                        .iter()
                        .flat_map(|w| w.device_b_states.iter().map(|(n, s, _)| (n.as_str(), s))),
                )
                .chain(std::iter::once((
                    self.test_only_offender.name,
                    &self.test_only_offender.state,
                )));
            self.tracker
                .check_round_reputation_laws(self.seed, round, wallet_iter);
        }
    }

    async fn final_recovery_sweep(&mut self, rounds: usize) -> ChaosRunSummary {
        // 1. Ensure wall-clock is restored and ALL PHP & Rust servers are back online
        human_money_core::services::utils::set_mock_time(None);
        self.restart_all_servers().await;

        // 2. Refresh lock servers + reconcile all intents + reconcile all restored devices
        for w in self.wallets.iter().take(5) {
            refresh_lock_servers_impl(Some(CHAOS_PW.to_string()), &w.state)
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "LAW 1 VIOLATION (SEED={}): refresh_lock_servers failed on {}: {}",
                        self.seed, w.name, e.message
                    )
                });
            reconcile_due_intents_with_password(&w.state, Some(CHAOS_PW), true)
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "LAW 1 VIOLATION (SEED={}): reconcile_due_intents failed on {}: {}",
                        self.seed, w.name, e.message
                    )
                });
            Self::run_lifecycle_tick_for_wallet(&w.state)
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "LAW 1 VIOLATION (SEED={}): lifecycle tick failed on {}: {}",
                        self.seed, w.name, e.message
                    )
                });
            let _ = sync_post_channels_with_options_impl(
                None,
                Some(true),
                Some(&self.standards),
                false,
                Some(CHAOS_PW.to_string()),
                &w.state,
            )
            .await;
            if let Ok(summary) = get_post_inbox_summary_impl(Some(CHAOS_PW.to_string()), &w.state) {
                for p in summary.pending_tolerance_payments {
                    let _ = confirm_pending_post_payment_impl(
                        None,
                        p.msg_id,
                        Some(CHAOS_PW.to_string()),
                        &w.state,
                    )
                    .await;
                }
            }
            for (b_name, b_state, _) in &w.device_b_states {
                let rec = reconcile_restored_wallet_l2_impl(Some(CHAOS_PW.to_string()), b_state)
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "LAW 1 VIOLATION (SEED={}): Device B '{b_name}' reconcile failed: {}",
                            self.seed, e.message
                        )
                    });
                assert!(
                    !rec.pending_restore_l2_reconciliation,
                    "LAW 1 VIOLATION (SEED={}): Device B '{b_name}' stuck in pending_restore_l2_reconciliation after all servers recovered! ({rec:?})",
                    self.seed
                );
            }
        }

        // 3. Verify all real double-spends are caught (Law 3a) and test double-spends do NOT taint reputation (Law 3b)
        let wallet_refs: Vec<(&str, &AppState, &str)> = self
            .wallets
            .iter()
            .map(|w| (w.name, &w.state, CHAOS_PW))
            .collect();
        let wallet_dids: Vec<String> = self.wallets.iter().map(|w| w.did.clone()).collect();
        let standards = self.standards.clone();
        self.tracker
            .verify_double_spends_at_recovery(self.seed, &wallet_refs, &wallet_dids, &standards)
            .await;

        // 4. Re-check Law 1 balances & Law 2 / Law 3b across ALL wallets + Device Bs after conflict resolution
        let all_refs = self.all_wallet_refs();
        for (name, state, _) in &all_refs {
            self.tracker
                .assert_wallet_balances_healthy(self.seed, rounds + 1, name, state);
        }
        self.tracker.check_round_reputation_laws(
            self.seed,
            rounds + 1,
            all_refs.iter().map(|(n, s, _)| (*n, *s)),
        );

        // 5. Law 1 active liveness check: mint or reuse an unconflicted non-expired voucher and prove
        //    an honest wallet can still transfer & settle it cleanly when servers are healthy!
        let mut liveness_verified = false;
        for w_idx in 0..5 {
            if let Some((lid, amt, creator_did, _)) =
                self.pick_active_voucher(w_idx, Some(false), None, None)
            {
                if let Ok(det) = get_voucher_details_impl(lid.clone(), &self.wallets[w_idx].state) {
                    if !det.is_expired && det.voucher.layer2_anchor.is_some() {
                        let _ = check_voucher_l2_status_impl(
                            lid.clone(),
                            Some(CHAOS_PW.to_string()),
                            &self.wallets[w_idx].state,
                        )
                        .await;
                        let target_idx = if creator_did == self.wallets[w_idx].did {
                            (w_idx + 1) % 5
                        } else {
                            self.wallets
                                .iter()
                                .position(|w| w.did == creator_did)
                                .unwrap_or((w_idx + 1) % 5)
                        };
                        if let Ok(b) = create_transfer_bundle_impl(
                            None,
                            self.wallets[target_idx].did.clone(),
                            vec![FrontendSourceTransfer {
                                local_instance_id: lid,
                                amount_to_send: amt,
                            }],
                            None,
                            Some(self.wallets[w_idx].name.to_string()),
                            self.standards.clone(),
                            Some(false),
                            Some(false),
                            Some(false),
                            Some(CHAOS_PW.to_string()),
                            &self.wallets[w_idx].state,
                        )
                        .await
                        {
                            let recv = receive_bundle_impl(
                                None,
                                b.bundle_data,
                                self.standards.clone(),
                                Some(CHAOS_PW.to_string()),
                                false,
                                Some(ReceiveCommitMode::OnlineVerify),
                                None,
                                &self.wallets[target_idx].state,
                            )
                            .await;
                            assert!(
                                recv.is_ok(),
                                "LAW 1 VIOLATION (SEED={}): active honest liveness transfer failed after recovery: {:?}",
                                self.seed,
                                recv.err()
                            );
                            liveness_verified = true;
                            break;
                        }
                    }
                }
            }
        }
        if !liveness_verified {
            // Mint a fresh voucher + transfer as fallback active liveness verification
            let data = self.make_new_voucher_data(NewVoucherSpec {
                creator_idx: 0,
                amount: "10.00",
                unit: "Taler",
                validity: "P1Y",
                is_test: false,
                cosigner_dids: Vec::new(),
                required_signatures: BTreeMap::new(),
                explicit_offline_only: false,
            });
            let det = create_new_voucher_impl(
                self.regio_toml.clone(),
                data,
                Some(CHAOS_PW.to_string()),
                &self.wallets[0].state,
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "LAW 1 VIOLATION (SEED={}): final liveness mint failed: {}",
                    self.seed, e.message
                )
            });
            let b = create_transfer_bundle_impl(
                None,
                self.wallets[1].did.clone(),
                vec![FrontendSourceTransfer {
                    local_instance_id: det.local_instance_id,
                    amount_to_send: "10.00".to_string(),
                }],
                None,
                Some("Alice".to_string()),
                self.standards.clone(),
                Some(false),
                Some(false),
                Some(false),
                Some(CHAOS_PW.to_string()),
                &self.wallets[0].state,
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "LAW 1 VIOLATION (SEED={}): final liveness transfer failed: {}",
                    self.seed, e.message
                )
            });
            receive_bundle_impl(
                None,
                b.bundle_data,
                self.standards.clone(),
                Some(CHAOS_PW.to_string()),
                false,
                Some(ReceiveCommitMode::OnlineVerify),
                None,
                &self.wallets[1].state,
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "LAW 1 VIOLATION (SEED={}): final liveness receive failed: {}",
                    self.seed, e.message
                )
            });
        }

        self.tracker.summary(self.seed, self.swapped, rounds)
    }

    fn cleanup_device_b_dirs(&mut self) {
        for w in &mut self.wallets {
            let drained = std::mem::take(&mut w.device_b_states);
            for (_name, state, dir) in drained {
                drop(state);
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }
}

async fn execute_chaos_seed(seed: u64, rounds: usize, swapped: bool) -> ChaosRunSummary {
    let mut universe = ChaosUniverse::bootstrap(seed, swapped)
        .await
        .unwrap_or_else(|e| panic!("SEED={seed} (swapped={swapped}) bootstrap failed: {e}"));
    universe.run_rounds(rounds).await;
    let summary = universe.final_recovery_sweep(rounds).await;
    universe.cleanup_device_b_dirs();
    if std::env::var("HUMOCO_CHAOS_TRACE").ok().as_deref() == Some("1") {
        println!("[CHAOS TRACE]\n{}", universe.tracker.format_trace_tail(35));
    }
    println!(
        "[CHAOS SUMMARY] seed={} swapped={} rounds={} unauth_rejected={} real_ds={}/{} test_ds={} actions={:?}",
        summary.seed,
        summary.swapped,
        summary.rounds_completed,
        summary.unauthorized_rejected,
        summary.real_double_spends_caught,
        summary.real_double_spends_tracked,
        summary.test_double_spends_tracked,
        summary.action_counts
    );
    summary
}

fn parse_seeds_env() -> Vec<u64> {
    let raw = std::env::var("HUMOCO_CHAOS_SEEDS").unwrap_or_else(|_| "1..=8".to_string());
    let trimmed = raw.trim();
    if let Some((a, b)) = trimmed.split_once("..=") {
        let start: u64 = a.trim().parse().expect("valid start seed");
        let end: u64 = b.trim().parse().expect("valid end seed");
        return (start..=end).collect();
    }
    trimmed
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().parse().expect("valid seed number"))
        .collect()
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "Chaos E2E suite spawning live PHP and Rust humoco-sync servers; run explicitly with --ignored"]
async fn chaos_e2e_single_seed() {
    let seed: u64 = std::env::var("HUMOCO_CHAOS_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let rounds: usize = std::env::var("HUMOCO_CHAOS_ROUNDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(40);
    let summary = execute_chaos_seed(seed, rounds, false).await;
    assert_eq!(summary.rounds_completed, rounds);
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "Multi-seed Chaos E2E suite; run explicitly with --ignored --test-threads=1"]
async fn chaos_e2e_multi_seed() {
    let seeds = parse_seeds_env();
    let rounds: usize = std::env::var("HUMOCO_CHAOS_ROUNDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let mut total_real_ds = 0usize;
    let mut total_test_ds = 0usize;
    let mut total_unauth = 0usize;
    for seed in seeds {
        let swapped = seed % 2 == 0;
        let summary = execute_chaos_seed(seed, rounds, swapped).await;
        assert_eq!(summary.rounds_completed, rounds);
        assert_eq!(
            summary.real_double_spends_caught,
            summary.real_double_spends_tracked
        );
        total_real_ds += summary.real_double_spends_tracked;
        total_test_ds += summary.test_double_spends_tracked;
        total_unauth += summary.unauthorized_rejected;
    }
    if rounds >= 20 {
        assert!(
            total_real_ds > 0,
            "multi-seed suite must exercise >=1 real double-spend"
        );
        assert!(
            total_test_ds > 0,
            "multi-seed suite must exercise >=1 test double-spend"
        );
        assert!(
            total_unauth > 0,
            "multi-seed suite must exercise >=1 unauthorized server probe"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "Rust<->PHP parity Chaos E2E suite; run explicitly with --ignored --test-threads=1"]
async fn chaos_e2e_rust_php_parity() {
    let rounds: usize = std::env::var("HUMOCO_CHAOS_ROUNDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(35);
    let deterministic_keys = [
        "unauth_put_rejected",
        "unauth_ticket_rejected",
        "unauth_bound_reuse_rejected",
        "unauth_freeze_rejected",
        "double_spend_real",
        "double_spend_test_only",
        "backup_stale_restore",
        "backup_seed_only_recovery",
        "time_jump_grace",
        "time_jump_past_grace",
        "time_jump_gc",
        "server_stop",
        "server_restart",
        "lifecycle_and_reconcile",
        "transfer_post_err",
        "transfer_split_err",
        "transfer_err",
        "redeem_err",
        "guarantor_claim_err",
    ];
    let error_keys = [
        "create_unbound_err",
        "create_cosigned_err",
        "create_cosigned_sig_err",
        "ds_mint_err",
        "double_spend_send_err",
        "backup_err",
        "transfer_post_err",
        "transfer_split_err",
        "redeem_err",
        "guarantor_claim_err",
    ];
    let normal_flow_keys = [
        "create_unbound",
        "create_cosigned",
        "transfer_post",
        "transfer_split",
        "redeem",
        "guarantor_claim",
    ];

    let mut total_real_ds = 0usize;
    let mut total_test_ds = 0usize;
    let mut total_unauth = 0usize;
    for seed in [1u64, 2u64] {
        let default_sum = execute_chaos_seed(seed, rounds, false).await;
        let swapped_sum = execute_chaos_seed(seed, rounds, true).await;
        assert_eq!(default_sum.rounds_completed, rounds);
        assert_eq!(swapped_sum.rounds_completed, rounds);
        assert_eq!(
            default_sum.real_double_spends_caught,
            default_sum.real_double_spends_tracked
        );
        assert_eq!(
            swapped_sum.real_double_spends_caught,
            swapped_sum.real_double_spends_tracked
        );
        assert_eq!(
            default_sum.real_double_spends_tracked, swapped_sum.real_double_spends_tracked,
            "SEED={seed}: Rust<->PHP parity mismatch on tracked real double-spends"
        );
        assert_eq!(
            default_sum.test_double_spends_tracked, swapped_sum.test_double_spends_tracked,
            "SEED={seed}: Rust<->PHP parity mismatch on tracked test double-spends"
        );
        assert_eq!(
            default_sum.unauthorized_rejected, swapped_sum.unauthorized_rejected,
            "SEED={seed}: Rust<->PHP parity mismatch on unauthorized probe rejections"
        );
        total_real_ds += default_sum.real_double_spends_tracked;
        total_test_ds += default_sum.test_double_spends_tracked;
        total_unauth += default_sum.unauthorized_rejected;

        for key in deterministic_keys {
            let d_val = default_sum.action_counts.get(key).copied().unwrap_or(0);
            let s_val = swapped_sum.action_counts.get(key).copied().unwrap_or(0);
            assert_eq!(
                d_val, s_val,
                "SEED={seed}: Rust<->PHP parity mismatch on deterministic key '{key}' (default={d_val}, swapped={s_val})"
            );
        }
        for key in error_keys {
            let d_err = default_sum.action_counts.get(key).copied().unwrap_or(0);
            let s_err = swapped_sum.action_counts.get(key).copied().unwrap_or(0);
            assert_eq!(
                d_err, 0,
                "SEED={seed}: unexpected protocol/harness errors on default run for '{key}': {d_err}"
            );
            assert_eq!(
                s_err, 0,
                "SEED={seed}: unexpected protocol/harness errors on swapped run for '{key}': {s_err}"
            );
        }
        let d_flow: usize = normal_flow_keys
            .iter()
            .map(|k| default_sum.action_counts.get(k).copied().unwrap_or(0))
            .sum();
        let s_flow: usize = normal_flow_keys
            .iter()
            .map(|k| swapped_sum.action_counts.get(k).copied().unwrap_or(0))
            .sum();
        assert_eq!(
            d_flow, s_flow,
            "SEED={seed}: Rust<->PHP parity mismatch on total normal voucher-flow actions (default={d_flow}, swapped={s_flow})"
        );
    }
    if rounds >= 20 {
        assert!(
            total_real_ds > 0,
            "parity suite must exercise >=1 real double-spend"
        );
        assert!(
            total_test_ds > 0,
            "parity suite must exercise >=1 test double-spend"
        );
        assert!(
            total_unauth > 0,
            "parity suite must exercise >=1 unauthorized server probe"
        );
    }
}
