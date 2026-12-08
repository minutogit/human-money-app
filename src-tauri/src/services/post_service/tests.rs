use std::collections::HashMap;

use chrono::Utc;
use human_money_core::models::secure_container::{ContainerConfig, PrivacyMode};
use humoco_market::{ThreadContext, DROP_POST_MAX_BYTES};

use super::*;
use crate::models::{
    FrontendAdInput, FrontendContact, FrontendSaveMyMarketProfileRequest, FrontendSyncDescriptor,
    FrontendThreadContext, FrontendUserProfile, TransactionRecord,
};
use crate::services::fs_helpers::TempDirGuard;
use crate::services::market_service::{
    save_my_market_profile_impl, set_card_published_impl, upsert_ad_impl,
};
use crate::services::sync_engine::{probe_public_sync_impl, save_public_sync_impl};
use crate::test_support::{
    create_test_state, setup_test_app, temp_test_dir, MockSyncServer, ALICE_PHRASE, BOB_PHRASE,
};

const ADMIN_A: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const ADMIN_B: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const DROP_PUB_A: &str = ADMIN_A;
const DROP_PUB_B: &str = ADMIN_B;

struct TwoPartySyncFixture {
    alice_state: AppState,
    bob_state: AppState,
    alice_did: String,
    bob_did: String,
    #[allow(dead_code)]
    // Keeps MockSyncServer HTTP background task alive for the fixture's lifetime.
    server_a: MockSyncServer,
    #[allow(dead_code)]
    server_b: MockSyncServer,
    bob_syncs: Vec<FrontendSyncDescriptor>,
}

fn wallet_user_id(state: &AppState) -> String {
    state
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap()
}

fn make_sync_desc(
    write_url: &str,
    server: &MockSyncServer,
    drop_pub: &str,
    access_pubkey: &str,
) -> FrontendSyncDescriptor {
    FrontendSyncDescriptor {
        write_url: write_url.to_string(),
        read_url: format!("{}/{}", server.base_url, server.data_dir),
        slot_id: (!access_pubkey.is_empty()).then(|| access_pubkey.to_string()),
        drop_pub: drop_pub.to_string(),
        last_seen_at: None,
        last_error_at: None,
        fail_count: 0,
        status: "active".to_string(),
        last_probed_at: None,
        ..Default::default()
    }
}

fn save_test_contact(
    state: &AppState,
    did: &str,
    first_name: &str,
    trust_level: Option<u8>,
    syncs: Vec<FrontendSyncDescriptor>,
    password: &str,
) {
    let mut s = state.service.lock().unwrap();
    let contact = FrontendContact {
        did: did.to_string(),
        profile: FrontendUserProfile {
            first_name: Some(first_name.to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: Utc::now().to_rfc3339(),
        notes: None,
        trust_level,
        desired_hops: Some(3),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs,
        cosigner_veto_pub: None,
    };
    state.save_contact(&mut s, contact, Some(password)).unwrap();
}

fn load_freetaler_std_map() -> (String, HashMap<String, String>) {
    let standard_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
    let mut std_map = HashMap::new();
    std_map.insert(
        human_money_core::test_utils::REGULAR_TEST_STANDARD
            .0
            .immutable
            .identity
            .uuid
            .clone(),
        standard_toml.clone(),
    );
    (standard_toml, std_map)
}

fn create_freetaler_voucher(
    state: &AppState,
    creator_did: &str,
    amount: &str,
    layer2_anchor: Option<[u8; 32]>,
    password: &str,
) -> String {
    let (standard_toml, _) = load_freetaler_std_map();
    let mut s = state.service.lock().unwrap();
    let voucher = s
        .create_new_voucher(
            &standard_toml,
            human_money_core::NewVoucherData {
                creator_profile: human_money_core::models::profile::PublicProfile {
                    id: Some(creator_did.to_string()),
                    first_name: Some("Alice".to_string()),
                    ..Default::default()
                },
                nominal_value: human_money_core::models::voucher::ValueDefinition {
                    amount: amount.to_string(),
                    unit: "Taler".to_string(),
                    ..Default::default()
                },
                validity_duration: Some("P1Y".to_string()),
                non_redeemable_test_voucher: false,
                collateral: None,
                layer2_anchor,
                required_signatures: std::collections::BTreeMap::new(),
            },
            Some(password),
        )
        .unwrap();
    human_money_core::Wallet::calculate_local_instance_id(&voucher, creator_did).unwrap()
}

fn create_and_record_transfer_bundle(
    state: &AppState,
    recipient_did: &str,
    local_id: &str,
    amount: &str,
    std_map: &HashMap<String, String>,
    password: &str,
) -> (String, Vec<u8>) {
    let sender_did = wallet_user_id(state);
    let transfer_req = human_money_core::wallet::types::MultiTransferRequest {
        recipient_id: recipient_did.to_string(),
        sources: vec![human_money_core::wallet::types::SourceTransfer {
            local_instance_id: local_id.to_string(),
            amount_to_send: amount.to_string(),
        }],
        notes: Some("Post transfer test".to_string()),
        sender_profile_name: Some("Alice".to_string()),
        use_privacy_mode: Some(true),
        wot_sync_json: None,
        contact_card_json: None,
    };
    let mut s = state.service.lock().unwrap();
    let bundle_res = s
        .create_transfer_bundle(transfer_req, std_map, None, Some(password))
        .unwrap();
    let record = TransactionRecord {
        id: bundle_res.bundle_id.clone(),
        direction: "sent".to_string(),
        recipient_id: recipient_did.to_string(),
        sender_id: sender_did,
        timestamp: Utc::now().to_rfc3339(),
        summable_amounts: HashMap::new(),
        countable_items: HashMap::new(),
        involved_vouchers: vec![local_id.to_string()],
        involved_sources_details: None,
        bundle_data: Vec::new(),
        bundle_id: bundle_res.bundle_id.clone(),
        notes: None,
        sender_profile_name: Some("Alice".to_string()),
        acknowledged_at: None,
    };
    state
        .record_outgoing_transactions_with_batch(
            &mut s,
            vec![(record, bundle_res.bundle_bytes.clone())],
            Some(password),
        )
        .unwrap();
    (bundle_res.bundle_id, bundle_res.bundle_bytes)
}

async fn setup_test_sync(
    server: &MockSyncServer,
    drop_pub: &str,
    password: &str,
    state: &AppState,
) -> (String, crate::models::FrontendPublicSyncInfo) {
    let write_url = format!("{}/sync.php", server.base_url);
    let read_url = format!("{}/{}", server.base_url, server.data_dir);
    let info = probe_public_sync_impl(write_url.clone(), Some(password.to_string()), state)
        .await
        .unwrap();
    server
        .members
        .lock()
        .unwrap()
        .push(info.access_pubkey.clone());
    let saved = save_public_sync_impl(
        write_url.clone(),
        read_url,
        drop_pub.to_string(),
        None,
        true,
        Some(password.to_string()),
        state,
    )
    .await
    .unwrap();
    (write_url, saved)
}

async fn setup_two_party_sync_fixture(
    base_dir: &std::path::Path,
    password: &str,
    trust_level: Option<u8>,
    register_cross_members: bool,
) -> TwoPartySyncFixture {
    let alice_state = create_test_state(setup_test_app(
        &base_dir.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &base_dir.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);

    let server_a = MockSyncServer::start("d-alice".to_string(), ADMIN_A.to_string()).await;
    let server_b = MockSyncServer::start("d-bob".to_string(), ADMIN_B.to_string()).await;
    let (url_a, alice_drop) = setup_test_sync(&server_a, DROP_PUB_A, password, &alice_state).await;
    let (url_b, bob_drop) = setup_test_sync(&server_b, DROP_PUB_B, password, &bob_state).await;

    if register_cross_members {
        let alice_probe_b =
            probe_public_sync_impl(url_b.clone(), Some(password.to_string()), &alice_state)
                .await
                .unwrap();
        server_b
            .members
            .lock()
            .unwrap()
            .push(alice_probe_b.access_pubkey);
        let bob_probe_a =
            probe_public_sync_impl(url_a.clone(), Some(password.to_string()), &bob_state)
                .await
                .unwrap();
        server_a
            .members
            .lock()
            .unwrap()
            .push(bob_probe_a.access_pubkey);
    }

    let alice_syncs = vec![make_sync_desc(
        &url_a,
        &server_a,
        DROP_PUB_A,
        &alice_drop.access_pubkey,
    )];
    let bob_syncs = vec![make_sync_desc(
        &url_b,
        &server_b,
        DROP_PUB_B,
        &bob_drop.access_pubkey,
    )];

    save_test_contact(
        &alice_state,
        &bob_did,
        "Bob",
        trust_level,
        bob_syncs.clone(),
        password,
    );
    save_test_contact(
        &bob_state,
        &alice_did,
        "Alice",
        trust_level,
        alice_syncs.clone(),
        password,
    );

    TwoPartySyncFixture {
        alice_state,
        bob_state,
        alice_did,
        bob_did,
        server_a,
        server_b,
        bob_syncs,
    }
}

async fn publish_seller_profile(
    state: &AppState,
    name: &str,
    skills: Vec<humoco_market::Skill>,
    password: &str,
) {
    save_my_market_profile_impl(
        FrontendSaveMyMarketProfileRequest {
            profile: FrontendUserProfile {
                first_name: Some(name.to_string()),
                ..Default::default()
            },
            visibility: Default::default(),
            skills,
            max_hops: 2,
            validity_years: 2,
            allow_inquiries: true,
            published: None,
        },
        Some(password.to_string()),
        state,
    )
    .unwrap();
    set_card_published_impl(true, Some(password.to_string()), state)
        .await
        .unwrap();
}

fn create_test_offer_ad(
    state: &AppState,
    title: &str,
    text: Option<&str>,
    pricing: Option<&str>,
    password: &str,
) -> String {
    let prof = upsert_ad_impl(
        FrontendAdInput {
            id: None,
            kind: humoco_market::AdKind::Offer,
            category: Default::default(),
            title: title.to_string(),
            text: text.map(str::to_string),
            pricing: pricing.map(str::to_string),
            duration_days: 30,
            allow_inquiries: true,
            is_remote: false,
            image_webp_data_uri: None,
            event_at: None,
            event_all_day: false,
            published: Some(true),
        },
        Some(password.to_string()),
        state,
    )
    .unwrap();
    prof.ads[0].id.clone()
}

fn dummy_known_offender_proof(
    proof_id: &str,
    offender_id: &str,
    reporter_id: &str,
) -> human_money_core::models::conflict::ProofStoreEntry {
    use human_money_core::models::conflict::{ConflictRole, ProofOfDoubleSpend, ProofStoreEntry};
    ProofStoreEntry {
        proof: ProofOfDoubleSpend {
            proof_id: proof_id.to_string(),
            offender_id: offender_id.to_string(),
            fork_point_prev_hash: "00".repeat(32),
            ds_tag: "11".repeat(32),
            conflicting_transactions: Vec::new(),
            fingerprints: Vec::new(),
            relay_evidence: None,
            deletable_at: "2099-01-01T00:00:00Z".to_string(),
            reporter_id: reporter_id.to_string(),
            report_timestamp: "2026-01-01T00:00:00Z".to_string(),
            reporter_signature: "sig".to_string(),
            affected_voucher_name: None,
            voucher_standard_uuid: None,
            resolutions: None,
            non_redeemable_test_voucher: false,
        },
        local_override: false,
        local_note: None,
        conflict_role: ConflictRole::default(),
        origin: Default::default(),
    }
}

fn insert_packed_post_slot(
    state: &AppState,
    server: &MockSyncServer,
    boxes: &[humoco_market::PostBoxEntry],
    password: &str,
) {
    let (slot_key, blob) = {
        let mut s = state.service.lock().unwrap();
        let ctx =
            crate::services::common::SyncIdentityContext::from_service(&s, Some(password)).unwrap();
        let pol = state
            .get_or_load_security_policy(&mut s, Some(password))
            .unwrap();
        let desc = humoco_market::DropDescriptor {
            write_url: pol.public_syncs[0].write_url.clone(),
            read_url: pol.public_syncs[0].read_url.clone(),
            slot_id: Some(pol.public_syncs[0].access_pubkey.clone()),
            drop_pub: pol.public_syncs[0].drop_pub.clone(),
        };
        let spk = crate::services::common::DropChannelSigner::from_identity(&ctx, &desc)
            .derive_slot_pubkey()
            .unwrap();
        let packed =
            humoco_market::pack_post_slot(&ctx.master_seed, boxes, DROP_POST_MAX_BYTES).unwrap();
        (format!("{}.post", spk), packed.blob)
    };
    server.slots.lock().unwrap().insert(slot_key, blob);
}

fn build_test_anchor_manifest_and_probe_cache() -> (
    human_money_core::humoco_proto::AnchorManifest,
    [u8; 32],
    std::collections::BTreeMap<String, crate::sync_client::FrontendLockServerProbeResult>,
) {
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::humoco_proto::{
        encode_quarter, AnchorAuthority, AnchorManifest, NominatedBy,
    };

    let s1_sk = SigningKey::from_bytes(&[61u8; 32]);
    let s2_sk = SigningKey::from_bytes(&[62u8; 32]);
    let creator_mig_sk = SigningKey::from_bytes(&[63u8; 32]);
    let guar_mig_sk = SigningKey::from_bytes(&[64u8; 32]);
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 2,
        servers: vec![
            crate::sync_client::signed_server_entry_for_test(
                "https://post-lock-1.example/sync.php",
                "https://post-lock-1.example/d",
                &s1_sk,
                s1_sk.verifying_key().to_bytes(),
                NominatedBy::Creator,
            ),
            crate::sync_client::signed_server_entry_for_test(
                "https://post-lock-2.example/sync.php",
                "https://post-lock-2.example/d",
                &s2_sk,
                s2_sk.verifying_key().to_bytes(),
                NominatedBy::Cosigner(0),
            ),
        ],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub: creator_mig_sk.verifying_key().to_bytes(),
            cosigner_mig_pubs: vec![guar_mig_sk.verifying_key().to_bytes()],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: encode_quarter(2035, 4).unwrap(),
    };
    let anchor_id = manifest.rev1_anchor_id().unwrap();
    let mut cache = std::collections::BTreeMap::new();
    for (srv, sk) in manifest.servers.iter().zip([&s1_sk, &s2_sk]) {
        let admin_hex = hex::encode(srv.admin_pub);
        let lock_hex = hex::encode(srv.lock_pub);
        let msg = humoco_market::format_lock_delegate_signature_message(
            &admin_hex,
            &lock_hex,
            &srv.write_url,
            &srv.read_url,
            1_760_000_000,
        );
        let sig = hex::encode(sk.sign(msg.as_bytes()).to_bytes());
        cache.insert(
            lock_hex.clone(),
            crate::sync_client::FrontendLockServerProbeResult {
                write_url: srv.write_url.clone(),
                read_url: srv.read_url.clone(),
                drop_pub: admin_hex.clone(),
                admin_pub: admin_hex.clone(),
                lock_pub: lock_hex.clone(),
                delegation_valid: true,
                waf_probe_passed: true,
                selftest_passed: true,
                key_leak_safe: true,
                passed: true,
                latency_ms: 5,
                max_retention_quarter: manifest.retain_until_quarter,
                pow_base_bits: human_money_core::humoco_proto::crypto::DEFAULT_LOCK_POW_BASE_BITS,
                allow_pow_tickets: true,
                ticket_pow_bits: 16,
                inode_warning: false,
                used_inodes: 0,
                max_inodes: 50_000,
                probed_at_secs: 1_760_000_000,
                delegation: Some(crate::sync_client::SyncLockDelegationDto {
                    admin_pub: admin_hex,
                    lock_pub: lock_hex,
                    write_url: srv.write_url.clone(),
                    read_url: srv.read_url.clone(),
                    issued_at: 1_760_000_000,
                    sig,
                }),
                error: None,
                max_entries_per_bucket: None,
                max_entries_per_bound_bucket: None,
            },
        );
    }
    (manifest, anchor_id, cache)
}

#[tokio::test]
async fn test_dual_delivery_payment_and_receipt_idempotency_sst_v4() {
    let dir_guard = TempDirGuard(temp_test_dir("dual_delivery_test"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(2), true).await;

    let (_, std_map) = load_freetaler_std_map();
    let local_id =
        create_freetaler_voucher(&fix.alice_state, &fix.alice_did, "100", None, password);
    let (bundle_id, bundle_bytes) = create_and_record_transfer_bundle(
        &fix.alice_state,
        &fix.bob_did,
        &local_id,
        "20",
        &std_map,
        password,
    );

    // 1. Depositing twice reuses identical msg_id and box without rebuilding bundle.
    let dep1 = deposit_transfer_to_post_impl(
        bundle_id.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert_eq!(dep1.deposited_to, 2, "errors: {:?}", dep1.errors);
    assert_eq!(dep1.recipient_deposited_to, 1);
    assert!(dep1.errors.is_empty(), "errors: {:?}", dep1.errors);
    let dep2 = deposit_transfer_to_post_impl(
        bundle_id.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert_eq!(dep1.msg_id, dep2.msg_id);

    let post_state_alice = load_post_state(&fix.alice_state, Some(password)).unwrap();
    assert_eq!(post_state_alice.outbox_entries.len(), 1);
    assert_eq!(
        post_state_alice.outbox_entries[0].bundle_id.as_deref(),
        Some(bundle_id.as_str())
    );

    // 2. Bob syncs and receives payment + queues receipt.
    let bob_sync = sync_post_channels_impl(
        None,
        None,
        Some(&std_map),
        Some(password.to_string()),
        &fix.bob_state,
    )
    .await
    .unwrap();
    assert_eq!(bob_sync.imported_payments, 1);

    // 3. Re-importing same bundle offline is idempotently rejected with exact BundleAlreadyProcessed.
    let offline_import_attempt = {
        let mut s = fix.bob_state.service.lock().unwrap();
        s.receive_bundle(&bundle_bytes, &std_map, None, Some(password), false)
    };
    assert!(
        matches!(
            offline_import_attempt,
            Err(human_money_core::Error::BundleAlreadyProcessed {
                bundle_id: ref actual_id
            }) if actual_id == &bundle_id
        ),
        "Duplicate import must return BundleAlreadyProcessed, got {:?}",
        offline_import_attempt
    );

    // 4. Alice syncs receipt, persists `acknowledged_at` on sent TransactionRecord, and prunes outbox.
    let alice_sync = sync_post_channels_impl(
        None,
        None,
        None,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert_eq!(alice_sync.imported_receipts, 1);
    assert_eq!(alice_sync.pruned_boxes, 1);
    let post_state_alice_final = load_post_state(&fix.alice_state, Some(password)).unwrap();
    assert!(post_state_alice_final.outbox_entries.is_empty());

    let alice_history = fix.alice_state.get_hydrated_history().unwrap();
    let sent_record = alice_history
        .iter()
        .find(|r| r.direction == "sent" && r.bundle_id == bundle_id)
        .expect("sent TransactionRecord must exist in Alice history");
    assert!(
        sent_record.acknowledged_at.is_some(),
        "PostDeliveryReceipt must persist acknowledged_at on sent TransactionRecord"
    );
}

#[tokio::test]
async fn test_asymmetry_alice_has_sync_bob_has_none() {
    let dir_guard = TempDirGuard(temp_test_dir("asymmetry_test"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);

    // Server for Alice only; Bob has NO drop server.
    let server_a = MockSyncServer::start("d-alice".to_string(), ADMIN_A.to_string()).await;
    let (server_a_url, alice_drop) =
        setup_test_sync(&server_a, DROP_PUB_A, password, &alice_state).await;
    let alice_sync = vec![make_sync_desc(
        &server_a_url,
        &server_a,
        DROP_PUB_A,
        &alice_drop.access_pubkey,
    )];
    save_test_contact(
        &bob_state,
        &alice_did,
        "Alice",
        Some(2),
        alice_sync,
        password,
    );

    let (_, std_map) = load_freetaler_std_map();
    let local_id = create_freetaler_voucher(&alice_state, &alice_did, "50", None, password);
    let (bundle_id, _) = create_and_record_transfer_bundle(
        &alice_state,
        &bob_did,
        &local_id,
        "10",
        &std_map,
        password,
    );

    deposit_transfer_to_post_impl(bundle_id, Some(password.to_string()), &alice_state)
        .await
        .unwrap();

    let bob_sync = sync_post_channels_impl(
        None,
        None,
        Some(&std_map),
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .unwrap();
    assert_eq!(bob_sync.imported_payments, 1);
    assert_eq!(bob_sync.uploaded_to, 0, "Bob has no write drops, 0 uploads");
}

#[tokio::test]
async fn test_asymmetry_bob_has_sync_alice_has_none() {
    let dir_guard = TempDirGuard(temp_test_dir("asymmetry_bob_has_drop"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);

    // Server for Bob only; Alice registers as member without saving server in her settings.
    let server_b = MockSyncServer::start("d-bob".to_string(), ADMIN_B.to_string()).await;
    let (server_b_url, bob_drop) =
        setup_test_sync(&server_b, DROP_PUB_B, password, &bob_state).await;
    let alice_probe = probe_public_sync_impl(
        server_b_url.clone(),
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .unwrap();
    server_b
        .members
        .lock()
        .unwrap()
        .push(alice_probe.access_pubkey.clone());

    {
        let mut s = alice_state.service.lock().unwrap();
        let policy = alice_state
            .load_security_policy(&mut s, Some(password))
            .unwrap();
        assert!(policy.market_selected_syncs.is_empty());
        assert!(policy.public_syncs.is_empty());
    }

    let bob_desc = vec![make_sync_desc(
        &server_b_url,
        &server_b,
        DROP_PUB_B,
        &bob_drop.access_pubkey,
    )];
    let alice_desc = vec![make_sync_desc(
        &server_b_url,
        &server_b,
        DROP_PUB_B,
        &alice_probe.access_pubkey,
    )];
    save_test_contact(&alice_state, &bob_did, "Bob", Some(2), bob_desc, password);
    save_test_contact(
        &bob_state,
        &alice_did,
        "Alice",
        Some(2),
        alice_desc,
        password,
    );

    let (_, std_map) = load_freetaler_std_map();
    let local_id = create_freetaler_voucher(&alice_state, &alice_did, "50", None, password);
    let (bundle_id, _) = create_and_record_transfer_bundle(
        &alice_state,
        &bob_did,
        &local_id,
        "10",
        &std_map,
        password,
    );

    let deposit_res =
        deposit_transfer_to_post_impl(bundle_id, Some(password.to_string()), &alice_state)
            .await
            .unwrap();
    assert_eq!(
        deposit_res.deposited_to, 1,
        "Must upload to recipient's drop even when sender has no drops"
    );

    let bob_sync = sync_post_channels_impl(
        None,
        None,
        Some(&std_map),
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .unwrap();
    assert_eq!(bob_sync.imported_payments, 1);
}

#[tokio::test]
async fn test_multi_device_if_match_412_merge() {
    let dir_guard = TempDirGuard(temp_test_dir("multi_device_merge"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let server_a = MockSyncServer::start("d-alice".to_string(), ADMIN_A.to_string()).await;
    let (server_a_url, alice_drop) =
        setup_test_sync(&server_a, DROP_PUB_A, password, &alice_state).await;

    let master_seed = alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| id.signing_key.to_bytes())
        .unwrap();
    let dummy_slot =
        humoco_market::encode_post_slot(&master_seed, &[], DROP_POST_MAX_BYTES).unwrap();
    let slot_key = format!("{}.post", alice_drop.access_pubkey);
    let remote_etag = format!("\"{}\"", crate::sync_client::slot_content_etag(&dummy_slot));
    server_a
        .slots
        .lock()
        .unwrap()
        .insert(slot_key.clone(), dummy_slot);
    server_a.etags.lock().unwrap().insert(slot_key, remote_etag);

    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    {
        let mut s = alice_state.service.lock().unwrap();
        let mut poll = super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap();
        poll.slot_etags_by_write_url
            .insert(server_a_url, "\"etag_stale\"".to_string());
        super::save_post_poll_cache_with_service(&alice_state, &mut s, &poll, Some(password))
            .unwrap();
    }

    let session = alice_state.begin_session_op().unwrap();
    let outcome = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(
        outcome.deposited_to, 1,
        "Must successfully merge and upload on 412: {:?}",
        outcome.errors
    );
    assert!(outcome.errors.is_empty());
}

#[tokio::test]
async fn test_async_co_signing_voucher_for_signing_to_detached_signature() {
    let dir_guard = TempDirGuard(temp_test_dir("co_signing_test"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(2), true).await;

    let (_, std_map) = load_freetaler_std_map();
    let local_id =
        create_freetaler_voucher(&fix.alice_state, &fix.alice_did, "100", None, password);

    let signing_req_bytes = {
        let s = fix.alice_state.service.lock().unwrap();
        let config = ContainerConfig::TargetDid(fix.bob_did.clone(), PrivacyMode::HashedRouting);
        s.create_signing_request_bundle(&local_id, config, None, Some(password))
            .unwrap()
    };

    send_signing_request_via_post_impl(
        fix.bob_did.clone(),
        signing_req_bytes,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    let bob_sync =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync.new_sign_requests, 1);

    let bob_post = load_post_state(&fix.bob_state, Some(password)).unwrap();
    let sign_req = &bob_post.pending_sign_requests[0];
    let sig_response_bytes = {
        let mut bob_s = fix.bob_state.service.lock().unwrap();
        let req_bundle = bob_s
            .open_voucher_signing_request(&sign_req.container_bytes, None)
            .unwrap();
        let config = ContainerConfig::TargetDid(fix.alice_did.clone(), PrivacyMode::HashedRouting);
        bob_s
            .create_detached_signature_response_bundle(
                &req_bundle.voucher,
                "guarantor",
                None,
                None,
                config,
                Some(password),
            )
            .unwrap()
    };

    let bob_notices_before = load_app_notices_for_test(&fix.bob_state, password);
    assert!(
        bob_notices_before
            .iter()
            .any(|n| n.kind == "trust" && !n.read),
        "test prerequisite: incoming sign request creates an unread trust notice"
    );

    reply_detached_signature_via_post_impl(
        Some(sign_req.msg_id.clone()),
        fix.alice_did.clone(),
        sig_response_bytes,
        Some(password.to_string()),
        &fix.bob_state,
    )
    .await
    .unwrap();

    let bob_notices_after = load_app_notices_for_test(&fix.bob_state, password);
    assert!(
        bob_notices_after
            .iter()
            .filter(|n| n.kind == "trust")
            .all(|n| n.read),
        "fulfilling the pending sign request must reconcile its unread trust notice to read"
    );

    let alice_sync = sync_post_channels_impl(
        None,
        None,
        Some(&std_map),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert_eq!(alice_sync.imported_signatures, 1);

    let updated_voucher = {
        let s = fix.alice_state.service.lock().unwrap();
        s.with_wallet(|w| w.voucher_store.vouchers.get(&local_id).unwrap().clone())
            .unwrap()
    };
    assert!(updated_voucher
        .voucher
        .signatures
        .iter()
        .any(|s| s.role == "guarantor"));
}

#[tokio::test]
async fn test_async_wot_handshake_auto_accept_and_mutual_sync() {
    let dir_guard = TempDirGuard(temp_test_dir("wot_handshake_test"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(1), true).await;

    send_wot_handshake_via_post_impl(
        fix.bob_did.clone(),
        1,
        true,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    let bob_sync =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync.new_wot_handshakes, 0);
    assert_eq!(bob_sync.imported_wot_lists, 1);
    {
        let mut s_bob = fix.bob_state.service.lock().unwrap();
        let reg = fix
            .bob_state
            .get_or_load_wot_register(&mut s_bob, Some(password))
            .unwrap();
        assert!(
            reg.raw_list_store.contains_key(&fix.alice_did)
                || reg
                    .raw_list_store
                    .contains_key(&crate::state::canonicalize_did(&fix.alice_did).unwrap())
        );
    }

    let alice_sync = sync_post_channels_impl(
        None,
        None,
        None,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert_eq!(alice_sync.new_wot_handshakes, 0);
    assert_eq!(alice_sync.imported_wot_lists, 1);
    {
        let mut s_alice = fix.alice_state.service.lock().unwrap();
        let reg = fix
            .alice_state
            .get_or_load_wot_register(&mut s_alice, Some(password))
            .unwrap();
        assert!(
            reg.raw_list_store.contains_key(&fix.bob_did)
                || reg
                    .raw_list_store
                    .contains_key(&crate::state::canonicalize_did(&fix.bob_did).unwrap())
        );
    }
}

#[tokio::test]
async fn test_async_messaging_cycle_dedup_mark_read_and_dismiss() {
    let dir_guard = TempDirGuard(temp_test_dir("async_messaging_cycle_test"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(1), true).await;

    publish_seller_profile(
        &fix.bob_state,
        "Bob",
        vec![humoco_market::Skill {
            title: "Honey".to_string(),
            text: None,
            pricing: None,
            is_remote: false,
        }],
        password,
    )
    .await;
    let ad_id = create_test_offer_ad(
        &fix.bob_state,
        "Forest Honey",
        Some("500g Jar"),
        Some("10 Minuto"),
        password,
    );

    let started = start_message_thread_via_post_impl(
        fix.bob_did.clone(),
        FrontendThreadContext::Ad {
            ad_id: ad_id.clone(),
            ad_title: "Forest Honey".to_string(),
        },
        "Do you have 2 jars available?".to_string(),
        fix.bob_syncs.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    let bob_sync_1 =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync_1.new_message_threads, 1);
    let bob_post_1 = load_post_state(&fix.bob_state, Some(password)).unwrap();
    let bob_thread = &bob_post_1.message_threads[0];
    assert!(bob_thread.unread);
    assert_eq!(bob_thread.messages.len(), 1);
    let notices = crate::services::market_service::get_app_notices_impl(
        Some(password.to_string()),
        &fix.bob_state,
    )
    .unwrap()
    .notices;
    assert!(notices
        .iter()
        .any(|n| n.kind == "message" && n.thread_id.as_deref() == Some(&bob_thread.thread_id)));

    let rep_res = send_thread_reply_via_post_impl(
        bob_thread.thread_id.clone(),
        "Yes, 2 jars reserved!".to_string(),
        Some(password.to_string()),
        &fix.bob_state,
    )
    .await
    .unwrap();
    assert_eq!(rep_res.messages.len(), 2);

    let alice_sync = sync_post_channels_impl(
        None,
        None,
        None,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert_eq!(alice_sync.new_thread_messages, 1);
    assert!(
        alice_sync.errors.is_empty(),
        "errors: {:?}",
        alice_sync.errors
    );

    let alice_post = load_post_state(&fix.alice_state, Some(password)).unwrap();
    assert_eq!(alice_post.message_threads[0].messages.len(), 2);
    assert!(alice_post.message_threads[0].unread);

    mark_message_thread_read_impl(
        started.thread_id.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .unwrap();
    assert!(
        !load_post_state(&fix.alice_state, Some(password))
            .unwrap()
            .message_threads[0]
            .unread
    );

    // Second start on same (counterparty, Ad { ad_id }) must deduplicate into existing thread!
    let dedup_follow_up = start_message_thread_via_post_impl(
        fix.bob_did.clone(),
        FrontendThreadContext::Ad {
            ad_id,
            ad_title: "Forest Honey".to_string(),
        },
        "Can I pick them up at 5pm?".to_string(),
        fix.bob_syncs.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert_eq!(dedup_follow_up.thread_id, started.thread_id);
    assert_eq!(dedup_follow_up.messages.len(), 3);
    assert_eq!(
        load_post_state(&fix.alice_state, Some(password))
            .unwrap()
            .message_threads
            .len(),
        1
    );

    let bob_sync_2 =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync_2.new_thread_messages, 1);
    assert_eq!(
        load_post_state(&fix.bob_state, Some(password))
            .unwrap()
            .message_threads[0]
            .messages
            .len(),
        3
    );

    dismiss_message_thread_impl(
        started.thread_id,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .unwrap();
    assert!(load_post_state(&fix.alice_state, Some(password))
        .unwrap()
        .message_threads
        .is_empty());
}

#[tokio::test]
async fn test_direct_message_contact_policy_without_published_market_card() {
    let dir_guard = TempDirGuard(temp_test_dir("direct_contact_no_card_test"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(1), true).await;

    // Bob intentionally has NO published marketplace profile!
    // Invariant 1: Alice (in Bob's contacts) can still start a Direct thread and dedup on second send.
    let direct_1 = start_message_thread_via_post_impl(
        fix.bob_did.clone(),
        FrontendThreadContext::Direct,
        "Hello Bob directly without market card!".to_string(),
        fix.bob_syncs.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    let bob_sync =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync.new_message_threads, 1);
    let bob_ps = load_post_state(&fix.bob_state, Some(password)).unwrap();
    assert_eq!(bob_ps.message_threads.len(), 1);
    assert_eq!(
        bob_ps.message_threads[0].context,
        FrontendThreadContext::Direct
    );

    let direct_2 = start_message_thread_via_post_impl(
        fix.bob_did.clone(),
        FrontendThreadContext::Direct,
        "Second direct ping stays in same thread!".to_string(),
        fix.bob_syncs.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert_eq!(direct_2.thread_id, direct_1.thread_id);
    assert_eq!(direct_2.messages.len(), 2);

    // Invariant 2: Stranger (is_contact = false) with unpublished card must be rejected by receive policy.
    let session_bob = fix.bob_state.begin_session_op().unwrap();
    let rejected = super::check_message_thread_context(
        &fix.bob_state,
        &session_bob,
        &humoco_market::ThreadContext::Direct,
        false,
        crate::sync_client::current_unix_timestamp(),
        Some(password),
    );
    assert_eq!(rejected, None);
}

#[tokio::test]
async fn test_deposit_transfer_to_post_persists_outbox_when_sync_server_unreachable_and_sync_survives_outage(
) {
    let dir_guard = TempDirGuard(temp_test_dir("post_sync_outage_test"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);

    let closed_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);
    let dead_write_url = format!("http://127.0.0.1:{}/sync.php", closed_port);
    let dead_read_url = format!("http://127.0.0.1:{}/data", closed_port);

    save_test_contact(
        &alice_state,
        &bob_did,
        "Bob",
        Some(2),
        vec![FrontendSyncDescriptor {
            write_url: dead_write_url.clone(),
            read_url: dead_read_url.clone(),
            slot_id: Some(ADMIN_B.to_string()),
            drop_pub: DROP_PUB_B.to_string(),
            status: "active".to_string(),
            ..Default::default()
        }],
        password,
    );
    {
        let mut s_bob = bob_state.service.lock().unwrap();
        bob_state
            .mutate_security_policy(&mut s_bob, Some(password), |policy| {
                policy.public_syncs.push(crate::settings::StoredPublicSync {
                    write_url: dead_write_url,
                    read_url: dead_read_url,
                    drop_pub: DROP_PUB_B.to_string(),
                    access_pubkey: ADMIN_B.to_string(),
                    enabled: true,
                    authorized_channels: vec!["post".to_string()],
                    ..Default::default()
                });
            })
            .unwrap();
    }

    let (_, std_map) = load_freetaler_std_map();
    {
        let mut s_alice = alice_state.service.lock().unwrap();
        alice_state
            .save_ui_preferences(
                &mut s_alice,
                crate::settings::UiPreferences::default(),
                Some(password),
            )
            .unwrap();
        alice_state
            .save_internal_lifecycle(
                &mut s_alice,
                crate::settings::InternalLifecycleState::default(),
                Some(password),
            )
            .unwrap();
    }
    let local_id = create_freetaler_voucher(&alice_state, &alice_did, "100", None, password);

    let bundle_res = crate::services::transfer_service::create_transfer_bundle_impl(
        None,
        bob_did,
        vec![crate::models::FrontendSourceTransfer {
            local_instance_id: local_id,
            amount_to_send: "25".to_string(),
        }],
        Some("Sync outage test".to_string()),
        Some("Alice".to_string()),
        std_map.clone(),
        Some(false),
        Some(false),
        None,
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .expect("L1 transfer creation must succeed even when Sync and L2 are down");

    let dep = deposit_transfer_to_post_impl(
        bundle_res.bundle_id.clone(),
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .expect("deposit_transfer_to_post_impl must degrade gracefully");
    assert_eq!(dep.deposited_to, 0);
    assert_eq!(dep.recipient_deposited_to, 0);
    assert!(!dep.errors.is_empty());

    let persisted = load_post_state(&alice_state, Some(password)).unwrap();
    assert_eq!(persisted.outbox_entries.len(), 1);
    assert_eq!(
        persisted.outbox_entries[0].bundle_id.as_deref(),
        Some(bundle_res.bundle_id.as_str())
    );

    let bob_sync = sync_post_channels_impl(
        None,
        None,
        Some(&std_map),
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .expect("sync_post_channels_impl must not crash on dead sync server");
    assert_eq!(bob_sync.imported_payments, 0);
    assert!(!bob_sync.errors.is_empty());

    crate::services::transfer_service::receive_bundle_impl(
        None,
        bundle_res.bundle_data,
        std_map,
        Some(password.to_string()),
        false,
        Some(crate::models::ReceiveCommitMode::ForceTrustOffline),
        None,
        &bob_state,
    )
    .await
    .expect("Manual offline receive_bundle_impl must succeed while sync is down");
}

#[tokio::test]
async fn test_unreachable_recipient_returns_error_and_locked_dispatch_defers_msg_id() {
    let dir_guard = TempDirGuard(temp_test_dir(
        "post_recipient_unreachable_and_locked_dispatch",
    ));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, password);
    let (bob_did, my_identity) = bob_svc
        .with_wallet_and_identity(|w, id| (w.get_user_id().to_string(), id.clone()))
        .unwrap();

    let server = MockSyncServer::start(DROP_PUB_A.to_string(), ADMIN_A.to_string()).await;
    let (write_url, saved) = setup_test_sync(&server, DROP_PUB_A, password, &alice_state).await;
    assert!(write_url.ends_with("/sync.php"));
    assert!(!saved.access_pubkey.is_empty());

    let msg_err = start_message_thread_via_post_impl(
        bob_did.clone(),
        FrontendThreadContext::Direct,
        "Hallo Bob".to_string(),
        vec![],
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .expect_err("Starting message thread with zero reachable recipient syncs must return Err");
    assert_eq!(msg_err.code, "error.post.recipientUnreachable");

    let locked_dir = dir_guard.0.join("locked");
    std::fs::create_dir_all(&locked_dir).unwrap();
    let locked_state =
        create_test_state(human_money_core::app_service::AppService::new(&locked_dir).unwrap());
    let my_ed_sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
    let envelope = PostEnvelope::new(
        "msg-locked-retry-1",
        &bob_did,
        1_760_000_000,
        vec![],
        vec![1, 2, 3],
    );
    let tag16 = [0u8; 16];
    let locked_session = crate::session::SessionToken {
        generation: locked_state.current_session_generation(),
        owner_did: String::new(),
    };
    let ctx = super::handlers::PostEnvelopeContext {
        state: &locked_state,
        session: &locked_session,
        app: None,
        extra_standards: None,
        password: None,
        my_identity: &my_identity,
        my_ed_sk: &my_ed_sk,
        own_reply_syncs: &[],
        sender_did: &bob_did,
        envelope: &envelope,
        tag16: &tag16,
        decrypted_bytes: &[],
        now_secs: 1_760_000_000,
    };
    let mut post_state = StoredPostState::default();
    let mut baseline = post_state.clone();
    let mut stats = super::handlers::PostDispatchStats::default();
    let outcome = super::handlers::dispatch_post_payload(
        &ctx,
        &PayloadType::DetachedSignature,
        &mut post_state,
        &mut baseline,
        &mut stats,
    )
    .await;
    assert_eq!(outcome, super::handlers::PostDispatchOutcome::RetryLater);
    assert!(!stats.errors.is_empty());
}

#[test]
fn test_merge_and_save_post_state_preserves_concurrent_outbox() {
    let dir_guard = TempDirGuard(temp_test_dir("post_concurrency_merge"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_pk = human_money_core::crypto::generate_ed25519_keypair_for_tests(None).0;
    let bob_did = human_money_core::crypto::create_user_id(&bob_pk).unwrap();

    let now_ts = chrono::Utc::now().timestamp().max(0) as u64;
    let baseline = load_post_state(&alice_state, Some(password)).unwrap();
    let mut stale_poll_state = baseline.clone();
    stale_poll_state
        .processed_msg_ids
        .insert("polled-msg-1".to_string(), now_ts);

    {
        let mut concurrent_state = load_post_state(&alice_state, Some(password)).unwrap();
        concurrent_state
            .processed_msg_ids
            .insert("concurrent-outbox-1".to_string(), now_ts);
        concurrent_state
            .outbox_entries
            .push(crate::state::PostOutboxEntry {
                msg_id: "concurrent-outbox-1".to_string(),
                recipient_did: bob_did,
                tag16_hex: "09090909090909090909090909090909".to_string(),
                bundle_id: None,
                message_class: crate::state::OutboxMessageClass::Control,
                entry: humoco_market::PostBoxEntry {
                    msg_nonce: [8u8; 24],
                    tag16: [9u8; 16],
                    ciphertext: vec![1, 2, 3, 4],
                },
                created_at: 1_760_000_000,
                deposited_server_count: 0,
            });
        save_post_state(&alice_state, &concurrent_state, Some(password)).unwrap();
    }

    let session = alice_state.begin_session_op().unwrap();
    merge_and_save_post_state(
        &alice_state,
        &session,
        &baseline,
        &mut stale_poll_state,
        Some(password),
    )
    .unwrap();
    let merged = load_post_state(&alice_state, Some(password)).unwrap();
    assert!(merged.processed_msg_ids.contains_key("concurrent-outbox-1"));
    assert!(merged.processed_msg_ids.contains_key("polled-msg-1"));
    assert_eq!(merged.outbox_entries.len(), 1);
    assert_eq!(merged.outbox_entries[0].msg_id, "concurrent-outbox-1");
}

#[tokio::test]
async fn test_sync_post_channels_auto_imports_incoming_payment() {
    let dir_guard = TempDirGuard(temp_test_dir("post_auto_import_payment"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(2), true).await;

    let (_, std_map) = load_freetaler_std_map();
    let local_id = create_freetaler_voucher(&fix.alice_state, &fix.alice_did, "50", None, password);

    let bundle_res = crate::services::transfer_service::create_transfer_bundle_impl(
        None,
        fix.bob_did.clone(),
        vec![crate::models::FrontendSourceTransfer {
            local_instance_id: local_id,
            amount_to_send: "20".to_string(),
        }],
        Some("Ladeneinkauf".to_string()),
        Some("Alice".to_string()),
        std_map.clone(),
        Some(false),
        Some(false),
        None,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    let dep_res = deposit_transfer_to_post_impl(
        bundle_res.bundle_id,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    assert!(
        dep_res.recipient_deposited_to >= 1 || dep_res.deposited_to >= 1,
        "Deposit failed: {:?}",
        dep_res
    );

    let bob_sync = sync_post_channels_impl(
        None,
        None,
        Some(&std_map),
        Some(password.to_string()),
        &fix.bob_state,
    )
    .await
    .unwrap();
    assert_eq!(bob_sync.imported_payments, 1, "bob_sync: {:?}", bob_sync);

    let s_bob = fix.bob_state.service.lock().unwrap();
    let bob_vouchers = s_bob
        .with_wallet_and_identity(|w, id| w.list_vouchers(Some(id), None, None, None))
        .unwrap();
    assert_eq!(bob_vouchers.len(), 1);
}

#[tokio::test]
async fn test_reply_detached_signature_via_post_requires_full_access() {
    let dir_guard = TempDirGuard(temp_test_dir("post_detached_sig_full_only"));
    let pw = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        pw,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        pw,
    ));
    let alice_did = wallet_user_id(&alice_state);

    {
        let mut s = bob_state.service.lock().unwrap();
        let folder = s.list_profiles().unwrap()[0].folder_name.clone();
        s.enable_secondary_auth(pw, "123456", human_money_core::SecondaryScope::DailyPay)
            .unwrap();
        s.logout();
        let mode = s
            .login_with_secondary(&folder, "123456", false, "device-drops-test".into())
            .unwrap();
        assert_eq!(mode, human_money_core::AccessMode::DailyPay);
    }

    let err_daily = reply_detached_signature_via_post_impl(
        None,
        alice_did,
        b"dummy-sig-bytes".to_vec(),
        Some("123456".to_string()),
        &bob_state,
    )
    .await
    .unwrap_err();
    assert_eq!(err_daily.code, "error.auth.insufficientAccessMode");
}

#[tokio::test]
async fn test_outbox_windowed_packing_defers_overflow_past_max_bytes_and_drains_next_flush() {
    let dir_guard = TempDirGuard(temp_test_dir("post_outbox_windowed_drain"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, password);
    let (bob_did, bob_pk) = bob_svc
        .with_wallet_and_identity(|w, id| (w.get_user_id().to_string(), id.public_key))
        .unwrap();

    let server = MockSyncServer::start("d-alice".to_string(), ADMIN_A.to_string()).await;
    let (write_url, saved) = setup_test_sync(&server, DROP_PUB_A, password, &alice_state).await;
    assert!(write_url.ends_with("/sync.php") && !saved.access_pubkey.is_empty());

    let signing_ctx = load_post_signing_context(&alice_state, Some(password)).unwrap();
    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();

    for (msg_id, fill, ts) in [
        ("msg-large-1", vec![1u8; 40_000], 1_700_000_010u64),
        ("msg-large-2", vec![2u8; 40_000], 1_700_000_020u64),
        ("msg-small-3", vec![3u8; 120], 1_700_000_030u64),
    ] {
        enqueue_post_envelope(
            &mut post_state,
            &signing_ctx.identity.user_id,
            &signing_ctx.sync_ctx.my_ed_sk,
            &bob_did,
            &bob_pk,
            msg_id.to_string(),
            None,
            crate::state::OutboxMessageClass::Control,
            &signing_ctx.own_reply_syncs,
            fill,
            ts,
        )
        .unwrap();
    }

    let tag1 = post_state.outbox_entries[0].entry.tag16;
    let tag2 = post_state.outbox_entries[1].entry.tag16;
    let tag3 = post_state.outbox_entries[2].entry.tag16;
    let session = alice_state.begin_session_op().unwrap();

    let outcome1 = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(outcome1.deposited_to, 1, "errors: {:?}", outcome1.errors);
    assert!(outcome1.errors.is_empty());
    assert_eq!(outcome1.deferred_count, 1);
    assert!(outcome1.uploaded_counts_by_tag.contains_key(&tag1));
    assert!(outcome1.uploaded_counts_by_tag.contains_key(&tag3));
    assert!(outcome1.deferred_tags.contains(&tag2));
    {
        let slots = server.slots.lock().unwrap();
        let stored_blob = slots.values().next().expect("slot uploaded");
        assert!(stored_blob.len() <= DROP_POST_MAX_BYTES);
        let tags: std::collections::HashSet<[u8; 16]> =
            humoco_market::decode_post_slot(stored_blob)
                .unwrap()
                .into_iter()
                .map(|e| e.tag16)
                .collect();
        assert!(tags.contains(&tag1) && tags.contains(&tag3) && !tags.contains(&tag2));
    }

    post_state
        .outbox_entries
        .retain(|e| e.msg_id != "msg-large-1");
    let outcome2 = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(outcome2.deposited_to, 1, "errors: {:?}", outcome2.errors);
    assert!(outcome2.errors.is_empty());
    assert_eq!(outcome2.deferred_count, 0);
    assert!(outcome2.uploaded_counts_by_tag.contains_key(&tag2));
    assert!(outcome2.uploaded_counts_by_tag.contains_key(&tag3));
    let slots = server.slots.lock().unwrap();
    let stored_blob = slots.values().next().expect("slot uploaded");
    assert!(stored_blob.len() <= DROP_POST_MAX_BYTES);
    let tags2: std::collections::HashSet<[u8; 16]> = humoco_market::decode_post_slot(stored_blob)
        .unwrap()
        .into_iter()
        .map(|e| e.tag16)
        .collect();
    assert!(tags2.contains(&tag2) && tags2.contains(&tag3));
}

#[tokio::test]
async fn test_sync_post_channels_respects_wifi_only_skip() {
    let dir_guard = TempDirGuard(temp_test_dir("sync_post_wifi_only_skip"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));

    {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .mutate_ui_preferences(&mut s, Some(password), |prefs| {
                prefs.market_poll_wifi_only = true;
            })
            .unwrap();
    }

    let metered_res = sync_post_channels_impl(
        None,
        Some(false),
        None,
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .unwrap();
    assert!(metered_res.skipped_wifi_only);
    assert_eq!(metered_res.polled_syncs, 0);
    assert!(metered_res.errors.is_empty());

    let manual_res =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &alice_state)
            .await
            .unwrap();
    assert!(!manual_res.skipped_wifi_only);
}

#[tokio::test]
async fn test_h5_outbox_holds_back_value_transfers_under_fork_lock_and_known_offender() {
    let dir_guard = TempDirGuard(temp_test_dir("post_h5_outflow_preflight"));
    let password = "StrongTestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, password);
    let bob_id = bob_svc
        .with_wallet_and_identity(|_, id| id.clone())
        .unwrap();

    let server = MockSyncServer::start("d-alice".to_string(), ADMIN_A.to_string()).await;
    let (write_url, saved) = setup_test_sync(&server, DROP_PUB_A, password, &alice_state).await;
    assert!(write_url.ends_with("/sync.php") && !saved.access_pubkey.is_empty());

    let signing_ctx = load_post_signing_context(&alice_state, Some(password)).unwrap();
    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    for (msg_id, bundle_id, class, fill, ts) in [
        (
            "msg-ctrl-1",
            None,
            crate::state::OutboxMessageClass::Control,
            0xAA,
            1_700_000_010u64,
        ),
        (
            "msg-value-1",
            Some("bundle-h5-1".to_string()),
            crate::state::OutboxMessageClass::ValueTransfer,
            0xBB,
            1_700_000_020u64,
        ),
    ] {
        enqueue_post_envelope(
            &mut post_state,
            &signing_ctx.identity.user_id,
            &signing_ctx.sync_ctx.my_ed_sk,
            &bob_id.user_id,
            &bob_id.public_key,
            msg_id.to_string(),
            bundle_id,
            class,
            &signing_ctx.own_reply_syncs,
            vec![fill; 64],
            ts,
        )
        .unwrap();
    }
    save_post_state(&alice_state, &post_state, Some(password)).unwrap();

    {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .mutate_internal_lifecycle(&mut s, Some(password), |lc| {
                lc.pending_restore_l2_reconciliation = true
            })
            .unwrap();
    }
    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    let session = alice_state.begin_session_op().unwrap();
    let ctrl_tag = post_state
        .outbox_entries
        .iter()
        .find(|e| e.msg_id == "msg-ctrl-1")
        .unwrap()
        .entry
        .tag16;
    let value_tag = post_state
        .outbox_entries
        .iter()
        .find(|e| e.msg_id == "msg-value-1")
        .unwrap()
        .entry
        .tag16;

    let outcome1 = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert!(outcome1.uploaded_counts_by_tag.contains_key(&ctrl_tag));
    assert!(!outcome1.uploaded_counts_by_tag.contains_key(&value_tag));

    post_state
        .outbox_entries
        .retain(|e| e.msg_id != "msg-ctrl-1");
    save_post_state(&alice_state, &post_state, Some(password)).unwrap();
    {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .mutate_internal_lifecycle(&mut s, Some(password), |lc| {
                lc.pending_restore_l2_reconciliation = false
            })
            .unwrap();
        let (wallet, _) = s.get_unlocked_mut_for_test();
        wallet.proof_store.proofs.insert(
            "proof-h5-1".to_string(),
            dummy_known_offender_proof(
                "proof-h5-1",
                &bob_id.user_id,
                &signing_ctx.identity.user_id,
            ),
        );
        assert!(
            matches!(
                wallet.assert_not_known_offender(&bob_id.user_id),
                Err(human_money_core::Error::KnownOffenderTransactionBlocked {
                    ref id,
                    ref proof_id,
                }) if id == &bob_id.user_id && proof_id == "proof-h5-1"
            ),
            "Bob must be blocked as KnownOffender with proof-h5-1"
        );
    }

    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &bob_id.user_id,
        &bob_id.public_key,
        "msg-ctrl-2".to_string(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        vec![0xCC; 64],
        1_700_000_030,
    )
    .unwrap();
    let ctrl2_tag = post_state
        .outbox_entries
        .iter()
        .find(|e| e.msg_id == "msg-ctrl-2")
        .unwrap()
        .entry
        .tag16;

    let outcome2 = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert!(outcome2.uploaded_counts_by_tag.contains_key(&ctrl2_tag));
    assert!(!outcome2.uploaded_counts_by_tag.contains_key(&value_tag));
    assert!(post_state
        .outbox_entries
        .iter()
        .any(|e| e.msg_id == "msg-value-1"));
}

#[tokio::test]
async fn h8_post_tolerance_zone_parks_confirms_and_dismisses() {
    let dir_guard = TempDirGuard(temp_test_dir("h8_post_tolerance_zone"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(2), true).await;

    // Put Bob into recovery epoch 1 started 30m in future so Alice's transfer hits soft tolerance zone.
    {
        struct ResetMockTime;
        impl Drop for ResetMockTime {
            fn drop(&mut self) {
                human_money_core::services::utils::set_mock_time(None);
            }
        }
        let _reset = ResetMockTime;
        human_money_core::services::utils::set_mock_time(Some(
            (Utc::now() + chrono::Duration::minutes(30))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        ));
        fix.bob_state
            .service
            .lock()
            .unwrap()
            .reconcile_rollback_with_diagnostics(&[], None, Some(password))
            .unwrap();
    }

    let (_, std_map) = load_freetaler_std_map();
    let lid1 = create_freetaler_voucher(&fix.alice_state, &fix.alice_did, "40", None, password);
    let lid2 = create_freetaler_voucher(&fix.alice_state, &fix.alice_did, "25", None, password);

    for (lid, amt) in [(lid1, "10"), (lid2, "15")] {
        let res = crate::services::transfer_service::create_transfer_bundle_impl(
            None,
            fix.bob_did.clone(),
            vec![crate::models::FrontendSourceTransfer {
                local_instance_id: lid,
                amount_to_send: amt.to_string(),
            }],
            None,
            Some("Alice".to_string()),
            std_map.clone(),
            Some(false),
            Some(false),
            Some(true),
            Some(password.to_string()),
            &fix.alice_state,
        )
        .await
        .unwrap();
        let deposit = res
            .post_deposit
            .expect("transfer bundle must report post_deposit");
        assert_eq!(deposit.deposited_to, 2, "errors: {:?}", deposit.errors);
        assert_eq!(deposit.recipient_deposited_to, 1);
        assert!(deposit.errors.is_empty(), "errors: {:?}", deposit.errors);
    }

    let sync1 =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(sync1.new_tolerance_payments, 2);
    assert_eq!(sync1.imported_payments, 0);
    let post_after_sync1 = load_post_state(&fix.bob_state, Some(password)).unwrap();
    assert_eq!(post_after_sync1.pending_tolerance_payments.len(), 2);
    assert!(
        post_after_sync1.outbox_entries.is_empty(),
        "H8: ACK must NOT be queued until user confirms parked tolerance payment"
    );

    let sync2 =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(sync2.new_tolerance_payments, 0);

    let summary = get_post_inbox_summary_impl(Some(password.to_string()), &fix.bob_state).unwrap();
    assert_eq!(summary.pending_tolerance_payments.len(), 2);
    assert_eq!(summary.pending_tolerance_payments[0].zone, "soft");

    let confirm_id = summary.pending_tolerance_payments[0].msg_id.clone();
    let dismiss_id = summary.pending_tolerance_payments[1].msg_id.clone();

    let payload = confirm_pending_post_payment_impl(
        None,
        confirm_id,
        Some(password.to_string()),
        &fix.bob_state,
    )
    .await
    .unwrap();
    assert_eq!(payload.newly_committed, Some(true));
    let post_after_confirm = load_post_state(&fix.bob_state, Some(password)).unwrap();
    assert_eq!(post_after_confirm.pending_tolerance_payments.len(), 1);
    assert_eq!(post_after_confirm.outbox_entries.len(), 1);

    dismiss_pending_post_item_impl(
        "tolerance_payment".to_string(),
        dismiss_id,
        Some(password.to_string()),
        &fix.bob_state,
    )
    .unwrap();
    assert!(load_post_state(&fix.bob_state, Some(password))
        .unwrap()
        .pending_tolerance_payments
        .is_empty());
}

#[test]
fn test_h4_queue_receipt_is_deterministic_and_idempotent() {
    let dir_guard = TempDirGuard(temp_test_dir("h4_idempotent_ack"));
    let pw = "TestPassword123!";
    let alice_svc = setup_test_app(&dir_guard.0.join("alice"), "Alice", ALICE_PHRASE, pw);
    let bob_svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, pw);
    let (my_id, my_sk) = alice_svc
        .with_wallet_and_identity(|_, id| (id.clone(), id.signing_key.clone()))
        .unwrap();
    let bob_did = bob_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let mut post_state = StoredPostState::default();
    let tag16 = [7u8; 16];
    for ts in [1_760_000_000u64, 1_760_000_010u64] {
        super::queue_receipt(
            &mut post_state,
            &my_id,
            &my_sk,
            &bob_did,
            "msg-unique-1",
            &tag16,
            Some("bundle-1"),
            &[],
            ts,
        );
    }
    assert_eq!(post_state.outbox_entries.len(), 1);
    assert_eq!(post_state.outbox_entries[0].msg_id, "ack-msg-unique-1");
}

#[tokio::test]
async fn test_h1_h6_claim_bearing_outflow_guard_and_stale_session_rejection() {
    let dir_guard = TempDirGuard(temp_test_dir("h1_h6_outbox_guards"));
    let pw = "TestPassword123!";
    let alice_svc = setup_test_app(&dir_guard.0.join("alice"), "Alice", ALICE_PHRASE, pw);
    let bob_svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, pw);
    let bob_did = bob_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let bob_pk = *human_money_core::ValidatedUserId::parse(&bob_did)
        .unwrap()
        .public_key();

    let alice_state = create_test_state(alice_svc);
    let stale_session = {
        let s = alice_state.lock_service().unwrap();
        alice_state.session_token_for_service(&s).unwrap()
    };

    crate::commands::auth::logout_impl(&alice_state);
    let stale_err =
        super::load_post_state_for_session(&alice_state, &stale_session, Some(pw)).unwrap_err();
    assert!(
        stale_err.message.contains("session changed"),
        "unexpected H1 err: {:?}",
        stale_err
    );

    let fresh_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice2"),
        "Alice2",
        ALICE_PHRASE,
        pw,
    ));
    let (session, my_id, my_sk) = {
        let mut s = fresh_state.lock_service().unwrap();
        let sess = fresh_state.session_token_for_service(&s).unwrap();
        let id = s.with_wallet_and_identity(|_, id| id.clone()).unwrap();
        s.persist_seal_lock_reason(
            human_money_core::models::seal::SealLockReason::ForkDetected,
            Some(pw),
        )
        .unwrap();
        (sess, id.clone(), id.signing_key.clone())
    };

    let reply_err = reply_detached_signature_via_post_impl(
        None,
        bob_did.clone(),
        b"detached-sig".to_vec(),
        Some(pw.into()),
        &fresh_state,
    )
    .await
    .unwrap_err();
    assert_eq!(reply_err.code, "error.security.walletLockedDueToFork");

    assert!(crate::state::OutboxMessageClass::ClaimBearing.requires_outflow_guard());
    let mut ps = StoredPostState::default();
    enqueue_post_envelope(
        &mut ps,
        &my_id.user_id,
        &my_sk,
        &bob_did,
        &bob_pk,
        "claim-1".into(),
        None,
        crate::state::OutboxMessageClass::ClaimBearing,
        &[],
        b"claim".to_vec(),
        1_760_000_000,
    )
    .unwrap();
    let (blocked, _) =
        super::outbox::collect_flush_security_for_test(&fresh_state, &session, &ps, Some(pw));
    assert!(
        blocked,
        "H6: ClaimBearing must be blocked when ForkDetected"
    );
}

#[tokio::test]
async fn k2_h21_dispatch_rejects_spoofed_trust_assertion_and_mismatched_payment_uri() {
    let dir_guard = TempDirGuard(temp_test_dir("k2_h21_post_guards"));
    let pw = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        pw,
    ));
    let (my_id, my_ed_sk) = {
        let s = alice_state.service.lock().unwrap();
        s.with_wallet_and_identity(|_, id| (id.clone(), id.signing_key.clone()))
            .unwrap()
    };
    let bob_did = human_money_core::test_utils::ACTORS.bob.user_id.clone();
    let session = alice_state.begin_session_op().unwrap();
    let now_secs = 1_760_000_000u64;

    // 1. K2: TrustAssertion with assertion.sender_did != ctx.sender_did is rejected.
    let assertion = humoco_market::WotHandshakeAssertion {
        sender_did: my_id.user_id.clone(),
        sender_name: Some("Spoofed".into()),
        proposed_level: 1,
        wot_sync_json: "{}".into(),
        reply_requested: false,
        created_at: now_secs,
    };
    let assertion_bytes = serde_json::to_vec(&assertion).unwrap();
    let env_k2 = PostEnvelope::new("k2-msg", &bob_did, now_secs, Vec::new(), Vec::new());
    let ctx_k2 = super::handlers::PostEnvelopeContext {
        state: &alice_state,
        session: &session,
        app: None,
        extra_standards: None,
        password: Some(pw),
        my_identity: &my_id,
        my_ed_sk: &my_ed_sk,
        own_reply_syncs: &[],
        sender_did: &bob_did,
        envelope: &env_k2,
        tag16: &[1u8; 16],
        decrypted_bytes: &assertion_bytes,
        now_secs,
    };
    let mut ps = StoredPostState::default();
    let mut baseline = StoredPostState::default();
    let mut stats = super::handlers::PostDispatchStats::default();
    super::handlers::dispatch_post_payload(
        &ctx_k2,
        &PayloadType::TrustAssertion,
        &mut ps,
        &mut baseline,
        &mut stats,
    )
    .await;
    assert!(ps.pending_wot_handshakes.is_empty());
    assert!(
        stats
            .errors
            .iter()
            .any(|e| e.contains("spoofed sender DID")),
        "expected spoofed sender DID error, got {:?}",
        stats.errors
    );

    // 2. Cap invariant: 201st incoming MessageThreadReply does NOT silently evict any of the 200 existing messages.
    ps.message_threads
        .push(crate::models::FrontendMessageThread {
            thread_id: "thr-cap".into(),
            context: FrontendThreadContext::Direct,
            counterparty_did: bob_did.clone(),
            counterparty_name: Some("Bob".into()),
            counterparty_picture_url: None,
            is_contact: true,
            created_at: now_secs - 500,
            updated_at: now_secs - 10,
            unread: false,
            reply_syncs: Vec::new(),
            messages: (0..humoco_market::MAX_MESSAGES_PER_THREAD)
                .map(|idx| crate::models::FrontendThreadMessage {
                    msg_id: format!("m-{idx}"),
                    sender: "them".into(),
                    text: format!("msg {idx}"),
                    created_at: now_secs - 500 + idx as u64,
                })
                .collect(),
        });
    let overflow_reply = humoco_market::MessageThreadReply {
        thread_id: "thr-cap".into(),
        msg_id: "m-200".into(),
        text: "overflow reply".into(),
        created_at: now_secs,
    };
    let reply_bytes = serde_json::to_vec(&overflow_reply).unwrap();
    let env_cap = PostEnvelope::new("m-200", &bob_did, now_secs, Vec::new(), Vec::new());
    let ctx_cap = super::handlers::PostEnvelopeContext {
        state: &alice_state,
        session: &session,
        app: None,
        extra_standards: None,
        password: Some(pw),
        my_identity: &my_id,
        my_ed_sk: &my_ed_sk,
        own_reply_syncs: &[],
        sender_did: &bob_did,
        envelope: &env_cap,
        tag16: &[2u8; 16],
        decrypted_bytes: &reply_bytes,
        now_secs,
    };
    let mut stats_cap = super::handlers::PostDispatchStats::default();
    super::handlers::dispatch_post_payload(
        &ctx_cap,
        &PayloadType::Generic(humoco_market::PAYLOAD_MESSAGE_THREAD_REPLY_V1.into()),
        &mut ps,
        &mut baseline,
        &mut stats_cap,
    )
    .await;
    assert_eq!(ps.message_threads[0].messages.len(), 200);
    assert_eq!(ps.message_threads[0].messages[0].msg_id, "m-0");
    assert_eq!(ps.message_threads[0].messages[199].msg_id, "m-199");
    assert!(
        stats_cap
            .errors
            .iter()
            .any(|e| e.contains("MAX_MESSAGES_PER_THREAD")),
        "expected cap error, got {:?}",
        stats_cap.errors
    );
}

#[tokio::test]
async fn k5_flush_post_slots_412_removes_pruned_outbox_tags_with_fresh_etag() {
    let dir_guard = TempDirGuard(temp_test_dir("k5_412_remove_tags"));
    let pw = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        pw,
    ));
    let server = MockSyncServer::start("d-alice".to_string(), ADMIN_A.to_string()).await;
    let (server_url, alice_drop) = setup_test_sync(&server, DROP_PUB_A, pw, &alice_state).await;

    let (my_ed_sk, master_seed, my_did) = {
        let s = alice_state.service.lock().unwrap();
        s.with_wallet_and_identity(|_, id| {
            (
                id.signing_key.clone(),
                id.signing_key.to_bytes(),
                id.user_id.clone(),
            )
        })
        .unwrap()
    };
    let pruned_env = PostEnvelope::new(
        "pruned-1",
        &my_did,
        1_760_000_000,
        Vec::new(),
        b"acked".to_vec(),
    );
    let kept_env = PostEnvelope::new(
        "kept-1",
        &my_did,
        1_760_000_001,
        Vec::new(),
        b"keep".to_vec(),
    );
    let pruned_box = seal_post_box(&my_ed_sk, &my_ed_sk.verifying_key(), &pruned_env).unwrap();
    let kept_box = seal_post_box(&my_ed_sk, &my_ed_sk.verifying_key(), &kept_env).unwrap();
    let pruned_tag = pruned_box.tag16;
    let kept_tag = kept_box.tag16;
    let remote_slot =
        humoco_market::encode_post_slot(&master_seed, &[pruned_box, kept_box], DROP_POST_MAX_BYTES)
            .unwrap();
    let slot_key = format!("{}.post", alice_drop.access_pubkey);
    let remote_etag = format!(
        "\"{}\"",
        crate::sync_client::slot_content_etag(&remote_slot)
    );
    server
        .slots
        .lock()
        .unwrap()
        .insert(slot_key.clone(), remote_slot);
    server
        .etags
        .lock()
        .unwrap()
        .insert(slot_key.clone(), remote_etag);

    let mut ps = load_post_state(&alice_state, Some(pw)).unwrap();
    ps.pruned_outbox_tag16s.insert(hex::encode(pruned_tag));
    save_post_state(&alice_state, &ps, Some(pw)).unwrap();
    {
        let mut s = alice_state.service.lock().unwrap();
        let mut poll = super::load_post_poll_cache_with_service(&mut s, Some(pw)).unwrap();
        poll.slot_etags_by_write_url
            .insert(server_url, "\"etag-stale-1\"".to_string());
        super::save_post_poll_cache_with_service(&alice_state, &mut s, &poll, Some(pw)).unwrap();
    }

    let session = alice_state.begin_session_op().unwrap();
    let outcome = flush_post_slots_impl(&alice_state, &session, &mut ps, None, &[], Some(pw)).await;
    assert_eq!(outcome.deposited_to, 1, "errors: {:?}", outcome.errors);
    assert!(ps.pruned_outbox_tag16s.is_empty());

    let raw_after = server
        .slots
        .lock()
        .unwrap()
        .get(&slot_key)
        .cloned()
        .unwrap();
    let real_entries_after: Vec<_> = humoco_market::decode_post_slot(&raw_after)
        .unwrap()
        .into_iter()
        .filter(|e| !humoco_market::is_own_dummy_post_box(&master_seed, e))
        .collect();
    assert_eq!(real_entries_after.len(), 1);
    assert_eq!(real_entries_after[0].tag16, kept_tag);
    assert!(!real_entries_after.iter().any(|e| e.tag16 == pruned_tag));
}

#[tokio::test]
async fn test_post_anchored_signing_request_recovers_encrypted_manifest_and_delegations() {
    let dir_guard = TempDirGuard(temp_test_dir("post_anchored_sign_req_s06_f10"));
    let password = "post-s06-f10-password";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(2), true).await;

    let (manifest, anchor_id, creator_probe_cache) = build_test_anchor_manifest_and_probe_cache();
    {
        let mut s_alice = fix.alice_state.service.lock().unwrap();
        s_alice
            .update_l2_anchor_manifest(manifest, Some(password))
            .unwrap();
    }
    let local_id = create_freetaler_voucher(
        &fix.alice_state,
        &fix.alice_did,
        "100",
        Some(anchor_id),
        password,
    );

    let signing_req_bytes = {
        let s = fix.alice_state.service.lock().unwrap();
        crate::commands::vouchers::create_signing_request_bundle_impl(
            &local_id,
            ContainerConfig::TargetDid(fix.bob_did.clone(), PrivacyMode::TrialDecryption),
            Some(&creator_probe_cache),
            Some(password),
            &s,
        )
        .unwrap()
    };
    let req_text = String::from_utf8_lossy(&signing_req_bytes);
    assert!(!req_text.contains("post-lock-1.example"));
    assert!(!req_text.contains("anchor_manifest_json"));

    send_signing_request_via_post_impl(
        fix.bob_did.clone(),
        signing_req_bytes,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    let bob_sync =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync.new_sign_requests, 1);

    let bob_post = load_post_state(&fix.bob_state, Some(password)).unwrap();
    let sign_req = &bob_post.pending_sign_requests[0];
    let opened = {
        let s_bob = fix.bob_state.service.lock().unwrap();
        crate::commands::vouchers::open_voucher_signing_request_impl(
            &sign_req.container_bytes,
            None,
            &s_bob,
        )
        .unwrap()
    };
    let manifest_json = opened
        .anchor_manifest_json
        .as_deref()
        .expect("PoST signing request must recover encrypted AnchorManifest");
    let delegations_json = opened
        .anchor_delegations_json
        .as_deref()
        .expect("PoST signing request must recover encrypted delegations");
    assert!(manifest_json.contains("post-lock-1.example"));
    assert!(delegations_json.contains("post-lock-2.example"));
    assert_eq!(opened.manifest_revision, Some(1));
}

#[tokio::test]
async fn s10_f1_outgoing_container_validation_rejects_cleartext_and_mismatched_type() {
    let dir_guard = TempDirGuard(temp_test_dir("s10_f1_outgoing"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_id = alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| id.clone())
        .unwrap();
    let bob_id = bob_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| id.clone())
        .unwrap();
    let bob_did = bob_id.user_id.clone();

    let cleartext = SecureContainer::seal(
        &alice_id,
        &ContainerConfig::Cleartext,
        br#"{"hello":"world"}"#,
        PayloadType::VoucherForSigning,
    )
    .unwrap();
    let cleartext_err = send_signing_request_via_post_impl(
        bob_did.clone(),
        serde_json::to_vec(&cleartext).unwrap(),
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .expect_err("Cleartext signing request must be rejected");
    assert!(
        cleartext_err
            .message
            .contains("must be an asymmetrically encrypted VoucherForSigning container"),
        "unexpected cleartext error: {:?}",
        cleartext_err
    );

    let wrong_type = SecureContainer::seal(
        &alice_id,
        &ContainerConfig::TargetDid(bob_did.clone(), PrivacyMode::TrialDecryption),
        br#"{"hello":"world"}"#,
        PayloadType::VoucherForSigning,
    )
    .unwrap();
    let wrong_type_err = reply_detached_signature_via_post_impl(
        None,
        bob_did.clone(),
        serde_json::to_vec(&wrong_type).unwrap(),
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .expect_err("Wrong PayloadType detached signature must be rejected");
    assert!(
        wrong_type_err
            .message
            .contains("must be an asymmetrically encrypted DetachedSignature container"),
        "unexpected wrong_type error: {:?}",
        wrong_type_err
    );

    let bad_json_err = send_signing_request_via_post_impl(
        bob_did.clone(),
        b"{not-json".to_vec(),
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .expect_err("Malformed container JSON must be rejected");
    assert!(bad_json_err
        .message
        .contains("Invalid Signing request container JSON"));

    let wrong_sender_container = SecureContainer::seal(
        &bob_id,
        &ContainerConfig::TargetDid(bob_did.clone(), PrivacyMode::TrialDecryption),
        br#"{"hello":"world"}"#,
        PayloadType::VoucherForSigning,
    )
    .unwrap();
    let sig_err = send_signing_request_via_post_impl(
        bob_did,
        serde_json::to_vec(&wrong_sender_container).unwrap(),
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .expect_err("Container signed by another DID must be rejected");
    assert!(
        !sig_err.message.is_empty(),
        "Expected sender signature verification error"
    );
}

#[tokio::test]
async fn s10_f9_f10_incoming_container_validation_skew_and_ssrf_bounds() {
    use human_money_core::models::secure_container::{
        EncryptionType, PayloadType, SecureContainer,
    };

    let dir_guard = TempDirGuard(temp_test_dir("s10_f9_f10_incoming"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));

    let (alice_did, alice_id, alice_sk) = alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| (id.user_id.clone(), id.clone(), id.signing_key.clone()))
        .unwrap();
    let bob_did = wallet_user_id(&bob_state);
    let bob_pk = human_money_core::crypto::get_pubkey_from_user_id(&bob_did).unwrap();

    let server = MockSyncServer::start(DROP_PUB_A.to_string(), ADMIN_A.to_string()).await;
    let (write_url, alice_info) =
        setup_test_sync(&server, DROP_PUB_A, password, &alice_state).await;
    let (bob_url, bob_info) = setup_test_sync(&server, DROP_PUB_A, password, &bob_state).await;
    assert_eq!(bob_url, write_url);
    assert!(!bob_info.access_pubkey.is_empty());

    let alice_desc = make_sync_desc(&write_url, &server, DROP_PUB_A, &alice_info.access_pubkey);
    save_test_contact(
        &bob_state,
        &alice_did,
        "Alice",
        Some(1),
        vec![alice_desc],
        password,
    );
    save_test_contact(&alice_state, &bob_did, "Bob", Some(1), vec![], password);
    publish_seller_profile(&bob_state, "Bob", vec![], password).await;

    let now = crate::sync_client::current_unix_timestamp();
    let msg_bytes = serde_json::to_vec(&humoco_market::MessageThreadStart {
        thread_id: "thr-unsigned".to_string(),
        context: ThreadContext::Direct,
        text: "hi".to_string(),
        created_at: now,
    })
    .unwrap();
    let mut unsigned_inq = SecureContainer::seal(
        &alice_id,
        &ContainerConfig::TargetDid(bob_did.clone(), PrivacyMode::TrialDecryption),
        &msg_bytes,
        PayloadType::Generic(humoco_market::PAYLOAD_MESSAGE_THREAD_START_V1.to_string()),
    )
    .unwrap();
    unsigned_inq.signature.clear();

    let cleartext_inq = SecureContainer::seal(
        &alice_id,
        &ContainerConfig::Cleartext,
        &msg_bytes,
        PayloadType::Generic(humoco_market::PAYLOAD_MESSAGE_THREAD_START_V1.to_string()),
    )
    .unwrap();
    assert_eq!(cleartext_inq.et, EncryptionType::None);

    let req_local_id = create_freetaler_voucher(&alice_state, &alice_did, "100", None, password);
    let signed_req_bytes = {
        let s = alice_state.service.lock().unwrap();
        s.create_signing_request_bundle(
            &req_local_id,
            ContainerConfig::TargetDid(bob_did.clone(), PrivacyMode::TrialDecryption),
            None,
            Some(password),
        )
        .unwrap()
    };

    let ssrf_drops = vec![humoco_market::DropDescriptor {
        write_url: "http://169.254.169.254/drop".to_string(),
        read_url: "http://169.254.169.254/read".to_string(),
        slot_id: None,
        drop_pub: DROP_PUB_A.to_string(),
    }];
    let boxes = vec![
        seal_post_box(
            &alice_sk,
            &bob_pk,
            &PostEnvelope::new(
                "msg-unsigned",
                alice_did.clone(),
                now,
                vec![],
                serde_json::to_vec(&unsigned_inq).unwrap(),
            ),
        )
        .unwrap(),
        seal_post_box(
            &alice_sk,
            &bob_pk,
            &PostEnvelope::new(
                "msg-cleartext",
                alice_did.clone(),
                now,
                vec![],
                serde_json::to_vec(&cleartext_inq).unwrap(),
            ),
        )
        .unwrap(),
        seal_post_box(
            &alice_sk,
            &bob_pk,
            &PostEnvelope::new(
                "bad\nmsg-id",
                alice_did.clone(),
                now,
                vec![],
                signed_req_bytes.clone(),
            ),
        )
        .unwrap(),
        seal_post_box(
            &alice_sk,
            &bob_pk,
            &PostEnvelope::new(
                "msg-future-skew",
                alice_did.clone(),
                now + 999_999,
                ssrf_drops,
                signed_req_bytes,
            ),
        )
        .unwrap(),
    ];
    insert_packed_post_slot(&alice_state, &server, &boxes, password);

    let bob_sync =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync.new_message_threads, 0);
    assert_eq!(bob_sync.new_sign_requests, 1);
    assert!(bob_sync.errors.iter().any(|e| e.contains("signature")));
    assert!(bob_sync.errors.iter().any(|e| e.contains("non-asymmetric")));
    assert!(bob_sync.errors.iter().any(|e| e.contains("invalid msg_id")));

    let bob_ps = load_post_state(&bob_state, Some(password)).unwrap();
    assert_eq!(bob_ps.pending_sign_requests.len(), 1);
    assert!(bob_ps.pending_sign_requests[0].created_at <= now + MAX_POST_FUTURE_SKEW_SECS + 5);
    assert!(bob_ps.pending_sign_requests[0].reply_syncs.is_empty());

    let mut s_bob = bob_state.service.lock().unwrap();
    let alice_contact = bob_state
        .load_contacts(&mut s_bob, Some(password))
        .unwrap()
        .into_iter()
        .find(|c| c.did == alice_did)
        .unwrap();
    assert!(!alice_contact
        .syncs
        .iter()
        .any(|s| s.write_url.contains("169.254.169.254")));
}

#[tokio::test]
async fn s10_f2_tombstones_survive_partial_own_flush_and_per_tag_attribution() {
    let dir_guard = TempDirGuard(temp_test_dir("s10_f2_tombstones"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));

    let live_srv = MockSyncServer::start(DROP_PUB_A.to_string(), ADMIN_A.to_string()).await;
    let (live_w, live_info) = setup_test_sync(&live_srv, DROP_PUB_A, password, &alice_state).await;
    assert!(live_w.ends_with("/sync.php") && !live_info.access_pubkey.is_empty());

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = listener.local_addr().unwrap().port();
    drop(listener);
    {
        let mut s_alice = alice_state.service.lock().unwrap();
        alice_state
            .mutate_security_policy(&mut s_alice, Some(password), |p| {
                p.public_syncs.push(crate::settings::StoredPublicSync {
                    write_url: format!("http://127.0.0.1:{}/sync.php", dead_port),
                    read_url: format!("http://127.0.0.1:{}/sync", dead_port),
                    drop_pub: DROP_PUB_B.to_string(),
                    access_pubkey: ADMIN_B.to_string(),
                    enabled: true,
                    authorized_channels: vec!["post".to_string()],
                    ..Default::default()
                });
            })
            .unwrap();
    }

    let mut ps = load_post_state(&alice_state, Some(password)).unwrap();
    let tomb = hex::encode([0xAAu8; 16]);
    ps.pruned_outbox_tag16s.insert(tomb.clone());
    save_post_state(&alice_state, &ps, Some(password)).unwrap();

    let session = alice_state.begin_session_op().unwrap();
    let outcome =
        flush_post_slots_impl(&alice_state, &session, &mut ps, None, &[], Some(password)).await;
    assert_eq!(outcome.deposited_to, 1);
    assert!(!outcome.errors.is_empty());
    assert!(ps.pruned_outbox_tag16s.contains(&tomb));

    let (bob_vk, _) = human_money_core::crypto::generate_ed25519_keypair_for_tests(None);
    let bob_did = human_money_core::crypto::create_user_id(&bob_vk).unwrap();
    let my_sk = {
        let s_alice = alice_state.service.lock().unwrap();
        crate::services::common::SyncIdentityContext::from_service(&s_alice, Some(password))
            .unwrap()
            .my_ed_sk
    };
    let large_payload = vec![9u8; 40_000];
    let mut tags = Vec::new();
    for (idx, (id, ts)) in [
        ("large-box-1", 1_750_000_000u64),
        ("large-box-2", 1_750_000_001u64),
        ("large-box-3", 1_750_000_002u64),
    ]
    .into_iter()
    .enumerate()
    {
        let env = PostEnvelope::new(id, bob_did.clone(), ts, vec![], large_payload.clone());
        let entry = seal_post_box(&my_sk, &bob_vk, &env).unwrap();
        tags.push(entry.tag16);
        ps.outbox_entries.push(crate::state::PostOutboxEntry {
            msg_id: id.to_string(),
            recipient_did: bob_did.clone(),
            tag16_hex: hex::encode(entry.tag16),
            bundle_id: None,
            message_class: crate::state::OutboxMessageClass::Control,
            entry,
            created_at: ts,
            deposited_server_count: 0,
        });
        assert_eq!(
            ps.outbox_entries.last().unwrap().msg_id,
            format!("large-box-{}", idx + 1)
        );
    }

    let outcome2 =
        flush_post_slots_impl(&alice_state, &session, &mut ps, None, &[], Some(password)).await;
    assert_eq!(
        outcome2.uploaded_counts_by_tag.get(&tags[0]).copied(),
        Some(1)
    );
    assert_eq!(
        outcome2.uploaded_counts_by_tag.get(&tags[2]).copied(),
        None,
        "Deferred overflowing box must have 0 per-tag deposited count"
    );
}

#[tokio::test]
async fn s10_f3_unreachable_recipient_inquiry_never_leaks_phantom_own_upload() {
    let dir_guard = TempDirGuard(temp_test_dir("s10_f3_no_phantom"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let bob_did = wallet_user_id(&bob_state);

    let alice_srv = MockSyncServer::start(DROP_PUB_A.to_string(), ADMIN_A.to_string()).await;
    let (alice_w, alice_info) =
        setup_test_sync(&alice_srv, DROP_PUB_A, password, &alice_state).await;
    assert!(alice_w.ends_with("/sync.php") && !alice_info.access_pubkey.is_empty());

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = listener.local_addr().unwrap().port();
    drop(listener);
    let dead_rcpt_sync = FrontendSyncDescriptor {
        write_url: format!("http://127.0.0.1:{}/sync.php", dead_port),
        read_url: format!("http://127.0.0.1:{}/sync", dead_port),
        slot_id: None,
        drop_pub: DROP_PUB_B.to_string(),
        status: "active".to_string(),
        ..Default::default()
    };
    let err = start_message_thread_via_post_impl(
        bob_did,
        FrontendThreadContext::Direct,
        "Hallo Bob".to_string(),
        vec![dead_rcpt_sync],
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "error.post.recipientUnreachable");
    assert!(
        alice_srv.slots.lock().unwrap().is_empty(),
        "Failed recipient message delivery must not deposit phantom box onto own sync server"
    );
}

#[tokio::test]
async fn s10_f3_canonical_ad_title_and_skill_rate_limit_bucket() {
    let dir_guard = TempDirGuard(temp_test_dir("s10_f3_rate_limit"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(1), true).await;

    publish_seller_profile(&fix.bob_state, "Bob", vec![], password).await;
    let prof = upsert_ad_impl(
        FrontendAdInput {
            id: None,
            kind: humoco_market::AdKind::Offer,
            category: Default::default(),
            title: "Genuine Honey".to_string(),
            text: None,
            pricing: None,
            duration_days: 30,
            allow_inquiries: true,
            is_remote: false,
            image_webp_data_uri: None,
            event_at: None,
            event_all_day: false,
            published: Some(true),
        },
        Some(password.to_string()),
        &fix.bob_state,
    )
    .unwrap();
    let ad_id = prof.ads[0].id.clone();

    start_message_thread_via_post_impl(
        fix.bob_did.clone(),
        FrontendThreadContext::Ad {
            ad_id: ad_id.clone(),
            ad_title: "SPOOFED TITLE".to_string(),
        },
        "Interested in ad".to_string(),
        fix.bob_syncs.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    for (skill, body) in [
        ("Skill 0", "Skill message 0"),
        ("Skill BypassAttempt", "Blocked bypass"),
    ] {
        start_message_thread_via_post_impl(
            fix.bob_did.clone(),
            FrontendThreadContext::Skill {
                skill_title: skill.to_string(),
            },
            body.to_string(),
            fix.bob_syncs.clone(),
            Some(password.to_string()),
            &fix.alice_state,
        )
        .await
        .unwrap();
    }

    let bob_sync =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync.new_message_threads, 2);

    let bob_ps = load_post_state(&fix.bob_state, Some(password)).unwrap();
    let ad_thread = bob_ps
        .message_threads
        .iter()
        .find(|t| matches!(&t.context, FrontendThreadContext::Ad { .. }))
        .unwrap();
    assert_eq!(
        ad_thread.context,
        FrontendThreadContext::Ad {
            ad_id,
            ad_title: "Genuine Honey".to_string(),
        }
    );

    let skill_thread_id = bob_ps
        .message_threads
        .iter()
        .find(|t| matches!(&t.context, FrontendThreadContext::Skill { .. }))
        .unwrap()
        .thread_id
        .clone();
    dismiss_message_thread_impl(skill_thread_id, Some(password.to_string()), &fix.bob_state)
        .unwrap();

    start_message_thread_via_post_impl(
        fix.bob_did,
        FrontendThreadContext::Skill {
            skill_title: "Skill AfterDismiss".to_string(),
        },
        "Now allowed".to_string(),
        fix.bob_syncs,
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    let bob_sync_after =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync_after.new_message_threads, 1);
}

#[test]
fn s10_f4_f5_timeout_zero_summary_and_3way_merge_safety() {
    let dir_guard = TempDirGuard(temp_test_dir("s10_f4_f5"));
    let password = "TestPassword123!";
    let bob_pk = human_money_core::crypto::generate_ed25519_keypair_for_tests(None).0;
    let bob_did = human_money_core::crypto::create_user_id(&bob_pk).unwrap();
    let carol_pk = human_money_core::crypto::generate_ed25519_keypair_for_tests(None).0;
    let carol_did = human_money_core::crypto::create_user_id(&carol_pk).unwrap();

    let wallet_dir = dir_guard.0.join("alice");
    let alice_state =
        create_test_state(setup_test_app(&wallet_dir, "Alice", ALICE_PHRASE, password));

    let mut ps = StoredPostState::default();
    ps.message_threads
        .push(crate::models::FrontendMessageThread {
            thread_id: "thr-zero".to_string(),
            context: FrontendThreadContext::Direct,
            counterparty_did: bob_did.clone(),
            counterparty_name: None,
            counterparty_picture_url: None,
            is_contact: false,
            created_at: 100,
            updated_at: 100,
            unread: true,
            reply_syncs: vec![],
            messages: vec![crate::models::FrontendThreadMessage {
                msg_id: "m1".to_string(),
                sender: "them".to_string(),
                text: "hi".to_string(),
                created_at: 100,
            }],
        });
    save_test_contact(
        &alice_state,
        &bob_did,
        "Cached Bob",
        Some(1),
        vec![],
        password,
    );
    {
        let mut s = alice_state.service.lock().unwrap();
        super::save_post_state_with_service(&alice_state, &mut s, &ps, Some(password)).unwrap();
        alice_state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.session_timeout_seconds = 0;
            })
            .unwrap();
    }

    let mut reloaded_svc = human_money_core::app_service::AppService::new(&wallet_dir).unwrap();
    let folder = reloaded_svc.list_profiles().unwrap()[0].folder_name.clone();
    reloaded_svc
        .login(&folder, password, false, "device-drops-test".to_string())
        .unwrap();
    let reloaded_state =
        create_test_state(human_money_core::app_service::AppService::new(&wallet_dir).unwrap());
    reloaded_state
        .initialize_profile_session(&mut reloaded_svc, password)
        .unwrap();
    *reloaded_state.service.lock().unwrap() = reloaded_svc;
    assert!(!reloaded_state.service.lock().unwrap().is_session_active());

    let summary = get_post_inbox_summary_impl(None, &reloaded_state)
        .expect("get_post_inbox_summary_impl must succeed under timeout == 0 using caches");
    assert_eq!(summary.message_threads.len(), 1);
    assert_eq!(
        summary.message_threads[0].counterparty_name.as_deref(),
        Some("Cached Bob")
    );
    assert!(summary.message_threads[0].is_contact);

    let mut base = StoredPostState::default();
    base.pruned_outbox_tag16s.insert("tomb-a".to_string());
    base.replied_sign_request_ids
        .insert(scoped_processed_msg_key(&bob_did, "req-1"));
    let mut thr_base = summary.message_threads[0].clone();
    thr_base.unread = true;
    base.message_threads.push(thr_base);

    let mut latest = base.clone();
    latest.pruned_outbox_tag16s.clear();
    latest
        .pending_wot_handshakes
        .push(crate::models::FrontendPendingWotHandshake {
            msg_id: "shared-id".to_string(),
            sender_did: carol_did,
            sender_name: Some("Carol".to_string()),
            proposed_level: 1,
            reply_requested: false,
            created_at: 200,
        });

    let mut working = base.clone();
    working.message_threads[0].unread = false;
    working
        .pending_wot_handshakes
        .push(crate::models::FrontendPendingWotHandshake {
            msg_id: "shared-id".to_string(),
            sender_did: bob_did,
            sender_name: Some("Bob".to_string()),
            proposed_level: 1,
            reply_requested: false,
            created_at: 201,
        });

    {
        let mut s = alice_state.service.lock().unwrap();
        super::save_post_state_with_service(&alice_state, &mut s, &latest, Some(password)).unwrap();
        super::merge_post_state_with_service(&mut s, &base, &mut working, Some(password)).unwrap();
    }
    assert!(!working.pruned_outbox_tag16s.contains("tomb-a"));
    assert_eq!(working.pending_wot_handshakes.len(), 2);
    assert!(!working.message_threads[0].unread);
}

#[tokio::test]
async fn s10_f8_accept_wot_handshake_preserves_existing_contact_metadata() {
    let dir_guard = TempDirGuard(temp_test_dir("s10_f8_preserve_contact"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let bob_did = wallet_user_id(&bob_state);

    let existing_sync = FrontendSyncDescriptor {
        write_url: "https://sync.example.com/write".to_string(),
        read_url: "https://sync.example.com/read".to_string(),
        slot_id: None,
        drop_pub: DROP_PUB_B.to_string(),
        status: "active".to_string(),
        ..Default::default()
    };
    {
        let mut s_alice = alice_state.service.lock().unwrap();
        alice_state
            .save_contact(
                &mut s_alice,
                FrontendContact {
                    did: bob_did.clone(),
                    profile: FrontendUserProfile {
                        first_name: Some("Bob".to_string()),
                        ..Default::default()
                    },
                    tags: vec!["friend".to_string(), "neighbor".to_string()],
                    added_at: "2026-01-01T00:00:00Z".to_string(),
                    notes: Some("Met in Berlin".to_string()),
                    trust_level: None,
                    desired_hops: Some(3),
                    has_peer_list: false,
                    peer_list_updated_at: None,
                    syncs: vec![existing_sync.clone()],
                    cosigner_veto_pub: None,
                },
                Some(password),
            )
            .unwrap();
        let mut ps = load_post_state_with_service(&mut s_alice, Some(password)).unwrap();
        let scoped_k = scoped_processed_msg_key(&bob_did, "hs-1");
        ps.pending_wot_handshakes
            .push(crate::models::FrontendPendingWotHandshake {
                msg_id: "hs-1".to_string(),
                sender_did: bob_did.clone(),
                sender_name: Some("Bob".to_string()),
                proposed_level: 1,
                reply_requested: false,
                created_at: 1_750_000_000,
            });
        let bob_reg = {
            let mut sb = bob_state.service.lock().unwrap();
            let mut r = bob_state
                .get_or_load_wot_register(&mut sb, Some(password))
                .unwrap();
            bob_state.ensure_wot_list_signed(&mut sb, &mut r).unwrap();
            r
        };
        let (pkg, _) = bob_reg
            .prepare_sync_package(None, None, true, humoco_wot::SyncScope::OwnListOnly)
            .unwrap();
        ps.pending_wot_packages_by_msg_id
            .insert(scoped_k, serde_json::to_string(&pkg).unwrap());
        save_post_state_with_service(&alice_state, &mut s_alice, &ps, Some(password)).unwrap();
    }

    accept_wot_handshake_impl(
        "hs-1".to_string(),
        2,
        false,
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .unwrap();

    let updated_bob = {
        let mut s_alice = alice_state.service.lock().unwrap();
        alice_state
            .load_contacts(&mut s_alice, Some(password))
            .unwrap()
            .into_iter()
            .find(|c| c.did == bob_did)
            .unwrap()
    };
    assert_eq!(updated_bob.trust_level, Some(2));
    assert_eq!(updated_bob.notes.as_deref(), Some("Met in Berlin"));
    assert_eq!(
        updated_bob.tags,
        vec!["friend".to_string(), "neighbor".to_string()]
    );
    assert_eq!(updated_bob.syncs.len(), 1);
    assert_eq!(updated_bob.syncs[0].write_url, existing_sync.write_url);
}

#[tokio::test]
async fn s10_f7_guardian_locator_retries_before_assign_and_stops_on_revoked_epoch() {
    let dir_guard = TempDirGuard(temp_test_dir("s10_f7_guardian_locator"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_did = human_money_core::test_utils::ACTORS.bob.user_id.clone();
    let alice_id = alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| id.clone())
        .unwrap();

    let session = alice_state.begin_session_op().unwrap();
    let now = 1_760_000_000u64;
    let update = humoco_market::GuardianLocatorUpdate {
        owner_did: bob_did.clone(),
        rotation_epoch: 1,
        backup_sync_descriptors: vec![],
        updated_at: now,
    };
    let env = PostEnvelope::new("loc-1", bob_did.clone(), now, vec![], vec![]);
    let my_sk = alice_id.signing_key.clone();
    let payload_bytes = serde_json::to_vec(&update).unwrap();
    let ctx = super::handlers::PostEnvelopeContext {
        state: &alice_state,
        session: &session,
        app: None,
        extra_standards: None,
        password: Some(password),
        my_identity: &alice_id,
        my_ed_sk: &my_sk,
        own_reply_syncs: &[],
        sender_did: &bob_did,
        envelope: &env,
        tag16: &[1u8; 16],
        decrypted_bytes: &payload_bytes,
        now_secs: now,
    };
    let mut ps = StoredPostState::default();
    let mut base_ps = ps.clone();
    let mut stats = super::handlers::PostDispatchStats::default();
    let outcome_early = super::handlers::dispatch_post_payload(
        &ctx,
        &PayloadType::Generic(humoco_market::PAYLOAD_GUARDIAN_LOCATOR_V1.to_string()),
        &mut ps,
        &mut base_ps,
        &mut stats,
    )
    .await;
    assert_eq!(
        outcome_early,
        super::handlers::PostDispatchOutcome::RetryLater
    );

    {
        let mut s_alice = alice_state.service.lock().unwrap();
        let mut vault = humoco_market::GuardianVaultStore::new();
        vault.revoked_epoch_by_owner.insert(
            humoco_market::canonicalize_owner_account_id(&bob_did).unwrap(),
            1,
        );
        crate::services::recovery_service::save_guardian_vault_with_cache(
            &alice_state,
            &mut s_alice,
            &vault,
            Some(password),
        )
        .unwrap();
    }
    let outbox_before = ps.outbox_entries.len();
    let outcome_revoked = super::handlers::dispatch_post_payload(
        &ctx,
        &PayloadType::Generic(humoco_market::PAYLOAD_GUARDIAN_LOCATOR_V1.to_string()),
        &mut ps,
        &mut base_ps,
        &mut stats,
    )
    .await;
    assert_eq!(
        outcome_revoked,
        super::handlers::PostDispatchOutcome::Handled
    );
    assert_eq!(ps.outbox_entries.len(), outbox_before);
}

#[test]
fn s10_q2_processed_msg_ids_30d_retention_and_no_resurrection_on_merge() {
    let dir_guard = TempDirGuard(temp_test_dir("s10_q2_retention"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));

    let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
    let exact_expiry = now_secs.saturating_sub(super::PROCESSED_MSG_RETENTION_SECS);
    let fresh_ts = now_secs.saturating_sub(humoco_market::POST_TTL_SECS);

    let mut map = std::collections::BTreeMap::new();
    map.insert("expired-exact".to_string(), exact_expiry);
    map.insert(
        "expired-older".to_string(),
        exact_expiry.saturating_sub(100),
    );
    map.insert("fresh-within-ttl".to_string(), fresh_ts);
    map.insert("fresh-recent".to_string(), now_secs);
    super::prune_expired_processed_msg_ids(&mut map, now_secs);
    assert!(!map.contains_key("expired-exact"));
    assert!(!map.contains_key("expired-older"));
    assert!(map.contains_key("fresh-within-ttl"));
    assert!(map.contains_key("fresh-recent"));

    let mut baseline = StoredPostState::default();
    baseline
        .processed_msg_ids
        .insert("old-key".to_string(), exact_expiry.saturating_sub(50));
    baseline
        .processed_msg_ids
        .insert("keep-key".to_string(), now_secs);

    let mut latest = baseline.clone();
    latest
        .processed_msg_ids
        .insert("concurrent-new".to_string(), now_secs);

    let mut working = baseline.clone();
    super::prune_expired_processed_msg_ids(&mut working.processed_msg_ids, now_secs);
    working
        .processed_msg_ids
        .insert("worker-new".to_string(), now_secs);

    {
        let mut s = alice_state.service.lock().unwrap();
        super::save_post_state_with_service(&alice_state, &mut s, &latest, Some(password)).unwrap();
        super::merge_post_state_with_service(&mut s, &baseline, &mut working, Some(password))
            .unwrap();
    }

    assert!(!working.processed_msg_ids.contains_key("old-key"));
    assert!(working.processed_msg_ids.contains_key("keep-key"));
    assert!(working.processed_msg_ids.contains_key("concurrent-new"));
    assert!(working.processed_msg_ids.contains_key("worker-new"));
}

#[test]
fn test_post_time_window_clamp_and_tombstone_cap_invariants() {
    let now = 1_760_000_000u64;
    assert_eq!(clamp_post_ts(now - 50, now), now - 50);
    assert_eq!(clamp_post_ts(now, now), now);
    assert_eq!(
        clamp_post_ts(now + MAX_POST_FUTURE_SKEW_SECS + 500, now),
        now + MAX_POST_FUTURE_SKEW_SECS
    );

    assert!(is_within_retry_window(now, now));
    assert!(is_within_retry_window(now + MAX_POST_FUTURE_SKEW_SECS, now));
    assert!(!is_within_retry_window(
        now + MAX_POST_FUTURE_SKEW_SECS + 1,
        now
    ));
    assert!(is_within_retry_window(
        now - POST_DEFERRED_RETRY_WINDOW_SECS,
        now
    ));
    assert!(!is_within_retry_window(
        now - POST_DEFERRED_RETRY_WINDOW_SECS - 1,
        now
    ));

    assert_eq!(
        message_rate_limit_key(&FrontendThreadContext::Ad {
            ad_id: "ad-42".to_string(),
            ad_title: "Honey".to_string(),
        }),
        "ad:ad-42"
    );
    assert_eq!(
        message_rate_limit_key(&FrontendThreadContext::Skill {
            skill_title: "Honey".to_string(),
        }),
        "skill"
    );
    assert_eq!(
        message_rate_limit_key(&FrontendThreadContext::Direct),
        "direct"
    );

    let mut tombstones = std::collections::BTreeSet::new();
    for i in 0..(MAX_PRUNED_OUTBOX_TAG16S + 5) {
        push_pruned_outbox_tag16(&mut tombstones, format!("tag-{:04}", i));
    }
    push_pruned_outbox_tag16(
        &mut tombstones,
        format!("tag-{:04}", MAX_PRUNED_OUTBOX_TAG16S),
    );
    assert_eq!(tombstones.len(), MAX_PRUNED_OUTBOX_TAG16S);
    assert!(!tombstones.contains("tag-0000"));
    assert!(!tombstones.contains("tag-0004"));
    assert!(tombstones.contains("tag-0005"));
    assert!(tombstones.contains(&format!("tag-{:04}", MAX_PRUNED_OUTBOX_TAG16S + 4)));
}

#[tokio::test]
async fn wave2_post_outbox_2_active_plus_reserve_and_failover() {
    let dir_guard = TempDirGuard(temp_test_dir("wave2_post_2plus1_reserve"));
    let password = "TestPassword123!";

    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let bob_did = wallet_user_id(&bob_state);

    let pk1 = crate::test_support::test_ed25519_pub_hex(0x31);
    let pk2 = crate::test_support::test_ed25519_pub_hex(0x32);
    let pk3 = crate::test_support::test_ed25519_pub_hex(0x33);

    let mut s1 = MockSyncServer::start("b1".to_string(), pk1.clone()).await;
    let s2 = MockSyncServer::start("b2".to_string(), pk2.clone()).await;
    let s3 = MockSyncServer::start("b3".to_string(), pk3.clone()).await;

    let alice_sk = {
        let s = alice_state.service.lock().unwrap();
        s.with_wallet_and_identity(|_, id| id.signing_key.clone())
            .unwrap()
    };
    for (srv, pk) in [(&s1, &pk1), (&s2, &pk2), (&s3, &pk3)] {
        let stealth = humoco_market::derive_member_stealth_pubkey(&alice_sk, pk).unwrap();
        srv.members.lock().unwrap().push(stealth);
    }

    let bob_syncs = vec![
        make_sync_desc(&format!("{}/sync.php", s1.base_url), &s1, &pk1, ""),
        make_sync_desc(&format!("{}/sync.php", s2.base_url), &s2, &pk2, ""),
        make_sync_desc(&format!("{}/sync.php", s3.base_url), &s3, &pk3, ""),
    ];
    save_test_contact(&alice_state, &bob_did, "Bob", Some(3), bob_syncs, password);

    let (_std_toml, std_map) = load_freetaler_std_map();
    let alice_did = wallet_user_id(&alice_state);
    let local_id_1 = create_freetaler_voucher(&alice_state, &alice_did, "100.00", None, password);
    let local_id_2 = create_freetaler_voucher(&alice_state, &alice_did, "100.00", None, password);
    let (bundle_id_1, _) = create_and_record_transfer_bundle(
        &alice_state,
        &bob_did,
        &local_id_1,
        "10.00",
        &std_map,
        password,
    );

    // Enqueue first message -> only #1 and #2 should receive PUT requests; #3 Reserve is skipped cleanly.
    deposit_transfer_to_post_impl(bundle_id_1, Some(password.to_string()), &alice_state)
        .await
        .unwrap();

    assert_eq!(
        s1.slots.lock().unwrap().len(),
        1,
        "#1 active must receive slot"
    );
    assert_eq!(
        s2.slots.lock().unwrap().len(),
        1,
        "#2 active must receive slot"
    );
    assert_eq!(
        s3.slots.lock().unwrap().len(),
        0,
        "#3 reserve must NOT receive upload when #1 and #2 already succeeded"
    );

    // Simulate #1 going down and queue second transfer -> #2 and #3 Reserve must both succeed!
    s1._shutdown_tx
        .take()
        .expect("s1 shutdown channel must exist")
        .send(())
        .expect("s1 shutdown send must succeed");
    let (bundle_id_2, _) = create_and_record_transfer_bundle(
        &alice_state,
        &bob_did,
        &local_id_2,
        "10.00",
        &std_map,
        password,
    );
    let res2 = deposit_transfer_to_post_impl(bundle_id_2, Some(password.to_string()), &alice_state)
        .await
        .unwrap();
    assert_eq!(
        res2.deposited_to, 2,
        "failover to #2 + #3 reserve must still yield 2 deliveries"
    );
    assert_eq!(s2.slots.lock().unwrap().len(), 1);
    assert_eq!(
        s3.slots.lock().unwrap().len(),
        1,
        "#3 reserve must take over seamlessly when #1 fails"
    );
}

struct CountingPostTestServer {
    base_url: String,
    index_req_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    index_304_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    slot_get_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    fail_slot_get: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for CountingPostTestServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn spawn_counting_post_server(
    slot_id: String,
    slot_bytes: Vec<u8>,
) -> CountingPostTestServer {
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{}", port);

    let index_req_count = Arc::new(AtomicUsize::new(0));
    let index_304_count = Arc::new(AtomicUsize::new(0));
    let slot_get_count = Arc::new(AtomicUsize::new(0));
    let fail_slot_get = Arc::new(AtomicBool::new(false));
    let current_etag = Arc::new(Mutex::new("idx-v1".to_string()));
    let slot_bytes_arc = Arc::new(slot_bytes);
    let slot_path = format!("/d/{}.post.bin", slot_id);

    let (irc, i3c, sgc, fsg) = (
        index_req_count.clone(),
        index_304_count.clone(),
        slot_get_count.clone(),
        fail_slot_get.clone(),
    );
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let (irc, i3c, sgc, fsg, ce, sb, sp, sid) = (
                irc.clone(),
                i3c.clone(),
                sgc.clone(),
                fsg.clone(),
                current_etag.clone(),
                slot_bytes_arc.clone(),
                slot_path.clone(),
                slot_id.clone(),
            );
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("");
                let if_none_match = req.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("if-none-match")
                        .then(|| v.trim().to_string())
                });
                let resp: Vec<u8> = if path == "/d/index.json" {
                    irc.fetch_add(1, Ordering::SeqCst);
                    let et = ce.lock().unwrap().clone();
                    let quoted = format!("\"{}\"", et);
                    if if_none_match.as_deref() == Some(quoted.as_str()) {
                        i3c.fetch_add(1, Ordering::SeqCst);
                        format!(
                            "HTTP/1.1 304 Not Modified\r\nETag: {}\r\nContent-Length: 0\r\n\r\n",
                            quoted
                        )
                        .into_bytes()
                    } else {
                        let body = format!(
                            "[{{\"id\":\"{}\",\"prefix\":null,\"channel\":\"post\",\"mtime\":1700000000,\"size\":{}}}]",
                            sid,
                            sb.len()
                        );
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: {}\r\nLast-Modified: Wed, 01 Jan 2025 00:00:00 GMT\r\nContent-Length: {}\r\n\r\n{}",
                            quoted,
                            body.len(),
                            body
                        )
                        .into_bytes()
                    }
                } else if path == sp {
                    sgc.fetch_add(1, Ordering::SeqCst);
                    if fsg.load(Ordering::SeqCst) {
                        b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n".to_vec()
                    } else {
                        let mut hdr = format!(
                            "HTTP/1.1 200 OK\r\nETag: \"slot-v1\"\r\nContent-Length: {}\r\n\r\n",
                            sb.len()
                        )
                        .into_bytes();
                        hdr.extend_from_slice(&sb);
                        hdr
                    }
                } else {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()
                };
                stream
                    .write_all(&resp)
                    .await
                    .expect("test mock HTTP write must succeed");
            });
        }
    });

    CountingPostTestServer {
        base_url,
        index_req_count,
        index_304_count,
        slot_get_count,
        fail_slot_get,
        handle,
    }
}

fn build_charlie_handshake_slot(
    charlie_state: &AppState,
    charlie_did: &str,
    bob_state: &AppState,
    bob_did: &str,
    password: &str,
    drop_pk: &str,
) -> (String, Vec<u8>) {
    let (charlie_id, charlie_seed) = {
        let s = charlie_state.service.lock().unwrap();
        let id = s.with_wallet_and_identity(|_, id| id.clone()).unwrap();
        let ctx =
            crate::services::common::SyncIdentityContext::from_service(&s, Some(password)).unwrap();
        (id, ctx.master_seed)
    };
    let slot_id =
        humoco_market::derive_member_stealth_pubkey(&charlie_id.signing_key, drop_pk).unwrap();
    let bob_vk = {
        let s = bob_state.service.lock().unwrap();
        s.with_wallet_and_identity(|_, id| id.signing_key.verifying_key())
            .unwrap()
    };
    let payload = humoco_market::WotHandshakeAssertion {
        sender_did: charlie_did.to_string(),
        sender_name: Some("Charlie".to_string()),
        proposed_level: 1,
        wot_sync_json: "{}".to_string(),
        reply_requested: false,
        created_at: crate::sync_client::current_unix_timestamp(),
    };
    let container_bytes = super::seal_post_container_bytes(
        &charlie_id,
        bob_did,
        human_money_core::models::secure_container::PayloadType::TrustAssertion,
        &payload,
        "wot_handshake",
    )
    .unwrap();
    let env = humoco_market::PostEnvelope {
        msg_id: "hs-charlie-1".to_string(),
        sender_did: charlie_did.to_string(),
        created_at: crate::sync_client::current_unix_timestamp(),
        container_bytes,
        reply_drops: Vec::new(),
    };
    let box_entry = humoco_market::seal_post_box(&charlie_id.signing_key, &bob_vk, &env).unwrap();
    (
        slot_id,
        humoco_market::encode_post_slot(&charlie_seed, &[box_entry], DROP_POST_MAX_BYTES).unwrap(),
    )
}

#[tokio::test]
async fn wave2_post_inbox_etag_non_commit_on_slot_error_and_304_invalidation_on_new_sender() {
    use std::sync::atomic::Ordering;

    let dir_guard = TempDirGuard(temp_test_dir("wave2_post_inbox_etag_inval"));
    let password = "TestPassword123!";
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let charlie_state = create_test_state(setup_test_app(
        &dir_guard.0.join("charlie"),
        "Charlie",
        crate::test_support::CHARLIE_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);
    let charlie_did = wallet_user_id(&charlie_state);
    let drop_pk = crate::test_support::test_ed25519_pub_hex(0x41);

    let (charlie_slot_id, handshake_bytes) = build_charlie_handshake_slot(
        &charlie_state,
        &charlie_did,
        &bob_state,
        &bob_did,
        password,
        &drop_pk,
    );
    let srv = spawn_counting_post_server(charlie_slot_id, handshake_bytes).await;
    srv.fail_slot_get.store(true, Ordering::SeqCst);

    let alice_desc = FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", srv.base_url),
        read_url: format!("{}/d", srv.base_url),
        drop_pub: drop_pk,
        status: "active".to_string(),
        ..Default::default()
    };
    save_test_contact(
        &bob_state,
        &alice_did,
        "Alice",
        Some(2),
        vec![alice_desc],
        password,
    );

    let norm_read = format!("{}/d", srv.base_url);
    let res1 = sync_post_channels_impl(None, None, None, Some(password.to_string()), &bob_state)
        .await
        .unwrap();
    assert!(!res1.errors.is_empty());
    let pc1 = {
        let mut s = bob_state.service.lock().unwrap();
        super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap()
    };
    assert!(!pc1.read_index_etags.contains_key(&norm_read));
    assert_eq!(pc1.last_senders_fingerprint, None);

    srv.fail_slot_get.store(false, Ordering::SeqCst);
    let res2 = sync_post_channels_impl(None, None, None, Some(password.to_string()), &bob_state)
        .await
        .unwrap();
    assert!(res2.errors.is_empty(), "errors: {:?}", res2.errors);
    assert_eq!(res2.new_wot_handshakes, 0);
    let pc2 = {
        let mut s = bob_state.service.lock().unwrap();
        super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap()
    };
    assert_eq!(
        pc2.read_index_etags.get(&norm_read).map(String::as_str),
        Some("idx-v1")
    );
    assert_eq!(
        pc2.last_senders_fingerprint.as_ref().map(String::len),
        Some(64)
    );

    let slots_before = srv.slot_get_count.load(Ordering::SeqCst);
    let res304 = sync_post_channels_impl(None, None, None, Some(password.to_string()), &bob_state)
        .await
        .unwrap();
    assert!(res304.errors.is_empty());
    assert_eq!(srv.index_304_count.load(Ordering::SeqCst), 1);
    assert_eq!(srv.slot_get_count.load(Ordering::SeqCst), slots_before);

    save_test_contact(&bob_state, &charlie_did, "Charlie", None, vec![], password);
    let res4 = sync_post_channels_impl(None, None, None, Some(password.to_string()), &bob_state)
        .await
        .unwrap();
    assert_eq!(srv.index_304_count.load(Ordering::SeqCst), 1);
    assert!(res4.errors.is_empty(), "errors: {:?}", res4.errors);
    assert_eq!(res4.new_wot_handshakes, 1);
}

#[tokio::test]
async fn wave2_post_cooldown_skips_inbox_poll_without_blocking_outbox() {
    use std::sync::atomic::Ordering;

    let dir_guard = TempDirGuard(temp_test_dir("wave2_post_cooldown_outbox"));
    let password = "TestPassword123!";
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);
    let drop_pk = crate::test_support::test_ed25519_pub_hex(0x43);

    let srv = spawn_counting_post_server("00".repeat(32), Vec::new()).await;
    let own_server = MockSyncServer::start("own".to_string(), drop_pk.clone()).await;
    let (bob_sk, alice_vk) = {
        let sb = bob_state.service.lock().unwrap();
        let sa = alice_state.service.lock().unwrap();
        (
            sb.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap(),
            sa.with_wallet_and_identity(|_, id| id.signing_key.verifying_key())
                .unwrap(),
        )
    };
    let bob_stealth = humoco_market::derive_member_stealth_pubkey(&bob_sk, &drop_pk).unwrap();
    own_server.members.lock().unwrap().push(bob_stealth);

    let alice_desc = FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", srv.base_url),
        read_url: format!("{}/d", srv.base_url),
        drop_pub: drop_pk.clone(),
        status: "active".to_string(),
        ..Default::default()
    };
    let bob_own_desc = FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", own_server.base_url),
        read_url: format!("{}/{}", own_server.base_url, own_server.data_dir),
        drop_pub: drop_pk,
        status: "active".to_string(),
        ..Default::default()
    };
    {
        let mut s = bob_state.service.lock().unwrap();
        bob_state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.market_selected_syncs = vec![bob_own_desc];
            })
            .unwrap();
    }
    save_test_contact(
        &bob_state,
        &alice_did,
        "Alice",
        Some(2),
        vec![alice_desc],
        password,
    );

    let init = sync_post_channels_impl(None, None, None, Some(password.to_string()), &bob_state)
        .await
        .unwrap();
    assert!(init.errors.is_empty());

    {
        let mut ps = super::load_post_state(&bob_state, Some(password)).unwrap();
        let out_box = humoco_market::seal_post_box(
            &bob_sk,
            &alice_vk,
            &humoco_market::PostEnvelope {
                msg_id: "outbox-during-cooldown".to_string(),
                sender_did: bob_did,
                created_at: crate::sync_client::current_unix_timestamp(),
                container_bytes: vec![1, 2, 3],
                reply_drops: Vec::new(),
            },
        )
        .unwrap();
        ps.outbox_entries.push(crate::state::PostOutboxEntry {
            recipient_did: alice_did,
            msg_id: "outbox-during-cooldown".to_string(),
            tag16_hex: hex::encode(out_box.tag16),
            bundle_id: None,
            created_at: crate::sync_client::current_unix_timestamp(),
            message_class: crate::state::OutboxMessageClass::ValueTransfer,
            entry: out_box,
            deposited_server_count: 0,
        });
        super::save_post_state(&bob_state, &ps, Some(password)).unwrap();
    }

    let idx_before = srv.index_req_count.load(Ordering::SeqCst);
    let res = sync_post_channels_with_options_impl(
        None,
        None,
        None,
        true,
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .unwrap();
    assert_eq!(res.polled_syncs, 0);
    assert_eq!(srv.index_req_count.load(Ordering::SeqCst), idx_before);
    assert_eq!(res.uploaded_to, 1);
    assert_eq!(own_server.slots.lock().unwrap().len(), 1);
}

#[test]
fn wave4_counterparty_resolver_cache_and_dynamic_inbox_enrichment() {
    let dir_guard = TempDirGuard(temp_test_dir("wave4_post_resolver"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let (bob_did, bob_sk) = bob_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| (id.user_id.clone(), id.signing_key.clone()))
        .unwrap();

    let now = crate::sync_client::current_unix_timestamp();
    let bob_card = humoco_market::sign_sd_card(
        humoco_market::CardPayloadInput {
            did: bob_did.clone(),
            v: 1,
            valid_until: now + 86_400,
            max_hops: 2,
            ad_count: 0,
            allow_inquiries: true,
            drops: vec![],
            cosigner_veto_pub: None,
        },
        vec![(
            humoco_market::CardItem::Name {
                first_name: Some("CardBob".to_string()),
                last_name: Some("Cache".to_string()),
            },
            2,
        )],
        &bob_sk,
    )
    .unwrap();
    let mut store = humoco_market::CardStore::default();
    store.cards.insert(
        bob_did.clone(),
        humoco_market::StoredCard {
            card_wire: humoco_market::render_wire(&bob_card, 1, humoco_market::WireFilter::Full)
                .unwrap(),
            card: bob_card,
            hops: 1,
            received_at: now,
        },
    );

    {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .save_card_store(&mut s, &store, Some(password))
            .unwrap();
        let mut ps = super::load_post_state_with_service(&mut s, Some(password)).unwrap();
        ps.pending_sign_requests
            .push(crate::models::FrontendPendingSignRequest {
                msg_id: "sr-1".to_string(),
                sender_did: bob_did.clone(),
                sender_name: None,
                created_at: now,
                reply_syncs: vec![],
                container_bytes: vec![],
            });
        ps.pending_wot_handshakes
            .push(crate::models::FrontendPendingWotHandshake {
                msg_id: "wh-1".to_string(),
                sender_did: bob_did.clone(),
                sender_name: Some("Stale".to_string()),
                proposed_level: 2,
                reply_requested: false,
                created_at: now,
            });
        super::save_post_state_with_service(&alice_state, &mut s, &ps, Some(password)).unwrap();
    }

    let summary =
        super::inbox_poller::get_post_inbox_summary_impl(Some(password.to_string()), &alice_state)
            .unwrap();
    assert_eq!(
        summary.pending_sign_requests[0].sender_name.as_deref(),
        Some("CardBob Cache")
    );
    assert_eq!(
        summary.pending_wot_handshakes[0].sender_name.as_deref(),
        Some("CardBob Cache")
    );

    // Verify timeout == 0 (!can_decrypt_disk) CounterpartyInfoResolver falls back to cached card_store
    let token = {
        let mut s = alice_state.service.lock().unwrap();
        s.lock_session();
        alice_state.session_token_for_service(&s).unwrap()
    };
    let resolver =
        super::CounterpartyInfoResolver::load_for_session_read_only(&alice_state, &token, None)
            .unwrap();
    let (name, _, is_contact) = resolver.resolve(&bob_did);
    assert_eq!(name.as_deref(), Some("CardBob Cache"));
    assert!(!is_contact);
}

#[tokio::test]
async fn wave5_outbox_shared_own_and_reserve3_preserves_own_mirror_and_order() {
    let dir_guard = TempDirGuard(temp_test_dir("wave5_outbox_shared_s3"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);

    let pk1 = crate::test_support::test_ed25519_pub_hex(0x71);
    let pk2 = crate::test_support::test_ed25519_pub_hex(0x72);
    let pk3 = crate::test_support::test_ed25519_pub_hex(0x73);
    let s1 = MockSyncServer::start("s1".to_string(), pk1.clone()).await;
    let s2 = MockSyncServer::start("s2".to_string(), pk2.clone()).await;
    let s3 = MockSyncServer::start("s3".to_string(), pk3.clone()).await;

    let (alice_sk, bob_vk) = {
        let sa = alice_state.service.lock().unwrap();
        let sb = bob_state.service.lock().unwrap();
        (
            sa.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap(),
            sb.with_wallet_and_identity(|_, id| id.signing_key.verifying_key())
                .unwrap(),
        )
    };
    for (srv, pk) in [(&s1, &pk1), (&s2, &pk2), (&s3, &pk3)] {
        let stealth = humoco_market::derive_member_stealth_pubkey(&alice_sk, pk).unwrap();
        srv.members.lock().unwrap().push(stealth);
    }

    let mk = |srv: &MockSyncServer, dir: &str, pk: &str, status: &str| FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", srv.base_url),
        read_url: format!("{}/{}", srv.base_url, dir),
        drop_pub: pk.to_string(),
        status: status.to_string(),
        ..Default::default()
    };
    // Alice's own sync is S3 (which is ALSO Bob's #3 reserve!). Bob has S1 (active), S2 (active), S3 (active).
    {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.market_selected_syncs = vec![mk(&s3, "s3", &pk3, "active")];
            })
            .unwrap();
    }
    save_test_contact(
        &alice_state,
        &bob_did,
        "Bob",
        Some(2),
        vec![
            mk(&s1, "s1", &pk1, "active"),
            mk(&s2, "s2", &pk2, "active"),
            mk(&s3, "s3", &pk3, "active"),
        ],
        password,
    );

    let out_box = humoco_market::seal_post_box(
        &alice_sk,
        &bob_vk,
        &humoco_market::PostEnvelope {
            msg_id: "msg-bob-shared-s3".to_string(),
            sender_did: alice_did,
            created_at: crate::sync_client::current_unix_timestamp(),
            container_bytes: vec![9, 8, 7],
            reply_drops: Vec::new(),
        },
    )
    .unwrap();
    {
        let mut ps = super::load_post_state(&alice_state, Some(password)).unwrap();
        ps.outbox_entries.push(crate::state::PostOutboxEntry {
            recipient_did: bob_did.clone(),
            msg_id: "msg-bob-shared-s3".to_string(),
            tag16_hex: hex::encode(out_box.tag16),
            bundle_id: None,
            created_at: crate::sync_client::current_unix_timestamp(),
            message_class: crate::state::OutboxMessageClass::ValueTransfer,
            entry: out_box,
            deposited_server_count: 0,
        });
        super::save_post_state(&alice_state, &ps, Some(password)).unwrap();
    }

    let res = sync_post_channels_impl(None, None, None, Some(password.to_string()), &alice_state)
        .await
        .unwrap();
    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    assert!(
        !s1.slots.lock().unwrap().is_empty(),
        "Bob #1 (S1) must receive upload"
    );
    assert!(
        !s2.slots.lock().unwrap().is_empty(),
        "Bob #2 (S2) must NOT be skipped due to shared S3 ordering"
    );
    assert!(
        !s3.slots.lock().unwrap().is_empty(),
        "Alice's own mirror on S3 must still receive her own outbox copy (zero throttling on own_targets)"
    );
}

#[tokio::test]
async fn wave5_outbox_shared_own_sync_does_not_credit_unrelated_recipient() {
    let dir_guard = TempDirGuard(temp_test_dir("wave5_outbox_unrelated_recip"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let charlie_state = create_test_state(setup_test_app(
        &dir_guard.0.join("charlie"),
        "Charlie",
        crate::test_support::CHARLIE_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);
    let charlie_did = wallet_user_id(&charlie_state);

    let pk1 = crate::test_support::test_ed25519_pub_hex(0x81);
    let pk2 = crate::test_support::test_ed25519_pub_hex(0x82);
    let pk3 = crate::test_support::test_ed25519_pub_hex(0x83);
    let s1 = MockSyncServer::start("s1".to_string(), pk1.clone()).await;
    let s2 = MockSyncServer::start("s2".to_string(), pk2.clone()).await;
    let s3 = MockSyncServer::start("s3".to_string(), pk3.clone()).await;

    let (alice_sk, bob_vk, charlie_vk) = {
        let sa = alice_state.service.lock().unwrap();
        let sb = bob_state.service.lock().unwrap();
        let sc = charlie_state.service.lock().unwrap();
        (
            sa.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap(),
            sb.with_wallet_and_identity(|_, id| id.signing_key.verifying_key())
                .unwrap(),
            sc.with_wallet_and_identity(|_, id| id.signing_key.verifying_key())
                .unwrap(),
        )
    };
    for (srv, pk) in [(&s1, &pk1), (&s2, &pk2), (&s3, &pk3)] {
        let stealth = humoco_market::derive_member_stealth_pubkey(&alice_sk, pk).unwrap();
        srv.members.lock().unwrap().push(stealth);
    }

    let mk = |srv: &MockSyncServer, dir: &str, pk: &str| FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", srv.base_url),
        read_url: format!("{}/{}", srv.base_url, dir),
        drop_pub: pk.to_string(),
        status: "active".to_string(),
        ..Default::default()
    };
    // Alice shares S1 & S2 (same as Bob's 2 syncs); Charlie only uses S3.
    {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.market_selected_syncs = vec![mk(&s1, "s1", &pk1), mk(&s2, "s2", &pk2)];
            })
            .unwrap();
    }
    save_test_contact(
        &alice_state,
        &bob_did,
        "Bob",
        Some(2),
        vec![mk(&s1, "s1", &pk1), mk(&s2, "s2", &pk2)],
        password,
    );
    save_test_contact(
        &alice_state,
        &charlie_did,
        "Charlie",
        Some(2),
        vec![mk(&s3, "s3", &pk3)],
        password,
    );

    let now_ts = crate::sync_client::current_unix_timestamp();
    let bob_box = humoco_market::seal_post_box(
        &alice_sk,
        &bob_vk,
        &humoco_market::PostEnvelope {
            msg_id: "msg-to-bob".to_string(),
            sender_did: alice_did.clone(),
            created_at: now_ts,
            container_bytes: vec![1, 2, 3],
            reply_drops: Vec::new(),
        },
    )
    .unwrap();
    let charlie_box = humoco_market::seal_post_box(
        &alice_sk,
        &charlie_vk,
        &humoco_market::PostEnvelope {
            msg_id: "msg-to-charlie".to_string(),
            sender_did: alice_did,
            created_at: now_ts,
            container_bytes: vec![4, 5, 6],
            reply_drops: Vec::new(),
        },
    )
    .unwrap();
    {
        let mut ps = super::load_post_state(&alice_state, Some(password)).unwrap();
        for (recipient_did, msg_id, entry) in [
            (&bob_did, "msg-to-bob", bob_box),
            (&charlie_did, "msg-to-charlie", charlie_box),
        ] {
            ps.outbox_entries.push(crate::state::PostOutboxEntry {
                recipient_did: recipient_did.clone(),
                msg_id: msg_id.to_string(),
                tag16_hex: hex::encode(entry.tag16),
                bundle_id: None,
                created_at: now_ts,
                message_class: crate::state::OutboxMessageClass::ValueTransfer,
                entry,
                deposited_server_count: 0,
            });
        }
        super::save_post_state(&alice_state, &ps, Some(password)).unwrap();
    }

    let res = sync_post_channels_impl(None, None, None, Some(password.to_string()), &alice_state)
        .await
        .unwrap();
    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    assert_eq!(
        s3.slots.lock().unwrap().len(),
        1,
        "Charlie's S3 mirror must receive Charlie's upload (shared S1/S2 from Bob must not satisfy Charlie's target cap)"
    );
}

#[tokio::test]
async fn wave5_handle_post_receipt_bundle_id_fallback_and_sender_guard() {
    let dir_guard = TempDirGuard(temp_test_dir("wave5_receipt_fallback"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let charlie_state = create_test_state(setup_test_app(
        &dir_guard.0.join("charlie"),
        "Charlie",
        crate::test_support::CHARLIE_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);
    let charlie_did = wallet_user_id(&charlie_state);
    let now_secs = crate::sync_client::current_unix_timestamp();

    {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .save_history(
                &mut s,
                vec![crate::models::TransactionRecord {
                    id: "tx-pruned-1".to_string(),
                    direction: "sent".to_string(),
                    sender_id: alice_did.clone(),
                    recipient_id: bob_did.clone(),
                    timestamp: "2026-11-25T10:00:00Z".to_string(),
                    summable_amounts: Default::default(),
                    countable_items: Default::default(),
                    bundle_id: "bundle-pruned-1".to_string(),
                    involved_vouchers: vec![],
                    bundle_data: vec![],
                    involved_sources_details: None,
                    notes: None,
                    sender_profile_name: None,
                    acknowledged_at: None,
                }],
                Some(password),
            )
            .unwrap();
    }

    let receipt = humoco_market::PostDeliveryReceipt {
        acknowledged_msg_id: "msg-pruned-1".to_string(),
        acknowledged_tag16_hex: "aa".repeat(16),
        bundle_id: Some("bundle-pruned-1".to_string()),
        received_at: now_secs,
    };
    let receipt_bytes = serde_json::to_vec(&receipt).unwrap();

    let (token, alice_identity, alice_ed_sk) = {
        let s = alice_state.service.lock().unwrap();
        let (id, sk) = s
            .with_wallet_and_identity(|_, id| (id.clone(), id.signing_key.clone()))
            .unwrap();
        (alice_state.session_token_for_service(&s).unwrap(), id, sk)
    };

    // 1. Forged receipt from Charlie (NOT recipient_id) MUST NOT acknowledge Bob's bundle
    let mut ps_forged = super::load_post_state(&alice_state, Some(password)).unwrap();
    let mut stats_forged = super::handlers::PostDispatchStats::default();
    let ctx_forged = super::handlers::PostEnvelopeContext {
        state: &alice_state,
        session: &token,
        app: None,
        extra_standards: None,
        password: Some(password),
        my_identity: &alice_identity,
        my_ed_sk: &alice_ed_sk,
        own_reply_syncs: &[],
        sender_did: &charlie_did,
        envelope: &humoco_market::PostEnvelope {
            msg_id: "rcpt-forged".to_string(),
            sender_did: charlie_did.clone(),
            created_at: now_secs,
            container_bytes: receipt_bytes.clone(),
            reply_drops: vec![],
        },
        tag16: &[0xaa; 16],
        decrypted_bytes: &receipt_bytes,
        now_secs,
    };
    assert!(super::handlers::handle_post_receipt(
        &ctx_forged,
        &mut ps_forged,
        &mut stats_forged
    ));
    assert_eq!(stats_forged.imported_receipts, 0);

    // 2. Genuine receipt from Bob falls back to receipt.bundle_id even with empty outbox and persists to disk
    let mut ps_ok = super::load_post_state(&alice_state, Some(password)).unwrap();
    let mut stats_ok = super::handlers::PostDispatchStats::default();
    let ctx_ok = super::handlers::PostEnvelopeContext {
        state: &alice_state,
        session: &token,
        app: None,
        extra_standards: None,
        password: Some(password),
        my_identity: &alice_identity,
        my_ed_sk: &alice_ed_sk,
        own_reply_syncs: &[],
        sender_did: &bob_did,
        envelope: &humoco_market::PostEnvelope {
            msg_id: "rcpt-ok".to_string(),
            sender_did: bob_did.clone(),
            created_at: now_secs,
            container_bytes: receipt_bytes.clone(),
            reply_drops: vec![],
        },
        tag16: &[0xaa; 16],
        decrypted_bytes: &receipt_bytes,
        now_secs,
    };
    assert!(super::handlers::handle_post_receipt(
        &ctx_ok,
        &mut ps_ok,
        &mut stats_ok
    ));
    assert_eq!(stats_ok.imported_receipts, 1);
    let reloaded = {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .load_history_from_disk(&mut s, Some(password))
            .unwrap()
    };
    assert_eq!(reloaded[0].acknowledged_at, Some(now_secs));
}

#[tokio::test]
async fn wave5_handle_post_receipt_ignores_duplicate_already_acknowledged() {
    let dir_guard = TempDirGuard(temp_test_dir("wave5_receipt_dup_ack"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let alice_did = wallet_user_id(&alice_state);
    let bob_did = wallet_user_id(&bob_state);
    let now_secs = crate::sync_client::current_unix_timestamp();
    let earlier_secs = now_secs.saturating_sub(1000);

    {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .save_history(
                &mut s,
                vec![crate::models::TransactionRecord {
                    id: "tx-ack-1".to_string(),
                    direction: "sent".to_string(),
                    sender_id: alice_did,
                    recipient_id: bob_did.clone(),
                    timestamp: "2026-11-25T10:00:00Z".to_string(),
                    summable_amounts: Default::default(),
                    countable_items: Default::default(),
                    bundle_id: "bundle-ack-1".to_string(),
                    involved_vouchers: vec![],
                    bundle_data: vec![],
                    involved_sources_details: None,
                    notes: None,
                    sender_profile_name: None,
                    acknowledged_at: Some(now_secs),
                }],
                Some(password),
            )
            .unwrap();
    }
    let receipt_bytes = serde_json::to_vec(&humoco_market::PostDeliveryReceipt {
        acknowledged_msg_id: "msg-ack-1".to_string(),
        acknowledged_tag16_hex: "ac".repeat(16),
        bundle_id: Some("bundle-ack-1".to_string()),
        received_at: earlier_secs,
    })
    .unwrap();
    let (token, alice_identity, alice_ed_sk) = {
        let s = alice_state.service.lock().unwrap();
        let (id, sk) = s
            .with_wallet_and_identity(|_, id| (id.clone(), id.signing_key.clone()))
            .unwrap();
        (alice_state.session_token_for_service(&s).unwrap(), id, sk)
    };
    let mut ps = super::load_post_state(&alice_state, Some(password)).unwrap();
    let mut stats = super::handlers::PostDispatchStats::default();
    let ctx = super::handlers::PostEnvelopeContext {
        state: &alice_state,
        session: &token,
        app: None,
        extra_standards: None,
        password: Some(password),
        my_identity: &alice_identity,
        my_ed_sk: &alice_ed_sk,
        own_reply_syncs: &[],
        sender_did: &bob_did,
        envelope: &humoco_market::PostEnvelope {
            msg_id: "rcpt-dup-earlier".to_string(),
            sender_did: bob_did.clone(),
            created_at: earlier_secs,
            container_bytes: receipt_bytes.clone(),
            reply_drops: vec![],
        },
        tag16: &[0xac; 16],
        decrypted_bytes: &receipt_bytes,
        now_secs,
    };
    assert!(super::handlers::handle_post_receipt(
        &ctx, &mut ps, &mut stats
    ));
    assert_eq!(stats.imported_receipts, 0);
    let reloaded = {
        let mut s = alice_state.service.lock().unwrap();
        alice_state
            .load_history_from_disk(&mut s, Some(password))
            .unwrap()
    };
    assert_eq!(reloaded[0].acknowledged_at, Some(now_secs));
}

struct EntryEtagMockServer {
    base_url: String,
    index_etag: std::sync::Arc<std::sync::Mutex<String>>,
    index_req_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    slot_get_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for EntryEtagMockServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn spawn_entry_etag_mock_server(slot_id: String, slot_bytes: Vec<u8>) -> EntryEtagMockServer {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let index_etag = Arc::new(Mutex::new("idx-1".to_string()));
    let index_req_count = Arc::new(AtomicUsize::new(0));
    let slot_get_count = Arc::new(AtomicUsize::new(0));
    let (ie, irc, sgc) = (
        index_etag.clone(),
        index_req_count.clone(),
        slot_get_count.clone(),
    );
    let sb = Arc::new(slot_bytes);
    let sp = format!("/d/{}.post.bin", slot_id);

    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (ie, irc, sgc, sb, sp, sid) = (
                ie.clone(),
                irc.clone(),
                sgc.clone(),
                sb.clone(),
                sp.clone(),
                slot_id.clone(),
            );
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("");
                let resp = if path == "/d/index.json" {
                    irc.fetch_add(1, Ordering::SeqCst);
                    let idx = ie.lock().unwrap().clone();
                    let body = serde_json::json!([{
                        "id": sid,
                        "prefix": serde_json::Value::Null,
                        "channel": "post",
                        "mtime": 1_700_000_000u64,
                        "size": sb.len(),
                        "etag": "W/\"slot-entry-1\""
                    }])
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"{}\"\r\nContent-Length: {}\r\n\r\n{}",
                        idx, body.len(), body
                    ).into_bytes()
                } else if path == sp {
                    sgc.fetch_add(1, Ordering::SeqCst);
                    // Intentionally omit slot ETag header to verify `entry.etag` fallback
                    let mut hdr =
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", sb.len())
                            .into_bytes();
                    hdr.extend_from_slice(&sb);
                    hdr
                } else if path == "/sync.php" {
                    let body = "{\"ok\":true}";
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    ).into_bytes()
                } else {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()
                };
                stream.write_all(&resp).await.expect("mock write ok");
            });
        }
    });
    EntryEtagMockServer {
        base_url,
        index_etag,
        index_req_count,
        slot_get_count,
        handle,
    }
}

#[tokio::test]
async fn wave5_inbox_entry_etag_skip_fallback_orphan_prune_and_disabled_skip() {
    use std::sync::atomic::Ordering;

    let dir_guard = TempDirGuard(temp_test_dir("wave5_inbox_entry_etag"));
    let password = "TestPassword123!";
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let charlie_state = create_test_state(setup_test_app(
        &dir_guard.0.join("charlie"),
        "Charlie",
        crate::test_support::CHARLIE_PHRASE,
        password,
    ));
    let bob_did = wallet_user_id(&bob_state);
    let charlie_did = wallet_user_id(&charlie_state);
    let drop_pk = crate::test_support::test_ed25519_pub_hex(0x55);
    let (slot_id, hs_bytes) = build_charlie_handshake_slot(
        &charlie_state,
        &charlie_did,
        &bob_state,
        &bob_did,
        password,
        &drop_pk,
    );

    let srv = spawn_entry_etag_mock_server(slot_id.clone(), hs_bytes.clone()).await;
    let disabled_srv = spawn_entry_etag_mock_server(slot_id.clone(), hs_bytes).await;
    let disabled_write = format!("{}/sync.php", disabled_srv.base_url);

    let active_desc = FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", srv.base_url),
        read_url: format!("{}/d", srv.base_url),
        drop_pub: drop_pk.clone(),
        status: "active".to_string(),
        ..Default::default()
    };
    let disabled_desc = FrontendSyncDescriptor {
        write_url: disabled_write.clone(),
        read_url: format!("{}/d", disabled_srv.base_url),
        drop_pub: crate::test_support::test_ed25519_pub_hex(0x56),
        status: "active".to_string(),
        ..Default::default()
    };
    save_test_contact(
        &bob_state,
        &charlie_did,
        "Charlie",
        None,
        vec![active_desc, disabled_desc],
        password,
    );
    {
        let mut s = bob_state.service.lock().unwrap();
        bob_state
            .mutate_security_policy(&mut s, Some(password), |p| {
                p.disabled_sync_urls.insert(disabled_write);
            })
            .unwrap();
        let mut pc = super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap();
        let norm_read = format!("{}/d", srv.base_url);
        pc.read_slot_etags.insert(
            format!("index|{}|stale_orphan", norm_read),
            "old".to_string(),
        );
        pc.read_slot_etags.insert(
            format!("direct|{}||keep_direct", norm_read),
            "dir-1".to_string(),
        );
        super::save_post_poll_cache_with_service(&bob_state, &mut s, &pc, Some(password)).unwrap();
    }

    let r1 = super::sync_post_channels_with_options_impl(
        None,
        Some(true),
        None,
        false,
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .unwrap();
    assert!(r1.errors.is_empty(), "poll1 errors: {:?}", r1.errors);
    assert_eq!(r1.new_wot_handshakes, 1);
    assert_eq!(srv.slot_get_count.load(Ordering::SeqCst), 1);
    assert_eq!(disabled_srv.index_req_count.load(Ordering::SeqCst), 0);

    let pc1 = {
        let mut s = bob_state.service.lock().unwrap();
        super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap()
    };
    let norm_read = format!("{}/d", srv.base_url);
    assert_eq!(
        pc1.read_slot_etags
            .get(&format!("index|{}|{}", norm_read, slot_id))
            .map(String::as_str),
        Some("slot-entry-1")
    );
    assert!(!pc1
        .read_slot_etags
        .contains_key(&format!("index|{}|stale_orphan", norm_read)));
    assert_eq!(
        pc1.read_slot_etags
            .get(&format!("direct|{}||keep_direct", norm_read))
            .map(String::as_str),
        Some("dir-1")
    );

    // Poll 2: index ETag changes (new content elsewhere), but post entry.etag stays identical -> 0 slot GETs!
    *srv.index_etag.lock().unwrap() = "idx-2".to_string();
    let r2 = super::sync_post_channels_with_options_impl(
        None,
        Some(true),
        None,
        false,
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .unwrap();
    assert!(r2.errors.is_empty(), "poll2 errors: {:?}", r2.errors);
    assert_eq!(srv.index_req_count.load(Ordering::SeqCst), 2);
    assert_eq!(
        srv.slot_get_count.load(Ordering::SeqCst),
        1,
        "entry.etag match must skip slot GET completely"
    );
}

#[tokio::test]
async fn wave5_inbox_retry_later_does_not_commit_index_or_slot_etags() {
    let dir_guard = TempDirGuard(temp_test_dir("wave5_inbox_retry_later"));
    let password = "TestPassword123!";
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let charlie_state = create_test_state(setup_test_app(
        &dir_guard.0.join("charlie"),
        "Charlie",
        crate::test_support::CHARLIE_PHRASE,
        password,
    ));
    let bob_did = wallet_user_id(&bob_state);
    let charlie_did = wallet_user_id(&charlie_state);
    let drop_pk = crate::test_support::test_ed25519_pub_hex(0x57);
    let (slot_id, hs_bytes) = build_charlie_handshake_slot(
        &charlie_state,
        &charlie_did,
        &bob_state,
        &bob_did,
        password,
        &drop_pk,
    );
    let srv = spawn_entry_etag_mock_server(slot_id.clone(), hs_bytes).await;
    let desc = FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", srv.base_url),
        read_url: format!("{}/d", srv.base_url),
        drop_pub: drop_pk,
        status: "active".to_string(),
        ..Default::default()
    };
    save_test_contact(
        &bob_state,
        &charlie_did,
        "Charlie",
        None,
        vec![desc],
        password,
    );

    // Fill pending_wot_handshakes to limit (50) so handle_trust_assertion returns RetryLater
    {
        let mut s = bob_state.service.lock().unwrap();
        let mut ps = super::load_post_state_with_service(&mut s, Some(password)).unwrap();
        for i in 0..50 {
            ps.pending_wot_handshakes
                .push(crate::models::FrontendPendingWotHandshake {
                    msg_id: format!("dummy-{}", i),
                    sender_did: bob_did.clone(),
                    sender_name: None,
                    proposed_level: 1,
                    reply_requested: false,
                    created_at: 1_700_000_000,
                });
        }
        super::save_post_state_with_service(&bob_state, &mut s, &ps, Some(password)).unwrap();
    }

    let r1 = super::sync_post_channels_with_options_impl(
        None,
        Some(true),
        None,
        false,
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .unwrap();
    assert_eq!(r1.new_wot_handshakes, 0);
    let pc_after = {
        let mut s = bob_state.service.lock().unwrap();
        super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap()
    };
    let norm_read = format!("{}/d", srv.base_url);
    assert!(
        !pc_after.read_index_etags.contains_key(&norm_read),
        "RetryLater must not commit index ETag"
    );
    assert!(
        !pc_after
            .read_slot_etags
            .contains_key(&format!("index|{}|{}", norm_read, slot_id)),
        "RetryLater must not commit slot ETag"
    );
    assert!(pc_after.last_senders_fingerprint.is_none());
}

#[test]
fn get_post_inbox_summary_excludes_undeposited_offline_outbox_entries() {
    let dir_guard = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
        "post_inbox_summary_deposited_filter",
    ));
    let password = "TestPassword123!";
    let svc = crate::test_support::setup_test_app(
        &dir_guard.0.join("wallet"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let bob_svc = crate::test_support::setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        crate::test_support::BOB_PHRASE,
        password,
    );
    let bob_did = bob_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let state = crate::test_support::create_test_state(svc);
    let mut ps = super::StoredPostState::default();
    ps.outbox_entries.push(crate::state::PostOutboxEntry {
        msg_id: "offline-only-1".to_string(),
        recipient_did: bob_did.clone(),
        tag16_hex: "01010101010101010101010101010101".to_string(),
        bundle_id: Some("bundle-offline".to_string()),
        message_class: crate::state::OutboxMessageClass::ValueTransfer,
        entry: humoco_market::PostBoxEntry {
            msg_nonce: [1u8; 24],
            tag16: [1u8; 16],
            ciphertext: vec![1, 2, 3],
        },
        created_at: 1_760_000_000,
        deposited_server_count: 0,
    });
    ps.outbox_entries.push(crate::state::PostOutboxEntry {
        msg_id: "deposited-1".to_string(),
        recipient_did: bob_did,
        tag16_hex: "02020202020202020202020202020202".to_string(),
        bundle_id: Some("bundle-deposited".to_string()),
        message_class: crate::state::OutboxMessageClass::ValueTransfer,
        entry: humoco_market::PostBoxEntry {
            msg_nonce: [2u8; 24],
            tag16: [2u8; 16],
            ciphertext: vec![4, 5, 6],
        },
        created_at: 1_760_000_001,
        deposited_server_count: 1,
    });
    super::save_post_state(&state, &ps, Some(password)).unwrap();

    let summary = super::get_post_inbox_summary_impl(Some(password.to_string()), &state).unwrap();
    assert_eq!(
        summary.unacknowledged_payments,
        vec!["bundle-deposited".to_string()],
        "Only outbox entries uploaded to at least one sync server may appear as waiting in sync service"
    );
}

#[tokio::test]
async fn flush_post_slots_reprobes_and_retries_after_http_413_and_reports_payload_too_large() {
    let dir_guard = TempDirGuard(temp_test_dir("post_outbox_413_reprobe"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, password);
    let (bob_did, bob_pk) = bob_svc
        .with_wallet_and_identity(|w, id| (w.get_user_id().to_string(), id.public_key))
        .unwrap();

    let server = MockSyncServer::start("d-alice".to_string(), ADMIN_A.to_string()).await;
    let (_write_url, _saved) = setup_test_sync(&server, DROP_PUB_A, password, &alice_state).await;

    let signing_ctx = load_post_signing_context(&alice_state, Some(password)).unwrap();
    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    let session = alice_state.begin_session_op().unwrap();

    // Prime the channel_max_bytes cache with default 524_288 from MockSyncServer HEAD.
    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &bob_did,
        &bob_pk,
        "msg-prime".to_string(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        vec![0u8; 64],
        1_700_000_001,
    )
    .unwrap();
    let prime_res = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(
        prime_res.deposited_to, 1,
        "prime errors: {:?}",
        prime_res.errors
    );
    post_state.outbox_entries.clear();

    // Server lowers its post channel cap to 25_000 B while client cache still thinks 524_288 B.
    server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("post".to_string(), 25_000);
    let heads_before_413 = *server.head_count.lock().unwrap();

    for (msg_id, fill, ts) in [
        ("msg-16k-tier-a", vec![1u8; 5_000], 1_700_000_010u64),
        ("msg-16k-tier-b", vec![2u8; 5_000], 1_700_000_020u64),
    ] {
        enqueue_post_envelope(
            &mut post_state,
            &signing_ctx.identity.user_id,
            &signing_ctx.sync_ctx.my_ed_sk,
            &bob_did,
            &bob_pk,
            msg_id.to_string(),
            None,
            crate::state::OutboxMessageClass::Control,
            &signing_ctx.own_reply_syncs,
            fill,
            ts,
        )
        .unwrap();
    }
    let tag_a = post_state.outbox_entries[0].entry.tag16;
    let tag_b = post_state.outbox_entries[1].entry.tag16;

    let outcome = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(
        outcome.deposited_to, 1,
        "413 recovery errors: {:?}",
        outcome.errors
    );
    assert!(outcome.errors.is_empty());
    assert!(outcome.uploaded_counts_by_tag.contains_key(&tag_a));
    assert!(outcome.deferred_tags.contains(&tag_b));
    assert!(
        *server.head_count.lock().unwrap() > heads_before_413,
        "Expected cache invalidation to trigger a HEAD re-probe after HTTP 413"
    );
    {
        let slots = server.slots.lock().unwrap();
        let stored_blob = slots.values().next().expect("repacked slot uploaded");
        assert!(stored_blob.len() <= 25_000);
    }

    // Single entry exceeding the probed 25_000 B cap must report error.sync.payloadTooLarge cleanly.
    post_state.outbox_entries.clear();
    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &bob_did,
        &bob_pk,
        "msg-30k-oversized".to_string(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        vec![9u8; 30_000],
        1_700_000_030,
    )
    .unwrap();
    let heads_before_oversized = *server.head_count.lock().unwrap();
    let oversized_res = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(oversized_res.deposited_to, 0);
    assert_eq!(
        oversized_res.errors,
        vec!["error.sync.payloadTooLarge".to_string()],
        "Single oversized outbox entry must map to error.sync.payloadTooLarge"
    );
    assert_eq!(
        *server.head_count.lock().unwrap(),
        heads_before_oversized,
        "Cached channel limit should avoid redundant HEAD probe before detecting oversized entry"
    );
}

#[tokio::test]
async fn flush_post_slots_suppresses_payload_too_large_error_when_another_target_succeeds() {
    let dir_guard = TempDirGuard(temp_test_dir("post_outbox_413_multi_drop"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, password);
    let (bob_did, bob_pk) = bob_svc
        .with_wallet_and_identity(|w, id| (w.get_user_id().to_string(), id.public_key))
        .unwrap();

    let small_server = MockSyncServer::start("d-small".to_string(), ADMIN_A.to_string()).await;
    small_server
        .channel_max_bytes
        .lock()
        .unwrap()
        .insert("post".to_string(), 25_000);
    let large_server = MockSyncServer::start("d-large".to_string(), ADMIN_B.to_string()).await;

    let (_small_url, _) = setup_test_sync(&small_server, DROP_PUB_A, password, &alice_state).await;
    let (_large_url, _) = setup_test_sync(&large_server, DROP_PUB_B, password, &alice_state).await;

    let signing_ctx = load_post_signing_context(&alice_state, Some(password)).unwrap();
    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    let session = alice_state.begin_session_op().unwrap();

    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &bob_did,
        &bob_pk,
        "msg-30k-delivered-elsewhere".to_string(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        vec![9u8; 30_000],
        1_700_000_050,
    )
    .unwrap();
    let tag = post_state.outbox_entries[0].entry.tag16;

    let outcome = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(outcome.deposited_to, 1);
    assert_eq!(outcome.uploaded_counts_by_tag.get(&tag), Some(&1));
    assert!(
        outcome.errors.is_empty(),
        "Expected payloadTooLarge error to be suppressed when another target deposited the entry, got {:?}",
        outcome.errors
    );
    assert!(small_server.slots.lock().unwrap().is_empty());
    assert_eq!(large_server.slots.lock().unwrap().len(), 1);
}

#[test]
fn enqueue_post_envelope_oversized_maps_to_post_payload_too_large_code() {
    let sk = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
    let pk = sk.verifying_key();
    let did = human_money_core::services::crypto::create_user_id(&pk).unwrap();
    let mut post_state = StoredPostState::default();

    let err = enqueue_post_envelope(
        &mut post_state,
        &did,
        &sk,
        &did,
        &pk,
        "oversized-post".to_string(),
        Some("bundle-1".to_string()),
        crate::state::OutboxMessageClass::ValueTransfer,
        &[],
        vec![7u8; humoco_market::POST_BOX_MAX_TIER_BYTES + 1],
        1_700_000_000,
    )
    .expect_err("Envelope above POST_BOX_MAX_TIER_BYTES must fail");

    assert_eq!(err.code, "error.post.payloadTooLarge");
    assert_eq!(
        crate::services::post_service::format_post_deposit_error(err),
        "error.post.payloadTooLarge"
    );
}

#[tokio::test]
async fn sync_post_channels_no_sync_targets_keeps_poll_cache_last_poll_at_none() {
    let dir_guard = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
        "post_no_sync_poll_cache_none",
    ));
    let password = "TestPassword123!";
    let bob_state = crate::test_support::create_test_state(crate::test_support::setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        crate::test_support::BOB_PHRASE,
        password,
    ));

    let res = sync_post_channels_impl(None, None, None, Some(password.to_string()), &bob_state)
        .await
        .expect("sync_post_channels_impl with no syncs should succeed cleanly");
    assert_eq!(res.polled_syncs, 0);
    assert_eq!(res.uploaded_to, 0);

    let mut s = bob_state.service.lock().unwrap();
    let poll_cache = super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap();
    assert_eq!(poll_cache.last_poll_at, None);

    let notices: crate::models::StoredAppNotices = crate::state::load_store_or_default(
        &mut s,
        crate::state::STORE_APP_NOTICES,
        Some(password),
    )
    .unwrap();
    assert_eq!(notices.last_sync_at, None);
}

#[test]
fn plan06_seed_recovery_initializes_epoch_one_vs_fresh_epoch_zero() {
    let dir_guard = TempDirGuard(temp_test_dir("plan06_epoch_origin"));
    let pw = "MasterPass123!";

    let mut fresh =
        human_money_core::app_service::AppService::new(&dir_guard.0.join("fresh")).unwrap();
    fresh
        .create_profile(
            "Bob Fresh",
            BOB_PHRASE,
            None,
            pw,
            human_money_core::MnemonicLanguage::English,
            "dev-fresh".into(),
            true,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
    assert_eq!(fresh.get_current_seal().unwrap().unwrap().payload.epoch, 0);

    let mut recovered =
        human_money_core::app_service::AppService::new(&dir_guard.0.join("rec")).unwrap();
    recovered
        .create_profile(
            "Bob Rec",
            BOB_PHRASE,
            None,
            pw,
            human_money_core::MnemonicLanguage::English,
            "dev-rec".into(),
            true,
            human_money_core::ProfileCreationOrigin::SeedOnlyRecovery,
        )
        .unwrap();
    assert_eq!(
        recovered.get_current_seal().unwrap().unwrap().payload.epoch,
        1
    );
}

#[tokio::test]
async fn sync_post_channels_unreachable_target_does_not_advance_last_poll_or_notices_last_sync_at()
{
    let dir_guard = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
        "post_unreachable_target_no_ts",
    ));
    let password = "TestPassword123!";
    let bob_state = crate::test_support::create_test_state(crate::test_support::setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        crate::test_support::BOB_PHRASE,
        password,
    ));

    let closed_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);

    {
        let mut s = bob_state.service.lock().unwrap();
        bob_state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.public_syncs.push(crate::settings::StoredPublicSync {
                    write_url: format!("http://127.0.0.1:{closed_port}/sync.php"),
                    read_url: format!("http://127.0.0.1:{closed_port}/data"),
                    drop_pub: DROP_PUB_B.to_string(),
                    access_pubkey: ADMIN_B.to_string(),
                    enabled: true,
                    authorized_channels: vec!["post".to_string()],
                    ..Default::default()
                });
            })
            .unwrap();
    }

    let res = sync_post_channels_impl(None, None, None, Some(password.to_string()), &bob_state)
        .await
        .expect("sync_post_channels_impl should degrade cleanly on unreachable server");
    assert!(res.polled_syncs > 0);
    assert_eq!(res.uploaded_to, 0);
    assert!(!res.errors.is_empty());

    let mut s = bob_state.service.lock().unwrap();
    let poll_cache = super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap();
    assert_eq!(poll_cache.last_poll_at, None);

    let notices: crate::models::StoredAppNotices = crate::state::load_store_or_default(
        &mut s,
        crate::state::STORE_APP_NOTICES,
        Some(password),
    )
    .unwrap();
    assert_eq!(notices.last_sync_at, None);
}

#[tokio::test]
async fn plan06_force_accept_tolerance_requires_full_mode_in_post_and_transfer() {
    let dir_guard = TempDirGuard(temp_test_dir("plan06_app_full_mode"));
    let master_pw = "MasterPass123!";
    let pin = "654321";

    let mut svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, master_pw);
    svc.enable_secondary_auth(master_pw, pin, human_money_core::SecondaryScope::DailyPay)
        .unwrap();
    let folder = svc.list_profiles().unwrap()[0].folder_name.clone();
    svc.logout();
    svc.login_with_secondary(&folder, pin, false, "device-drops-test".into())
        .unwrap();

    let state = create_test_state(svc);
    // 1. receive_bundle_impl with force_accept = true MUST reject DailyPay session with insufficientAccessMode
    let recv_err = crate::services::transfer_service::receive_bundle_impl(
        None,
        vec![1, 2, 3],
        HashMap::new(),
        Some(pin.to_string()),
        true,
        Some(crate::models::ReceiveCommitMode::ForceTrustOffline),
        None,
        &state,
    )
    .await
    .unwrap_err();
    assert_eq!(
        recv_err.code, "error.auth.insufficientAccessMode",
        "receive_bundle(force_accept=true) under DailyPay must fail closed: {recv_err:?}"
    );

    // 2. confirm_pending_post_payment_impl MUST reject DailyPay session with insufficientAccessMode
    let post_err = super::inbox_poller::confirm_pending_post_payment_impl(
        None,
        "msg-nonexistent".to_string(),
        Some(pin.to_string()),
        &state,
    )
    .await
    .unwrap_err();
    assert_eq!(
        post_err.code, "error.auth.insufficientAccessMode",
        "confirm_pending_post_payment under DailyPay must fail closed: {post_err:?}"
    );
}

#[tokio::test]
async fn pending_auth_public_sync_with_empty_access_pubkey_is_skipped_without_poll_errors() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let dir_guard = TempDirGuard(temp_test_dir("post_skip_pending_auth"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = Vec::new();
            let mut tmp = [0u8; 8192];
            let mut expected_total = None;
            loop {
                let n = stream.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if expected_total.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..pos]);
                        let cl = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.trim()
                                    .eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        expected_total = Some(pos + 4 + cl);
                    }
                }
                if let Some(tot) = expected_total {
                    if buf.len() >= tot {
                        break;
                    }
                }
            }
            let req = String::from_utf8_lossy(&buf);
            let first = req.lines().next().unwrap_or("");
            let resp = if first.starts_with("PUT ") || first.starts_with("POST ") {
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"post-v1\"\r\nContent-Length: 15\r\n\r\n{\"status\":\"ok\"}"
            } else {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"
            };
            stream.write_all(resp.as_bytes()).await.unwrap();
        }
    });

    let base_url = format!("http://127.0.0.1:{port}");
    let drop_pk = crate::test_support::test_ed25519_pub_hex(0x62);
    let active_sync = crate::settings::StoredPublicSync {
        write_url: format!("{base_url}/sync.php"),
        read_url: format!("{base_url}/d"),
        drop_pub: drop_pk.clone(),
        register_url: None,
        access_pubkey: "c".repeat(64),
        enabled: true,
        authorized_channels: vec!["post".to_string()],
        status: "active".to_string(),
        sunset_at: None,
        revocation_reason: None,
        replacement: None,
        ..Default::default()
    };
    let pending_empty_pk = crate::settings::StoredPublicSync {
        write_url: "https://pending-empty.example/sync.php".to_string(),
        read_url: "https://pending-empty.example/d".to_string(),
        drop_pub: drop_pk.clone(),
        register_url: None,
        access_pubkey: String::new(),
        enabled: true,
        authorized_channels: vec!["post".to_string()],
        status: "pending_auth".to_string(),
        sunset_at: None,
        revocation_reason: None,
        replacement: None,
        ..Default::default()
    };
    let pending_with_pk = crate::settings::StoredPublicSync {
        write_url: "https://pending-pk.example/sync.php".to_string(),
        read_url: "https://pending-pk.example/d".to_string(),
        drop_pub: drop_pk,
        register_url: None,
        access_pubkey: "d".repeat(64),
        enabled: true,
        authorized_channels: vec!["post".to_string()],
        status: "pending_auth".to_string(),
        sunset_at: None,
        revocation_reason: None,
        replacement: None,
        ..Default::default()
    };
    {
        let mut s = alice_state.lock_service().unwrap();
        let policy = crate::settings::SecurityPolicy {
            public_syncs: vec![active_sync, pending_empty_pk, pending_with_pk],
            ..Default::default()
        };
        alice_state
            .save_security_policy(&mut s, policy, Some(password))
            .unwrap();
    }

    let summary =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &alice_state)
            .await
            .unwrap();
    srv.abort();
    assert!(
        summary.errors.is_empty(),
        "pending_auth syncs must be skipped without invalid-slot poll errors: {:?}",
        summary.errors
    );
    assert_eq!(
        summary.polled_syncs, 1,
        "only the 1 active public sync should be polled"
    );
}

#[tokio::test]
async fn displaced_public_sync_stops_inbox_polling_and_507_toggles_quota_exceeded_host() {
    let dir_guard =
        crate::services::fs_helpers::TempDirGuard(temp_test_dir("displaced_public_and_507"));
    let dir = &dir_guard.0;
    let password = "MasterSecret99!";
    let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
        dir,
        &human_money_core::test_utils::ACTORS.alice,
        "Alice",
        password,
    );
    svc.unlock_session(password, 600).unwrap();
    let state = crate::test_support::create_test_state(svc);

    let displaced_srv = MockSyncServer::start(
        "d-disp".to_string(),
        crate::test_support::test_ed25519_pub_hex(0x71),
    )
    .await;
    let selected_1 = MockSyncServer::start(
        "d-s1".to_string(),
        crate::test_support::test_ed25519_pub_hex(0x72),
    )
    .await;
    let selected_2 = MockSyncServer::start(
        "d-s2".to_string(),
        crate::test_support::test_ed25519_pub_hex(0x73),
    )
    .await;
    let selected_3 = MockSyncServer::start(
        "d-s3".to_string(),
        crate::test_support::test_ed25519_pub_hex(0x74),
    )
    .await;

    let displaced_write = format!("{}/sync.php", displaced_srv.base_url);
    let make_sel = |srv: &MockSyncServer, pub_hex: String| crate::models::FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", srv.base_url),
        read_url: format!("{}/{}", srv.base_url, srv.data_dir),
        drop_pub: pub_hex,
        status: "active".to_string(),
        ..Default::default()
    };
    let pub_starter = crate::settings::StoredPublicSync {
        write_url: displaced_write.clone(),
        read_url: format!("{}/{}", displaced_srv.base_url, displaced_srv.data_dir),
        drop_pub: crate::test_support::test_ed25519_pub_hex(0x71),
        access_pubkey: "e".repeat(64),
        enabled: true,
        authorized_channels: vec!["post".to_string(), "card".to_string()],
        status: "active".to_string(),
        is_starter_sync: true,
        registration_mode: Some("pow".to_string()),
        backup_ttl_days: Some(90),
        ..Default::default()
    };

    // 1. Positive baseline: with < 3 selected syncs, the public starter sync IS polled.
    {
        let mut s = state.lock_service().unwrap();
        let policy = crate::settings::SecurityPolicy {
            market_selected_syncs: vec![
                make_sel(&selected_1, crate::test_support::test_ed25519_pub_hex(0x72)),
                make_sel(&selected_2, crate::test_support::test_ed25519_pub_hex(0x73)),
            ],
            public_syncs: vec![pub_starter.clone()],
            ..Default::default()
        };
        state
            .save_security_policy(&mut s, policy, Some(password))
            .unwrap();
    }
    let baseline = sync_post_channels_impl(None, None, None, Some(password.to_string()), &state)
        .await
        .unwrap();
    assert_eq!(baseline.polled_syncs, 3);
    assert!(
        *displaced_srv.request_count.lock().unwrap() > 0,
        "Baseline must confirm public starter sync is polled when Top-3 has room"
    );

    // 2. Displaced starter sync must receive ZERO requests once Top-3 selected syncs are full.
    *displaced_srv.request_count.lock().unwrap() = 0;
    {
        let mut s = state.lock_service().unwrap();
        let policy = crate::settings::SecurityPolicy {
            market_selected_syncs: vec![
                make_sel(&selected_1, crate::test_support::test_ed25519_pub_hex(0x72)),
                make_sel(&selected_2, crate::test_support::test_ed25519_pub_hex(0x73)),
                make_sel(&selected_3, crate::test_support::test_ed25519_pub_hex(0x74)),
            ],
            public_syncs: vec![pub_starter.clone()],
            ..Default::default()
        };
        state
            .save_security_policy(&mut s, policy, Some(password))
            .unwrap();
    }

    let res = sync_post_channels_impl(None, None, None, Some(password.to_string()), &state)
        .await
        .unwrap();
    assert_eq!(res.polled_syncs, 3);
    assert_eq!(
        *displaced_srv.request_count.lock().unwrap(),
        0,
        "Displaced public sync must receive 0 HTTP requests once displaced out of Top-3"
    );
}

#[tokio::test]
async fn quota_exceeded_507_is_channel_scoped_and_hides_when_paused() {
    let dir_guard = crate::services::fs_helpers::TempDirGuard(temp_test_dir("quota_507_scoped"));
    let dir = &dir_guard.0;
    let password = "MasterSecret99!";
    let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
        dir,
        &human_money_core::test_utils::ACTORS.alice,
        "Alice",
        password,
    );
    svc.unlock_session(password, 600).unwrap();
    let state = crate::test_support::create_test_state(svc);

    let srv_write = "https://quota-starter.example.org/sync.php".to_string();
    {
        let mut s = state.lock_service().unwrap();
        let policy = crate::settings::SecurityPolicy {
            public_syncs: vec![crate::settings::StoredPublicSync {
                write_url: srv_write.clone(),
                read_url: "https://quota-starter.example.org/d".to_string(),
                drop_pub: crate::test_support::test_ed25519_pub_hex(0x75),
                access_pubkey: "e".repeat(64),
                enabled: true,
                authorized_channels: vec!["post".to_string(), "backup".to_string()],
                status: "active".to_string(),
                is_starter_sync: true,
                registration_mode: Some("pow".to_string()),
                backup_ttl_days: Some(90),
                ..Default::default()
            }],
            ..Default::default()
        };
        state
            .save_security_policy(&mut s, policy, Some(password))
            .unwrap();
    }

    let err_507 = crate::sync_client::SyncClientError::HttpStatus {
        status: 507,
        retry_after_secs: None,
        context: "uploading".to_string(),
        snippet: "quota exceeded".to_string(),
    };
    assert_eq!(
        state.record_origin_cooldown_for_channel_error(&srv_write, "backup", &err_507),
        None
    );
    // Small post Saved PUT must NOT clear backup 507.
    state.update_sync_quota_exceeded(&srv_write, "post", false);
    let ov1 = crate::services::sync_engine::get_sync_overview_status_impl(
        Some(password.to_string()),
        &state,
    )
    .unwrap();
    assert_eq!(
        ov1.quota_exceeded_hosts,
        vec!["quota-starter.example.org".to_string()]
    );
    assert!(ov1.is_starter_only);

    // Pausing hides the warning immediately until re-enabled.
    {
        let mut s = state.lock_service().unwrap();
        let mut policy = state
            .get_or_load_security_policy(&mut s, Some(password))
            .unwrap();
        policy
            .disabled_sync_urls
            .insert(crate::services::common::normalize_sync_url(&srv_write));
        state
            .save_security_policy(&mut s, policy, Some(password))
            .unwrap();
    }
    let ov_paused = crate::services::sync_engine::get_sync_overview_status_impl(
        Some(password.to_string()),
        &state,
    )
    .unwrap();
    assert!(ov_paused.quota_exceeded_hosts.is_empty());

    {
        let mut s = state.lock_service().unwrap();
        let mut policy = state
            .get_or_load_security_policy(&mut s, Some(password))
            .unwrap();
        policy.disabled_sync_urls.clear();
        state
            .save_security_policy(&mut s, policy, Some(password))
            .unwrap();
    }
    let ov_unpaused = crate::services::sync_engine::get_sync_overview_status_impl(
        Some(password.to_string()),
        &state,
    )
    .unwrap();
    assert_eq!(
        ov_unpaused.quota_exceeded_hosts,
        vec!["quota-starter.example.org".to_string()]
    );

    // Clearing the failing "backup" channel itself clears the host warning.
    state.update_sync_quota_exceeded(&srv_write, "backup", false);
    let ov2 = crate::services::sync_engine::get_sync_overview_status_impl(
        Some(password.to_string()),
        &state,
    )
    .unwrap();
    assert!(ov2.quota_exceeded_hosts.is_empty());
}

async fn setup_m4a_sender_recipient(
    dir_root: &std::path::Path,
    pw: &str,
) -> (
    AppState,
    AppState,
    String,
    human_money_core::UserIdentity,
    ed25519_dalek::SigningKey,
    String,
    ed25519_dalek::VerifyingKey,
    MockSyncServer,
) {
    let alice_state = create_test_state(setup_test_app(
        &dir_root.join("alice"),
        "Alice",
        ALICE_PHRASE,
        pw,
    ));
    let bob_state = create_test_state(setup_test_app(&dir_root.join("bob"), "Bob", BOB_PHRASE, pw));
    let (alice_did, alice_id, alice_sk) = alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| (id.user_id.clone(), id.clone(), id.signing_key.clone()))
        .unwrap();
    let bob_did = wallet_user_id(&bob_state);
    let bob_pk = human_money_core::crypto::get_pubkey_from_user_id(&bob_did).unwrap();
    let server = MockSyncServer::start(DROP_PUB_A.to_string(), ADMIN_A.to_string()).await;
    let (write_url, alice_info) = setup_test_sync(&server, DROP_PUB_A, pw, &alice_state).await;
    let (_, bob_info) = setup_test_sync(&server, DROP_PUB_A, pw, &bob_state).await;
    assert!(!bob_info.access_pubkey.is_empty());
    save_test_contact(
        &bob_state,
        &alice_did,
        "Alice",
        Some(1),
        vec![make_sync_desc(
            &write_url,
            &server,
            DROP_PUB_A,
            &alice_info.access_pubkey,
        )],
        pw,
    );
    save_test_contact(&alice_state, &bob_did, "Bob", Some(1), vec![], pw);
    (
        alice_state,
        bob_state,
        alice_did,
        alice_id,
        alice_sk,
        bob_did,
        bob_pk,
        server,
    )
}

#[tokio::test]
async fn m4a_junk_and_spoofed_signing_requests_drop_without_ack() {
    use human_money_core::models::secure_container::{
        ContainerConfig, PayloadType, PrivacyMode, SecureContainer,
    };

    let dir_guard = TempDirGuard(temp_test_dir("m4a_junk_spoof"));
    let pw = "TestPassword123!";
    let (alice_state, bob_state, alice_did, alice_id, alice_sk, bob_did, bob_pk, server) =
        setup_m4a_sender_recipient(&dir_guard.0, pw).await;
    let carol_state = create_test_state(
        human_money_core::test_utils::setup_service_with_profile(
            &dir_guard.0.join("carol"),
            &human_money_core::test_utils::ACTORS.charlie,
            "Carol",
            pw,
        )
        .0,
    );
    let carol_lid =
        create_freetaler_voucher(&carol_state, &wallet_user_id(&carol_state), "10", None, pw);
    let carol_req = carol_state
        .service
        .lock()
        .unwrap()
        .create_signing_request_bundle(
            &carol_lid,
            ContainerConfig::TargetDid(bob_did.clone(), PrivacyMode::TrialDecryption),
            None,
            Some(pw),
        )
        .unwrap();
    let carol_bundle = bob_state
        .service
        .lock()
        .unwrap()
        .open_voucher_signing_request(&carol_req, Some(pw))
        .unwrap();
    let seal_container = |payload: &[u8]| {
        serde_json::to_vec(
            &SecureContainer::seal(
                &alice_id,
                &ContainerConfig::TargetDid(bob_did.clone(), PrivacyMode::TrialDecryption),
                payload,
                PayloadType::VoucherForSigning,
            )
            .unwrap(),
        )
        .unwrap()
    };
    let alice_sealed_carol = seal_container(&serde_json::to_vec(&carol_bundle).unwrap());
    let junk_req = seal_container(br#"{"not":"a-signing-request"}"#);
    let now = crate::sync_client::current_unix_timestamp();
    let boxes = vec![
        seal_post_box(
            &alice_sk,
            &bob_pk,
            &PostEnvelope::new("spoof-req", alice_did.clone(), now, vec![], carol_req),
        )
        .unwrap(),
        seal_post_box(
            &alice_sk,
            &bob_pk,
            &PostEnvelope::new(
                "spoof-inner",
                alice_did.clone(),
                now,
                vec![],
                alice_sealed_carol,
            ),
        )
        .unwrap(),
        seal_post_box(
            &alice_sk,
            &bob_pk,
            &PostEnvelope::new("junk-req", alice_did.clone(), now, vec![], junk_req),
        )
        .unwrap(),
    ];
    insert_packed_post_slot(&alice_state, &server, &boxes, pw);

    let res = sync_post_channels_impl(None, None, None, Some(pw.to_string()), &bob_state)
        .await
        .unwrap();
    assert_eq!(res.new_sign_requests, 0);
    let bob_ps = load_post_state(&bob_state, Some(pw)).unwrap();
    assert!(bob_ps.pending_sign_requests.is_empty());
    assert!(
        bob_ps.outbox_entries.is_empty(),
        "no ACKs for dropped junk/spoof"
    );
    assert!(bob_ps.processed_msg_ids.contains_key(
        &crate::services::post_service::scoped_processed_msg_key(&alice_did, "spoof-inner")
    ));
    assert!(bob_ps.processed_msg_ids.contains_key(
        &crate::services::post_service::scoped_processed_msg_key(&alice_did, "junk-req")
    ));
}

#[tokio::test]
async fn m4a_per_sender_signing_request_cap_stops_at_four() {
    use human_money_core::models::secure_container::{ContainerConfig, PrivacyMode};

    let dir_guard = TempDirGuard(temp_test_dir("m4a_cap_four"));
    let pw = "TestPassword123!";
    let (alice_state, bob_state, alice_did, _alice_id, alice_sk, bob_did, bob_pk, server) =
        setup_m4a_sender_recipient(&dir_guard.0, pw).await;
    let now = crate::sync_client::current_unix_timestamp();
    let mut boxes = Vec::new();
    for i in 0..5usize {
        let lid = create_freetaler_voucher(&alice_state, &alice_did, "20", None, pw);
        let bytes = alice_state
            .service
            .lock()
            .unwrap()
            .create_signing_request_bundle(
                &lid,
                ContainerConfig::TargetDid(bob_did.clone(), PrivacyMode::TrialDecryption),
                None,
                Some(pw),
            )
            .unwrap();
        boxes.push(
            seal_post_box(
                &alice_sk,
                &bob_pk,
                &PostEnvelope::new(
                    format!("valid-req-{i}"),
                    alice_did.clone(),
                    now,
                    vec![],
                    bytes,
                ),
            )
            .unwrap(),
        );
    }
    insert_packed_post_slot(&alice_state, &server, &boxes, pw);

    let res = sync_post_channels_impl(None, None, None, Some(pw.to_string()), &bob_state)
        .await
        .unwrap();
    assert_eq!(res.new_sign_requests, 4, "per-sender cap must stop at 4");
    let bob_ps = load_post_state(&bob_state, Some(pw)).unwrap();
    assert_eq!(bob_ps.pending_sign_requests.len(), 4);
    assert_eq!(bob_ps.outbox_entries.len(), 4);
}

#[test]
fn m4b_concurrent_pending_payment_requests_add_and_dismiss_survive_merge() {
    let dir_guard = TempDirGuard(temp_test_dir("m4b_payment_req_merge"));
    let pw = "TestPassword123!";
    let state = create_test_state(setup_test_app(&dir_guard.0, "Alice", ALICE_PHRASE, pw));
    let sender = wallet_user_id(&state);
    let make_req = |id: &str| crate::models::FrontendPendingPaymentRequest {
        msg_id: id.to_string(),
        request_id: id.to_string(),
        sender_did: sender.clone(),
        sender_name: None,
        created_at: 100,
        name: None,
        standard_uuid: None,
        standard_name: None,
        unit: None,
        amount: None,
        note: None,
        is_test: Some(true),
        geo: vec![],
        ephemeral_wot_list: None,
    };

    let baseline = StoredPostState {
        pending_payment_requests: vec![make_req("req-keep"), make_req("req-dismiss")],
        ..Default::default()
    };
    let latest = StoredPostState {
        pending_payment_requests: vec![
            make_req("req-keep"),
            make_req("req-dismiss"),
            make_req("req-concurrent"),
        ],
        ..Default::default()
    };
    let mut working = StoredPostState {
        pending_payment_requests: vec![make_req("req-keep")],
        ..Default::default()
    };
    {
        let mut s = state.lock_service().unwrap();
        crate::state::save_store(&mut s, crate::state::STORE_POST_STATE, &latest, Some(pw))
            .unwrap();
        merge_post_state_with_service(&mut s, &baseline, &mut working, Some(pw)).unwrap();
    }
    let ids: Vec<&str> = working
        .pending_payment_requests
        .iter()
        .map(|r| r.msg_id.as_str())
        .collect();
    assert_eq!(ids, vec!["req-keep", "req-concurrent"]);
}

fn load_app_notices_for_test(
    state: &AppState,
    password: &str,
) -> Vec<crate::models::FrontendAppNotice> {
    let mut s = state.lock_service().unwrap();
    crate::state::load_store_or_default(&mut s, crate::state::STORE_APP_NOTICES, Some(password))
        .unwrap()
        .notices
}

fn load_message_notices_for_test(
    state: &AppState,
    password: &str,
) -> Vec<crate::models::FrontendAppNotice> {
    load_app_notices_for_test(state, password)
        .into_iter()
        .filter(|n| n.kind == "message")
        .collect()
}

#[tokio::test]
async fn test_multi_thread_post_notices_reconcile_per_thread_and_on_reply() {
    let dir_guard = TempDirGuard(temp_test_dir("multi_thread_notice_reconcile"));
    let password = "TestPassword123!";
    let fix = setup_two_party_sync_fixture(&dir_guard.0, password, Some(1), true).await;

    let ad_thread = start_message_thread_via_post_impl(
        fix.bob_did.clone(),
        FrontendThreadContext::Ad {
            ad_id: "0123456789abcdef".to_string(),
            ad_title: "Honey".to_string(),
        },
        "Thread one question".to_string(),
        fix.bob_syncs.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    let direct_thread = start_message_thread_via_post_impl(
        fix.bob_did.clone(),
        FrontendThreadContext::Direct,
        "Thread two direct message".to_string(),
        fix.bob_syncs.clone(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();

    let bob_sync =
        sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
            .await
            .unwrap();
    assert_eq!(bob_sync.new_message_threads, 2);

    let notices_after_sync = load_message_notices_for_test(&fix.bob_state, password);
    assert_eq!(notices_after_sync.len(), 2);
    assert!(notices_after_sync
        .iter()
        .any(|n| n.thread_id.as_deref() == Some(&ad_thread.thread_id) && !n.read));
    assert!(notices_after_sync
        .iter()
        .any(|n| n.thread_id.as_deref() == Some(&direct_thread.thread_id) && !n.read));

    // Marking ad_thread read clears only ad_thread's notice while direct_thread stays unread.
    mark_message_thread_read_impl(
        ad_thread.thread_id.clone(),
        Some(password.to_string()),
        &fix.bob_state,
    )
    .unwrap();
    let notices_after_mark = load_message_notices_for_test(&fix.bob_state, password);
    assert!(
        notices_after_mark
            .iter()
            .find(|n| n.thread_id.as_deref() == Some(&ad_thread.thread_id))
            .unwrap()
            .read
    );
    assert!(
        !notices_after_mark
            .iter()
            .find(|n| n.thread_id.as_deref() == Some(&direct_thread.thread_id))
            .unwrap()
            .read
    );

    // Dismissing direct_thread clears direct_thread's notice too.
    dismiss_message_thread_impl(
        direct_thread.thread_id.clone(),
        Some(password.to_string()),
        &fix.bob_state,
    )
    .unwrap();
    assert!(
        load_message_notices_for_test(&fix.bob_state, password)
            .iter()
            .find(|n| n.thread_id.as_deref() == Some(&direct_thread.thread_id))
            .unwrap()
            .read
    );

    // Replying to a freshly unread thread also clears its bell notice.
    send_thread_reply_via_post_impl(
        ad_thread.thread_id.clone(),
        "Follow-up from Alice".to_string(),
        Some(password.to_string()),
        &fix.alice_state,
    )
    .await
    .unwrap();
    sync_post_channels_impl(None, None, None, Some(password.to_string()), &fix.bob_state)
        .await
        .unwrap();
    send_thread_reply_via_post_impl(
        ad_thread.thread_id.clone(),
        "Reply from Bob".to_string(),
        Some(password.to_string()),
        &fix.bob_state,
    )
    .await
    .unwrap();
    assert!(
        load_message_notices_for_test(&fix.bob_state, password)
            .iter()
            .find(|n| n.thread_id.as_deref() == Some(&ad_thread.thread_id))
            .unwrap()
            .read
    );
}

#[tokio::test]
async fn post_412_merge_succeeds_against_php_shared_hosting_opaque_get_etag() {
    let dir_guard = TempDirGuard(temp_test_dir("post_412_php_opaque_etag"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let server_a = MockSyncServer::start("d-alice".to_string(), ADMIN_A.to_string()).await;
    server_a
        .static_get_opaque_etags
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (server_a_url, alice_drop) =
        setup_test_sync(&server_a, DROP_PUB_A, password, &alice_state).await;

    let master_seed = alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| id.signing_key.to_bytes())
        .unwrap();
    let dummy_slot =
        humoco_market::encode_post_slot(&master_seed, &[], DROP_POST_MAX_BYTES).unwrap();
    let slot_key = format!("{}.post", alice_drop.access_pubkey);
    let remote_etag = format!("\"{}\"", crate::sync_client::slot_content_etag(&dummy_slot));
    server_a
        .slots
        .lock()
        .unwrap()
        .insert(slot_key.clone(), dummy_slot);
    server_a.etags.lock().unwrap().insert(slot_key, remote_etag);

    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    {
        let mut s = alice_state.service.lock().unwrap();
        let mut poll = super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap();
        poll.slot_etags_by_write_url
            .insert(server_a_url, "\"etag_stale\"".to_string());
        super::save_post_poll_cache_with_service(&alice_state, &mut s, &poll, Some(password))
            .unwrap();
    }

    let session = alice_state.begin_session_op().unwrap();
    let outcome = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(
        outcome.deposited_to, 1,
        "412 merge against PHP opaque GET ETag must succeed: {:?}",
        outcome.errors
    );
    assert!(outcome.errors.is_empty());
}

#[tokio::test]
async fn post_412_merge_uses_if_match_none_when_remote_slot_disappeared() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let dir_guard = TempDirGuard(temp_test_dir("post_412_disappeared_none"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen_if_matches: std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_clone = std::sync::Arc::clone(&seen_if_matches);
    let put_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let put_count_clone = std::sync::Arc::clone(&put_count);
    let drop_pub = crate::test_support::test_ed25519_pub_hex(0x71);
    let drop_pub_srv = drop_pub.clone();

    let srv = tokio::spawn(async move {
        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let read_url = format!("http://127.0.0.1:{}/d", port);
        while let Ok((mut stream, _)) = listener.accept().await {
            let seen = std::sync::Arc::clone(&seen_clone);
            let pcnt = std::sync::Arc::clone(&put_count_clone);
            let (dp, wu, ru) = (drop_pub_srv.clone(), write_url.clone(), read_url.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 262_144];
                let Ok(mut n) = stream.read(&mut buf).await else {
                    return;
                };
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(m) = stream.read(&mut buf[n..]).await else {
                        return;
                    };
                    if m == 0 {
                        break;
                    }
                    n += m;
                }
                let head_end = buf[..n].windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                let first = head.lines().next().unwrap_or("");
                let resp: Vec<u8> = if first.starts_with("GET ") && first.contains("?info") {
                    let body = serde_json::json!({
                        "drop_pub": dp, "write_url": wu, "read_url": ru,
                        "max_user_bytes": 1_048_576, "slot_caps": { "post": 65536 }
                    })
                    .to_string();
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
                } else if first.starts_with("HEAD ") {
                    b"HTTP/1.1 200 OK\r\nX-Drop-Authorized: true\r\nX-Drop-Channels: post\r\nX-Channel-Max-Bytes: 65536\r\nContent-Length: 0\r\n\r\n".to_vec()
                } else if first.starts_with("PUT ") {
                    let im = head.lines().find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("if-match")
                            .then(|| v.trim().to_string())
                    });
                    seen.lock().unwrap().push(im);
                    if pcnt.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                        b"HTTP/1.1 412 Precondition Failed\r\nETag: \"deadbeef\"\r\nContent-Length: 0\r\n\r\n".to_vec()
                    } else {
                        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\n\r\n{\"status\":\"ok\"}".to_vec()
                    }
                } else {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()
                };
                stream.write_all(&resp).await.expect("mock write ok");
            });
        }
    });

    let write_url = format!("http://127.0.0.1:{}/sync.php", port);
    let read_url = format!("http://127.0.0.1:{}/d", port);
    let saved = save_public_sync_impl(
        write_url.clone(),
        read_url,
        drop_pub,
        None,
        true,
        Some(password.to_string()),
        &alice_state,
    )
    .await
    .unwrap();
    assert!(saved.authorized_channels.contains(&"post".to_string()));

    {
        let mut s = alice_state.service.lock().unwrap();
        let mut poll = super::load_post_poll_cache_with_service(&mut s, Some(password)).unwrap();
        poll.slot_etags_by_write_url
            .insert(write_url, "\"stale-tag\"".to_string());
        super::save_post_poll_cache_with_service(&alice_state, &mut s, &poll, Some(password))
            .unwrap();
    }

    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    let session = alice_state.begin_session_op().unwrap();
    let outcome = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(outcome.deposited_to, 1, "errors: {:?}", outcome.errors);
    assert!(outcome.errors.is_empty());
    let recorded = seen_if_matches.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[1].as_deref(), Some("none"));
    srv.abort();
}

#[tokio::test]
async fn inbox_fast_skip_prefers_entry_etag_over_opaque_static_get_etag() {
    use std::sync::atomic::Ordering;
    use tokio::io::AsyncWriteExt;

    let dir_guard = TempDirGuard(temp_test_dir("inbox_opaque_get_fast_skip"));
    let password = "TestPassword123!";
    let bob_state = create_test_state(setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        password,
    ));
    let charlie_state = create_test_state(setup_test_app(
        &dir_guard.0.join("charlie"),
        "Charlie",
        crate::test_support::CHARLIE_PHRASE,
        password,
    ));
    let bob_did = wallet_user_id(&bob_state);
    let charlie_did = wallet_user_id(&charlie_state);
    let drop_pk = crate::test_support::test_ed25519_pub_hex(0x73);
    let (slot_id, hs_bytes) = build_charlie_handshake_slot(
        &charlie_state,
        &charlie_did,
        &bob_state,
        &bob_did,
        password,
        &drop_pk,
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{}", port);
    let index_etag = std::sync::Arc::new(std::sync::Mutex::new("idx-1".to_string()));
    let slot_get_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (ie, sgc, sb, sid) = (
        index_etag.clone(),
        slot_get_count.clone(),
        hs_bytes,
        slot_id.clone(),
    );
    let srv_handle = tokio::spawn(async move {
        let slot_path = format!("/d/{}.post.bin", sid);
        while let Ok((mut stream, _)) = listener.accept().await {
            let (ie, sgc, sb, sp, sid) = (
                ie.clone(),
                sgc.clone(),
                sb.clone(),
                slot_path.clone(),
                sid.clone(),
            );
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let Ok(n) = tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("");
                let resp = if path == "/d/index.json" {
                    let idx = ie.lock().unwrap().clone();
                    let body = serde_json::json!([{
                        "id": sid, "prefix": serde_json::Value::Null, "channel": "post",
                        "mtime": 1_700_000_000u64, "size": sb.len(),
                        "etag": crate::sync_client::slot_content_etag(&sb),
                    }])
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"{}\"\r\nContent-Length: {}\r\n\r\n{}",
                        idx, body.len(), body
                    )
                    .into_bytes()
                } else if path == sp {
                    sgc.fetch_add(1, Ordering::SeqCst);
                    let mut hdr = format!(
                        "HTTP/1.1 200 OK\r\nETag: \"8b4-apache-deadbeef\"\r\nContent-Length: {}\r\n\r\n",
                        sb.len()
                    )
                    .into_bytes();
                    hdr.extend_from_slice(&sb);
                    hdr
                } else if path == "/sync.php" {
                    let body = "{\"ok\":true}";
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .into_bytes()
                } else {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()
                };
                stream.write_all(&resp).await.expect("mock write ok");
            });
        }
    });

    let desc = FrontendSyncDescriptor {
        write_url: format!("{}/sync.php", base_url),
        read_url: format!("{}/d", base_url),
        drop_pub: drop_pk,
        status: "active".to_string(),
        ..Default::default()
    };
    save_test_contact(
        &bob_state,
        &charlie_did,
        "Charlie",
        None,
        vec![desc],
        password,
    );

    let r1 = super::sync_post_channels_with_options_impl(
        None,
        Some(true),
        None,
        false,
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .unwrap();
    assert_eq!(r1.new_wot_handshakes, 1);
    assert_eq!(slot_get_count.load(Ordering::SeqCst), 1);

    *index_etag.lock().unwrap() = "idx-2".to_string();
    let r2 = super::sync_post_channels_with_options_impl(
        None,
        Some(true),
        None,
        false,
        Some(password.to_string()),
        &bob_state,
    )
    .await
    .unwrap();
    assert!(r2.errors.is_empty(), "poll2: {:?}", r2.errors);
    assert_eq!(
        slot_get_count.load(Ordering::SeqCst),
        1,
        "entry.etag must take precedence over Apache GET ETag so Poll 2 skips slot GET"
    );
    srv_handle.abort();
}

#[tokio::test]
async fn flush_post_slots_403_records_write_unauthorized_and_skips_until_cleared() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let dir_guard = TempDirGuard(temp_test_dir("post_outbox_403_cooldown"));
    let password = "TestPassword123!";
    let alice_state = create_test_state(setup_test_app(
        &dir_guard.0.join("alice"),
        "Alice",
        ALICE_PHRASE,
        password,
    ));
    let bob_svc = setup_test_app(&dir_guard.0.join("bob"), "Bob", BOB_PHRASE, password);
    let (bob_did, bob_pk) = bob_svc
        .with_wallet_and_identity(|w, id| (w.get_user_id().to_string(), id.public_key))
        .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let write_url = format!("http://127.0.0.1:{}/sync.php", port);
    let read_url = format!("http://127.0.0.1:{}/d", port);

    let reject_403 = Arc::new(AtomicBool::new(true));
    let put_count = Arc::new(AtomicUsize::new(0));
    let rej_flag = Arc::clone(&reject_403);
    let pc = Arc::clone(&put_count);
    let srv_handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let rej_flag = Arc::clone(&rej_flag);
            let pc = Arc::clone(&pc);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream
                    .read(&mut buf)
                    .await
                    .expect("mock request read must succeed");
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let resp = if first_line.starts_with("HEAD ") {
                    "HTTP/1.1 200 OK\r\nX-Drop-Authorized: true\r\nX-Channel-Max-Bytes: 524288\r\nContent-Length: 0\r\n\r\n".to_string()
                } else if first_line.starts_with("PUT ") {
                    pc.fetch_add(1, Ordering::SeqCst);
                    if rej_flag.load(Ordering::SeqCst) {
                        "HTTP/1.1 403 Forbidden\r\nContent-Length: 43\r\n\r\nForbidden: Pubkey is not an authorized member".to_string()
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}".to_string()
                    }
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_string()
                };
                stream
                    .write_all(resp.as_bytes())
                    .await
                    .expect("mock HTTP write must succeed");
            });
        }
    });

    let desc = FrontendSyncDescriptor {
        write_url: write_url.clone(),
        read_url,
        drop_pub: DROP_PUB_A.to_string(),
        status: "active".to_string(),
        ..Default::default()
    };
    save_test_contact(&alice_state, &bob_did, "Bob", None, vec![desc], password);

    let signing_ctx = load_post_signing_context(&alice_state, Some(password)).unwrap();
    let mut post_state = load_post_state(&alice_state, Some(password)).unwrap();
    let session = alice_state.begin_session_op().unwrap();
    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &bob_did,
        &bob_pk,
        "msg-403-cooldown".to_string(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        vec![1u8; 32],
        1_700_000_001,
    )
    .unwrap();

    // 1. First flush hits HTTP 403 -> returns unauthorized error and records origin write cooldown
    let res1 = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(res1.deposited_to, 0);
    assert_eq!(res1.errors, vec!["error.sync.unauthorized".to_string()]);
    assert_eq!(put_count.load(Ordering::SeqCst), 1);
    assert!(alice_state.is_origin_channel_write_unauthorized(
        &write_url,
        "post",
        std::time::Instant::now()
    ));

    // 2. Second flush skips repeated HTTP PUT traffic while reporting unauthorized instead of silent success
    let res2 = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(put_count.load(Ordering::SeqCst), 1);
    assert_eq!(res2.errors, vec!["error.sync.unauthorized".to_string()]);

    // 3. Clearing the cooldown once authorized allows upload to succeed cleanly (positive baseline)
    reject_403.store(false, Ordering::SeqCst);
    alice_state.clear_write_unauthorized_channel(&write_url, "post");
    let res3 = flush_post_slots_impl(
        &alice_state,
        &session,
        &mut post_state,
        None,
        &[],
        Some(password),
    )
    .await;
    assert_eq!(put_count.load(Ordering::SeqCst), 2);
    assert_eq!(res3.deposited_to, 1);
    assert!(res3.errors.is_empty());

    srv_handle.abort();
}
