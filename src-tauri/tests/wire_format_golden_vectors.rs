use ed25519_dalek::{Signer, SigningKey};
use human_money_app_lib::models::error::FrontendError;
use human_money_app_lib::sync_client::{validate_sync_protocol_version, SyncClientError};
use human_money_core::app_service::AppFacadeError;
use human_money_core::humoco_proto::{
    causal::{LockEntry, LOCK_ENTRY_MAGIC, LOCK_ENTRY_VERSION},
    types::{LockReceipt, LockReceiptKind},
    AnchorManifest, MigrationCert,
};
use humoco_market::format_lock_delegate_signature_message;
use humoco_market::MarketError;
use humoco_wot::{WotError, WotLockDelegation, WotLockReceipt};

const FROZEN_LOCK_ENTRY_V1_HEX: &str = "484d4c4b01000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000777777777777777777777777777777777777777777777777777777777777777788888888888888888888888888888888888888888888888888888888888888889999999999999999999999999999999999999999999999999999999999999999000000000000000000000000000000000000000000000000000000000000000000aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa01bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc40e2010000000000";

const FROZEN_LOCK_RECEIPT_V1_DIGEST_HEX: &str =
    "fbc0d0410e5b8423bf894bc6e81db8aff31ebc3387b1303482ad69741adc8e3d";

const FROZEN_LOCK_RECEIPT_V1_JSON: &str = r#"{"kind":"first_write","lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","bucket":"1111111111111111111111111111111111111111111111111111111111111111","slot":"2222222222222222222222222222222222222222222222222222222222222222","child_lock":"3333333333333333333333333333333333333333333333333333333333333333","entry_hash":"4444444444444444444444444444444444444444444444444444444444444444","retain_until_quarter":8111,"write_seq":42,"bucket_head":"5555555555555555555555555555555555555555555555555555555555555555","recipient_nonce":"6666666666666666666666666666666666666666666666666666666666666666","sig":"7deade070e9aa65770f6073bdda1d99869b78c11d5268aeb5f2859e5a64be95f9c9022fe60a65a5832d62d7cff7661f94e592b17ebd74f97960d1ec7a4591503"}"#;

const FROZEN_ANCHOR_ID_V1_HEX: &str =
    "b6f96ddc4bbc2a0ca9a9d7c9de9edd6dddfd6fe1ec8acade76f98117424512f2";

const FROZEN_ANCHOR_MANIFEST_V1_JSON: &str = r#"{"revision":1,"threshold":2,"servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c","lock_pub":"66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a","nominated_by":"creator","locator_issued_at":1760000000000,"locator_sig":"65766313a367787d977f9b4b90205ad0e8157295c756c929ee7348d4b640edabebda245be43c67fd39be9785ccdd7ef11de8097d7b938e49a685290a17298901"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394","lock_pub":"0b513ad9b4924015ca0902ed079044d3ac5dbec2306f06948c10da8eb6e39f2d","nominated_by":{"guarantor":0},"locator_issued_at":1760000000000,"locator_sig":"e9bcf2c39e2b21b078013bd128fb6126bb81ef0969858d22994c7d34b3cb3e39435e42b24adfc9b81afe38b784ebd8be01d2a47f7fb42ff247ff09d759d77109"},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1","lock_pub":"91a28a0b74381593a4d9469579208926afc8ad82c8839b7644359b9eba9a4b3a","nominated_by":{"guarantor":0},"locator_issued_at":1760000000000,"locator_sig":"21f218744b6fde34926eb7d19d21f835a31661aa0e7f9b41ec50aeafaa70b5e11a232bcd8ba808461227cf1436ecfe39344fe9182020155eb4a9c7bb6cc41c08"}],"successors":[{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"6e7a1cdd29b0b78fd13af4c5598feff4ef2a97166e3ca6f2e4fbfccd80505bf1","lock_pub":"d9bf2148748a85c89da5aad8ee0b0fc2d105fd39d41a4c796536354f0ae2900c","nominated_by":{"guarantor":0},"locator_issued_at":1760000000000,"locator_sig":"8db350f6d83eda7ef77ae83d2a744ff142aac885542bfe220cae88eae616fca0e7098831f64d80abd21237029e76926089ec8fed633b81f08b61f966b56ee308"}],"authority":{"creator_mig_pub":"43046bfe4092b3e94994eada15dcc20d8aaa07b658fd3954eb8e0efb8bdca5de","guarantor_mig_pubs":["4ed32f63bf35f0eeefcb25f28a2e1fbdc873ae2835671b0c9460f5f12e4556a8"]},"migration_chain":[],"issued_at_ms":1760000000000,"retain_until_quarter":8143}"#;

const FROZEN_MIGRATION_CERT_V1_DIGEST_HEX: &str =
    "5737baba28e918073c144af105564eb1586c2c7f1e4c65df3139ac5f50f98400";

const FROZEN_MIGRATION_CERT_V1_JSON: &str = r#"{"anchor_id":"b6f96ddc4bbc2a0ca9a9d7c9de9edd6dddfd6fe1ec8acade76f98117424512f2","genesis_manifest":{"revision":1,"threshold":2,"servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c","lock_pub":"66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a","nominated_by":"creator","locator_issued_at":1760000000000,"locator_sig":"65766313a367787d977f9b4b90205ad0e8157295c756c929ee7348d4b640edabebda245be43c67fd39be9785ccdd7ef11de8097d7b938e49a685290a17298901"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394","lock_pub":"0b513ad9b4924015ca0902ed079044d3ac5dbec2306f06948c10da8eb6e39f2d","nominated_by":{"guarantor":0},"locator_issued_at":1760000000000,"locator_sig":"e9bcf2c39e2b21b078013bd128fb6126bb81ef0969858d22994c7d34b3cb3e39435e42b24adfc9b81afe38b784ebd8be01d2a47f7fb42ff247ff09d759d77109"},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1","lock_pub":"91a28a0b74381593a4d9469579208926afc8ad82c8839b7644359b9eba9a4b3a","nominated_by":{"guarantor":0},"locator_issued_at":1760000000000,"locator_sig":"21f218744b6fde34926eb7d19d21f835a31661aa0e7f9b41ec50aeafaa70b5e11a232bcd8ba808461227cf1436ecfe39344fe9182020155eb4a9c7bb6cc41c08"}],"successors":[{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"6e7a1cdd29b0b78fd13af4c5598feff4ef2a97166e3ca6f2e4fbfccd80505bf1","lock_pub":"d9bf2148748a85c89da5aad8ee0b0fc2d105fd39d41a4c796536354f0ae2900c","nominated_by":{"guarantor":0},"locator_issued_at":1760000000000,"locator_sig":"8db350f6d83eda7ef77ae83d2a744ff142aac885542bfe220cae88eae616fca0e7098831f64d80abd21237029e76926089ec8fed633b81f08b61f966b56ee308"}],"authority":{"creator_mig_pub":"43046bfe4092b3e94994eada15dcc20d8aaa07b658fd3954eb8e0efb8bdca5de","guarantor_mig_pubs":["4ed32f63bf35f0eeefcb25f28a2e1fbdc873ae2835671b0c9460f5f12e4556a8"]},"migration_chain":[],"issued_at_ms":1760000000000,"retain_until_quarter":8143},"proposal":{"anchor_id":"b6f96ddc4bbc2a0ca9a9d7c9de9edd6dddfd6fe1ec8acade76f98117424512f2","from_rev":1,"to_rev":2,"new_threshold":2,"new_servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c","lock_pub":"66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a","nominated_by":"creator","locator_issued_at":1760000000000,"locator_sig":"65766313a367787d977f9b4b90205ad0e8157295c756c929ee7348d4b640edabebda245be43c67fd39be9785ccdd7ef11de8097d7b938e49a685290a17298901"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394","lock_pub":"0b513ad9b4924015ca0902ed079044d3ac5dbec2306f06948c10da8eb6e39f2d","nominated_by":{"guarantor":0},"locator_issued_at":1760000000000,"locator_sig":"e9bcf2c39e2b21b078013bd128fb6126bb81ef0969858d22994c7d34b3cb3e39435e42b24adfc9b81afe38b784ebd8be01d2a47f7fb42ff247ff09d759d77109"},{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"6e7a1cdd29b0b78fd13af4c5598feff4ef2a97166e3ca6f2e4fbfccd80505bf1","lock_pub":"d9bf2148748a85c89da5aad8ee0b0fc2d105fd39d41a4c796536354f0ae2900c","nominated_by":{"guarantor":0},"locator_issued_at":1760000000000,"locator_sig":"8db350f6d83eda7ef77ae83d2a744ff142aac885542bfe220cae88eae616fca0e7098831f64d80abd21237029e76926089ec8fed633b81f08b61f966b56ee308"}],"new_successors":[],"retain_until_quarter":8143,"proposed_at":1760200000,"initiator":{"kind":"holder_standby"},"proposer_sig":null,"guarantor_cosigs":[]},"imported_state_hash":"1212121212121212121212121212121212121212121212121212121212121212","import_acks":[{"anchor_id":"b6f96ddc4bbc2a0ca9a9d7c9de9edd6dddfd6fe1ec8acade76f98117424512f2","proposal_hash":"826420d847a55c000ff447eb43a10cd3f7c2e87eb1a1303293fd528586a4b429","to_rev":2,"imported_state_hash":"1212121212121212121212121212121212121212121212121212121212121212","retain_until_quarter":8143,"lock_pub":"66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a","acked_at":1760460000,"sig":"c6ea5e81591557cfa322a7800ab72bc4e59e082803c8bd35a3058903d2f06f1f5ba31aa2ac5ec99056e2bad05eda177882691c8bae6b7cc7ebe65d960c920604"},{"anchor_id":"b6f96ddc4bbc2a0ca9a9d7c9de9edd6dddfd6fe1ec8acade76f98117424512f2","proposal_hash":"826420d847a55c000ff447eb43a10cd3f7c2e87eb1a1303293fd528586a4b429","to_rev":2,"imported_state_hash":"1212121212121212121212121212121212121212121212121212121212121212","retain_until_quarter":8143,"lock_pub":"0b513ad9b4924015ca0902ed079044d3ac5dbec2306f06948c10da8eb6e39f2d","acked_at":1760460000,"sig":"3e25b1174853a9652b781bcb7e1a6e20900343a342332bdd3c6a21ed692d8e2c98a0fb3f1848a24f9348dc2935fb443b99b0196bf90713c1b2f16df66f1d150d"},{"anchor_id":"b6f96ddc4bbc2a0ca9a9d7c9de9edd6dddfd6fe1ec8acade76f98117424512f2","proposal_hash":"826420d847a55c000ff447eb43a10cd3f7c2e87eb1a1303293fd528586a4b429","to_rev":2,"imported_state_hash":"1212121212121212121212121212121212121212121212121212121212121212","retain_until_quarter":8143,"lock_pub":"d9bf2148748a85c89da5aad8ee0b0fc2d105fd39d41a4c796536354f0ae2900c","acked_at":1760460000,"sig":"9d4ffd38ea57de2247f5d183e2dc111c3760ed753b68846fba15da908aa2b47c9d96b199a4b1f46efe75ab945d2c113246fef6287de67a86a84782c3859e3f04"}],"commit_sigs":[{"lock_pub":"66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a","committed_at":1760460100,"sig":"e644e68d355955edeb0d0409cfcbcc87e7c5726cd4e79354f537675de3002feddb0fd8ca907ab44bdb8008f8ac505cafbb992d60515f696706c6d6d5e7a42305"},{"lock_pub":"0b513ad9b4924015ca0902ed079044d3ac5dbec2306f06948c10da8eb6e39f2d","committed_at":1760460100,"sig":"6104f1ac2d1093a60d8c78a052e89f38db84fd52901d249909e740d420b09c05f9fb0e0d19871a02945b087891d8c154fe67480f7bc1a5f3ad308a466439f603"}]}"#;

#[test]
fn cross_crate_kat_proto_lock_receipt_matches_wot_verifier_and_delegation() {
    let lock_sk = SigningKey::from_bytes(&[21u8; 32]);
    let admin_sk = SigningKey::from_bytes(&[22u8; 32]);
    let lock_pub: [u8; 32] = lock_sk.verifying_key().to_bytes();
    let admin_pub: [u8; 32] = admin_sk.verifying_key().to_bytes();

    // 1. Construct humoco-proto LockReceipt and sign its canonical digest.
    let mut proto_receipt = LockReceipt {
        kind: LockReceiptKind::FirstWrite,
        lock_pub,
        bucket: [0x11u8; 32],
        slot: [0x22u8; 32],
        child_lock: [0x33u8; 32],
        entry_hash: [0x44u8; 32],
        retain_until_quarter: 2027 * 4 + 3,
        write_seq: 42,
        bucket_head: [0x55u8; 32],
        recipient_nonce: [0x66u8; 32],
        sig: [0u8; 64],
    };
    let digest = proto_receipt.digest();
    proto_receipt.sig = lock_sk.sign(&digest).to_bytes();
    assert!(proto_receipt.verify_signature());

    // 2. Deserialize exact JSON across crates into humoco_wot::WotLockReceipt and verify.
    let json = serde_json::to_string(&proto_receipt).unwrap();
    let wot_receipt: WotLockReceipt =
        serde_json::from_str(&json).expect("WotLockReceipt must parse humoco-proto LockReceipt JSON");
    assert_eq!(wot_receipt.digest(), digest);
    wot_receipt
        .verify_signature()
        .expect("WotLockReceipt must verify signature generated for humoco-proto LockReceipt");

    // 3. Cross-check HUMOCO-LOCK-DELEGATE-V1 canonical signing message between market & wot.
    let issued_at = 1_795_000_000u64;
    let write_url = "https://sync.example.org/sync.php";
    let read_url = "https://sync.example.org/d";
    let market_msg = format_lock_delegate_signature_message(
        &hex::encode(admin_pub),
        &hex::encode(lock_pub),
        write_url,
        read_url,
        issued_at,
    );
    let sig = admin_sk.sign(market_msg.as_bytes()).to_bytes();
    let delegation = WotLockDelegation {
        admin_pub,
        lock_pub,
        write_url: write_url.to_string(),
        read_url: read_url.to_string(),
        issued_at,
        sig,
    };
    assert_eq!(delegation.canonical_message(), market_msg);
    delegation
        .verify()
        .expect("WotLockDelegation must verify signature built from humoco-market canonical string");
}

#[test]
fn frozen_l2_lock_entry_701b_roundtrip_and_v2_rejection() {
    let mut wire = hex::decode(FROZEN_LOCK_ENTRY_V1_HEX).expect("frozen hex must decode");
    assert_eq!(wire.len(), 701);
    assert_eq!(&wire[0..4], &LOCK_ENTRY_MAGIC);
    assert_eq!(wire[4], LOCK_ENTRY_VERSION);

    let decoded = LockEntry::from_wire_bytes(&wire).expect("frozen 701B LockEntry must decode");
    assert_eq!(decoded.pow_nonce, 123_456);
    assert_eq!(decoded.child_lock, [0x77u8; 32]);
    assert_eq!(
        hex::encode(decoded.to_wire_bytes().unwrap()),
        FROZEN_LOCK_ENTRY_V1_HEX
    );

    wire[4] = 2;
    assert_eq!(
        LockEntry::from_wire_bytes(&wire).unwrap_err(),
        "unsupported LockEntry version"
    );
}

#[test]
fn frozen_l2_receipt_anchor_manifest_and_migration_cert_vectors_verify() {
    // 1. Frozen LockReceipt verified across both humoco-proto and humoco-wot
    let proto_receipt: LockReceipt = serde_json::from_str(FROZEN_LOCK_RECEIPT_V1_JSON)
        .expect("frozen LockReceipt JSON must deserialize");
    assert_eq!(
        hex::encode(proto_receipt.digest()),
        FROZEN_LOCK_RECEIPT_V1_DIGEST_HEX
    );
    assert!(proto_receipt.verify_signature());

    let wot_receipt: WotLockReceipt = serde_json::from_str(FROZEN_LOCK_RECEIPT_V1_JSON)
        .expect("WotLockReceipt must deserialize frozen LockReceipt JSON");
    assert_eq!(
        hex::encode(wot_receipt.digest()),
        FROZEN_LOCK_RECEIPT_V1_DIGEST_HEX
    );
    wot_receipt
        .verify_signature()
        .expect("frozen WotLockReceipt signature must verify");

    // 2. Frozen AnchorManifest rev1 + anchor_id + revision==0 boundary rejection
    let rev1: AnchorManifest = serde_json::from_str(FROZEN_ANCHOR_MANIFEST_V1_JSON)
        .expect("frozen AnchorManifest JSON must deserialize");
    assert_eq!(rev1.revision, 1);
    rev1.validate().expect("frozen AnchorManifest must validate");
    let anchor_id = rev1.rev1_anchor_id().unwrap();
    assert_eq!(hex::encode(anchor_id), FROZEN_ANCHOR_ID_V1_HEX);

    let mut bad_rev = rev1.clone();
    bad_rev.revision = 0;
    assert_eq!(
        bad_rev.validate_local().unwrap_err(),
        "manifest revision must be >= 1"
    );

    // 3. Frozen MigrationCert (rev 1 -> 2) step verification
    let cert: MigrationCert = serde_json::from_str(FROZEN_MIGRATION_CERT_V1_JSON)
        .expect("frozen MigrationCert JSON must deserialize");
    assert_eq!(
        hex::encode(cert.digest().unwrap()),
        FROZEN_MIGRATION_CERT_V1_DIGEST_HEX
    );
    let (rev2, reduced) = cert
        .verify_step(&anchor_id, &rev1)
        .expect("frozen MigrationCert must verify step rev 1 -> 2");
    assert!(!reduced);
    assert_eq!(rev2.revision, 2);
    assert_eq!(rev2.effective_anchor_id().unwrap(), anchor_id);

    // Unused-field sanity: rev1 retains 3 servers
    assert_eq!(rev1.servers.len(), 3);

    // Tampered locator delegation signature must fail manifest validation.
    let mut tampered = rev1;
    tampered.servers[0].locator_sig[0] ^= 0xff;
    assert_eq!(
        tampered.validate().unwrap_err(),
        "invalid server locator_sig delegation signature"
    );
}

#[test]
fn sync_protocol_version_and_frontend_error_mapping() {
    assert_eq!(validate_sync_protocol_version(None), Ok(()));
    assert_eq!(validate_sync_protocol_version(Some(1)), Ok(()));
    assert!(matches!(
        validate_sync_protocol_version(Some(0)),
        Err(SyncClientError::InvalidPayload(_))
    ));
    let sync_err = validate_sync_protocol_version(Some(2)).unwrap_err();
    assert_eq!(
        sync_err,
        SyncClientError::UnsupportedFutureFormat {
            component: "SyncProtocol".to_string(),
            found: 2,
            max_supported: 1,
        }
    );

    let cases = vec![
        (
            FrontendError::from(sync_err),
            "SyncProtocol",
            "2",
            "1",
        ),
        (
            FrontendError::from(MarketError::UnsupportedFutureFormat {
                component: "SlotBlob".to_string(),
                found: 3,
                max_supported: 2,
            }),
            "SlotBlob",
            "3",
            "2",
        ),
        (
            FrontendError::from(WotError::UnsupportedFutureFormat {
                component: "WotSyncPackage".to_string(),
                found: 2,
                max_supported: 1,
            }),
            "WotSyncPackage",
            "2",
            "1",
        ),
        (
            FrontendError::from(AppFacadeError::UnsupportedFutureFormat {
                component: "voucher".to_string(),
                found: 2,
                max_supported: 1,
            }),
            "voucher",
            "2",
            "1",
        ),
    ];

    for (fe, comp, found, max_sup) in cases {
        assert_eq!(fe.code, "error.storage.unsupportedFutureFormat");
        assert_eq!(fe.details.get("component").map(String::as_str), Some(comp));
        assert_eq!(fe.details.get("found").map(String::as_str), Some(found));
        assert_eq!(
            fe.details.get("maxSupported").map(String::as_str),
            Some(max_sup)
        );
    }
}
