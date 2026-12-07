use std::collections::HashMap;

use chrono::{Duration, Utc};
use ed25519_dalek::SigningKey;
use human_money_core::models::profile::PublicProfile;
use human_money_core::models::secure_container::{
    ContainerConfig, PayloadType, PrivacyMode, SecureContainer,
};
use human_money_core::models::voucher::{Transaction, ValueDefinition, Voucher, VoucherStandard};
use human_money_core::services::crypto::{create_user_id, get_hash, sign_ed25519};
use human_money_core::test_utils::{REGULAR_TEST_STANDARD, REGULAR_TEST_STANDARD_TOML};
use human_money_core::wallet::instance::VoucherStatus;

use crate::models::FrontendSyncDescriptor;
use crate::services::balance_service::{build_enriched_voucher_details, compute_creator_balances};
use crate::services::fs_helpers::TempDirGuard;
use crate::services::post_service::{
    dismiss_pending_post_item_impl, get_post_inbox_summary_impl,
    send_payment_request_via_post_impl, sync_post_channels_with_options_impl,
};
use crate::services::sync_engine::{probe_public_sync_impl, save_public_sync_impl};
use crate::services::transfer_service::prepare_transfer_plan_impl;
use crate::test_support::{
    create_test_state, setup_test_app, temp_test_dir, MockSyncServer, ALICE_PHRASE, BOB_PHRASE,
    CHARLIE_PHRASE,
};

const TEST_PW: &str = "TestPassword123!";

struct TestWotSigner<'a> {
    sk: &'a SigningKey,
    did: &'a str,
}

impl humoco_wot::WotSigner for TestWotSigner<'_> {
    fn did(&self) -> &str {
        self.did
    }

    fn sign(&self, payload: &[u8]) -> [u8; 64] {
        sign_ed25519(self.sk, payload).to_bytes()
    }
}

fn actor_identity(seed: u8) -> (SigningKey, String) {
    let sk = SigningKey::from_bytes(&[seed; 32]);
    let did = create_user_id(&sk.verifying_key()).unwrap();
    (sk, did)
}

fn synthetic_voucher(
    voucher_id: &str,
    creator_id: &str,
    holder: &human_money_core::UserIdentity,
    geo: Vec<String>,
    amount: &str,
    valid_until: &str,
    deletable_at: Option<&str>,
) -> Voucher {
    let (std_def, std_hash) = &*REGULAR_TEST_STANDARD;
    let holder_id = holder.user_id.as_str();
    let nonce_bytes = [0x5Au8; 32];
    let nonce_b58 = bs58::encode(nonce_bytes).into_string();
    let mut txs = vec![Transaction {
        t_id: get_hash(format!("init-{}", voucher_id)),
        t_type: "init".to_string(),
        t_time: "2024-01-01T00:00:00Z".to_string(),
        sender_id: Some(creator_id.to_string()),
        recipient_id: creator_id.to_string(),
        amount: amount.to_string(),
        deletable_at: deletable_at.map(str::to_string),
        ..Default::default()
    }];
    if holder_id != creator_id {
        let seed_arr = [0x5Bu8; 32];
        let recv_key = human_money_core::services::crypto::derive_owned_ephemeral_key(
            &holder.signing_key,
            &seed_arr,
        )
        .unwrap();
        let payload = human_money_core::models::voucher::RecipientPayload {
            sender_permanent_did: creator_id.to_string(),
            timestamp: 1_704_153_600,
            next_key_seed: bs58::encode(seed_arr).into_string(),
            input_key_seed: None,
        };
        let guard = human_money_core::services::crypto::encrypt_recipient_payload(
            &serde_json::to_vec(&payload).unwrap(),
            &holder.signing_key.verifying_key(),
        )
        .unwrap();
        txs.push(Transaction {
            t_id: get_hash(format!("tx-{}", voucher_id)),
            prev_hash: txs[0].t_id.clone(),
            t_type: "transfer".to_string(),
            t_time: "2024-01-02T00:00:00Z".to_string(),
            sender_id: Some(creator_id.to_string()),
            recipient_id: holder_id.to_string(),
            amount: amount.to_string(),
            privacy_guard: Some(guard),
            receiver_ephemeral_pub_hash: Some(get_hash(recv_key.verifying_key().to_bytes())),
            receiver_commitment_hash: Some(get_hash(recv_key.commitment_bytes().unwrap())),
            ..Default::default()
        });
    } else {
        let holder_key = human_money_core::services::crypto::derive_holder_ephemeral_key(
            &holder.signing_key,
            &nonce_bytes,
        )
        .unwrap();
        txs[0].receiver_ephemeral_pub_hash = Some(get_hash(holder_key.verifying_key().to_bytes()));
    }
    Voucher {
        schema_version: 1,
        voucher_id: voucher_id.to_string(),
        voucher_nonce: nonce_b58,
        creation_date: "2024-01-01T00:00:00Z".to_string(),
        valid_until: valid_until.to_string(),
        non_redeemable_test_voucher: true,
        voucher_standard: VoucherStandard {
            name: std_def.immutable.identity.name.clone(),
            uuid: std_def.immutable.identity.uuid.clone(),
            standard_definition_hash: std_hash.clone(),
        },
        nominal_value: ValueDefinition {
            amount: amount.to_string(),
            unit: std_def.immutable.blueprint.unit.clone(),
            abbreviation: std_def.immutable.blueprint.abbreviation.clone(),
            description: None,
        },
        creator_profile: PublicProfile {
            id: Some(creator_id.to_string()),
            geo,
            ..Default::default()
        },
        transactions: txs,
        ..Default::default()
    }
}

fn sign_own_wot_sd_jwt(sk: &SigningKey, issuer_did: &str, contacts: Vec<(&str, u8)>) -> String {
    let can_iss = crate::state::canonicalize_did(issuer_did).unwrap();
    let mut reg =
        humoco_wot::TrustRegister::new(&can_iss, humoco_wot::WotPolicy::default()).unwrap();
    let now = crate::sync_client::current_unix_timestamp();
    for (did, lvl) in contacts {
        let can = crate::state::canonicalize_did(did).unwrap();
        reg.set_contact_trust(&can, lvl, 2, now).unwrap();
    }
    reg.sign_own_list(&TestWotSigner { sk, did: &can_iss }, now)
        .unwrap();
    let (pkg, _) = reg
        .prepare_sync_package(None, Some(48_000), true, humoco_wot::SyncScope::OwnListOnly)
        .unwrap();
    assert_eq!(pkg.lists.len(), 1);
    pkg.lists.into_iter().next().unwrap()
}

#[test]
fn prepare_transfer_plan_geo_and_ephemeral_wot_invariants() {
    let dir = TempDirGuard(temp_test_dir("plan_geo_wot"));
    let mut alice_svc = setup_test_app(&dir.0, "Alice", ALICE_PHRASE, TEST_PW);
    alice_svc.unlock_session(TEST_PW, 3600).unwrap();
    let (_charlie_sk, charlie_did) = actor_identity(21);
    let (bob_sk, bob_did) = actor_identity(22);
    let (dave_sk, dave_did) = actor_identity(23);
    let (_eve_sk, eve_did) = actor_identity(24);

    let valid_future = (Utc::now() + Duration::days(300)).to_rfc3339();
    {
        let (w, alice_ident) = alice_svc.get_unlocked_mut_for_test();
        w.add_voucher_instance(
            "lid-eve".into(),
            synthetic_voucher(
                "v-eve",
                &eve_did,
                alice_ident,
                vec!["ezs4".into()],
                "50",
                &valid_future,
                None,
            ),
            VoucherStatus::Active,
        );
        w.add_voucher_instance(
            "lid-charlie-geo".into(),
            synthetic_voucher(
                "v-charlie",
                &charlie_did,
                alice_ident,
                vec!["51.11:10.93:5".into()],
                "50",
                &valid_future,
                None,
            ),
            VoucherStatus::Active,
        );
        w.add_voucher_instance(
            "lid-dave-wot".into(),
            synthetic_voucher(
                "v-dave",
                &dave_did,
                alice_ident,
                vec![],
                "50",
                &valid_future,
                None,
            ),
            VoucherStatus::Active,
        );
    }

    let state = create_test_state(alice_svc);
    let bob_can = crate::state::canonicalize_did(&bob_did).unwrap();
    let std_uuid = REGULAR_TEST_STANDARD.0.immutable.identity.uuid.clone();
    let std_map = HashMap::from([(std_uuid.clone(), REGULAR_TEST_STANDARD_TOML.clone())]);

    let bob_wot_jwt = sign_own_wot_sd_jwt(&bob_sk, &bob_did, vec![(&dave_did, 3)]);
    let dave_wot_jwt = sign_own_wot_sd_jwt(&dave_sk, &dave_did, vec![(&charlie_did, 3)]);

    // 1. Valid ephemeral OwnListOnly JWT from Bob + recipient_geo ["51.11:10.93:5"]
    let plan = prepare_transfer_plan_impl(
        None,
        "50".into(),
        Some(std_uuid.clone()),
        bob_did.clone(),
        Some(true),
        Some(vec!["51.11:10.93:5".into()]),
        Some(bob_wot_jwt),
        Some(std_map.clone()),
        &state,
    )
    .unwrap();
    assert_eq!(plan.selected.len(), 1);
    assert_eq!(plan.selected[0].local_instance_id, "lid-dave-wot");
    assert_eq!(plan.selected[0].breakdown.s_wot, 5100);
    assert_eq!(plan.min_recipient_trust_percent, Some(85));

    // TrustRegister must stay 100% unmodified after ephemeral evaluation
    {
        let mut s = state.service.lock().unwrap();
        let reg = state
            .get_or_load_wot_register(&mut s, Some(TEST_PW))
            .unwrap();
        assert!(
            !reg.raw_list_store.contains_key(&bob_can),
            "Ephemeral payment-request WoT list must never be persisted in TrustRegister"
        );
    }

    // 2. Mismatched iss JWT (Dave's JWT passed for recipient Bob) must yield NO WoT bonus;
    //    geo match ("51.11:10.93:5") selects Charlie cleanly with s_geo == 900.
    //    Legacy geohash tokens ("u0t8") in recipient_geo are sanitized away cleanly.
    let geo_plan = prepare_transfer_plan_impl(
        None,
        "50".into(),
        Some(std_uuid),
        bob_did,
        Some(true),
        Some(vec!["u0t8".into(), "51.11:10.93:5".into()]),
        Some(dave_wot_jwt),
        Some(std_map),
        &state,
    )
    .unwrap();
    assert_eq!(geo_plan.selected.len(), 1);
    assert_eq!(geo_plan.selected[0].local_instance_id, "lid-charlie-geo");
    assert_eq!(geo_plan.selected[0].breakdown.s_wot, 0);
    assert_eq!(geo_plan.selected[0].breakdown.s_geo, 900);
    assert_eq!(geo_plan.min_recipient_trust_percent, None);
}

#[test]
fn prepare_transfer_plan_returns_round_up_options_on_split_and_roundtrips_split_free() {
    let dir = TempDirGuard(temp_test_dir("plan_round_up"));
    let mut alice_svc = setup_test_app(&dir.0, "Alice", ALICE_PHRASE, TEST_PW);
    alice_svc.unlock_session(TEST_PW, 3600).unwrap();
    let (_bob_sk, bob_did) = actor_identity(31);

    let valid_future = (Utc::now() + Duration::days(300)).to_rfc3339();
    {
        let (w, alice_ident) = alice_svc.get_unlocked_mut_for_test();
        for (lid, vid, amt) in [
            ("lid-10a", "v-10a", "10"),
            ("lid-10b", "v-10b", "10"),
            ("lid-22", "v-22", "22"),
        ] {
            w.add_voucher_instance(
                lid.into(),
                synthetic_voucher(vid, &bob_did, alice_ident, vec![], amt, &valid_future, None),
                VoucherStatus::Active,
            );
        }
    }

    let state = create_test_state(alice_svc);
    let std_uuid = REGULAR_TEST_STANDARD.0.immutable.identity.uuid.clone();
    let std_map = HashMap::from([(std_uuid.clone(), REGULAR_TEST_STANDARD_TOML.clone())]);

    let split_plan = prepare_transfer_plan_impl(
        None,
        "18".into(),
        Some(std_uuid.clone()),
        bob_did.clone(),
        Some(true),
        None,
        None,
        Some(std_map.clone()),
        &state,
    )
    .unwrap();
    assert!(split_plan.needs_split);
    assert!(!split_plan.round_up_options.is_empty());
    assert_eq!(split_plan.round_up_options[0].amount, "20");
    assert_eq!(split_plan.round_up_options[0].delta, "2");
    assert_eq!(split_plan.round_up_options[0].voucher_count, 2);

    let rounded_plan = prepare_transfer_plan_impl(
        None,
        split_plan.round_up_options[0].amount.clone(),
        Some(std_uuid),
        bob_did,
        Some(true),
        None,
        None,
        Some(std_map),
        &state,
    )
    .unwrap();
    assert!(!rounded_plan.needs_split);
    assert!(rounded_plan.round_up_options.is_empty());
    assert_eq!(
        rounded_plan.selected.len(),
        split_plan.round_up_options[0].voucher_count
    );
}

async fn setup_post_pay_req_party(
    dir: &std::path::Path,
    name: &str,
    phrase: &str,
    tag: &str,
    admin_hex: &str,
) -> (
    crate::AppState,
    String,
    MockSyncServer,
    FrontendSyncDescriptor,
    String,
) {
    let svc = setup_test_app(dir, name, phrase, TEST_PW);
    let state = create_test_state(svc);
    let did = state
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let srv = MockSyncServer::start(tag.to_string(), admin_hex.to_string()).await;
    let wurl = format!("{}/sync.php", srv.base_url);
    let rurl = format!("{}/{}", srv.base_url, srv.data_dir);
    let info = probe_public_sync_impl(wurl.clone(), Some(TEST_PW.into()), &state)
        .await
        .unwrap();
    srv.members.lock().unwrap().push(info.access_pubkey);
    let saved = save_public_sync_impl(
        wurl.clone(),
        rurl.clone(),
        admin_hex.to_string(),
        None,
        true,
        Some(TEST_PW.into()),
        &state,
    )
    .await
    .unwrap();
    let desc = FrontendSyncDescriptor {
        write_url: wurl,
        read_url: rurl,
        slot_id: Some(saved.access_pubkey.clone()),
        drop_pub: admin_hex.to_string(),
        status: "active".into(),
        ..Default::default()
    };
    (state, did, srv, desc, saved.access_pubkey)
}

fn save_unrated_contact(
    state: &crate::AppState,
    did: &str,
    name: &str,
    syncs: Vec<FrontendSyncDescriptor>,
) {
    let mut s = state.service.lock().unwrap();
    state
        .save_contact(
            &mut s,
            crate::models::FrontendContact {
                did: did.to_string(),
                profile: crate::models::FrontendUserProfile {
                    first_name: Some(name.to_string()),
                    ..Default::default()
                },
                tags: vec![],
                added_at: Utc::now().to_rfc3339(),
                notes: None,
                trust_level: None,
                desired_hops: None,
                has_peer_list: false,
                peer_list_updated_at: None,
                syncs,
                cosigner_veto_pub: None,
            },
            Some(TEST_PW),
        )
        .unwrap();
}

async fn setup_alice_and_bob_post_pay_fixture(
    dir: &std::path::Path,
) -> (
    crate::AppState,
    String,
    MockSyncServer,
    crate::AppState,
    String,
    MockSyncServer,
    FrontendSyncDescriptor,
) {
    let (alice_state, alice_did, server_a, alice_sync_desc, _) = setup_post_pay_req_party(
        &dir.join("alice"),
        "Alice",
        ALICE_PHRASE,
        "d-a",
        &"aa".repeat(32),
    )
    .await;
    {
        let mut s = alice_state.service.lock().unwrap();
        let mut prof = s.with_wallet(|w| w.profile.to_public_profile()).unwrap();
        prof.geo = vec!["51.11:10.93:5".to_string()];
        s.update_public_profile(prof, Some(TEST_PW)).unwrap();
    }
    let (bob_state, bob_did, server_b, bob_sync_desc, _) =
        setup_post_pay_req_party(&dir.join("bob"), "Bob", BOB_PHRASE, "d-b", &"bb".repeat(32))
            .await;
    save_unrated_contact(&bob_state, &alice_did, "Alice", vec![alice_sync_desc]);

    let alice_probe_b = probe_public_sync_impl(
        format!("{}/sync.php", server_b.base_url),
        Some(TEST_PW.into()),
        &alice_state,
    )
    .await
    .unwrap();
    server_b
        .members
        .lock()
        .unwrap()
        .push(alice_probe_b.access_pubkey);
    let bob_probe_a = probe_public_sync_impl(
        format!("{}/sync.php", server_a.base_url),
        Some(TEST_PW.into()),
        &bob_state,
    )
    .await
    .unwrap();
    server_a
        .members
        .lock()
        .unwrap()
        .push(bob_probe_a.access_pubkey);

    (
        alice_state,
        alice_did,
        server_a,
        bob_state,
        bob_did,
        server_b,
        bob_sync_desc,
    )
}

#[tokio::test]
async fn send_payment_request_via_post_enforces_own_list_only_and_hard_geo_lock() {
    let dir = TempDirGuard(temp_test_dir("post_pay_req"));
    let (alice_state, alice_did, _server_a, bob_state, bob_did, _server_b, bob_sync_desc) =
        setup_alice_and_bob_post_pay_fixture(&dir.0).await;

    let (_friend_sk, friend_did) = actor_identity(31);
    let (charlie_sk, charlie_real_did) = actor_identity(32);
    let charlie_jwt = sign_own_wot_sd_jwt(&charlie_sk, &charlie_real_did, vec![(&friend_did, 2)]);
    {
        let mut s = alice_state.service.lock().unwrap();
        let mut reg = alice_state
            .get_or_load_wot_register(&mut s, Some(TEST_PW))
            .unwrap();
        let now = crate::sync_client::current_unix_timestamp();
        let pkg_charlie = humoco_wot::WotSyncPackage {
            format_version: 1,
            lists: vec![charlie_jwt],
        };
        let can_ch = crate::state::canonicalize_did(&charlie_real_did).unwrap();
        reg.set_contact_trust(&can_ch, 2, 2, now).unwrap();
        reg.import_sync_package(&pkg_charlie, Some(&can_ch), now)
            .unwrap();
        alice_state
            .ensure_wot_list_signed(&mut s, &mut reg)
            .unwrap();
        alice_state
            .save_wot_register(&mut s, &reg, Some(TEST_PW))
            .unwrap();
    }

    let res = send_payment_request_via_post_impl(
        bob_did.clone(),
        Some("minuto-v1".into()),
        Some("Minuto".into()),
        Some("Min".into()),
        Some("30.00".into()),
        Some("Bread".into()),
        Some(true),
        false,
        true,
        vec![bob_sync_desc],
        Some(TEST_PW.into()),
        &alice_state,
    )
    .await
    .unwrap();
    assert_eq!(res.recipient_deposited_to, 1);

    let sync_res = sync_post_channels_with_options_impl(
        None,
        None,
        None,
        false,
        Some(TEST_PW.into()),
        &bob_state,
    )
    .await
    .unwrap();
    assert_eq!(sync_res.new_payment_requests, 1);

    let inbox = get_post_inbox_summary_impl(Some(TEST_PW.into()), &bob_state).unwrap();
    assert_eq!(inbox.pending_payment_requests.len(), 1);
    let req = &inbox.pending_payment_requests[0];
    assert!(
        req.geo.is_empty(),
        "include_geo=false must strictly keep geo empty"
    );
    assert_eq!(req.amount.as_deref(), Some("30.00"));
    let jwt = req
        .ephemeral_wot_list
        .as_deref()
        .expect("include_own_wot_list=true must verify and deliver own list JWT");

    let bob_can = crate::state::canonicalize_did(&bob_did).unwrap();
    let scratch =
        humoco_wot::TrustRegister::new(&bob_can, humoco_wot::WotPolicy::default()).unwrap();
    let eval_ch = scratch
        .evaluate_voucher_with_ephemeral_list(
            &crate::state::canonicalize_did(&alice_did).unwrap(),
            jwt,
            &crate::state::canonicalize_did(&charlie_real_did).unwrap(),
            &[],
            false,
            crate::sync_client::current_unix_timestamp(),
        )
        .unwrap();
    assert_eq!(eval_ch.score, 0.6);
    let eval_friend = scratch
        .evaluate_voucher_with_ephemeral_list(
            &crate::state::canonicalize_did(&alice_did).unwrap(),
            jwt,
            &crate::state::canonicalize_did(&friend_did).unwrap(),
            &[],
            false,
            crate::sync_client::current_unix_timestamp(),
        )
        .unwrap();
    assert_eq!(
        eval_friend.score, 0.0,
        "Third-party list must NEVER leak into OwnListOnly payment request"
    );

    dismiss_pending_post_item_impl(
        "payment_request".into(),
        req.msg_id.clone(),
        Some(TEST_PW.into()),
        &bob_state,
    )
    .unwrap();
    let inbox_after = get_post_inbox_summary_impl(Some(TEST_PW.into()), &bob_state).unwrap();
    assert!(inbox_after.pending_payment_requests.is_empty());
}

#[tokio::test]
async fn incoming_payment_request_rejects_spoofed_to_did_mismatch() {
    let dir = TempDirGuard(temp_test_dir("post_pay_spoof"));
    let (bob_state, bob_did, server_b, _, bob_access_pk) = setup_post_pay_req_party(
        &dir.0.join("bob"),
        "Bob",
        BOB_PHRASE,
        "d-b",
        &"bb".repeat(32),
    )
    .await;
    let charlie_state = create_test_state(setup_test_app(
        &dir.0.join("charlie"),
        "Charlie",
        CHARLIE_PHRASE,
        TEST_PW,
    ));
    let charlie_did = charlie_state
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let (eve_sk, eve_did) = actor_identity(33);
    save_unrated_contact(&bob_state, &eve_did, "Eve", vec![]);
    let spoof = humoco_market::PaymentRequestPostPayload {
        request_id: "spoof-1".into(),
        to: charlie_did,
        name: None,
        standard_uuid: None,
        standard_name: None,
        unit: None,
        amount: Some("99".into()),
        note: None,
        is_test: Some(true),
        geo: vec![],
        own_wot_list_sd_jwt: None,
    };
    let bob_base_id = bob_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| id.clone())
        .unwrap();
    let mut eve_id = bob_base_id;
    eve_id.signing_key = eve_sk.clone();
    eve_id.public_key = eve_sk.verifying_key();
    eve_id.user_id = eve_did.clone();
    let container = SecureContainer::seal(
        &eve_id,
        &ContainerConfig::TargetDid(bob_did.clone(), PrivacyMode::TrialDecryption),
        &serde_json::to_vec(&spoof).unwrap(),
        PayloadType::Generic(humoco_market::PAYLOAD_PAYMENT_REQUEST_V1.into()),
    )
    .unwrap();
    let env = humoco_market::PostEnvelope::new(
        "msg-spoof-1",
        &eve_did,
        crate::sync_client::current_unix_timestamp(),
        vec![],
        serde_json::to_vec(&container).unwrap(),
    );
    let bob_pk = human_money_core::crypto::get_pubkey_from_user_id(&bob_did).unwrap();
    let box_entry = humoco_market::seal_post_box(&eve_sk, &bob_pk, &env).unwrap();
    let slot_blob =
        humoco_market::pack_post_slot(&[9u8; 32], &[box_entry], humoco_market::DROP_POST_MAX_BYTES)
            .unwrap()
            .blob;
    server_b
        .slots
        .lock()
        .unwrap()
        .insert(format!("{}.post", bob_access_pk), slot_blob);

    let spoof_res = sync_post_channels_with_options_impl(
        None,
        None,
        None,
        false,
        Some(TEST_PW.into()),
        &bob_state,
    )
    .await
    .unwrap();
    assert_eq!(spoof_res.new_payment_requests, 0);
    assert!(
        spoof_res
            .errors
            .iter()
            .any(|e| e.contains("does not match sender")),
        "Expected sender mismatch error, got {:?}",
        spoof_res.errors
    );
    let inbox_final = get_post_inbox_summary_impl(Some(TEST_PW.into()), &bob_state).unwrap();
    assert!(inbox_final.pending_payment_requests.is_empty());
}

#[test]
fn creator_balances_and_post_expiry_details_report_accurate_values() {
    let dir = TempDirGuard(temp_test_dir("creator_bal_expiry"));
    let mut alice_svc = setup_test_app(&dir.0, "Alice", ALICE_PHRASE, TEST_PW);
    let (_bob_sk, bob_did) = actor_identity(41);
    let (_charlie_sk, charlie_did) = actor_identity(42);

    let alice_id = alice_svc
        .with_wallet_and_identity(|_, id| id.clone())
        .unwrap();
    let now = Utc::now();
    let valid_future = (now + Duration::days(120)).to_rfc3339();
    let expired_past = (now - Duration::days(15)).to_rfc3339();
    let retention_past = (now - Duration::days(2)).to_rfc3339();
    let retention_future = (now + Duration::days(20)).to_rfc3339();

    {
        let w = alice_svc.get_wallet_mut().unwrap();
        // Own active voucher -> must be excluded from creator balances!
        w.add_voucher_instance(
            "own-1".into(),
            synthetic_voucher(
                "v-own",
                &alice_id.user_id,
                &alice_id,
                vec![],
                "100",
                &valid_future,
                None,
            ),
            VoucherStatus::Active,
        );
        // Bob active voucher -> 40
        w.add_voucher_instance(
            "bob-act".into(),
            synthetic_voucher(
                "v-b1",
                &bob_did,
                &alice_id,
                vec![],
                "40",
                &valid_future,
                None,
            ),
            VoucherStatus::Active,
        );
        // Bob expired voucher (past valid_until, past L2 retention) -> 25
        let mut bob_exp_past = synthetic_voucher(
            "v-b2",
            &bob_did,
            &alice_id,
            vec![],
            "25",
            &expired_past,
            Some(&retention_past),
        );
        bob_exp_past.layer2_anchor = Some([0xA1u8; 32]);
        w.add_voucher_instance("bob-exp-past".into(), bob_exp_past, VoucherStatus::Expired);
        // Bob archived voucher -> must be excluded
        w.add_voucher_instance(
            "bob-arch".into(),
            synthetic_voucher(
                "v-b3",
                &bob_did,
                &alice_id,
                vec![],
                "99",
                &expired_past,
                Some(&retention_future),
            ),
            VoucherStatus::Archived,
        );
        // Charlie quarantined voucher -> excluded from balances, tested in details for future retention
        let mut ch_exp_keep = synthetic_voucher(
            "v-c1",
            &charlie_did,
            &alice_id,
            vec![],
            "10",
            &expired_past,
            Some(&retention_future),
        );
        ch_exp_keep.layer2_anchor = Some([0xA2u8; 32]);
        w.add_voucher_instance(
            "ch-exp-keep".into(),
            ch_exp_keep,
            VoucherStatus::Quarantined {
                reason: "test".into(),
                conflict_tx_id: None,
            },
        );
    }

    let state = create_test_state(alice_svc);
    let balances = state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(compute_creator_balances)
        .unwrap();
    assert_eq!(balances.len(), 1);
    assert_eq!(
        balances[0].creator_did,
        crate::state::canonicalize_did(&bob_did).unwrap()
    );
    assert_eq!(balances[0].balances.len(), 1);
    assert_eq!(balances[0].balances[0].active_amount, "40");
    assert_eq!(balances[0].balances[0].expired_amount, "25");
    assert_eq!(balances[0].balances[0].active_count, 1);
    assert_eq!(balances[0].balances[0].expired_count, 1);

    let (det_past, det_keep) = state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, id| {
            let p = build_enriched_voucher_details(&state, w, id, "bob-exp-past").unwrap();
            let k = build_enriched_voucher_details(&state, w, id, "ch-exp-keep").unwrap();
            (p, k)
        })
        .unwrap();
    assert!(det_past.is_expired);
    assert!(det_past.expired_days >= 14);
    assert!(det_past.past_l2_retention);
    assert!(det_keep.is_expired);
    assert!(!det_keep.past_l2_retention);
}

struct TimeFirewallAppFixture {
    _dir_guard: TempDirGuard,
    alice: human_money_core::app_service::AppService,
    bob: human_money_core::app_service::AppService,
    alice_id: String,
    bob_lid: String,
    std_def: human_money_core::models::voucher_standard_definition::VoucherStandardDefinition,
    std_map: HashMap<String, String>,
}

fn setup_time_firewall_app_fixture() -> TimeFirewallAppFixture {
    use human_money_core::app_service::AppService;
    use human_money_core::models::voucher::NewVoucherData;
    use human_money_core::wallet::types::{MultiTransferRequest, SourceTransfer};

    struct ResetMockTime;
    impl Drop for ResetMockTime {
        fn drop(&mut self) {
            human_money_core::services::utils::set_mock_time(None);
        }
    }
    let _reset = ResetMockTime;

    let dir_guard = TempDirGuard(temp_test_dir("time_fw_b2_balance"));
    let now = Utc::now();
    // REGULAR_TEST_STANDARD has minimum initial validity `P1Y` (365d),
    // `issuance_minimum_validity_duration = "P1M"` (30d), and `allow_partial_transfers = true`.
    // Creating a 1-year ("P1Y") voucher 350 days ago puts remaining validity (~15 days)
    // strictly inside the P1M Time-Firewall at present time `now`.
    let created_str =
        (now - Duration::days(350)).to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    let transfer_str =
        (now - Duration::days(349)).to_rfc3339_opts(chrono::SecondsFormat::Micros, true);

    let std_def = REGULAR_TEST_STANDARD.0.clone();
    let std_toml = REGULAR_TEST_STANDARD_TOML.clone();
    let std_map = HashMap::from([(std_def.immutable.identity.uuid.clone(), std_toml.clone())]);

    human_money_core::services::utils::set_mock_time(Some(created_str));
    let mut alice = AppService::new(&dir_guard.0.join("alice")).unwrap();
    alice
        .create_profile(
            "Alice",
            ALICE_PHRASE,
            None,
            TEST_PW,
            human_money_core::MnemonicLanguage::English,
            "dev-a".into(),
            true,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
    let mut bob = AppService::new(&dir_guard.0.join("bob")).unwrap();
    bob.create_profile(
        "Bob",
        BOB_PHRASE,
        None,
        TEST_PW,
        human_money_core::MnemonicLanguage::English,
        "dev-b".into(),
        true,
        human_money_core::ProfileCreationOrigin::Fresh,
    )
    .unwrap();
    let alice_id = alice.with_wallet(|w| w.get_user_id().to_string()).unwrap();
    let bob_id = bob.with_wallet(|w| w.get_user_id().to_string()).unwrap();

    alice
        .create_new_voucher(
            &std_toml,
            NewVoucherData {
                creator_profile: PublicProfile {
                    id: Some(alice_id.clone()),
                    ..Default::default()
                },
                nominal_value: ValueDefinition {
                    amount: "60.00".into(),
                    ..Default::default()
                },
                validity_duration: Some("P1Y".into()),
                ..Default::default()
            },
            Some(TEST_PW),
        )
        .unwrap();
    let a_lid = alice
        .with_wallet(|w| w.voucher_store.vouchers.keys().next().unwrap().clone())
        .unwrap();

    human_money_core::services::utils::set_mock_time(Some(transfer_str));
    let to_bob = alice
        .create_transfer_bundle(
            MultiTransferRequest::new(
                bob_id,
                vec![SourceTransfer {
                    local_instance_id: a_lid,
                    amount_to_send: "60.00".into(),
                }],
            ),
            &std_map,
            None,
            Some(TEST_PW),
        )
        .unwrap();
    let bob_recv = bob
        .receive_bundle(&to_bob.bundle_bytes, &std_map, None, Some(TEST_PW), false)
        .unwrap();
    TimeFirewallAppFixture {
        _dir_guard: dir_guard,
        alice,
        bob,
        alice_id,
        bob_lid: bob_recv.involved_vouchers[0].clone(),
        std_def,
        std_map,
    }
}

#[test]
fn test_app_time_firewall_partial_return_to_creator_reports_clean_creator_and_change_balances() {
    use human_money_core::wallet::types::{MultiTransferRequest, SourceTransfer};

    let TimeFirewallAppFixture {
        _dir_guard,
        mut alice,
        bob,
        alice_id,
        bob_lid,
        std_def,
        std_map,
    } = setup_time_firewall_app_fixture();

    // Present time (remaining validity ~15d < P1M Time-Firewall):
    // 1. Route via App's prepare_transfer_plan_impl and execute Bob's 20.00 return to creator Alice.
    human_money_core::services::utils::set_mock_time(None);
    let bob_state = create_test_state(bob);
    let plan = prepare_transfer_plan_impl(
        None,
        "20.00".into(),
        Some(std_def.immutable.identity.uuid.clone()),
        alice_id.clone(),
        Some(false),
        None,
        None,
        Some(std_map.clone()),
        &bob_state,
    )
    .expect("prepare_transfer_plan_impl must route Bob's partial Time-Firewall return to creator");
    assert_eq!(plan.total_selected, "60.00");
    assert!(plan.needs_split);

    let partial_return = bob_state
        .service
        .lock()
        .unwrap()
        .create_transfer_bundle(
            MultiTransferRequest::new(
                alice_id,
                vec![SourceTransfer {
                    local_instance_id: bob_lid,
                    amount_to_send: "20.00".into(),
                }],
            ),
            &std_map,
            None,
            Some(TEST_PW),
        )
        .unwrap();
    alice
        .receive_bundle(
            &partial_return.bundle_bytes,
            &std_map,
            None,
            Some(TEST_PW),
            false,
        )
        .unwrap();

    // 2. Alice (creator) MUST see Archived redeem + 0 own_available_amount, 40 circulating, -40 net_balance!
    let alice_state = create_test_state(alice);
    let alice_agg = alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(crate::services::balance_service::calculate_aggregated_balances)
        .unwrap();
    assert_eq!(alice_agg.len(), 1);
    assert_eq!(alice_agg[0].own_available_amount, "0");
    assert_eq!(alice_agg[0].received_amount, "0");
    assert_eq!(alice_agg[0].own_circulating_amount, "40");
    assert_eq!(alice_agg[0].net_balance, "-40");
    alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| {
            assert!(
                w.voucher_store
                    .vouchers
                    .values()
                    .all(|inst| inst.status == VoucherStatus::Archived),
                "#15a Opt B2: Alice must hold zero Active ghost vouchers after partial Time-Firewall return"
            );
            assert!(w.voucher_store.vouchers.values().any(|inst| {
                inst.voucher
                    .transactions
                    .last()
                    .is_some_and(|tx| tx.t_type == "redeem")
            }));
        })
        .unwrap();

    // 3. Bob (holder) keeps 40 active under creator Alice in App's compute_creator_balances & prepare_transfer_plan_impl.
    let bob_creator_balances = bob_state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(compute_creator_balances)
        .unwrap();
    assert_eq!(bob_creator_balances.len(), 1);
    assert_eq!(bob_creator_balances[0].balances[0].active_amount, "40");
    let (_, charlie_id) = actor_identity(77);
    let change_plan = prepare_transfer_plan_impl(
        None,
        "40.00".into(),
        Some(std_def.immutable.identity.uuid.clone()),
        charlie_id,
        Some(false),
        None,
        None,
        Some(std_map),
        &bob_state,
    )
    .expect("Bob's 40.00 change must remain routable in App after Time-Firewall self-split");
    assert_eq!(change_plan.total_selected, "40.00");
}

#[test]
fn test_balance_excludes_restored_incomplete_draft_from_own_circulating() {
    use human_money_core::wallet::instance::{PendingRestoreStatus, ValidationFailureReason};

    let dir_guard = TempDirGuard(temp_test_dir("bal_pending_incomplete"));
    let (mut alice_svc, _) = human_money_core::test_utils::setup_service_with_profile(
        &dir_guard.0,
        &human_money_core::test_utils::ACTORS.alice,
        "AliceDraft",
        TEST_PW,
    );
    let alice_id = alice_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let future_vu = (Utc::now() + Duration::days(365)).to_rfc3339();
    {
        let (w, alice_ident) = alice_svc.get_unlocked_mut_for_test();
        let active_pending = synthetic_voucher(
            "v-active-pending-10c",
            &alice_id,
            alice_ident,
            vec![],
            "50",
            &future_vu,
            None,
        );
        w.add_voucher_instance(
            "active-pending-10c".into(),
            active_pending,
            VoucherStatus::PendingReconciliation {
                has_l2_anchor: false,
                restore_status: PendingRestoreStatus::Active,
            },
        );
        let draft = synthetic_voucher(
            "v-draft-10c",
            &alice_id,
            alice_ident,
            vec![],
            "100",
            &future_vu,
            None,
        );
        w.add_voucher_instance(
            "draft-pending-inc".into(),
            draft,
            VoucherStatus::PendingReconciliation {
                has_l2_anchor: false,
                restore_status: PendingRestoreStatus::Incomplete {
                    reasons: vec![ValidationFailureReason::RequiredSignatureMissing {
                        role_description: "guarantor".into(),
                    }],
                },
            },
        );
        let expired_pending = synthetic_voucher(
            "v-expired-pending-10c",
            &alice_id,
            alice_ident,
            vec![],
            "75",
            &future_vu,
            None,
        );
        w.add_voucher_instance(
            "expired-pending-10c".into(),
            expired_pending,
            VoucherStatus::PendingReconciliation {
                has_l2_anchor: false,
                restore_status: PendingRestoreStatus::Expired,
            },
        );
    }
    let state = create_test_state(alice_svc);
    let agg = state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(crate::services::balance_service::calculate_aggregated_balances)
        .unwrap();
    assert_eq!(agg.len(), 1);
    assert_eq!(
        agg[0].own_circulating_amount, "50",
        "#10c: PendingRestoreStatus::Active (50) must stay in own_circulating while Incomplete (100) and Expired (75) are excluded"
    );
    assert_eq!(agg[0].net_balance, "-50");
}

#[test]
fn balance_service_can_courtesy_redeem_respects_180d_boundary_role_and_status() {
    struct MockTimeReset;
    impl Drop for MockTimeReset {
        fn drop(&mut self) {
            human_money_core::services::utils::set_mock_time(None);
        }
    }
    let _reset = MockTimeReset;

    let dir = TempDirGuard(temp_test_dir("courtesy_180d_boundary"));
    let (_, creator_id) = actor_identity(61);
    let (mut bob_svc, _) = human_money_core::test_utils::setup_service_with_profile(
        &dir.0,
        &human_money_core::test_utils::ACTORS.bob,
        "BobCourtesy",
        TEST_PW,
    );
    let bob_id = bob_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let base_time = Utc::now();
    let valid_until_dt = base_time;
    let valid_until_str = valid_until_dt.to_rfc3339();

    {
        let (w, bob_ident) = bob_svc.get_unlocked_mut_for_test();
        w.add_voucher_instance(
            "holder-active".into(),
            synthetic_voucher(
                "v-h-active",
                &creator_id,
                bob_ident,
                vec![],
                "15",
                &valid_until_str,
                None,
            ),
            VoucherStatus::Active,
        );
        w.add_voucher_instance(
            "holder-expired".into(),
            synthetic_voucher(
                "v-h-exp",
                &creator_id,
                bob_ident,
                vec![],
                "15",
                &valid_until_str,
                None,
            ),
            VoucherStatus::Expired,
        );
        w.add_voucher_instance(
            "creator-expired".into(),
            synthetic_voucher(
                "v-c-exp",
                &bob_id,
                bob_ident,
                vec![],
                "15",
                &valid_until_str,
                None,
            ),
            VoucherStatus::Expired,
        );
        w.add_voucher_instance(
            "holder-archived".into(),
            synthetic_voucher(
                "v-h-arch",
                &creator_id,
                bob_ident,
                vec![],
                "15",
                &valid_until_str,
                None,
            ),
            VoucherStatus::Archived,
        );
        w.add_voucher_instance(
            "holder-quarantined".into(),
            synthetic_voucher(
                "v-h-quar",
                &creator_id,
                bob_ident,
                vec![],
                "15",
                &valid_until_str,
                None,
            ),
            VoucherStatus::Quarantined {
                reason: "test".into(),
                conflict_tx_id: None,
            },
        );
        w.add_voucher_instance(
            "holder-pending".into(),
            synthetic_voucher(
                "v-h-pend",
                &creator_id,
                bob_ident,
                vec![],
                "15",
                &valid_until_str,
                None,
            ),
            VoucherStatus::PendingReconciliation {
                has_l2_anchor: false,
                restore_status: human_money_core::wallet::instance::PendingRestoreStatus::Expired,
            },
        );
    }
    let state = create_test_state(bob_svc);

    // 1. Before expiry (valid_until - 1h): can_courtesy_redeem == false even for active holder.
    human_money_core::services::utils::set_mock_time(Some(
        (valid_until_dt - Duration::hours(1)).to_rfc3339(),
    ));
    let before_active = state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, id| {
            build_enriched_voucher_details(&state, w, id, "holder-active").unwrap()
        })
        .unwrap();
    assert!(!before_active.is_expired);
    assert!(!before_active.can_courtesy_redeem);

    // 2. Inside 180d grace (valid_until + 179d): expired holder can courtesy redeem; creator & non-active statuses cannot.
    human_money_core::services::utils::set_mock_time(Some(
        (valid_until_dt + Duration::days(179)).to_rfc3339(),
    ));
    let (h_exp_179, c_exp_179, h_arch, h_quar, h_pend) = state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, id| {
            (
                build_enriched_voucher_details(&state, w, id, "holder-expired").unwrap(),
                build_enriched_voucher_details(&state, w, id, "creator-expired").unwrap(),
                build_enriched_voucher_details(&state, w, id, "holder-archived").unwrap(),
                build_enriched_voucher_details(&state, w, id, "holder-quarantined").unwrap(),
                build_enriched_voucher_details(&state, w, id, "holder-pending").unwrap(),
            )
        })
        .unwrap();
    assert!(h_exp_179.is_expired);
    assert!(h_exp_179.can_courtesy_redeem);
    assert!(!c_exp_179.can_courtesy_redeem);
    assert!(!h_arch.can_courtesy_redeem);
    assert!(!h_quar.can_courtesy_redeem);
    assert!(!h_pend.can_courtesy_redeem);

    // 3. Exact 180d cutoff (valid_until + 180d): can_courtesy_redeem flips to false.
    human_money_core::services::utils::set_mock_time(Some(
        (valid_until_dt + Duration::days(180)).to_rfc3339(),
    ));
    let h_exp_180 = state
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, id| {
            build_enriched_voucher_details(&state, w, id, "holder-expired").unwrap()
        })
        .unwrap();
    assert!(h_exp_180.is_expired);
    assert!(!h_exp_180.can_courtesy_redeem);
}
