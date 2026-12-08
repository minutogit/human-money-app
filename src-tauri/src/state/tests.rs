// src-tauri/src/state/tests.rs
use crate::models::{FrontendContact, FrontendSyncDescriptor, FrontendUserProfile};
use chrono::Utc;

struct TempDirGuard(std::path::PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn test_save_contact_authoritative_syncs_deletion() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_state_test_{}", uuid::Uuid::new_v4())),
    );
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Test Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let bob_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("bob"),
        "Test Bob",
        crate::test_support::BOB_PHRASE,
        password,
    );
    let bob_did = bob_service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let state = crate::test_support::create_test_state(alice_service);
    let mut service = state.service.lock().unwrap();

    let sync1 = FrontendSyncDescriptor {
        read_url: "https://sync1.example.org/sync.php".to_string(),
        write_url: "https://sync1.example.org/sync.php".to_string(),
        drop_pub: crate::test_support::test_ed25519_pub_hex(0x01),
        slot_id: None,
        last_seen_at: None,
        last_error_at: None,
        fail_count: 0,
        status: "unverified".to_string(),
        last_probed_at: None,
        ..Default::default()
    };
    let sync2 = FrontendSyncDescriptor {
        read_url: "https://sync2.example.org/sync.php".to_string(),
        write_url: "https://sync2.example.org/sync.php".to_string(),
        drop_pub: crate::test_support::test_ed25519_pub_hex(0x02),
        slot_id: None,
        last_seen_at: None,
        last_error_at: None,
        fail_count: 0,
        status: "unverified".to_string(),
        last_probed_at: None,
        ..Default::default()
    };

    // 1. Initial contact with 2 sync endpoints
    let initial_contact = FrontendContact {
        did: bob_did.clone(),
        profile: FrontendUserProfile {
            id: Some(bob_did.clone()),
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: Utc::now().to_rfc3339(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(2),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![sync1.clone(), sync2.clone()],
        cosigner_veto_pub: None,
    };

    state
        .save_contact(&mut service, initial_contact, Some(password))
        .unwrap();

    let loaded = state.load_contacts(&mut service, Some(password)).unwrap();
    let bob = loaded.iter().find(|c| c.did == bob_did).unwrap();
    assert_eq!(bob.syncs.len(), 2);

    // 2. Update contact with sync2 removed (only sync1 remains)
    let updated_one_sync = FrontendContact {
        did: bob_did.clone(),
        profile: FrontendUserProfile {
            id: Some(bob_did.clone()),
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: String::new(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(2),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![sync1.clone()], // sync2 removed!
        cosigner_veto_pub: None,
    };

    state
        .save_contact(&mut service, updated_one_sync, Some(password))
        .unwrap();

    // 3. Verify sync2 is deleted and NOT resurrected from old syncs
    let loaded2 = state.load_contacts(&mut service, Some(password)).unwrap();
    let bob2 = loaded2.iter().find(|c| c.did == bob_did).unwrap();
    assert_eq!(bob2.syncs.len(), 1, "Deleted sync2 must not be resurrected");
    assert_eq!(bob2.syncs[0].read_url, "https://sync1.example.org/sync.php");

    // 4. Update contact with empty syncs (all syncs deleted)
    let updated_zero_syncs = FrontendContact {
        did: bob_did.clone(),
        profile: FrontendUserProfile {
            id: Some(bob_did.clone()),
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: String::new(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(2),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![], // All removed!
        cosigner_veto_pub: None,
    };

    state
        .save_contact(&mut service, updated_zero_syncs, Some(password))
        .unwrap();

    // 5. Verify all syncs deleted
    let loaded3 = state.load_contacts(&mut service, Some(password)).unwrap();
    let bob3 = loaded3.iter().find(|c| c.did == bob_did).unwrap();
    assert_eq!(
        bob3.syncs.len(),
        0,
        "All syncs must be removed authoritatively"
    );
}

#[test]
fn test_save_contact_allows_clearing_last_tag() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_tag_clear_test_{}", uuid::Uuid::new_v4())),
    );
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Test Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let state = super::AppState::new(alice_service);
    let bob_did = "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2";
    let mut service = state.service.lock().unwrap();

    let with_tags = crate::models::FrontendContact {
        did: bob_did.to_string(),
        profile: crate::models::FrontendUserProfile {
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec!["friend".to_string(), "neighbor".to_string()],
        added_at: String::new(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(2),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![],
        cosigner_veto_pub: None,
    };
    state
        .save_contact(&mut service, with_tags, Some(password))
        .unwrap();

    let cleared_tags = crate::models::FrontendContact {
        did: bob_did.to_string(),
        profile: crate::models::FrontendUserProfile {
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: String::new(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(2),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![],
        cosigner_veto_pub: None,
    };
    state
        .save_contact(&mut service, cleared_tags, Some(password))
        .unwrap();

    let contacts = state.load_contacts(&mut service, Some(password)).unwrap();
    let bob = contacts.iter().find(|c| c.did == bob_did).unwrap();
    assert!(
        bob.tags.is_empty(),
        "Clearing the last tag must persist empty tags instead of restoring old tags"
    );
}

fn setup_alice_bob_contact_with_sync(
    label: &str,
    url: &str,
    drop_pub_seed: u8,
    status: &str,
    password: &str,
) -> (TempDirGuard, super::AppState, String) {
    let temp_dir = TempDirGuard(crate::test_support::temp_test_dir(label));
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Test Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let bob_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("bob"),
        "Test Bob",
        crate::test_support::BOB_PHRASE,
        password,
    );
    let bob_did = bob_service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let state = crate::test_support::create_test_state(alice_service);
    {
        let mut service = state.service.lock().unwrap();
        let sync_desc = FrontendSyncDescriptor {
            read_url: url.to_string(),
            write_url: url.to_string(),
            drop_pub: crate::test_support::test_ed25519_pub_hex(drop_pub_seed),
            status: status.to_string(),
            ..Default::default()
        };
        let contact = FrontendContact {
            did: bob_did.clone(),
            profile: FrontendUserProfile {
                id: Some(bob_did.clone()),
                first_name: Some("Bob".to_string()),
                ..Default::default()
            },
            tags: vec![],
            added_at: Utc::now().to_rfc3339(),
            notes: None,
            trust_level: Some(2),
            desired_hops: Some(2),
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![sync_desc],
            cosigner_veto_pub: None,
        };
        state
            .save_contact(&mut service, contact, Some(password))
            .unwrap();
    }
    (temp_dir, state, bob_did)
}

#[test]
fn test_record_contact_sync_health_batch_preserves_status_and_marks_unreachable() {
    let password = "test-password-123";
    let url = "https://sync-endpoint.org/sync.php";
    let (_temp_dir, state, bob_did) =
        setup_alice_bob_contact_with_sync("health_batch_status", url, 0x03, "unverified", password);
    let mut service = state.service.lock().unwrap();

    // 1. Success update preserves "unverified" (does NOT overwrite with "active")
    assert!(state.record_contact_sync_health_batch(
        &mut service,
        &[(url.to_string(), true)],
        1000,
        Some(password),
    ));
    let contacts = state.load_contacts(&mut service, Some(password)).unwrap();
    let bob = contacts.iter().find(|c| c.did == bob_did).unwrap();
    assert_eq!(bob.syncs[0].last_seen_at, Some(1000));
    assert_eq!(bob.syncs[0].fail_count, 0);
    assert_eq!(bob.syncs[0].status, "unverified");

    // 2. "pending_auth" stays preserved across read success and up to 2 failures, flipping on 3rd
    let mut bob_pending = bob.clone();
    bob_pending.syncs[0].status = "pending_auth".to_string();
    state
        .save_contact(&mut service, bob_pending, Some(password))
        .unwrap();
    assert!(state.record_contact_sync_health_batch(
        &mut service,
        &[(url.to_string(), true)],
        1050,
        Some(password),
    ));
    assert_eq!(
        state.load_contacts(&mut service, Some(password)).unwrap()[0].syncs[0].status,
        "pending_auth"
    );

    for (ts, expected_fails, expected_status) in [
        (1100, 1, "pending_auth"),
        (1200, 2, "pending_auth"),
        (1250, 3, "unreachable"),
    ] {
        assert!(state.record_contact_sync_health_batch(
            &mut service,
            &[(url.to_string(), false)],
            ts,
            Some(password),
        ));
        let bob = state
            .load_contacts(&mut service, Some(password))
            .unwrap()
            .into_iter()
            .find(|c| c.did == bob_did)
            .unwrap();
        assert_eq!(bob.syncs[0].last_error_at, Some(ts));
        assert_eq!(bob.syncs[0].fail_count, expected_fails);
        assert_eq!(bob.syncs[0].status, expected_status);
    }
}

#[test]
fn test_record_contact_sync_health_batch_recovery_respects_market_selected_syncs() {
    let password = "test-password-123";
    let url = "https://sync-endpoint.org/sync.php";
    let (_temp_dir, state, bob_did) = setup_alice_bob_contact_with_sync(
        "health_batch_recovery",
        url,
        0x03,
        "unreachable",
        password,
    );
    let mut service = state.service.lock().unwrap();

    // 1. Without market_selected_syncs, recovery transitions "unreachable" -> "unverified"
    assert!(state.record_contact_sync_health_batch(
        &mut service,
        &[(url.to_string(), true)],
        1300,
        Some(password),
    ));
    let bob = state
        .load_contacts(&mut service, Some(password))
        .unwrap()
        .into_iter()
        .find(|c| c.did == bob_did)
        .unwrap();
    assert_eq!(bob.syncs[0].last_seen_at, Some(1300));
    assert_eq!(bob.syncs[0].fail_count, 0);
    assert_eq!(bob.syncs[0].status, "unverified");

    // 2. When listed in market_selected_syncs, failure -> "unreachable" and recovery -> "active"
    state
        .mutate_security_policy(&mut service, Some(password), |policy| {
            policy.market_selected_syncs = vec![FrontendSyncDescriptor {
                read_url: url.to_string(),
                write_url: url.to_string(),
                drop_pub: crate::test_support::test_ed25519_pub_hex(0x03),
                status: "active".to_string(),
                ..Default::default()
            }];
        })
        .unwrap();

    for ts in [1400, 1410, 1420] {
        assert!(state.record_contact_sync_health_batch(
            &mut service,
            &[(url.to_string(), false)],
            ts,
            Some(password),
        ));
    }
    assert_eq!(
        state.load_contacts(&mut service, Some(password)).unwrap()[0].syncs[0].status,
        "unreachable"
    );

    assert!(state.record_contact_sync_health_batch(
        &mut service,
        &[(url.to_string(), true)],
        1500,
        Some(password),
    ));
    assert_eq!(
        state.load_contacts(&mut service, Some(password)).unwrap()[0].syncs[0].status,
        "active"
    );
}

#[test]
fn test_prune_orphaned_market_selected_syncs() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_prune_test_{}", uuid::Uuid::new_v4())),
    );
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Test Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let bob_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("bob"),
        "Test Bob",
        crate::test_support::BOB_PHRASE,
        password,
    );
    let bob_did = bob_service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let state = crate::test_support::create_test_state(alice_service);
    let mut service = state.service.lock().unwrap();

    let bob_sync = FrontendSyncDescriptor {
        read_url: "https://bob-sync.org/sync.php".to_string(),
        write_url: "https://bob-sync.org/sync.php".to_string(),
        drop_pub: crate::test_support::test_ed25519_pub_hex(0x04),
        slot_id: None,
        last_seen_at: None,
        last_error_at: None,
        fail_count: 0,
        status: "active".to_string(),
        last_probed_at: None,
        ..Default::default()
    };

    let contact = FrontendContact {
        did: bob_did.clone(),
        profile: FrontendUserProfile {
            id: Some(bob_did.clone()),
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: Utc::now().to_rfc3339(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(2),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![bob_sync.clone()],
        cosigner_veto_pub: None,
    };
    state
        .save_contact(&mut service, contact.clone(), Some(password))
        .unwrap();

    // Put Bob's sync into security_policy.market_selected_syncs
    let mut policy = state
        .load_security_policy(&mut service, Some(password))
        .unwrap();
    policy.market_selected_syncs = vec![bob_sync];
    state
        .save_security_policy(&mut service, policy, Some(password))
        .unwrap();

    // 1. Updating contact to remove sync should prune it from security_policy.market_selected_syncs
    let mut updated_contact = contact.clone();
    updated_contact.syncs = vec![];
    state
        .save_contact(&mut service, updated_contact, Some(password))
        .unwrap();

    let s_after = state
        .load_security_policy(&mut service, Some(password))
        .unwrap();
    assert_eq!(
        s_after.market_selected_syncs.len(),
        0,
        "Orphaned contact sync must be pruned from market_selected_syncs on save_contact"
    );

    // 2. Add contact back with sync, add to market_selected_syncs, then delete_contact
    state
        .save_contact(&mut service, contact, Some(password))
        .unwrap();
    let mut policy2 = state
        .load_security_policy(&mut service, Some(password))
        .unwrap();
    policy2.market_selected_syncs = vec![FrontendSyncDescriptor {
        read_url: "https://bob-sync.org/sync.php".to_string(),
        write_url: "https://bob-sync.org/sync.php".to_string(),
        drop_pub: crate::test_support::test_ed25519_pub_hex(0x04),
        slot_id: None,
        last_seen_at: None,
        last_error_at: None,
        fail_count: 0,
        status: "active".to_string(),
        last_probed_at: None,
        ..Default::default()
    }];
    state
        .save_security_policy(&mut service, policy2, Some(password))
        .unwrap();

    state
        .delete_contact(&mut service, &bob_did, Some(password))
        .unwrap();
    let s_after_del = state
        .load_security_policy(&mut service, Some(password))
        .unwrap();
    assert_eq!(
        s_after_del.market_selected_syncs.len(),
        0,
        "Orphaned contact sync must be pruned from market_selected_syncs on delete_contact"
    );
}

#[test]
fn test_merge_contact_syncs_unprobed_distinct_write_urls() {
    let ep1 = FrontendSyncDescriptor {
        write_url: "https://sync-a.example.com/sync.php".to_string(),
        read_url: String::new(),
        slot_id: None,
        drop_pub: String::new(),
        last_seen_at: None,
        last_error_at: None,
        fail_count: 0,
        status: "unverified".to_string(),
        last_probed_at: None,
        ..Default::default()
    };
    let ep2 = FrontendSyncDescriptor {
        write_url: "https://sync-b.example.com/sync.php".to_string(),
        read_url: String::new(),
        slot_id: None,
        drop_pub: String::new(),
        last_seen_at: None,
        last_error_at: None,
        fail_count: 0,
        status: "unverified".to_string(),
        last_probed_at: None,
        ..Default::default()
    };

    // Merge two unprobed syncs with distinct write URLs: neither should be dropped
    let merged = super::merge_contact_syncs(std::slice::from_ref(&ep1), std::slice::from_ref(&ep2));
    assert_eq!(merged.len(), 2, "Both distinct unprobed syncs must be kept");
    assert_eq!(merged[0].write_url, "https://sync-b.example.com/sync.php");
    assert_eq!(merged[1].write_url, "https://sync-a.example.com/sync.php");

    // Merge populated card sync into an existing unprobed sync with same write_url
    let populated_card = FrontendSyncDescriptor {
        write_url: "https://sync-a.example.com/sync.php/".to_string(),
        read_url: "https://sync-a.example.com/read".to_string(),
        slot_id: Some("slot123".to_string()),
        drop_pub: "pubkey_a".to_string(),
        last_seen_at: None,
        last_error_at: None,
        fail_count: 0,
        status: "unverified".to_string(),
        last_probed_at: None,
        ..Default::default()
    };
    let merged2 = super::merge_contact_syncs(&[ep1], &[populated_card]);
    assert_eq!(
        merged2.len(),
        1,
        "Matching write_url should be merged into single entry"
    );
    assert_eq!(merged2[0].read_url, "https://sync-a.example.com/read");
    assert_eq!(merged2[0].drop_pub, "pubkey_a");
    assert_eq!(merged2[0].slot_id, Some("slot123".to_string()));
}

#[test]
fn test_apply_revocation_notice_to_address_book_grace_and_inplace_replace() {
    use std::collections::HashMap;
    let old_pub = "aa".repeat(32);
    let new_pub = "bb".repeat(32);
    let other_pub = "cc".repeat(32);

    let mut contacts = HashMap::new();
    contacts.insert(
        "did:key:zAlice".to_string(),
        FrontendContact {
            did: "did:key:zAlice".to_string(),
            profile: FrontendUserProfile::default(),
            tags: vec![],
            added_at: "100".to_string(),
            notes: None,
            trust_level: None,
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![FrontendSyncDescriptor {
                write_url: "https://old.example.org/sync.php".to_string(),
                read_url: "https://old.example.org/d-old".to_string(),
                slot_id: Some("oldslot".to_string()),
                drop_pub: old_pub.clone(),
                status: "active".to_string(),
                ..Default::default()
            }],
            cosigner_veto_pub: None,
        },
    );
    contacts.insert(
        "did:key:zBob".to_string(),
        FrontendContact {
            did: "did:key:zBob".to_string(),
            profile: FrontendUserProfile::default(),
            tags: vec![],
            added_at: "100".to_string(),
            notes: None,
            trust_level: None,
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![
                FrontendSyncDescriptor {
                    write_url: "https://old.example.org/sync.php".to_string(),
                    read_url: "https://old.example.org/d-old".to_string(),
                    slot_id: Some("bobold".to_string()),
                    drop_pub: old_pub.clone(),
                    status: "active".to_string(),
                    ..Default::default()
                },
                FrontendSyncDescriptor {
                    write_url: "https://keep.example.org/sync.php".to_string(),
                    read_url: "https://keep.example.org/d-keep".to_string(),
                    slot_id: Some("keep".to_string()),
                    drop_pub: other_pub.clone(),
                    status: "active".to_string(),
                    ..Default::default()
                },
                FrontendSyncDescriptor {
                    write_url: "https://keep2.example.org/sync.php".to_string(),
                    read_url: "https://keep2.example.org/d-keep2".to_string(),
                    slot_id: Some("keep2".to_string()),
                    drop_pub: other_pub.clone(),
                    status: "active".to_string(),
                    ..Default::default()
                },
            ],
            cosigner_veto_pub: None,
        },
    );

    let mut ab = crate::models::FrontendAddressBook { contacts };
    let notice = crate::sync_client::SyncRevocationNotice {
        drop_pub: old_pub.clone(),
        write_url: "https://old.example.org/sync.php".to_string(),
        issued_at: 1000,
        effective_at: 2000,
        reason: Some("Server-Umzug".to_string()),
        replacement: Some(crate::sync_client::SyncReplacementTarget {
            write_url: "https://new.example.org/sync.php".to_string(),
            read_url: "https://new.example.org/d-new".to_string(),
            drop_pub: new_pub.clone(),
        }),
        signature: "00".repeat(64),
    };

    // Wrong drop_pub -> no changes (anti-hijacking)
    let mut wrong_notice = notice.clone();
    wrong_notice.drop_pub = "ff".repeat(32);
    assert!(!super::apply_revocation_notice_to_address_book(
        &mut ab,
        "https://old.example.org/d-old",
        &wrong_notice,
        1500
    ));

    // During grace period (now = 1500 < 2000):
    // Alice (1 sync) gets replacement appended with slot_id = None
    // Bob (3 syncs, at MAX_CARD_DROPS) keeps 3 entries, old marked deprecating with replacement metadata
    assert!(super::apply_revocation_notice_to_address_book(
        &mut ab,
        "https://old.example.org/d-old",
        &notice,
        1500
    ));
    let alice = &ab.contacts["did:key:zAlice"];
    assert_eq!(alice.syncs.len(), 2);
    assert_eq!(alice.syncs[0].status, "deprecating");
    assert_eq!(alice.syncs[1].read_url, "https://new.example.org/d-new");
    assert_eq!(alice.syncs[1].slot_id, None);

    let bob = &ab.contacts["did:key:zBob"];
    assert_eq!(bob.syncs.len(), 3);
    assert_eq!(bob.syncs[0].status, "deprecating");
    assert_eq!(
        bob.syncs[0]
            .replacement
            .as_ref()
            .map(|r| r.write_url.as_str()),
        Some("https://new.example.org/sync.php")
    );

    // After effective_at (now = 2500 >= 2000):
    // Bob's expired entry is replaced in-place with new server (slot_id = None)
    assert!(super::apply_revocation_notice_to_address_book(
        &mut ab,
        "https://old.example.org/d-old",
        &notice,
        2500
    ));
    let bob_after = &ab.contacts["did:key:zBob"];
    assert_eq!(bob_after.syncs.len(), 3);
    assert_eq!(bob_after.syncs[0].read_url, "https://new.example.org/d-new");
    assert_eq!(bob_after.syncs[0].slot_id, None);
    assert_eq!(
        bob_after.syncs[1].read_url,
        "https://keep.example.org/d-keep"
    );
    assert_eq!(
        bob_after.syncs[2].read_url,
        "https://keep2.example.org/d-keep2"
    );
    let alice_after = &ab.contacts["did:key:zAlice"];
    assert_eq!(alice_after.syncs.len(), 1);
    assert_eq!(
        alice_after.syncs[0].read_url,
        "https://new.example.org/d-new"
    );
}

#[test]
fn test_record_contact_sync_health_preserves_deprecating_and_revoked() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_health_rev_{}", uuid::Uuid::new_v4())),
    );
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Test Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let bob_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("bob"),
        "Test Bob",
        crate::test_support::BOB_PHRASE,
        password,
    );
    let bob_did = bob_service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let state = crate::test_support::create_test_state(alice_service);
    let mut service = state.service.lock().unwrap();

    let dep_ep = FrontendSyncDescriptor {
        write_url: "https://dep.example.org/sync.php".to_string(),
        read_url: "https://dep.example.org/d-dep".to_string(),
        drop_pub: crate::test_support::test_ed25519_pub_hex(0xaa),
        status: "deprecating".to_string(),
        sunset_at: Some(2000),
        revocation_reason: Some("Umzug".to_string()),
        ..Default::default()
    };
    let rev_ep = FrontendSyncDescriptor {
        write_url: "https://rev.example.org/sync.php".to_string(),
        read_url: "https://rev.example.org/d-rev".to_string(),
        drop_pub: crate::test_support::test_ed25519_pub_hex(0xbb),
        status: "revoked".to_string(),
        sunset_at: Some(1500),
        ..Default::default()
    };

    let contact = FrontendContact {
        did: bob_did.clone(),
        profile: FrontendUserProfile {
            id: Some(bob_did.clone()),
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: Utc::now().to_rfc3339(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(2),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![dep_ep.clone(), rev_ep.clone()],
        cosigner_veto_pub: None,
    };
    state
        .save_contact(&mut service, contact, Some(password))
        .unwrap();

    state
        .mutate_security_policy(&mut service, Some(password), |policy| {
            policy.market_selected_syncs = vec![dep_ep.clone(), rev_ep.clone()];
        })
        .unwrap();

    // 1. Before sunset (now = 1800 < 2000): success=true keeps deprecating, failure=false keeps revoked
    state.record_contact_sync_health_batch(
        &mut service,
        &[
            ("https://dep.example.org/d-dep".to_string(), true),
            ("https://rev.example.org/d-rev".to_string(), false),
        ],
        1800,
        Some(password),
    );

    let contacts_1 = state.load_contacts(&mut service, Some(password)).unwrap();
    let bob_1 = contacts_1.iter().find(|c| c.did == bob_did).unwrap();
    assert_eq!(bob_1.syncs[0].status, "deprecating");
    assert_eq!(bob_1.syncs[0].last_seen_at, Some(1800));
    assert_eq!(bob_1.syncs[1].status, "revoked");
    assert_eq!(bob_1.syncs[1].fail_count, 1);

    let policy_1 = state
        .load_security_policy(&mut service, Some(password))
        .unwrap();
    assert_eq!(policy_1.market_selected_syncs[0].status, "deprecating");
    assert_eq!(policy_1.market_selected_syncs[1].status, "revoked");

    // 2. Failure on deprecating before sunset preserves deprecating (not "unreachable")
    state.record_contact_sync_health_batch(
        &mut service,
        &[("https://dep.example.org/d-dep".to_string(), false)],
        1900,
        Some(password),
    );
    let contacts_2 = state.load_contacts(&mut service, Some(password)).unwrap();
    let bob_2 = contacts_2.iter().find(|c| c.did == bob_did).unwrap();
    assert_eq!(bob_2.syncs[0].status, "deprecating");
    assert_eq!(bob_2.syncs[0].fail_count, 1);

    // 3. Past sunset (now = 2100 >= 2000): deprecating is promoted to revoked even on success/fail
    state.record_contact_sync_health_batch(
        &mut service,
        &[("https://dep.example.org/d-dep".to_string(), false)],
        2100,
        Some(password),
    );
    let contacts_3 = state.load_contacts(&mut service, Some(password)).unwrap();
    let bob_3 = contacts_3.iter().find(|c| c.did == bob_did).unwrap();
    assert_eq!(bob_3.syncs[0].status, "revoked");

    let policy_3 = state
        .load_security_policy(&mut service, Some(password))
        .unwrap();
    assert_eq!(policy_3.market_selected_syncs[0].status, "revoked");
}

#[test]
fn test_save_contact_rejects_own_active_profile() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_self_contact_test_{}", uuid::Uuid::new_v4())),
    );
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Test Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let own_uid = alice_service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let state = crate::test_support::create_test_state(alice_service);
    let mut service = state.service.lock().unwrap();

    // Exact own active profile must be rejected
    let self_contact = FrontendContact {
        did: own_uid.clone(),
        profile: FrontendUserProfile {
            id: Some(own_uid),
            first_name: Some("Ich".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: Utc::now().to_rfc3339(),
        notes: None,
        trust_level: None,
        desired_hops: None,
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![],
        cosigner_veto_pub: None,
    };
    let self_err = state
        .save_contact(&mut service, self_contact, Some(password))
        .unwrap_err();
    assert!(self_err.to_string().contains("active profile"));
}

#[test]
fn test_encrypted_json_helpers_reject_corrupt_and_locked_state() {
    use human_money_core::app_service::AppFacadeError;

    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_json_hardening_{}", uuid::Uuid::new_v4())),
    );
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Test Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let state = crate::test_support::create_test_state(alice_service);
    let mut service = state.lock_service().unwrap();

    // Missing keys cleanly return defaults or initialize defaults
    let book: crate::models::FrontendAddressBook =
        super::load_store_or_default(&mut service, super::STORE_ADDRESS_BOOK, Some(password))
            .unwrap();
    assert!(book.contacts.is_empty());
    assert!(state
        .load_ui_preferences(&mut service, Some(password))
        .is_ok());
    assert!(state
        .load_security_policy(&mut service, Some(password))
        .is_ok());
    assert!(state
        .load_internal_lifecycle(&mut service, Some(password))
        .is_ok());

    // Missing session / wrong auth propagates error instead of silent fallback
    assert!(matches!(
        state.load_ui_preferences(&mut service, None),
        Err(AppFacadeError::SessionNotActive(_))
    ));
    assert!(matches!(
        state.load_security_policy(&mut service, None),
        Err(AppFacadeError::SessionNotActive(_))
    ));
    assert!(matches!(
        state.load_contacts(&mut service, Some("wrong-password")),
        Err(AppFacadeError::Storage(
            human_money_core::StorageError::AuthenticationFailed
        ))
    ));

    // Corrupt JSON on disk MUST return AppFacadeError::Json (never silent default)
    for key in [
        super::STORE_UI_PREFERENCES.key,
        super::STORE_SECURITY_POLICY.key,
        super::STORE_ADDRESS_BOOK.key,
        super::STORE_WOT_REGISTER.key,
        super::STORE_TRANSACTION_HISTORY.key,
    ] {
        service
            .save_blob(
                super::StorageTier::Sealed,
                key,
                b"{corrupt-json",
                Some(password),
            )
            .unwrap();
    }
    service
        .save_blob(
            super::StorageTier::DeviceState,
            super::STORE_INTERNAL_LIFECYCLE.key,
            b"{corrupt-json",
            Some(password),
        )
        .unwrap();
    assert!(matches!(
        state.load_ui_preferences(&mut service, Some(password)),
        Err(AppFacadeError::Json(_))
    ));
    assert!(matches!(
        state.load_security_policy(&mut service, Some(password)),
        Err(AppFacadeError::Json(_))
    ));
    assert!(matches!(
        state.load_internal_lifecycle(&mut service, Some(password)),
        Err(AppFacadeError::Json(_))
    ));
    assert!(matches!(
        state.load_contacts(&mut service, Some(password)),
        Err(AppFacadeError::Json(_))
    ));
    assert!(matches!(
        state.load_wot_register(&mut service, Some(password)),
        Err(AppFacadeError::Json(_))
    ));
    assert!(matches!(
        state.load_history_from_disk(&mut service, Some(password)),
        Err(AppFacadeError::Json(_))
    ));
}

#[test]
fn test_generic_revocation_helpers_for_descriptor_and_public_sync() {
    let notice = crate::sync_client::SyncRevocationNotice {
        write_url: "https://old.example.org/sync.php".to_string(),
        drop_pub: "aa".repeat(32),
        issued_at: 1000,
        effective_at: 2000,
        reason: Some("Umzug".to_string()),
        replacement: Some(crate::sync_client::SyncReplacementTarget {
            write_url: "https://new.example.org/sync.php".to_string(),
            read_url: "https://new.example.org/d".to_string(),
            drop_pub: "bb".repeat(32),
        }),
        signature: "00".repeat(64),
    };

    // 1. Grace-period ("deprecating", before sunset_at) can still be cancelled on HTTP 404
    let mut desc = FrontendSyncDescriptor::default();
    super::apply_revocation_notice(&mut desc, &notice, 1500);
    assert_eq!(desc.status, "deprecating");
    assert_eq!(desc.sunset_at, Some(2000));
    assert_eq!(desc.revocation_reason.as_deref(), Some("Umzug"));
    assert_eq!(
        desc.replacement.as_ref().map(|r| r.write_url.as_str()),
        Some("https://new.example.org/sync.php")
    );
    assert!(super::clear_revocation(&mut desc, "active", 1600));
    assert_eq!(desc.status, "active");
    assert!(desc.sunset_at.is_none());
    assert!(desc.revocation_reason.is_none());
    assert!(desc.replacement.is_none());
    assert!(!super::clear_revocation(&mut desc, "active", 1600));

    // 2. Once now_secs >= sunset_at, even a still-"deprecating" entry becomes sticky and cannot clear
    super::apply_revocation_notice(&mut desc, &notice, 1500);
    assert_eq!(desc.status, "deprecating");
    assert!(!super::clear_revocation(&mut desc, "active", 2000));
    assert_eq!(desc.status, "deprecating");
    assert_eq!(desc.sunset_at, Some(2000));
    assert_eq!(desc.revocation_reason.as_deref(), Some("Umzug"));
    assert_eq!(
        desc.replacement.as_ref().map(|r| r.read_url.as_str()),
        Some("https://new.example.org/d")
    );

    // 3. An already-"revoked" endpoint stays permanently sticky regardless of timestamp
    let mut pub_sync = crate::settings::StoredPublicSync::default();
    super::apply_revocation_notice(&mut pub_sync, &notice, 2500);
    assert_eq!(pub_sync.status, "revoked");
    assert_eq!(pub_sync.sunset_at, Some(2000));
    assert!(!super::clear_revocation(&mut pub_sync, "active", 2500));
    assert!(!super::clear_revocation(&mut pub_sync, "active", 1000));
    assert_eq!(pub_sync.status, "revoked");
    assert_eq!(pub_sync.sunset_at, Some(2000));
    assert_eq!(pub_sync.revocation_reason.as_deref(), Some("Umzug"));
    assert_eq!(
        pub_sync.replacement.as_ref().map(|r| r.drop_pub.as_str()),
        Some("bb".repeat(32).as_str())
    );
}

#[test]
fn test_split_config_stores_isolation_and_owner_checked_mutator() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_split_cfg_test_{}", uuid::Uuid::new_v4())),
    );
    let pw = "split-cfg-pw-2026";
    let alice_svc = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let alice_did = alice_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let state = crate::test_support::create_test_state(alice_svc);

    {
        let mut s = state.lock_service().unwrap();
        state
            .mutate_ui_preferences(&mut s, Some(pw), |p| {
                p.ui_mode = "expert".to_string();
            })
            .unwrap();
        state
            .mutate_security_policy(&mut s, Some(pw), |p| {
                p.session_timeout_seconds = 900;
            })
            .unwrap();
        state
            .mutate_internal_lifecycle(&mut s, Some(pw), |lc| {
                lc.pending_restore_l2_reconciliation = true;
            })
            .unwrap();
    }

    let session = crate::session::SessionToken {
        owner_did: alice_did.clone(),
        generation: state.current_session_generation(),
    };

    // Same owner & current generation: clears flag without clobbering UiPreferences or SecurityPolicy
    let updated = state
        .mutate_internal_lifecycle_for_session(&session, Some(pw), |lc| {
            lc.pending_restore_l2_reconciliation = false;
            lc.last_sync_backup_at = Some("2026-11-19T12:00:00Z".to_string());
            true
        })
        .unwrap()
        .expect("matching session must mutate lifecycle");
    assert!(!updated.pending_restore_l2_reconciliation);
    assert_eq!(
        updated.last_sync_backup_at.as_deref(),
        Some("2026-11-19T12:00:00Z")
    );

    let cfg = state.get_cached_app_config().unwrap();
    assert_eq!(cfg.ui_preferences.ui_mode, "expert");
    assert_eq!(cfg.security_policy.session_timeout_seconds, 900);

    // Stale owner DID: returns Ok(None) and does NOT touch store
    let stale_owner_session = crate::session::SessionToken {
        owner_did: "did:key:zStaleOwner".to_string(),
        generation: session.generation,
    };
    let stale = state
        .mutate_internal_lifecycle_for_session(&stale_owner_session, Some(pw), |lc| {
            lc.backup_dirty = true;
            true
        })
        .unwrap();
    assert!(stale.is_none());
    assert!(!state.get_cached_internal_lifecycle().unwrap().backup_dirty);

    // Stale generation: returns Ok(None) and does NOT touch store
    let stale_gen_session = crate::session::SessionToken {
        owner_did: alice_did,
        generation: session.generation.saturating_add(99),
    };
    let stale_gen = state
        .mutate_internal_lifecycle_for_session(&stale_gen_session, Some(pw), |lc| {
            lc.backup_dirty = true;
            true
        })
        .unwrap();
    assert!(stale_gen.is_none());

    // Logged-out / locked wallet: returns Ok(None) and does NOT touch store
    state.lock_service().unwrap().logout();
    let locked = state
        .mutate_internal_lifecycle_for_session(&session, Some(pw), |lc| {
            lc.backup_dirty = true;
            true
        })
        .unwrap();
    assert!(locked.is_none());
}

#[test]
fn test_canonicalize_did_rejects_prefixed_and_malformed_dids() {
    let kp = human_money_core::test_utils::ACTORS.bob.identity.clone();
    let root_did = human_money_core::crypto::create_user_id(&kp.public_key).unwrap();

    assert_eq!(super::canonicalize_did(&root_did).unwrap(), root_did);
    assert_eq!(
        super::canonicalize_did(&format!("  {} \n", root_did)).unwrap(),
        root_did
    );

    let broken_variants = [
        format!("shop-1:abc@{}", root_did),
        format!("fake@{}", root_did),
        format!(":abc@{}", root_did),
        format!("@{}", root_did),
        format!("a@b:abc@{}", root_did),
        format!("Shop:abc@{}", root_did),
        format!("{}\n{}", &root_did[..12], &root_did[12..]),
    ];
    for invalid in &broken_variants {
        let err = super::canonicalize_did(invalid).unwrap_err();
        assert!(
            matches!(err, humoco_wot::WotError::InvalidDid(_)),
            "canonicalize_did must return InvalidDid for '{invalid}', got: {err:?}"
        );
    }
}

#[test]
fn test_known_lock_heads_sidecar_persists_without_advancing_seal_nonce() {
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::models::layer2_api::{LockReceipt, LockReceiptKind};

    let temp_dir = TempDirGuard(std::env::temp_dir().join(format!(
        "humoco_known_lock_heads_test_{}",
        uuid::Uuid::new_v4()
    )));
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Test Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let state = crate::test_support::create_test_state(alice_service);
    let mut service = state.service.lock().unwrap();

    let seal_before = service.get_current_seal().unwrap();
    let lock_sk = SigningKey::from_bytes(&[0x11u8; 32]);
    let lock_pub = lock_sk.verifying_key().to_bytes();
    let anchor_id = [0x99u8; 32];
    let mut receipt = LockReceipt {
        kind: LockReceiptKind::FirstWrite,
        lock_pub,
        bucket: human_money_core::humoco_proto::derive_bucket(&anchor_id, &lock_pub),
        slot: [0x33u8; 32],
        child_lock: [0x44u8; 32],
        entry_hash: [0x55u8; 32],
        retain_until_quarter: 20271,
        manifest_revision: 1,
        write_seq: 1,
        bucket_head: [0x66u8; 32],
        recipient_nonce: [0x77u8; 32],
        sig: [0u8; 64],
    };
    let digest = receipt.digest();
    receipt.sig = lock_sk.sign(&digest).to_bytes();

    super::record_known_head_receipts(
        &mut service,
        &anchor_id,
        std::slice::from_ref(&receipt),
        Some(password),
    )
    .unwrap();

    let loaded =
        super::load_known_head_receipts_for_anchor(&mut service, &anchor_id, Some(password))
            .expect("valid sidecar should load");
    assert_eq!(loaded.get(&lock_pub), Some(&receipt));

    assert!(service
        .load_blob(
            super::StorageTier::DeviceState,
            super::STORE_KNOWN_LOCK_HEADS.key,
            Some(password),
        )
        .is_ok());
    let main_err = service
        .load_blob(
            super::StorageTier::Sealed,
            super::STORE_KNOWN_LOCK_HEADS.key,
            Some(password),
        )
        .unwrap_err();
    assert!(matches!(
        main_err,
        super::AppFacadeError::Storage(human_money_core::StorageError::NotFound)
    ));

    // Corrupt JSON inside DeviceState must fail closed rather than silently returning empty map.
    service
        .save_blob(
            super::StorageTier::DeviceState,
            super::STORE_KNOWN_LOCK_HEADS.key,
            b"{corrupt-sidecar",
            Some(password),
        )
        .unwrap();
    let load_corrupt_err =
        super::load_known_head_receipts_for_anchor(&mut service, &anchor_id, Some(password))
            .unwrap_err();
    assert_eq!(load_corrupt_err.code, "error.internal.unknown");
    assert!(
        load_corrupt_err.message.contains("key must be a string"),
        "unexpected corrupt sidecar load error: {}",
        load_corrupt_err.message
    );
    let record_corrupt_err = super::record_known_head_receipts(
        &mut service,
        &anchor_id,
        std::slice::from_ref(&receipt),
        Some(password),
    )
    .unwrap_err();
    assert_eq!(record_corrupt_err.code, "error.internal.unknown");
    assert!(
        record_corrupt_err.message.contains("key must be a string"),
        "unexpected corrupt sidecar record error: {}",
        record_corrupt_err.message
    );

    let seal_after = service.get_current_seal().unwrap();
    assert_eq!(
        serde_json::to_value(&seal_after).unwrap(),
        serde_json::to_value(&seal_before).unwrap()
    );
}

#[test]
fn test_profile_session_lock_cross_instance_raii_and_validation() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_session_lock_test_{}", uuid::Uuid::new_v4())),
    );
    let lock_dir = temp_dir.0.join("session_locks");

    let s1 = super::AppService::new(&temp_dir.0.join("w1")).unwrap();
    let s2 = super::AppService::new(&temp_dir.0.join("w2")).unwrap();
    let state1 = super::AppState::new(s1).with_session_lock_dir(lock_dir.clone());
    let state2 = super::AppState::new(s2).with_session_lock_dir(lock_dir.clone());

    // 1. Instance 1 acquires and commits profile_a
    let pending1 = state1.acquire_profile_lock("profile_a").unwrap();
    state1.commit_profile_lock(pending1);

    // 2. Instance 2 is blocked on profile_a while Instance 1 holds the RAII lock
    let err = state2.acquire_profile_lock("profile_a").err().unwrap();
    assert_eq!(err.code, "error.auth.profileAlreadyOpen");

    // 3. Instance 2 can open profile_b in parallel
    let pending_b = state2.acquire_profile_lock("profile_b").unwrap();
    state2.commit_profile_lock(pending_b);
    state2.release_profile_lock();

    // 4. Idempotency: Instance 1 re-acquiring its own active profile succeeds without blocking
    let reacquire = state1.acquire_profile_lock("profile_a").unwrap();
    assert!(matches!(reacquire, super::PendingProfileLock::AlreadyHeld));
    state1.commit_profile_lock(reacquire);
    assert_eq!(
        state2.acquire_profile_lock("profile_a").err().unwrap().code,
        "error.auth.profileAlreadyOpen"
    );

    // 5. After Instance 1 releases, Instance 2 can acquire and RAII-drop rolls back
    state1.release_profile_lock();
    {
        let uncommitted = state2.acquire_profile_lock("profile_a").unwrap();
        assert!(matches!(
            uncommitted,
            super::PendingProfileLock::Acquired(_)
        ));
        // Dropped here without commit -> lock released immediately
    }
    let after_rollback = state1.acquire_profile_lock("profile_a").unwrap();
    state1.commit_profile_lock(after_rollback);
    state1.release_profile_lock_if_matching("profile_a");
    // K2: flock-backed .lock file stays on disk and is never unlinked while Instance 2 can acquire cleanly.
    assert!(lock_dir.join("profile_a.lock").exists());
    assert!(matches!(
        state2.acquire_profile_lock("profile_a").unwrap(),
        super::PendingProfileLock::Acquired(_)
    ));

    // 6. Path traversal / invalid folder names are rejected with exact message
    for invalid_name in ["../escape", "a/b", "a\\b", "..", ""] {
        let name_err = state1
            .acquire_profile_lock(invalid_name)
            .err()
            .expect("invalid folder name must be rejected");
        assert_eq!(
            name_err.message, "Invalid profile folder name",
            "unexpected error for '{invalid_name}'"
        );
    }
}

#[test]
fn h1_save_contact_preserve_manual_card_keeps_card_on_trust_reset() {
    use humoco_market::CardStore;

    let dir_alice = TempDirGuard(crate::test_support::temp_test_dir("h1_card_alice"));
    let dir_bob = TempDirGuard(crate::test_support::temp_test_dir("h1_card_bob"));
    let pw = "StrongPw-H1-Card!";

    let alice_state = super::AppState::new(crate::test_support::setup_test_app(
        &dir_alice.0,
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    ));
    let bob_state = super::AppState::new(crate::test_support::setup_test_app(
        &dir_bob.0,
        "Bob",
        crate::test_support::BOB_PHRASE,
        pw,
    ));
    let alice_did = alice_state
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let prof = crate::services::market_service::save_my_market_profile_impl(
        crate::models::FrontendSaveMyMarketProfileRequest {
            profile: crate::models::FrontendUserProfile {
                first_name: Some("Alice".to_string()),
                ..Default::default()
            },
            visibility: Default::default(),
            skills: vec![],
            max_hops: 2,
            validity_years: 2,
            allow_inquiries: true,
            published: Some(true),
        },
        Some(pw.to_string()),
        &alice_state,
    )
    .unwrap();
    let share_uri = prof.share_uri.unwrap();

    crate::services::market_service::import_contact_card_impl(
        share_uri,
        Some(pw.to_string()),
        &bob_state,
    )
    .unwrap();

    {
        let mut s = bob_state.service.lock().unwrap();
        let trusted = crate::models::FrontendContact {
            did: alice_did.clone(),
            profile: crate::models::FrontendUserProfile {
                first_name: Some("Alice".to_string()),
                ..Default::default()
            },
            tags: vec![],
            added_at: chrono::Utc::now().to_rfc3339(),
            notes: None,
            trust_level: Some(2),
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![],
            cosigner_veto_pub: None,
        };
        bob_state
            .save_contact_with_options(&mut s, trusted, Some(pw), true)
            .unwrap();

        let reset = crate::models::FrontendContact {
            did: alice_did.clone(),
            profile: crate::models::FrontendUserProfile {
                first_name: Some("Alice".to_string()),
                ..Default::default()
            },
            tags: vec![],
            added_at: chrono::Utc::now().to_rfc3339(),
            notes: None,
            trust_level: None,
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![],
            cosigner_veto_pub: None,
        };
        bob_state
            .save_contact_with_options(&mut s, reset, Some(pw), true)
            .unwrap();

        let store: CardStore = super::load_store_opt(&mut s, super::STORE_MARKET_CARDS, Some(pw))
            .unwrap()
            .unwrap();
        let can_alice = super::canonicalize_did(&alice_did).unwrap();
        assert!(
            store.cards.values().any(|sc| {
                super::canonicalize_did(&sc.card.payload.did)
                    .ok()
                    .as_deref()
                    == Some(can_alice.as_str())
            }),
            "H1: preserve_manual_card=true must keep manually imported card in CardStore"
        );
    }
}

fn setup_s03_alice_and_bob(
    label: &str,
    pw: &str,
) -> (TempDirGuard, super::AppState, super::AppState, String) {
    let dir = TempDirGuard(crate::test_support::temp_test_dir(label));
    let alice_svc = crate::test_support::setup_test_app(
        &dir.0.join("alice"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let bob_svc = crate::test_support::setup_test_app(
        &dir.0.join("bob"),
        "Bob",
        crate::test_support::BOB_PHRASE,
        pw,
    );
    let bob_did = bob_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let state = crate::test_support::create_test_state(alice_svc);
    let bob_state = crate::test_support::create_test_state(bob_svc);
    (dir, state, bob_state, bob_did)
}

fn publish_market_profile(state: &super::AppState, name: &str, pw: &str) {
    crate::services::market_service::save_my_market_profile_impl(
        crate::models::FrontendSaveMyMarketProfileRequest {
            profile: crate::models::FrontendUserProfile {
                first_name: Some(name.to_string()),
                ..Default::default()
            },
            visibility: Default::default(),
            skills: vec![],
            max_hops: 2,
            validity_years: 2,
            allow_inquiries: true,
            published: Some(true),
        },
        Some(pw.to_string()),
        state,
    )
    .unwrap();
}

#[test]
fn s03_truncate_did_handles_multibyte_utf8_and_known_heads_enforce_bucket_binding() {
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::models::layer2_api::{LockReceipt, LockReceiptKind};

    let utf8_did = "äöüäöüäöüäöüäöüäö";
    assert_eq!(super::truncate_did(utf8_did), "äöüäöüäö…öüäö");

    let pw = "StrongPw-S03-State!";
    let (_dir, state, _bob_state, _bob_did) = setup_s03_alice_and_bob("s03_bucket", pw);
    let mut service = state.service.lock().unwrap();

    let lock_sk = SigningKey::from_bytes(&[0x33u8; 32]);
    let lock_pub = lock_sk.verifying_key().to_bytes();
    let anchor_a = [0xAAu8; 32];
    let anchor_b = [0xBBu8; 32];
    let wrong_bucket = human_money_core::humoco_proto::derive_bucket(&anchor_b, &lock_pub);

    let mut wrong_receipt = LockReceipt {
        kind: LockReceiptKind::FirstWrite,
        lock_pub,
        bucket: wrong_bucket,
        slot: [0x12u8; 32],
        child_lock: [0x34u8; 32],
        entry_hash: [0x56u8; 32],
        retain_until_quarter: 20271,
        manifest_revision: 1,
        write_seq: 1,
        bucket_head: [0x78u8; 32],
        recipient_nonce: [0x9Au8; 32],
        sig: [0u8; 64],
    };
    wrong_receipt.sig = lock_sk.sign(&wrong_receipt.digest()).to_bytes();

    super::record_known_head_receipts(
        &mut service,
        &anchor_a,
        std::slice::from_ref(&wrong_receipt),
        Some(pw),
    )
    .unwrap();
    let loaded =
        super::load_known_head_receipts_for_anchor(&mut service, &anchor_a, Some(pw)).unwrap();
    assert!(
        loaded.is_empty(),
        "Receipt bound to anchor_b bucket must NOT be recorded under anchor_a"
    );

    let mut tampered_heads = super::KnownLockHeadsState::default();
    tampered_heads.heads.insert(
        format!(
            "{}:{}",
            human_money_core::hex::encode(anchor_a),
            human_money_core::hex::encode(lock_pub)
        ),
        wrong_receipt,
    );
    super::save_store(
        &mut service,
        super::STORE_KNOWN_LOCK_HEADS,
        &tampered_heads,
        Some(pw),
    )
    .unwrap();
    let load_err =
        super::load_known_head_receipts_for_anchor(&mut service, &anchor_a, Some(pw)).unwrap_err();
    assert!(
        load_err
            .message
            .contains("Corrupt anti-rollback head receipt entry"),
        "unexpected wrong-bucket error: {}",
        load_err.message
    );
}

#[test]
fn s03_piggybacked_contact_card_clamps_direct_sender_hops_to_one() {
    let pw = "StrongPw-S03-Card!";
    let (_dir, state, bob_state, bob_did) = setup_s03_alice_and_bob("s03_hops", pw);
    publish_market_profile(&bob_state, "Bob", pw);

    let bob_card = {
        let mut bs = bob_state.service.lock().unwrap();
        super::load_store_opt(&mut bs, super::STORE_OWN_MARKET_PROFILE, Some(pw))
            .unwrap()
            .unwrap()
            .last_card
            .unwrap()
    };
    let bob_wire =
        humoco_market::render_wire(&bob_card, 2, humoco_market::WireFilter::Full).unwrap();
    let bob_env_json = serde_json::to_string(&humoco_market::CardEnvelope {
        card_wire: bob_wire,
        hops: 2,
    })
    .unwrap();

    let mut service = state.service.lock().unwrap();
    state.try_import_piggybacked_contact_card(
        &mut service,
        Some(&bob_env_json),
        Some(&bob_did),
        Some(pw),
    );
    let card_store = super::load_store_opt(&mut service, super::STORE_MARKET_CARDS, Some(pw))
        .unwrap()
        .unwrap();
    assert_eq!(card_store.cards.get(&bob_did).map(|c| c.hops), Some(1));
}

#[test]
fn s03_delete_contact_is_atomic_on_corrupt_wot_and_bumps_own_card_version() {
    let pw = "StrongPw-S03-Delete!";
    let (_dir, state, _bob_state, bob_did) = setup_s03_alice_and_bob("s03_del", pw);
    publish_market_profile(&state, "Alice", pw);

    let mut service = state.service.lock().unwrap();
    let bob_contact = FrontendContact {
        did: bob_did.clone(),
        profile: FrontendUserProfile {
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: chrono::Utc::now().to_rfc3339(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(2),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![],
        cosigner_veto_pub: None,
    };
    state
        .save_contact(&mut service, bob_contact, Some(pw))
        .unwrap();

    let valid_wot = state.load_wot_register(&mut service, Some(pw)).unwrap();
    let card_v_before =
        super::load_store_opt(&mut service, super::STORE_OWN_MARKET_PROFILE, Some(pw))
            .unwrap()
            .unwrap()
            .last_card
            .unwrap()
            .payload
            .v;

    service
        .save_blob(
            super::StorageTier::Sealed,
            super::STORE_WOT_REGISTER.key,
            b"{corrupt-wot-json",
            Some(pw),
        )
        .unwrap();
    state.write_cache_slot_for_service(&service, |c| &mut c.wot, None);

    let del_res = state.delete_contact(&mut service, &bob_did, Some(pw));
    assert!(
        matches!(del_res, Err(super::AppFacadeError::Json(_))),
        "delete_contact must propagate AppFacadeError::Json, got: {del_res:?}"
    );
    let contacts_after = state.load_contacts(&mut service, Some(pw)).unwrap();
    assert!(contacts_after.iter().any(|c| c.did == bob_did));

    state
        .save_wot_register(&mut service, &valid_wot, Some(pw))
        .unwrap();
    state
        .delete_contact(&mut service, &bob_did, Some(pw))
        .unwrap();
    assert!(!state
        .load_contacts(&mut service, Some(pw))
        .unwrap()
        .iter()
        .any(|c| c.did == bob_did));

    let card_v_after =
        super::load_store_opt(&mut service, super::STORE_OWN_MARKET_PROFILE, Some(pw))
            .unwrap()
            .unwrap()
            .last_card
            .unwrap()
            .payload
            .v;
    assert!(card_v_after > card_v_before);
}

#[test]
fn s09_x4_stale_generation_caches_are_isolated_and_rejected() {
    use std::sync::atomic::Ordering;

    let dir = TempDirGuard(crate::test_support::temp_test_dir("s09_x4_stale_gen"));
    let pw = "StrongPw-S09-X4!";
    let alice_svc = crate::test_support::setup_test_app(
        &dir.0.join("alice"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let alice_did = alice_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let state = crate::test_support::create_test_state(alice_svc);
    {
        let mut svc = state.lock_service().unwrap();
        state.initialize_profile_session(&mut svc, pw).unwrap();
    }

    let stale_gen = state.current_session_generation();
    let mut book = crate::models::FrontendAddressBook::default();
    book.contacts.insert(
        "did:key:zBob".to_string(),
        crate::models::FrontendContact {
            did: "did:key:zBob".to_string(),
            profile: crate::models::FrontendUserProfile {
                first_name: Some("Bob".to_string()),
                ..Default::default()
            },
            tags: vec![],
            added_at: chrono::Utc::now().to_rfc3339(),
            notes: None,
            trust_level: None,
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![],
            cosigner_veto_pub: None,
        },
    );
    let wot_reg = humoco_wot::TrustRegister::new(
        &super::canonicalize_did(&alice_did).unwrap(),
        humoco_wot::WotPolicy::default(),
    )
    .unwrap();

    {
        let mut guard = state.profile_caches.lock().unwrap();
        let caches = guard.as_mut().unwrap();
        assert_eq!(caches.generation, stale_gen);
        caches.contacts = Some(book);
        caches.events = Some(vec![]);
        caches.wot = Some(wot_reg);
        caches.ui_preferences = Some(crate::settings::UiPreferences {
            ui_mode: "expert".to_string(),
            ..Default::default()
        });
        caches.security_policy = Some(crate::settings::SecurityPolicy {
            session_timeout_seconds: 777,
            ..Default::default()
        });
        caches.internal_lifecycle = Some(crate::settings::InternalLifecycleState {
            backup_dirty: true,
            ..Default::default()
        });
        caches.history = Some(vec![]);
        caches.own_market_profile = Some(crate::models::StoredOwnMarketProfile::default());
        caches.recovery_owner = Some(None);
        caches.guardian_vault = Some(humoco_market::GuardianVaultStore::default());
        caches.app_notices = Some(crate::models::StoredAppNotices::default());
    }

    // Advance session_generation without updating ActiveProfileCaches.generation
    // (simulates a stale-generation cache struct).
    state.session_generation.fetch_add(1, Ordering::SeqCst);

    assert!(state.cache_contacts().is_none());
    assert!(state.cache_events().is_none());
    assert!(state.cache_wot().is_none());
    assert!(state.cache_ui_preferences().is_none());
    assert!(state.cache_security_policy().is_none());
    assert!(state.cache_internal_lifecycle().is_none());
    assert!(state.cache_history().is_none());
    assert!(state.cache_own_market_profile().is_none());
    assert!(state.cache_recovery_owner().is_none());
    assert!(state.cache_guardian_vault().is_none());
    assert!(state.cache_app_notices().is_none());

    assert!(matches!(
        state.get_cached_app_config(),
        Err(super::AppFacadeError::App(
            human_money_core::error::AppError::StateConflict { ref message }
        )) if message == "AppConfig caches not loaded"
    ));
    assert!(matches!(
        state.get_cached_contacts(),
        Err(super::AppFacadeError::App(
            human_money_core::error::AppError::StateConflict { ref message }
        )) if message == "Contacts cache not initialized"
    ));
    assert!(matches!(
        state.get_hydrated_history(),
        Err(super::AppFacadeError::App(
            human_money_core::error::AppError::StateConflict { ref message }
        )) if message == "History cache not initialized"
    ));

    let saw_stale = state.with_cached_contacts_mut(|opt| {
        let saw = opt.is_some();
        *opt = None;
        saw
    });
    assert!(
        !saw_stale,
        "with_cached_contacts_mut must not read stale contacts"
    );

    state.set_cached_contacts(None);
    state.set_cached_security_policy(None);
    state.set_cached_security_policy(Some(crate::settings::SecurityPolicy {
        session_timeout_seconds: 999,
        ..Default::default()
    }));
    {
        let guard = state.profile_caches.lock().unwrap();
        let stale_caches = guard.as_ref().unwrap();
        assert!(
            stale_caches.contacts.is_some(),
            "stale-generation ActiveProfileCaches.contacts must not be mutated"
        );
        assert_eq!(
            stale_caches
                .security_policy
                .as_ref()
                .map(|p| p.session_timeout_seconds),
            Some(777),
            "stale-generation ActiveProfileCaches.security_policy must not be mutated"
        );
    }

    state.clear_all_caches();
    let saw_none = state.with_cached_contacts_mut(|opt| {
        let saw = opt.is_some();
        *opt = Some(crate::models::FrontendAddressBook::default());
        saw
    });
    assert!(!saw_none);
    assert!(state.profile_caches.lock().unwrap().is_none());
}

fn seed_initial_batch_commit(
    state: &super::AppState,
    svc: &mut human_money_core::app_service::AppService,
    pw: &str,
) {
    let mut initial_book = crate::models::FrontendAddressBook::default();
    initial_book.contacts.insert(
        "did:key:zInitial".to_string(),
        FrontendContact {
            did: "did:key:zInitial".to_string(),
            profile: FrontendUserProfile {
                first_name: Some("Initial".to_string()),
                ..Default::default()
            },
            tags: vec![],
            added_at: chrono::Utc::now().to_rfc3339(),
            notes: None,
            trust_level: None,
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![],
            cosigner_veto_pub: None,
        },
    );
    let mut init_batch = super::ProfileBatchCommit::new();
    init_batch
        .security_policy(crate::settings::SecurityPolicy {
            session_timeout_seconds: 300,
            ..Default::default()
        })
        .ui_preferences(crate::settings::UiPreferences {
            ui_mode: "simple".to_string(),
            ..Default::default()
        })
        .own_market_profile(crate::models::StoredOwnMarketProfile {
            max_hops: 1,
            published: false,
            ..Default::default()
        })
        .sync_admin(make_own_sync_admin(
            "https://old.example.org/sync.php",
            "https://old.example.org/d",
            "aa".repeat(32),
            None,
        ))
        .contacts(initial_book);
    init_batch.commit(state, svc, Some(pw)).unwrap();
}

#[test]
fn s09_encrypted_batch_commit_atomicity_and_rollback() {
    let dir = TempDirGuard(crate::test_support::temp_test_dir(
        "s09_batch_commit_rollback",
    ));
    let pw = "StrongPw-S09-Batch!";
    let alice_svc = crate::test_support::setup_test_app(
        &dir.0.join("alice"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let state = crate::test_support::create_test_state(alice_svc);
    let mut svc = state.lock_service().unwrap();
    state.initialize_profile_session(&mut svc, pw).unwrap();
    seed_initial_batch_commit(&state, &mut svc, pw);

    assert_eq!(
        state
            .cache_security_policy()
            .map(|p| p.session_timeout_seconds),
        Some(300)
    );
    assert_eq!(
        state.cache_ui_preferences().map(|p| p.ui_mode),
        Some("simple".to_string())
    );
    assert_eq!(
        state.cache_own_market_profile().map(|p| p.max_hops),
        Some(1)
    );
    assert_eq!(
        state
            .read_cache_slot_for_service(&svc, |c| &c.own_sync_descriptor)
            .flatten()
            .map(|d| d.write_url),
        Some("https://old.example.org/sync.php".to_string())
    );
    assert!(state
        .cache_contacts()
        .is_some_and(|ab| ab.contacts.contains_key("did:key:zInitial")));

    // Attempt a batch commit that fails in save_encrypted_batch (wrong password):
    // RAM caches and disk must remain completely unchanged.
    let mut failing_batch = super::ProfileBatchCommit::new();
    failing_batch
        .security_policy(crate::settings::SecurityPolicy {
            session_timeout_seconds: 999,
            ..Default::default()
        })
        .ui_preferences(crate::settings::UiPreferences {
            ui_mode: "expert".to_string(),
            ..Default::default()
        })
        .own_market_profile(crate::models::StoredOwnMarketProfile {
            max_hops: 3,
            published: true,
            ..Default::default()
        })
        .clear_sync_admin()
        .contacts(crate::models::FrontendAddressBook::default());
    let err = failing_batch
        .commit(&state, &mut svc, Some("wrong-password"))
        .unwrap_err();
    assert!(
        matches!(
            err,
            super::AppFacadeError::Storage(human_money_core::StorageError::AuthenticationFailed)
        ),
        "unexpected commit failure variant: {err:?}"
    );

    assert_eq!(
        state
            .cache_security_policy()
            .map(|p| p.session_timeout_seconds),
        Some(300)
    );
    assert_eq!(
        state.cache_ui_preferences().map(|p| p.ui_mode),
        Some("simple".to_string())
    );
    assert_eq!(
        state.cache_own_market_profile().map(|p| p.max_hops),
        Some(1)
    );
    assert_eq!(
        state
            .read_cache_slot_for_service(&svc, |c| &c.own_sync_descriptor)
            .flatten()
            .map(|d| d.write_url),
        Some("https://old.example.org/sync.php".to_string())
    );
    assert!(state
        .cache_contacts()
        .is_some_and(|ab| ab.contacts.contains_key("did:key:zInitial")));

    // Successful clear_sync_admin updates own_sync_descriptor to Some(None) atomically.
    let mut clear_batch = super::ProfileBatchCommit::new();
    clear_batch.clear_sync_admin();
    clear_batch.commit(&state, &mut svc, Some(pw)).unwrap();
    assert_eq!(
        state.read_cache_slot_for_service(&svc, |c| &c.own_sync_descriptor),
        Some(None)
    );

    // AuthorizedSession accessors and Debug redaction.
    drop(svc);
    let auth = state
        .authorize_session(super::RequiredAccess::Full, Some(pw))
        .unwrap();
    assert_eq!(auth.pw(), Some(pw));
    assert_eq!(auth.generation(), state.current_session_generation());
    assert!(!auth.owner_did().is_empty());
    assert!(!format!("{auth:?}").contains(pw));
}

#[test]
fn s11_x3_save_contact_rejects_invalid_sync_descriptors_and_allows_unprobed_qr() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_s11_x3_save_{}", uuid::Uuid::new_v4())),
    );
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let bob_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("bob"),
        "Bob",
        crate::test_support::BOB_PHRASE,
        password,
    );
    let bob_did = bob_service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let state = crate::test_support::create_test_state(alice_service);
    let mut service = state.service.lock().unwrap();

    let mk_contact = |syncs: Vec<FrontendSyncDescriptor>| FrontendContact {
        did: bob_did.clone(),
        profile: FrontendUserProfile {
            id: Some(bob_did.clone()),
            first_name: Some("Bob".to_string()),
            ..Default::default()
        },
        tags: vec![],
        added_at: Utc::now().to_rfc3339(),
        notes: None,
        trust_level: Some(2),
        desired_hops: Some(1),
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs,
        cosigner_veto_pub: None,
    };

    let valid_pub = crate::test_support::test_ed25519_pub_hex(0x41);

    // 1. Reject weak small-order Ed25519 drop_pub
    let err_weak = state
        .save_contact_with_options(
            &mut service,
            mk_contact(vec![FrontendSyncDescriptor {
                write_url: "https://peer.example.org/sync.php".to_string(),
                read_url: "https://peer.example.org/d".to_string(),
                drop_pub: "00".repeat(32),
                status: "active".to_string(),
                ..Default::default()
            }]),
            Some(password),
            false,
        )
        .unwrap_err();
    assert!(matches!(
        err_weak,
        super::AppFacadeError::ValidationFailed(_)
    ));

    // 2. Reject SSRF private/link-local IP URL
    let err_ssrf = state
        .save_contact_with_options(
            &mut service,
            mk_contact(vec![FrontendSyncDescriptor {
                write_url: "https://169.254.169.254/sync.php".to_string(),
                read_url: "https://169.254.169.254/d".to_string(),
                drop_pub: valid_pub.clone(),
                status: "active".to_string(),
                ..Default::default()
            }]),
            Some(password),
            false,
        )
        .unwrap_err();
    assert!(matches!(
        err_ssrf,
        super::AppFacadeError::ValidationFailed(_)
    ));

    // 3. Reject malformed slot_id
    let err_slot = state
        .save_contact_with_options(
            &mut service,
            mk_contact(vec![FrontendSyncDescriptor {
                write_url: "https://peer.example.org/sync.php".to_string(),
                read_url: "https://peer.example.org/d".to_string(),
                slot_id: Some("not-a-valid-slot".to_string()),
                drop_pub: valid_pub.clone(),
                status: "active".to_string(),
                ..Default::default()
            }]),
            Some(password),
            false,
        )
        .unwrap_err();
    assert!(matches!(
        err_slot,
        super::AppFacadeError::ValidationFailed(_)
    ));

    // 4. Reject incomplete replacement target
    let err_rep = state
        .save_contact_with_options(
            &mut service,
            mk_contact(vec![FrontendSyncDescriptor {
                write_url: "https://peer.example.org/sync.php".to_string(),
                read_url: "https://peer.example.org/d".to_string(),
                drop_pub: valid_pub,
                status: "deprecating".to_string(),
                replacement: Some(crate::models::FrontendSyncReplacementTarget {
                    write_url: "https://new.example.org/sync.php".to_string(),
                    read_url: "https://new.example.org/d".to_string(),
                    drop_pub: String::new(),
                }),
                ..Default::default()
            }]),
            Some(password),
            false,
        )
        .unwrap_err();
    assert!(matches!(
        err_rep,
        super::AppFacadeError::ValidationFailed(_)
    ));

    // 5. Preserve unprobed QR write_url-only import (read_url, drop_pub, slot_id empty, replacement None)
    state
        .save_contact_with_options(
            &mut service,
            mk_contact(vec![FrontendSyncDescriptor {
                write_url: "https://qr-peer.example.org/sync.php".to_string(),
                read_url: String::new(),
                slot_id: None,
                drop_pub: String::new(),
                status: "unverified".to_string(),
                ..Default::default()
            }]),
            Some(password),
            false,
        )
        .expect("unprobed write_url-only QR import must remain allowed");

    let saved = state.load_contacts(&mut service, Some(password)).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].syncs.len(), 1);
    assert_eq!(
        saved[0].syncs[0].write_url,
        "https://qr-peer.example.org/sync.php"
    );
}

#[test]
fn s11_x3_card_sync_update_sanitizes_bad_and_revoked_drops_without_aborting_valid_ones() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_s11_x3_card_{}", uuid::Uuid::new_v4())),
    );
    let password = "test-password-123";
    let alice_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        password,
    );
    let bob_service = crate::test_support::setup_test_app(
        &temp_dir.0.join("bob"),
        "Bob",
        crate::test_support::BOB_PHRASE,
        password,
    );
    let bob_did = bob_service
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
    let state = crate::test_support::create_test_state(alice_service);
    let mut service = state.service.lock().unwrap();

    state
        .save_contact(
            &mut service,
            FrontendContact {
                did: bob_did.clone(),
                profile: FrontendUserProfile {
                    id: Some(bob_did.clone()),
                    ..Default::default()
                },
                tags: vec![],
                added_at: Utc::now().to_rfc3339(),
                notes: None,
                trust_level: Some(2),
                desired_hops: Some(1),
                has_peer_list: false,
                peer_list_updated_at: None,
                syncs: vec![],
                cosigner_veto_pub: None,
            },
            Some(password),
        )
        .unwrap();

    let valid_pub_lower = crate::test_support::test_ed25519_pub_hex(0x42);
    let mixed_card_syncs = vec![
        FrontendSyncDescriptor {
            write_url: "https://revoked.example.org/sync.php".to_string(),
            read_url: "https://revoked.example.org/d".to_string(),
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x43),
            status: "revoked".to_string(),
            ..Default::default()
        },
        FrontendSyncDescriptor {
            write_url: "https://169.254.169.254/sync.php".to_string(),
            read_url: "https://169.254.169.254/d".to_string(),
            drop_pub: valid_pub_lower.clone(),
            status: "active".to_string(),
            ..Default::default()
        },
        FrontendSyncDescriptor {
            write_url: "https://weak.example.org/sync.php".to_string(),
            read_url: "https://weak.example.org/d".to_string(),
            drop_pub: "00".repeat(32),
            status: "active".to_string(),
            ..Default::default()
        },
        FrontendSyncDescriptor {
            write_url: "https://valid.example.org/sync.php".to_string(),
            read_url: "https://valid.example.org/d".to_string(),
            drop_pub: valid_pub_lower.to_ascii_uppercase(),
            status: "active".to_string(),
            ..Default::default()
        },
    ];

    let card_profile = human_money_core::models::profile::PublicProfile {
        first_name: Some("Robert".to_string()),
        ..Default::default()
    };

    let updated = state
        .update_contact_from_card(
            &mut service,
            &bob_did,
            &mixed_card_syncs,
            Some(&card_profile),
            Some(password),
        )
        .unwrap();
    assert!(updated);

    let saved = state.load_contacts(&mut service, Some(password)).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].profile.first_name.as_deref(), Some("Robert"));
    assert_eq!(saved[0].syncs.len(), 1);
    assert_eq!(
        saved[0].syncs[0].write_url,
        "https://valid.example.org/sync.php"
    );
    assert_eq!(saved[0].syncs[0].drop_pub, valid_pub_lower);
}

fn make_own_sync_admin(
    write_url: &str,
    read_url: &str,
    drop_pub: String,
    revocation: Option<crate::sync_client::SyncRevocationNotice>,
) -> super::StoredSyncAdmin {
    super::StoredSyncAdmin {
        descriptor: humoco_market::DropDescriptor {
            write_url: write_url.to_string(),
            read_url: read_url.to_string(),
            slot_id: None,
            drop_pub,
        },
        sync_index: 0,
        data_dir: "d".to_string(),
        max_members: 50,
        max_total_storage_mb: 100,
        max_user_storage_mb: 10,
        policies: Default::default(),
        allow: vec![],
        last_members_hash: Default::default(),
        revocation,
    }
}

#[test]
fn test_s03_s07_1_revoked_own_sync_excluded_from_descriptor_and_backup_targets() {
    let dir = TempDirGuard(crate::test_support::temp_test_dir("s03_s07_1_revoked_own"));
    let wallet_dir = dir.0.join("wallet");
    let pw = "StrongPassword123!";
    let svc = crate::test_support::setup_test_app(
        &wallet_dir,
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let state = crate::test_support::create_test_state(svc);

    let own_write = "https://own.example.org/sync.php".to_string();
    let own_read = "https://own.example.org/d".to_string();
    let own_drop_pub = crate::test_support::test_ed25519_pub_hex(0x31);
    let active_admin = make_own_sync_admin(&own_write, &own_read, own_drop_pub.clone(), None);

    {
        let mut s = state.lock_service().unwrap();
        state
            .mutate_security_policy(&mut s, Some(pw), |p| {
                p.session_timeout_seconds = 0;
                p.market_selected_syncs.clear();
                p.public_syncs.clear();
            })
            .unwrap();

        let mut init_batch = super::ProfileBatchCommit::new();
        init_batch.sync_admin(active_admin.clone());
        init_batch.commit(&state, &mut s, Some(pw)).unwrap();

        let own_desc = state
            .get_or_load_own_sync_descriptor(&mut s, Some(pw))
            .unwrap();
        assert_eq!(
            own_desc.as_ref().map(|d| d.write_url.as_str()),
            Some(own_write.as_str())
        );
        let active_targets = crate::services::common::collect_backup_sync_targets_with_service(
            &state,
            &mut s,
            Some(pw),
            None,
        )
        .unwrap();
        assert_eq!(active_targets.len(), 1);
        assert_eq!(active_targets[0].write_url, own_write);
    }

    assert!(
        crate::services::sync_engine::get_sync_overview_status_impl(Some(pw.to_string()), &state)
            .unwrap()
            .has_own_sync
    );

    // Revoke own StoredSyncAdmin via EncryptedBatchCommit (live cache update)
    let mut revoked_admin = active_admin;
    revoked_admin.revocation = Some(crate::sync_client::SyncRevocationNotice {
        write_url: "https://own.example.org/sync.php".to_string(),
        drop_pub: own_drop_pub,
        issued_at: 1_760_000_000,
        effective_at: 1_760_000_000,
        reason: Some("Server decommissioned".to_string()),
        replacement: None,
        signature: "00".repeat(64),
    });
    {
        let mut s = state.lock_service().unwrap();
        let mut rev_batch = super::ProfileBatchCommit::new();
        rev_batch.sync_admin(revoked_admin);
        rev_batch.commit(&state, &mut s, Some(pw)).unwrap();

        assert!(state
            .get_or_load_own_sync_descriptor(&mut s, Some(pw))
            .unwrap()
            .is_none());
        assert!(
            crate::services::common::collect_backup_sync_targets_with_service(
                &state,
                &mut s,
                Some(pw),
                None,
            )
            .unwrap()
            .is_empty()
        );
    }
    assert!(
        !crate::services::sync_engine::get_sync_overview_status_impl(Some(pw.to_string()), &state)
            .unwrap()
            .has_own_sync
    );

    // Fresh session initialization must also exclude revoked own sync
    let mut reloaded_svc = human_money_core::app_service::AppService::new(&wallet_dir).unwrap();
    let folder = reloaded_svc.list_profiles().unwrap()[0].folder_name.clone();
    reloaded_svc
        .login(&folder, pw, false, "device-drops-test".to_string())
        .unwrap();
    let reloaded_state = crate::test_support::create_test_state(
        human_money_core::app_service::AppService::new(&wallet_dir).unwrap(),
    );
    reloaded_state
        .initialize_profile_session(&mut reloaded_svc, pw)
        .unwrap();
    *reloaded_state.service.lock().unwrap() = reloaded_svc;

    {
        let mut s = reloaded_state.lock_service().unwrap();
        assert!(reloaded_state
            .get_or_load_own_sync_descriptor(&mut s, None)
            .unwrap()
            .is_none());
        assert!(
            crate::services::common::collect_backup_sync_targets_with_service(
                &reloaded_state,
                &mut s,
                None,
                None,
            )
            .unwrap()
            .is_empty()
        );
        let full_admin =
            crate::services::sync_engine::admin::load_stored_sync_admin_opt(&mut s, Some(pw))
                .unwrap()
                .expect("StoredSyncAdmin should still exist");
        assert_eq!(
            full_admin
                .revocation
                .as_ref()
                .and_then(|r| r.reason.as_deref()),
            Some("Server decommissioned")
        );
    }
    assert!(
        !crate::services::sync_engine::get_sync_overview_status_impl(None, &reloaded_state)
            .unwrap()
            .has_own_sync
    );

    // Also verify timeout == 0 cache-only fallback when Core session is locked
    {
        let mut s = reloaded_state.lock_service().unwrap();
        s.lock_session();
        assert!(reloaded_state
            .get_or_load_own_sync_descriptor(&mut s, None)
            .unwrap()
            .is_none());
    }
    assert!(
        !crate::services::sync_engine::get_sync_overview_status_impl(None, &reloaded_state)
            .unwrap()
            .has_own_sync
    );
}

#[test]
fn test_sync_wake_request_is_empty_and_merge_each_flag() {
    let empty = super::SyncWakeRequest::default();
    assert!(empty.is_empty());

    let single_flags = [
        super::SyncWakeRequest {
            seal: true,
            ..Default::default()
        },
        super::SyncWakeRequest {
            local_backup: true,
            ..Default::default()
        },
        super::SyncWakeRequest {
            sync_backup: true,
            ..Default::default()
        },
        super::SyncWakeRequest {
            sync_backup_force: true,
            ..Default::default()
        },
        super::SyncWakeRequest {
            post: true,
            ..Default::default()
        },
        super::SyncWakeRequest {
            market: true,
            ..Default::default()
        },
        super::SyncWakeRequest {
            market_force_upload: true,
            ..Default::default()
        },
        super::SyncWakeRequest {
            sync_members: true,
            ..Default::default()
        },
    ];
    for flag_req in single_flags {
        assert!(
            !flag_req.is_empty(),
            "single bit {:?} must not be empty",
            flag_req
        );

        let mut from_empty = super::SyncWakeRequest::default();
        from_empty.merge(flag_req);
        assert_eq!(from_empty, flag_req);

        let mut keep_existing = flag_req;
        keep_existing.merge(super::SyncWakeRequest::default());
        assert_eq!(keep_existing, flag_req);
    }

    let mut combined = super::SyncWakeRequest::default();
    for flag_req in single_flags {
        combined.merge(flag_req);
    }
    assert_eq!(
        combined,
        super::SyncWakeRequest {
            seal: true,
            local_backup: true,
            sync_backup: true,
            sync_backup_force: true,
            post: true,
            market: true,
            market_force_upload: true,
            sync_members: true,
        }
    );

    assert!(matches!(
        super::app_state_err("conflict msg".to_string()),
        super::AppFacadeError::App(human_money_core::error::AppError::StateConflict { message }) if message == "conflict msg"
    ));
}

#[test]
fn wave4_card_update_display_resolution_and_wot_bridge_from_card() {
    use ed25519_dalek::SigningKey;
    use human_money_core::crypto::create_user_id;
    use human_money_core::models::profile::PublicProfile;

    let mut book = crate::models::FrontendAddressBook::default();
    let bob_sk = SigningKey::from_bytes(&[42u8; 32]);
    let bob_did = create_user_id(&bob_sk.verifying_key()).unwrap();

    book.contacts.insert(
        bob_did.clone(),
        crate::models::FrontendContact {
            did: bob_did.clone(),
            profile: crate::models::FrontendUserProfile {
                first_name: Some("Onkel Bob".to_string()),
                ..Default::default()
            },
            tags: vec![],
            added_at: "2026-01-01T00:00:00Z".to_string(),
            notes: None,
            trust_level: Some(2),
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![],
            cosigner_veto_pub: None,
        },
    );

    let now = 1_750_000_000u64;
    let card = humoco_market::sign_sd_card(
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
                first_name: Some("Robert".to_string()),
                last_name: Some("Baker".to_string()),
            },
            2,
        )],
        &bob_sk,
    )
    .unwrap();
    let mut store = humoco_market::CardStore::default();
    let env = humoco_market::CardEnvelope {
        card_wire: humoco_market::render_wire(&card, 1, humoco_market::WireFilter::Full).unwrap(),
        hops: 1,
    };
    assert!(matches!(
        humoco_market::accept_envelope(&mut store, &env, now, 100, None, &|_| false),
        humoco_market::AcceptOutcome::Accepted { .. }
    ));

    let card_prof = humoco_market::extract_public_profile(&card);
    let drop = crate::models::FrontendSyncDescriptor {
        write_url: "https://sync.example.org/sync.php".to_string(),
        read_url: "https://sync.example.org/d".to_string(),
        drop_pub: "aa".repeat(32),
        ..Default::default()
    };
    assert!(super::apply_contact_update_from_card(
        &mut book,
        &bob_did,
        &[drop],
        Some(&card_prof),
    ));
    let updated_bob = book.contacts.get(&bob_did).unwrap();
    assert_eq!(updated_bob.profile.first_name.as_deref(), Some("Onkel Bob"));
    assert_eq!(updated_bob.syncs.len(), 1);

    assert_eq!(
        super::resolve_display_name(Some(&book), Some(&store), &bob_did).as_deref(),
        Some("Onkel Bob")
    );
    // CardStore fallback when contact is NOT in AddressBook
    let empty_book = crate::models::FrontendAddressBook::default();
    assert_eq!(
        super::resolve_display_name(Some(&empty_book), Some(&store), &bob_did).as_deref(),
        Some("Robert Baker")
    );
    let org_only = PublicProfile {
        id: Some(bob_did.clone()),
        organization: Some("Guild".to_string()),
        community: Some("Valley".to_string()),
        ..Default::default()
    };
    assert_eq!(
        super::format_public_profile_name(&org_only).as_deref(),
        Some("Guild")
    );
    assert_eq!(
        super::format_public_profile_name(&PublicProfile {
            community: Some("Valley".to_string()),
            ..org_only
        })
        .as_deref(),
        Some("Guild")
    );
    assert_eq!(
        super::format_public_profile_name(&PublicProfile {
            id: Some("did:key:zX".to_string()),
            community: Some("Valley".to_string()),
            ..Default::default()
        })
        .as_deref(),
        Some("Valley")
    );
}

#[test]
fn wave5_wot_bridge_name_resolved_from_cached_card_store() {
    use ed25519_dalek::SigningKey;
    use human_money_core::crypto::create_user_id;

    let dir_wot = TempDirGuard(crate::test_support::temp_test_dir("wave5_wot_bridge_card"));
    let pw_wot = "TestPassword123!";
    let alice_svc = crate::test_support::setup_test_app(
        &dir_wot.0.join("alice"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw_wot,
    );
    let alice_state = crate::test_support::create_test_state(alice_svc);
    let bob_sk = SigningKey::from_bytes(&[91u8; 32]);
    let bob_did = create_user_id(&bob_sk.verifying_key()).unwrap();
    let carol_sk = SigningKey::from_bytes(&[77u8; 32]);
    let carol_did = create_user_id(&carol_sk.verifying_key()).unwrap();
    let alice_did = {
        let s = alice_state.service.lock().unwrap();
        super::canonicalize_did(&s.with_wallet(|w| w.get_user_id().to_string()).unwrap()).unwrap()
    };

    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let bob_card = humoco_market::sign_sd_card(
        humoco_market::CardPayloadInput {
            did: bob_did.clone(),
            v: 1,
            valid_until: now + 86_400,
            max_hops: 2,
            ad_count: 0,
            allow_inquiries: false,
            drops: vec![],
            cosigner_veto_pub: None,
        },
        vec![(
            humoco_market::CardItem::Name {
                first_name: Some("Robert".to_string()),
                last_name: Some("Baker".to_string()),
            },
            2,
        )],
        &bob_sk,
    )
    .unwrap();
    let mut store = humoco_market::CardStore::default();
    let env = humoco_market::CardEnvelope {
        card_wire: humoco_market::render_wire(&bob_card, 1, humoco_market::WireFilter::Full)
            .unwrap(),
        hops: 1,
    };
    assert!(matches!(
        humoco_market::accept_envelope(&mut store, &env, now, 100, None, &|_| false),
        humoco_market::AcceptOutcome::Accepted { .. }
    ));

    let mut reg =
        humoco_wot::TrustRegister::new(&alice_did, humoco_wot::WotPolicy::default()).unwrap();
    reg.set_contact_trust(&bob_did, 3, 2, now).unwrap();
    let bob_signer = humoco_wot::Ed25519WotSigner::new(bob_sk).unwrap();
    let (_, bob_stored_list) =
        humoco_wot::create_and_sign_sd_jwt(&bob_signer, 1, now, 2, &[(carol_did.clone(), 2, 2)])
            .unwrap();
    reg.raw_list_store.insert(bob_did, bob_stored_list);

    let mut s = alice_state.service.lock().unwrap();
    alice_state
        .save_wot_register(&mut s, &reg, Some(pw_wot))
        .unwrap();
    alice_state
        .save_card_store(&mut s, &store, Some(pw_wot))
        .unwrap();
    let trust_dto = s
        .with_wallet(|w| alice_state.evaluate_voucher_trust_internal(w, &carol_did, &[]))
        .unwrap();
    assert_eq!(
        trust_dto.primary_bridge_name.as_deref(),
        Some("Robert Baker")
    );
    assert_eq!(trust_dto.best_path_names, vec!["Robert Baker".to_string()]);
}

#[test]
fn wave5_revocation_replacement_appends_to_third_sync_slot() {
    use ed25519_dalek::SigningKey;
    use human_money_core::crypto::create_user_id;

    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let bob_sk = SigningKey::from_bytes(&[92u8; 32]);
    let bob_did = create_user_id(&bob_sk.verifying_key()).unwrap();
    let mut rev_book = crate::models::FrontendAddressBook::default();
    let s1 = crate::models::FrontendSyncDescriptor {
        write_url: "https://s1.example.org/sync.php".to_string(),
        read_url: "https://s1.example.org/d".to_string(),
        drop_pub: "11".repeat(32),
        status: "active".to_string(),
        ..Default::default()
    };
    let s2 = crate::models::FrontendSyncDescriptor {
        write_url: "https://s2.example.org/sync.php".to_string(),
        read_url: "https://s2.example.org/d".to_string(),
        drop_pub: "22".repeat(32),
        status: "active".to_string(),
        ..Default::default()
    };
    rev_book.contacts.insert(
        bob_did.clone(),
        crate::models::FrontendContact {
            did: bob_did,
            profile: Default::default(),
            tags: vec![],
            added_at: "2026-01-01T00:00:00Z".to_string(),
            notes: None,
            trust_level: Some(2),
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![s1, s2],
            cosigner_veto_pub: None,
        },
    );
    let rev_notice = crate::sync_client::SyncRevocationNotice {
        write_url: "https://s1.example.org/sync.php".to_string(),
        drop_pub: "11".repeat(32),
        issued_at: now,
        effective_at: now + 86_400 * 30,
        reason: Some("migrating".to_string()),
        replacement: Some(crate::sync_client::SyncReplacementTarget {
            write_url: "https://s3-rep.example.org/sync.php".to_string(),
            read_url: "https://s3-rep.example.org/d".to_string(),
            drop_pub: "33".repeat(32),
        }),
        signature: String::new(),
    };
    assert!(super::apply_revocation_notice_to_address_book(
        &mut rev_book,
        "https://s1.example.org/d",
        &rev_notice,
        now,
    ));
    let bob_after_rev = rev_book.contacts.values().next().unwrap();
    assert_eq!(bob_after_rev.syncs.len(), 3);
    assert_eq!(
        bob_after_rev.syncs[2].write_url,
        "https://s3-rep.example.org/sync.php"
    );
}

#[test]
fn profile_batch_commit_invalidates_uncommitted_cache_ram_on_cache_tier_failure() {
    let dir_guard = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
        "batch_commit_partial_ram_invalidate",
    ));
    let pw = "TestPassword123!";
    let svc = crate::test_support::setup_test_app(
        &dir_guard.0.join("wallet"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let folder = svc.list_profiles().unwrap()[0].folder_name.clone();
    let state = crate::test_support::create_test_state(svc);

    let mut s = state.lock_service().unwrap();
    state
        .save_ui_preferences(&mut s, crate::settings::UiPreferences::default(), Some(pw))
        .unwrap();
    state
        .save_internal_lifecycle(
            &mut s,
            crate::settings::InternalLifecycleState {
                l2_last_tick_secs: 111,
                ..Default::default()
            },
            Some(pw),
        )
        .unwrap();
    state
        .save_card_store(&mut s, &humoco_market::CardStore::default(), Some(pw))
        .unwrap();
    state
        .save_sync_state(&mut s, &super::StoredSyncState::default(), Some(pw))
        .unwrap();
    state
        .save_post_poll_cache(&mut s, &super::StoredPostPollCache::default(), Some(pw))
        .unwrap();
    state
        .save_app_notices(
            &mut s,
            &crate::models::StoredAppNotices::default(),
            Some(pw),
        )
        .unwrap();

    // Replace market_card_store.enc in cache/ with a directory so StorageTier::Cache fails closed
    // after Sealed & DeviceState succeed (keeping root dir integrity valid for #7b)
    let card_blob_path = dir_guard
        .0
        .join("wallet")
        .join(&folder)
        .join("cache")
        .join("market_card_store.enc");
    std::fs::remove_file(&card_blob_path).unwrap();
    std::fs::create_dir(&card_blob_path).unwrap();

    let mut batch = super::ProfileBatchCommit::new();
    let new_ui = crate::settings::UiPreferences {
        ui_mode: "expert".to_string(),
        ..Default::default()
    };
    batch.ui_preferences(new_ui);
    batch.internal_lifecycle(crate::settings::InternalLifecycleState {
        l2_last_tick_secs: 222,
        ..Default::default()
    });
    batch.card_store(humoco_market::CardStore::default());
    batch.sync_state(super::StoredSyncState {
        last_poll_at: Some(999),
        ..Default::default()
    });
    batch.post_poll_cache(super::StoredPostPollCache {
        last_senders_fingerprint: Some("fp-uncommitted".into()),
        ..Default::default()
    });
    batch.app_notices(crate::models::StoredAppNotices::default());

    let err = batch.commit(&state, &mut s, Some(pw)).unwrap_err();
    assert!(matches!(
        err,
        human_money_core::app_service::AppFacadeError::Storage(
            human_money_core::StorageError::IntegrityViolation(_)
        )
    ));

    assert_eq!(
        state
            .read_cache_slot_for_service(&s, |c| &c.ui_preferences)
            .as_ref()
            .map(|u| u.ui_mode.as_str()),
        Some("expert"),
        "Committed Sealed tier must update RAM"
    );
    assert_eq!(
        state
            .read_cache_slot_for_service(&s, |c| &c.internal_lifecycle)
            .as_ref()
            .map(|l| l.l2_last_tick_secs),
        Some(222),
        "Committed DeviceState tier must update RAM"
    );
    assert!(
        state
            .read_cache_slot_for_service(&s, |c| &c.card_store)
            .is_none(),
        "Failed Cache tier must invalidate card_store RAM"
    );
    assert!(
        state
            .read_cache_slot_for_service(&s, |c| &c.sync_state)
            .is_none(),
        "Failed Cache tier must invalidate sync_state RAM"
    );
    assert!(
        state
            .read_cache_slot_for_service(&s, |c| &c.post_poll_cache)
            .is_none(),
        "Failed Cache tier must invalidate post_poll_cache RAM"
    );
    assert!(
        state
            .read_cache_slot_for_service(&s, |c| &c.app_notices)
            .is_none(),
        "Failed Cache tier must invalidate app_notices RAM"
    );

    std::fs::remove_dir(&card_blob_path).unwrap();
    assert_eq!(
        super::load_store_or_default(&mut s, super::STORE_UI_PREFERENCES, Some(pw))
            .unwrap()
            .ui_mode,
        "expert"
    );
    assert_eq!(
        super::load_store_or_default(&mut s, super::STORE_INTERNAL_LIFECYCLE, Some(pw))
            .unwrap()
            .l2_last_tick_secs,
        222
    );
}

#[test]
fn cache_and_device_state_writes_keep_wallet_seal_and_differential_backup_quiescent() {
    use human_money_core::models::backup::BackupProtection;

    let dir_guard = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
        "seal_and_backup_quiescence",
    ));
    let pw = "TestPassword123!";
    let svc = crate::test_support::setup_test_app(
        &dir_guard.0.join("wallet"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let state = crate::test_support::create_test_state(svc);

    let mut s = state.lock_service().unwrap();
    let baseline = s
        .create_differential_backup(None, BackupProtection::MnemonicOnly, Some(pw))
        .unwrap();
    let nonce_before = s.get_current_seal().unwrap().unwrap().payload.tx_nonce;

    let mut batch = super::ProfileBatchCommit::new();
    batch
        .card_store(humoco_market::CardStore::default())
        .post_poll_cache(super::StoredPostPollCache {
            last_senders_fingerprint: Some("fp-cache".into()),
            ..Default::default()
        })
        .app_notices(crate::models::StoredAppNotices::default())
        .internal_lifecycle(crate::settings::InternalLifecycleState {
            l2_last_tick_secs: 1_750_000_000,
            ..Default::default()
        });
    batch.commit(&state, &mut s, Some(pw)).unwrap();

    let nonce_after = s.get_current_seal().unwrap().unwrap().payload.tx_nonce;
    assert_eq!(
        nonce_after, nonce_before,
        "Cache and DeviceState commits must never advance WalletSeal.tx_nonce"
    );

    let diff = s
        .create_differential_backup(
            Some(&baseline.encrypted_manifest_bytes),
            BackupProtection::MnemonicOnly,
            Some(pw),
        )
        .unwrap();
    assert!(diff.put_blobs.is_empty());
    assert!(diff.delete_blobs.is_empty());
}

#[test]
fn evaluate_voucher_trust_distinguishes_seal_bridges_from_contacts_and_direct_seals() {
    use ed25519_dalek::SigningKey;
    use human_money_core::crypto::create_user_id;

    let dir_guard = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
        "trust_seal_bridge_distinction",
    ));
    let pw = "TestPassword123!";
    let svc = crate::test_support::setup_test_app(
        &dir_guard.0.join("wallet"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let state = crate::test_support::create_test_state(svc);

    let seal_sk = SigningKey::from_bytes(&[71u8; 32]);
    let seal_did = create_user_id(&seal_sk.verifying_key()).unwrap();
    let bob_sk = SigningKey::from_bytes(&[72u8; 32]);
    let bob_did = create_user_id(&bob_sk.verifying_key()).unwrap();
    let carol_did = create_user_id(&SigningKey::from_bytes(&[73u8; 32]).verifying_key()).unwrap();
    let dave_did = create_user_id(&SigningKey::from_bytes(&[74u8; 32]).verifying_key()).unwrap();
    let guarantor_did =
        create_user_id(&SigningKey::from_bytes(&[75u8; 32]).verifying_key()).unwrap();
    let unknown_creator_did =
        create_user_id(&SigningKey::from_bytes(&[76u8; 32]).verifying_key()).unwrap();

    let alice_did = {
        let s = state.lock_service().unwrap();
        super::canonicalize_did(&s.with_wallet(|w| w.get_user_id().to_string()).unwrap()).unwrap()
    };
    let now = chrono::Utc::now().timestamp().max(0) as u64;

    let mut reg =
        humoco_wot::TrustRegister::new(&alice_did, humoco_wot::WotPolicy::default()).unwrap();
    // 1) Direct personal contact Bob
    reg.set_contact_trust(&bob_did, 2, 2, now).unwrap();
    let bob_signer = humoco_wot::Ed25519WotSigner::new(bob_sk).unwrap();
    let (_, bob_list) =
        humoco_wot::create_and_sign_sd_jwt(&bob_signer, 1, now, 2, &[(carol_did.clone(), 2, 2)])
            .unwrap();
    reg.raw_list_store.insert(bob_did.clone(), bob_list);

    // 2) Community Seal certifying Dave (creator) and Guarantor
    let seal_signer = humoco_wot::Ed25519WotSigner::new(seal_sk).unwrap();
    let raw_seal = humoco_wot::create_and_sign_provider_filter(
        &seal_signer,
        "Bio-Verband Süd",
        1,
        now,
        humoco_wot::ProviderFilterMetadata {
            description: Some("Geprüfte Betriebe".to_string()),
            info_url: Some("https://bio-sued.example/info".to_string()),
            ..Default::default()
        },
        &[(dave_did.clone(), 3), (guarantor_did.clone(), 2)],
    )
    .unwrap();
    reg.import_provider_filter(&raw_seal, now).unwrap();
    reg.set_provider_trust(&seal_did, 2).unwrap();

    let mut s = state.lock_service().unwrap();
    state.save_wot_register(&mut s, &reg, Some(pw)).unwrap();

    // Case 1: Direct personal contact (Level 2 = 60%) -> false
    let dto_direct = s
        .with_wallet(|w| state.evaluate_voucher_trust_internal(w, &bob_did, &[]))
        .unwrap();
    assert_eq!(dto_direct.shortest_hops, Some(1));
    assert_eq!(dto_direct.trust_percent, 60);
    assert!(!dto_direct.primary_bridge_is_provider);

    // Case 2: Contact bridge (Alice 60% -> Bob 60% -> Carol = 36%) -> false
    let dto_contact_bridge = s
        .with_wallet(|w| state.evaluate_voucher_trust_internal(w, &carol_did, &[]))
        .unwrap();
    assert_eq!(dto_contact_bridge.shortest_hops, Some(2));
    assert_eq!(dto_contact_bridge.trust_percent, 36);
    assert!(!dto_contact_bridge.primary_bridge_is_provider);

    // Case 3: Direct voucher issued by the Seal DID itself (Alice 60% -> Seal, hops.len() == 2) -> false
    let dto_direct_seal = s
        .with_wallet(|w| state.evaluate_voucher_trust_internal(w, &seal_did, &[]))
        .unwrap();
    assert_eq!(dto_direct_seal.shortest_hops, Some(1));
    assert_eq!(dto_direct_seal.trust_percent, 60);
    assert!(!dto_direct_seal.primary_bridge_is_provider);

    // Case 4: Seal bridge (Alice 60% -> Seal 85% -> Dave = 51%) -> true, via_guarantor = false
    let dto_seal_creator = s
        .with_wallet(|w| state.evaluate_voucher_trust_internal(w, &dave_did, &[]))
        .unwrap();
    assert_eq!(dto_seal_creator.shortest_hops, Some(2));
    assert_eq!(dto_seal_creator.trust_percent, 51);
    assert!(dto_seal_creator.primary_bridge_is_provider);
    assert!(!dto_seal_creator.via_guarantor);
    assert_eq!(
        dto_seal_creator.primary_bridge_name.as_deref(),
        Some("Bio-Verband Süd")
    );

    // Case 5: Seal + Guarantor (Alice 60% -> Seal 60% -> Guarantor 85% -> UnknownCreator = 30.6% ~ 31%) -> true, via_guarantor = true
    let dto_seal_guarantor = s
        .with_wallet(|w| {
            state.evaluate_voucher_trust_internal(
                w,
                &unknown_creator_did,
                &[guarantor_did.as_str()],
            )
        })
        .unwrap();
    assert_eq!(dto_seal_guarantor.shortest_hops, Some(3));
    assert_eq!(dto_seal_guarantor.trust_percent, 31);
    assert!(dto_seal_guarantor.primary_bridge_is_provider);
    assert!(dto_seal_guarantor.via_guarantor);
    assert_eq!(
        dto_seal_guarantor.primary_bridge_name.as_deref(),
        Some("Bio-Verband Süd")
    );
}

#[test]
fn test_initialize_profile_session_rejects_future_storage_schema_version() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_schema_ver_{}", uuid::Uuid::new_v4())),
    );
    let pw = "test-password-123";
    let service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Schema Test",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let state = crate::test_support::create_test_state(service);
    let mut s = state.lock_service().unwrap();

    let lc = crate::settings::InternalLifecycleState {
        storage_schema_version: crate::settings::CURRENT_STORAGE_SCHEMA_VERSION + 1,
        ..Default::default()
    };
    state.save_internal_lifecycle(&mut s, lc, Some(pw)).unwrap();
    state.clear_all_caches();

    let err = state
        .initialize_profile_session(&mut s, pw)
        .expect_err("future storage_schema_version must fail session init");
    match err {
        human_money_core::app_service::AppFacadeError::UnsupportedFutureFormat {
            component,
            found,
            max_supported,
        } => {
            assert_eq!(component, "storage_schema");
            assert_eq!(found, crate::settings::CURRENT_STORAGE_SCHEMA_VERSION + 1);
            assert_eq!(
                max_supported,
                crate::settings::CURRENT_STORAGE_SCHEMA_VERSION
            );
        }
        other => panic!("expected UnsupportedFutureFormat, got: {other:?}"),
    }
}

#[test]
fn test_load_store_opt_resets_cache_only_and_keeps_sealed_and_devicestate_fail_closed() {
    let temp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("humoco_cache_reset_{}", uuid::Uuid::new_v4())),
    );
    let pw = "test-password-123";
    let mut service = crate::test_support::setup_test_app(
        &temp_dir.0.join("alice"),
        "Cache Reset Test",
        crate::test_support::ALICE_PHRASE,
        pw,
    );

    let corrupt_json = b"{not-valid-json";

    // 1. StorageTier::Cache -> logs, deletes corrupt blob, and returns Ok(None)
    crate::state::store_registry::save_blob_bytes(
        &mut service,
        crate::state::store_registry::StorageTier::Cache,
        crate::state::store_registry::STORE_APP_NOTICES.key,
        corrupt_json,
        Some(pw),
    )
    .unwrap();
    let cache_res = crate::state::store_registry::load_store_opt(
        &mut service,
        crate::state::store_registry::STORE_APP_NOTICES,
        Some(pw),
    )
    .expect("corrupt Cache store must reset cleanly to Ok(None)");
    assert!(cache_res.is_none());
    let cache_blob_after = crate::state::store_registry::load_blob_opt(
        &mut service,
        crate::state::store_registry::StorageTier::Cache,
        crate::state::store_registry::STORE_APP_NOTICES.key,
        Some(pw),
    )
    .unwrap();
    assert!(
        cache_blob_after.is_none(),
        "corrupt Cache blob must be deleted after reset"
    );

    // 2. StorageTier::Sealed -> fail-closed & blob preserved
    crate::state::store_registry::save_blob_bytes(
        &mut service,
        crate::state::store_registry::StorageTier::Sealed,
        crate::state::store_registry::STORE_UI_PREFERENCES.key,
        corrupt_json,
        Some(pw),
    )
    .unwrap();
    let sealed_err = crate::state::store_registry::load_store_opt(
        &mut service,
        crate::state::store_registry::STORE_UI_PREFERENCES,
        Some(pw),
    )
    .expect_err("corrupt Sealed store must fail closed");
    assert!(matches!(
        sealed_err,
        human_money_core::app_service::AppFacadeError::Json(_)
    ));
    assert!(
        crate::state::store_registry::load_blob_opt(
            &mut service,
            crate::state::store_registry::StorageTier::Sealed,
            crate::state::store_registry::STORE_UI_PREFERENCES.key,
            Some(pw),
        )
        .unwrap()
        .is_some(),
        "Sealed blob must never be auto-deleted on parse error"
    );

    // 3. StorageTier::DeviceState -> fail-closed & blob preserved
    crate::state::store_registry::save_blob_bytes(
        &mut service,
        crate::state::store_registry::StorageTier::DeviceState,
        crate::state::store_registry::STORE_INTERNAL_LIFECYCLE.key,
        corrupt_json,
        Some(pw),
    )
    .unwrap();
    let device_err = crate::state::store_registry::load_store_opt(
        &mut service,
        crate::state::store_registry::STORE_INTERNAL_LIFECYCLE,
        Some(pw),
    )
    .expect_err("corrupt DeviceState store must fail closed");
    assert!(matches!(
        device_err,
        human_money_core::app_service::AppFacadeError::Json(_)
    ));
    assert!(
        crate::state::store_registry::load_blob_opt(
            &mut service,
            crate::state::store_registry::StorageTier::DeviceState,
            crate::state::store_registry::STORE_INTERNAL_LIFECYCLE.key,
            Some(pw),
        )
        .unwrap()
        .is_some(),
        "DeviceState blob must never be auto-deleted on parse error"
    );
}

#[test]
fn load_contacts_uses_memory_cache_and_stays_coherent_across_mutations() {
    let dir_guard = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
        "contacts_cache_coherence",
    ));
    let pw = "TestPassword123!";
    let svc = crate::test_support::setup_test_app(
        &dir_guard.0.join("wallet"),
        "Alice",
        crate::test_support::ALICE_PHRASE,
        pw,
    );
    let bob_svc = crate::test_support::setup_test_app(
        &dir_guard.0.join("bob"),
        "Bob",
        crate::test_support::BOB_PHRASE,
        pw,
    );
    let bob_did = bob_svc
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();

    let state = crate::test_support::create_test_state(svc);
    let mut s = state.lock_service().unwrap();
    // 1. Cold load populates empty address book cache
    assert!(state.cache_contacts().is_none());
    let initial = state.load_contacts(&mut s, Some(pw)).unwrap();
    assert!(initial.is_empty());
    assert!(state.cache_contacts().is_some());

    // 2. Corrupt on-disk blob would fail if disk were read, proving 2nd call hits cache!
    crate::state::store_registry::save_blob_bytes(
        &mut s,
        crate::state::store_registry::STORE_ADDRESS_BOOK.tier,
        crate::state::store_registry::STORE_ADDRESS_BOOK.key,
        b"{not-json",
        Some(pw),
    )
    .unwrap();
    let from_cache = state.load_contacts(&mut s, Some(pw)).unwrap();
    assert!(from_cache.is_empty());

    // 3. Restore valid empty book, save Bob, verify cache stays coherent with Bob
    crate::state::store_registry::save_store(
        &mut s,
        crate::state::store_registry::STORE_ADDRESS_BOOK,
        &crate::models::FrontendAddressBook::default(),
        Some(pw),
    )
    .unwrap();
    state.set_cached_contacts_for_service(&s, None);
    let bob_contact = crate::models::FrontendContact {
        did: bob_did.clone(),
        profile: human_money_core::models::profile::PublicProfile {
            first_name: Some("Bob".to_string()),
            ..Default::default()
        }
        .into(),
        tags: vec![],
        added_at: "2026-11-29T00:00:00Z".to_string(),
        notes: None,
        trust_level: Some(2),
        desired_hops: None,
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![],
        cosigner_veto_pub: None,
    };
    state.save_contact(&mut s, bob_contact, Some(pw)).unwrap();
    let after_save = state.load_contacts(&mut s, Some(pw)).unwrap();
    assert_eq!(after_save.len(), 1);
    assert_eq!(after_save[0].did, bob_did);
}

#[test]
fn apply_card_profile_to_contact_sets_and_clears_picture_url() {
    let mut contact = crate::models::FrontendContact {
        did: "did:key:z6MkBob".to_string(),
        profile: human_money_core::models::profile::PublicProfile {
            first_name: Some("Bob".to_string()),
            picture_url: None,
            ..Default::default()
        }
        .into(),
        tags: vec![],
        added_at: "2026-11-29T00:00:00Z".to_string(),
        notes: None,
        trust_level: None,
        desired_hops: None,
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![],
        cosigner_veto_pub: None,
    };

    let with_pic = human_money_core::models::profile::PublicProfile {
        first_name: Some("Bob".to_string()),
        picture_url: Some("  data:image/webp;base64,QUJD  ".to_string()),
        ..Default::default()
    };
    assert!(crate::state::apply_card_profile_to_contact(
        &mut contact,
        &with_pic
    ));
    assert_eq!(
        contact.profile.picture_url.as_deref(),
        Some("data:image/webp;base64,QUJD")
    );
    // Unchanged trimmed picture_url returns false.
    assert!(!crate::state::apply_card_profile_to_contact(
        &mut contact,
        &with_pic
    ));

    // Removing picture_url on card (None or whitespace-only) must clear cached contact avatar.
    let without_pic = human_money_core::models::profile::PublicProfile {
        first_name: Some("Bob".to_string()),
        picture_url: Some("   ".to_string()),
        ..Default::default()
    };
    assert!(crate::state::apply_card_profile_to_contact(
        &mut contact,
        &without_pic
    ));
    assert_eq!(contact.profile.picture_url, None);

    let explicit_none = human_money_core::models::profile::PublicProfile {
        first_name: Some("Bob".to_string()),
        picture_url: None,
        ..Default::default()
    };
    assert!(!crate::state::apply_card_profile_to_contact(
        &mut contact,
        &explicit_none
    ));
}

fn make_test_notice(id: &str, kind: &str, created_at: u64, read: bool) -> crate::models::FrontendAppNotice {
    crate::models::FrontendAppNotice {
        id: id.to_string(),
        kind: kind.to_string(),
        created_at,
        read,
        imported_payments: usize::from(kind == "payment"),
        imported_receipts: 0,
        imported_signatures: 0,
        new_sign_requests: 0,
        new_wot_handshakes: 0,
        new_message_threads: 0,
        new_thread_messages: 0,
        imported_cards: 0,
        new_ads: 0,
        counterparty_name: None,
        thread_id: None,
    }
}

#[test]
fn test_apply_app_notices_update_coalesces_message_threads_and_caps_max() {
    let mut store = crate::models::StoredAppNotices {
        last_sync_at: Some(200),
        notices: vec![
            crate::models::FrontendAppNotice {
                id: "msg-t1-old".to_string(),
                kind: "message".to_string(),
                created_at: 100,
                read: false,
                imported_payments: 0,
                imported_receipts: 0,
                imported_signatures: 0,
                new_sign_requests: 0,
                new_wot_handshakes: 0,
                new_message_threads: 1,
                new_thread_messages: 3,
                imported_cards: 0,
                new_ads: 0,
                counterparty_name: Some("Alice".to_string()),
                thread_id: Some("thr-1".to_string()),
            },
            crate::models::FrontendAppNotice {
                id: "msg-t3-keep".to_string(),
                kind: "message".to_string(),
                created_at: 95,
                read: false,
                imported_payments: 0,
                imported_receipts: 0,
                imported_signatures: 0,
                new_sign_requests: 0,
                new_wot_handshakes: 0,
                new_message_threads: 1,
                new_thread_messages: 0,
                imported_cards: 0,
                new_ads: 0,
                counterparty_name: Some("Clara".to_string()),
                thread_id: Some("thr-3".to_string()),
            },
            crate::models::FrontendAppNotice {
                id: "msg-t2-read".to_string(),
                kind: "message".to_string(),
                created_at: 90,
                read: true,
                imported_payments: 0,
                imported_receipts: 0,
                imported_signatures: 0,
                new_sign_requests: 0,
                new_wot_handshakes: 0,
                new_message_threads: 2,
                new_thread_messages: 1,
                imported_cards: 0,
                new_ads: 0,
                counterparty_name: None,
                thread_id: Some("thr-2".to_string()),
            },
            make_test_notice("pay-keep", "payment", 80, false),
        ],
    };

    // Coalesces unread thr-1 cleanly, resets already-read thr-2 without adding old counts,
    // and ignores older last_sync_at timestamps.
    super::storage::apply_app_notices_update(
        &mut store,
        Some(150),
        vec![
            crate::models::FrontendAppNotice {
                id: "msg-t1-new".to_string(),
                kind: "message".to_string(),
                created_at: 210,
                read: false,
                imported_payments: 0,
                imported_receipts: 0,
                imported_signatures: 0,
                new_sign_requests: 0,
                new_wot_handshakes: 0,
                new_message_threads: 0,
                new_thread_messages: 2,
                imported_cards: 0,
                new_ads: 0,
                counterparty_name: None,
                thread_id: Some("thr-1".to_string()),
            },
            crate::models::FrontendAppNotice {
                id: "msg-t2-new".to_string(),
                kind: "message".to_string(),
                created_at: 220,
                read: false,
                imported_payments: 0,
                imported_receipts: 0,
                imported_signatures: 0,
                new_sign_requests: 0,
                new_wot_handshakes: 0,
                new_message_threads: 0,
                new_thread_messages: 1,
                imported_cards: 0,
                new_ads: 0,
                counterparty_name: Some("Bob".to_string()),
                thread_id: Some("thr-2".to_string()),
            },
        ],
    );

    assert_eq!(store.last_sync_at, Some(200));
    assert_eq!(store.notices.len(), 4);
    let t1 = &store.notices[0];
    assert_eq!(t1.thread_id.as_deref(), Some("thr-1"));
    assert_eq!(t1.new_message_threads, 1);
    assert_eq!(t1.new_thread_messages, 5);
    assert_eq!(t1.counterparty_name.as_deref(), Some("Alice"));
    assert!(!t1.read);

    let t2 = &store.notices[1];
    assert_eq!(t2.thread_id.as_deref(), Some("thr-2"));
    assert_eq!(t2.new_message_threads, 0);
    assert_eq!(t2.new_thread_messages, 1);
    assert_eq!(t2.counterparty_name.as_deref(), Some("Bob"));
    assert!(!t2.read);
    assert_eq!(store.notices[2].id, "msg-t3-keep");
    assert_eq!(store.notices[2].thread_id.as_deref(), Some("thr-3"));
    assert_eq!(store.notices[3].id, "pay-keep");

    // Advances last_sync_at when newer and enforces MAX_APP_NOTICES ceiling.
    let overflow: Vec<_> = (0..(super::MAX_APP_NOTICES + 10))
        .map(|i| make_test_notice(&format!("ov-{i}"), "payment", 300 + i as u64, false))
        .collect();
    super::storage::apply_app_notices_update(&mut store, Some(400), overflow);
    assert_eq!(store.last_sync_at, Some(400));
    assert_eq!(store.notices.len(), super::MAX_APP_NOTICES);
}

#[test]
fn test_reconcile_app_notices_with_post_state_marks_read_by_thread_and_trust_queue() {
    let make_thread = |id: &str, unread: bool| crate::models::FrontendMessageThread {
        thread_id: id.to_string(),
        context: crate::models::FrontendThreadContext::Direct,
        counterparty_did: "did:key:z6MkTest".to_string(),
        counterparty_name: Some("Alice".to_string()),
        counterparty_picture_url: None,
        is_contact: true,
        created_at: 10,
        updated_at: 20,
        unread,
        reply_syncs: vec![],
        messages: vec![],
    };

    let mut msg_t1 = make_test_notice("m1", "message", 10, false);
    msg_t1.thread_id = Some("thr-read".to_string());
    msg_t1.new_message_threads = 1;

    let mut msg_t2 = make_test_notice("m2", "message", 11, false);
    msg_t2.thread_id = Some("thr-unread".to_string());
    msg_t2.new_message_threads = 1;

    let mut msg_dismissed = make_test_notice("m3", "message", 12, false);
    msg_dismissed.thread_id = Some("thr-gone".to_string());
    msg_dismissed.new_thread_messages = 1;

    let mut msg_legacy = make_test_notice("m-legacy", "message", 13, false);
    msg_legacy.new_message_threads = 1;

    let mut trust_pending = make_test_notice("tr-pending", "trust", 14, false);
    trust_pending.new_wot_handshakes = 1;

    let mut trust_sign_active = make_test_notice("tr-sign-active", "trust", 14, false);
    trust_sign_active.new_sign_requests = 2;

    let mut trust_empty_counters = make_test_notice("tr-empty", "trust", 14, false);
    trust_empty_counters.imported_signatures = 0;

    let mut trust_sig = make_test_notice("tr-sig", "trust", 15, false);
    trust_sig.new_wot_handshakes = 1;
    trust_sig.imported_signatures = 1;

    let mut notices = vec![
        msg_t1,
        msg_t2,
        msg_dismissed,
        msg_legacy,
        trust_pending,
        trust_sign_active,
        trust_empty_counters,
        trust_sig,
    ];

    let pending_req = crate::models::FrontendPendingSignRequest {
        msg_id: "sr-1".to_string(),
        sender_did: "did:key:z6MkReq".to_string(),
        sender_name: None,
        created_at: 10,
        reply_syncs: vec![],
        container_bytes: vec![1, 2, 3],
    };

    let post_state_partial = super::StoredPostState {
        message_threads: vec![make_thread("thr-read", false), make_thread("thr-unread", true)],
        pending_sign_requests: vec![pending_req],
        ..Default::default()
    };

    assert!(super::storage::reconcile_app_notices_with_post_state(
        &mut notices,
        &post_state_partial
    ));
    assert!(notices[0].read, "read thread notice must become read");
    assert!(!notices[1].read, "unrelated unread thread notice must stay unread");
    assert!(notices[2].read, "dismissed thread notice must become read");
    assert!(
        !notices[3].read,
        "legacy threadless notice stays unread while any unread thread exists"
    );
    assert!(
        notices[4].read,
        "trust notice whose pending_wot_handshakes is empty becomes read even if pending_sign_requests is non-empty"
    );
    assert!(
        !notices[5].read,
        "trust notice with pending_sign_requests stays unread"
    );
    assert!(
        !notices[6].read,
        "trust notice with all pending counters zero must stay unchanged"
    );
    assert!(
        !notices[7].read,
        "trust notice with historical imported_signatures stays unread"
    );

    // Once all threads and pending queues are cleared, remaining items mark read and second call returns false.
    let post_state_all_read = super::StoredPostState {
        message_threads: vec![make_thread("thr-read", false), make_thread("thr-unread", false)],
        ..Default::default()
    };
    assert!(super::storage::reconcile_app_notices_with_post_state(
        &mut notices,
        &post_state_all_read
    ));
    assert!(notices[1].read);
    assert!(notices[3].read);
    assert!(notices[5].read);
    assert!(!notices[6].read);
    assert!(!super::storage::reconcile_app_notices_with_post_state(
        &mut notices,
        &post_state_all_read
    ));
}

#[test]
fn test_app_state_reconcile_app_notices_with_post_state_persists_changes() {
    let dir_guard = crate::services::fs_helpers::TempDirGuard(
        crate::test_support::temp_test_dir("reconcile_notices_store"),
    );
    let pw = "ReconcileTest1!";
    let mut service = human_money_core::app_service::AppService::new(&dir_guard.0).unwrap();
    let mnemonic = human_money_core::app_service::AppService::generate_mnemonic(
        12,
        human_money_core::MnemonicLanguage::English,
    )
    .unwrap();
    service
        .create_profile(
            "Reconciler",
            &mnemonic,
            None,
            pw,
            human_money_core::MnemonicLanguage::English,
            "dev-rec".to_string(),
            false,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
    let app_state = super::AppState::new(service);
    let mut svc = app_state.lock_service().unwrap();
    let mut unread_notice = make_test_notice("persisted-m1", "message", 20, false);
    unread_notice.thread_id = Some("thr-read".to_string());
    app_state
        .save_app_notices(
            &mut svc,
            &crate::models::StoredAppNotices {
                last_sync_at: Some(20),
                notices: vec![unread_notice],
            },
            Some(pw),
        )
        .unwrap();
    let post_state_all_read = super::StoredPostState::default();
    assert!(app_state
        .reconcile_app_notices_with_post_state(&mut svc, &post_state_all_read, Some(pw))
        .unwrap());
    assert!(!app_state
        .reconcile_app_notices_with_post_state(&mut svc, &post_state_all_read, Some(pw))
        .unwrap());
    let persisted =
        crate::state::load_store_or_default(&mut svc, super::STORE_APP_NOTICES, Some(pw)).unwrap();
    assert!(persisted.notices[0].read);
}

#[test]
fn test_reconcile_app_notices_with_post_state_handles_pending_wot_handshakes() {
    let mut trust_wot_active = make_test_notice("tr-wot-active", "trust", 10, false);
    trust_wot_active.new_wot_handshakes = 1;

    let mut trust_sign_cleared = make_test_notice("tr-sign-cleared", "trust", 11, false);
    trust_sign_cleared.new_sign_requests = 1;

    let mut notices = vec![trust_wot_active, trust_sign_cleared];
    let post_state = super::StoredPostState {
        pending_wot_handshakes: vec![crate::models::FrontendPendingWotHandshake {
            msg_id: "wh-1".to_string(),
            sender_did: "did:key:z6MkWot".to_string(),
            sender_name: None,
            proposed_level: 1,
            reply_requested: false,
            created_at: 10,
        }],
        ..Default::default()
    };

    assert!(super::storage::reconcile_app_notices_with_post_state(
        &mut notices,
        &post_state
    ));
    assert!(
        !notices[0].read,
        "trust notice must stay unread while pending_wot_handshakes is non-empty"
    );
    assert!(
        notices[1].read,
        "sign-only trust notice must become read even while pending_wot_handshakes is non-empty"
    );
}

fn make_test_webp_avatar_uri() -> String {
    use base64::Engine;
    let mut bytes = Vec::with_capacity(30);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(22u32).to_le_bytes());
    bytes.extend_from_slice(b"WEBP");
    bytes.extend_from_slice(b"VP8 ");
    bytes.extend_from_slice(&(10u32).to_le_bytes());
    bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x9d, 0x01, 0x2a]);
    bytes.extend_from_slice(&96u16.to_le_bytes());
    bytes.extend_from_slice(&96u16.to_le_bytes());
    format!(
        "data:image/webp;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

#[test]
fn test_enrich_contact_with_card_and_clear_on_tombstone() {
    use ed25519_dalek::SigningKey;
    use humoco_market::{
        CardItem, CardPayloadInput, CardStore, StoredCard, render_wire, sign_sd_card, WireFilter,
    };
    use human_money_core::services::crypto::identity::create_user_id;

    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let did = create_user_id(&sk.verifying_key()).unwrap();
    let card_pic = make_test_webp_avatar_uri();
    let payload_input = CardPayloadInput {
        did: did.clone(),
        v: 1,
        valid_until: u64::MAX,
        max_hops: 2,
        ad_count: 0,
        allow_inquiries: true,
        drops: vec![],
        cosigner_veto_pub: None,
    };

    let full_card = sign_sd_card(
        payload_input.clone(),
        vec![
            (
                CardItem::Name {
                    first_name: Some("Bob".to_string()),
                    last_name: None,
                },
                1,
            ),
            (CardItem::Picture(card_pic.clone()), 1),
        ],
        &sk,
    )
    .unwrap();
    let full_wire = render_wire(&full_card, 1, WireFilter::Full).unwrap();

    let mut store = CardStore::default();
    store.cards.insert(
        did.clone(),
        StoredCard {
            card: full_card,
            card_wire: full_wire,
            hops: 1,
            received_at: 1,
        },
    );

    let mut contact = crate::models::FrontendContact {
        did: did.clone(),
        profile: human_money_core::models::profile::PublicProfile {
            first_name: Some("Bob".to_string()),
            picture_url: None,
            ..Default::default()
        }
        .into(),
        tags: vec![],
        added_at: "2026-12-07T00:00:00Z".to_string(),
        notes: None,
        trust_level: None,
        desired_hops: None,
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![],
        cosigner_veto_pub: None,
    };

    // Missing picture_url is enriched from CardStore
    super::contacts_repo::enrich_contact_with_card(&mut contact, Some(&store));
    assert_eq!(contact.profile.picture_url.as_deref(), Some(card_pic.as_str()));

    // Explicit existing picture_url is preserved even if CardStore has another value
    contact.profile.picture_url = Some("data:image/webp;base64,Q1VTVE9N".to_string());
    super::contacts_repo::enrich_contact_with_card(&mut contact, Some(&store));
    assert_eq!(
        contact.profile.picture_url.as_deref(),
        Some("data:image/webp;base64,Q1VTVE9N")
    );

    // Tombstone card must never enrich a blank picture_url
    let tombstone_card = sign_sd_card(
        CardPayloadInput {
            v: 2,
            ..payload_input
        },
        vec![],
        &sk,
    )
    .unwrap();
    let tombstone_wire = render_wire(&tombstone_card, 1, WireFilter::Full).unwrap();
    store.cards.insert(
        did.clone(),
        StoredCard {
            card: tombstone_card,
            card_wire: tombstone_wire,
            hops: 1,
            received_at: 2,
        },
    );
    let mut blank_contact = contact.clone();
    blank_contact.profile.picture_url = None;
    super::contacts_repo::enrich_contact_with_card(&mut blank_contact, Some(&store));
    assert_eq!(blank_contact.profile.picture_url, None);

    // Tombstone clearing clears picture_url from matching contacts and reports change accurately
    let mut book = crate::models::FrontendAddressBook::default();
    book.contacts.insert(did.clone(), contact);
    assert!(super::clear_contact_picture_on_card_tombstone(&mut book, &did));
    assert_eq!(
        book.contacts.get(&did).and_then(|c| c.profile.picture_url.as_ref()),
        None
    );
    assert!(!super::clear_contact_picture_on_card_tombstone(&mut book, &did));
}

#[test]
fn test_load_contacts_and_cached_contacts_hydrate_avatar_from_card_store() {
    use ed25519_dalek::SigningKey;
    use humoco_market::{
        CardItem, CardPayloadInput, CardStore, StoredCard, render_wire, sign_sd_card, WireFilter,
    };
    use human_money_core::services::crypto::identity::create_user_id;

    let pw = "TestPass123!";
    let dir = TempDirGuard(crate::test_support::temp_test_dir("load_contacts_avatar"));
    let state = crate::test_support::create_test_state(
        crate::test_support::setup_test_app(
            &dir.0.join("alice"),
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        ),
    );
    state
        .authorize(crate::state::RequiredAccess::Unlocked, Some(pw))
        .unwrap();
    let mut service = state.lock_service().unwrap();

    let bob_sk = SigningKey::from_bytes(&[11u8; 32]);
    let bob_did = create_user_id(&bob_sk.verifying_key()).unwrap();
    let bob_pic = make_test_webp_avatar_uri();
    let bob_card = sign_sd_card(
        CardPayloadInput {
            did: bob_did.clone(),
            v: 1,
            valid_until: u64::MAX,
            max_hops: 2,
            ad_count: 0,
            allow_inquiries: true,
            drops: vec![],
            cosigner_veto_pub: None,
        },
        vec![
            (
                CardItem::Name {
                    first_name: Some("Bob".to_string()),
                    last_name: None,
                },
                1,
            ),
            (CardItem::Picture(bob_pic.to_string()), 1),
        ],
        &bob_sk,
    )
    .unwrap();
    let bob_wire = render_wire(&bob_card, 1, WireFilter::Full).unwrap();

    let mut card_store = CardStore::default();
    card_store.cards.insert(
        bob_did.clone(),
        StoredCard {
            card: bob_card,
            card_wire: bob_wire,
            hops: 1,
            received_at: 10,
        },
    );
    state
        .save_card_store(&mut service, &card_store, Some(pw))
        .unwrap();

    // Persist an address book contact WITHOUT picture_url, simulating an older contact before CardStore pic arrived
    let mut book = crate::models::FrontendAddressBook::default();
    book.contacts.insert(
        bob_did.clone(),
        crate::models::FrontendContact {
            did: bob_did.clone(),
            profile: human_money_core::models::profile::PublicProfile {
                first_name: Some("Bob".to_string()),
                picture_url: None,
                ..Default::default()
            }
            .into(),
            tags: vec![],
            added_at: "2026-12-07T00:00:00Z".to_string(),
            notes: None,
            trust_level: None,
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![],
            cosigner_veto_pub: None,
        },
    );
    super::save_store(&mut service, super::STORE_ADDRESS_BOOK, &book, Some(pw)).unwrap();

    // Drop caches & unlock session so load_contacts(&mut service, None) exercises cold-cache hydration
    state.set_cached_card_store_for_service(&service, None);
    state.set_cached_contacts_for_service(&service, None);
    service.unlock_session(pw, 900).unwrap();

    let loaded = state.load_contacts(&mut service, None).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].profile.picture_url.as_deref(), Some(bob_pic.as_str()));

    let cached = state.get_cached_contacts().unwrap();
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].profile.picture_url.as_deref(), Some(bob_pic.as_str()));

    // Also verify saving a new contact whose DID exists in CardStore hydrates its picture_url
    let bob_new = crate::models::FrontendContact {
        did: bob_did.clone(),
        profile: human_money_core::models::profile::PublicProfile {
            first_name: Some("Bob New".to_string()),
            picture_url: None,
            ..Default::default()
        }
        .into(),
        tags: vec![],
        added_at: "2026-12-07T00:00:00Z".to_string(),
        notes: None,
        trust_level: None,
        desired_hops: None,
        has_peer_list: false,
        peer_list_updated_at: None,
        syncs: vec![],
        cosigner_veto_pub: None,
    };
    state
        .save_contact_with_companions(&mut service, bob_new, Some(pw), false, |_, _, _| Ok(()))
        .unwrap();
    let after_save = state.get_cached_contacts().unwrap();
    assert_eq!(after_save[0].profile.picture_url.as_deref(), Some(bob_pic.as_str()));
}

#[test]
fn write_unauthorized_origin_tracks_channel_403_separately_from_read_and_clears() {
    let dir = TempDirGuard(crate::test_support::temp_test_dir("write_unauth_origin"));
    let pw = "StrongPass123!";
    let state = crate::test_support::create_test_state(crate::test_support::setup_test_app(
        &dir.0,
        "Bob",
        crate::test_support::BOB_PHRASE,
        pw,
    ));
    let url = "https://sync.example.org/sync.php";
    let err_403 = crate::sync_client::SyncClientError::HttpStatus {
        status: 403,
        retry_after_secs: None,
        context: "on slot PUT".to_string(),
        snippet: "Forbidden: Pubkey is not an authorized member".to_string(),
    };

    // Read/default channel errors must NOT block writes
    assert_eq!(
        state.record_origin_cooldown_for_sync_error(url, &err_403),
        None
    );
    let now = std::time::Instant::now();
    assert!(!state.is_origin_channel_write_unauthorized(url, "post", now));
    assert!(!state.is_origin_channel_write_unauthorized(url, "wot", now));
    assert!(!state.is_origin_cooling_down(url, now));

    // Non-403 errors on an authenticated channel must NOT block writes for that channel
    let err_500 = crate::sync_client::SyncClientError::HttpStatus {
        status: 500,
        retry_after_secs: None,
        context: "on slot PUT".to_string(),
        snippet: "Internal Server Error".to_string(),
    };
    assert_eq!(
        state.record_origin_cooldown_for_channel_error(url, "wot", &err_500),
        None
    );
    assert!(!state.is_origin_channel_write_unauthorized(url, "wot", now));

    // Authenticated channel 403 records write-unauthorized ONLY for that (origin, channel),
    // leaving sibling channels on the same host and 429 read cooldown untouched.
    assert_eq!(
        state.record_origin_cooldown_for_channel_error(url, "wot", &err_403),
        None
    );
    assert!(state.is_origin_channel_write_unauthorized(url, "wot", now));
    assert!(!state.is_origin_channel_write_unauthorized(
        url,
        "wot",
        now + std::time::Duration::from_secs(901)
    ));
    assert!(!state.is_origin_channel_write_unauthorized(url, "post", now));
    assert!(!state.is_origin_channel_write_unauthorized(url, "backup", now));
    assert!(!state.is_origin_cooling_down(url, now));

    // Sibling path on same origin shares the per-(origin, channel) entry
    assert!(state.is_origin_channel_write_unauthorized(
        "https://sync.example.org/other.php",
        "wot",
        now
    ));

    // Channel-specific clear leaves other recorded channels intact
    state.record_write_unauthorized_channel(url, "post", 900);
    state.clear_write_unauthorized_channel(url, "wot");
    assert!(!state.is_origin_channel_write_unauthorized(url, "wot", now));
    assert!(state.is_origin_channel_write_unauthorized(url, "post", now));

    // Origin-wide clear wipes all channels on that origin
    state.clear_write_unauthorized_origin("https://sync.example.org/other.php");
    assert!(!state.is_origin_channel_write_unauthorized(url, "post", now));

    state.record_write_unauthorized_channel("https://other.example.org/sync.php", "backup", 900);
    assert!(state.is_origin_channel_write_unauthorized(
        "https://other.example.org/sync.php",
        "backup",
        now
    ));
    state.clear_sync_cooldown();
    assert!(!state.is_origin_channel_write_unauthorized(
        "https://other.example.org/sync.php",
        "backup",
        now
    ));
}
