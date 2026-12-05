use ed25519_dalek::SigningKey;
use human_money_core::crypto::create_user_id;
use humoco_market::{
    canonicalize_write_url, derive_drop_admin_keypair, derive_drop_admin_seed,
    derive_drop_data_dir, derive_member_stealth_pubkey, derive_member_stealth_pubkey_admin,
    derive_public_drop_keypair, format_admin_request_message, format_member_request_message,
    sign_admin_request, sign_delete_account_request, sign_member_request_direct,
    sign_member_request_stealth, sign_member_stealth_message, MarketError, MemberPolicy,
    SignedDropHeaders,
};

fn assert_validation_err<T: std::fmt::Debug>(res: Result<T, MarketError>, expected_substr: &str) {
    let err = res.expect_err("expected MarketError::Validation");
    assert!(
        matches!(&err, MarketError::Validation(msg) if msg.contains(expected_substr)),
        "expected MarketError::Validation containing {:?}, got {:?}",
        expected_substr,
        err
    );
}

fn verify_ed25519_detached_hex(
    pubkey_hex64: &str,
    message: &[u8],
    sig_hex128: &str,
) -> Result<(), String> {
    let pk_bytes: [u8; 32] = hex::decode(pubkey_hex64)
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| "pubkey must be 32 bytes".to_string())?;
    let vk = ed25519_dalek::VerifyingKey::from_bytes(&pk_bytes).map_err(|e| e.to_string())?;
    if sig_hex128.len() != 128
        || !sig_hex128
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("Signature must be 128 lowercase hex chars".to_string());
    }
    let sig_bytes: [u8; 64] = hex::decode(sig_hex128)
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| "sig must be 64 bytes".to_string())?;
    let sig = ed25519_dalek::Signature::from_bytes(&sig_bytes);
    vk.verify_strict(message, &sig).map_err(|e| e.to_string())
}
use proptest::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
struct AdminKeyVector {
    seed_hex: String,
    admin_pubkey_hex: String,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
struct StealthMemberVector {
    member_seed_hex: String,
    member_did: String,
    stealth_pubkey_hex: String,
    test_message: String,
    stealth_signature_hex: String,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
struct PublicDropVector {
    input_url: String,
    canonical_url: String,
    public_user_pubkey_hex: String,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
struct DropAccessVectors {
    master_seed_hex: String,
    drop_index: u32,
    admin_key: AdminKeyVector,
    data_dir: String,
    members: Vec<StealthMemberVector>,
    public_drops: Vec<PublicDropVector>,
    sample_member_request_message: String,
    sample_admin_request_message: String,
}

#[test]
fn test_drop_access_deterministic_vectors() {
    let master_seed = [1u8; 32];
    let master_seed_hex = hex::encode(master_seed);
    let drop_index = 0u32;

    // Admin keypair
    let (admin_sk, _admin_vk, admin_pub) = derive_drop_admin_keypair(&master_seed, drop_index);
    let seed = derive_drop_admin_seed(&master_seed, drop_index);
    let admin_key = AdminKeyVector {
        seed_hex: hex::encode(seed),
        admin_pubkey_hex: admin_pub.clone(),
    };

    let data_dir = derive_drop_data_dir(&master_seed, drop_index);
    assert!(data_dir.starts_with("d-"));
    assert_eq!(data_dir.len(), 18); // "d-" + 16 hex chars

    // Member stealth key derivation
    let member_seeds = [[17u8; 32], [34u8; 32]];

    let mut members = Vec::new();
    let test_message = b"Humoco Stealth Protocol Test Message V1";

    for m_seed in member_seeds {
        let member_sk = SigningKey::from_bytes(&m_seed);
        let member_vk = member_sk.verifying_key();
        let member_did = create_user_id(&member_vk).unwrap();

        let stealth_pk_admin = derive_member_stealth_pubkey_admin(&admin_sk, &member_vk).unwrap();
        let stealth_pk_member = derive_member_stealth_pubkey(&member_sk, &admin_pub).unwrap();
        assert_eq!(stealth_pk_admin, stealth_pk_member);

        let (p_pub_hex, sig_hex) =
            sign_member_stealth_message(&member_sk, &admin_pub, test_message).unwrap();
        assert_eq!(p_pub_hex, stealth_pk_admin);

        // Verify with strict detached Ed25519
        verify_ed25519_detached_hex(&stealth_pk_admin, test_message, &sig_hex).unwrap();

        members.push(StealthMemberVector {
            member_seed_hex: hex::encode(m_seed),
            member_did,
            stealth_pubkey_hex: stealth_pk_admin,
            test_message: String::from_utf8_lossy(test_message).to_string(),
            stealth_signature_hex: sig_hex,
        });
    }

    // Public drop registration key derivation
    let public_drop_inputs = [
        "https://drop.humoco.org/sync.php",
        "drop.verein.de/",
        "http://127.0.0.1:8080/humoco/",
    ];

    let mut public_drops = Vec::new();
    for input_url in public_drop_inputs {
        let canonical_url = canonicalize_write_url(input_url).unwrap();
        let (_r, _r_pk, r_hex) = derive_public_drop_keypair(&master_seed, input_url).unwrap();
        public_drops.push(PublicDropVector {
            input_url: input_url.to_string(),
            canonical_url,
            public_user_pubkey_hex: r_hex,
        });
    }

    // Canonical request messages
    let sample_body = b"{\"hello\":\"world\"}";
    let sample_member_request_message = format_member_request_message(
        "PUT",
        "card",
        1700000000,
        "0123456789abcdef0123456789abcdef",
        sample_body,
    );
    let sample_admin_request_message = format_admin_request_message(
        "PUT_MEMBERS",
        "card",
        1700000000,
        "0123456789abcdef0123456789abcdef",
        sample_body,
    );

    let vectors = DropAccessVectors {
        master_seed_hex,
        drop_index,
        admin_key,
        data_dir,
        members,
        public_drops,
        sample_member_request_message,
        sample_admin_request_message,
    };

    let vector_path = "tests/vectors/sync_access.json";
    let loaded_content = std::fs::read_to_string(vector_path)
        .expect("Golden vector file tests/vectors/sync_access.json must exist");
    let loaded: DropAccessVectors = serde_json::from_str(&loaded_content).unwrap();
    assert_eq!(vectors, loaded);
}

#[test]
fn test_canonicalize_write_url_edge_cases() {
    // Normal https
    assert_eq!(
        canonicalize_write_url("https://example.com/sync.php").unwrap(),
        "https://example.com/sync.php"
    );
    // Bare domain prepends https:// and /sync.php
    assert_eq!(
        canonicalize_write_url("example.com").unwrap(),
        "https://example.com/sync.php"
    );
    // Trailing slash appends sync.php
    assert_eq!(
        canonicalize_write_url("https://example.com/my-sync/").unwrap(),
        "https://example.com/my-sync/sync.php"
    );
    // Missing trailing slash and missing sync.php automatically appends sync.php
    assert_eq!(
        canonicalize_write_url("https://example.com/my-sync").unwrap(),
        "https://example.com/my-sync/sync.php"
    );
    assert_eq!(
        canonicalize_write_url("example.com/my-sync").unwrap(),
        "https://example.com/my-sync/sync.php"
    );
    // Trailing slash after sync.php is trimmed
    assert_eq!(
        canonicalize_write_url("https://example.com/my-sync/sync.php/").unwrap(),
        "https://example.com/my-sync/sync.php"
    );
    // Port 443 stripped on https
    assert_eq!(
        canonicalize_write_url("https://EXAMPLE.COM:443/sync.php?query=1#frag").unwrap(),
        "https://example.com/sync.php"
    );
    // Custom https port preserved
    assert_eq!(
        canonicalize_write_url("https://example.com:8443/sync.php").unwrap(),
        "https://example.com:8443/sync.php"
    );
    // Loopback IPv4 http
    assert_eq!(
        canonicalize_write_url("http://127.0.0.1:8080/sync.php").unwrap(),
        "http://127.0.0.1:8080/sync.php"
    );
    // Loopback localhost port 80 stripped
    assert_eq!(
        canonicalize_write_url("http://localhost:80/").unwrap(),
        "http://localhost/sync.php"
    );
    // Loopback IPv6 http
    assert_eq!(
        canonicalize_write_url("http://[::1]:9000/").unwrap(),
        "http://[::1]:9000/sync.php"
    );

    // Non-loopback http auto-upgrades to https
    assert_eq!(
        canonicalize_write_url("http://example.com/sync.php").unwrap(),
        "https://example.com/sync.php"
    );
    assert_eq!(
        canonicalize_write_url("http://192.168.1.1/sync").unwrap(),
        "https://192.168.1.1/sync/sync.php"
    );

    // Unsupported scheme rejected
    assert_validation_err(
        canonicalize_write_url("ftp://example.com/sync.php"),
        "Unsupported scheme 'ftp'",
    );

    // Empty URL rejected
    assert_validation_err(canonicalize_write_url("   "), "write_url cannot be empty");
}

#[test]
fn test_http_request_signers() {
    let master_seed = [42u8; 32];
    let (admin_sk, _admin_vk, admin_pub) = derive_drop_admin_keypair(&master_seed, 0);

    let member_sk = SigningKey::from_bytes(&[99u8; 32]);
    let timestamp = 1700000000u64;
    let nonce = "11223344556677881122334455667788";
    let body = b"test payload";

    // Stealth member signer
    let stealth_headers =
        sign_member_request_stealth(&member_sk, &admin_pub, "PUT", "card", timestamp, nonce, body)
            .unwrap();
    assert_eq!(stealth_headers.timestamp, timestamp);
    assert_eq!(stealth_headers.nonce_hex, nonce);

    let expected_msg = format_member_request_message("PUT", "card", timestamp, nonce, body);
    assert_eq!(expected_msg.lines().count(), 6);
    assert!(verify_ed25519_detached_hex(
        &stealth_headers.pubkey_hex,
        expected_msg.as_bytes(),
        &stealth_headers.signature_hex
    )
    .is_ok());

    // Direct member signer (for public drop user R)
    let direct_headers =
        sign_member_request_direct(&member_sk, "PUT", "card", timestamp, nonce, body).unwrap();
    assert_eq!(
        direct_headers.pubkey_hex,
        hex::encode(member_sk.verifying_key().as_bytes())
    );
    assert!(verify_ed25519_detached_hex(
        &direct_headers.pubkey_hex,
        expected_msg.as_bytes(),
        &direct_headers.signature_hex
    )
    .is_ok());

    // JSON serialization / deserialization roundtrip (no prefix field)
    let json_none = serde_json::to_string(&direct_headers).unwrap();
    assert!(!json_none.contains("\"prefix\""));
    let de_none: SignedDropHeaders = serde_json::from_str(&json_none).unwrap();
    assert_eq!(de_none, direct_headers);

    // Admin request signer
    let admin_headers =
        sign_admin_request(&admin_sk, "PUT_MEMBERS", "card", timestamp, nonce, body);
    assert_eq!(admin_headers.pubkey_hex, admin_pub);
    let admin_msg = format_admin_request_message("PUT_MEMBERS", "card", timestamp, nonce, body);
    assert!(verify_ed25519_detached_hex(
        &admin_headers.pubkey_hex,
        admin_msg.as_bytes(),
        &admin_headers.signature_hex
    )
    .is_ok());
}

#[test]
fn test_compute_drop_members_rules() {
    let sk1 = SigningKey::from_bytes(&[10u8; 32]);
    let did1 = create_user_id(&sk1.verifying_key()).unwrap();

    let sk2 = SigningKey::from_bytes(&[20u8; 32]);
    let did2 = create_user_id(&sk2.verifying_key()).unwrap();

    let sk3 = SigningKey::from_bytes(&[30u8; 32]);
    let did3 = create_user_id(&sk3.verifying_key()).unwrap();

    let sk4 = SigningKey::from_bytes(&[40u8; 32]);
    let did4 = create_user_id(&sk4.verifying_key()).unwrap();

    let sk_deny = SigningKey::from_bytes(&[50u8; 32]);
    let did_deny = create_user_id(&sk_deny.verifying_key()).unwrap();

    let sk_hop0 = SigningKey::from_bytes(&[60u8; 32]);
    let did_hop0 = create_user_id(&sk_hop0.verifying_key()).unwrap();

    let direct = vec![
        (did1.clone(), 2),     // meets direct_min = 2
        (did2.clone(), 1),     // below direct_min = 2
        (did_deny.clone(), 3), // direct level 3, but in deny list
    ];

    let bridges = vec![(
        did1.clone(),
        2, // friend level meets bridge_min = 2
        vec![
            (did3.clone(), 2),     // Hop 2 meets hop2_min = 2
            (did4.clone(), 1),     // Hop 2 below hop2_min = 2
            (did_hop0.clone(), 0), // Hop 2 level 0 (must never traverse)
        ],
    )];

    let policy = MemberPolicy {
        direct_min: 2,
        hop2_enabled: true,
        bridge_min: 2,
        hop2_min: 2,
    };

    let allow = vec![did2.clone()];
    let deny = vec![did_deny.clone()];

    let stats = humoco_market::compute_drop_members_with_stats(
        &direct, &bridges, &policy, &allow, &deny, 300,
    );

    // did1 (direct level 2), did2 (allow list), did3 (hop 2 level 2)
    assert!(stats.member_dids.contains(&did1));
    assert!(stats.member_dids.contains(&did2));
    assert!(stats.member_dids.contains(&did3));
    assert!(!stats.member_dids.contains(&did4));
    assert!(!stats.member_dids.contains(&did_deny));
    assert!(!stats.member_dids.contains(&did_hop0));
}

// =========================================================================
//  PROPTEST INVARIANTS
// =========================================================================

proptest! {
    #[test]
    fn proptest_stealth_admin_member_equality(
        admin_seed in prop::array::uniform32(1u8..=255u8),
        member_seed in prop::array::uniform32(1u8..=255u8),
        msg in prop::collection::vec(any::<u8>(), 0..256),
    ) {
        let admin_sk = SigningKey::from_bytes(&admin_seed);
        let admin_vk = admin_sk.verifying_key();
        let admin_pk_hex = hex::encode(admin_vk.as_bytes());

        let member_sk = SigningKey::from_bytes(&member_seed);
        let member_vk = member_sk.verifying_key();

        let stealth_admin = derive_member_stealth_pubkey_admin(&admin_sk, &member_vk).unwrap();
        let stealth_member = derive_member_stealth_pubkey(&member_sk, &admin_pk_hex).unwrap();
        prop_assert_eq!(&stealth_admin, &stealth_member);

        let (p_hex, sig_hex) = sign_member_stealth_message(&member_sk, &admin_pk_hex, &msg).unwrap();
        prop_assert_eq!(&p_hex, &stealth_admin);
        prop_assert!(verify_ed25519_detached_hex(&p_hex, &msg, &sig_hex).is_ok());
    }

    #[test]
    fn proptest_unlinkability_across_drops(
        admin_seed_1 in prop::array::uniform32(1u8..=127u8),
        admin_seed_2 in prop::array::uniform32(128u8..=255u8),
        member_seed in prop::array::uniform32(1u8..=255u8),
    ) {
        let admin_sk_1 = SigningKey::from_bytes(&admin_seed_1);
        let admin_sk_2 = SigningKey::from_bytes(&admin_seed_2);

        let member_sk = SigningKey::from_bytes(&member_seed);
        let member_vk = member_sk.verifying_key();

        let stealth_1 = derive_member_stealth_pubkey_admin(&admin_sk_1, &member_vk).unwrap();
        let stealth_2 = derive_member_stealth_pubkey_admin(&admin_sk_2, &member_vk).unwrap();

        prop_assert_ne!(stealth_1, stealth_2);
    }

    #[test]
    fn proptest_public_drop_isolation(
        master_seed in prop::array::uniform32(1u8..=255u8),
        host_suffix_1 in "[a-z0-9]{3,8}",
        host_suffix_2 in "[a-z0-9]{3,8}",
    ) {
        prop_assume!(host_suffix_1 != host_suffix_2);
        let url_1 = format!("https://drop-{}.org/sync.php", host_suffix_1);
        let url_2 = format!("https://drop-{}.org/sync.php", host_suffix_2);

        let (_r1, _r1_pk, r1_hex) = derive_public_drop_keypair(&master_seed, &url_1).unwrap();
        let (_r2, _r2_pk, r2_hex) = derive_public_drop_keypair(&master_seed, &url_2).unwrap();

        prop_assert_ne!(r1_hex, r2_hex);
    }
}

#[test]
fn test_sign_delete_account_request_matches_spec() {
    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let headers = sign_delete_account_request(&sk, 1700000123, "abcdef0123456789abcdef0123456789");
    let expected_msg = format_member_request_message(
        "DELETE_ACCOUNT",
        "",
        1700000123,
        "abcdef0123456789abcdef0123456789",
        &[],
    );
    assert_eq!(expected_msg.lines().count(), 6);
    assert!(verify_ed25519_detached_hex(
        &headers.pubkey_hex,
        expected_msg.as_bytes(),
        &headers.signature_hex,
    )
    .is_ok());
}

#[test]
fn test_channelless_admin_actions_omit_channel_line() {
    let body = b"{\"test\":true}";
    for action in ["PUT_REVOKE", "PUT_LOCK_DELEGATE", "POST_LOCK_SELFTEST"] {
        let msg = format_admin_request_message(
            action,
            "",
            1700000000,
            "0123456789abcdef0123456789abcdef",
            body,
        );
        let lines: Vec<&str> = msg.lines().collect();
        assert_eq!(
            lines.len(),
            5,
            "{} must sign 5 lines without empty channel line",
            action
        );
        assert_eq!(lines[0], "HUMOCO-DROP-ADMIN-V1");
        assert_eq!(lines[1], action);
        assert_eq!(lines[2], "1700000000");
    }

    let status_msg = format_admin_request_message(
        "STATUS",
        "",
        1700000000,
        "0123456789abcdef0123456789abcdef",
        b"",
    );
    assert_eq!(status_msg.lines().count(), 6);

    let del_msg = humoco_market::format_lock_delegate_signature_message(
        &"aa".repeat(32),
        &"bb".repeat(32),
        "https://sync.example/write",
        "https://sync.example/read",
        1700000000,
    );
    assert_eq!(
        del_msg,
        format!(
            "HUMOCO-LOCK-DELEGATE-V1\n{}\n{}\nhttps://sync.example/write\nhttps://sync.example/read\n1700000000",
            "aa".repeat(32),
            "bb".repeat(32)
        )
    );
}

#[test]
fn test_canonicalize_write_url_strips_trailing_drop_data_dir_segment() {
    assert_eq!(
        canonicalize_write_url("http://127.0.0.1:18081/d-0123456789abcdef").unwrap(),
        "http://127.0.0.1:18081/sync.php"
    );
    assert_eq!(
        canonicalize_write_url("https://sync.example/sub/d-A1B2C3D4E5F60718/").unwrap(),
        "https://sync.example/sub/sync.php"
    );
    // Non-drop segments (wrong length, non-'d-' prefix, non-hex suffix) or inner path segments must be preserved intact
    assert_eq!(
        canonicalize_write_url("https://sync.example/d-xyz").unwrap(),
        "https://sync.example/d-xyz/sync.php"
    );
    assert_eq!(
        canonicalize_write_url("https://sync.example/x-0123456789abcdef").unwrap(),
        "https://sync.example/x-0123456789abcdef/sync.php"
    );
    assert_eq!(
        canonicalize_write_url("https://sync.example/d-0123456789abcdzz").unwrap(),
        "https://sync.example/d-0123456789abcdzz/sync.php"
    );
    assert_eq!(
        canonicalize_write_url("https://sync.example/d-012345").unwrap(),
        "https://sync.example/d-012345/sync.php"
    );
    assert_eq!(
        canonicalize_write_url("https://sync.example/d-0123456789abcdef/sync.php").unwrap(),
        "https://sync.example/d-0123456789abcdef/sync.php"
    );
}
