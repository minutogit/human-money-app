use std::collections::{BTreeMap, BTreeSet};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::{SigningKey, VerifyingKey};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use human_money_core::services::crypto::dh::{ed25519_pub_to_x25519, ed25519_sk_to_x25519_sk};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::error::MarketError;
use crate::model::{DropDescriptor, MAX_AD_TITLE_CHARS, MAX_SKILL_TITLE_CHARS};

type HmacSha256 = Hmac<Sha256>;

pub const POST_SLOT_MAGIC: &[u8; 8] = b"HMPOST01";
pub const POST_SLOT_HEADER_BYTES: usize = 10;
pub const POST_ENTRY_HEADER_BYTES: usize = 44;
pub const DROP_POST_MAX_BYTES: usize = 524_288; // 512 KB (§2)

/// Wire size (header + ciphertext) of a single `PostBoxEntry` inside an `HMPOST01` frame.
pub fn post_entry_wire_len(entry: &PostBoxEntry) -> usize {
    POST_ENTRY_HEADER_BYTES + entry.ciphertext.len()
}

/// Outcome of priority-windowed packing of `PostBoxEntry` items into a bounded `post` slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedPostSlot {
    pub blob: Vec<u8>,
    pub included_tags: Vec<[u8; 16]>,
    pub deferred_tags: Vec<[u8; 16]>,
    pub oversized_tags: Vec<[u8; 16]>,
}
pub const POST_TTL_SECS: u64 = 21 * 86_400; // 21 days (§2)
/// Largest padded post box ciphertext that fits with 1-slot + 1-entry overhead inside `DROP_POST_MAX_BYTES`.
pub const POST_BOX_MAX_TIER_BYTES: usize =
    DROP_POST_MAX_BYTES - POST_SLOT_HEADER_BYTES - POST_ENTRY_HEADER_BYTES; // 524_234
pub const POST_BOX_TIERS: [usize; 5] = [4_096, 16_384, 65_536, 262_144, POST_BOX_MAX_TIER_BYTES]; // 4 KB / 16 KB / 64 KB / 256 KB / max single-slot 512 KB (§6.1)
const _: () = assert!(
    POST_SLOT_HEADER_BYTES + POST_ENTRY_HEADER_BYTES + POST_BOX_TIERS[POST_BOX_TIERS.len() - 1]
        <= DROP_POST_MAX_BYTES
);

pub const PAYLOAD_POST_RECEIPT_V1: &str = "post_delivery_receipt_v1";
pub const PAYLOAD_MESSAGE_THREAD_START_V1: &str = "message_thread_start_v1";
pub const PAYLOAD_MESSAGE_THREAD_REPLY_V1: &str = "message_thread_reply_v1";
pub const PAYLOAD_PAYMENT_REQUEST_V1: &str = "humoco-payment-request-v1";
pub const MAX_PAYMENT_REQUEST_WOT_JWT_BYTES: usize = 48_000;
const MAX_PAYMENT_REQUEST_TEXT_CHARS: usize = 120;
const MAX_PAYMENT_REQUEST_NOTE_CHARS: usize = 500;
const MAX_PAYMENT_REQUEST_AMOUNT_CHARS: usize = 40;

pub const MAX_MESSAGE_CHARS: usize = 500;
pub const MAX_MESSAGES_PER_THREAD: usize = 200;
pub const MAX_STORED_THREADS: usize = 100;
pub const DEFAULT_MAX_OPEN_THREADS_PER_CONTEXT: usize = 20;
pub const MAX_MESSAGE_TRACKER_CONTEXTS: usize = 64;
const MAX_POST_ID_BYTES: usize = 128;
const MAX_SENDER_NAME_CHARS: usize = 128;
pub const MAX_RAW_MESSAGE_TEXT_BYTES: usize = 2_048;
const MAX_RAW_TITLE_BYTES: usize = 512;
const MAX_WOT_SYNC_JSON_BYTES: usize = 256 * 1024;

/// Derives a contributory X25519 shared secret between an Ed25519 signing key and a peer Ed25519 verifying key.
pub fn derive_post_shared_secret(
    my_ed_sk: &SigningKey,
    peer_ed_pk: &VerifyingKey,
) -> Result<[u8; 32], MarketError> {
    let my_x_sk = ed25519_sk_to_x25519_sk(my_ed_sk);
    let peer_x_pub = ed25519_pub_to_x25519(peer_ed_pk);
    let shared = my_x_sk.diffie_hellman(&peer_x_pub);
    if !shared.was_contributory() {
        return Err(MarketError::Crypto(
            "Non-contributory Diffie-Hellman exchange".to_string(),
        ));
    }
    let bytes = *shared.as_bytes();
    if bytes == [0u8; 32] {
        return Err(MarketError::Crypto("All-zero DH shared secret".to_string()));
    }
    Ok(bytes)
}

/// Computes the 16-byte recipient tag for fast, trial-decryption-free routing (§6.1).
pub fn compute_post_tag16(shared_secret: &[u8; 32], msg_nonce: &[u8; 24]) -> [u8; 16] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(shared_secret)
        .expect("HMAC can accept key of any size");
    mac.update(b"humoco-post-tag-v1");
    mac.update(msg_nonce);
    let result = mac.finalize().into_bytes();
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&result[0..16]);
    tag
}

/// Derives the outer box encryption key from the shared secret and message nonce using HKDF-SHA256 (§6.1).
pub fn derive_post_box_key(
    shared_secret: &[u8; 32],
    msg_nonce: &[u8; 24],
) -> Result<[u8; 32], MarketError> {
    let hkdf = Hkdf::<Sha256>::new(None, shared_secret);
    let mut info = Vec::with_capacity(b"humoco-post-box-v1".len() + 24);
    info.extend_from_slice(b"humoco-post-box-v1");
    info.extend_from_slice(msg_nonce);
    let mut k_box = [0u8; 32];
    hkdf.expand(&info, &mut k_box)
        .map_err(|e| MarketError::Crypto(format!("HKDF expand failed: {}", e)))?;
    Ok(k_box)
}

/// Derives the master dummy key for self-recognizable dummy boxes (§6.1).
pub fn derive_dummy_key(master_seed: &[u8; 32]) -> [u8; 32] {
    blake3::derive_key("HUMOCO_POST_DUMMY_KEY_V1", master_seed)
}

/// Computes the 16-byte dummy tag for a dummy box entry (§6.1).
pub fn compute_dummy_tag16(dummy_key: &[u8; 32], msg_nonce: &[u8; 24]) -> [u8; 16] {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(dummy_key).expect("HMAC can accept key of any size");
    mac.update(b"humoco-post-dummy-v1");
    mac.update(msg_nonce);
    let result = mac.finalize().into_bytes();
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&result[0..16]);
    tag
}

/// Creates a 4 KB dummy post box entry that is recognizable only by devices possessing `master_seed`.
pub fn create_dummy_post_box(master_seed: &[u8; 32]) -> PostBoxEntry {
    let dummy_key = Zeroizing::new(derive_dummy_key(master_seed));
    let mut msg_nonce = [0u8; 24];
    OsRng.fill_bytes(&mut msg_nonce);
    let tag16 = compute_dummy_tag16(&dummy_key, &msg_nonce);
    let mut ciphertext = vec![0u8; 4_096];
    OsRng.fill_bytes(&mut ciphertext);
    PostBoxEntry {
        msg_nonce,
        tag16,
        ciphertext,
    }
}

/// Checks in constant time whether an entry is an internal dummy box belonging to the holder of `master_seed`.
pub fn is_own_dummy_post_box(master_seed: &[u8; 32], entry: &PostBoxEntry) -> bool {
    let dummy_key = Zeroizing::new(derive_dummy_key(master_seed));
    let expected = compute_dummy_tag16(&dummy_key, &entry.msg_nonce);
    bool::from(expected.ct_eq(&entry.tag16))
}

/// Inner plaintext structure encapsulated within a `PostBoxEntry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostEnvelope {
    pub msg_id: String,
    pub sender_did: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_did: Option<String>,
    pub created_at: u64,
    pub reply_drops: Vec<DropDescriptor>,
    /// Raw serialized `SecureContainer` bytes (JSON/JWE).
    pub container_bytes: Vec<u8>,
}

impl PostEnvelope {
    pub fn new(
        msg_id: impl Into<String>,
        sender_did: impl Into<String>,
        created_at: u64,
        reply_drops: Vec<DropDescriptor>,
        container_bytes: Vec<u8>,
    ) -> Self {
        Self {
            msg_id: msg_id.into(),
            sender_did: sender_did.into(),
            recipient_did: None,
            created_at,
            reply_drops,
            container_bytes,
        }
    }

    pub fn with_recipient_did(mut self, recipient_did: impl Into<String>) -> Self {
        self.recipient_did = Some(recipient_did.into());
        self
    }
}

/// Wire entry inside a `post` channel slot (§6.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostBoxEntry {
    pub msg_nonce: [u8; 24],
    pub tag16: [u8; 16],
    /// XChaCha20-Poly1305 ciphertext whose length is EXACTLY one of POST_BOX_TIERS (4096, 16384, 65536, 262144, 524234).
    pub ciphertext: Vec<u8>,
}

/// Seals a `PostEnvelope` into a padded `PostBoxEntry` whose ciphertext length strictly matches one of `POST_BOX_TIERS`.
pub fn seal_post_box(
    sender_ed_sk: &SigningKey,
    recipient_ed_pk: &VerifyingKey,
    envelope: &PostEnvelope,
) -> Result<PostBoxEntry, MarketError> {
    let shared_secret = Zeroizing::new(derive_post_shared_secret(sender_ed_sk, recipient_ed_pk)?);
    let mut msg_nonce = [0u8; 24];
    OsRng.fill_bytes(&mut msg_nonce);

    let tag16 = compute_post_tag16(&shared_secret, &msg_nonce);
    let k_box = Zeroizing::new(derive_post_box_key(&shared_secret, &msg_nonce)?);

    let envelope_json = Zeroizing::new(
        serde_json::to_vec(envelope).map_err(|e| MarketError::Serialization(e.to_string()))?,
    );

    let needed = 4 + envelope_json.len() + 16;
    let target_tier = POST_BOX_TIERS
        .iter()
        .copied()
        .find(|&t| needed <= t)
        .ok_or_else(|| {
            MarketError::PayloadTooLarge(format!(
                "Envelope size {} exceeds maximum post box tier {}",
                needed,
                POST_BOX_TIERS[POST_BOX_TIERS.len() - 1]
            ))
        })?;

    let plain_len = target_tier - 16;
    let mut padded_plaintext = Zeroizing::new(Vec::with_capacity(plain_len));
    padded_plaintext.extend_from_slice(&(envelope_json.len() as u32).to_be_bytes());
    padded_plaintext.extend_from_slice(&envelope_json);

    let pad_len = plain_len - padded_plaintext.len();
    if pad_len > 0 {
        let start = padded_plaintext.len();
        padded_plaintext.resize(plain_len, 0);
        OsRng.fill_bytes(&mut padded_plaintext[start..]);
    }

    let cipher = XChaCha20Poly1305::new_from_slice(&*k_box)
        .map_err(|e| MarketError::Crypto(e.to_string()))?;
    let nonce = XNonce::from_slice(&msg_nonce);

    let payload = Payload {
        msg: &padded_plaintext,
        aad: &tag16,
    };

    let ciphertext = cipher
        .encrypt(nonce, payload)
        .map_err(|e| MarketError::Crypto(e.to_string()))?;

    debug_assert_eq!(ciphertext.len(), target_tier);

    Ok(PostBoxEntry {
        msg_nonce,
        tag16,
        ciphertext,
    })
}

fn try_open_post_box_with_shared_secret(
    shared_secret: &[u8; 32],
    entry: &PostBoxEntry,
) -> Result<Option<PostEnvelope>, MarketError> {
    let expected_tag16 = compute_post_tag16(shared_secret, &entry.msg_nonce);

    if !bool::from(expected_tag16.ct_eq(&entry.tag16)) {
        return Ok(None);
    }

    if !POST_BOX_TIERS.contains(&entry.ciphertext.len()) {
        return Err(MarketError::Slot(format!(
            "Invalid post box ciphertext tier length: {}",
            entry.ciphertext.len()
        )));
    }

    let k_box = Zeroizing::new(derive_post_box_key(shared_secret, &entry.msg_nonce)?);
    let cipher = XChaCha20Poly1305::new_from_slice(&*k_box)
        .map_err(|e| MarketError::Crypto(e.to_string()))?;
    let nonce = XNonce::from_slice(&entry.msg_nonce);

    let payload = Payload {
        msg: &entry.ciphertext,
        aad: &entry.tag16,
    };

    let decrypted = Zeroizing::new(
        cipher
            .decrypt(nonce, payload)
            .map_err(|e| MarketError::Crypto(format!("AEAD authentication failed: {}", e)))?,
    );

    if decrypted.len() < 4 {
        return Err(MarketError::Slot(
            "Decrypted post box too short".to_string(),
        ));
    }

    let inner_len =
        u32::from_be_bytes([decrypted[0], decrypted[1], decrypted[2], decrypted[3]]) as usize;
    if 4usize
        .checked_add(inner_len)
        .is_none_or(|end| end > decrypted.len())
    {
        return Err(MarketError::Slot(format!(
            "Invalid inner envelope length {} in post box decrypted length {}",
            inner_len,
            decrypted.len()
        )));
    }

    let envelope: PostEnvelope = serde_json::from_slice(&decrypted[4..4 + inner_len])
        .map_err(|e| MarketError::Serialization(e.to_string()))?;

    Ok(Some(envelope))
}

/// Attempts to open a `PostBoxEntry` from a specific sender.
///
/// First verifies `tag16` in constant time without AEAD decryption. If the tag does not match,
/// returns `Ok(None)` immediately. If matching, decrypts, validates tier length and authenticates.
pub fn try_open_post_box_from_sender(
    recipient_ed_sk: &SigningKey,
    sender_ed_pk: &VerifyingKey,
    entry: &PostBoxEntry,
) -> Result<Option<PostEnvelope>, MarketError> {
    let shared_secret = Zeroizing::new(derive_post_shared_secret(recipient_ed_sk, sender_ed_pk)?);
    try_open_post_box_with_shared_secret(&shared_secret, entry)
}

/// Precomputed X25519 shared secret for an authorized sender within a poll pass.
#[derive(Clone)]
pub struct PreparedPostSender {
    pub sender_did: String,
    shared_secret: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for PreparedPostSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedPostSender")
            .field("sender_did", &self.sender_did)
            .finish_non_exhaustive()
    }
}

/// Precomputes contributory X25519 shared secrets once per authorized sender.
/// Senders whose keys fail contributory Diffie-Hellman checks are skipped.
pub fn prepare_post_senders(
    recipient_ed_sk: &SigningKey,
    authorized_senders: &[(String, VerifyingKey)],
) -> Vec<PreparedPostSender> {
    authorized_senders
        .iter()
        .filter_map(|(sender_did, sender_pk)| {
            derive_post_shared_secret(recipient_ed_sk, sender_pk)
                .ok()
                .map(|secret| PreparedPostSender {
                    sender_did: sender_did.clone(),
                    shared_secret: Zeroizing::new(secret),
                })
        })
        .collect()
}

/// Checks `entry` against precomputed sender shared secrets and returns `(sender_did, envelope)` on match.
pub fn try_open_post_box_prepared(
    prepared_senders: &[PreparedPostSender],
    entry: &PostBoxEntry,
) -> Result<Option<(String, PostEnvelope)>, MarketError> {
    for sender in prepared_senders {
        if let Some(envelope) = try_open_post_box_with_shared_secret(&sender.shared_secret, entry)?
        {
            return Ok(Some((sender.sender_did.clone(), envelope)));
        }
    }
    Ok(None)
}

/// Encodes a list of real entries into a binary `post` slot blob (§6.1).
///
/// Strips any dummy boxes from `real_entries`, appends 1–2 fresh dummy boxes if total real count < 2
/// (so that small or empty slots do not reveal active message counts), sorts entries by `tag16`,
/// and encodes with the `HMPOST01` frame.
pub fn encode_post_slot(
    master_seed: &[u8; 32],
    real_entries: &[PostBoxEntry],
    max_bytes: usize,
) -> Result<Vec<u8>, MarketError> {
    let mut entries: Vec<PostBoxEntry> = Vec::with_capacity(real_entries.len());
    for entry in real_entries {
        if is_own_dummy_post_box(master_seed, entry) {
            continue;
        }
        if !POST_BOX_TIERS.contains(&entry.ciphertext.len()) {
            return Err(MarketError::Validation(format!(
                "Invalid post box ciphertext tier length: {}",
                entry.ciphertext.len()
            )));
        }
        entries.push(entry.clone());
    }

    let needed_dummies = 2usize.saturating_sub(entries.len());
    for _ in 0..needed_dummies {
        let dummy = create_dummy_post_box(master_seed);
        let current_size: usize = 10
            + entries
                .iter()
                .map(|e| 44 + e.ciphertext.len())
                .sum::<usize>();
        if current_size + 44 + dummy.ciphertext.len() <= max_bytes {
            entries.push(dummy);
        } else {
            break;
        }
    }

    entries.sort_by(|a, b| a.tag16.cmp(&b.tag16));

    if entries.len() > u16::MAX as usize {
        return Err(MarketError::PayloadTooLarge(format!(
            "Entries count {} exceeds u16 limit",
            entries.len()
        )));
    }

    let total_len: usize = 10
        + entries
            .iter()
            .map(|e| 44 + e.ciphertext.len())
            .sum::<usize>();
    if total_len > max_bytes {
        return Err(MarketError::PayloadTooLarge(format!(
            "Encoded post slot size {} exceeds max allowed {}",
            total_len, max_bytes
        )));
    }

    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(POST_SLOT_MAGIC);
    out.extend_from_slice(&(entries.len() as u16).to_be_bytes());

    for entry in entries {
        out.extend_from_slice(&entry.msg_nonce);
        out.extend_from_slice(&entry.tag16);
        out.extend_from_slice(&(entry.ciphertext.len() as u32).to_be_bytes());
        out.extend_from_slice(&entry.ciphertext);
    }

    Ok(out)
}

/// Decodes and validates a binary `post` slot blob (§6.1).
///
/// Validates magic header, exact bounds, and tier sizes for each entry without panicking.
pub fn decode_post_slot(slot_bytes: &[u8]) -> Result<Vec<PostBoxEntry>, MarketError> {
    if slot_bytes.len() < 10 {
        return Err(MarketError::Slot(format!(
            "Post slot too short: {} bytes",
            slot_bytes.len()
        )));
    }

    if &slot_bytes[0..8] != POST_SLOT_MAGIC {
        if &slot_bytes[0..6] == b"HMPOST"
            && slot_bytes[6].is_ascii_digit()
            && slot_bytes[7].is_ascii_digit()
        {
            let ver = ((slot_bytes[6] - b'0') as u32) * 10 + ((slot_bytes[7] - b'0') as u32);
            if ver > 1 {
                return Err(MarketError::UnsupportedFutureFormat {
                    component: "PostSlot".to_string(),
                    found: ver,
                    max_supported: 1,
                });
            }
        }
        return Err(MarketError::Slot(
            "Invalid post slot magic header".to_string(),
        ));
    }

    let count = u16::from_be_bytes([slot_bytes[8], slot_bytes[9]]) as usize;
    let remaining = slot_bytes.len().saturating_sub(POST_SLOT_HEADER_BYTES);
    let min_entry_bytes = POST_ENTRY_HEADER_BYTES + POST_BOX_TIERS[0];
    let mut entries = Vec::with_capacity(count.min(remaining / min_entry_bytes));
    let mut offset = 10;

    for i in 0..count {
        if offset + 44 > slot_bytes.len() {
            return Err(MarketError::Slot(format!(
                "Truncated post box header at entry {}",
                i
            )));
        }

        let mut msg_nonce = [0u8; 24];
        msg_nonce.copy_from_slice(&slot_bytes[offset..offset + 24]);
        offset += 24;

        let mut tag16 = [0u8; 16];
        tag16.copy_from_slice(&slot_bytes[offset..offset + 16]);
        offset += 16;

        let ct_len = u32::from_be_bytes([
            slot_bytes[offset],
            slot_bytes[offset + 1],
            slot_bytes[offset + 2],
            slot_bytes[offset + 3],
        ]) as usize;
        offset += 4;

        if !POST_BOX_TIERS.contains(&ct_len) {
            return Err(MarketError::Slot(format!(
                "Invalid post box tier length {} at entry {}",
                ct_len, i
            )));
        }

        if offset
            .checked_add(ct_len)
            .is_none_or(|end| end > slot_bytes.len())
        {
            return Err(MarketError::Slot(format!(
                "Truncated ciphertext for entry {}: expected {} bytes, have {}",
                i,
                ct_len,
                slot_bytes.len() - offset
            )));
        }

        let ciphertext = slot_bytes[offset..offset + ct_len].to_vec();
        offset += ct_len;

        entries.push(PostBoxEntry {
            msg_nonce,
            tag16,
            ciphertext,
        });
    }

    if offset != slot_bytes.len() {
        return Err(MarketError::Slot(format!(
            "Trailing unexpected bytes in post slot: read {} / total {}",
            offset,
            slot_bytes.len()
        )));
    }

    Ok(entries)
}

/// Work-conserving priority packing of ordered real `PostBoxEntry` items into a size-bounded `post` slot (§6.1).
///
/// Strips own dummy boxes, deduplicates by `tag16` while preserving caller priority order, packs entries
/// fitting within `max_bytes`, isolates entries that exceed `max_bytes` even alone into `oversized_tags`
/// so they never block smaller queued entries, and records skipped overflowing items in `deferred_tags`.
pub fn pack_post_slot(
    master_seed: &[u8; 32],
    ordered_entries: &[PostBoxEntry],
    max_bytes: usize,
) -> Result<PackedPostSlot, MarketError> {
    let mut deduped: Vec<PostBoxEntry> = Vec::with_capacity(ordered_entries.len());
    let mut seen_tags: BTreeSet<[u8; 16]> = BTreeSet::new();
    for entry in ordered_entries {
        if is_own_dummy_post_box(master_seed, entry) {
            continue;
        }
        if !POST_BOX_TIERS.contains(&entry.ciphertext.len()) {
            return Err(MarketError::Validation(format!(
                "Invalid post box ciphertext tier length: {}",
                entry.ciphertext.len()
            )));
        }
        if seen_tags.insert(entry.tag16) {
            deduped.push(entry.clone());
        }
    }

    let mut used_bytes = POST_SLOT_HEADER_BYTES;
    let mut included_entries: Vec<PostBoxEntry> = Vec::new();
    let mut included_tags: Vec<[u8; 16]> = Vec::new();
    let mut deferred_tags: Vec<[u8; 16]> = Vec::new();
    let mut oversized_tags: Vec<[u8; 16]> = Vec::new();

    for entry in deduped {
        let wire_len = post_entry_wire_len(&entry);
        if POST_SLOT_HEADER_BYTES.saturating_add(wire_len) > max_bytes {
            oversized_tags.push(entry.tag16);
        } else if used_bytes.saturating_add(wire_len) <= max_bytes
            && included_entries.len() < u16::MAX as usize
        {
            used_bytes += wire_len;
            included_tags.push(entry.tag16);
            included_entries.push(entry);
        } else {
            deferred_tags.push(entry.tag16);
        }
    }

    let blob = encode_post_slot(master_seed, &included_entries, max_bytes)?;
    Ok(PackedPostSlot {
        blob,
        included_tags,
        deferred_tags,
        oversized_tags,
    })
}

/// Merges remote slot entries with higher-priority local additions (removing own dummies and
/// acknowledged `remove_tags`) and packs the result within `max_bytes` via `pack_post_slot`.
pub fn merge_and_pack_post_slot(
    master_seed: &[u8; 32],
    remote_slot_bytes: Option<&[u8]>,
    local_additions: &[PostBoxEntry],
    remove_tags: &[[u8; 16]],
    max_bytes: usize,
) -> Result<PackedPostSlot, MarketError> {
    let mut merged: Vec<PostBoxEntry> = Vec::new();
    let mut seen_tags: BTreeSet<[u8; 16]> = BTreeSet::new();

    for addition in local_additions {
        if is_own_dummy_post_box(master_seed, addition) {
            continue;
        }
        if remove_tags.iter().any(|t| t == &addition.tag16) {
            continue;
        }
        if seen_tags.insert(addition.tag16) {
            merged.push(addition.clone());
        }
    }

    if let Some(bytes) = remote_slot_bytes {
        if !bytes.is_empty() {
            let remote_entries = decode_post_slot(bytes)?;
            for entry in remote_entries {
                if is_own_dummy_post_box(master_seed, &entry) {
                    continue;
                }
                if remove_tags.iter().any(|t| t == &entry.tag16) {
                    continue;
                }
                if seen_tags.insert(entry.tag16) {
                    merged.push(entry);
                }
            }
        }
    }

    pack_post_slot(master_seed, &merged, max_bytes)
}

/// Delivery receipt payload (§6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostDeliveryReceipt {
    pub acknowledged_msg_id: String,
    pub acknowledged_tag16_hex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    pub received_at: u64,
}

pub fn validate_post_delivery_receipt(receipt: &PostDeliveryReceipt) -> Result<(), MarketError> {
    if receipt.acknowledged_msg_id.trim().is_empty()
        || receipt.acknowledged_msg_id.len() > MAX_POST_ID_BYTES
    {
        return Err(MarketError::Validation(format!(
            "acknowledged_msg_id must be non-empty and <= {} bytes",
            MAX_POST_ID_BYTES
        )));
    }
    if receipt.acknowledged_tag16_hex.len() != 32
        || !receipt
            .acknowledged_tag16_hex
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(MarketError::Validation(
            "acknowledged_tag16_hex must be a valid 32-lowercase-hex string".to_string(),
        ));
    }
    if let Some(ref bid) = receipt.bundle_id {
        if bid.trim().is_empty() || bid.len() > MAX_POST_ID_BYTES {
            return Err(MarketError::Validation(format!(
                "bundle_id must be non-empty and <= {} bytes",
                MAX_POST_ID_BYTES
            )));
        }
    }
    Ok(())
}

/// Asynchronous Web-of-Trust Handshake Assertion (§6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WotHandshakeAssertion {
    pub sender_did: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
    pub proposed_level: u8, // 0 or 1
    pub wot_sync_json: String,
    pub reply_requested: bool,
    pub created_at: u64,
}

pub fn validate_wot_handshake_assertion(
    assertion: &WotHandshakeAssertion,
) -> Result<(), MarketError> {
    if assertion.sender_did.trim().is_empty() {
        return Err(MarketError::Validation(
            "sender_did cannot be empty".to_string(),
        ));
    }
    human_money_core::ValidatedUserId::parse(&assertion.sender_did)
        .map_err(|e| MarketError::Identity(format!("Invalid sender_did: {}", e)))?;

    if let Some(ref name) = assertion.sender_name {
        if name.len() > MAX_RAW_TITLE_BYTES || name.chars().count() > MAX_SENDER_NAME_CHARS {
            return Err(MarketError::Validation(format!(
                "sender_name exceeds maximum length ({} chars / {} bytes)",
                MAX_SENDER_NAME_CHARS, MAX_RAW_TITLE_BYTES
            )));
        }
    }

    if assertion.proposed_level > 1 {
        return Err(MarketError::Validation(format!(
            "proposed_level must be 0 or 1, got {}",
            assertion.proposed_level
        )));
    }
    if assertion.wot_sync_json.trim().is_empty()
        || assertion.wot_sync_json.len() > MAX_WOT_SYNC_JSON_BYTES
    {
        return Err(MarketError::Validation(format!(
            "wot_sync_json must be non-empty and <= {} bytes",
            MAX_WOT_SYNC_JSON_BYTES
        )));
    }
    Ok(())
}

/// Context of an asynchronous message thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ThreadContext {
    Direct,
    Ad { ad_id: String, ad_title: String },
    Skill { skill_title: String },
}

impl<'de> serde::Deserialize<'de> for ThreadContext {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum ThreadContextWire {
            Direct {},
            Ad { ad_id: String, ad_title: String },
            Skill { skill_title: String },
        }

        match ThreadContextWire::deserialize(deserializer)? {
            ThreadContextWire::Direct {} => Ok(Self::Direct),
            ThreadContextWire::Ad { ad_id, ad_title } => Ok(Self::Ad { ad_id, ad_title }),
            ThreadContextWire::Skill { skill_title } => Ok(Self::Skill { skill_title }),
        }
    }
}

impl ThreadContext {
    pub fn context_key(&self) -> String {
        match self {
            ThreadContext::Direct => "direct".to_string(),
            ThreadContext::Ad { ad_id, .. } => format!("ad:{}", ad_id),
            ThreadContext::Skill { skill_title } => {
                format!("skill:{}", skill_title.trim().to_lowercase())
            }
        }
    }
}

/// First message starting an asynchronous thread (`message_thread_start_v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageThreadStart {
    pub thread_id: String,
    pub context: ThreadContext,
    pub text: String, // strictly validated: 1..=500 chars!
    pub created_at: u64,
}

fn validate_post_id(id: &str, label: &str) -> Result<(), MarketError> {
    if id.trim().is_empty() || id.len() > MAX_POST_ID_BYTES || id.chars().any(char::is_control) {
        return Err(MarketError::Validation(format!(
            "{} must be non-empty, <= {} bytes, and free of control characters",
            label, MAX_POST_ID_BYTES
        )));
    }
    Ok(())
}

fn validate_message_text(text: &str) -> Result<(), MarketError> {
    if text.len() > MAX_RAW_MESSAGE_TEXT_BYTES {
        return Err(MarketError::Validation(format!(
            "text raw length exceeds {} bytes",
            MAX_RAW_MESSAGE_TEXT_BYTES
        )));
    }
    let msg_chars = text.trim().chars().count();
    if msg_chars == 0 {
        return Err(MarketError::Validation("text cannot be empty".to_string()));
    }
    if msg_chars > MAX_MESSAGE_CHARS {
        return Err(MarketError::Validation(format!(
            "text length {} exceeds MAX_MESSAGE_CHARS ({})",
            msg_chars, MAX_MESSAGE_CHARS
        )));
    }
    Ok(())
}

fn validate_context_title(title: &str, label: &str, max_chars: usize) -> Result<(), MarketError> {
    if title.len() > MAX_RAW_TITLE_BYTES || title.chars().any(char::is_control) {
        return Err(MarketError::Validation(format!(
            "{} exceeds {} raw bytes or contains control characters",
            label, MAX_RAW_TITLE_BYTES
        )));
    }
    let count = title.trim().chars().count();
    if count == 0 || count > max_chars {
        return Err(MarketError::Validation(format!(
            "{} length {} must be between 1 and {}",
            label, count, max_chars
        )));
    }
    Ok(())
}

pub fn validate_message_thread_start(start: &MessageThreadStart) -> Result<(), MarketError> {
    validate_post_id(&start.thread_id, "thread_id")?;
    match &start.context {
        ThreadContext::Direct => {}
        ThreadContext::Ad { ad_id, ad_title } => {
            if ad_id.len() != 16 || !ad_id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
                return Err(MarketError::Validation(format!(
                    "ad_id must be exactly 16 lowercase hex chars, got {}",
                    ad_id
                )));
            }
            validate_context_title(ad_title, "ad_title", MAX_AD_TITLE_CHARS)?;
        }
        ThreadContext::Skill { skill_title } => {
            validate_context_title(skill_title, "skill_title", MAX_SKILL_TITLE_CHARS)?;
        }
    }
    validate_message_text(&start.text)
}

/// Follow-up message within an existing asynchronous thread (`message_thread_reply_v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageThreadReply {
    pub thread_id: String,
    pub msg_id: String,
    pub text: String, // strictly validated: 1..=500 chars!
    pub created_at: u64,
}

pub fn validate_message_thread_reply(reply: &MessageThreadReply) -> Result<(), MarketError> {
    validate_post_id(&reply.thread_id, "thread_id")?;
    validate_post_id(&reply.msg_id, "msg_id")?;
    validate_message_text(&reply.text)
}

/// Rate-limit tracker for open message threads per context key.
///
/// Prevents spam by restricting open tracked threads to at most 1 per `(sender_pubkey_hex, context_key)`
/// and at most `max_per_context` (default 20) total per `context_key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageRateTracker {
    pub max_per_context: usize,
    pub threads: BTreeMap<String, BTreeSet<String>>,
}

impl Default for MessageRateTracker {
    fn default() -> Self {
        Self {
            max_per_context: DEFAULT_MAX_OPEN_THREADS_PER_CONTEXT,
            threads: BTreeMap::new(),
        }
    }
}

impl MessageRateTracker {
    pub fn new(max_per_context: usize) -> Self {
        Self {
            max_per_context: if max_per_context == 0 {
                DEFAULT_MAX_OPEN_THREADS_PER_CONTEXT
            } else {
                max_per_context
            },
            threads: BTreeMap::new(),
        }
    }

    pub fn record_thread(
        &mut self,
        sender_pubkey_hex: &str,
        context_key: &str,
    ) -> Result<(), MarketError> {
        let sender = sender_pubkey_hex.trim().to_ascii_lowercase();
        let context = context_key.trim().to_string();
        if sender.is_empty() || context.is_empty() {
            return Err(MarketError::Validation(
                "Message rate tracker sender and context cannot be empty".to_string(),
            ));
        }
        if !self.threads.contains_key(&context)
            && self.threads.len() >= MAX_MESSAGE_TRACKER_CONTEXTS
        {
            return Err(MarketError::Validation(format!(
                "Message tracker reached maximum distinct contexts ({})",
                MAX_MESSAGE_TRACKER_CONTEXTS
            )));
        }

        let limit = if self.max_per_context == 0 {
            DEFAULT_MAX_OPEN_THREADS_PER_CONTEXT
        } else {
            self.max_per_context
        };
        let entry = self.threads.entry(context.clone()).or_default();

        if entry.contains(&sender) {
            return Err(MarketError::Validation(format!(
                "Sender {} already has an open tracked thread for context {}",
                sender, context
            )));
        }

        if entry.len() >= limit {
            return Err(MarketError::Validation(format!(
                "Context {} reached maximum open tracked threads ({})",
                context, limit
            )));
        }

        entry.insert(sender);
        Ok(())
    }

    pub fn resolve_thread(&mut self, sender_pubkey_hex: &str, context_key: &str) -> bool {
        let sender = sender_pubkey_hex.trim().to_ascii_lowercase();
        let context = context_key.trim();

        if let Some(set) = self.threads.get_mut(context) {
            let removed = set.remove(&sender);
            if set.is_empty() {
                self.threads.remove(context);
            }
            removed
        } else {
            false
        }
    }

    pub fn open_count(&self, context_key: &str) -> usize {
        self.threads
            .get(context_key.trim())
            .map(|s| s.len())
            .unwrap_or(0)
    }

    pub fn has_open_thread(&self, sender_pubkey_hex: &str, context_key: &str) -> bool {
        let sender = sender_pubkey_hex.trim().to_ascii_lowercase();
        self.threads
            .get(context_key.trim())
            .map(|s| s.contains(&sender))
            .unwrap_or(false)
    }
}

/// 1:1 PoST payment request payload (`PAYLOAD_PAYMENT_REQUEST_V1`) carrying optional ManualGeo
/// routing hints and an optional ephemeral `OwnListOnly` signed WoT list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaymentRequestPostPayload {
    pub request_id: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard_uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_test: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub geo: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_wot_list_sd_jwt: Option<String>,
}

pub fn validate_payment_request_post_payload(
    payload: &PaymentRequestPostPayload,
) -> Result<(), MarketError> {
    let req_id = payload.request_id.trim();
    if req_id.is_empty() || req_id.chars().count() > 64 || req_id.len() > MAX_POST_ID_BYTES {
        return Err(MarketError::Validation(
            "Payment request request_id must be non-empty and <= 64 chars".to_string(),
        ));
    }
    if payload.to.trim().is_empty() {
        return Err(MarketError::Validation(
            "Payment request `to` DID cannot be empty".to_string(),
        ));
    }
    human_money_core::ValidatedUserId::parse(payload.to.trim())
        .map_err(|e| MarketError::Identity(format!("Invalid payment request `to` DID: {}", e)))?;

    human_money_core::services::geo::validate_geo_list(&payload.geo)
        .map_err(|e| MarketError::Validation(format!("Invalid payment request geo: {}", e)))?;

    for (label, val) in [
        ("name", &payload.name),
        ("standard_uuid", &payload.standard_uuid),
        ("standard_name", &payload.standard_name),
        ("unit", &payload.unit),
    ] {
        if let Some(s) = val {
            if s.chars().count() > MAX_PAYMENT_REQUEST_TEXT_CHARS || s.len() > MAX_RAW_TITLE_BYTES {
                return Err(MarketError::Validation(format!(
                    "Payment request `{}` exceeds maximum length",
                    label
                )));
            }
        }
    }
    if let Some(ref amount) = payload.amount {
        if amount.chars().count() > MAX_PAYMENT_REQUEST_AMOUNT_CHARS || amount.len() > 64 {
            return Err(MarketError::Validation(
                "Payment request `amount` exceeds maximum length".to_string(),
            ));
        }
    }
    if let Some(ref note) = payload.note {
        if note.chars().count() > MAX_PAYMENT_REQUEST_NOTE_CHARS
            || note.len() > MAX_RAW_MESSAGE_TEXT_BYTES
        {
            return Err(MarketError::Validation(
                "Payment request `note` exceeds maximum length".to_string(),
            ));
        }
    }
    if let Some(ref jwt) = payload.own_wot_list_sd_jwt {
        if jwt.trim().is_empty() || jwt.len() > MAX_PAYMENT_REQUEST_WOT_JWT_BYTES {
            return Err(MarketError::Validation(format!(
                "Payment request `own_wot_list_sd_jwt` must be non-empty and <= {} bytes",
                MAX_PAYMENT_REQUEST_WOT_JWT_BYTES
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod payment_request_tests {
    use super::*;

    #[test]
    fn payment_request_post_payload_validation_enforces_geo_and_jwt_bounds() {
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let did =
            human_money_core::services::crypto::create_user_id(&sk.verifying_key(), Some("pr"))
                .expect("create did");

        let valid = PaymentRequestPostPayload {
            request_id: "req-1".to_string(),
            to: did.clone(),
            name: Some("Alice".to_string()),
            standard_uuid: Some("minuto-v1".to_string()),
            standard_name: Some("Minuto".to_string()),
            unit: Some("Min".to_string()),
            amount: Some("25.00".to_string()),
            note: Some("Coffee".to_string()),
            is_test: Some(false),
            geo: vec!["51.11:10.93:5".to_string(), "52.52:13.4:20".to_string()],
            own_wot_list_sd_jwt: Some("eyJ.eyJ.sig~disc".to_string()),
        };
        validate_payment_request_post_payload(&valid)
            .expect("valid payment request payload must pass");

        let mut legacy_geohash = valid.clone();
        legacy_geohash.geo = vec!["u0t8".to_string()];
        let err_geo = validate_payment_request_post_payload(&legacy_geohash).unwrap_err();
        assert!(matches!(err_geo, MarketError::Validation(_)));

        let mut bad_radius = valid.clone();
        bad_radius.geo = vec!["51.11:10.93:501".to_string()];
        assert!(matches!(
            validate_payment_request_post_payload(&bad_radius).unwrap_err(),
            MarketError::Validation(_)
        ));

        let mut dup_geo = valid.clone();
        dup_geo.geo = vec!["51.11:10.93:5".to_string(), "51.11:10.93:5".to_string()];
        assert!(matches!(
            validate_payment_request_post_payload(&dup_geo).unwrap_err(),
            MarketError::Validation(_)
        ));

        let mut oversized_jwt = valid.clone();
        oversized_jwt.own_wot_list_sd_jwt = Some("a".repeat(MAX_PAYMENT_REQUEST_WOT_JWT_BYTES + 1));
        assert!(matches!(
            validate_payment_request_post_payload(&oversized_jwt).unwrap_err(),
            MarketError::Validation(_)
        ));
    }
}
