use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use ed25519_dalek::SigningKey;
use human_money_core::crypto::{create_user_id, sign_ed25519};
use human_money_core::MnemonicLanguage;
use humoco_market::recovery::{
    build_emergency_kit_uri, create_social_recovery_vault_bundle,
    open_and_verify_guardian_release_reply, parse_emergency_kit_uri, parse_recovery_request_uri,
    seal_guardian_release_reply, seal_recovery_master_payload, unseal_recovery_master_payload,
    EmergencyKitData, GuardianReleasePayload, RecoveryKdfParams, RecoveryMasterPayload,
};
use humoco_market::sd_card::{
    compute_digest128, decoded_items, strip_disclosures_beyond_distance, CardJwsHeader,
    CardPayload, SD_CARD_ALG, SD_CARD_TYP,
};
use humoco_market::{
    decode_post_slot, encode_post_slot, open_multi_class_slot_blob, open_slot_payload, render_wire,
    seal_slot_payload, unpad_backup_slot_bytes, validate_sd_card, verify_sd_card, Ad, AdKind,
    CardItem, DropDescriptor, MarketError, PostBoxEntry, WireFilter, CARD_SD_PADDED_LEN,
    POST_SLOT_MAGIC,
};
use serde_json::json;
use x25519_dalek::StaticSecret;

const FROZEN_SD_CARD_V1: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6Imh1bW9jby1jYXJkK3NkLWp3dCJ9.eyJfc2QiOlsiLXRVbzdRZHdCWVQwVzF1U0ZWZjRzZyIsIjBMelNQazdWcHNkM3l0Q0syakdkenciLCIwVkRFd1JWTWhOa2RDQV9ZeUxpYzdBIiwiMkJCX1R2QTVHNEppMHdwempPUGIzUSIsIjJlU01vN0lpeXI1SjluUjJtUWdZUUEiLCIzWHpSOWg0ck9xN21DYVVoM0xpenNnIiwiNmpDYXB4NG1uQjBwVVF6S2FVQVVnUSIsIkJkRnhYTi00dmMyN01wTmZ2LS1ST3ciLCJDbmczZWk4Z1F5OEprT3JyLTJoWjR3IiwiRFItVGZnc2doR0tlbkhOSjBCX3RMQSIsIkd3Mm5aLUV0ZDBfMGRJZ1hVeVZzeGciLCJIMTRaZzEycHgwUEJUeFZDZW8wU0l3IiwiSWpCdGFxMmd4R3hYY1dhSDFiZ3dOUSIsIkpmcWphSXQta0t5NVFHRzNqWDl0VUEiLCJLYjdUNkdmZTQyLV9ESnJ0NlZ4YmhRIiwiTVlMa0JiTERRd2lNTmtHNUF4RDdLUSIsIk1qbS1aSFBBYlB2S3JqU28zWE13VmciLCJQbi1tQl83eXFFcVpoaUZoNVVNZ0p3IiwiVURPT2NWb2hLdUNDbjFCQmlGWTdlQSIsIlcySDA3OU9Wa3FKZmJRQXVqaHdZSVEiLCJaRUdNNmYwOEUzWjVyaXFKc3FnbGhnIiwiXzhfcEJKTlgwRHNHdUtXQjJpT0NUQSIsIl9SWTFyblRrZXNMSnczQkpDYmIxRnciLCJiUVBkMzAxMW9OTjNCaS1vd3dzMndRIiwiYlQ4UWk3alh6WHVSUGh4bjZKLUlaUSIsImNaTlp4NjlZaWh0Sm5GLUZwNkcwaVEiLCJlNHFabl8wR1h2emJUZ1FBMm9naWJ3IiwicGhJckxyTEQzZW16ZFk1dVdxVGN5dyIsInE2ck13VTdkR3lJMHZESjdTVXpyZGciLCJ3RGctaExNamMzazBXZW1MTmtCWTJBIiwid0xMUnFETUVnS3lLNERGWkRWRld5USIsIndYc3Bxc0JYM2lFZkpPODYzejBjaVEiXSwiYWRfY291bnQiOjAsImFsbG93X2lucXVpcmllcyI6dHJ1ZSwiZGlkIjoiZGlkOmtleTp6Nk1rbU5MNnhrc2RFSkVOR2s5WjFxcUdzWTVuaktRZGpVMVVoblVFVXZXeVFVVlgiLCJtYXhfaG9wcyI6MywidiI6MTc5NTAwMDAwMCwidmFsaWRfdW50aWwiOjE4OTUwMDAwMDB9.JN1Mjb1o9lzjLvJiFds288T9A6V_LYcOACHr91d49E9xOGasMPBraCrtSwge7z6D20EToeWvUOBBic_7JgIZAA~WyJ1b0dFdFJMNWJzSkd1SGdYbkExaU9BIiwyLHsiayI6Im5hbWUiLCJ2Ijp7ImZpcnN0X25hbWUiOiJBbGljZSJ9fV0~";

const FROZEN_RECOVERY_REQ_V1: &str = "humoco://recovery-req?v=1&pk=AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA&ts=1795000000&name=Alice";
const FROZEN_EMERGENCY_KIT_V1: &str =
    "humoco://kit?v=1&ent=0102030405060708090a0b0c0d0e0f10&lang=2&pass=0&sync=W10";

#[test]
fn golden_v1_sd_card_recovery_and_kit_vectors_verify() {
    let card = verify_sd_card(FROZEN_SD_CARD_V1).expect("frozen v1 SD-Card must verify");
    assert_eq!(card.payload.v, 1_795_000_000);
    assert_eq!(card.payload.max_hops, 3);
    let items = decoded_items(&card);
    assert_eq!(items.len(), 1);
    assert!(matches!(
        &items[0].0,
        CardItem::Name { first_name: Some(name), .. } if name == "Alice"
    ));

    let req = parse_recovery_request_uri(FROZEN_RECOVERY_REQ_V1)
        .expect("frozen v1 recovery-req URI must parse");
    assert_eq!(req.version, 1);
    assert_eq!(req.ts, 1_795_000_000);
    assert_eq!(req.name_hint.as_deref(), Some("Alice"));

    let kit = parse_emergency_kit_uri(FROZEN_EMERGENCY_KIT_V1)
        .expect("frozen v1 emergency kit URI must parse");
    assert_eq!(kit.version, 1);
    assert_eq!(kit.language_code, 2);
    assert!(!kit.has_bip39_passphrase);
    assert_eq!(
        build_emergency_kit_uri(&kit).unwrap(),
        FROZEN_EMERGENCY_KIT_V1
    );
}

#[test]
fn unknown_v1x_sd_card_disclosure_is_validated_preserved_and_distance_stripped() {
    let sk = SigningKey::from_bytes(&[17u8; 32]);
    let did = create_user_id(&sk.verifying_key(), None).unwrap();

    // Known disclosure at max_distance=3 + unknown future v1.x disclosure at max_distance=2.
    let known_raw = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&(
            URL_SAFE_NO_PAD.encode([0x11u8; 16]),
            3u8,
            json!({ "k": "name", "v": { "first_name": "Alice" } }),
        ))
        .unwrap(),
    );
    let unknown_v1x_raw = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&(
            URL_SAFE_NO_PAD.encode([0x22u8; 16]),
            2u8,
            json!({ "k": "matrix_handle", "v": "@alice:example.org" }),
        ))
        .unwrap(),
    );

    let known_digest = compute_digest128(&known_raw);
    let unknown_digest = compute_digest128(&unknown_v1x_raw);

    let mut sd: Vec<String> = vec![known_digest.clone(), unknown_digest.clone()];
    for i in 2..CARD_SD_PADDED_LEN {
        sd.push(compute_digest128(&format!("decoy-{i}")));
    }
    sd.sort();

    let hdr_b64 = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&CardJwsHeader {
            alg: SD_CARD_ALG.to_string(),
            typ: SD_CARD_TYP.to_string(),
        })
        .unwrap(),
    );
    let pay_b64 = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&CardPayload {
            did,
            recipient_did: None,
            v: 1_795_000_000,
            valid_until: 1_895_000_000,
            max_hops: 3,
            ad_count: 0,
            allow_inquiries: false,
            drops: vec![],
            cosigner_veto_pub: None,
            _sd: sd,
        })
        .unwrap(),
    );
    let signing_input = format!("{hdr_b64}.{pay_b64}");
    let sig_b64 = URL_SAFE_NO_PAD.encode(sign_ed25519(&sk, signing_input.as_bytes()).to_bytes());
    let mut discs = [known_raw.clone(), unknown_v1x_raw.clone()];
    discs.sort();
    let wire = format!("{signing_input}.{sig_b64}~{}~", discs.join("~"));

    let mut card = verify_sd_card(&wire).expect("card with unknown v1.x item must verify");
    validate_sd_card(&card, wire.len()).expect("unknown v1.x item passes validation");
    assert_eq!(card.disclosures.len(), 2);

    // decoded_items ignores unknown v1.x kind safely while returning known Name item
    let items = decoded_items(&card);
    assert_eq!(items.len(), 1);
    assert!(matches!(items[0].0, CardItem::Name { .. }));

    // Full and NoAds preserve the unknown v1.x raw token; FitBytes skips unknown items.
    let rendered_full = render_wire(&card, 2, WireFilter::Full).unwrap();
    assert!(rendered_full.contains(&unknown_v1x_raw));
    let rendered_no_ads = render_wire(&card, 2, WireFilter::NoAds).unwrap();
    assert!(rendered_no_ads.contains(&unknown_v1x_raw));
    let rendered_fit = render_wire(&card, 2, WireFilter::FitBytes(8192)).unwrap();
    assert!(!rendered_fit.contains(&unknown_v1x_raw));
    assert!(rendered_fit.contains(&known_raw));

    // Distance stripping preserves unknown v1.x at hops=2 and removes it at hops=3.
    strip_disclosures_beyond_distance(&mut card, 2);
    assert!(card.disclosures.contains_key(&unknown_digest));
    strip_disclosures_beyond_distance(&mut card, 3);
    assert!(!card.disclosures.contains_key(&unknown_digest));
    assert!(card.disclosures.contains_key(&known_digest));
}

#[test]
fn reject_future_versions_and_magics_with_unsupported_future_format() {
    let recipient_sk = StaticSecret::from([5u8; 32]);
    let recipient_pk_ed = SigningKey::from_bytes(&[5u8; 32]).verifying_key();

    // 1. SlotBlob HMSLOT03
    let valid_slot = seal_slot_payload(b"hello", &[recipient_pk_ed], 65536).unwrap();
    let mut future_slot = valid_slot;
    future_slot[..8].copy_from_slice(b"HMSLOT03");
    assert_eq!(
        open_slot_payload(&future_slot, &recipient_sk).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "SlotBlob".to_string(),
            found: 3,
            max_supported: 2,
        }
    );

    // 2. MultiClassSlotBlob HMSLOTM3
    let mut future_multi = vec![0u8; 16];
    future_multi[..8].copy_from_slice(b"HMSLOTM3");
    assert_eq!(
        open_multi_class_slot_blob(&future_multi, &recipient_sk).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "MultiClassSlotBlob".to_string(),
            found: 3,
            max_supported: 2,
        }
    );

    // 3. BackupSlot HMBKP003
    let mut future_backup = vec![0u8; 65536];
    future_backup[..8].copy_from_slice(b"HMBKP003");
    assert_eq!(
        unpad_backup_slot_bytes(&future_backup).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "BackupSlot".to_string(),
            found: 3,
            max_supported: 2,
        }
    );

    // 4. PostSlot HMPOST02
    let mut future_post = vec![0u8; 16];
    future_post[..8].copy_from_slice(b"HMPOST02");
    assert_eq!(
        decode_post_slot(&future_post).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "PostSlot".to_string(),
            found: 2,
            max_supported: 1,
        }
    );
    let post_slot = encode_post_slot(
        &[9u8; 32],
        &[PostBoxEntry {
            msg_nonce: [1u8; 24],
            tag16: [2u8; 16],
            ciphertext: vec![0u8; humoco_market::POST_BOX_TIERS[0]],
        }],
        1024 * 1024,
    )
    .unwrap();
    assert_eq!(&post_slot[..8], POST_SLOT_MAGIC);
    assert!(!decode_post_slot(&post_slot).unwrap().is_empty());

    // 5. SdCard future typ (humoco-card+v2)
    let hdr = URL_SAFE_NO_PAD.encode(r#"{"alg":"EdDSA","typ":"humoco-card+v2"}"#);
    let pay = URL_SAFE_NO_PAD.encode("{}");
    let sig = URL_SAFE_NO_PAD.encode([0u8; 64]);
    let future_card = format!("{hdr}.{pay}.{sig}~");
    assert_eq!(
        verify_sd_card(&future_card).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "SdCard".to_string(),
            found: 2,
            max_supported: 1,
        }
    );

    // 6. Recovery & EmergencyKit future versions and language codes
    let mut master = RecoveryMasterPayload::new(
        "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK",
        vec![0x42; 16],
        MnemonicLanguage::English,
        None,
        false,
    );
    master.version = 2;
    let sealed_master = seal_recovery_master_payload(&master, &[3u8; 32]).unwrap();
    assert_eq!(
        unseal_recovery_master_payload(&sealed_master, &[3u8; 32]).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "RecoveryMasterPayload".to_string(),
            found: 2,
            max_supported: 1,
        }
    );

    assert_eq!(
        parse_recovery_request_uri(&FROZEN_RECOVERY_REQ_V1.replacen("v=1", "v=2", 1)).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "RecoveryRequestUri".to_string(),
            found: 2,
            max_supported: 1,
        }
    );
    assert_eq!(
        open_and_verify_guardian_release_reply(&[1u8; 32], "humoco://recovery-reply?v=2&data=AAAA")
            .unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "RecoveryReplyUri".to_string(),
            found: 2,
            max_supported: 1,
        }
    );
    assert_eq!(
        parse_emergency_kit_uri(&FROZEN_EMERGENCY_KIT_V1.replacen("v=1", "v=2", 1)).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "EmergencyKitUri".to_string(),
            found: 2,
            max_supported: 1,
        }
    );
    assert_eq!(
        parse_emergency_kit_uri(&FROZEN_EMERGENCY_KIT_V1.replacen("lang=2", "lang=12", 1))
            .unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "EmergencyKitLanguage".to_string(),
            found: 12,
            max_supported: 11,
        }
    );
}

fn build_signed_sd_card_from_raw_disclosures(
    sk: &SigningKey,
    header_json: serde_json::Value,
    raw_disclosures: &[String],
    ad_count: u8,
) -> String {
    let did = create_user_id(&sk.verifying_key(), None).unwrap();
    let mut sd: Vec<String> = raw_disclosures
        .iter()
        .map(|r| compute_digest128(r))
        .collect();
    for i in sd.len()..CARD_SD_PADDED_LEN {
        sd.push(compute_digest128(&format!("pad-decoy-{i}")));
    }
    sd.sort();

    let hdr_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header_json).unwrap());
    let pay_b64 = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&CardPayload {
            did,
            recipient_did: None,
            v: 1_795_000_000,
            valid_until: 1_895_000_000,
            max_hops: 3,
            ad_count,
            allow_inquiries: false,
            drops: vec![],
            cosigner_veto_pub: None,
            _sd: sd,
        })
        .unwrap(),
    );
    let signing_input = format!("{hdr_b64}.{pay_b64}");
    let sig_b64 = URL_SAFE_NO_PAD.encode(sign_ed25519(sk, signing_input.as_bytes()).to_bytes());
    let mut discs = raw_disclosures.to_vec();
    discs.sort();
    format!("{signing_input}.{sig_b64}~{}~", discs.join("~"))
}

#[test]
fn slot_and_post_magic_digit_and_multi_digit_version_boundaries() {
    let recipient_sk = StaticSecret::from([5u8; 32]);
    let recipient_pk_ed = SigningKey::from_bytes(&[5u8; 32]).verifying_key();

    // Non-digit magic headers must return Slot error (not UnsupportedFutureFormat)
    for bad_post in [
        b"HMPOSTX2\0\0".as_slice(),
        b"HMPOST0X\0\0".as_slice(),
        b"HMPOST00\0\0".as_slice(),
    ] {
        assert!(
            matches!(
                decode_post_slot(bad_post).unwrap_err(),
                MarketError::Slot(ref m) if m.contains("Invalid post slot magic header")
            ),
            "bad post magic {bad_post:?} must be rejected as invalid header"
        );
    }

    // Two-digit version >= 10 verifies tens digit multiplication (1 * 10 + 2 == 12)
    assert_eq!(
        decode_post_slot(b"HMPOST12\0\0").unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "PostSlot".to_string(),
            found: 12,
            max_supported: 1,
        }
    );

    let mut bad_slot_x = seal_slot_payload(b"hello", &[recipient_pk_ed], 65536).unwrap();
    bad_slot_x[..8].copy_from_slice(b"HMSLOT0X");
    assert!(matches!(
        open_slot_payload(&bad_slot_x, &recipient_sk).unwrap_err(),
        MarketError::Slot(ref m) if m.contains("Invalid SlotBlob magic header")
    ));

    let mut slot_v12 = bad_slot_x;
    slot_v12[..8].copy_from_slice(b"HMSLOT12");
    assert_eq!(
        open_slot_payload(&slot_v12, &recipient_sk).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "SlotBlob".to_string(),
            found: 12,
            max_supported: 2,
        }
    );
}

#[test]
fn recovery_and_kit_zero_boundary_and_future_uri_precheck() {
    let owner_sk = SigningKey::from_bytes(&[23u8; 32]);
    let owner_did = create_user_id(&owner_sk.verifying_key(), None).unwrap();

    // Master payload v1 baseline vs v0
    let master_v1 = RecoveryMasterPayload::new(
        &owner_did,
        vec![0x42; 16],
        MnemonicLanguage::English,
        None,
        false,
    );
    let sealed_v1 = seal_recovery_master_payload(&master_v1, &[3u8; 32]).unwrap();
    assert_eq!(
        unseal_recovery_master_payload(&sealed_v1, &[3u8; 32]).unwrap(),
        master_v1
    );

    let mut master_v0 = master_v1.clone();
    master_v0.version = 0;
    let sealed_v0 = seal_recovery_master_payload(&master_v0, &[3u8; 32]).unwrap();
    assert!(matches!(
        unseal_recovery_master_payload(&sealed_v0, &[3u8; 32]).unwrap_err(),
        MarketError::Validation(_)
    ));

    // Guardian release reply: positive baseline + v=0 + v=2 with invalid future data payload
    let kdf = RecoveryKdfParams::new_fast_test();
    let entries = create_social_recovery_vault_bundle(
        &owner_sk,
        &owner_did,
        "Alice",
        1,
        2,
        3,
        &[1, 2, 3],
        &["Alpha", "Beta", "Gamma"],
        &kdf,
        &master_v1,
        &[DropDescriptor {
            write_url: "https://sync.example.org/sync.php".to_string(),
            read_url: "https://sync.example.org/d".to_string(),
            drop_pub: hex::encode([0x11u8; 32]),
            slot_id: None,
        }],
        1_700_000_000,
    )
    .unwrap();
    let eph_sk = StaticSecret::from([41u8; 32]);
    let eph_pk = x25519_dalek::PublicKey::from(&eph_sk);
    let reply = GuardianReleasePayload {
        entry: entries[0].clone(),
        extra_sync_descriptors: vec![],
        released_at: 1_700_000_100,
    };
    let reply_uri = seal_guardian_release_reply(eph_pk.as_bytes(), &reply).unwrap();
    assert_eq!(
        open_and_verify_guardian_release_reply(&eph_sk.to_bytes(), &reply_uri).unwrap(),
        reply
    );
    assert!(matches!(
        open_and_verify_guardian_release_reply(
            &eph_sk.to_bytes(),
            "humoco://recovery-reply?v=0&data=AAAA"
        )
        .unwrap_err(),
        MarketError::Validation(_)
    ));
    assert_eq!(
        open_and_verify_guardian_release_reply(
            &eph_sk.to_bytes(),
            "humoco://recovery-reply?v=2&data=!!!future-cbor-or-pq!!!"
        )
        .unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "RecoveryReplyUri".to_string(),
            found: 2,
            max_supported: 1,
        }
    );

    // Future recovery-req & kit URIs with non-v1 param encodings still report UnsupportedFutureFormat
    assert_eq!(
        parse_recovery_request_uri("humoco://recovery-req?v=2&pk=not_v1_base64!&ts=bad")
            .unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "RecoveryRequestUri".to_string(),
            found: 2,
            max_supported: 1,
        }
    );
    assert_eq!(
        parse_recovery_request_uri("humoco://recovery-req?v=300&pk=future&ts=1").unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "RecoveryRequestUri".to_string(),
            found: 300,
            max_supported: 1,
        }
    );
    assert_eq!(
        parse_emergency_kit_uri("humoco://kit?v=2&ent=new_non_hex_format&lang=99").unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "EmergencyKitUri".to_string(),
            found: 2,
            max_supported: 1,
        }
    );

    // EmergencyKitData build v0/v2 & language boundary lang=11 (ok), lang=0 (Validation), lang=12 (UnsupportedFutureFormat)
    let mut kit_v0 = EmergencyKitData {
        version: 0,
        entropy_hex: "0102030405060708090a0b0c0d0e0f10".to_string(),
        language_code: 11,
        user_prefix: None,
        has_bip39_passphrase: false,
        sync_descriptors: vec![],
    };
    assert!(matches!(
        build_emergency_kit_uri(&kit_v0).unwrap_err(),
        MarketError::Validation(_)
    ));
    kit_v0.version = 2;
    assert_eq!(
        build_emergency_kit_uri(&kit_v0).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "EmergencyKitUri".to_string(),
            found: 2,
            max_supported: 1,
        }
    );
    let max_lang_kit =
        parse_emergency_kit_uri(&FROZEN_EMERGENCY_KIT_V1.replacen("lang=2", "lang=11", 1))
            .expect("lang=11 boundary must remain supported");
    assert_eq!(max_lang_kit.language_code, 11);
    assert!(matches!(
        parse_emergency_kit_uri(&FROZEN_EMERGENCY_KIT_V1.replacen("lang=2", "lang=0", 1))
            .unwrap_err(),
        MarketError::Validation(_)
    ));
}

#[test]
fn sd_card_header_typ_alg_and_disclosure_envelope_boundaries() {
    let sk = SigningKey::from_bytes(&[19u8; 32]);
    let name_disc = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&(
            URL_SAFE_NO_PAD.encode([0x11u8; 16]),
            3u8,
            json!({ "k": "name", "v": { "first_name": "Bob" } }),
        ))
        .unwrap(),
    );

    // Header typ/alg boundaries
    for (typ, alg) in [
        ("humoco-card+v0", SD_CARD_ALG),
        ("humoco-card-alt+v1", SD_CARD_ALG),
        ("other-card+v2", SD_CARD_ALG),
        ("bogus", "ML-DSA-44"),
        (SD_CARD_TYP, "none"),
        (SD_CARD_TYP, "HS256"),
    ] {
        let card = build_signed_sd_card_from_raw_disclosures(
            &sk,
            json!({ "alg": alg, "typ": typ }),
            std::slice::from_ref(&name_disc),
            0,
        );
        assert!(
            matches!(
                verify_sd_card(&card).unwrap_err(),
                MarketError::InvalidJws(_)
            ),
            "header (typ={typ}, alg={alg}) must fail with InvalidJws"
        );
    }

    let card_v3 = build_signed_sd_card_from_raw_disclosures(
        &sk,
        json!({ "alg": SD_CARD_ALG, "typ": "humoco-card+v3" }),
        std::slice::from_ref(&name_disc),
        0,
    );
    assert_eq!(
        verify_sd_card(&card_v3).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "SdCard".to_string(),
            found: 3,
            max_supported: 1,
        }
    );

    let card_pq = build_signed_sd_card_from_raw_disclosures(
        &sk,
        json!({ "alg": "ML-DSA-44", "typ": SD_CARD_TYP }),
        &[name_disc],
        0,
    );
    assert_eq!(
        verify_sd_card(&card_pq).unwrap_err(),
        MarketError::UnsupportedFutureFormat {
            component: "SdCardAlg".to_string(),
            found: 2,
            max_supported: 1,
        }
    );

    // Disclosure kind length == 64 accepted vs 65 / "" / "BadKind" / missing 'v' / extra key rejected
    let max_kind = "a".repeat(64);
    let ok_kind_disc = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&(
            URL_SAFE_NO_PAD.encode([0x12u8; 16]),
            1u8,
            json!({ "k": max_kind, "v": "ok" }),
        ))
        .unwrap(),
    );
    let ok_card = build_signed_sd_card_from_raw_disclosures(
        &sk,
        json!({ "alg": SD_CARD_ALG, "typ": SD_CARD_TYP }),
        &[ok_kind_disc],
        0,
    );
    assert_eq!(
        verify_sd_card(&ok_card)
            .expect("64-char unknown disclosure kind must verify")
            .disclosures
            .len(),
        1
    );

    for bad_item in [
        json!({ "k": "", "v": "empty" }),
        json!({ "k": "a".repeat(65), "v": "too_long" }),
        json!({ "k": "BadKind", "v": "upper" }),
        json!({ "k": "badge", "x": "no_v" }),
        json!({ "k": "badge", "v": "ok", "extra": 1 }),
    ] {
        let bad_disc = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&(URL_SAFE_NO_PAD.encode([0x13u8; 16]), 1u8, &bad_item)).unwrap(),
        );
        let bad_card = build_signed_sd_card_from_raw_disclosures(
            &sk,
            json!({ "alg": SD_CARD_ALG, "typ": SD_CARD_TYP }),
            &[bad_disc],
            0,
        );
        assert!(
            matches!(
                verify_sd_card(&bad_card).unwrap_err(),
                MarketError::Validation(_)
            ),
            "invalid disclosure item {bad_item} must return Validation"
        );
    }
}

#[test]
fn sd_card_fit_bytes_excludes_picture_ad_and_unknown_items() {
    let sk = SigningKey::from_bytes(&[29u8; 32]);
    let name_raw = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&(
            URL_SAFE_NO_PAD.encode([0x21u8; 16]),
            1u8,
            json!({ "k": "name", "v": { "first_name": "Clara" } }),
        ))
        .unwrap(),
    );
    let webp_96x96: [u8; 30] = [
        b'R', b'I', b'F', b'F', 22, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b' ', 10, 0,
        0, 0, 0x00, 0x00, 0x00, 0x9d, 0x01, 0x2a, 96, 0, 96, 0,
    ];
    let pic_raw = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&(
            URL_SAFE_NO_PAD.encode([0x22u8; 16]),
            1u8,
            json!({
                "k": "picture",
                "v": format!("data:image/webp;base64,{}", STANDARD.encode(webp_96x96))
            }),
        ))
        .unwrap(),
    );
    let ad = Ad {
        id: "0123456789abcdef".to_string(),
        kind: AdKind::Offer,
        category: Default::default(),
        title: "Fresh Honey".to_string(),
        text: None,
        pricing: None,
        published_at: 1_795_000_000,
        renewed_at: None,
        expires_at: 1_798_000_000,
        allow_inquiries: false,
        is_remote: false,
        image_token: None,
        event_at: None,
        event_all_day: false,
    };
    let ad_raw = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&(
            URL_SAFE_NO_PAD.encode([0x23u8; 16]),
            1u8,
            json!({ "k": "ad", "v": ad }),
        ))
        .unwrap(),
    );
    let unknown_raw = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&(
            URL_SAFE_NO_PAD.encode([0x24u8; 16]),
            1u8,
            json!({ "k": "matrix_handle", "v": "@clara:example.org" }),
        ))
        .unwrap(),
    );

    let wire = build_signed_sd_card_from_raw_disclosures(
        &sk,
        json!({ "alg": SD_CARD_ALG, "typ": SD_CARD_TYP }),
        &[
            name_raw.clone(),
            pic_raw.clone(),
            ad_raw.clone(),
            unknown_raw.clone(),
        ],
        1,
    );
    let card = verify_sd_card(&wire).unwrap();
    let fit = render_wire(&card, 1, WireFilter::FitBytes(10_000)).unwrap();
    assert!(fit.contains(&name_raw));
    assert!(!fit.contains(&pic_raw));
    assert!(!fit.contains(&ad_raw));
    assert!(!fit.contains(&unknown_raw));
}

#[test]
fn golden_ad_category_wire_format_and_strict_deserialization() {
    use humoco_market::{sign_sd_card, verify_sd_card, AdCategory, CardItem, CardPayloadInput};

    let other_ad = Ad {
        id: "0123456789abcdef".to_string(),
        kind: AdKind::Offer,
        category: AdCategory::Other,
        title: "Honey".to_string(),
        text: None,
        pricing: None,
        published_at: 1_795_000_000,
        renewed_at: None,
        expires_at: 1_798_000_000,
        allow_inquiries: false,
        is_remote: false,
        image_token: None,
        event_at: None,
        event_all_day: false,
    };
    let other_json = serde_json::to_value(&other_ad).unwrap();
    assert!(
        other_json.get("category").is_none(),
        "AdCategory::Other must be omitted on the wire to save bytes"
    );

    let crafts_ad = Ad {
        category: AdCategory::Crafts,
        ..other_ad.clone()
    };
    let crafts_json = serde_json::to_value(&crafts_ad).unwrap();
    assert_eq!(crafts_json["category"], json!("crafts"));

    // Signing and verifying through SdCard must preserve the non-default category
    let sk = SigningKey::from_bytes(&[0x55; 32]);
    let did = create_user_id(&sk.verifying_key(), None).unwrap();
    let card = sign_sd_card(
        CardPayloadInput {
            did,
            v: 1,
            valid_until: 1_800_000_000,
            max_hops: 2,
            ad_count: 1,
            allow_inquiries: true,
            drops: vec![],
            cosigner_veto_pub: None,
        },
        vec![(CardItem::Ad(crafts_ad.clone()), 2)],
        &sk,
    )
    .unwrap();
    let wire = render_wire(&card, 1, humoco_market::WireFilter::Full).unwrap();
    let verified = verify_sd_card(&wire).unwrap();
    let items = decoded_items(&verified);
    let parsed_ad = items
        .into_iter()
        .find_map(|(item, _)| match item {
            CardItem::Ad(ad) => Some(ad),
            _ => None,
        })
        .expect("decoded ad present");
    assert_eq!(parsed_ad.category, AdCategory::Crafts);

    // Unknown category strings must fail strict deserialization
    let mut bad_json = crafts_json;
    bad_json["category"] = json!("unknown_category_xyz");
    let err = serde_json::from_value::<Ad>(bad_json).unwrap_err();
    assert!(err.to_string().contains("unknown variant"));
}
