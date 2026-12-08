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
    "3fb797d93f60b8b62bf7591fe970e68907139a8c09e15e99ecc2c468521252f5";

const FROZEN_ANCHOR_MANIFEST_V1_JSON: &str = r#"{"revision":1,"threshold":2,"servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a","lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","nominated_by":"creator","locator_issued_at":1760000000,"locator_sig":"9f9103e00c8b690031cb08fd7e8bd079d9f84fc2a9a7e91abad8fb8c45dbd9d4b9530365c5a6a191b4fc917301a247fdc7a99eaf08c6c7c6f742c31b43666d00"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"53470962558a6e0839022ae65c6b2723b32772e5c0c5f4776cb8e6a3e10ba2f3","lock_pub":"31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"bf43d02a0ebd0b4b85a620bc37d8dc2f8ba948a2a93d100b09d2067cb1472231869c1a53c3be4effc7ca095977a230605bbd8ebec2f280c1ecd9e8ba542e8a0c"},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"64c30815ff26d5c4aff8e11274a38ed6dd0553049da4c10372a9575b7a776909","lock_pub":"31f3322d4923d36c41c109bdb0099193187bed99942096e4926a24c77efd0d2f","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"4973031997a6ee17237f6830ce0cd5c2fd6daa04a770286f45c54e48b7f002a6e5861ee8ae4463434cf73ccce076888621724651d24dc1e5fba651ffb39d0607"}],"authority":{"creator_mig_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","cosigner_mig_pubs":["31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc"]},"migration_chain":[],"issued_at_ms":1760000000000,"retain_until_quarter":8143}"#;

const FROZEN_MIGRATION_CERT_V1_DIGEST_HEX: &str =
    "c93528086586b12deb76400b923de4d226153f5af9e79f486381063d44a01bdf";

const FROZEN_MIGRATION_CERT_V1_JSON: &str = r#"{"anchor_id":"3fb797d93f60b8b62bf7591fe970e68907139a8c09e15e99ecc2c468521252f5","genesis_manifest":{"revision":1,"threshold":2,"servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"511c34a1a2cb521df16bb246b8de8e7997ce235c7e76b22a3d7503a24819dd8a","lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","nominated_by":"creator","locator_issued_at":1760000000,"locator_sig":"9f9103e00c8b690031cb08fd7e8bd079d9f84fc2a9a7e91abad8fb8c45dbd9d4b9530365c5a6a191b4fc917301a247fdc7a99eaf08c6c7c6f742c31b43666d00"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"53470962558a6e0839022ae65c6b2723b32772e5c0c5f4776cb8e6a3e10ba2f3","lock_pub":"31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"bf43d02a0ebd0b4b85a620bc37d8dc2f8ba948a2a93d100b09d2067cb1472231869c1a53c3be4effc7ca095977a230605bbd8ebec2f280c1ecd9e8ba542e8a0c"},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"64c30815ff26d5c4aff8e11274a38ed6dd0553049da4c10372a9575b7a776909","lock_pub":"31f3322d4923d36c41c109bdb0099193187bed99942096e4926a24c77efd0d2f","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"4973031997a6ee17237f6830ce0cd5c2fd6daa04a770286f45c54e48b7f002a6e5861ee8ae4463434cf73ccce076888621724651d24dc1e5fba651ffb39d0607"}],"authority":{"creator_mig_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","cosigner_mig_pubs":["31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc"]},"migration_chain":[],"issued_at_ms":1760000000000,"retain_until_quarter":8143},"proposal":{"anchor_id":"3fb797d93f60b8b62bf7591fe970e68907139a8c09e15e99ecc2c468521252f5","from_rev":1,"to_rev":2,"new_threshold":2,"new_servers":[{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"b4088cd3b8962e64a8ac3716fb86fc7e7ae1d025f1eb562155ab663611b2cc28","lock_pub":"1e2a137c7fe2279f9d7f0644030a0e9c0b45f781dce71ae4519c0f4384031654","nominated_by":"creator","locator_issued_at":1760000000,"locator_sig":"4851dc7054497f2801b7d46010eeedb62b71ab108d1330cc4e2e4f7868211e5a49d4b5d1b9f99cf78bf0e0c62ee01ec64ed05d7f7e2046ce061977cdc9438807"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"53470962558a6e0839022ae65c6b2723b32772e5c0c5f4776cb8e6a3e10ba2f3","lock_pub":"31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"bf43d02a0ebd0b4b85a620bc37d8dc2f8ba948a2a93d100b09d2067cb1472231869c1a53c3be4effc7ca095977a230605bbd8ebec2f280c1ecd9e8ba542e8a0c"},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"64c30815ff26d5c4aff8e11274a38ed6dd0553049da4c10372a9575b7a776909","lock_pub":"31f3322d4923d36c41c109bdb0099193187bed99942096e4926a24c77efd0d2f","nominated_by":{"cosigner":0},"locator_issued_at":1760000000,"locator_sig":"4973031997a6ee17237f6830ce0cd5c2fd6daa04a770286f45c54e48b7f002a6e5861ee8ae4463434cf73ccce076888621724651d24dc1e5fba651ffb39d0607"}],"retain_until_quarter":8143,"proposed_at":1760200000,"initiator":{"kind":"creator"},"proposer_sig":"6feeb55f79766204be4425373deaa6c23a6efbc28a4027f9bc2b835cb47d502e06750bdf3b76f0840e2c7090a1443e8d5b7979d5ea586ceca25be9820d0c0203","cosigner_cosigs":[]},"imported_state_hash":"9ae880d1082d495623d67e047b22151f032707708f08b6d5a548193c9a506bf0","import_acks":[{"anchor_id":"3fb797d93f60b8b62bf7591fe970e68907139a8c09e15e99ecc2c468521252f5","proposal_hash":"eeb7e63cb296c2ce7084c809872a7d1a084485d71fab63b54f6b847976226162","to_rev":2,"imported_state_hash":"9ae880d1082d495623d67e047b22151f032707708f08b6d5a548193c9a506bf0","retain_until_quarter":8143,"lock_pub":"1e2a137c7fe2279f9d7f0644030a0e9c0b45f781dce71ae4519c0f4384031654","acked_at":1760460000,"sig":"3c72f2887446159fb52aa95df6f09f3233d2f579fe3df1924bc8147dd4ccdb8fdd07b5fcbbc2632dfb1e5df38e98bce510ea90044b6c39346df26be4869cd90a"},{"anchor_id":"3fb797d93f60b8b62bf7591fe970e68907139a8c09e15e99ecc2c468521252f5","proposal_hash":"eeb7e63cb296c2ce7084c809872a7d1a084485d71fab63b54f6b847976226162","to_rev":2,"imported_state_hash":"9ae880d1082d495623d67e047b22151f032707708f08b6d5a548193c9a506bf0","retain_until_quarter":8143,"lock_pub":"31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc","acked_at":1760460000,"sig":"56bc2e8f10329b1fc86f7160eee40a78710afbf391e8c2dd4b28288db6dafdf4f74a57daa74be10d6f9e85aab0e6a6ebd69fd350b3d14c5c644d2aceb156ee04"},{"anchor_id":"3fb797d93f60b8b62bf7591fe970e68907139a8c09e15e99ecc2c468521252f5","proposal_hash":"eeb7e63cb296c2ce7084c809872a7d1a084485d71fab63b54f6b847976226162","to_rev":2,"imported_state_hash":"9ae880d1082d495623d67e047b22151f032707708f08b6d5a548193c9a506bf0","retain_until_quarter":8143,"lock_pub":"31f3322d4923d36c41c109bdb0099193187bed99942096e4926a24c77efd0d2f","acked_at":1760460000,"sig":"bc10b5ca9b3030aa27899056da2f6226a97a2310b407fcd1378eaea23e049dce7c1f6c33c1e2657e1ab0a71a364a23b721a3c5695ffc98d0a7ffbe06f53bc907"}],"commit_sigs":[{"lock_pub":"d54207da194977dcf46adbfec2bc2e75b52d5a8a42184fedfdc00024f0e3e8da","committed_at":1760460100,"sig":"1bb2edc7cbc3a525aa5655252a5d258b4b69a2a11331d52a8b14084bfbc35c460b89c4fb769c411d978373a5ca9f8ca1cccbc189a6cae4a6beb209c64ac9e40e"},{"lock_pub":"31debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498bc","committed_at":1760460100,"sig":"c2ab4aab3dcf52d622534394363d775ecad824a32a30483e5a99a88655be60c6c1a78296fc5a3e4bc1282f5ca34e89748599c8daedfde4aa7ff1b9d48138540f"}]}"#;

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
