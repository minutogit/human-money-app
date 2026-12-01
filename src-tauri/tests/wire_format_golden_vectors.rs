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
    "6e87d934880ecca8b124a3ed81084992c154a263b76ec11f3f275a572a4f5efc";

const FROZEN_ANCHOR_MANIFEST_V1_JSON: &str = r#"{"revision":1,"threshold":2,"servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c","lock_pub":"d62f016a1efd1e4fdf793eb42cd84471e1ba9f0cf04d1287b5cc71f616287cb8","nominated_by":"creator"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394","lock_pub":"34b4d9043156cb6dcf0beb0a2949b7559c940d2bcb6dbe8c53a9b30278e3a746","nominated_by":{"guarantor":0}},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1","lock_pub":"12a41592c8b7c17d4059e7b29b61e8ff96c7415f2f803348f2f017e05b9ea1da","nominated_by":{"guarantor":0}}],"successors":[{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"6e7a1cdd29b0b78fd13af4c5598feff4ef2a97166e3ca6f2e4fbfccd80505bf1","lock_pub":"e34d3a01b6112e1429ead61668405f4ef4be4f8853abee5079d28ac6c13ffdd0","nominated_by":{"guarantor":0}}],"authority":{"creator_mig_pub":"ba3b611e2882c1b6aa4b2ae3ec78ea0736e3ad99238353450171507a4b9f15b5","guarantor_mig_pubs":["466627d52773c9d5cda6c8fd28ea31ec7b94e68aa8d42e2ad31a75dc8d24ed07"]},"migration_chain":[],"issued_at_ms":1760000000000,"retain_until_quarter":8143}"#;

const FROZEN_MIGRATION_CERT_V1_DIGEST_HEX: &str =
    "dde66f2f1b9eecf12a6c849758f7e35984ebcc0dfebc800c97cb1693c903e444";

const FROZEN_MIGRATION_CERT_V1_JSON: &str = r#"{"anchor_id":"6e87d934880ecca8b124a3ed81084992c154a263b76ec11f3f275a572a4f5efc","genesis_manifest":{"revision":1,"threshold":2,"servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c","lock_pub":"d62f016a1efd1e4fdf793eb42cd84471e1ba9f0cf04d1287b5cc71f616287cb8","nominated_by":"creator"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394","lock_pub":"34b4d9043156cb6dcf0beb0a2949b7559c940d2bcb6dbe8c53a9b30278e3a746","nominated_by":{"guarantor":0}},{"write_url":"https://s3.example.org/sync.php","read_url":"https://s3.example.org/d","admin_pub":"ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1","lock_pub":"12a41592c8b7c17d4059e7b29b61e8ff96c7415f2f803348f2f017e05b9ea1da","nominated_by":{"guarantor":0}}],"successors":[{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"6e7a1cdd29b0b78fd13af4c5598feff4ef2a97166e3ca6f2e4fbfccd80505bf1","lock_pub":"e34d3a01b6112e1429ead61668405f4ef4be4f8853abee5079d28ac6c13ffdd0","nominated_by":{"guarantor":0}}],"authority":{"creator_mig_pub":"ba3b611e2882c1b6aa4b2ae3ec78ea0736e3ad99238353450171507a4b9f15b5","guarantor_mig_pubs":["466627d52773c9d5cda6c8fd28ea31ec7b94e68aa8d42e2ad31a75dc8d24ed07"]},"migration_chain":[],"issued_at_ms":1760000000000,"retain_until_quarter":8143},"proposal":{"anchor_id":"6e87d934880ecca8b124a3ed81084992c154a263b76ec11f3f275a572a4f5efc","from_rev":1,"to_rev":2,"new_threshold":2,"new_servers":[{"write_url":"https://s1.example.org/sync.php","read_url":"https://s1.example.org/d","admin_pub":"8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c","lock_pub":"d62f016a1efd1e4fdf793eb42cd84471e1ba9f0cf04d1287b5cc71f616287cb8","nominated_by":"creator"},{"write_url":"https://s2.example.org/sync.php","read_url":"https://s2.example.org/d","admin_pub":"8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394","lock_pub":"34b4d9043156cb6dcf0beb0a2949b7559c940d2bcb6dbe8c53a9b30278e3a746","nominated_by":{"guarantor":0}},{"write_url":"https://s5.example.org/sync.php","read_url":"https://s5.example.org/d","admin_pub":"6e7a1cdd29b0b78fd13af4c5598feff4ef2a97166e3ca6f2e4fbfccd80505bf1","lock_pub":"e34d3a01b6112e1429ead61668405f4ef4be4f8853abee5079d28ac6c13ffdd0","nominated_by":{"guarantor":0}}],"new_successors":[],"retain_until_quarter":8143,"proposed_at":1760200000,"initiator":{"kind":"holder_standby"},"proposer_sig":null,"guarantor_cosigs":[]},"imported_state_hash":"1212121212121212121212121212121212121212121212121212121212121212","import_acks":[{"anchor_id":"6e87d934880ecca8b124a3ed81084992c154a263b76ec11f3f275a572a4f5efc","proposal_hash":"d2593739e6484a09c9f4e349e964c0daf98a121089ef24be16c344e86911c717","to_rev":2,"imported_state_hash":"1212121212121212121212121212121212121212121212121212121212121212","retain_until_quarter":8143,"lock_pub":"d62f016a1efd1e4fdf793eb42cd84471e1ba9f0cf04d1287b5cc71f616287cb8","acked_at":1760460000,"sig":"3026f31b90eaeb87faa36c853c7fc85b5d897457b9b6221a5cd92ef85c04c24717a6eaa57dc6becb4dd627fb8009496e6c0ef6cf54c68fa0afce12566ac1dc0b"},{"anchor_id":"6e87d934880ecca8b124a3ed81084992c154a263b76ec11f3f275a572a4f5efc","proposal_hash":"d2593739e6484a09c9f4e349e964c0daf98a121089ef24be16c344e86911c717","to_rev":2,"imported_state_hash":"1212121212121212121212121212121212121212121212121212121212121212","retain_until_quarter":8143,"lock_pub":"34b4d9043156cb6dcf0beb0a2949b7559c940d2bcb6dbe8c53a9b30278e3a746","acked_at":1760460000,"sig":"52b16841161e64853a9a7bf508895fa845b594f5a803836de827a6d851ccfa1fa893f9674bc2bb2cae05ee37fec140077e28b9254f0b8fffbfe7478ffca3a603"},{"anchor_id":"6e87d934880ecca8b124a3ed81084992c154a263b76ec11f3f275a572a4f5efc","proposal_hash":"d2593739e6484a09c9f4e349e964c0daf98a121089ef24be16c344e86911c717","to_rev":2,"imported_state_hash":"1212121212121212121212121212121212121212121212121212121212121212","retain_until_quarter":8143,"lock_pub":"e34d3a01b6112e1429ead61668405f4ef4be4f8853abee5079d28ac6c13ffdd0","acked_at":1760460000,"sig":"7cfbec1cf5f196495eb4486b24fb6d1d4b4c1ff798f3dae78b15106bc18c2c1ca63d70b5c2c3874498b8f571790418aa000f5d7bda34f8f21828fa620b73920f"}],"commit_sigs":[{"lock_pub":"d62f016a1efd1e4fdf793eb42cd84471e1ba9f0cf04d1287b5cc71f616287cb8","committed_at":1760460100,"sig":"e4de78fb279ec2102ac931c5833b2f002e3b4b29c288c6062d506492e8c5cb686f6ad71c81087b159d4b4a95cb64c12b4a80ded726d49e00e2648dd52f558505"},{"lock_pub":"34b4d9043156cb6dcf0beb0a2949b7559c940d2bcb6dbe8c53a9b30278e3a746","committed_at":1760460100,"sig":"e6ab74d930a97b6608e6e4586bdd12d8972691ab08354dd6abf90e3918c5232cc7db6b50f61b3a268b7030603be02895e21cc6a35b9bb7481ef9783d7125a80c"}]}"#;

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
