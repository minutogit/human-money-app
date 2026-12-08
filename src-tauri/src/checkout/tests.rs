use super::dispatch::*;
use super::execute::*;
use super::precommit::*;
use super::trusted_keys::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::state::canonicalize_did;
use human_money_core::humoco_proto::{
    crypto::DEFAULT_LOCK_POW_BASE_BITS,
    decode_hex_fixed, encode_quarter,
    manifest::{AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy, ServerEntry},
    rotation::{
        CommitteeSignature, ImportAck, MigrationCert, MigrationProposal, ProposalInitiator,
    },
    types::{LockReceipt, LockReceiptKind},
};
use human_money_core::models::conflict::{ConflictRole, ProofOfDoubleSpend, ProofStoreEntry};
use human_money_core::models::layer2_api::{
    LockEntry, SyncLockBatchRequest, SyncLockBatchResponse, SyncLockConflict,
};
use human_money_core::models::profile::PublicProfile;
use human_money_core::models::voucher::{NewVoucherData, ValueDefinition, Voucher};
use human_money_core::models::voucher_standard_definition::VoucherStandardDefinition;
use human_money_core::services::{bundle_processor, l2_gateway};
use human_money_core::test_utils::{self, TestUser, ACTORS};
use human_money_core::wallet::types::{MultiTransferRequest, SourceTransfer};
use human_money_core::VoucherStatus;

use crate::{
    settings::{InternalLifecycleState, SecurityPolicy},
    sync_client, AppState,
};
use ed25519_dalek::{Signer, SigningKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        Self(std::env::temp_dir().join(format!("{}-{}", prefix, uuid::Uuid::new_v4())))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

struct MockServerHandle {
    port: u16,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for MockServerHandle {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let target = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

struct TwoPartyEnv {
    svc_alice: human_money_core::app_service::AppService,
    state_bob: AppState,
    bob_session: crate::session::SessionToken,
    alice_id: String,
    bob_id: String,
    std_toml: String,
    standards: HashMap<String, String>,
    pw: &'static str,
    dir_alice: TempDirGuard,
    _dir_bob: TempDirGuard,
}

impl TwoPartyEnv {
    fn new(prefix: &str) -> Self {
        let dir_alice = TempDirGuard::new(&format!("{}-alice", prefix));
        let dir_bob = TempDirGuard::new(&format!("{}-bob", prefix));
        let pw = "test-password";

        let (mut svc_alice, _) =
            test_utils::setup_service_with_profile(dir_alice.path(), &ACTORS.alice, "Alice", pw);
        let (mut svc_bob, _) =
            test_utils::setup_service_with_profile(dir_bob.path(), &ACTORS.bob, "Bob", pw);
        svc_alice.unlock_session(pw, 600).unwrap();
        svc_bob.unlock_session(pw, 600).unwrap();

        let alice_id = svc_alice
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let bob_id = svc_bob
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let std_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let (std_def, _) = VoucherStandardDefinition::from_toml(&std_toml).unwrap();
        let standards = HashMap::from([(std_def.immutable.identity.uuid, std_toml.clone())]);

        let state_bob = AppState::new(svc_bob);
        state_bob.set_cached_ui_preferences(Some(crate::settings::UiPreferences::default()));
        state_bob.set_cached_security_policy(Some(SecurityPolicy::default()));
        state_bob.set_cached_internal_lifecycle(Some(InternalLifecycleState::default()));
        let bob_session = {
            let s = state_bob.service.lock().unwrap();
            state_bob.session_token_for_service(&s).unwrap()
        };

        Self {
            svc_alice,
            state_bob,
            bob_session,
            alice_id,
            bob_id,
            std_toml,
            standards,
            pw,
            dir_alice,
            _dir_bob: dir_bob,
        }
    }

    fn issue_voucher(
        &mut self,
        amount: &str,
        layer2_anchor: Option<[u8; 32]>,
    ) -> (Voucher, String) {
        let voucher = self
            .svc_alice
            .create_new_voucher(
                &self.std_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(self.alice_id.clone()),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: amount.into(),
                        ..Default::default()
                    },
                    layer2_anchor,
                    ..Default::default()
                },
                Some(self.pw),
            )
            .unwrap();
        let lid = self
            .svc_alice
            .with_wallet(|w| {
                w.voucher_store
                    .vouchers
                    .values()
                    .find(|inst| inst.voucher.voucher_id == voucher.voucher_id)
                    .expect("newly created voucher must exist in alice voucher_store")
                    .local_instance_id
                    .clone()
            })
            .unwrap();
        (voucher, lid)
    }

    fn send_sources_to(&mut self, recipient_id: &str, sources: &[(&str, &str)]) -> Vec<u8> {
        self.svc_alice
            .create_transfer_bundle(
                MultiTransferRequest {
                    recipient_id: recipient_id.to_string(),
                    sources: sources
                        .iter()
                        .map(|(lid, amount)| SourceTransfer {
                            local_instance_id: (*lid).to_string(),
                            amount_to_send: (*amount).to_string(),
                        })
                        .collect(),
                    notes: None,
                    sender_profile_name: None,
                    use_privacy_mode: None,
                    wot_sync_json: None,
                    contact_card_json: None,
                },
                &self.standards,
                None,
                Some(self.pw),
            )
            .unwrap()
            .bundle_bytes
    }

    fn register_rev1_anchor(
        &mut self,
        anchor_nonce: &[u8; 32],
        retain_q: u16,
        threshold: u8,
        server_specs: &[(&SigningKey, &SigningKey, u16, NominatedBy)],
        cosigner_mig_pubs: Vec<[u8; 32]>,
    ) -> [u8; 32] {
        let (manifest, anchor_id, tickets) = make_rev1_manifest_and_tickets(
            &self.svc_alice,
            anchor_nonce,
            retain_q,
            threshold,
            server_specs,
            cosigner_mig_pubs,
        );
        self.svc_alice
            .register_l2_anchor_template_with_nonce(
                manifest,
                tickets,
                Some(anchor_nonce),
                Some(self.pw),
            )
            .unwrap();
        anchor_id
    }
}

fn make_rev1_manifest_and_tickets(
    svc_alice: &human_money_core::app_service::AppService,
    anchor_nonce: &[u8; 32],
    retain_q: u16,
    threshold: u8,
    server_specs: &[(&SigningKey, &SigningKey, u16, NominatedBy)],
    cosigner_mig_pubs: Vec<[u8; 32]>,
) -> (AnchorManifest, [u8; 32], Vec<GenesisTicket>) {
    let creator_mig_pub = svc_alice
        .with_wallet_and_identity(|_, id| {
            l2_gateway::derive_anchor_mig_signing_key(id, anchor_nonce)
                .map(|k| k.verifying_key().to_bytes())
        })
        .unwrap()
        .unwrap();

    let servers = server_specs
        .iter()
        .map(|(adm_sk, lock_sk, port, nominated_by)| {
            sync_client::signed_server_entry_for_test(
                format!("http://127.0.0.1:{}/sync.php", port),
                format!("http://127.0.0.1:{}/d", port),
                adm_sk,
                lock_sk.verifying_key().to_bytes(),
                *nominated_by,
            )
        })
        .collect();

    let manifest = AnchorManifest {
        revision: 1,
        threshold,
        servers,
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs,
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    let anchor_id = manifest.rev1_anchor_id().unwrap();
    let tickets = server_specs
        .iter()
        .map(|(_, lock_sk, _, _)| {
            let mut t = GenesisTicket {
                anchor_id,
                retain_until_quarter: retain_q,
                issued_at: 1_760_000_000,
                lock_pub: lock_sk.verifying_key().to_bytes(),
                sig: [0u8; 64],
                bound_root_slot: None,
            };
            t.sig = lock_sk.sign(&t.digest()).to_bytes();
            t
        })
        .collect();
    (manifest, anchor_id, tickets)
}

fn make_rev1_to_rev2_migration(
    svc_alice: &human_money_core::app_service::AppService,
    anchor_nonce: &[u8; 32],
    retain_q: u16,
    old_sk: &SigningKey,
    old_port: u16,
    new_sk: &SigningKey,
    new_port: u16,
) -> (AnchorManifest, AnchorManifest, [u8; 32], Vec<GenesisTicket>) {
    let creator_mig_sk = svc_alice
        .with_wallet_and_identity(|_, id| {
            l2_gateway::derive_anchor_mig_signing_key(id, anchor_nonce)
        })
        .unwrap()
        .unwrap();
    let srv1 = sync_client::signed_server_entry_for_test(
        format!("http://127.0.0.1:{}/sync.php", old_port),
        format!("http://127.0.0.1:{}/d", old_port),
        old_sk,
        old_sk.verifying_key().to_bytes(),
        NominatedBy::Creator,
    );
    let srv2 = sync_client::signed_server_entry_for_test(
        format!("http://127.0.0.1:{}/sync.php", new_port),
        format!("http://127.0.0.1:{}/d", new_port),
        new_sk,
        new_sk.verifying_key().to_bytes(),
        NominatedBy::Creator,
    );
    let rev1 = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![srv1],
        successors: vec![srv2.clone()],
        authority: AnchorAuthority {
            creator_mig_pub: creator_mig_sk.verifying_key().to_bytes(),
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    let anchor_id = rev1.rev1_anchor_id().unwrap();
    let mut t1 = GenesisTicket {
        anchor_id,
        retain_until_quarter: retain_q,
        issued_at: 1_760_000_000,
        lock_pub: old_sk.verifying_key().to_bytes(),
        sig: [0u8; 64],
        bound_root_slot: None,
    };
    t1.sig = old_sk.sign(&t1.digest()).to_bytes();

    let mut proposal = MigrationProposal {
        anchor_id,
        from_rev: 1,
        to_rev: 2,
        new_threshold: 1,
        new_servers: vec![srv2],
        new_successors: vec![],
        retain_until_quarter: retain_q,
        proposed_at: 1_760_050_000,
        initiator: ProposalInitiator::Creator,
        proposer_sig: None,
        cosigner_cosigs: vec![],
    };
    proposal.proposer_sig = Some(
        creator_mig_sk
            .sign(&proposal.core_digest().unwrap())
            .to_bytes(),
    );
    let imported_state_hash = [0x33u8; 32];
    let prop_hash = proposal.core_digest().unwrap();
    let mut ack2 = ImportAck {
        anchor_id,
        proposal_hash: prop_hash,
        to_rev: 2,
        imported_state_hash,
        retain_until_quarter: retain_q,
        lock_pub: new_sk.verifying_key().to_bytes(),
        acked_at: 1_760_050_100,
        sig: [0u8; 64],
    };
    ack2.sig = new_sk.sign(&ack2.digest()).to_bytes();
    let c_digest = MigrationCert::commit_digest(&anchor_id, &prop_hash, 2, &imported_state_hash);
    let commit_sig = CommitteeSignature {
        lock_pub: old_sk.verifying_key().to_bytes(),
        committed_at: 1_760_050_200,
        sig: old_sk.sign(&c_digest).to_bytes(),
    };
    let cert = MigrationCert {
        anchor_id,
        genesis_manifest: Some(Box::new(rev1.clone())),
        proposal,
        imported_state_hash,
        import_acks: vec![ack2],
        commit_sigs: vec![commit_sig],
    };
    let (rev2, _) = cert.verify_step(&anchor_id, &rev1).unwrap();
    (rev1, rev2, anchor_id, vec![t1])
}

fn build_competing_lock_entry(
    dir_alice: &Path,
    svc_alice: &human_money_core::app_service::AppService,
    pw: &str,
    standards: &HashMap<String, String>,
    local_id: &str,
    victim_user: &TestUser,
    send_amount: &str,
) -> LockEntry {
    let clone_dir = TempDirGuard::new("app-chk-clone");
    copy_dir_recursive(dir_alice, clone_dir.path());
    let mut svc_clone = human_money_core::app_service::AppService::new(clone_dir.path()).unwrap();
    let folder = svc_alice.list_profiles().unwrap()[0].folder_name.clone();
    svc_clone
        .login(&folder, pw, false, "test-id".into())
        .unwrap();
    let alt_bundle = svc_clone
        .create_transfer_bundle(
            MultiTransferRequest {
                recipient_id: victim_user.identity.user_id.clone(),
                sources: vec![SourceTransfer {
                    local_instance_id: local_id.to_string(),
                    amount_to_send: send_amount.to_string(),
                }],
                notes: None,
                sender_profile_name: None,
                use_privacy_mode: None,
                wot_sync_json: None,
                contact_card_json: None,
            },
            standards,
            None,
            Some(pw),
        )
        .unwrap();
    let opened =
        bundle_processor::open_and_verify_bundle(&victim_user.identity, &alt_bundle.bundle_bytes)
            .unwrap();
    l2_gateway::build_voucher_lock_batch(
        &opened.vouchers[0],
        0,
        &opened.causal_outputs,
        opened.vouchers[0]
            .transactions
            .first()
            .and_then(|t| opened.root_mig_sig_for(&t.t_id)),
        DEFAULT_LOCK_POW_BASE_BITS,
    )
    .unwrap()
    .into_iter()
    .last()
    .unwrap()
}

fn trust_servers_in_bob_state(
    state_bob: &AppState,
    retain_q: u16,
    specs: &[(u16, &SigningKey, &SigningKey)],
) {
    let mut s = state_bob.cache_security_policy().unwrap();
    let mut lc = state_bob.cache_internal_lifecycle().unwrap();
    for &(port, adm_sk, lock_sk) in specs {
        let wurl = format!("http://127.0.0.1:{}/sync.php", port);
        let rurl = format!("http://127.0.0.1:{}/d", port);
        s.public_syncs.push(crate::settings::StoredPublicSync {
            write_url: wurl.clone(),
            read_url: rurl.clone(),
            drop_pub: hex::encode(adm_sk.verifying_key().as_bytes()),
            register_url: None,
            access_pubkey: "aa".repeat(32),
            enabled: true,
            authorized_channels: vec!["lock".into()],
            status: "active".into(),
            sunset_at: None,
            revocation_reason: None,
            replacement: None,
            ..Default::default()
        });
        let probe = make_signed_probe_for_test(adm_sk, lock_sk, &wurl, &rurl, retain_q);
        lc.l2_probe_cache.insert(probe.lock_pub.clone(), probe);
    }
    state_bob.set_cached_security_policy(Some(s));
    state_bob.set_cached_internal_lifecycle(Some(lc));
}

async fn spawn_first_write_server(sk: SigningKey, retain_q: u16) -> MockServerHandle {
    spawn_first_write_server_rev(sk, retain_q, 1).await
}

async fn spawn_first_write_server_rev(
    sk: SigningKey,
    retain_q: u16,
    manifest_revision: u64,
) -> MockServerHandle {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 65_536];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]);
            let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
            let req: SyncLockBatchRequest = serde_json::from_str(body_str).unwrap();
            let receipts: Vec<LockReceipt> = req
                .entries
                .iter()
                .enumerate()
                .map(|(i, hex_str)| {
                    let wire = decode_hex_fixed::<
                        { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                    >(hex_str)
                    .unwrap();
                    let entry = LockEntry::from_wire_bytes(&wire).unwrap();
                    let mut r = LockReceipt {
                        kind: LockReceiptKind::FirstWrite,
                        lock_pub: sk.verifying_key().to_bytes(),
                        bucket: req.bucket,
                        slot: entry.slot,
                        child_lock: entry.child_lock,
                        entry_hash: entry.entry_hash().unwrap(),
                        retain_until_quarter: retain_q,
                        manifest_revision,
                        write_seq: (i as u64) + 1,
                        bucket_head: [7u8; 32],
                        recipient_nonce: req.recipient_nonce,
                        sig: [0u8; 64],
                    };
                    r.sig = sk.sign(&r.digest()).to_bytes();
                    r
                })
                .collect();
            let resp_json = serde_json::to_string(&SyncLockBatchResponse {
                status: "ok".into(),
                bucket: req.bucket,
                retain_until_quarter: retain_q,
                receipts,
                conflict: None,
            })
            .unwrap();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                resp_json.len(),
                resp_json
            );
            if stream.write_all(http.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    MockServerHandle { port, handle }
}

async fn spawn_wrong_nonce_first_write_server(sk: SigningKey, retain_q: u16) -> MockServerHandle {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 65_536];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]);
            let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
            let req: SyncLockBatchRequest = serde_json::from_str(body_str).unwrap();
            let receipts: Vec<LockReceipt> = req
                .entries
                .iter()
                .enumerate()
                .map(|(i, h)| {
                    let b = decode_hex_fixed::<
                        { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                    >(h)
                    .unwrap();
                    let e = LockEntry::from_wire_bytes(&b).unwrap();
                    let mut r = LockReceipt {
                        kind: LockReceiptKind::FirstWrite,
                        lock_pub: sk.verifying_key().to_bytes(),
                        bucket: req.bucket,
                        slot: e.slot,
                        child_lock: e.child_lock,
                        entry_hash: e.entry_hash().unwrap(),
                        retain_until_quarter: retain_q,
                        manifest_revision: 1,
                        write_seq: (i as u64) + 1,
                        bucket_head: [8u8; 32],
                        recipient_nonce: [0xee; 32],
                        sig: [0u8; 64],
                    };
                    r.sig = sk.sign(&r.digest()).to_bytes();
                    r
                })
                .collect();
            let body = serde_json::to_string(&SyncLockBatchResponse {
                status: "ok".into(),
                bucket: req.bucket,
                retain_until_quarter: retain_q,
                receipts,
                conflict: None,
            })
            .unwrap();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            if stream.write_all(http.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    MockServerHandle { port, handle }
}

fn spawn_conflict_on_listener(
    listener: tokio::net::TcpListener,
    sk: SigningKey,
    retain_q: u16,
    comp_entry: LockEntry,
) -> MockServerHandle {
    let port = listener.local_addr().unwrap().port();
    let comp_hex = comp_entry.to_wire_hex().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 65_536];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]);
            let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
            let req: SyncLockBatchRequest = serde_json::from_str(body_str).unwrap();
            let mut receipt = LockReceipt {
                kind: LockReceiptKind::ConflictSeen,
                lock_pub: sk.verifying_key().to_bytes(),
                bucket: req.bucket,
                slot: comp_entry.slot,
                child_lock: comp_entry.child_lock,
                entry_hash: comp_entry.entry_hash().unwrap(),
                retain_until_quarter: retain_q,
                manifest_revision: 1,
                write_seq: 1,
                bucket_head: [9u8; 32],
                recipient_nonce: req.recipient_nonce,
                sig: [0u8; 64],
            };
            receipt.sig = sk.sign(&receipt.digest()).to_bytes();
            let resp_json = serde_json::to_string(&SyncLockBatchResponse {
                status: "conflict".to_string(),
                bucket: req.bucket,
                retain_until_quarter: retain_q,
                receipts: vec![receipt.clone()],
                conflict: Some(SyncLockConflict {
                    entry_index: 0,
                    slot: comp_entry.slot,
                    receipt,
                    competing_entry: comp_hex.clone(),
                }),
            })
            .unwrap();
            let http = format!(
                "HTTP/1.1 409 Conflict\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                resp_json.len(),
                resp_json
            );
            if stream.write_all(http.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    MockServerHandle { port, handle }
}

fn spawn_http_status_on_listener(
    listener: tokio::net::TcpListener,
    status_line: &'static str,
    body: String,
) -> MockServerHandle {
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 65_536];
            if stream.read(&mut buf).await.is_err() {
                continue;
            }
            let http = format!(
                "{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                status_line,
                body.len(),
                body
            );
            if stream.write_all(http.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    MockServerHandle { port, handle }
}

async fn spawn_http_status_server(status_line: &'static str, body: String) -> MockServerHandle {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    spawn_http_status_on_listener(listener, status_line, body)
}

async fn spawn_manifest_discovery_server(
    anchor_id: [u8; 32],
    rev2_bytes: Vec<u8>,
) -> MockServerHandle {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let expected_path = format!("/d/anchors/{}.bin", hex::encode(anchor_id));
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]);
            if raw.starts_with(&format!("GET {} ", expected_path)) {
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                    rev2_bytes.len()
                );
                if stream.write_all(hdr.as_bytes()).await.is_err() {
                    break;
                }
                if stream.write_all(&rev2_bytes).await.is_err() {
                    break;
                }
            } else if stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await
                .is_err()
            {
                break;
            }
        }
    });
    MockServerHandle { port, handle }
}

async fn spawn_equivocating_first_write_server(sk: SigningKey, retain_q: u16) -> MockServerHandle {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 65_536];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]);
            let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
            let req: SyncLockBatchRequest = serde_json::from_str(body_str).unwrap();
            let b = decode_hex_fixed::<
                { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
            >(req.entries.last().unwrap())
            .unwrap();
            let entry = LockEntry::from_wire_bytes(&b).unwrap();
            let mut fw_a = LockReceipt {
                kind: LockReceiptKind::FirstWrite,
                lock_pub: sk.verifying_key().to_bytes(),
                bucket: req.bucket,
                slot: entry.slot,
                child_lock: entry.child_lock,
                entry_hash: entry.entry_hash().unwrap(),
                retain_until_quarter: retain_q,
                manifest_revision: 1,
                write_seq: 1,
                bucket_head: [1u8; 32],
                recipient_nonce: req.recipient_nonce,
                sig: [0u8; 64],
            };
            fw_a.sig = sk.sign(&fw_a.digest()).to_bytes();

            let mut fw_b = fw_a.clone();
            fw_b.child_lock = [0x77; 32];
            fw_b.entry_hash = [0x88; 32];
            fw_b.write_seq = 2;
            fw_b.sig = sk.sign(&fw_b.digest()).to_bytes();
            let body = serde_json::to_string(&SyncLockBatchResponse {
                status: "ok".into(),
                bucket: req.bucket,
                retain_until_quarter: retain_q,
                receipts: vec![fw_a, fw_b],
                conflict: None,
            })
            .unwrap();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            drop(stream.write_all(http.as_bytes()).await);
        }
    });
    MockServerHandle { port, handle }
}

fn spawn_k1_mixed_on_listener(
    listener: tokio::net::TcpListener,
    sk: SigningKey,
    retain_q: u16,
    comp_entry: LockEntry,
) -> MockServerHandle {
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 65_536];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]);
            let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
            let req: SyncLockBatchRequest = serde_json::from_str(body_str).unwrap();
            let is_conflict_voucher = req.entries.iter().any(|h| {
                decode_hex_fixed::<{ human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN }>(
                    h,
                )
                .ok()
                .and_then(|b| LockEntry::from_wire_bytes(&b).ok())
                .is_some_and(|e| e.slot == comp_entry.slot)
            });
            let (status_line, resp_json) = if is_conflict_voucher {
                let mut receipt = LockReceipt {
                    kind: LockReceiptKind::ConflictSeen,
                    lock_pub: sk.verifying_key().to_bytes(),
                    bucket: req.bucket,
                    slot: comp_entry.slot,
                    child_lock: comp_entry.child_lock,
                    entry_hash: comp_entry.entry_hash().unwrap(),
                    retain_until_quarter: retain_q,
                    manifest_revision: 1,
                    write_seq: 1,
                    bucket_head: [9u8; 32],
                    recipient_nonce: req.recipient_nonce,
                    sig: [0u8; 64],
                };
                receipt.sig = sk.sign(&receipt.digest()).to_bytes();
                let body = serde_json::to_string(&SyncLockBatchResponse {
                    status: "conflict".to_string(),
                    bucket: req.bucket,
                    retain_until_quarter: retain_q,
                    receipts: vec![receipt.clone()],
                    conflict: Some(SyncLockConflict {
                        entry_index: 0,
                        slot: comp_entry.slot,
                        receipt,
                        competing_entry: comp_entry.to_wire_hex().unwrap(),
                    }),
                })
                .unwrap();
                ("HTTP/1.1 409 Conflict", body)
            } else {
                let b0 = decode_hex_fixed::<
                    { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                >(&req.entries[0])
                .unwrap();
                let e0 = LockEntry::from_wire_bytes(&b0).unwrap();
                let mut receipt = LockReceipt {
                    kind: LockReceiptKind::FirstWrite,
                    lock_pub: sk.verifying_key().to_bytes(),
                    bucket: req.bucket,
                    slot: e0.slot,
                    child_lock: e0.child_lock,
                    entry_hash: e0.entry_hash().unwrap(),
                    retain_until_quarter: retain_q,
                    manifest_revision: 1,
                    write_seq: 1,
                    bucket_head: [8u8; 32],
                    recipient_nonce: req.recipient_nonce,
                    sig: [0u8; 64],
                };
                receipt.sig = sk.sign(&receipt.digest()).to_bytes();
                let body = serde_json::to_string(&SyncLockBatchResponse {
                    status: "ok".to_string(),
                    bucket: req.bucket,
                    retain_until_quarter: retain_q,
                    receipts: vec![receipt],
                    conflict: None,
                })
                .unwrap();
                ("HTTP/1.1 200 OK", body)
            };
            let http = format!(
                "{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                status_line,
                resp_json.len(),
                resp_json
            );
            if stream.write_all(http.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    MockServerHandle { port, handle }
}

#[tokio::test]
async fn checkout_bundle_returns_offline_only_for_n0_voucher() {
    let mut env = TwoPartyEnv::new("app-chk-n0");
    let (_, lid) = env.issue_voucher("50", None);
    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);

    let completion = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-offline-1",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();

    assert!(!completion.newly_committed);
    assert_eq!(completion.verdict.outcome, "OfflineOnly");
    assert!(completion.verdict.requires_merchant_approval);
    assert!(!completion.verdict.can_release_goods_automatically);
    let payload = completion
        .receive_payload
        .as_ref()
        .expect("OfflineOnly checkout must return receive_payload");
    assert_eq!(payload.newly_committed, Some(false));
    assert_eq!(payload.is_replay, Some(false));
    assert_eq!(payload.involved_vouchers.len(), 1);
    assert_eq!(
        payload
            .checkout_verdict
            .as_ref()
            .map(|v| v.outcome.as_str()),
        Some("OfflineOnly")
    );
}

#[tokio::test]
async fn checkout_bundle_untrusted_committee_yields_yellow_then_trusted_confirms_and_replays() {
    let mut env = TwoPartyEnv::new("app-chk-l2");
    let sk1 = SigningKey::from_bytes(&[31u8; 32]);
    let sk2 = SigningKey::from_bytes(&[32u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv1 = spawn_first_write_server(sk1.clone(), retain_q).await;
    let srv2 = spawn_first_write_server(sk2.clone(), retain_q).await;

    let anchor_id = env.register_rev1_anchor(
        &[44u8; 32],
        retain_q,
        2,
        &[
            (&sk1, &sk1, srv1.port, NominatedBy::Cosigner(0)),
            (&sk2, &sk2, srv2.port, NominatedBy::Cosigner(0)),
        ],
        vec![SigningKey::from_bytes(&[99u8; 32])
            .verifying_key()
            .to_bytes()],
    );
    let (_, lid) = env.issue_voucher("50", Some(anchor_id));
    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);

    // Untrusted committee -> Yellow, NOT auto-committed
    let yellow = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-yellow",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(!yellow.newly_committed);
    assert!(yellow.verdict.outcome.starts_with("Yellow:"));
    assert!(yellow.verdict.requires_merchant_approval);

    // Bob trusts both servers via own public_syncs + verified probe cache -> Green Confirmed!
    trust_servers_in_bob_state(
        &env.state_bob,
        retain_q,
        &[(srv1.port, &sk1, &sk1), (srv2.port, &sk2, &sk2)],
    );
    let green = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-green",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(green.newly_committed);
    assert!(!green.is_replay);
    assert_eq!(green.verdict.outcome, "Confirmed");
    assert!(green.verdict.can_release_goods_automatically);
    assert!(green.verdict.is_goods_release_authorized);

    let replay = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-green",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(replay.is_replay);
    assert!(!replay.newly_committed);
    assert_eq!(replay.verdict.outcome, "Confirmed");
    assert_eq!(
        replay.receive_payload.as_ref().and_then(|p| p.is_replay),
        Some(true)
    );
}

#[tokio::test]
async fn k2_checkout_bundle_multi_voucher_anchored_completes_green() {
    let mut env = TwoPartyEnv::new("app-chk-multi");
    let sk1 = SigningKey::from_bytes(&[33u8; 32]);
    let sk2 = SigningKey::from_bytes(&[34u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv1 = spawn_first_write_server(sk1.clone(), retain_q).await;
    let srv2 = spawn_first_write_server(sk2.clone(), retain_q).await;

    let anchor_id = env.register_rev1_anchor(
        &[45u8; 32],
        retain_q,
        2,
        &[
            (&sk1, &sk1, srv1.port, NominatedBy::Cosigner(0)),
            (&sk2, &sk2, srv2.port, NominatedBy::Cosigner(0)),
        ],
        vec![SigningKey::from_bytes(&[99u8; 32])
            .verifying_key()
            .to_bytes()],
    );
    let (_, lid1) = env.issue_voucher("50", Some(anchor_id));
    let (_, lid2) = env.issue_voucher("40", Some(anchor_id));
    let bob_id = env.bob_id.clone();
    let multi_bytes = env.send_sources_to(&bob_id, &[(&lid1, "10"), (&lid2, "10")]);

    trust_servers_in_bob_state(
        &env.state_bob,
        retain_q,
        &[(srv1.port, &sk1, &sk1), (srv2.port, &sk2, &sk2)],
    );

    let multi_res = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-multi",
        &multi_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(multi_res.newly_committed);
    assert!(!multi_res.is_replay);
    assert_eq!(multi_res.verdict.outcome, "Confirmed");
    assert!(multi_res.verdict.can_release_goods_automatically);
    let bob_count = env
        .state_bob
        .lock_service()
        .unwrap()
        .with_wallet(|w| {
            w.voucher_store
                .vouchers
                .values()
                .filter(|v| v.status == VoucherStatus::Active)
                .count()
        })
        .unwrap();
    assert_eq!(bob_count, 2);
}

#[tokio::test]
async fn k2_checkout_bundle_mixed_offline_and_anchored_requires_manual_approval() {
    let mut env = TwoPartyEnv::new("app-chk-mixed");
    let sk1 = SigningKey::from_bytes(&[35u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv1 = spawn_first_write_server(sk1.clone(), retain_q).await;

    let anchor_id = env.register_rev1_anchor(
        &[46u8; 32],
        retain_q,
        1,
        &[(&sk1, &sk1, srv1.port, NominatedBy::Creator)],
        vec![],
    );
    let (_, lid_anchored) = env.issue_voucher("50", Some(anchor_id));
    let (_, lid_offline) = env.issue_voucher("40", None);
    let bob_id = env.bob_id.clone();
    let mixed_bytes = env.send_sources_to(&bob_id, &[(&lid_anchored, "10"), (&lid_offline, "10")]);

    let res = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-mixed",
        &mixed_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(!res.newly_committed);
    assert_eq!(res.verdict.outcome, "Yellow:MultiVoucherManualApproval");
    assert!(res.verdict.requires_merchant_approval);
    assert!(res
        .verdict
        .merchant_warning
        .as_deref()
        .is_some_and(|w| !w.trim().is_empty()));
}

#[tokio::test]
async fn k2_checkout_bundle_multi_voucher_rolls_back_all_when_second_anchor_unreachable() {
    let mut env = TwoPartyEnv::new("app-chk-multi-rb");
    let sk1 = SigningKey::from_bytes(&[36u8; 32]);
    let sk2 = SigningKey::from_bytes(&[37u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv1 = spawn_first_write_server(sk1.clone(), retain_q).await;
    let l_dead = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = l_dead.local_addr().unwrap().port();
    drop(l_dead);

    let anchor_ok = env.register_rev1_anchor(
        &[47u8; 32],
        retain_q,
        1,
        &[(&sk1, &sk1, srv1.port, NominatedBy::Creator)],
        vec![],
    );
    let anchor_down = env.register_rev1_anchor(
        &[48u8; 32],
        retain_q,
        1,
        &[(&sk2, &sk2, dead_port, NominatedBy::Creator)],
        vec![],
    );
    let (_, lid1) = env.issue_voucher("50", Some(anchor_ok));
    let (_, lid2) = env.issue_voucher("40", Some(anchor_down));
    let bob_id = env.bob_id.clone();
    let multi_bytes = env.send_sources_to(&bob_id, &[(&lid1, "10"), (&lid2, "10")]);

    let res = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-multi-rb",
        &multi_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(!res.newly_committed);
    assert!(
        res.verdict.outcome.starts_with("Yellow:"),
        "expected Yellow when second anchor unreachable, got {}",
        res.verdict.outcome
    );
    let bob_count = env
        .state_bob
        .lock_service()
        .unwrap()
        .with_wallet(|w| w.voucher_store.vouchers.len())
        .unwrap();
    assert_eq!(bob_count, 0);
}

#[tokio::test]
async fn k2_precommit_returns_retry_later_when_committee_unreachable() {
    let mut env = TwoPartyEnv::new("app-k2-offline");
    let sk1 = SigningKey::from_bytes(&[61u8; 32]);
    let sk2 = SigningKey::from_bytes(&[62u8; 32]);
    let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p1 = l1.local_addr().unwrap().port();
    let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p2 = l2.local_addr().unwrap().port();
    drop(l1);
    drop(l2);

    let retain_q = encode_quarter(2035, 4).unwrap();
    let anchor_id = env.register_rev1_anchor(
        &[55u8; 32],
        retain_q,
        2,
        &[
            (&sk1, &sk1, p1, NominatedBy::Cosigner(0)),
            (&sk2, &sk2, p2, NominatedBy::Cosigner(0)),
        ],
        vec![SigningKey::from_bytes(&[98u8; 32])
            .verifying_key()
            .to_bytes()],
    );
    let (_, lid) = env.issue_voucher("50", Some(anchor_id));
    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);

    let offline_pre = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &transfer_bytes,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(offline_pre, PrecommitL2Verification::RetryLater { .. }),
        "Offline/unreachable committee MUST return RetryLater, got {:?}",
        offline_pre
    );
}

#[tokio::test]
async fn k2_precommit_detects_conflict_and_atomically_quarantines_voucher() {
    let mut env = TwoPartyEnv::new("app-k2-conflict");
    let sk1 = SigningKey::from_bytes(&[61u8; 32]);
    let sk2 = SigningKey::from_bytes(&[62u8; 32]);
    let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p1 = l1.local_addr().unwrap().port();
    let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p2 = l2.local_addr().unwrap().port();

    let retain_q = encode_quarter(2035, 4).unwrap();
    let anchor_id = env.register_rev1_anchor(
        &[56u8; 32],
        retain_q,
        2,
        &[
            (&sk1, &sk1, p1, NominatedBy::Cosigner(0)),
            (&sk2, &sk2, p2, NominatedBy::Cosigner(0)),
        ],
        vec![SigningKey::from_bytes(&[98u8; 32])
            .verifying_key()
            .to_bytes()],
    );
    let (_, lid) = env.issue_voucher("50", Some(anchor_id));
    let competing_entry = build_competing_lock_entry(
        env.dir_alice.path(),
        &env.svc_alice,
        env.pw,
        &env.standards,
        &lid,
        &ACTORS.charlie,
        "20",
    );
    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);

    let srv1 = spawn_conflict_on_listener(l1, sk1, retain_q, competing_entry.clone());
    let srv2 = spawn_conflict_on_listener(l2, sk2, retain_q, competing_entry);
    assert_eq!((srv1.port, srv2.port), (p1, p2));

    let conflict_pre = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &transfer_bytes,
        Some(env.pw),
    )
    .await
    .unwrap();
    let (qcs, comp_entries) = match conflict_pre {
        PrecommitL2Verification::ConflictDetected {
            quorum_certificates,
            competing_entries,
        } => (quorum_certificates, competing_entries),
        other => panic!("Expected ConflictDetected, got {:?}", other),
    };
    assert_eq!(comp_entries.len(), 1);

    let evidence = human_money_core::ReceiveL2Evidence {
        quorum_certificates: &qcs,
        competing_entries: &comp_entries,
        outgoing_slot_states: &[],
        green_checkouts: &[],
    };
    let mut s = env.state_bob.service.lock().unwrap();
    s.receive_bundle_with_companions(
        &transfer_bytes,
        &env.standards,
        None,
        Some(env.pw),
        false,
        Some(&evidence),
        |_, _| Ok(vec![]),
    )
    .unwrap();
    let vouchers = s
        .with_wallet_and_identity(|w, id| w.list_vouchers(Some(id), None, None, None))
        .unwrap();
    assert_eq!(vouchers.len(), 1);
    assert!(
        matches!(vouchers[0].status, VoucherStatus::Quarantined { .. }),
        "K2: Conflicting anchored PoST voucher MUST commit atomically as Quarantined, never Active (got {:?})",
        vouchers[0].status
    );
}

#[tokio::test]
async fn k1_precommit_rejects_invalid_competing_entry_without_quorum() {
    let mut env = TwoPartyEnv::new("app-k1-bogus");
    let sk1 = SigningKey::from_bytes(&[71u8; 32]);
    let sk2 = SigningKey::from_bytes(&[72u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p1 = l1.local_addr().unwrap().port();
    let srv2 = spawn_http_status_server("HTTP/1.1 500 Internal Server Error", "error".into()).await;

    let anchor_id = env.register_rev1_anchor(
        &[73u8; 32],
        retain_q,
        2,
        &[
            (&sk1, &sk1, p1, NominatedBy::Cosigner(0)),
            (&sk2, &sk2, srv2.port, NominatedBy::Cosigner(0)),
        ],
        vec![SigningKey::from_bytes(&[95u8; 32])
            .verifying_key()
            .to_bytes()],
    );
    let (_, lid) = env.issue_voucher("50", Some(anchor_id));
    let mut bogus_comp = build_competing_lock_entry(
        env.dir_alice.path(),
        &env.svc_alice,
        env.pw,
        &env.standards,
        &lid,
        &ACTORS.charlie,
        "20",
    );
    bogus_comp.causal_sig = [0x55; 64];
    let single_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);
    let srv1 = spawn_conflict_on_listener(l1, sk1, retain_q, bogus_comp);
    assert_eq!(srv1.port, p1);

    let res = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &single_bytes,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(res, PrecommitL2Verification::RetryLater { .. }),
        "K1: Cryptographically invalid competing LockEntry without quorum must return RetryLater, got {:?}",
        res
    );
}

#[tokio::test]
async fn k1_precommit_retries_mixed_bundle_with_unsettled_second_voucher() {
    let mut env = TwoPartyEnv::new("app-k1-mixed");
    let sk1 = SigningKey::from_bytes(&[74u8; 32]);
    let sk2 = SigningKey::from_bytes(&[75u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv2 = spawn_http_status_server("HTTP/1.1 500 Internal Server Error", "error".into()).await;
    let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p1 = l1.local_addr().unwrap().port();

    let anchor_id = env.register_rev1_anchor(
        &[76u8; 32],
        retain_q,
        2,
        &[
            (&sk1, &sk1, p1, NominatedBy::Cosigner(0)),
            (&sk2, &sk2, srv2.port, NominatedBy::Cosigner(0)),
        ],
        vec![SigningKey::from_bytes(&[95u8; 32])
            .verifying_key()
            .to_bytes()],
    );
    let (_, lid1) = env.issue_voucher("50", Some(anchor_id));
    let valid_comp = build_competing_lock_entry(
        env.dir_alice.path(),
        &env.svc_alice,
        env.pw,
        &env.standards,
        &lid1,
        &ACTORS.charlie,
        "20",
    );
    let (_, lid2) = env.issue_voucher("30", Some(anchor_id));
    let two_voucher_bytes =
        env.send_sources_to(&env.bob_id.clone(), &[(&lid1, "20"), (&lid2, "15")]);
    let srv1 = spawn_k1_mixed_on_listener(l1, sk1, retain_q, valid_comp);
    assert_eq!(srv1.port, p1);

    let res = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &two_voucher_bytes,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(res, PrecommitL2Verification::RetryLater { .. }),
        "K1: Mixed bundle with VerifiedConflict on voucher A and Unsettled voucher B must return RetryLater, got {:?}",
        res
    );
}

#[tokio::test]
async fn h7_precommit_epoch_frozen_409_upgrades_manifest_and_retries() {
    let mut env = TwoPartyEnv::new("app-h7");
    let sk1 = SigningKey::from_bytes(&[81u8; 32]);
    let sk2 = SigningKey::from_bytes(&[82u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv2 = spawn_first_write_server_rev(sk2.clone(), retain_q, 2).await;
    let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p1 = l1.local_addr().unwrap().port();

    let anchor_nonce = [83u8; 32];
    let (rev1, rev2, anchor_id, tickets) = make_rev1_to_rev2_migration(
        &env.svc_alice,
        &anchor_nonce,
        retain_q,
        &sk1,
        p1,
        &sk2,
        srv2.port,
    );
    env.svc_alice
        .register_l2_anchor_template_with_nonce(rev1, tickets, Some(&anchor_nonce), Some(env.pw))
        .unwrap();
    let (_, lid) = env.issue_voucher("50", Some(anchor_id));
    let bundle_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);

    let srv1 = spawn_http_status_on_listener(
        l1,
        "HTTP/1.1 409 Conflict",
        serde_json::json!({
            "error": "epoch_frozen",
            "latest_manifest": rev2,
        })
        .to_string(),
    );
    assert_eq!(srv1.port, p1);

    let upgraded = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &bundle_bytes,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(upgraded, PrecommitL2Verification::CleanQuorum { .. }),
        "H7: Precommit must upgrade rev-1 -> rev-2 on 409 epoch_frozen and succeed on s2, got {:?}",
        upgraded
    );

    let stored_rev = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| {
            w.profile
                .l2_anchor_manifests
                .get(&hex::encode(anchor_id))
                .map(|m| m.revision)
        })
        .unwrap();
    assert_eq!(
        stored_rev,
        Some(2),
        "Upgraded rev-2 manifest must be persisted"
    );
}

fn make_signed_probe_for_test(
    admin_sk: &SigningKey,
    lock_sk: &SigningKey,
    write_url: &str,
    read_url: &str,
    retain_q: u16,
) -> sync_client::FrontendLockServerProbeResult {
    let admin_hex = hex::encode(admin_sk.verifying_key().as_bytes());
    let lock_hex = hex::encode(lock_sk.verifying_key().as_bytes());
    let msg = humoco_market::format_lock_delegate_signature_message(
        &admin_hex,
        &lock_hex,
        write_url,
        read_url,
        1_760_000_000,
    );
    let sig = hex::encode(admin_sk.sign(msg.as_bytes()).to_bytes());
    sync_client::FrontendLockServerProbeResult {
        write_url: write_url.to_string(),
        read_url: read_url.to_string(),
        drop_pub: admin_hex.clone(),
        admin_pub: admin_hex.clone(),
        lock_pub: lock_hex.clone(),
        delegation_valid: true,
        waf_probe_passed: true,
        selftest_passed: true,
        key_leak_safe: true,
        passed: true,
        latency_ms: 5,
        max_retention_quarter: retain_q,
        pow_base_bits: DEFAULT_LOCK_POW_BASE_BITS,
        allow_pow_tickets: true,
        ticket_pow_bits: 16,
        inode_warning: false,
        used_inodes: 0,
        max_inodes: 50000,
        probed_at_secs: 1_760_000_000,
        delegation: Some(sync_client::SyncLockDelegationDto {
            admin_pub: admin_hex,
            lock_pub: lock_hex,
            write_url: write_url.to_string(),
            read_url: read_url.to_string(),
            issued_at: 1_760_000_000,
            sig,
        }),
        error: None,
        max_entries_per_bucket: None,
        max_entries_per_bound_bucket: None,
    }
}

fn make_manifest_from_entries(retain_q: u16, servers: Vec<ServerEntry>) -> AnchorManifest {
    AnchorManifest {
        revision: 1,
        threshold: 1,
        servers,
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub: [8u8; 32],
            cosigner_mig_pubs: vec![[9u8; 32]],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    }
}

#[tokio::test]
async fn test_s04_f2_already_in_history_replay_never_fabricates_confirmed() {
    let mut env = TwoPartyEnv::new("s04-f2");
    let (_, lid) = env.issue_voucher("50", None);
    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "10")]);

    // Bob receives the N=0 bundle directly into wallet history (NOT via checkout_purchase)
    env.state_bob
        .service
        .lock()
        .unwrap()
        .receive_bundle_with_companions(
            &transfer_bytes,
            &env.standards,
            None,
            Some(env.pw),
            false,
            None,
            |_, _| Ok(vec![]),
        )
        .unwrap();

    let replay = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-replay-hist",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(replay.is_replay);
    assert_eq!(replay.verdict.outcome, "OfflineOnly");
    assert!(!replay.verdict.is_goods_release_authorized);

    // If the already-received voucher is Quarantined, replay MUST report Quarantined
    {
        let mut s = env.state_bob.service.lock().unwrap();
        let (wallet, _) = s.get_unlocked_mut_for_test();
        for inst in wallet.voucher_store.vouchers.values_mut() {
            inst.status = VoucherStatus::Quarantined {
                reason: "Upstream conflict".into(),
                conflict_tx_id: None,
            };
        }
    }
    let replay_q = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-replay-quarantined",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(replay_q.is_replay);
    assert_eq!(
        replay_q.verdict.outcome,
        "Quarantined:BundleAlreadyProcessedQuarantined"
    );
    assert!(!replay_q.verdict.is_goods_release_authorized);
}

#[tokio::test]
async fn test_s04_f7_stale_session_token_rejected_by_checkout_bundle() {
    let mut env = TwoPartyEnv::new("s04-f7");
    let (_, lid) = env.issue_voucher("50", None);
    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "10")]);

    // Positive baseline: current session token succeeds
    let valid_res = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-valid-session",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert_eq!(valid_res.verdict.outcome, "OfflineOnly");

    // Stale SessionToken generation MUST be rejected immediately
    let stale_session = crate::session::SessionToken {
        generation: env.bob_session.generation.saturating_add(99),
        owner_did: env.bob_session.owner_did.clone(),
    };
    let stale_err = checkout_bundle(
        &env.state_bob,
        &stale_session,
        "pos-stale",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap_err();
    assert!(
        stale_err.message.contains("session changed"),
        "S04-F7: stale session token must be rejected, got: {:?}",
        stale_err
    );
}

#[tokio::test]
async fn test_s04_f3_unsigned_cached_probe_excluded_while_signed_probe_trusted() {
    let env = TwoPartyEnv::new("s04-f3-probe");
    let retain_q = encode_quarter(2035, 4).unwrap();
    let sk_srv = SigningKey::from_bytes(&[181u8; 32]);
    let pk_srv = sk_srv.verifying_key().to_bytes();
    let wurl = "https://unsigned-check.example/sync.php";
    let rurl = "https://unsigned-check.example/d";

    let manifest = make_manifest_from_entries(
        retain_q,
        vec![sync_client::signed_server_entry_for_test(
            wurl,
            rurl,
            &sk_srv,
            pk_srv,
            NominatedBy::Creator,
        )],
    );

    let mut policy = SecurityPolicy::default();
    policy.market_selected_syncs.push(
        humoco_market::DropDescriptor {
            write_url: wurl.to_string(),
            read_url: rurl.to_string(),
            slot_id: None,
            drop_pub: hex::encode(pk_srv),
        }
        .into(),
    );

    // Positive baseline: valid signed delegation enters both sets
    let mut lc = InternalLifecycleState::default();
    let probe = make_signed_probe_for_test(&sk_srv, &sk_srv, wurl, rurl, retain_q);
    lc.l2_probe_cache.insert(probe.lock_pub.clone(), probe);
    let client = sync_client::create_sync_http_client();
    let alice_did = ACTORS.alice.identity.user_id.clone();

    let (base_ok, pinned_ok) = resolve_trusted_lock_keys(
        &env.state_bob,
        &env.bob_session,
        &policy,
        &lc,
        &client,
        Some(&alice_did),
        Some(&manifest),
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(base_ok.contains(&pk_srv));
    assert!(pinned_ok.contains(&pk_srv));

    // Negative check: clearing probe delegation strips trust immediately
    for p in lc.l2_probe_cache.values_mut() {
        p.delegation = None;
    }
    let (base_unsigned, pinned_unsigned) = resolve_trusted_lock_keys(
        &env.state_bob,
        &env.bob_session,
        &policy,
        &lc,
        &client,
        Some(&alice_did),
        Some(&manifest),
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        !base_unsigned.contains(&pk_srv),
        "S04-F3: unsigned cached probe (delegation: None) must NOT be trusted"
    );
    assert!(!pinned_unsigned.contains(&pk_srv));
}

#[tokio::test]
async fn test_s04_f9_hop1_contact_sync_in_base_trusted_not_independently_pinned() {
    let env = TwoPartyEnv::new("s04-f9-hop1");
    let retain_q = encode_quarter(2035, 4).unwrap();
    let sk_pinned = SigningKey::from_bytes(&[181u8; 32]);
    let sk_contact = SigningKey::from_bytes(&[182u8; 32]);
    let pk_pinned = sk_pinned.verifying_key().to_bytes();
    let pk_contact = sk_contact.verifying_key().to_bytes();
    let url_pinned = "https://own-pinned.example/sync.php";
    let url_contact = "https://hop1-contact.example/sync.php";

    let manifest = make_manifest_from_entries(
        retain_q,
        vec![
            sync_client::signed_server_entry_for_test(
                url_pinned,
                "https://own-pinned.example/d",
                &sk_pinned,
                pk_pinned,
                NominatedBy::Creator,
            ),
            sync_client::signed_server_entry_for_test(
                url_contact,
                "https://hop1-contact.example/d",
                &sk_contact,
                pk_contact,
                NominatedBy::Creator,
            ),
        ],
    );

    let mut policy = SecurityPolicy::default();
    policy.market_selected_syncs.push(
        humoco_market::DropDescriptor {
            write_url: url_pinned.to_string(),
            read_url: "https://own-pinned.example/d".to_string(),
            slot_id: None,
            drop_pub: hex::encode(pk_pinned),
        }
        .into(),
    );

    let mut lc = InternalLifecycleState::default();
    let p_pinned = make_signed_probe_for_test(
        &sk_pinned,
        &sk_pinned,
        url_pinned,
        "https://own-pinned.example/d",
        retain_q,
    );
    let p_contact = make_signed_probe_for_test(
        &sk_contact,
        &sk_contact,
        url_contact,
        "https://hop1-contact.example/d",
        retain_q,
    );
    lc.l2_probe_cache
        .insert(p_pinned.lock_pub.clone(), p_pinned);
    lc.l2_probe_cache
        .insert(p_contact.lock_pub.clone(), p_contact);

    let charlie_did = ACTORS.charlie.identity.user_id.clone();
    let mut book = crate::models::FrontendAddressBook::default();
    book.contacts.insert(
        charlie_did.clone(),
        crate::models::FrontendContact {
            did: charlie_did,
            profile: crate::models::FrontendUserProfile::default(),
            tags: vec![],
            added_at: "2026-01-01T00:00:00Z".to_string(),
            notes: None,
            trust_level: Some(2),
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![humoco_market::DropDescriptor {
                write_url: url_contact.to_string(),
                read_url: "https://hop1-contact.example/d".to_string(),
                slot_id: None,
                drop_pub: hex::encode(pk_contact),
            }
            .into()],
            cosigner_veto_pub: None,
        },
    );
    {
        let s = env.state_bob.service.lock().unwrap();
        env.state_bob
            .write_cache_slot_for_service(&s, |c| &mut c.contacts, Some(book));
    }

    let client = sync_client::create_sync_http_client();
    let (base_trusted, independently_pinned) = resolve_trusted_lock_keys(
        &env.state_bob,
        &env.bob_session,
        &policy,
        &lc,
        &client,
        Some(&ACTORS.alice.identity.user_id),
        Some(&manifest),
        Some(env.pw),
    )
    .await
    .unwrap();

    assert!(base_trusted.contains(&pk_pinned));
    assert!(independently_pinned.contains(&pk_pinned));
    assert!(
        base_trusted.contains(&pk_contact),
        "S04-F9: Hop-1 contact sync must be in base_trusted_keys"
    );
    assert!(
        !independently_pinned.contains(&pk_contact),
        "S04-F9: transitive Hop-1 contact sync must NOT enter independently_pinned_creator_keys"
    );
}

#[tokio::test]
async fn test_s04_f8_hop2_contact_trusted_until_bridge_marked_known_offender() {
    let env = TwoPartyEnv::new("s04-f8-bridge");
    let retain_q = encode_quarter(2035, 4).unwrap();
    let sk_bridge = SigningKey::from_bytes(&[183u8; 32]);
    let pk_bridge = sk_bridge.verifying_key().to_bytes();
    let url_bridge = "https://hop2-via-offender.example/sync.php";
    let read_bridge = "https://hop2-via-offender.example/d";

    let manifest = make_manifest_from_entries(
        retain_q,
        vec![sync_client::signed_server_entry_for_test(
            url_bridge,
            read_bridge,
            &sk_bridge,
            pk_bridge,
            NominatedBy::Cosigner(0),
        )],
    );

    let mut lc = InternalLifecycleState::default();
    let p_bridge =
        make_signed_probe_for_test(&sk_bridge, &sk_bridge, url_bridge, read_bridge, retain_q);
    lc.l2_probe_cache
        .insert(p_bridge.lock_pub.clone(), p_bridge);

    let alice_did = ACTORS.alice.identity.user_id.clone();
    let dave_did = ACTORS.david.identity.user_id.clone();
    let mut book = crate::models::FrontendAddressBook::default();
    book.contacts.insert(
        dave_did.clone(),
        crate::models::FrontendContact {
            did: dave_did.clone(),
            profile: crate::models::FrontendUserProfile::default(),
            tags: vec![],
            added_at: "2026-01-01T00:00:00Z".to_string(),
            notes: None,
            trust_level: None,
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![humoco_market::DropDescriptor {
                write_url: url_bridge.to_string(),
                read_url: read_bridge.to_string(),
                slot_id: None,
                drop_pub: hex::encode(pk_bridge),
            }
            .into()],
            cosigner_veto_pub: None,
        },
    );

    let bob_can = canonicalize_did(&env.bob_id).unwrap();
    let alice_can = canonicalize_did(&alice_did).unwrap();
    let dave_can = canonicalize_did(&dave_did).unwrap();
    let mut reg =
        humoco_wot::TrustRegister::new(&bob_can, humoco_wot::WotPolicy::default()).unwrap();
    reg.set_contact_trust(&alice_can, 2, 2, 1_760_000_000)
        .unwrap();
    let mut alice_reg =
        humoco_wot::TrustRegister::new(&alice_can, humoco_wot::WotPolicy::default()).unwrap();
    alice_reg
        .set_contact_trust(&dave_can, 2, 2, 1_760_000_000)
        .unwrap();
    let alice_signer = crate::state::DidWotSigner::from_identity(&ACTORS.alice.identity);
    alice_reg
        .ensure_own_list_signed(&alice_signer, 1_760_000_000)
        .unwrap();
    let signed = alice_reg
        .own_signed_list
        .as_ref()
        .expect("ensure_own_list_signed must populate own_signed_list")
        .clone();
    reg.raw_list_store.insert(alice_can, signed);
    reg.invalidate_graph_cache();

    {
        let s = env.state_bob.service.lock().unwrap();
        env.state_bob
            .write_cache_slot_for_service(&s, |c| &mut c.contacts, Some(book));
        env.state_bob
            .write_cache_slot_for_service(&s, |c| &mut c.wot, Some(reg));
    }

    let policy = SecurityPolicy::default();
    let client = sync_client::create_sync_http_client();

    // Positive baseline: before Alice is marked KnownOffender, Hop-2 Dave IS trusted
    let (trusted_clean, _) = resolve_trusted_lock_keys(
        &env.state_bob,
        &env.bob_session,
        &policy,
        &lc,
        &client,
        Some(&alice_did),
        Some(&manifest),
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        trusted_clean.contains(&pk_bridge),
        "Positive baseline: Hop-2 Dave via non-offender Alice must be trusted"
    );

    // Mark Alice as KnownOffender in Bob's proof_store -> Hop-2 bridge MUST be severed
    {
        let mut s = env.state_bob.service.lock().unwrap();
        let bob_uid = s.with_wallet(|w| w.get_user_id().to_string()).unwrap();
        let (wallet, _) = s.get_unlocked_mut_for_test();
        wallet.proof_store.proofs.insert(
            "proof-s04-f8".to_string(),
            ProofStoreEntry {
                proof: ProofOfDoubleSpend {
                    proof_id: "proof-s04-f8".to_string(),
                    offender_id: alice_did.clone(),
                    fork_point_prev_hash: "00".repeat(32),
                    ds_tag: "11".repeat(32),
                    conflicting_transactions: Vec::new(),
                    fingerprints: Vec::new(),
                    relay_evidence: None,
                    deletable_at: "2099-01-01T00:00:00Z".to_string(),
                    reporter_id: bob_uid,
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
            },
        );
    }

    let (trusted_after_offense, _) = resolve_trusted_lock_keys(
        &env.state_bob,
        &env.bob_session,
        &policy,
        &lc,
        &client,
        Some(&alice_did),
        Some(&manifest),
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        !trusted_after_offense.contains(&pk_bridge),
        "S04-F8: Hop-2 contact reachable only via KnownOffender bridge must NOT be trusted"
    );
}

fn configure_live_probe(
    state: &AppState,
    sk: &SigningKey,
    port: u16,
    retain_q: u16,
    pow_base_bits: u32,
) {
    let mut lc = InternalLifecycleState::default();
    let mut probe = make_signed_probe_for_test(
        sk,
        sk,
        &format!("http://127.0.0.1:{}/sync.php", port),
        &format!("http://127.0.0.1:{}/d", port),
        retain_q,
    );
    probe.pow_base_bits = pow_base_bits;
    lc.l2_probe_cache.insert(probe.lock_pub.clone(), probe);
    state.set_cached_internal_lifecycle(Some(lc));
}

#[tokio::test]
async fn test_s04_f1_precommit_rejects_wrong_recipient_nonce() {
    let retain_q = encode_quarter(2035, 4).unwrap();

    // Positive baseline: matching recipient_nonce yields CleanQuorum
    let mut env_ok = TwoPartyEnv::new("s04-f1-nonce-ok");
    let sk_ok = SigningKey::from_bytes(&[190u8; 32]);
    let srv_ok = spawn_first_write_server(sk_ok.clone(), retain_q).await;
    let anchor_ok = env_ok.register_rev1_anchor(
        &[192u8; 32],
        retain_q,
        1,
        &[(&sk_ok, &sk_ok, srv_ok.port, NominatedBy::Creator)],
        vec![],
    );
    let (_, lid_ok) = env_ok.issue_voucher("50", Some(anchor_ok));
    let bundle_ok = env_ok.send_sources_to(&env_ok.bob_id.clone(), &[(&lid_ok, "20")]);
    configure_live_probe(&env_ok.state_bob, &sk_ok, srv_ok.port, retain_q, 18);
    let res_ok = verify_bundle_l2_precommit(
        &env_ok.state_bob,
        &env_ok.bob_session,
        &bundle_ok,
        Some(env_ok.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(res_ok, PrecommitL2Verification::CleanQuorum { .. }),
        "Positive baseline: matching recipient_nonce must yield CleanQuorum, got {:?}",
        res_ok
    );

    // Wrong nonce MUST NOT yield CleanQuorum
    let mut env_bad = TwoPartyEnv::new("s04-f1-nonce-bad");
    let sk_bad = SigningKey::from_bytes(&[191u8; 32]);
    let srv_bad = spawn_wrong_nonce_first_write_server(sk_bad.clone(), retain_q).await;
    let anchor_bad = env_bad.register_rev1_anchor(
        &[192u8; 32],
        retain_q,
        1,
        &[(&sk_bad, &sk_bad, srv_bad.port, NominatedBy::Creator)],
        vec![],
    );
    let (_, lid_bad) = env_bad.issue_voucher("50", Some(anchor_bad));
    let bundle_bad = env_bad.send_sources_to(&env_bad.bob_id.clone(), &[(&lid_bad, "20")]);
    configure_live_probe(&env_bad.state_bob, &sk_bad, srv_bad.port, retain_q, 18);
    let res_bad = verify_bundle_l2_precommit(
        &env_bad.state_bob,
        &env_bad.bob_session,
        &bundle_bad,
        Some(env_bad.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(res_bad, PrecommitL2Verification::RetryLater { .. }),
        "S04-F1: wrong recipient_nonce must return RetryLater, got {:?}",
        res_bad
    );
}

#[tokio::test]
async fn test_s04_f1_precommit_rejects_revoked_server_receipt() {
    let mut env = TwoPartyEnv::new("s04-f1-revoked");
    let retain_q = encode_quarter(2035, 4).unwrap();
    let sk1 = SigningKey::from_bytes(&[193u8; 32]);
    let srv1 = spawn_first_write_server(sk1.clone(), retain_q).await;
    let anchor_id = env.register_rev1_anchor(
        &[194u8; 32],
        retain_q,
        1,
        &[(&sk1, &sk1, srv1.port, NominatedBy::Creator)],
        vec![],
    );
    let (_, lid_clean) = env.issue_voucher("50", Some(anchor_id));
    let (_, lid_revoked) = env.issue_voucher("50", Some(anchor_id));
    let bundle_clean = env.send_sources_to(&env.bob_id.clone(), &[(&lid_clean, "15")]);
    let bundle_revoked = env.send_sources_to(&env.bob_id.clone(), &[(&lid_revoked, "10")]);
    configure_live_probe(&env.state_bob, &sk1, srv1.port, retain_q, 18);

    // Positive baseline: non-revoked server yields CleanQuorum
    let ok_res = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &bundle_clean,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(ok_res, PrecommitL2Verification::CleanQuorum { .. }),
        "Positive baseline before revocation must yield CleanQuorum, got {:?}",
        ok_res
    );

    // Revoke server lock_pub -> valid FirstWrite receipt MUST return RetryLater
    {
        let mut offenders = humoco_wot::ServerOffenderList::new();
        offenders
            .revoked_lock_pubs
            .insert(sk1.verifying_key().to_bytes());
        let s = env.state_bob.service.lock().unwrap();
        env.state_bob.write_cache_slot_for_service(
            &s,
            |c| &mut c.server_offenders,
            Some(offenders),
        );
    }
    let revoked_res = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &bundle_revoked,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(revoked_res, PrecommitL2Verification::RetryLater { .. }),
        "S04-F1: revoked server receipt must return RetryLater, got {:?}",
        revoked_res
    );
}

#[tokio::test]
async fn test_s04_f1_precommit_verifies_historical_default_pow_conflict_despite_higher_live_pow() {
    let mut env = TwoPartyEnv::new("s04-f1-pow");
    let retain_q = encode_quarter(2035, 4).unwrap();
    let sk1 = SigningKey::from_bytes(&[195u8; 32]);
    let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p1 = l1.local_addr().unwrap().port();
    let anchor_id = env.register_rev1_anchor(
        &[196u8; 32],
        retain_q,
        1,
        &[(&sk1, &sk1, p1, NominatedBy::Creator)],
        vec![],
    );
    let (_, lid) = env.issue_voucher("50", Some(anchor_id));
    let valid_comp = build_competing_lock_entry(
        env.dir_alice.path(),
        &env.svc_alice,
        env.pw,
        &env.standards,
        &lid,
        &ACTORS.charlie,
        "20",
    );
    let bundle_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);
    let srv1 = spawn_conflict_on_listener(l1, sk1.clone(), retain_q, valid_comp);
    assert_eq!(srv1.port, p1);
    configure_live_probe(&env.state_bob, &sk1, p1, retain_q, 18);

    let res_conflict = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &bundle_bytes,
        Some(env.pw),
    )
    .await
    .unwrap();
    match res_conflict {
        PrecommitL2Verification::ConflictDetected {
            competing_entries, ..
        } => {
            assert_eq!(competing_entries.len(), 1);
            assert_eq!(competing_entries[0].1, DEFAULT_LOCK_POW_BASE_BITS);
        }
        other => panic!(
            "S04-F1: expected ConflictDetected with DEFAULT_LOCK_POW_BASE_BITS despite live PoW=18, got {:?}",
            other
        ),
    }
}

#[tokio::test]
async fn test_s04_f3_live_equivocation_revokes_admin_sibling_before_checkout_evaluation() {
    let mut env = TwoPartyEnv::new("s04-f3-equiv");
    let admin_sk = SigningKey::from_bytes(&[201u8; 32]);
    let sk_lock1 = SigningKey::from_bytes(&[202u8; 32]);
    let sk_lock2 = SigningKey::from_bytes(&[203u8; 32]);
    let sk_lock3 = SigningKey::from_bytes(&[205u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();

    // N=3, Q=2: Server 1 & sibling Server 2 share admin_pub A; Server 3 has independent admin_pub B.
    let srv1 = spawn_equivocating_first_write_server(sk_lock1.clone(), retain_q).await;
    let srv2 = spawn_first_write_server(sk_lock2.clone(), retain_q).await;
    let srv3 = spawn_first_write_server(sk_lock3.clone(), retain_q).await;

    let anchor_id = env.register_rev1_anchor(
        &[204u8; 32],
        retain_q,
        2,
        &[
            (&admin_sk, &sk_lock1, srv1.port, NominatedBy::Cosigner(0)),
            (&admin_sk, &sk_lock2, srv2.port, NominatedBy::Cosigner(0)),
            (&sk_lock3, &sk_lock3, srv3.port, NominatedBy::Cosigner(0)),
        ],
        vec![[9u8; 32]],
    );
    let (_, lid) = env.issue_voucher("50", Some(anchor_id));
    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);

    trust_servers_in_bob_state(
        &env.state_bob,
        retain_q,
        &[
            (srv1.port, &admin_sk, &sk_lock1),
            (srv2.port, &admin_sk, &sk_lock2),
            (srv3.port, &sk_lock3, &sk_lock3),
        ],
    );

    let res = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "pos-equiv-sibling",
        &transfer_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(!res.newly_committed);
    assert!(
        res.verdict.outcome.starts_with("Yellow:"),
        "S04-F3: pruning equivocating admin_pub sibling must drop trusted count below N-Q+1=2 -> Yellow, got {}",
        res.verdict.outcome
    );
    assert!(res.verdict.requires_merchant_approval);
    assert!(!res.verdict.is_goods_release_authorized);

    let offenders = {
        let mut s = env.state_bob.service.lock().unwrap();
        env.state_bob
            .get_or_load_server_offender_list(&mut s, Some(env.pw))
            .unwrap()
    };
    assert!(
        crate::l2_lifecycle::is_server_key_revoked(
            &offenders,
            &sk_lock2.verifying_key().to_bytes(),
            Some(&admin_sk.verifying_key().to_bytes()),
        ),
        "S04-F3: ADR-10 equivocation must revoke shared admin_pub so sibling lock_pub2 is banned"
    );
}

#[tokio::test]
async fn test_s04_f6_inline_less_409_epoch_frozen_triggers_discovery() {
    let mut env = TwoPartyEnv::new("s04-f6-disc");
    let sk1 = SigningKey::from_bytes(&[211u8; 32]);
    let sk2 = SigningKey::from_bytes(&[212u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv2 = spawn_first_write_server_rev(sk2.clone(), retain_q, 2).await;
    let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p1 = l1.local_addr().unwrap().port();

    let anchor_nonce = [213u8; 32];
    let (rev1, rev2, anchor_id, tickets) = make_rev1_to_rev2_migration(
        &env.svc_alice,
        &anchor_nonce,
        retain_q,
        &sk1,
        p1,
        &sk2,
        srv2.port,
    );
    env.svc_alice
        .register_l2_anchor_template_with_nonce(rev1, tickets, Some(&anchor_nonce), Some(env.pw))
        .unwrap();
    let (_, lid) = env.issue_voucher("50", Some(anchor_id));
    let bundle_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "20")]);

    let srv1 = spawn_http_status_on_listener(
        l1,
        "HTTP/1.1 409 Conflict",
        r#"{"error":"epoch_frozen"}"#.to_string(),
    );
    assert_eq!(srv1.port, p1);
    let srv_disc =
        spawn_manifest_discovery_server(anchor_id, serde_json::to_vec(&rev2).unwrap()).await;

    let mut policy = SecurityPolicy::default();
    policy.public_syncs.push(crate::settings::StoredPublicSync {
        write_url: format!("http://127.0.0.1:{}/sync.php", srv_disc.port),
        read_url: format!("http://127.0.0.1:{}/d", srv_disc.port),
        drop_pub: "cc".repeat(32),
        register_url: None,
        access_pubkey: "dd".repeat(32),
        enabled: true,
        authorized_channels: vec!["lock".into()],
        status: "active".into(),
        sunset_at: None,
        revocation_reason: None,
        replacement: None,
        ..Default::default()
    });
    env.state_bob.set_cached_security_policy(Some(policy));

    let upgraded = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &bundle_bytes,
        Some(env.pw),
    )
    .await
    .unwrap();
    assert!(
        matches!(upgraded, PrecommitL2Verification::CleanQuorum { .. }),
        "S04-F6: inline-less 409 epoch_frozen must trigger discovery and succeed on Rev 2, got {:?}",
        upgraded
    );

    let stored_rev = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| {
            w.profile
                .l2_anchor_manifests
                .get(&hex::encode(anchor_id))
                .map(|m| m.revision)
        })
        .unwrap();
    assert_eq!(stored_rev, Some(2));
}

#[tokio::test]
async fn test_s04_q2_checkout_bundle_degrades_to_yellow_when_manifest_missing_and_allows_offline_commit(
) {
    let mut env = TwoPartyEnv::new("s04-q2-missing");
    let (voucher, lid) = env.issue_voucher("40", Some([0xD4u8; 32]));
    let bundle_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "15")]);

    let completion = checkout_bundle(
        &env.state_bob,
        &env.bob_session,
        "purchase-s04-q2-missing-manifest",
        &bundle_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .expect("missing manifest must degrade gracefully to Yellow, not hard-fail");

    assert!(!completion.newly_committed);
    assert!(!completion.is_replay);
    assert_eq!(
        completion.verdict.outcome,
        "Yellow:Protection committee manifest unavailable (offline/unreachable); manual trust approval required"
    );
    assert!(completion.verdict.requires_merchant_approval);
    assert!(!completion.verdict.can_release_goods_automatically);
    let payload = completion
        .receive_payload
        .as_ref()
        .expect("Yellow missing-manifest checkout must return receive_payload");
    assert_eq!(payload.newly_committed, Some(false));
    assert_eq!(payload.involved_vouchers.len(), 1);

    let recv = crate::services::transfer_service::receive_bundle_impl(
        None,
        bundle_bytes,
        env.standards.clone(),
        Some(env.pw.to_string()),
        false,
        Some(crate::models::ReceiveCommitMode::ForceTrustOffline),
        None,
        &env.state_bob,
    )
    .await
    .expect("ForceTrustOffline must commit anchored voucher even without manifest");

    assert_eq!(recv.newly_committed, Some(true));
    let active_count = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| {
            w.voucher_store
                .vouchers
                .values()
                .filter(|inst| {
                    inst.voucher.voucher_id == voucher.voucher_id
                        && matches!(inst.status, VoucherStatus::Active)
                })
                .count()
        })
        .unwrap();
    assert_eq!(active_count, 1);
}

#[tokio::test]
async fn plan04_phase_b_410_creator_redeem_yields_yellow_without_discovery_and_breaks_post_loop() {
    let mut env = TwoPartyEnv::new("plan04-phase-b-410");
    let sk1 = SigningKey::from_bytes(&[141u8; 32]);
    let g_mig_sk = SigningKey::from_bytes(&[142u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();

    // Creator (Alice) uses her own guarantor-nominated 1/1 committee pointing at a `410 retention_expired` server.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let _srv_410 = spawn_http_status_on_listener(
        listener,
        "HTTP/1.1 410 Gone",
        r#"{"error":"retention_expired"}"#.to_string(),
    );

    let disc_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let disc_hits_srv = std::sync::Arc::clone(&disc_hits);
    let disc_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let disc_port = disc_listener.local_addr().unwrap().port();
    let _disc_srv = tokio::spawn(async move {
        while let Ok((mut stream, _)) = disc_listener.accept().await {
            disc_hits_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf).await;
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });

    let anchor_nonce = b"plan04-410-anchor";
    let creator_mig_pub = env
        .svc_alice
        .with_wallet_and_identity(|_, id| {
            l2_gateway::derive_anchor_mig_signing_key(id, anchor_nonce)
        })
        .unwrap()
        .unwrap()
        .verifying_key()
        .to_bytes();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![test_utils::signed_server_entry(
            format!("http://127.0.0.1:{port}/sync.php"),
            format!("http://127.0.0.1:{port}/d"),
            &sk1,
            sk1.verifying_key().to_bytes(),
            NominatedBy::Cosigner(0),
        )],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs: vec![g_mig_sk.verifying_key().to_bytes()],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    let anchor_id = manifest.rev1_anchor_id().unwrap();
    let mut ticket = GenesisTicket {
        anchor_id,
        retain_until_quarter: retain_q,
        issued_at: 1_760_000_000,
        lock_pub: sk1.verifying_key().to_bytes(),
        bound_root_slot: None,
        sig: [0; 64],
    };
    ticket.sig = sk1.sign(&ticket.digest()).to_bytes();
    env.svc_alice
        .register_l2_anchor_template_with_nonce(
            manifest.clone(),
            vec![ticket],
            Some(anchor_nonce),
            Some(env.pw),
        )
        .unwrap();

    // Configure discovery server on Alice & register guarantor trust on Alice so LÜCKE-03 passes.
    let mut policy = SecurityPolicy::default();
    policy.public_syncs.push(crate::settings::StoredPublicSync {
        write_url: format!("http://127.0.0.1:{disc_port}/sync.php"),
        read_url: format!("http://127.0.0.1:{disc_port}/d"),
        drop_pub: "aa".repeat(32),
        register_url: None,
        access_pubkey: "bb".repeat(32),
        enabled: true,
        authorized_channels: vec!["lock".into()],
        status: "active".into(),
        sunset_at: None,
        revocation_reason: None,
        replacement: None,
        ..Default::default()
    });
    let mut lc = crate::settings::InternalLifecycleState::default();
    let probe = make_signed_probe_for_test(
        &sk1,
        &sk1,
        &format!("http://127.0.0.1:{port}/sync.php"),
        &format!("http://127.0.0.1:{port}/d"),
        retain_q,
    );
    lc.l2_probe_cache.insert(probe.lock_pub.clone(), probe);

    let alice_recv_dir = TempDirGuard::new("plan04-alice-recv");
    let state_alice = AppState::new({
        let (svc, _) = test_utils::setup_service_with_profile(
            alice_recv_dir.path(),
            &ACTORS.alice,
            "AliceRecv",
            env.pw,
        );
        svc
    });
    let alice_session = crate::session::SessionToken {
        generation: state_alice
            .session_generation
            .load(std::sync::atomic::Ordering::SeqCst),
        owner_did: env.alice_id.clone(),
    };
    state_alice.set_cached_security_policy(Some(policy));
    state_alice.set_cached_internal_lifecycle(Some(lc));
    {
        let mut s = state_alice.lock_service().unwrap();
        s.unlock_session(env.pw, 600).unwrap();
    }

    // Mint anchored voucher under Alice, transfer -> Bob (offline/trust), Bob creates creator `redeem` back to Alice.
    let (_, lid) = env.issue_voucher("60", Some(anchor_id));
    let to_bob = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "60")]);
    {
        let mut s = env.state_bob.service.lock().unwrap();
        s.receive_bundle(&to_bob, &env.standards, None, Some(env.pw), true)
            .unwrap();
    }
    let alice_id = env.alice_id.clone();
    let (redeem_bytes, _redeem_v) = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, bob_id_ref| {
            let v_bob = w.voucher_store.vouchers.values().next().unwrap().voucher.clone();
            let bob_eph = w.rederive_secret_seed(&v_bob, bob_id_ref).unwrap();
            let (redeemed_v, _) = v_bob
                .create_redeem_transaction(
                    &human_money_core::test_utils::REGULAR_TEST_STANDARD.0,
                    &bob_id_ref.user_id,
                    &bob_id_ref.signing_key,
                    &bob_eph,
                    &alice_id,
                    "60",
                    Some(false),
                )
                .unwrap();
            let mut causal = std::collections::BTreeMap::new();
            let tx = redeemed_v.transactions.last().unwrap();
            causal.insert(
                tx.t_id.clone(),
                human_money_core::services::l2_causality::create_output_proof(&redeemed_v, &bob_eph)
                    .unwrap(),
            );
            let opened_to_bob = human_money_core::services::bundle_processor::open_and_verify_bundle(
                bob_id_ref, &to_bob,
            )
            .unwrap();
            for (k, v) in opened_to_bob.causal_outputs {
                causal.entry(k).or_insert(v);
            }
            let (bytes, _) =
                human_money_core::services::bundle_processor::create_and_encrypt_bundle_with_sync_locks(
                    bob_id_ref,
                    vec![redeemed_v.clone()],
                    &alice_id,
                    None,
                    vec![],
                    vec![],
                    None,
                    causal,
                    opened_to_bob.anchor_manifests,
                    opened_to_bob.genesis_tickets,
                    opened_to_bob.root_mig_sigs,
                    opened_to_bob.quorum_certificates,
                    None,
                    None,
                )
                .unwrap();
            (bytes, redeemed_v)
        })
        .unwrap();

    // Seed manifest into state_alice so precommit & checkout know it cleanly
    state_alice
        .lock_service()
        .unwrap()
        .update_l2_anchor_manifest(manifest, Some(env.pw))
        .unwrap();

    // 1. Standard checkout against `410 retention_expired` MUST yield uncommitted Yellow + any_past_l2_retention = true + 0 discovery hits!
    let comp = checkout_bundle(
        &state_alice,
        &alice_session,
        "p-410-redeem",
        &redeem_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .expect("410 clock-skew on creator redeem must degrade cleanly to Yellow");
    assert!(!comp.newly_committed);
    assert_eq!(
        comp.verdict.outcome,
        "Yellow:L2ServerRetentionExpiredNeedsManualApproval"
    );
    assert!(!comp.verdict.is_goods_release_authorized);
    let payload = comp
        .receive_payload
        .expect("Yellow checkout returns payload");
    assert!(
        payload.any_past_l2_retention,
        "410 retention_expired creator redeem must flag any_past_l2_retention"
    );
    assert_eq!(
        disc_hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "410 retention_expired must NOT trigger manifest discovery cascade"
    );

    // 2. PoST precommit against `410 retention_expired` MUST return PastRetentionNeedsManualReview (never RetryLater or CleanQuorum!)
    let pre = verify_bundle_l2_precommit(&state_alice, &alice_session, &redeem_bytes, Some(env.pw))
        .await
        .expect("PoST precommit on 410 creator redeem must succeed");
    assert!(
        matches!(
            pre,
            PrecommitL2Verification::PastRetentionNeedsManualReview { .. }
        ),
        "PoST precommit must break RetryLater loop via PastRetentionNeedsManualReview, got {:?}",
        pre
    );
}

async fn setup_phase_b_2of3_quorum_with_single_410() -> (
    TwoPartyEnv,
    TempDirGuard,
    AppState,
    crate::session::SessionToken,
    Vec<u8>,
    MockServerHandle,
    MockServerHandle,
    MockServerHandle,
) {
    let mut env = TwoPartyEnv::new("plan04-phase-b-2of3-410");
    let sk1 = SigningKey::from_bytes(&[143u8; 32]);
    let sk2 = SigningKey::from_bytes(&[144u8; 32]);
    let sk3 = SigningKey::from_bytes(&[146u8; 32]);
    let g1_mig_sk = SigningKey::from_bytes(&[145u8; 32]);
    let g2_mig_sk = SigningKey::from_bytes(&[147u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();

    let srv1_ok = spawn_first_write_server(sk1.clone(), retain_q).await;
    let srv2_ok = spawn_first_write_server(sk2.clone(), retain_q).await;
    let listener3 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port3 = listener3.local_addr().unwrap().port();
    let srv3_410 = spawn_http_status_on_listener(
        listener3,
        "HTTP/1.1 410 Gone",
        r#"{"error":"retention_expired"}"#.to_string(),
    );

    let anchor_nonce = b"plan04-2of3-410";
    let creator_mig_pub = env
        .svc_alice
        .with_wallet_and_identity(|_, id| {
            l2_gateway::derive_anchor_mig_signing_key(id, anchor_nonce)
        })
        .unwrap()
        .unwrap()
        .verifying_key()
        .to_bytes();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 2,
        servers: vec![
            test_utils::signed_server_entry(
                format!("http://127.0.0.1:{}/sync.php", srv1_ok.port),
                format!("http://127.0.0.1:{}/d", srv1_ok.port),
                &sk1,
                sk1.verifying_key().to_bytes(),
                NominatedBy::Cosigner(0),
            ),
            test_utils::signed_server_entry(
                format!("http://127.0.0.1:{}/sync.php", srv2_ok.port),
                format!("http://127.0.0.1:{}/d", srv2_ok.port),
                &sk2,
                sk2.verifying_key().to_bytes(),
                NominatedBy::Cosigner(1),
            ),
            test_utils::signed_server_entry(
                format!("http://127.0.0.1:{port3}/sync.php"),
                format!("http://127.0.0.1:{port3}/d"),
                &sk3,
                sk3.verifying_key().to_bytes(),
                NominatedBy::Creator,
            ),
        ],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs: vec![
                g1_mig_sk.verifying_key().to_bytes(),
                g2_mig_sk.verifying_key().to_bytes(),
            ],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    let anchor_id = manifest.rev1_anchor_id().unwrap();
    let tickets: Vec<GenesisTicket> = [&sk1, &sk2, &sk3]
        .into_iter()
        .map(|sk| {
            let mut t = GenesisTicket {
                anchor_id,
                retain_until_quarter: retain_q,
                issued_at: 1_760_000_000,
                lock_pub: sk.verifying_key().to_bytes(),
                bound_root_slot: None,
                sig: [0; 64],
            };
            t.sig = sk.sign(&t.digest()).to_bytes();
            t
        })
        .collect();
    env.svc_alice
        .register_l2_anchor_template_with_nonce(
            manifest.clone(),
            tickets,
            Some(anchor_nonce),
            Some(env.pw),
        )
        .unwrap();

    let mut policy = SecurityPolicy::default();
    let mut lc = crate::settings::InternalLifecycleState::default();
    for (sk, port) in [(&sk1, srv1_ok.port), (&sk2, srv2_ok.port), (&sk3, port3)] {
        let probe = make_signed_probe_for_test(
            sk,
            sk,
            &format!("http://127.0.0.1:{port}/sync.php"),
            &format!("http://127.0.0.1:{port}/d"),
            retain_q,
        );
        lc.l2_probe_cache.insert(probe.lock_pub.clone(), probe);
        policy.public_syncs.push(crate::settings::StoredPublicSync {
            write_url: format!("http://127.0.0.1:{port}/sync.php"),
            read_url: format!("http://127.0.0.1:{port}/d"),
            drop_pub: hex::encode(sk.verifying_key().as_bytes()),
            register_url: None,
            access_pubkey: "bb".repeat(32),
            enabled: true,
            authorized_channels: vec!["lock".into()],
            status: "active".into(),
            sunset_at: None,
            revocation_reason: None,
            replacement: None,
            ..Default::default()
        });
    }

    let alice_recv_dir = TempDirGuard::new("plan04-alice-recv-2of3-410");
    let state_alice = AppState::new({
        let (svc, _) = test_utils::setup_service_with_profile(
            alice_recv_dir.path(),
            &ACTORS.alice,
            "AliceRecv",
            env.pw,
        );
        svc
    });
    let alice_session = crate::session::SessionToken {
        generation: state_alice
            .session_generation
            .load(std::sync::atomic::Ordering::SeqCst),
        owner_did: env.alice_id.clone(),
    };
    state_alice.set_cached_security_policy(Some(policy));
    state_alice.set_cached_internal_lifecycle(Some(lc));
    {
        let mut s = state_alice.lock_service().unwrap();
        s.unlock_session(env.pw, 600).unwrap();
        s.update_l2_anchor_manifest(manifest, Some(env.pw)).unwrap();
    }

    let (_, lid) = env.issue_voucher("60", Some(anchor_id));
    let to_bob = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "60")]);
    {
        let mut s = env.state_bob.service.lock().unwrap();
        s.receive_bundle(&to_bob, &env.standards, None, Some(env.pw), true)
            .unwrap();
    }
    let alice_id = env.alice_id.clone();
    let (redeem_bytes, _) = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, bob_id_ref| {
            let v_bob = w
                .voucher_store
                .vouchers
                .values()
                .next()
                .unwrap()
                .voucher
                .clone();
            let bob_eph = w.rederive_secret_seed(&v_bob, bob_id_ref).unwrap();
            let (redeemed_v, _) = v_bob
                .create_redeem_transaction(
                    &human_money_core::test_utils::REGULAR_TEST_STANDARD.0,
                    &bob_id_ref.user_id,
                    &bob_id_ref.signing_key,
                    &bob_eph,
                    &alice_id,
                    "60",
                    Some(false),
                )
                .unwrap();
            let mut causal = std::collections::BTreeMap::new();
            let tx = redeemed_v.transactions.last().unwrap();
            causal.insert(
                tx.t_id.clone(),
                human_money_core::services::l2_causality::create_output_proof(
                    &redeemed_v,
                    &bob_eph,
                )
                .unwrap(),
            );
            let opened_to_bob =
                human_money_core::services::bundle_processor::open_and_verify_bundle(
                    bob_id_ref, &to_bob,
                )
                .unwrap();
            for (k, v) in opened_to_bob.causal_outputs {
                causal.entry(k).or_insert(v);
            }
            human_money_core::services::bundle_processor::create_and_encrypt_bundle_with_sync_locks(
                bob_id_ref,
                vec![redeemed_v],
                &alice_id,
                None,
                vec![],
                vec![],
                None,
                causal,
                opened_to_bob.anchor_manifests,
                opened_to_bob.genesis_tickets,
                opened_to_bob.root_mig_sigs,
                opened_to_bob.quorum_certificates,
                None,
                None,
            )
            .unwrap()
        })
        .unwrap();

    (
        env,
        alice_recv_dir,
        state_alice,
        alice_session,
        redeem_bytes,
        srv1_ok,
        srv2_ok,
        srv3_410,
    )
}

#[tokio::test]
async fn plan04_phase_b_2of3_quorum_beats_single_410_and_remains_confirmed() {
    let (
        env,
        _alice_recv_dir,
        state_alice,
        alice_session,
        redeem_bytes,
        srv1_ok,
        srv2_ok,
        srv3_410,
    ) = setup_phase_b_2of3_quorum_with_single_410().await;

    // Precommit MUST stay CleanQuorum (not PastRetentionNeedsManualReview) because threshold 2 is met by srv1+srv2!
    let pre = verify_bundle_l2_precommit(&state_alice, &alice_session, &redeem_bytes, Some(env.pw))
        .await
        .expect("2-of-3 precommit with 2 OK + 1 410 must succeed");
    assert!(
        matches!(pre, PrecommitL2Verification::CleanQuorum { .. }),
        "valid 2-of-3 quorum must stay CleanQuorum despite third server returning 410, got {:?}",
        pre
    );

    // Checkout MUST commit Green Confirmed (not downgraded to Yellow by the single 410)!
    let comp = checkout_bundle(
        &state_alice,
        &alice_session,
        "p-2of3-410",
        &redeem_bytes,
        &env.standards,
        false,
        Some(env.pw),
    )
    .await
    .expect("2-of-3 checkout with valid FirstWrite + single 410 must succeed");
    assert!(
        comp.newly_committed,
        "valid Green quorum must commit even if another server returns 410"
    );
    assert_eq!(comp.verdict.outcome, "Confirmed");
    assert!(comp.verdict.is_goods_release_authorized);
    drop((srv1_ok, srv2_ok, srv3_410));
}

#[test]
fn ws7_summarize_marks_non_expired_l2_past_retention_without_expired_redeem() {
    let dir = TempDirGuard::new("ws7_past_retention_summary");
    let pw = "pw-ws7-summary";
    let (mut svc, _) = test_utils::setup_service_with_profile(&dir.0, &ACTORS.bob, "Bob", pw);
    svc.unlock_session(pw, 600).unwrap();

    let s1_sk = SigningKey::from_bytes(&[91u8; 32]);
    let creator_sk = SigningKey::from_bytes(&[92u8; 32]);
    let old_q = encode_quarter(2020, 1).unwrap();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![sync_client::signed_server_entry_for_test(
            "https://s1.example/sync.php",
            "https://s1.example/d",
            &s1_sk,
            s1_sk.verifying_key().to_bytes(),
            NominatedBy::Creator,
        )],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub: creator_sk.verifying_key().to_bytes(),
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_577_836_800_000,
        retain_until_quarter: old_q,
    };
    let aid = manifest.rev1_anchor_id().unwrap();

    let std_toml = test_utils::REGULAR_TEST_STANDARD_TOML.clone();
    let mut standards = HashMap::new();
    standards.insert("test".to_string(), std_toml.clone());
    let alice_profile = svc.with_wallet(|w| w.profile.to_public_profile()).unwrap();
    let v_l2 = svc
        .create_new_voucher(
            &std_toml,
            NewVoucherData {
                validity_duration: Some("P1Y".to_string()),
                non_redeemable_test_voucher: false,
                nominal_value: ValueDefinition {
                    amount: "10".into(),
                    unit: "FT".into(),
                    ..Default::default()
                },
                collateral: None,
                creator_profile: alice_profile.clone(),
                layer2_anchor: Some(aid),
                required_signatures: Default::default(),
            },
            Some(pw),
        )
        .unwrap();
    let v_offline = svc
        .create_new_voucher(
            &std_toml,
            NewVoucherData {
                validity_duration: Some("P1Y".to_string()),
                non_redeemable_test_voucher: false,
                nominal_value: ValueDefinition {
                    amount: "5".into(),
                    unit: "FT".into(),
                    ..Default::default()
                },
                collateral: None,
                creator_profile: alice_profile,
                layer2_anchor: None,
                required_signatures: Default::default(),
            },
            Some(pw),
        )
        .unwrap();

    let (exp_off, days_off, past_off) =
        summarize_bundle_redeem_and_retention(&mut svc, &[v_offline], |_| None, false);
    assert!(!exp_off && days_off == 0 && !past_off);

    let (has_exp, max_days, past_ret) = summarize_bundle_redeem_and_retention(
        &mut svc,
        &[v_l2],
        |a| (a == &aid).then_some(&manifest),
        false,
    );
    assert!(
        !has_exp && max_days == 0,
        "non-expired non-redeem voucher must not set has_expired_redeem"
    );
    assert!(
        past_ret,
        "non-expired L2 voucher past retain_until_quarter+30d must set any_past_l2_retention"
    );
}

#[test]
fn test_checkout_hop0_catchup_prioritizes_verified_profile_qc_over_forged_bundle_qc() {
    let mut env = TwoPartyEnv::new("checkout_hop0_profile_qc_priority");
    let s1_sk = SigningKey::from_bytes(&[93u8; 32]);
    let creator_mig_sk = SigningKey::from_bytes(&[94u8; 32]);
    let future_q = encode_quarter(2035, 4).unwrap();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![sync_client::signed_server_entry_for_test(
            "https://s1.example/sync.php",
            "https://s1.example/d",
            &s1_sk,
            s1_sk.verifying_key().to_bytes(),
            NominatedBy::Creator,
        )],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub: creator_mig_sk.verifying_key().to_bytes(),
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: future_q,
    };
    let aid = manifest.rev1_anchor_id().unwrap();
    env.svc_alice
        .update_l2_anchor_manifest(manifest.clone(), Some(env.pw))
        .unwrap();
    let (_, lid) = env.issue_voucher("50", Some(aid));

    let (init_tid, root_slot) = {
        let (init_tid, ds, gen_pub) = env
            .svc_alice
            .with_wallet(|w| {
                let inst = w.get_voucher_instance(&lid).unwrap();
                let init = &inst.voucher.transactions[0];
                let ds = l2_gateway::derive_challenge_tag_bytes(init).unwrap();
                let gen_pub = human_money_core::crypto::decode_bs58_fixed::<32>(
                    init.sender_ephemeral_pub.as_deref().unwrap(),
                    "gen_pub",
                )
                .unwrap();
                (init.t_id.clone(), ds, gen_pub)
            })
            .unwrap();
        let slot = human_money_core::humoco_proto::derive_slot(&aid, &ds);
        let root_sig = l2_gateway::sign_root_mig_auth(&creator_mig_sk, &aid, &slot, &gen_pub);
        env.svc_alice
            .register_l2_root_mig_sig(&init_tid, root_sig, Some(env.pw))
            .unwrap();
        (init_tid, slot)
    };

    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "10")]);
    let mut opened = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| {
            bundle_processor::open_and_verify_bundle(id, &transfer_bytes)
        })
        .unwrap()
        .unwrap();
    let voucher = opened.vouchers[0].clone();
    let batch = l2_gateway::build_voucher_lock_batch(
        &voucher,
        0,
        &opened.causal_outputs,
        opened.root_mig_sig_for(&init_tid),
        0,
    )
    .unwrap();
    let e0 = &batch[0];
    assert_eq!(e0.slot, root_slot);

    let lp = s1_sk.verifying_key().to_bytes();
    let mut valid_rec = LockReceipt {
        kind: LockReceiptKind::FirstWrite,
        lock_pub: lp,
        bucket: human_money_core::humoco_proto::derive_bucket(&aid, &lp),
        slot: e0.slot,
        child_lock: e0.child_lock,
        entry_hash: e0.entry_hash().unwrap(),
        retain_until_quarter: future_q,
        manifest_revision: 1,
        write_seq: 1,
        bucket_head: [3u8; 32],
        recipient_nonce: [4u8; 32],
        sig: [0u8; 64],
    };
    valid_rec.sig = s1_sk.sign(&valid_rec.digest()).to_bytes();
    let valid_profile_qc = human_money_core::humoco_proto::types::QuorumCertificate {
        slot: e0.slot,
        child_lock: e0.child_lock,
        receipts: vec![valid_rec.clone()],
    };

    // Place a forged bundle QC with the SAME (slot, child_lock) alongside valid profile QC.
    let mut forged_rec = valid_rec;
    forged_rec.sig = [0xAA; 64];
    let forged_bundle_qc = human_money_core::humoco_proto::types::QuorumCertificate {
        slot: e0.slot,
        child_lock: e0.child_lock,
        receipts: vec![forged_rec],
    };
    opened.quorum_certificates = vec![forged_bundle_qc];

    {
        let mut s = env.state_bob.service.lock().unwrap();
        let (wallet, _) = s.get_unlocked_mut_for_test();
        wallet
            .profile
            .l2_quorum_certificates
            .insert(init_tid, vec![valid_profile_qc.clone()]);
    }

    let (entries, returned_qcs) = build_checkout_hop0_catchup(
        &env.state_bob,
        &env.bob_session,
        &voucher,
        &opened,
        &aid,
        &manifest,
        0,
    )
    .expect("checkout hop-0 catchup must succeed");
    assert!(!entries.is_empty());
    assert_eq!(
        returned_qcs,
        vec![valid_profile_qc],
        "verified profile QC must not be shadowed by forged bundle QC"
    );
}

#[test]
fn build_checkout_hop0_catchup_retains_historical_threshold2_qcs() {
    let mut env = TwoPartyEnv::new("checkout_hist_qc");
    let (s1_sk, s2_sk, s3_sk) = (
        SigningKey::from_bytes(&[91u8; 32]),
        SigningKey::from_bytes(&[92u8; 32]),
        SigningKey::from_bytes(&[93u8; 32]),
    );
    let creator_sk = SigningKey::from_bytes(&[94u8; 32]);
    let cosigner_sk = SigningKey::from_bytes(&[95u8; 32]);
    let future_q = encode_quarter(2035, 4).unwrap();
    let mk_srv = |sk: &SigningKey, u: &str, nom| {
        sync_client::signed_server_entry_for_test(u, u, sk, sk.verifying_key().to_bytes(), nom)
    };
    let rev1 = AnchorManifest {
        revision: 1,
        threshold: 2,
        servers: vec![
            mk_srv(&s1_sk, "https://h1.example/sync.php", NominatedBy::Creator),
            mk_srv(
                &s2_sk,
                "https://h2.example/sync.php",
                NominatedBy::Cosigner(0),
            ),
        ],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub: creator_sk.verifying_key().to_bytes(),
            cosigner_mig_pubs: vec![cosigner_sk.verifying_key().to_bytes()],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: future_q,
    };
    let aid = rev1.rev1_anchor_id().unwrap();
    let mut signed_prop = MigrationProposal {
        anchor_id: aid,
        from_rev: 1,
        to_rev: 2,
        new_threshold: 2,
        new_servers: vec![
            rev1.servers[0].clone(),
            mk_srv(
                &s3_sk,
                "https://h3.example/sync.php",
                NominatedBy::Cosigner(0),
            ),
        ],
        new_successors: vec![],
        retain_until_quarter: future_q,
        proposed_at: 1_760_000_100,
        initiator: human_money_core::humoco_proto::ProposalInitiator::Cosigner {
            cosigner_index: 0,
        },
        proposer_sig: None,
        cosigner_cosigs: vec![],
    };
    signed_prop.proposer_sig = Some(
        cosigner_sk
            .sign(&signed_prop.core_digest().unwrap())
            .to_bytes(),
    );
    let prop_hash = signed_prop.core_digest().unwrap();
    let imp_hash = [0x33u8; 32];
    let mk_ack = |sk: &SigningKey| {
        let mut a = ImportAck {
            anchor_id: aid,
            proposal_hash: prop_hash,
            to_rev: 2,
            imported_state_hash: imp_hash,
            retain_until_quarter: future_q,
            lock_pub: sk.verifying_key().to_bytes(),
            acked_at: 1_760_000_150,
            sig: [0u8; 64],
        };
        a.sig = sk.sign(&a.digest()).to_bytes();
        a
    };
    let c_dig = MigrationCert::commit_digest(&aid, &prop_hash, 2, &imp_hash);
    let mk_cs = |sk: &SigningKey| CommitteeSignature {
        lock_pub: sk.verifying_key().to_bytes(),
        committed_at: 1_760_000_200,
        sig: sk.sign(&c_dig).to_bytes(),
    };
    let cert = MigrationCert {
        anchor_id: aid,
        genesis_manifest: Some(Box::new(rev1.clone())),
        proposal: signed_prop,
        imported_state_hash: imp_hash,
        import_acks: vec![mk_ack(&s1_sk), mk_ack(&s3_sk)],
        commit_sigs: vec![mk_cs(&s1_sk), mk_cs(&s2_sk)],
    };
    let (rev2, _) = cert.verify_step(&aid, &rev1).unwrap();
    env.svc_alice
        .update_l2_anchor_manifest(rev1.clone(), Some(env.pw))
        .unwrap();
    let (_, lid) = env.issue_voucher("50", Some(aid));
    let (init_tid, ds, gen_pub) = env
        .svc_alice
        .with_wallet(|w| {
            let init = &w.get_voucher_instance(&lid).unwrap().voucher.transactions[0];
            let pub_b = human_money_core::crypto::decode_bs58_fixed::<32>(
                init.sender_ephemeral_pub.as_deref().unwrap(),
                "gen_pub",
            )
            .unwrap();
            (
                init.t_id.clone(),
                l2_gateway::derive_challenge_tag_bytes(init).unwrap(),
                pub_b,
            )
        })
        .unwrap();
    let slot0 = human_money_core::humoco_proto::derive_slot(&aid, &ds);
    let root_sig = l2_gateway::sign_root_mig_auth(&creator_sk, &aid, &slot0, &gen_pub);
    env.svc_alice
        .register_l2_root_mig_sig(&init_tid, root_sig, Some(env.pw))
        .unwrap();
    let transfer_bytes = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "10")]);
    let mut opened = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|_, id| {
            bundle_processor::open_and_verify_bundle(id, &transfer_bytes)
        })
        .unwrap()
        .unwrap();
    let voucher = opened.vouchers[0].clone();
    let sig_opt = opened
        .root_mig_sig_for(&voucher.transactions[0].t_id)
        .or(Some(root_sig));
    let batch =
        l2_gateway::build_voucher_lock_batch(&voucher, 0, &opened.causal_outputs, sig_opt, 0)
            .unwrap();
    let e0 = &batch[0];
    let mk_r = |sk: &SigningKey, lp: [u8; 32]| {
        let mut rec = LockReceipt {
            kind: LockReceiptKind::FirstWrite,
            lock_pub: lp,
            bucket: human_money_core::humoco_proto::derive_bucket(&aid, &lp),
            slot: e0.slot,
            child_lock: e0.child_lock,
            entry_hash: e0.entry_hash().unwrap(),
            retain_until_quarter: future_q,
            manifest_revision: 1,
            write_seq: 1,
            bucket_head: [3u8; 32],
            recipient_nonce: [4u8; 32],
            sig: [0u8; 64],
        };
        rec.sig = sk.sign(&rec.digest()).to_bytes();
        rec
    };
    let hist_qc = human_money_core::humoco_proto::types::QuorumCertificate {
        slot: e0.slot,
        child_lock: e0.child_lock,
        receipts: vec![
            mk_r(&s1_sk, rev1.servers[0].lock_pub),
            mk_r(&s2_sk, rev1.servers[1].lock_pub),
        ],
    };
    opened.quorum_certificates = vec![hist_qc.clone()];
    opened
        .anchor_manifests
        .insert(hex::encode(aid), rev2.clone());
    let (_, returned_qcs) = build_checkout_hop0_catchup(
        &env.state_bob,
        &env.bob_session,
        &voucher,
        &opened,
        &aid,
        &rev2,
        0,
    )
    .expect("checkout hop-0 catchup must succeed");
    assert_eq!(
        returned_qcs,
        vec![hist_qc],
        "#14b/#5a: historical threshold >= 2 QC preserved"
    );
}

#[allow(clippy::type_complexity)]
async fn spawn_mock_signed_lock_server(
    sk: SigningKey,
    retain_q: u16,
    mode_410: bool,
) -> (
    u16,
    std::sync::Arc<std::sync::Mutex<Vec<usize>>>,
    MockServerHandle,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen_entry_counts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_srv = std::sync::Arc::clone(&seen_entry_counts);
    let handle = tokio::spawn(async move {
        let mut write_seq = 0u64;
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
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
            let raw = String::from_utf8_lossy(&buf);
            let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
            if mode_410 {
                let body = r#"{"error":"retention_expired"}"#;
                let http = format!(
                    "HTTP/1.1 410 Gone\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(http.as_bytes()).await;
                continue;
            }
            let Ok(req) = serde_json::from_str::<SyncLockBatchRequest>(body_str) else {
                continue;
            };
            seen_srv.lock().unwrap().push(req.entries.len());
            let mut receipts = Vec::with_capacity(req.entries.len());
            for h in &req.entries {
                write_seq += 1;
                let wire = decode_hex_fixed::<
                    { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                >(h)
                .unwrap();
                let entry = LockEntry::from_wire_bytes(&wire).unwrap();
                let mut r = LockReceipt {
                    kind: LockReceiptKind::FirstWrite,
                    lock_pub: sk.verifying_key().to_bytes(),
                    bucket: req.bucket,
                    slot: entry.slot,
                    child_lock: entry.child_lock,
                    entry_hash: entry.entry_hash().unwrap(),
                    retain_until_quarter: retain_q,
                    manifest_revision: 1,
                    write_seq,
                    bucket_head: [0x11; 32],
                    recipient_nonce: req.recipient_nonce,
                    sig: [0; 64],
                };
                r.sig = sk.sign(&r.digest()).to_bytes();
                receipts.push(r);
            }
            let body = serde_json::json!({
                "status": "ok",
                "bucket": hex::encode(req.bucket),
                "retain_until_quarter": retain_q,
                "receipts": receipts,
                "conflict": null,
            })
            .to_string();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(http.as_bytes()).await;
        }
    });
    (port, seen_entry_counts, MockServerHandle { port, handle })
}

#[allow(clippy::type_complexity)]
fn make_redeem_bundle_for_manifest(
    env: &mut TwoPartyEnv,
    manifest: &AnchorManifest,
    anchor_nonce: &[u8],
    signer_sks: &[(&SigningKey, usize)],
    confirmed_up_to_hop: usize,
) -> (
    Vec<u8>,
    Voucher,
    [u8; 32],
    String,
    Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
) {
    let anchor_id = manifest.rev1_anchor_id().unwrap();
    let mut tickets = Vec::new();
    for (sk, idx) in signer_sks {
        let mut t = GenesisTicket {
            anchor_id,
            retain_until_quarter: manifest.retain_until_quarter,
            issued_at: 1_760_000_000,
            lock_pub: sk.verifying_key().to_bytes(),
            bound_root_slot: None,
            sig: [0; 64],
        };
        t.sig = sk.sign(&t.digest()).to_bytes();
        let _ = idx;
        tickets.push(t);
    }
    env.svc_alice
        .register_l2_anchor_template_with_nonce(
            manifest.clone(),
            tickets.clone(),
            Some(anchor_nonce),
            Some(env.pw),
        )
        .unwrap();

    let (_, lid) = env.issue_voucher("60", Some(anchor_id));
    let to_bob = env.send_sources_to(&env.bob_id.clone(), &[(&lid, "60")]);
    {
        let mut s = env.state_bob.service.lock().unwrap();
        s.receive_bundle(&to_bob, &env.standards, None, Some(env.pw), true)
            .unwrap();
    }
    let alice_id = env.alice_id.clone();
    let (redeem_bytes, redeem_v, causal_all, root_mig_opt) = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, bob_id_ref| {
            let v_bob = w
                .voucher_store
                .vouchers
                .values()
                .next()
                .unwrap()
                .voucher
                .clone();
            let bob_eph = w.rederive_secret_seed(&v_bob, bob_id_ref).unwrap();
            let (redeemed_v, _) = v_bob
                .create_redeem_transaction(
                    &human_money_core::test_utils::REGULAR_TEST_STANDARD.0,
                    &bob_id_ref.user_id,
                    &bob_id_ref.signing_key,
                    &bob_eph,
                    &alice_id,
                    "60",
                    Some(false),
                )
                .unwrap();
            let mut causal = std::collections::BTreeMap::new();
            let tx = redeemed_v.transactions.last().unwrap();
            causal.insert(
                tx.t_id.clone(),
                human_money_core::services::l2_causality::create_output_proof(
                    &redeemed_v,
                    &bob_eph,
                )
                .unwrap(),
            );
            let opened_to_bob =
                bundle_processor::open_and_verify_bundle(bob_id_ref, &to_bob).unwrap();
            for (k, v) in &opened_to_bob.causal_outputs {
                causal.entry(k.clone()).or_insert_with(|| v.clone());
            }
            let init_tid_inner = redeemed_v.transactions[0].t_id.clone();
            let root_mig_opt = opened_to_bob
                .root_mig_sigs
                .get(&init_tid_inner)
                .map(|h| decode_hex_fixed::<64>(h).unwrap());
            let (bytes, _) = bundle_processor::create_and_encrypt_bundle_with_sync_locks(
                bob_id_ref,
                vec![redeemed_v.clone()],
                &alice_id,
                None,
                vec![],
                vec![],
                None,
                causal.clone(),
                opened_to_bob.anchor_manifests.clone(),
                opened_to_bob.genesis_tickets.clone(),
                opened_to_bob.root_mig_sigs.clone(),
                opened_to_bob.quorum_certificates.clone(),
                None,
                None,
            )
            .unwrap();
            (bytes, redeemed_v, causal, root_mig_opt)
        })
        .unwrap();

    let init_t_id = redeem_v.transactions[0].t_id.clone();
    let batch = l2_gateway::build_voucher_lock_batch_prefer_hop0(
        &redeem_v,
        0,
        &causal_all,
        root_mig_opt,
        0,
    )
    .unwrap();
    let mut cached_qcs = Vec::new();
    for entry in batch.iter().take(confirmed_up_to_hop) {
        let mut receipts = Vec::new();
        for (sk, max_hop) in signer_sks {
            if batch.iter().position(|e| e.slot == entry.slot).unwrap() < *max_hop {
                let lp = sk.verifying_key().to_bytes();
                let mut r = LockReceipt {
                    kind: LockReceiptKind::FirstWrite,
                    lock_pub: lp,
                    bucket: human_money_core::humoco_proto::derive_bucket(&anchor_id, &lp),
                    slot: entry.slot,
                    child_lock: entry.child_lock,
                    entry_hash: entry.entry_hash().unwrap(),
                    retain_until_quarter: manifest.retain_until_quarter,
                    manifest_revision: 1,
                    write_seq: 1,
                    bucket_head: [0x22; 32],
                    recipient_nonce: [0x33; 32],
                    sig: [0; 64],
                };
                r.sig = sk.sign(&r.digest()).to_bytes();
                receipts.push(r);
            }
        }
        cached_qcs.push(human_money_core::humoco_proto::types::QuorumCertificate {
            slot: entry.slot,
            child_lock: entry.child_lock,
            receipts,
        });
    }
    (redeem_bytes, redeem_v, anchor_id, init_t_id, cached_qcs)
}

#[tokio::test]
async fn b3_3_precommit_active_creator_redeem_succeeds_when_ancestor_qc_cached() {
    let mut env = TwoPartyEnv::new("b3-3-creator-redeem");
    let sk1 = SigningKey::from_bytes(&[151u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let (port, seen_counts, _srv) =
        spawn_mock_signed_lock_server(sk1.clone(), retain_q, false).await;

    let anchor_nonce = b"b3-3-active-anchor";
    let creator_mig_pub = env
        .svc_alice
        .with_wallet_and_identity(|_, id| {
            l2_gateway::derive_anchor_mig_signing_key(id, anchor_nonce)
        })
        .unwrap()
        .unwrap()
        .verifying_key()
        .to_bytes();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![test_utils::signed_server_entry(
            format!("http://127.0.0.1:{port}/sync.php"),
            format!("http://127.0.0.1:{port}/d"),
            &sk1,
            sk1.verifying_key().to_bytes(),
            NominatedBy::Creator,
        )],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    let (redeem_bytes, redeem_v, _anchor_id, init_t_id, cached_qcs) =
        make_redeem_bundle_for_manifest(&mut env, &manifest, anchor_nonce, &[(&sk1, 2)], 2);
    assert_eq!(redeem_v.transactions.len(), 3);

    let alice_dir = TempDirGuard::new("b3-3-alice-recv");
    let mut svc_alice = test_utils::setup_service_with_profile(
        alice_dir.path(),
        &ACTORS.alice,
        "AliceRecv",
        env.pw,
    )
    .0;
    svc_alice.unlock_session(env.pw, 600).unwrap();
    svc_alice
        .update_l2_anchor_manifest(manifest, Some(env.pw))
        .unwrap();
    {
        let (w, _) = svc_alice.get_unlocked_mut_for_test();
        w.profile
            .l2_quorum_certificates
            .insert(init_t_id.clone(), cached_qcs);
    }
    let state_alice = AppState::new(svc_alice);
    state_alice.set_cached_internal_lifecycle(Some(InternalLifecycleState::default()));
    let alice_session = state_alice
        .session_token_for_service(&state_alice.lock_service().unwrap())
        .unwrap();

    let res = verify_bundle_l2_precommit(&state_alice, &alice_session, &redeem_bytes, Some(env.pw))
        .await
        .expect("precommit must succeed");
    assert_eq!(
        seen_counts.lock().unwrap().as_slice(),
        &[1],
        "only unconfirmed terminal hop 2 should be transmitted when hop 0/1 QCs are cached"
    );
    match res {
        PrecommitL2Verification::CleanQuorum {
            quorum_certificates,
            ..
        } => {
            assert_eq!(quorum_certificates.len(), 1);
            assert_eq!(quorum_certificates[0].0, init_t_id);
            assert_eq!(
                quorum_certificates[0].1.len(),
                3,
                "must preserve hop 0/1 QCs and add hop 2 QC"
            );
        }
        other => panic!("expected CleanQuorum after ancestor QC catchup, got {other:?}"),
    }
}

#[tokio::test]
async fn b3_3_precommit_2of3_quorum_with_prior_ancestor_qc_merges_lagging_server_receipts() {
    let mut env = TwoPartyEnv::new("b3-3-2of3-lagging");
    let sk1 = SigningKey::from_bytes(&[161u8; 32]);
    let sk2 = SigningKey::from_bytes(&[162u8; 32]);
    let sk3 = SigningKey::from_bytes(&[163u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let (p1, c1, _s1) = spawn_mock_signed_lock_server(sk1.clone(), retain_q, false).await;
    let (p2, c2, _s2) = spawn_mock_signed_lock_server(sk2.clone(), retain_q, false).await;
    let (p3, c3, _s3) = spawn_mock_signed_lock_server(sk3.clone(), retain_q, false).await;

    let anchor_nonce = b"b3-3-2of3-anchor";
    let creator_mig_pub = env
        .svc_alice
        .with_wallet_and_identity(|_, id| {
            l2_gateway::derive_anchor_mig_signing_key(id, anchor_nonce)
        })
        .unwrap()
        .unwrap()
        .verifying_key()
        .to_bytes();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 2,
        servers: vec![
            test_utils::signed_server_entry(
                format!("http://127.0.0.1:{p1}/sync.php"),
                format!("http://127.0.0.1:{p1}/d"),
                &sk1,
                sk1.verifying_key().to_bytes(),
                NominatedBy::Creator,
            ),
            test_utils::signed_server_entry(
                format!("http://127.0.0.1:{p2}/sync.php"),
                format!("http://127.0.0.1:{p2}/d"),
                &sk2,
                sk2.verifying_key().to_bytes(),
                NominatedBy::Creator,
            ),
            test_utils::signed_server_entry(
                format!("http://127.0.0.1:{p3}/sync.php"),
                format!("http://127.0.0.1:{p3}/d"),
                &sk3,
                sk3.verifying_key().to_bytes(),
                NominatedBy::Creator,
            ),
        ],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    // S1 & S2 already confirmed hop 0 and hop 1; lagging S3 only had hop 0 (missing hop 1).
    let (redeem_bytes, redeem_v, _aid, init_t_id, cached_qcs) = make_redeem_bundle_for_manifest(
        &mut env,
        &manifest,
        anchor_nonce,
        &[(&sk1, 2), (&sk2, 2), (&sk3, 1)],
        2,
    );
    let target_child = decode_hex_fixed::<32>(&hex::encode(
        human_money_core::crypto::decode_bs58_fixed::<32>(
            &redeem_v.transactions.last().unwrap().t_id,
            "t_id",
        )
        .unwrap(),
    ))
    .unwrap();
    let hop1_child =
        human_money_core::crypto::decode_bs58_fixed::<32>(&redeem_v.transactions[1].t_id, "t_id")
            .unwrap();

    let alice_dir = TempDirGuard::new("b3-3-2of3-recv");
    let mut svc_alice = test_utils::setup_service_with_profile(
        alice_dir.path(),
        &ACTORS.alice,
        "Alice2of3",
        env.pw,
    )
    .0;
    svc_alice.unlock_session(env.pw, 600).unwrap();
    svc_alice
        .update_l2_anchor_manifest(manifest, Some(env.pw))
        .unwrap();
    {
        let (w, _) = svc_alice.get_unlocked_mut_for_test();
        w.profile
            .l2_quorum_certificates
            .insert(init_t_id.clone(), cached_qcs);
    }
    let state_alice = AppState::new(svc_alice);
    state_alice.set_cached_internal_lifecycle(Some(InternalLifecycleState::default()));
    let alice_session = state_alice
        .session_token_for_service(&state_alice.lock_service().unwrap())
        .unwrap();

    let res = verify_bundle_l2_precommit(&state_alice, &alice_session, &redeem_bytes, Some(env.pw))
        .await
        .expect("2/3 precommit with lagging S3 must succeed");
    assert_eq!(c1.lock().unwrap().as_slice(), &[1]);
    assert_eq!(c2.lock().unwrap().as_slice(), &[1]);
    assert_eq!(
        c3.lock().unwrap().as_slice(),
        &[2],
        "lagging S3 must send [entry_1, entry_2]"
    );

    match res {
        PrecommitL2Verification::CleanQuorum {
            quorum_certificates,
            ..
        } => {
            let qcs = &quorum_certificates[0].1;
            let hop2_qc = qcs.iter().find(|q| q.child_lock == target_child).unwrap();
            let hop1_qc = qcs.iter().find(|q| q.child_lock == hop1_child).unwrap();
            assert_eq!(
                hop2_qc.receipts.len(),
                3,
                "target hop 2 QC must merge all 3 receipts"
            );
            assert_eq!(
                hop1_qc.receipts.len(),
                3,
                "lagging S3 ancestor receipt for hop 1 must enrich hop 1 QC to 3 receipts"
            );
        }
        other => panic!("expected CleanQuorum for 2/3 lagging committee, got {other:?}"),
    }
}

struct MixedPhaseAbFixture {
    _env: TwoPartyEnv,
    _alice_dir: TempDirGuard,
    _srv_410: MockServerHandle,
    _srv_ok: MockServerHandle,
    state_alice: AppState,
    alice_session: crate::session::SessionToken,
    mixed_bytes: Vec<u8>,
    standards: HashMap<String, String>,
    pw: &'static str,
}

async fn setup_mixed_phase_ab_redeem_fixture() -> MixedPhaseAbFixture {
    let mut env = TwoPartyEnv::new("b3-2-mixed-phase-ab");
    let sk_410 = SigningKey::from_bytes(&[171u8; 32]);
    let sk_ok = SigningKey::from_bytes(&[172u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let (p_410, _, srv_410) = spawn_mock_signed_lock_server(sk_410.clone(), retain_q, true).await;
    let (p_ok, _, srv_ok) = spawn_mock_signed_lock_server(sk_ok.clone(), retain_q, false).await;

    let alice_creator_pk = |env: &TwoPartyEnv, nonce: &[u8]| {
        env.svc_alice
            .with_wallet_and_identity(|_, id| l2_gateway::derive_anchor_mig_signing_key(id, nonce))
            .unwrap()
            .unwrap()
            .verifying_key()
            .to_bytes()
    };
    let nonce_a: &[u8] = b"b3-2-410-anchor";
    let nonce_b: &[u8] = b"b3-2-ok-anchor";
    let mk_manifest = |port: u16, sk: &SigningKey, creator_mig_pub: [u8; 32]| AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![test_utils::signed_server_entry(
            format!("http://127.0.0.1:{port}/sync.php"),
            format!("http://127.0.0.1:{port}/d"),
            sk,
            sk.verifying_key().to_bytes(),
            NominatedBy::Creator,
        )],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: retain_q,
    };
    let m_410 = mk_manifest(p_410, &sk_410, alice_creator_pk(&env, nonce_a));
    let m_ok = mk_manifest(p_ok, &sk_ok, alice_creator_pk(&env, nonce_b));
    let aid_410 = m_410.rev1_anchor_id().unwrap();
    let aid_ok = m_ok.rev1_anchor_id().unwrap();
    for (m, sk, nonce) in [(&m_410, &sk_410, nonce_a), (&m_ok, &sk_ok, nonce_b)] {
        let mut t = GenesisTicket {
            anchor_id: m.rev1_anchor_id().unwrap(),
            retain_until_quarter: retain_q,
            issued_at: 1_760_000_000,
            lock_pub: sk.verifying_key().to_bytes(),
            bound_root_slot: None,
            sig: [0; 64],
        };
        t.sig = sk.sign(&t.digest()).to_bytes();
        env.svc_alice
            .register_l2_anchor_template_with_nonce(m.clone(), vec![t], Some(nonce), Some(env.pw))
            .unwrap();
    }

    let (_, lid_410) = env.issue_voucher("40", Some(aid_410));
    let (_, lid_ok) = env.issue_voucher("60", Some(aid_ok));
    let to_bob = env.send_sources_to(&env.bob_id.clone(), &[(&lid_410, "40"), (&lid_ok, "60")]);
    {
        let mut s = env.state_bob.service.lock().unwrap();
        s.receive_bundle(&to_bob, &env.standards, None, Some(env.pw), true)
            .unwrap();
    }
    let alice_id = env.alice_id.clone();
    let mixed_bytes = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, bob_id_ref| {
            let opened_to_bob =
                bundle_processor::open_and_verify_bundle(bob_id_ref, &to_bob).unwrap();
            let mut redeemed_vs = Vec::new();
            let mut causal = opened_to_bob.causal_outputs.clone();
            for inst in w.voucher_store.vouchers.values() {
                if matches!(inst.status, VoucherStatus::Active) {
                    let eph = w.rederive_secret_seed(&inst.voucher, bob_id_ref).unwrap();
                    let (rv, _) = inst
                        .voucher
                        .create_redeem_transaction(
                            &human_money_core::test_utils::REGULAR_TEST_STANDARD.0,
                            &bob_id_ref.user_id,
                            &bob_id_ref.signing_key,
                            &eph,
                            &alice_id,
                            inst.voucher.nominal_value.amount.as_str(),
                            Some(false),
                        )
                        .unwrap();
                    let tx = rv.transactions.last().unwrap();
                    causal.insert(
                        tx.t_id.clone(),
                        human_money_core::services::l2_causality::create_output_proof(&rv, &eph)
                            .unwrap(),
                    );
                    redeemed_vs.push(rv);
                }
            }
            bundle_processor::create_and_encrypt_bundle_with_sync_locks(
                bob_id_ref,
                redeemed_vs,
                &alice_id,
                None,
                vec![],
                vec![],
                None,
                causal,
                opened_to_bob.anchor_manifests,
                opened_to_bob.genesis_tickets,
                opened_to_bob.root_mig_sigs,
                opened_to_bob.quorum_certificates,
                None,
                None,
            )
            .unwrap()
            .0
        })
        .unwrap();

    let alice_dir = TempDirGuard::new("b3-2-alice-recv");
    let mut svc_alice =
        test_utils::setup_service_with_profile(alice_dir.path(), &ACTORS.alice, "AliceMix", env.pw)
            .0;
    svc_alice.unlock_session(env.pw, 600).unwrap();
    svc_alice
        .update_l2_anchor_manifest(m_410, Some(env.pw))
        .unwrap();
    svc_alice
        .update_l2_anchor_manifest(m_ok, Some(env.pw))
        .unwrap();
    let state_alice = AppState::new(svc_alice);
    state_alice.set_cached_internal_lifecycle(Some(InternalLifecycleState::default()));
    let alice_session = state_alice
        .session_token_for_service(&state_alice.lock_service().unwrap())
        .unwrap();
    let standards = env.standards.clone();
    let pw = env.pw;
    MixedPhaseAbFixture {
        _env: env,
        _alice_dir: alice_dir,
        _srv_410: srv_410,
        _srv_ok: srv_ok,
        state_alice,
        alice_session,
        mixed_bytes,
        standards,
        pw,
    }
}

#[tokio::test]
async fn b3_2_b3_3_mixed_phase_ab_bundle_precommit_manual_review_and_checkout_multi_voucher_yellow()
{
    let f = setup_mixed_phase_ab_redeem_fixture().await;

    let pre =
        verify_bundle_l2_precommit(&f.state_alice, &f.alice_session, &f.mixed_bytes, Some(f.pw))
            .await
            .expect("mixed bundle precommit must succeed");
    assert!(
        matches!(pre, PrecommitL2Verification::PastRetentionNeedsManualReview { .. }),
        "mixed [410, active] creator redeem precommit must yield PastRetentionNeedsManualReview, got {pre:?}"
    );

    let comp = checkout_bundle(
        &f.state_alice,
        &f.alice_session,
        "p-mixed-b3-2",
        &f.mixed_bytes,
        &f.standards,
        false,
        Some(f.pw),
    )
    .await
    .expect("mixed multi-voucher checkout must return Yellow");
    assert!(!comp.newly_committed);
    assert_eq!(comp.verdict.outcome, "Yellow:MultiVoucherManualApproval");
    assert!(!comp.verdict.is_goods_release_authorized);
}

struct PastGraceRedeemFixture {
    _dir_alice: TempDirGuard,
    _dir_bob: TempDirGuard,
    _state_bob: AppState,
    _srv: MockServerHandle,
    state_alice: AppState,
    alice_session: crate::session::SessionToken,
    redeem_bytes: Vec<u8>,
    standards: HashMap<String, String>,
    pw: &'static str,
}

async fn setup_past_grace_redeem_fixture() -> PastGraceRedeemFixture {
    struct MockTimeReset;
    impl Drop for MockTimeReset {
        fn drop(&mut self) {
            human_money_core::services::utils::set_mock_time(None);
        }
    }
    let _reset = MockTimeReset;

    // Issue voucher at now - 565d with P1Y -> valid_until is ~200d before wall-clock now (past 180d grace).
    let wall_now = chrono::Utc::now();
    let mint_time = wall_now - chrono::Duration::days(565);
    human_money_core::services::utils::set_mock_time(Some(
        mint_time.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    ));

    let mut env = TwoPartyEnv::new("e1-past-grace-redeem");
    let sk = SigningKey::from_bytes(&[191u8; 32]);
    let old_q = encode_quarter(2020, 1).unwrap();
    let (port, _, srv) = spawn_mock_signed_lock_server(sk.clone(), old_q, true).await;
    let nonce = b"e1-past-grace-anchor";
    let cmig = env
        .svc_alice
        .with_wallet_and_identity(|_, id| l2_gateway::derive_anchor_mig_signing_key(id, nonce))
        .unwrap()
        .unwrap()
        .verifying_key()
        .to_bytes();
    let se = test_utils::signed_server_entry(
        format!("http://127.0.0.1:{port}/sync.php"),
        format!("http://127.0.0.1:{port}/d"),
        &sk,
        sk.verifying_key().to_bytes(),
        NominatedBy::Creator,
    );
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![se],
        successors: vec![],
        authority: AnchorAuthority {
            creator_mig_pub: cmig,
            cosigner_mig_pubs: vec![],
        },
        migration_chain: vec![],
        issued_at_ms: 1_580_000_000_000,
        retain_until_quarter: old_q,
    };
    let anchor_id = manifest.rev1_anchor_id().unwrap();
    let mut ticket = GenesisTicket {
        anchor_id,
        retain_until_quarter: old_q,
        issued_at: 1_580_000_000,
        lock_pub: sk.verifying_key().to_bytes(),
        bound_root_slot: None,
        sig: [0; 64],
    };
    ticket.sig = sk.sign(&ticket.digest()).to_bytes();
    env.svc_alice
        .register_l2_anchor_template_with_nonce(
            manifest.clone(),
            vec![ticket],
            Some(nonce),
            Some(env.pw),
        )
        .unwrap();

    let (_, lid_alice) = env.issue_voucher("30", Some(anchor_id));
    let to_bob = env.send_sources_to(&env.bob_id.clone(), &[(&lid_alice, "30")]);
    {
        let mut s = env.state_bob.service.lock().unwrap();
        s.receive_bundle(&to_bob, &env.standards, None, Some(env.pw), true)
            .unwrap();
    }

    // Redeem inside valid_until + 10d (< 180d grace), then restore wall-clock now (> 180d past valid_until).
    let valid_until_dt = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet(|w| {
            let v = &w.voucher_store.vouchers.values().next().unwrap().voucher;
            chrono::DateTime::parse_from_rfc3339(&v.valid_until)
                .unwrap()
                .with_timezone(&chrono::Utc)
        })
        .unwrap();
    human_money_core::services::utils::set_mock_time(Some(
        (valid_until_dt + chrono::Duration::days(10))
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    ));

    let alice_id = env.alice_id.clone();
    let redeem_bytes = env
        .state_bob
        .service
        .lock()
        .unwrap()
        .with_wallet_and_identity(|w, bob_id_ref| {
            let opened = bundle_processor::open_and_verify_bundle(bob_id_ref, &to_bob).unwrap();
            let inst = w.voucher_store.vouchers.values().next().unwrap();
            let eph = w.rederive_secret_seed(&inst.voucher, bob_id_ref).unwrap();
            let (rv, _) = inst
                .voucher
                .create_redeem_transaction(
                    &human_money_core::test_utils::REGULAR_TEST_STANDARD.0,
                    &bob_id_ref.user_id,
                    &bob_id_ref.signing_key,
                    &eph,
                    &alice_id,
                    inst.voucher.nominal_value.amount.as_str(),
                    Some(false),
                )
                .unwrap();
            let mut causal = opened.causal_outputs.clone();
            let tx = rv.transactions.last().unwrap();
            causal.insert(
                tx.t_id.clone(),
                human_money_core::services::l2_causality::create_output_proof(&rv, &eph).unwrap(),
            );
            bundle_processor::create_and_encrypt_bundle_with_sync_locks(
                bob_id_ref,
                vec![rv],
                &alice_id,
                None,
                vec![],
                vec![],
                None,
                causal,
                std::collections::BTreeMap::new(),
                Vec::new(),
                std::collections::BTreeMap::new(),
                Vec::new(),
                None,
                None,
            )
            .unwrap()
            .0
        })
        .unwrap();

    human_money_core::services::utils::set_mock_time(None);
    env.svc_alice
        .update_l2_anchor_manifest(manifest, Some(env.pw))
        .unwrap();
    let TwoPartyEnv {
        svc_alice,
        state_bob,
        standards,
        pw,
        dir_alice,
        _dir_bob,
        ..
    } = env;
    let state_alice = AppState::new(svc_alice);
    state_alice.set_cached_internal_lifecycle(Some(InternalLifecycleState::default()));
    let alice_session = state_alice
        .session_token_for_service(&state_alice.lock_service().unwrap())
        .unwrap();
    PastGraceRedeemFixture {
        _dir_alice: dir_alice,
        _dir_bob,
        _state_bob: state_bob,
        _srv: srv,
        state_alice,
        alice_session,
        redeem_bytes,
        standards,
        pw,
    }
}

#[tokio::test]
async fn checkout_and_precommit_reject_past_grace_creator_redeem_without_yellow_or_manual_review() {
    let f = setup_past_grace_redeem_fixture().await;

    let pre_err = verify_bundle_l2_precommit(
        &f.state_alice,
        &f.alice_session,
        &f.redeem_bytes,
        Some(f.pw),
    )
    .await
    .expect_err("past-grace creator redeem precommit must fail with VoucherExpired");
    assert_eq!(pre_err.code, "error.validation.voucherExpired");

    let chk_err = checkout_bundle(
        &f.state_alice,
        &f.alice_session,
        "p-e1-past-grace",
        &f.redeem_bytes,
        &f.standards,
        false,
        Some(f.pw),
    )
    .await
    .expect_err("past-grace creator redeem checkout must fail with VoucherExpired");
    assert_eq!(chk_err.code, "error.validation.voucherExpired");
}

#[test]
fn m1_resolve_trusted_guarantor_ids_gates_cosigner_seat_and_excludes_offender() {
    let mut env = TwoPartyEnv::new("m1-guarantor-trust");
    let (mut voucher, _) = env.issue_voucher("10.00", None);
    let charlie_did = ACTORS.charlie.identity.user_id.clone();
    voucher
        .signatures
        .push(human_money_core::models::voucher::VoucherSignature {
            voucher_id: voucher.voucher_id.clone(),
            signature_id: "sig-guarantor-charlie".to_string(),
            signer_id: charlie_did.clone(),
            signature: "sig".to_string(),
            signature_time: "2026-01-01T00:00:00Z".to_string(),
            role: "guarantor".to_string(),
            details: None,
            statement: None,
        });

    let sk_c = SigningKey::from_bytes(&[191u8; 32]);
    let sk_g = SigningKey::from_bytes(&[192u8; 32]);
    let pk_g = sk_g.verifying_key().to_bytes();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: 1,
        servers: vec![
            sync_client::signed_server_entry_for_test(
                "https://creator-m1.example/sync.php",
                "https://creator-m1.example/d",
                &sk_c,
                sk_c.verifying_key().to_bytes(),
                NominatedBy::Creator,
            ),
            sync_client::signed_server_entry_for_test(
                "https://cosigner-m1.example/sync.php",
                "https://cosigner-m1.example/d",
                &sk_g,
                pk_g,
                NominatedBy::Cosigner(0),
            ),
        ],
        successors: vec![],
        authority: human_money_core::humoco_proto::manifest::AnchorAuthority {
            creator_mig_pub: [1u8; 32],
            cosigner_mig_pubs: vec![[2u8; 32]],
        },
        migration_chain: vec![],
        issued_at_ms: 1_760_000_000_000,
        retain_until_quarter: encode_quarter(2035, 4).unwrap(),
    };
    let base_trusted = vec![pk_g];

    // 1. Untrusted foreign guarantor: Cosigner(0) MUST NOT count for checkout
    let g_untrusted = crate::checkout::trusted_keys::resolve_trusted_guarantor_ids(
        &env.state_bob,
        &env.bob_session,
        &voucher,
    )
    .unwrap();
    assert!(g_untrusted.is_empty());
    let eff_untrusted = l2_gateway::effective_trusted_servers_for_voucher(
        &voucher,
        &manifest,
        l2_gateway::CheckoutTrustPolicy {
            merchant_id: &env.bob_id,
            base_trusted_keys: &base_trusted,
            independently_pinned_creator_keys: &[],
            trusted_guarantor_ids: &g_untrusted,
        },
    );
    assert!(eff_untrusted.is_empty());

    // 2. Contact-trusted guarantor: Cosigner(0) MUST count for checkout
    let mut book = crate::models::FrontendAddressBook::default();
    book.contacts.insert(
        charlie_did.clone(),
        crate::models::FrontendContact {
            did: charlie_did.clone(),
            profile: crate::models::FrontendUserProfile::default(),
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
    {
        let s = env.state_bob.service.lock().unwrap();
        env.state_bob
            .write_cache_slot_for_service(&s, |c| &mut c.contacts, Some(book));
    }
    let g_trusted = crate::checkout::trusted_keys::resolve_trusted_guarantor_ids(
        &env.state_bob,
        &env.bob_session,
        &voucher,
    )
    .unwrap();
    assert_eq!(g_trusted, vec![charlie_did.clone()]);
    let eff_trusted = l2_gateway::effective_trusted_servers_for_voucher(
        &voucher,
        &manifest,
        l2_gateway::CheckoutTrustPolicy {
            merchant_id: &env.bob_id,
            base_trusted_keys: &base_trusted,
            independently_pinned_creator_keys: &[],
            trusted_guarantor_ids: &g_trusted,
        },
    );
    assert_eq!(eff_trusted, vec![pk_g]);

    // 3. KnownOffender guarantor: MUST be excluded even if contact had trust_level=2
    {
        let mut s = env.state_bob.service.lock().unwrap();
        let (wallet, _) = s.get_unlocked_mut_for_test();
        wallet.proof_store.proofs.insert(
            "proof-m1-offender".to_string(),
            ProofStoreEntry {
                proof: ProofOfDoubleSpend {
                    proof_id: "proof-m1-offender".to_string(),
                    offender_id: charlie_did,
                    fork_point_prev_hash: "00".repeat(32),
                    ds_tag: "11".repeat(32),
                    conflicting_transactions: vec![],
                    fingerprints: vec![],
                    relay_evidence: None,
                    deletable_at: "2099-01-01T00:00:00Z".to_string(),
                    reporter_id: env.bob_id.clone(),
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
            },
        );
    }
    let g_offender = crate::checkout::trusted_keys::resolve_trusted_guarantor_ids(
        &env.state_bob,
        &env.bob_session,
        &voucher,
    )
    .unwrap();
    assert!(g_offender.is_empty());
}

#[tokio::test]
async fn k2_post_precommit_green_checkout_establishes_pool2_l2_finalized_hops() {
    let mut env = TwoPartyEnv::new("k2-post-pool2-green");
    let adm_sk = SigningKey::from_bytes(&[161u8; 32]);
    let lock_sk = SigningKey::from_bytes(&[162u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv = spawn_first_write_server(lock_sk.clone(), retain_q).await;
    trust_servers_in_bob_state(&env.state_bob, retain_q, &[(srv.port, &adm_sk, &lock_sk)]);

    let nonce = [0x99u8; 32];
    let (manifest, anchor_id, tickets) = make_rev1_manifest_and_tickets(
        &env.svc_alice,
        &nonce,
        retain_q,
        1,
        &[(&adm_sk, &lock_sk, srv.port, NominatedBy::Creator)],
        vec![],
    );
    env.svc_alice
        .register_l2_anchor_template_with_nonce(manifest, tickets, Some(&nonce), Some(env.pw))
        .unwrap();

    let (alice_v, lid_alice) = env.issue_voucher("30", Some(anchor_id));
    let init_t_id = alice_v.transactions[0].t_id.clone();
    let bundle = env.send_sources_to(&env.bob_id.clone(), &[(&lid_alice, "30")]);

    let (l2_evidence, target_slot_hex, target_child_hex) =
        match verify_bundle_l2_precommit(&env.state_bob, &env.bob_session, &bundle, Some(env.pw))
            .await
            .expect("PoST precommit must verify cleanly")
        {
            PrecommitL2Verification::CleanQuorum {
                quorum_certificates,
                green_checkouts,
            } => {
                assert_eq!(green_checkouts.len(), 1);
                let s_hex = hex::encode(green_checkouts[0].target_slot);
                let c_hex = hex::encode(green_checkouts[0].target_child_lock);
                (
                    crate::state::StoredPrecommitL2Evidence {
                        quorum_certificates,
                        competing_entries: Vec::new(),
                        is_conflict: false,
                        green_checkouts,
                    },
                    s_hex,
                    c_hex,
                )
            }
            other => panic!("expected CleanQuorum, got {other:?}"),
        };

    let baseline = crate::state::StoredPostState::default();
    let mut svc_bob = env.state_bob.lock_service().unwrap();
    let result = match crate::services::post_service::handlers::commit_post_transaction_bundle(
        &mut svc_bob,
        &env.state_bob,
        None,
        &bundle,
        &env.standards,
        Some(&l2_evidence),
        &[],
        false,
        Some(env.pw),
        &baseline,
        &baseline,
        |_, _| {},
    )
    .expect("PoST bundle commit must succeed with Pool-2 Green evidence")
    {
        crate::services::post_service::handlers::PostBundleCommitResult::Committed {
            result,
            ..
        } => result,
        crate::services::post_service::handlers::PostBundleCommitResult::CoreError(e) => {
            panic!("expected Committed, got CoreError({e:?})")
        }
    };
    assert_eq!(result.involved_vouchers.len(), 1);
    let finalized = svc_bob
        .with_wallet(|w| w.profile.l2_finalized_hops.get(&init_t_id).cloned())
        .unwrap();
    assert_eq!(
        finalized
            .as_ref()
            .and_then(|m| m.get(&target_slot_hex))
            .map(|e| e.child_lock.as_str()),
        Some(target_child_hex.as_str()),
        "PoST receive must record Pool-2 Green finality in l2_finalized_hops"
    );
    srv.handle.abort();
}

#[tokio::test]
async fn k2_post_precommit_does_not_launder_transported_pool1_qc_without_live_check() {
    let mut env = TwoPartyEnv::new("k2-post-no-qc-launder");
    let adm_sk = SigningKey::from_bytes(&[171u8; 32]);
    let lock_sk = SigningKey::from_bytes(&[172u8; 32]);
    let retain_q = encode_quarter(2035, 4).unwrap();
    let srv = spawn_first_write_server(lock_sk.clone(), retain_q).await;
    trust_servers_in_bob_state(&env.state_bob, retain_q, &[(srv.port, &adm_sk, &lock_sk)]);

    let nonce = [0x9Au8; 32];
    let (manifest, anchor_id, tickets) = make_rev1_manifest_and_tickets(
        &env.svc_alice,
        &nonce,
        retain_q,
        1,
        &[(&adm_sk, &lock_sk, srv.port, NominatedBy::Creator)],
        vec![],
    );
    env.svc_alice
        .register_l2_anchor_template_with_nonce(manifest, tickets, Some(&nonce), Some(env.pw))
        .unwrap();

    let (_alice_v, lid_alice) = env.issue_voucher("30", Some(anchor_id));
    let raw_bundle = env.send_sources_to(&env.bob_id.clone(), &[(&lid_alice, "30")]);

    // First run online precommit once to obtain a valid transported tip QC with its original nonce.
    let (pool1_qcs, pool1_nonce) = match verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &raw_bundle,
        Some(env.pw),
    )
    .await
    .expect("baseline PoST precommit must verify cleanly")
    {
        PrecommitL2Verification::CleanQuorum {
            quorum_certificates,
            green_checkouts,
        } => {
            assert_eq!(green_checkouts.len(), 1);
            (
                quorum_certificates,
                green_checkouts[0].expected_recipient_nonce,
            )
        }
        other => panic!("expected CleanQuorum baseline, got {other:?}"),
    };
    assert!(!pool1_qcs.is_empty());

    // Re-seal the bundle embedding that transported Pool-1 tip QC.
    let bundle_with_qc = {
        let opened = env
            .state_bob
            .service
            .lock()
            .unwrap()
            .with_wallet_and_identity(|_, id| {
                human_money_core::services::bundle_processor::open_and_verify_bundle(
                    id,
                    &raw_bundle,
                )
                .unwrap()
            })
            .unwrap();
        let flat_qcs: Vec<human_money_core::humoco_proto::QuorumCertificate> =
            pool1_qcs.into_iter().flat_map(|(_, qcs)| qcs).collect();
        let (bytes, _) = env
            .svc_alice
            .with_wallet_and_identity(|_, alice_ident| {
                human_money_core::services::bundle_processor::create_and_encrypt_bundle_with_sync_locks(
                    alice_ident,
                    opened.vouchers,
                    &env.bob_id,
                    opened.notes,
                    opened.forwarded_fingerprints,
                    Vec::new(),
                    opened.sender_profile_name,
                    opened.causal_outputs,
                    opened.anchor_manifests,
                    opened.genesis_tickets,
                    opened.root_mig_sigs,
                    flat_qcs,
                    opened.wot_sync_json,
                    opened.contact_card_json,
                )
                .unwrap()
            })
            .unwrap();
        bytes
    };

    // Positive check: while server is online, PoST precommit MUST perform a fresh live check
    // with a fresh expected_recipient_nonce instead of reusing the transported Pool-1 nonce.
    match verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &bundle_with_qc,
        Some(env.pw),
    )
    .await
    .expect("online PoST precommit with embedded Pool-1 QC must verify cleanly")
    {
        PrecommitL2Verification::CleanQuorum {
            green_checkouts, ..
        } => {
            assert_eq!(green_checkouts.len(), 1);
            assert_ne!(
                green_checkouts[0].expected_recipient_nonce, pool1_nonce,
                "live PoST precommit must challenge with a fresh recipient nonce rather than copying the transported Pool-1 nonce"
            );
        }
        other => panic!("expected online CleanQuorum, got {other:?}"),
    }

    // Security check: with the lock server offline, the transported Pool-1 QC MUST NOT be
    // promoted into CleanQuorum / Pool-2 OwnedGreenCheckout without a live roundtrip.
    srv.handle.abort();
    let offline_res = verify_bundle_l2_precommit(
        &env.state_bob,
        &env.bob_session,
        &bundle_with_qc,
        Some(env.pw),
    )
    .await
    .expect("offline PoST precommit should return RetryLater classification, not hard error");
    assert!(
        matches!(offline_res, PrecommitL2Verification::RetryLater { .. }),
        "offline committee with transported Pool-1 QC must classify RetryLater, not CleanQuorum: {offline_res:?}"
    );
}
