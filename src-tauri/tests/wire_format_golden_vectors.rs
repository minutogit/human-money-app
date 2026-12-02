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
    "cc258979d28d1bca599faae63dea6972d8479c68803919dced1a41e5e31fef87";

const FROZEN_LOCK_RECEIPT_V1_JSON: &str = r#"{"kind":"first_write","lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","bucket":"1111111111111111111111111111111111111111111111111111111111111111","slot":"2222222222222222222222222222222222222222222222222222222222222222","child_lock":"3333333333333333333333333333333333333333333333333333333333333333","entry_hash":"4444444444444444444444444444444444444444444444444444444444444444","retain_until_quarter":8111,"manifest_revision":1,"write_seq":42,"bucket_head":"5555555555555555555555555555555555555555555555555555555555555555","recipient_nonce":"6666666666666666666666666666666666666666666666666666666666666666","sig":"a632625c6493dcce97965b1e98cfd2169d689d27130d86411500e8d27582aa7330fd23f9c513901184a76f8f8b4ef6e0839d360c553d7c99be05655a12c6410a"}"#;

const FROZEN_ANCHOR_ID_V1_HEX: &str =
    "b7bfc0dc9decfac9e0652915129c23d895152042acd664ef7a4d98dea7759b64";

const FROZEN_ANCHOR_MANIFEST_V1_JSON: &str = r#"{"revision":1,"threshold":2,"servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a","lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","nominated_by":"creator","locator_issued_at":1760000000,"locator_sig":"b66596bb58ada9d26cb4388e2cf873daca8769e59dfc8de35b20aab7a9277f3cf8458bf36234e1731bba31ee35c52708a3fe21f96c0ab293794b3eabd12fd809"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"0b513ad9b4924015ca0902ed079044d3ac5dbec2306f06948c10da8eb6e39f2d","lock_pub":"511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"e5e9e603fca6458dbab0a9195aab1a32fc87c8a5d8c2dabea5f7f268fffb64fcd9380959a240f776129d21fabbd2c05ea8d8342a017e9e5c2eebc174dfccd701"},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"91a28a0b74381593a4d9469579208926afc8ad82c8839b7644359b9eba9a4b3a","lock_pub":"31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"a8b034b4c0e023d2c7961eecb280ed1fcdb9a778705e8edb677792d28ffe2669dddc10856b795d3cdb061831bb5ea3fcbb9ee5ba506e0c514c0f10b346486002"}],"successors":[{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"d9bf2148748a85c89da5aad8ee0b0fc2d105fd39d41a4c796536354f0ae2900c","lock_pub":"31f3322d4923d36c41c109bdb0099193187bed99942096e4926a24c77efd0d2f","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"0be4a815f7dcd0b32be8034eeb90996fcfac5672198587c1abfee88fd397b500dc2f0194a8be4f3c2094e69e5993d281510a9ac6dedae9fb87d4b40ed6a4f601"}],"authority":{"creator_mig_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","cosigner_mig_pubs":["511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a"]},"migration_chain":[],"issued_at_ms":1760000000000,"retain_until_quarter":8143}"#;

const FROZEN_MIGRATION_CERT_V1_DIGEST_HEX: &str =
    "0f6f3af519acf2abca646588266202b290c3d44e9f5178f32fb7c8d830d07207";

const FROZEN_MIGRATION_CERT_V1_JSON: &str = r#"{"anchor_id":"b7bfc0dc9decfac9e0652915129c23d895152042acd664ef7a4d98dea7759b64","genesis_manifest":{"revision":1,"threshold":2,"servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a","lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","nominated_by":"creator","locator_issued_at":1760000000,"locator_sig":"b66596bb58ada9d26cb4388e2cf873daca8769e59dfc8de35b20aab7a9277f3cf8458bf36234e1731bba31ee35c52708a3fe21f96c0ab293794b3eabd12fd809"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"0b513ad9b4924015ca0902ed079044d3ac5dbec2306f06948c10da8eb6e39f2d","lock_pub":"511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"e5e9e603fca6458dbab0a9195aab1a32fc87c8a5d8c2dabea5f7f268fffb64fcd9380959a240f776129d21fabbd2c05ea8d8342a017e9e5c2eebc174dfccd701"},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"91a28a0b74381593a4d9469579208926afc8ad82c8839b7644359b9eba9a4b3a","lock_pub":"31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"a8b034b4c0e023d2c7961eecb280ed1fcdb9a778705e8edb677792d28ffe2669dddc10856b795d3cdb061831bb5ea3fcbb9ee5ba506e0c514c0f10b346486002"}],"successors":[{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"d9bf2148748a85c89da5aad8ee0b0fc2d105fd39d41a4c796536354f0ae2900c","lock_pub":"31f3322d4923d36c41c109bdb0099193187bed99942096e4926a24c77efd0d2f","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"0be4a815f7dcd0b32be8034eeb90996fcfac5672198587c1abfee88fd397b500dc2f0194a8be4f3c2094e69e5993d281510a9ac6dedae9fb87d4b40ed6a4f601"}],"authority":{"creator_mig_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","cosigner_mig_pubs":["511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a"]},"migration_chain":[],"issued_at_ms":1760000000000,"retain_until_quarter":8143},"proposal":{"anchor_id":"b7bfc0dc9decfac9e0652915129c23d895152042acd664ef7a4d98dea7759b64","from_rev":1,"to_rev":2,"new_threshold":2,"new_servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a","lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","nominated_by":"creator","locator_issued_at":1760000000,"locator_sig":"b66596bb58ada9d26cb4388e2cf873daca8769e59dfc8de35b20aab7a9277f3cf8458bf36234e1731bba31ee35c52708a3fe21f96c0ab293794b3eabd12fd809"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"0b513ad9b4924015ca0902ed079044d3ac5dbec2306f06948c10da8eb6e39f2d","lock_pub":"511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"e5e9e603fca6458dbab0a9195aab1a32fc87c8a5d8c2dabea5f7f268fffb64fcd9380959a240f776129d21fabbd2c05ea8d8342a017e9e5c2eebc174dfccd701"},{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"d9bf2148748a85c89da5aad8ee0b0fc2d105fd39d41a4c796536354f0ae2900c","lock_pub":"31f3322d4923d36c41c109bdb0099193187bed99942096e4926a24c77efd0d2f","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"0be4a815f7dcd0b32be8034eeb90996fcfac5672198587c1abfee88fd397b500dc2f0194a8be4f3c2094e69e5993d281510a9ac6dedae9fb87d4b40ed6a4f601"}],"new_successors":[],"retain_until_quarter":8143,"proposed_at":1760200000,"initiator":{"kind":"holder_standby"},"proposer_sig":null,"cosigner_cosigs":[]},"imported_state_hash":"ce15f71424107d34b25b426e156511eec4dfc23ff4faf6e37951d464bfa09c63","import_acks":[{"anchor_id":"b7bfc0dc9decfac9e0652915129c23d895152042acd664ef7a4d98dea7759b64","proposal_hash":"ee46161079d064c946f3d4049065368d7bb8b28bb6db09ab23c713efc9d65293","to_rev":2,"imported_state_hash":"ce15f71424107d34b25b426e156511eec4dfc23ff4faf6e37951d464bfa09c63","retain_until_quarter":8143,"lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","acked_at":1760460000,"sig":"855df667434456b98b5c6c2925c137dd5de869d44a83a71217b4645366d5772640de818204454cc8dad5cb6649700df9a6faff7a396982fd1c7326c2aeaf050c"},{"anchor_id":"b7bfc0dc9decfac9e0652915129c23d895152042acd664ef7a4d98dea7759b64","proposal_hash":"ee46161079d064c946f3d4049065368d7bb8b28bb6db09ab23c713efc9d65293","to_rev":2,"imported_state_hash":"ce15f71424107d34b25b426e156511eec4dfc23ff4faf6e37951d464bfa09c63","retain_until_quarter":8143,"lock_pub":"511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a","acked_at":1760460000,"sig":"75d8d9fd8e9500a83c8389735947f67b54feb861f227ae4d896b5c570e5e9b8c38549c9e59158bf7d3bd5405cf51c051452adbb54ca415ea11d957abb6a16f0e"},{"anchor_id":"b7bfc0dc9decfac9e0652915129c23d895152042acd664ef7a4d98dea7759b64","proposal_hash":"ee46161079d064c946f3d4049065368d7bb8b28bb6db09ab23c713efc9d65293","to_rev":2,"imported_state_hash":"ce15f71424107d34b25b426e156511eec4dfc23ff4faf6e37951d464bfa09c63","retain_until_quarter":8143,"lock_pub":"31f3322d4923d36c41c109bdb0099193187bed99942096e4926a24c77efd0d2f","acked_at":1760460000,"sig":"bce61271ca69a19539bfc5f36b4dcc3c4cc157ee22394deb4c6f0bf40a3cd08c5e17ecf02d8ddac0740729b32e6eaecd5593ba10fd34837c412ebcbcb33df904"}],"commit_sigs":[{"lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","committed_at":1760460100,"sig":"4aa75a87f2dfe57cdcaddb8a73710b117a2fb376652a082d714880b134889fb947886ad7cd5732f34579ea745f6d953e7cda71f6c0028699e61cddecfa25910c"},{"lock_pub":"511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a","committed_at":1760460100,"sig":"94316756378eac0ea138db3b1b0bd7bcceb24b658e5d095e428430d3d838baaaf002524a110f467eaa0779ff773486167b549a68d4ab56eb8fd2f5672e252f06"}]}"#;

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
        manifest_revision: 1,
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
    let wot_receipt: WotLockReceipt = serde_json::from_str(&json)
        .expect("WotLockReceipt must parse humoco-proto LockReceipt JSON");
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
    delegation.verify().expect(
        "WotLockDelegation must verify signature built from humoco-market canonical string",
    );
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
    rev1.validate()
        .expect("frozen AnchorManifest must validate");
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
        (FrontendError::from(sync_err), "SyncProtocol", "2", "1"),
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
