use ed25519_dalek::SigningKey;
use human_money_core::crypto::create_user_id;
use humoco_market::{
    compute_dummy_tag16, compute_post_tag16, create_dummy_post_box, decode_post_slot,
    derive_dummy_key, derive_post_box_key, derive_post_shared_secret, encode_post_slot,
    is_own_dummy_post_box, pack_post_slot, prepare_post_senders, seal_post_box,
    try_open_post_box_from_sender, try_open_post_box_prepared, validate_message_thread_reply,
    validate_message_thread_start, validate_post_delivery_receipt,
    validate_wot_handshake_assertion, DropDescriptor, MarketError, MessageRateTracker,
    MessageThreadReply, MessageThreadStart, PostDeliveryReceipt, PostEnvelope, ThreadContext,
    WotHandshakeAssertion, DROP_POST_MAX_BYTES, MAX_MESSAGE_CHARS, POST_BOX_MAX_TIER_BYTES,
    POST_BOX_TIERS, POST_SLOT_MAGIC,
};
use proptest::prelude::*;

fn assert_err_variant<T: std::fmt::Debug>(
    res: Result<T, MarketError>,
    variant_name: &str,
    expected_substr: &str,
    extract: impl FnOnce(&MarketError) -> Option<&str>,
) {
    match res {
        Err(ref err) => match extract(err) {
            Some(msg) => assert!(
                msg.contains(expected_substr),
                "Expected MarketError::{} containing {:?}, got {:?}: {:?}",
                variant_name,
                expected_substr,
                err,
                msg
            ),
            None => panic!(
                "Expected MarketError::{}({:?}), got different variant {:?}",
                variant_name, expected_substr, err
            ),
        },
        Ok(val) => panic!(
            "Expected Err(MarketError::{}({:?})), got Ok({:?})",
            variant_name, expected_substr, val
        ),
    }
}

fn assert_validation_err<T: std::fmt::Debug>(res: Result<T, MarketError>, expected_substr: &str) {
    assert_err_variant(res, "Validation", expected_substr, |e| match e {
        MarketError::Validation(msg) => Some(msg.as_str()),
        _ => None,
    });
}

fn assert_slot_err<T: std::fmt::Debug>(res: Result<T, MarketError>, expected_substr: &str) {
    assert_err_variant(res, "Slot", expected_substr, |e| match e {
        MarketError::Slot(msg) => Some(msg.as_str()),
        _ => None,
    });
}

fn assert_crypto_err<T: std::fmt::Debug>(res: Result<T, MarketError>, expected_substr: &str) {
    assert_err_variant(res, "Crypto", expected_substr, |e| match e {
        MarketError::Crypto(msg) => Some(msg.as_str()),
        _ => None,
    });
}

fn assert_payload_too_large_err<T: std::fmt::Debug>(
    res: Result<T, MarketError>,
    expected_substr: &str,
) {
    assert_err_variant(res, "PayloadTooLarge", expected_substr, |e| match e {
        MarketError::PayloadTooLarge(msg) => Some(msg.as_str()),
        _ => None,
    });
}

fn assert_unknown_field_err<T: std::fmt::Debug>(
    res: Result<T, serde_json::Error>,
    field_name: &str,
) {
    let err = res.expect_err("expected serde_json::from_str to reject unknown field");
    let msg = err.to_string();
    let expected = format!("unknown field `{}`", field_name);
    assert!(
        msg.contains(&expected),
        "Expected serde_json unknown field error for {:?}, got {:?}",
        field_name,
        msg
    );
}

fn make_key(seed_byte: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed_byte; 32])
}

#[test]
fn test_direct_crypto_derivations_and_constants() {
    let alice_sk = make_key(1);
    let bob_sk = make_key(2);
    let bob_vk = bob_sk.verifying_key();
    let alice_vk = alice_sk.verifying_key();

    // Symmetry: X25519(x(a), x(B)) == X25519(x(b), x(A))
    let shared_ab = derive_post_shared_secret(&alice_sk, &bob_vk).unwrap();
    let shared_ba = derive_post_shared_secret(&bob_sk, &alice_vk).unwrap();
    assert_eq!(shared_ab, shared_ba);
    assert_ne!(shared_ab, [0u8; 32]);

    let nonce = [7u8; 24];
    let tag = compute_post_tag16(&shared_ab, &nonce);
    assert_ne!(tag, [0u8; 16]);

    let k_box = derive_post_box_key(&shared_ab, &nonce).unwrap();
    assert_ne!(k_box, [0u8; 32]);

    let master_seed = [9u8; 32];
    let dummy_k = derive_dummy_key(&master_seed);
    let dummy_tag = compute_dummy_tag16(&dummy_k, &nonce);
    assert_ne!(dummy_tag, [0u8; 16]);

    assert_eq!(POST_SLOT_MAGIC, b"HMPOST01");
}

fn sample_envelope(msg_id: &str, byte_len: usize) -> PostEnvelope {
    PostEnvelope {
        msg_id: msg_id.to_string(),
        sender_did: "did:key:zSenderPlaceholder".to_string(),
        recipient_did: None,
        created_at: 1700000000,
        reply_drops: vec![DropDescriptor {
            write_url: "https://drop.example.com/write".to_string(),
            read_url: "https://drop.example.com/read".to_string(),
            slot_id: None,
            drop_pub: hex::encode([7u8; 32]),
        }],
        container_bytes: vec![42u8; byte_len],
    }
}

#[test]
fn test_post_tag16_and_box_sealing_unauthorized_isolation() {
    let alice_sk = make_key(1);
    let alice_vk = alice_sk.verifying_key();
    let alice_did = create_user_id(&alice_vk, None).unwrap();

    let bob_sk = make_key(2);
    let bob_vk = bob_sk.verifying_key();

    let charlie_sk = make_key(3);
    let charlie_vk = charlie_sk.verifying_key();
    let charlie_did = create_user_id(&charlie_vk, None).unwrap();

    let envelope = sample_envelope("msg-001", 120);

    // Alice seals box for Bob
    let entry = seal_post_box(&alice_sk, &bob_vk, &envelope).unwrap();
    assert_eq!(entry.ciphertext.len(), POST_BOX_TIERS[0]); // 4 KB tier

    // Bob opens successfully from Alice
    let opened = try_open_post_box_from_sender(&bob_sk, &alice_vk, &entry).unwrap();
    assert_eq!(opened, Some(envelope.clone()));

    // Charlie tries to open from Alice: tag16 check fails, returns Ok(None) immediately
    let charlie_opened = try_open_post_box_from_sender(&charlie_sk, &alice_vk, &entry).unwrap();
    assert_eq!(charlie_opened, None);

    // Bob checks if message was from Charlie: tag16 check fails, returns Ok(None)
    let bob_from_charlie = try_open_post_box_from_sender(&bob_sk, &charlie_vk, &entry).unwrap();
    assert_eq!(bob_from_charlie, None);

    // Multi-sender lookup: prepared senders containing Alice returns (alice_did, envelope)
    let senders = vec![
        (charlie_did.clone(), charlie_vk),
        (alice_did.clone(), alice_vk),
    ];
    let prepared_with_alice = prepare_post_senders(&bob_sk, &senders);
    let matched = try_open_post_box_prepared(&prepared_with_alice, &entry).unwrap();
    assert_eq!(matched, Some((alice_did.clone(), envelope.clone())));

    // Reuse same prepared_with_alice across a second box from Alice
    let envelope_2 = sample_envelope("msg-002", 64);
    let entry_2 = seal_post_box(&alice_sk, &bob_vk, &envelope_2).unwrap();
    let matched_2 = try_open_post_box_prepared(&prepared_with_alice, &entry_2).unwrap();
    assert_eq!(matched_2, Some((alice_did, envelope_2)));

    // Multi-sender lookup without Alice returns Ok(None)
    let senders_without_alice = vec![(charlie_did, charlie_vk)];
    let prepared_without_alice = prepare_post_senders(&bob_sk, &senders_without_alice);
    let unmatched = try_open_post_box_prepared(&prepared_without_alice, &entry).unwrap();
    assert_eq!(unmatched, None);
}

#[test]
fn test_fixed_tier_padding_and_aad_tamper_detection() {
    let alice_sk = make_key(10);
    let bob_sk = make_key(20);
    let bob_vk = bob_sk.verifying_key();

    // 1. Tier 0: 4,096 bytes (small payload)
    let env_small = sample_envelope("small", 50);
    let entry_small = seal_post_box(&alice_sk, &bob_vk, &env_small).unwrap();
    assert_eq!(entry_small.ciphertext.len(), 4_096);

    // 2. Tier 1: 16,384 bytes (~3 KB payload -> ~9 KB JSON)
    let env_med = sample_envelope("med", 3_000);
    let entry_med = seal_post_box(&alice_sk, &bob_vk, &env_med).unwrap();
    assert_eq!(entry_med.ciphertext.len(), 16_384);

    // 3. Tier 2: 65,536 bytes (~15 KB payload -> ~45 KB JSON)
    let env_large = sample_envelope("large", 15_000);
    let entry_large = seal_post_box(&alice_sk, &bob_vk, &env_large).unwrap();
    assert_eq!(entry_large.ciphertext.len(), 65_536);

    // 4. Tier 3: 262,144 bytes (~60 KB payload -> ~180 KB JSON)
    let env_xl = sample_envelope("xlarge", 60_000);
    let entry_xl = seal_post_box(&alice_sk, &bob_vk, &env_xl).unwrap();
    assert_eq!(entry_xl.ciphertext.len(), 262_144);

    // 5. Tier 4: 524,234 bytes (~115 KB raw bytes -> ~345 KB JSON)
    let env_xxl = sample_envelope("xxlarge", 115_000);
    let entry_xxl = seal_post_box(&alice_sk, &bob_vk, &env_xxl).unwrap();
    assert_eq!(entry_xxl.ciphertext.len(), POST_BOX_MAX_TIER_BYTES);

    // 6. Payload too large (> POST_BOX_MAX_TIER_BYTES in JSON: 200 KB raw -> ~600 KB JSON)
    let env_too_large = sample_envelope("too_large", 200_000);
    let err = seal_post_box(&alice_sk, &bob_vk, &env_too_large);
    let expected_limit = format!("exceeds maximum post box tier {POST_BOX_MAX_TIER_BYTES}");
    assert_payload_too_large_err(err, &expected_limit);

    // 6. Ciphertext tampering: mutating 1 byte causes AEAD decryption failure
    let mut tampered_entry = entry_small.clone();
    tampered_entry.ciphertext[100] ^= 0xFF;
    let tamper_res =
        try_open_post_box_from_sender(&bob_sk, &alice_sk.verifying_key(), &tampered_entry);
    assert_crypto_err(tamper_res, "AEAD authentication failed:");

    // 7. Nonce tampering: mutating nonce causes tag mismatch (returns Ok(None))
    let mut nonce_tampered = entry_small.clone();
    nonce_tampered.msg_nonce[0] ^= 0xFF;
    let res =
        try_open_post_box_from_sender(&bob_sk, &alice_sk.verifying_key(), &nonce_tampered).unwrap();
    assert_eq!(res, None);
}

#[test]
fn test_dummy_post_box_and_encoding_properties() {
    let master_seed = [42u8; 32];
    let other_seed = [43u8; 32];

    let dummy = create_dummy_post_box(&master_seed);
    assert_eq!(dummy.ciphertext.len(), 4_096);
    assert!(is_own_dummy_post_box(&master_seed, &dummy));
    assert!(!is_own_dummy_post_box(&other_seed, &dummy));

    // A real entry is not recognized as own dummy
    let alice_sk = make_key(1);
    let bob_vk = make_key(2).verifying_key();
    let real_entry = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("test", 30)).unwrap();
    assert!(!is_own_dummy_post_box(&master_seed, &real_entry));

    // 0 real entries -> padded with 2 dummies
    let slot_0 = encode_post_slot(&master_seed, &[], DROP_POST_MAX_BYTES).unwrap();
    let decoded_0 = decode_post_slot(&slot_0).unwrap();
    assert_eq!(decoded_0.len(), 2);
    assert!(is_own_dummy_post_box(&master_seed, &decoded_0[0]));
    assert!(is_own_dummy_post_box(&master_seed, &decoded_0[1]));

    // 1 real entry -> padded with 1 dummy (total 2 entries)
    let slot_1 = encode_post_slot(
        &master_seed,
        std::slice::from_ref(&real_entry),
        DROP_POST_MAX_BYTES,
    )
    .unwrap();
    let decoded_1 = decode_post_slot(&slot_1).unwrap();
    assert_eq!(decoded_1.len(), 2);
    let dummy_count = decoded_1
        .iter()
        .filter(|e| is_own_dummy_post_box(&master_seed, e))
        .count();
    let real_count = decoded_1
        .iter()
        .filter(|e| e.tag16 == real_entry.tag16)
        .count();
    assert_eq!(dummy_count, 1);
    assert_eq!(real_count, 1);

    // 2 real entries -> 0 dummies added (total 2 entries)
    let real_entry_2 = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("test2", 40)).unwrap();
    let slot_2 = encode_post_slot(
        &master_seed,
        &[real_entry.clone(), real_entry_2.clone()],
        DROP_POST_MAX_BYTES,
    )
    .unwrap();
    let decoded_2 = decode_post_slot(&slot_2).unwrap();
    assert_eq!(decoded_2.len(), 2);
    assert_eq!(
        decoded_2
            .iter()
            .filter(|e| is_own_dummy_post_box(&master_seed, e))
            .count(),
        0
    );

    // 3 real entries -> 0 dummies added (total 3 entries)
    let real_entry_3 = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("test3", 50)).unwrap();
    let slot_3 = encode_post_slot(
        &master_seed,
        &[real_entry, real_entry_2, real_entry_3],
        DROP_POST_MAX_BYTES,
    )
    .unwrap();
    let decoded_3 = decode_post_slot(&slot_3).unwrap();
    assert_eq!(decoded_3.len(), 3);
}

#[test]
fn test_multi_device_if_match_merge() {
    let master_seed = [99u8; 32];
    let alice_sk = make_key(1);
    let bob_vk = make_key(2).verifying_key();

    let entry_1 = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("item-1", 80)).unwrap();
    let entry_2 = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("item-2", 80)).unwrap();
    let entry_3 = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("item-3", 80)).unwrap();

    // Device A encodes slot with entry_1 (generates 1 dummy)
    let slot_dev_a = encode_post_slot(
        &master_seed,
        std::slice::from_ref(&entry_1),
        DROP_POST_MAX_BYTES,
    )
    .unwrap();

    // Device B packs non-empty additions without entry_1, dropping old dummy boxes via pack_post_slot
    let remote_real: Vec<_> = decode_post_slot(&slot_dev_a)
        .unwrap()
        .into_iter()
        .filter(|e| !is_own_dummy_post_box(&master_seed, e) && e.tag16 != entry_1.tag16)
        .collect();
    let mut additions = remote_real;
    additions.push(entry_2.clone());
    additions.push(entry_3.clone());
    let packed = pack_post_slot(&master_seed, &additions, DROP_POST_MAX_BYTES).unwrap();

    let decoded = decode_post_slot(&packed.blob).unwrap();
    // entry_1 should be gone, old dummy from dev A stripped, entry_2 and entry_3 present (total 2)
    assert_eq!(decoded.len(), 2);
    assert!(!decoded.iter().any(|e| e.tag16 == entry_1.tag16));
    assert!(decoded.iter().any(|e| e.tag16 == entry_2.tag16));
    assert!(decoded.iter().any(|e| e.tag16 == entry_3.tag16));
    // Dummies count should be 0 because 2 real entries exist
    let dummies = decoded
        .iter()
        .filter(|e| is_own_dummy_post_box(&master_seed, e))
        .count();
    assert_eq!(dummies, 0);

    // Test idempotent re-pack deduplication of already present entries (no duplicates)
    let mut dup_input = decoded;
    dup_input.push(entry_2);
    let re_packed = pack_post_slot(&master_seed, &dup_input, DROP_POST_MAX_BYTES).unwrap();
    let decoded_re = decode_post_slot(&re_packed.blob).unwrap();
    assert_eq!(decoded_re.len(), 2);
}

#[test]
fn test_decode_post_slot_corruptions() {
    let master_seed = [1u8; 32];
    let alice_sk = make_key(1);
    let bob_vk = make_key(2).verifying_key();
    let real_entry = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("c", 20)).unwrap();

    let valid_slot = encode_post_slot(
        &master_seed,
        std::slice::from_ref(&real_entry),
        DROP_POST_MAX_BYTES,
    )
    .unwrap();
    // Positive baseline: valid encoded slot decodes cleanly
    assert_eq!(decode_post_slot(&valid_slot).unwrap().len(), 2);

    // Too short (< 10 bytes)
    assert_slot_err(
        decode_post_slot(&valid_slot[0..8]),
        "Post slot too short: 8 bytes",
    );

    // Wrong magic
    let mut bad_magic = valid_slot.clone();
    bad_magic[0] = b'X';
    assert_slot_err(
        decode_post_slot(&bad_magic),
        "Invalid post slot magic header",
    );

    // Truncated entry header
    assert_slot_err(
        decode_post_slot(&valid_slot[0..20]),
        "Truncated post box header at entry 0",
    );

    // Invalid tier length on entry 0 (bytes 50..54 hold u32_be ct_len)
    let mut bad_tier = valid_slot.clone();
    bad_tier[50..54].copy_from_slice(&1234u32.to_be_bytes());
    assert_slot_err(
        decode_post_slot(&bad_tier),
        "Invalid post box tier length 1234 at entry 0",
    );

    // Truncated ciphertext on entry 1
    assert_slot_err(
        decode_post_slot(&valid_slot[..valid_slot.len() - 1]),
        "Truncated ciphertext for entry 1:",
    );

    // Trailing junk
    let mut trailing = valid_slot.clone();
    trailing.push(0xAA);
    assert_slot_err(
        decode_post_slot(&trailing),
        "Trailing unexpected bytes in post slot:",
    );
}

#[test]
fn test_message_thread_models_and_rate_limiting() {
    let ad_context = ThreadContext::Ad {
        ad_id: "0123456789abcdef".to_string(),
        ad_title: "Fresh Bio Honey".to_string(),
    };
    let start_ad = MessageThreadStart {
        thread_id: "thr-123".to_string(),
        context: ad_context,
        text: "Hello! Is this still available for pickup this weekend?".to_string(),
        created_at: 1700000000,
    };
    assert_eq!(validate_message_thread_start(&start_ad), Ok(()));

    let start_skill = MessageThreadStart {
        thread_id: "thr-456".to_string(),
        context: ThreadContext::Skill {
            skill_title: "Honey Maker".to_string(),
        },
        text: "Hi, can you make custom honey?".to_string(),
        created_at: 1700000000,
    };
    assert_eq!(validate_message_thread_start(&start_skill), Ok(()));

    let start_direct = MessageThreadStart {
        thread_id: "thr-789".to_string(),
        context: ThreadContext::Direct,
        text: "Hi, just saying hello!".to_string(),
        created_at: 1700000000,
    };
    assert_eq!(validate_message_thread_start(&start_direct), Ok(()));

    // Empty message
    let mut empty_msg = start_ad.clone();
    empty_msg.text = "   ".to_string();
    assert_validation_err(
        validate_message_thread_start(&empty_msg),
        "text cannot be empty",
    );

    // Text exceeding 500 chars
    let mut long_msg = start_ad.clone();
    long_msg.text = "A".repeat(MAX_MESSAGE_CHARS + 1);
    assert_validation_err(
        validate_message_thread_start(&long_msg),
        "text length 501 exceeds MAX_MESSAGE_CHARS (500)",
    );

    // Exact 500 chars is accepted
    long_msg.text = "A".repeat(MAX_MESSAGE_CHARS);
    assert_eq!(validate_message_thread_start(&long_msg), Ok(()));

    // Control characters in context title rejected
    let mut bad_title = start_skill.clone();
    bad_title.context = ThreadContext::Skill {
        skill_title: "Honey\nSpoof".to_string(),
    };
    assert_validation_err(
        validate_message_thread_start(&bad_title),
        "control characters",
    );

    // Thread reply testing
    let reply_ok = MessageThreadReply {
        thread_id: "thr-123".to_string(),
        msg_id: "msg-2".to_string(),
        text: "Does 4pm work?".to_string(),
        created_at: 1700002000,
    };
    assert_eq!(validate_message_thread_reply(&reply_ok), Ok(()));

    let mut blank_reply = reply_ok.clone();
    blank_reply.text = "   ".to_string();
    assert_validation_err(
        validate_message_thread_reply(&blank_reply),
        "text cannot be empty",
    );

    let mut long_reply = reply_ok.clone();
    long_reply.text = "B".repeat(MAX_MESSAGE_CHARS + 1);
    assert_validation_err(
        validate_message_thread_reply(&long_reply),
        "text length 501 exceeds MAX_MESSAGE_CHARS (500)",
    );

    long_reply.text = "B".repeat(MAX_MESSAGE_CHARS);
    assert_eq!(validate_message_thread_reply(&long_reply), Ok(()));

    // Rate tracker testing (max 3 for testing)
    let mut tracker = MessageRateTracker::new(3);
    let context_key = "ad:0123456789abcdef";

    let sender_1 = "aaaa".repeat(16);
    let sender_2 = "bbbb".repeat(16);
    let sender_3 = "cccc".repeat(16);
    let sender_4 = "dddd".repeat(16);

    assert_eq!(tracker.record_thread(&sender_1, context_key), Ok(()));
    assert_eq!(tracker.open_count(context_key), 1);
    assert!(tracker.has_open_thread(&sender_1, context_key));

    let dup_err = tracker.record_thread(&sender_1, context_key);
    assert_validation_err(
        dup_err,
        "already has an open tracked thread for context ad:0123456789abcdef",
    );

    assert_eq!(tracker.record_thread(&sender_2, context_key), Ok(()));
    assert_eq!(tracker.record_thread(&sender_3, context_key), Ok(()));
    assert_eq!(tracker.open_count(context_key), 3);

    let cap_err = tracker.record_thread(&sender_4, context_key);
    assert_validation_err(
        cap_err,
        "Context ad:0123456789abcdef reached maximum open tracked threads (3)",
    );

    assert!(tracker.resolve_thread(&sender_1, context_key));
    assert_eq!(tracker.open_count(context_key), 2);
    assert!(!tracker.has_open_thread(&sender_1, context_key));

    assert_eq!(tracker.record_thread(&sender_4, context_key), Ok(()));
    assert_eq!(tracker.open_count(context_key), 3);
}

#[test]
fn test_auxiliary_payload_validations() {
    let receipt = PostDeliveryReceipt {
        acknowledged_msg_id: "msg-001".to_string(),
        acknowledged_tag16_hex: hex::encode([5u8; 16]),
        bundle_id: Some("bundle-xyz".to_string()),
        received_at: 1700000000,
    };
    assert_eq!(validate_post_delivery_receipt(&receipt), Ok(()));

    let mut bad_receipt = receipt.clone();
    bad_receipt.acknowledged_tag16_hex = "short".to_string();
    assert_validation_err(
        validate_post_delivery_receipt(&bad_receipt),
        "acknowledged_tag16_hex must be a valid 32-lowercase-hex string",
    );

    let alice_sk = make_key(1);
    let alice_did = create_user_id(&alice_sk.verifying_key(), None).unwrap();

    let handshake = WotHandshakeAssertion {
        sender_did: alice_did.clone(),
        sender_name: Some("Alice".to_string()),
        proposed_level: 1,
        wot_sync_json: "{\"version\":1}".to_string(),
        reply_requested: true,
        created_at: 1700000000,
    };
    assert_eq!(validate_wot_handshake_assertion(&handshake), Ok(()));

    let mut level0_handshake = handshake.clone();
    level0_handshake.proposed_level = 0;
    assert_eq!(validate_wot_handshake_assertion(&level0_handshake), Ok(()));

    let mut bad_level = handshake.clone();
    bad_level.proposed_level = 2; // only 0 or 1 allowed
    assert_validation_err(
        validate_wot_handshake_assertion(&bad_level),
        "proposed_level must be 0 or 1, got 2",
    );

    // ThreadContext context_key tests
    let ad_t = ThreadContext::Ad {
        ad_id: "abcdef0123456789".to_string(),
        ad_title: "Title".to_string(),
    };
    assert_eq!(ad_t.context_key(), "ad:abcdef0123456789");

    let skill_t = ThreadContext::Skill {
        skill_title: "Garden Work".to_string(),
    };
    assert_eq!(skill_t.context_key(), "skill:garden work");

    let direct_t = ThreadContext::Direct;
    assert_eq!(direct_t.context_key(), "direct");
}

// ---------------------------------------------------------------------------
// Proptest Invariants
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn proptest_decode_post_slot_arbitrary_bytes_no_panic(bytes in prop::collection::vec(any::<u8>(), 0..1024)) {
        let res = decode_post_slot(&bytes);
        if bytes.len() < 10 {
            prop_assert!(
                matches!(&res, Err(MarketError::Slot(msg)) if msg.contains("Post slot too short:")),
                "expected short slot error for len={}, got {:?}",
                bytes.len(),
                res
            );
        } else if &bytes[0..8] != POST_SLOT_MAGIC {
            prop_assert!(
                matches!(&res, Err(MarketError::Slot(msg)) if msg.contains("Invalid post slot magic header")),
                "expected bad magic error, got {:?}",
                res
            );
        } else {
            match res {
                Ok(entries) => {
                    prop_assert!(entries.iter().all(|e| POST_BOX_TIERS.contains(&e.ciphertext.len())));
                }
                Err(MarketError::Slot(_)) => {}
                other => prop_assert!(false, "unexpected error variant on arbitrary post slot: {:?}", other),
            }
        }
    }

    #[test]
    fn proptest_seal_and_open_roundtrip(
        payload_len in 1usize..2000,
        msg_id in "[a-z0-9]{1,16}",
    ) {
        let alice_sk = make_key(5);
        let bob_sk = make_key(6);
        let bob_vk = bob_sk.verifying_key();

        let env = sample_envelope(&msg_id, payload_len);
        let entry = seal_post_box(&alice_sk, &bob_vk, &env).unwrap();

        assert!(POST_BOX_TIERS.contains(&entry.ciphertext.len()));

        let opened = try_open_post_box_from_sender(&bob_sk, &alice_sk.verifying_key(), &entry).unwrap();
        prop_assert_eq!(opened, Some(env));
    }
}

#[test]
fn test_pack_post_slot_defers_overflow_and_isolates_oversized_entries() {
    use humoco_market::{merge_and_pack_post_slot, pack_post_slot, POST_SLOT_HEADER_BYTES};

    let alice_sk = make_key(11);
    let bob_sk = make_key(12);
    let bob_vk = bob_sk.verifying_key();
    let master_seed = [22u8; 32];

    // Two ~120KB JSON payloads seal into the 256 KB tier; one small payload seals into the 4 KB tier.
    let e1 = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("m1", 40_000)).unwrap();
    let e2 = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("m2", 40_000)).unwrap();
    let e3_small = seal_post_box(&alice_sk, &bob_vk, &sample_envelope("m3", 120)).unwrap();

    assert_eq!(e1.ciphertext.len(), POST_BOX_TIERS[3]);
    assert_eq!(e2.ciphertext.len(), POST_BOX_TIERS[3]);
    assert_eq!(e3_small.ciphertext.len(), POST_BOX_TIERS[0]);

    // Total raw size exceeds 512 KB, so work-conserving FIFO packing includes e1 + e3_small and defers e2.
    let packed = pack_post_slot(
        &master_seed,
        &[e1.clone(), e2.clone(), e3_small.clone()],
        DROP_POST_MAX_BYTES,
    )
    .unwrap();
    assert!(packed.blob.len() <= DROP_POST_MAX_BYTES);
    assert_eq!(packed.included_tags, vec![e1.tag16, e3_small.tag16]);
    assert_eq!(packed.deferred_tags, vec![e2.tag16]);
    assert!(packed.oversized_tags.is_empty());

    let decoded = decode_post_slot(&packed.blob).unwrap();
    assert_eq!(decoded.len(), 2);

    // Oversized single entry (> max_bytes) is reported in oversized_tags without blocking smaller entries.
    let small_cap = 8_192usize;
    let oversized_pack =
        pack_post_slot(&master_seed, &[e1.clone(), e3_small.clone()], small_cap).unwrap();
    assert!(oversized_pack.blob.len() <= small_cap);
    assert!(POST_SLOT_HEADER_BYTES + 44 + e3_small.ciphertext.len() <= small_cap);
    assert_eq!(oversized_pack.included_tags, vec![e3_small.tag16]);
    assert_eq!(oversized_pack.oversized_tags, vec![e1.tag16]);
    assert!(oversized_pack.deferred_tags.is_empty());

    // 412 conflict merge with remote 256 KB box + local 256 KB + local 4 KB must succeed within 512 KB,
    // prioritizing local additions and deferring the overflowing entry.
    let remote_blob =
        encode_post_slot(&master_seed, std::slice::from_ref(&e1), DROP_POST_MAX_BYTES).unwrap();
    let merged = merge_and_pack_post_slot(
        &master_seed,
        Some(&remote_blob),
        &[e2.clone(), e3_small.clone()],
        &[],
        DROP_POST_MAX_BYTES,
    )
    .unwrap();
    assert!(merged.blob.len() <= DROP_POST_MAX_BYTES);
    assert_eq!(merged.included_tags, vec![e2.tag16, e3_small.tag16]);
    assert_eq!(merged.deferred_tags, vec![e1.tag16]);
}

#[test]
fn s02_x3_deny_unknown_fields_on_market_and_post_wire_structs() {
    use humoco_market::{Ad, Skill};

    let ok_skill: Skill = serde_json::from_str(r#"{"title":"Repair"}"#).unwrap();
    assert_eq!(ok_skill.title, "Repair");
    assert_unknown_field_err(
        serde_json::from_str::<Skill>(r#"{"title":"Repair","unknownField":true}"#),
        "unknownField",
    );

    let ok_ad: Ad = serde_json::from_str(
        r#"{"id":"0123456789abcdef","kind":"offer","title":"Honey","publishedAt":100,"expiresAt":200}"#,
    )
    .unwrap();
    assert_eq!(ok_ad.id, "0123456789abcdef");
    assert_unknown_field_err(
        serde_json::from_str::<Ad>(
            r#"{"id":"0123456789abcdef","kind":"offer","title":"Honey","publishedAt":100,"expiresAt":200,"extra":1}"#,
        ),
        "extra",
    );

    let ok_drop: DropDescriptor = serde_json::from_str(
        r#"{"write_url":"https://a/w","read_url":"https://a/r","drop_pub":"aa"}"#,
    )
    .unwrap();
    assert_eq!(ok_drop.drop_pub, "aa");
    assert_unknown_field_err(
        serde_json::from_str::<DropDescriptor>(
            r#"{"write_url":"https://a/w","read_url":"https://a/r","drop_pub":"aa","extra":true}"#,
        ),
        "extra",
    );

    let ok_ad_ctx: ThreadContext =
        serde_json::from_str(r#"{"kind":"ad","ad_id":"0123456789abcdef","ad_title":"Honey"}"#)
            .unwrap();
    assert_eq!(ok_ad_ctx.context_key(), "ad:0123456789abcdef");
    assert_unknown_field_err(
        serde_json::from_str::<ThreadContext>(
            r#"{"kind":"ad","ad_id":"0123456789abcdef","ad_title":"Honey","extra":1}"#,
        ),
        "extra",
    );

    let ok_skill_ctx: ThreadContext =
        serde_json::from_str(r#"{"kind":"skill","skill_title":"Baking"}"#).unwrap();
    assert_eq!(ok_skill_ctx.context_key(), "skill:baking");
    assert_unknown_field_err(
        serde_json::from_str::<ThreadContext>(
            r#"{"kind":"skill","skill_title":"Baking","extra":1}"#,
        ),
        "extra",
    );

    let ok_direct_ctx: ThreadContext = serde_json::from_str(r#"{"kind":"direct"}"#).unwrap();
    assert_eq!(ok_direct_ctx.context_key(), "direct");
    assert_unknown_field_err(
        serde_json::from_str::<ThreadContext>(r#"{"kind":"direct","extra":1}"#),
        "extra",
    );

    let ok_start: MessageThreadStart = serde_json::from_str(
        r#"{"thread_id":"t1","context":{"kind":"direct"},"text":"Hi","created_at":100}"#,
    )
    .unwrap();
    assert_eq!(ok_start.thread_id, "t1");
    assert_unknown_field_err(
        serde_json::from_str::<MessageThreadStart>(
            r#"{"thread_id":"t1","context":{"kind":"direct"},"text":"Hi","created_at":100,"decision":"confirm"}"#,
        ),
        "decision",
    );
    assert_unknown_field_err(
        serde_json::from_str::<MessageThreadReply>(
            r#"{"thread_id":"t1","msg_id":"m1","text":"Hi","created_at":100,"payment_uri":"humoco://pay?to=x"}"#,
        ),
        "payment_uri",
    );

    let ok_receipt: PostDeliveryReceipt = serde_json::from_str(
        r#"{"acknowledged_msg_id":"m1","acknowledged_tag16_hex":"00000000000000000000000000000000","received_at":100}"#,
    )
    .unwrap();
    assert_eq!(ok_receipt.acknowledged_msg_id, "m1");
    assert_unknown_field_err(
        serde_json::from_str::<PostDeliveryReceipt>(
            r#"{"acknowledged_msg_id":"m1","acknowledged_tag16_hex":"00000000000000000000000000000000","received_at":100,"extra":1}"#,
        ),
        "extra",
    );

    let ok_handshake: WotHandshakeAssertion = serde_json::from_str(
        r#"{"sender_did":"did:key:z6Mki","proposed_level":1,"wot_sync_json":"{}","reply_requested":true,"created_at":100}"#,
    )
    .unwrap();
    assert_eq!(ok_handshake.proposed_level, 1);
    assert_unknown_field_err(
        serde_json::from_str::<WotHandshakeAssertion>(
            r#"{"sender_did":"did:key:z6Mki","proposed_level":1,"wot_sync_json":"{}","reply_requested":true,"created_at":100,"extra":1}"#,
        ),
        "extra",
    );
}

#[test]
fn test_512kb_tier_seals_340kb_and_packs_into_512kb_slot_only() {
    use humoco_market::{pack_post_slot, POST_BOX_MAX_TIER_BYTES, POST_BOX_TIERS};

    let alice_sk = make_key(31);
    let bob_sk = make_key(32);
    let bob_vk = bob_sk.verifying_key();
    let master_seed = [44u8; 32];

    // Raw payload (115k `42u8` entries -> ~345 KB JSON, since each `[42,]` element is 3 bytes)
    // exceeds old 256 KB tier and fits inside 512 KB tier POST_BOX_MAX_TIER_BYTES.
    let env_340k = sample_envelope("large-340k", 115_000);
    let entry = seal_post_box(&alice_sk, &bob_vk, &env_340k).unwrap();
    assert_eq!(entry.ciphertext.len(), POST_BOX_MAX_TIER_BYTES);
    assert_eq!(entry.ciphertext.len(), POST_BOX_TIERS[4]);

    let opened = try_open_post_box_from_sender(&bob_sk, &alice_sk.verifying_key(), &entry)
        .unwrap()
        .expect("340 KB envelope must decrypt back to original");
    assert_eq!(opened, env_340k);

    // Fits inside a 512 KB (`DROP_POST_MAX_BYTES`) server slot without overflow.
    let packed_512 = pack_post_slot(
        &master_seed,
        std::slice::from_ref(&entry),
        DROP_POST_MAX_BYTES,
    )
    .unwrap();
    assert!(packed_512.blob.len() <= DROP_POST_MAX_BYTES);
    assert_eq!(packed_512.included_tags, vec![entry.tag16]);
    assert!(packed_512.oversized_tags.is_empty());

    // Fails into `oversized_tags` on a 256 KB-limited server slot.
    let packed_256 = pack_post_slot(&master_seed, std::slice::from_ref(&entry), 262_144).unwrap();
    assert!(packed_256.included_tags.is_empty());
    assert_eq!(packed_256.oversized_tags, vec![entry.tag16]);

    // Envelope strictly above POST_BOX_MAX_TIER_BYTES rejects with MarketError::PayloadTooLarge.
    let too_big = sample_envelope("too-big", POST_BOX_MAX_TIER_BYTES);
    let err = seal_post_box(&alice_sk, &bob_vk, &too_big).unwrap_err();
    assert!(matches!(err, MarketError::PayloadTooLarge(_)));
}
