use std::collections::BTreeSet;
use std::io::{Read, Write};

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce, XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use hkdf::Hkdf;
use human_money_core::crypto::{ed25519_pub_to_x25519, get_pubkey_from_user_id};
use human_money_core::ValidatedUserId;
use rand::seq::SliceRandom;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::card::forward_envelope;
use crate::card_store::{haversine_km, parse_coordinates_pair};
use crate::error::MarketError;
use crate::model::{CardEnvelope, StoredCard, MAX_SLOT_RECIPIENTS};
use crate::sd_card::{decoded_items, CardItem};

pub const SLOT_MAGIC: &[u8; 8] = b"HMSLOT02";
pub const SLOT_MULTI_MAGIC: &[u8; 8] = b"HMSLOTM2";
pub const BACKUP_SLOT_MAGIC: &[u8; 8] = b"HMBKP002";
pub const BACKUP_PAD_BLOCK_BYTES: usize = 65_536; // 64 KB
pub const DROP_BACKUP_MAX_BYTES: usize = 5 * 1024 * 1024; // 5 MB, §2
pub const DROP_BACKUP_DELTA_MAX_BYTES: usize = 512 * 1024; // 512 KiB, §2
const BACKUP_SLOT_AEAD_DOMAIN: &[u8] = b"HUMOCO-BACKUP-SLOT-AEAD-V1";
const BACKUP_SLOT_HEADER_AND_NONCE_BYTES: usize = 8 + 4 + 24;
const BACKUP_SLOT_TAG_BYTES: usize = 16;
pub const MAX_DECOMPRESSED_SLOT_BYTES: usize = 8 * 1024 * 1024; // 8 MiB zip-bomb cap
pub const MAX_DECOMPRESSED_BACKUP_BYTES: usize = 16 * 1024 * 1024; // 16 MiB zip-bomb cap
pub const CARD_BUNDLE_WRITER_SIG_DOMAIN: &[u8] = b"HUMOCO-CARD-BUNDLE-WRITER-V1\n";
const RECIPIENT_ENTRY_SIZE: usize = 92; // 32 (eph_pk) + 12 (nonce) + 48 (ct)
const MAX_RECIPIENT_OVERHEAD: usize = 8 + 2 + 256 * RECIPIENT_ENTRY_SIZE + 24 + 16; // 23602 bytes
const PLACEHOLDER_WRITER_SIG_HEX: &str = "a3f8c291e04b7d659281f4a0c3e7b6d2194857a0f3c6e2b8d194a7c5e3f082619d4b7a2c5e8f1036b9c4d7a2e5f801394c7b2a5e8d1f03692a5c8e1b4d7f0368";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CardBundle {
    pub writer_did: String,
    pub writer_sig: String,
    pub envelopes: Vec<CardEnvelope>,
}

/// Computes canonical, domain-separated signing bytes for a `CardBundle`:
/// `b"HUMOCO-CARD-BUNDLE-WRITER-V1\n"`
/// `|| (writer_did.len() as u64).to_be_bytes() || writer_did.as_bytes()`
/// `|| (envelopes.len() as u64).to_be_bytes()`
/// `|| for each env in envelopes: env.hops || (env.card_wire.len() as u64).to_be_bytes() || env.card_wire.as_bytes()`.
pub fn card_bundle_signing_bytes(writer_did: &str, envelopes: &[CardEnvelope]) -> Vec<u8> {
    let extra_bytes: usize = envelopes
        .iter()
        .map(|e| 1usize + 8 + e.card_wire.len())
        .sum();
    let mut buf = Vec::with_capacity(
        CARD_BUNDLE_WRITER_SIG_DOMAIN.len() + 8 + writer_did.len() + 8 + extra_bytes,
    );
    buf.extend_from_slice(CARD_BUNDLE_WRITER_SIG_DOMAIN);
    buf.extend_from_slice(&(writer_did.len() as u64).to_be_bytes());
    buf.extend_from_slice(writer_did.as_bytes());
    buf.extend_from_slice(&(envelopes.len() as u64).to_be_bytes());
    for env in envelopes {
        buf.push(env.hops);
        buf.extend_from_slice(&(env.card_wire.len() as u64).to_be_bytes());
        buf.extend_from_slice(env.card_wire.as_bytes());
    }
    buf
}

fn validate_writer_identity(
    writer_did: &str,
    signing_key: &SigningKey,
) -> Result<String, MarketError> {
    let validated = ValidatedUserId::parse(writer_did)
        .map_err(|e| MarketError::Identity(format!("Invalid CardBundle writer_did: {}", e)))?;
    if writer_did != validated.as_str() {
        return Err(MarketError::Identity(
            "CardBundle writer_did must be canonical without outer whitespace".to_string(),
        ));
    }
    let vk = get_pubkey_from_user_id(validated.as_str()).map_err(|e| {
        MarketError::Identity(format!("Invalid CardBundle writer_did pubkey: {}", e))
    })?;
    if vk.is_weak() {
        return Err(MarketError::Crypto(
            "CardBundle writer_did public key is weak".to_string(),
        ));
    }
    if vk != signing_key.verifying_key() {
        return Err(MarketError::Identity(
            "CardBundle signing_key does not match writer_did public key".to_string(),
        ));
    }
    Ok(validated.into_string())
}

/// Signs `envelopes` with the uploader's Ed25519 `signing_key` bound to canonical `writer_did`.
pub fn sign_card_bundle(
    envelopes: Vec<CardEnvelope>,
    writer_did: &str,
    signing_key: &SigningKey,
) -> Result<CardBundle, MarketError> {
    let canonical_did = validate_writer_identity(writer_did, signing_key)?;
    let msg = card_bundle_signing_bytes(&canonical_did, &envelopes);
    let sig = signing_key.sign(&msg);
    Ok(CardBundle {
        writer_did: canonical_did,
        writer_sig: hex::encode(sig.to_bytes()),
        envelopes,
    })
}

/// Verifies fail-closed that a `CardBundle` carries a canonical `writer_did`, non-weak Ed25519 key,
/// 128-lowercase-hex `writer_sig`, and valid strict Ed25519 signature over `(writer_did, envelopes)`.
pub fn verify_card_bundle(bundle: &CardBundle) -> Result<(), MarketError> {
    let validated = ValidatedUserId::parse(&bundle.writer_did)
        .map_err(|e| MarketError::Identity(format!("Invalid CardBundle writer_did: {}", e)))?;
    if bundle.writer_did != validated.as_str() {
        return Err(MarketError::Identity(
            "CardBundle writer_did must be canonical without outer whitespace".to_string(),
        ));
    }
    let vk = get_pubkey_from_user_id(&bundle.writer_did).map_err(|e| {
        MarketError::Identity(format!("Invalid CardBundle writer_did pubkey: {}", e))
    })?;
    if vk.is_weak() {
        return Err(MarketError::Crypto(
            "CardBundle writer_did public key is weak".to_string(),
        ));
    }
    if bundle.writer_sig.len() != 128
        || !bundle
            .writer_sig
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(MarketError::Crypto(
            "CardBundle writer_sig must be a 128-character lowercase hex string".to_string(),
        ));
    }
    let mut sig_bytes = [0u8; 64];
    hex::decode_to_slice(&bundle.writer_sig, &mut sig_bytes)
        .map_err(|e| MarketError::Crypto(format!("Invalid CardBundle writer_sig hex: {}", e)))?;
    let sig = Signature::from_bytes(&sig_bytes);
    let msg = card_bundle_signing_bytes(&bundle.writer_did, &bundle.envelopes);
    vk.verify_strict(&msg, &sig).map_err(|e| {
        MarketError::Crypto(format!(
            "CardBundle writer signature verification failed: {}",
            e
        ))
    })
}

/// Verifies a signed `CardBundle` and encodes it to canonical JSON bytes for slot sealing.
pub fn encode_signed_card_bundle(bundle: &CardBundle) -> Result<Vec<u8>, MarketError> {
    verify_card_bundle(bundle)?;
    serde_json::to_vec(bundle).map_err(|e| MarketError::Serialization(e.to_string()))
}

/// Decodes JSON bytes into a `CardBundle` (`#[serde(deny_unknown_fields)]`) and verifies its writer signature fail-closed.
pub fn decode_and_verify_card_bundle(bytes: &[u8]) -> Result<CardBundle, MarketError> {
    let bundle: CardBundle =
        serde_json::from_slice(bytes).map_err(|e| MarketError::Serialization(e.to_string()))?;
    verify_card_bundle(&bundle)?;
    Ok(bundle)
}

/// Computes exact cryptographic envelope overhead for `recipient_count` padded into `{16, 32, 64, 128, 256}`.
pub fn slot_overhead_bytes(recipient_count: usize) -> Result<usize, MarketError> {
    let bucket = target_recipient_bucket(recipient_count)?;
    Ok(8 + 2 + bucket * RECIPIENT_ENTRY_SIZE + 24 + 16)
}

pub(crate) fn deflate_compress(data: &[u8]) -> Result<Vec<u8>, MarketError> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(data)
        .map_err(|e| MarketError::Serialization(format!("Deflate encode failed: {}", e)))?;
    encoder
        .finish()
        .map_err(|e| MarketError::Serialization(format!("Deflate finish failed: {}", e)))
}

pub(crate) fn deflate_decompress_bounded(
    compressed: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, MarketError> {
    let decoder = DeflateDecoder::new(compressed);
    let mut limited = decoder.take((max_bytes + 1) as u64);
    let mut out = Vec::new();
    limited
        .read_to_end(&mut out)
        .map_err(|e| MarketError::Slot(format!("Invalid compressed slot payload: {}", e)))?;
    if out.len() > max_bytes {
        return Err(MarketError::PayloadTooLarge(format!(
            "Decompressed slot payload exceeds {} bytes safety limit",
            max_bytes
        )));
    }
    Ok(out)
}

fn card_relevance_rank(stored: &StoredCard, own_coords: Option<(f64, f64)>, now_secs: u64) -> u64 {
    let items = decoded_items(&stored.card);
    let has_remote = items.iter().any(|(item, _)| match item {
        CardItem::Skill(s) => s.is_remote,
        CardItem::Ad(a) => a.is_remote && a.expires_at > now_secs,
        _ => false,
    });
    match own_coords {
        Some(my_pos) => {
            let their_pos = items.iter().find_map(|(item, _)| match item {
                CardItem::Coordinates(s) => parse_coordinates_pair(s),
                _ => None,
            });
            match their_pos {
                Some(pos) => {
                    let km = haversine_km(my_pos, pos);
                    if km <= 50.0 {
                        0
                    } else if has_remote {
                        1
                    } else {
                        (km / 50.0).ceil() as u64 + 1
                    }
                }
                None => {
                    if has_remote {
                        0
                    } else {
                        5
                    }
                }
            }
        }
        None => u64::from(!has_remote),
    }
}

fn compressed_bundle_len(writer_did: &str, envelopes: &[CardEnvelope]) -> usize {
    #[derive(Serialize)]
    struct BundleRef<'a> {
        writer_did: &'a str,
        writer_sig: &'a str,
        envelopes: &'a [CardEnvelope],
    }
    let json = serde_json::to_vec(&BundleRef {
        writer_did,
        writer_sig: PLACEHOLDER_WRITER_SIG_HEX,
        envelopes,
    })
    .unwrap_or_default();
    deflate_compress(&json)
        .map(|v| v.len())
        .unwrap_or(json.len())
}

/// Builds a prioritized, Deflate-budget-trimmed, writer-signed card bundle without hard card count limits.
#[allow(clippy::too_many_arguments)]
pub fn build_card_bundle(
    own_card_wire: Option<&str>,
    cards: &[&StoredCard],
    own_coords: Option<(f64, f64)>,
    now_secs: u64,
    trust_level_of: &dyn Fn(&str) -> u8,
    recipient_count: usize,
    max_bytes: usize,
    writer_did: &str,
    writer_signing_key: &SigningKey,
) -> Result<CardBundle, MarketError> {
    let canonical_writer_did = validate_writer_identity(writer_did, writer_signing_key)?;
    let mut envelopes = Vec::new();

    if let Some(wire) = own_card_wire {
        envelopes.push(CardEnvelope {
            card_wire: wire.to_string(),
            hops: 1,
        });
    }

    let mut hop1: Vec<(&StoredCard, CardEnvelope, u64)> = Vec::new();
    let mut hop2_plus: Vec<(&StoredCard, CardEnvelope, u64)> = Vec::new();

    for &stored in cards {
        if stored.card.payload.valid_until <= now_secs {
            continue;
        }
        if let Some(env) = forward_envelope(stored) {
            let rank = card_relevance_rank(stored, own_coords, now_secs);
            if stored.hops <= 1 {
                hop1.push((stored, env, rank));
            } else {
                hop2_plus.push((stored, env, rank));
            }
        }
    }

    let cmp_candidates = |(s1, _, r1): &(&StoredCard, CardEnvelope, u64),
                          (s2, _, r2): &(&StoredCard, CardEnvelope, u64)| {
        let t1 = trust_level_of(&s1.card.payload.did);
        let t2 = trust_level_of(&s2.card.payload.did);
        s1.hops
            .cmp(&s2.hops)
            .then_with(|| t2.cmp(&t1))
            .then_with(|| r1.cmp(r2))
            .then_with(|| s2.card.payload.v.cmp(&s1.card.payload.v))
            .then_with(|| s1.card.payload.did.cmp(&s2.card.payload.did))
    };

    hop1.sort_by(cmp_candidates);
    hop2_plus.sort_by(cmp_candidates);

    // Fair 50/50 interleave between Hop-1 and Hop-2+ with full spillover once one pool exhausts
    let mut h1_iter = hop1.into_iter();
    let mut h2_iter = hop2_plus.into_iter();
    loop {
        match (h1_iter.next(), h2_iter.next()) {
            (None, None) => break,
            (Some((_, e1, _)), Some((_, e2, _))) => {
                envelopes.push(e1);
                envelopes.push(e2);
            }
            (Some((_, e1, _)), None) => envelopes.push(e1),
            (None, Some((_, e2, _))) => envelopes.push(e2),
        }
    }

    let overhead = slot_overhead_bytes(recipient_count).unwrap_or(MAX_RECIPIENT_OVERHEAD);
    let payload_budget = max_bytes.saturating_sub(overhead);
    let min_keep = usize::from(own_card_wire.is_some());

    if !envelopes.is_empty()
        && compressed_bundle_len(&canonical_writer_did, &envelopes) > payload_budget
    {
        let mut low = min_keep;
        let mut high = envelopes.len();
        while low < high {
            let mid = (low + high).div_ceil(2);
            if compressed_bundle_len(&canonical_writer_did, &envelopes[..mid]) <= payload_budget {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        envelopes.truncate(low);
    }

    let mut bundle = sign_card_bundle(envelopes, &canonical_writer_did, writer_signing_key)?;
    while bundle.envelopes.len() > min_keep {
        let json =
            serde_json::to_vec(&bundle).map_err(|e| MarketError::Serialization(e.to_string()))?;
        let compressed_len = deflate_compress(&json)
            .map(|v| v.len())
            .unwrap_or(json.len());
        if compressed_len <= payload_budget {
            break;
        }
        bundle.envelopes.pop();
        bundle = sign_card_bundle(bundle.envelopes, &canonical_writer_did, writer_signing_key)?;
    }

    Ok(bundle)
}

fn target_recipient_bucket(count: usize) -> Result<usize, MarketError> {
    if count <= 16 {
        Ok(16)
    } else if count <= 32 {
        Ok(32)
    } else if count <= 64 {
        Ok(64)
    } else if count <= 128 {
        Ok(128)
    } else if count <= 256 {
        Ok(256)
    } else {
        Err(MarketError::Validation(format!(
            "Too many recipients: {} > {}",
            count, MAX_SLOT_RECIPIENTS
        )))
    }
}

pub fn seal_slot_payload(
    plaintext: &[u8],
    readers: &[VerifyingKey],
    max_bytes: usize,
) -> Result<Vec<u8>, MarketError> {
    // 1. Deduplicate readers by pubkey bytes
    let mut seen_keys = BTreeSet::new();
    let mut unique_readers = Vec::new();
    for r in readers {
        if seen_keys.insert(*r.as_bytes()) {
            unique_readers.push(*r);
        }
    }

    let bucket_size = target_recipient_bucket(unique_readers.len())?;

    // 2. Deflate-compress plaintext before AEAD encryption
    let compressed_plaintext = Zeroizing::new(deflate_compress(plaintext)?);

    // 3. Random 32-byte content key k
    let mut k = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut *k);

    // 4. Encrypt compressed payload with XChaCha20Poly1305
    let mut payload_nonce_bytes = [0u8; 24];
    OsRng.fill_bytes(&mut payload_nonce_bytes);
    let payload_nonce = XNonce::from_slice(&payload_nonce_bytes);

    let payload_cipher =
        XChaCha20Poly1305::new_from_slice(&*k).map_err(|e| MarketError::Crypto(e.to_string()))?;
    let payload_ciphertext = payload_cipher
        .encrypt(payload_nonce, compressed_plaintext.as_slice())
        .map_err(|e| MarketError::Crypto(e.to_string()))?;

    // 4. Encapsulate content key for each reader
    let mut recipient_entries: Vec<Vec<u8>> = Vec::with_capacity(bucket_size);

    for reader in &unique_readers {
        let reader_x_pub = ed25519_pub_to_x25519(reader);

        let eph_secret = StaticSecret::random_from_rng(OsRng);
        let eph_pub = X25519PublicKey::from(&eph_secret);

        let shared = eph_secret.diffie_hellman(&reader_x_pub);
        if !shared.was_contributory() || shared.as_bytes() == &[0u8; 32] {
            return Err(MarketError::Crypto(
                "Non-contributory Diffie-Hellman exchange".to_string(),
            ));
        }
        let hkdf = Hkdf::<Sha256>::new(None, shared.as_bytes());
        let mut kek = Zeroizing::new([0u8; 32]);
        hkdf.expand(b"humoco-slot-recipient-kek", &mut *kek)
            .map_err(|e| MarketError::Crypto(format!("HKDF expand failed: {}", e)))?;

        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let kek_cipher = ChaCha20Poly1305::new_from_slice(&*kek)
            .map_err(|e| MarketError::Crypto(e.to_string()))?;
        let enc_k = kek_cipher
            .encrypt(nonce, k.as_ref())
            .map_err(|e| MarketError::Crypto(e.to_string()))?;

        let mut entry = Vec::with_capacity(RECIPIENT_ENTRY_SIZE);
        entry.extend_from_slice(eph_pub.as_bytes());
        entry.extend_from_slice(&nonce_bytes);
        entry.extend_from_slice(&enc_k);
        recipient_entries.push(entry);
    }

    // 5. Add indistinguishable dummy entries up to bucket_size
    while recipient_entries.len() < bucket_size {
        let dummy_secret = StaticSecret::random_from_rng(OsRng);
        let dummy_pub = X25519PublicKey::from(&dummy_secret);

        let mut dummy_nonce = [0u8; 12];
        OsRng.fill_bytes(&mut dummy_nonce);

        let mut dummy_ct = [0u8; 48];
        OsRng.fill_bytes(&mut dummy_ct);

        let mut entry = Vec::with_capacity(RECIPIENT_ENTRY_SIZE);
        entry.extend_from_slice(dummy_pub.as_bytes());
        entry.extend_from_slice(&dummy_nonce);
        entry.extend_from_slice(&dummy_ct);
        recipient_entries.push(entry);
    }

    // 6. Shuffle recipient entries using CSPRNG
    recipient_entries.shuffle(&mut OsRng);

    // 7. Assemble final blob
    let mut blob = Vec::with_capacity(
        8 + 2 + bucket_size * RECIPIENT_ENTRY_SIZE + 24 + payload_ciphertext.len(),
    );
    blob.extend_from_slice(SLOT_MAGIC);
    blob.extend_from_slice(&(bucket_size as u16).to_be_bytes());

    for entry in recipient_entries {
        blob.extend_from_slice(&entry);
    }

    blob.extend_from_slice(&payload_nonce_bytes);
    blob.extend_from_slice(&payload_ciphertext);

    if blob.len() > max_bytes {
        return Err(MarketError::PayloadTooLarge(format!(
            "Sealed SlotBlob length {} exceeds max_bytes {}",
            blob.len(),
            max_bytes
        )));
    }

    Ok(blob)
}

pub fn seal_slot_blob(
    bundle: &CardBundle,
    readers: &[VerifyingKey],
    max_bytes: usize,
) -> Result<Vec<u8>, MarketError> {
    let payload_bytes = encode_signed_card_bundle(bundle)?;
    seal_slot_payload(&payload_bytes, readers, max_bytes)
}

fn check_future_magic_2digit(
    header: &[u8],
    prefix: &[u8; 6],
    max_supported: u32,
    component: &str,
) -> Result<(), MarketError> {
    if header.len() >= 8
        && &header[0..6] == prefix
        && header[6].is_ascii_digit()
        && header[7].is_ascii_digit()
    {
        let ver = ((header[6] - b'0') as u32) * 10 + ((header[7] - b'0') as u32);
        if ver > max_supported {
            return Err(MarketError::UnsupportedFutureFormat {
                component: component.to_string(),
                found: ver,
                max_supported,
            });
        }
    }
    Ok(())
}

fn check_future_multi_magic(header: &[u8]) -> Result<(), MarketError> {
    if header.len() >= 8 && &header[0..7] == b"HMSLOTM" && header[7].is_ascii_digit() {
        let ver = (header[7] - b'0') as u32;
        if ver > 2 {
            return Err(MarketError::UnsupportedFutureFormat {
                component: "MultiClassSlotBlob".to_string(),
                found: ver,
                max_supported: 2,
            });
        }
    }
    Ok(())
}

fn open_single_class_slot_payload(
    blob: &[u8],
    my_x25519_secret: &StaticSecret,
) -> Result<Option<Vec<u8>>, MarketError> {
    if blob.len() < 10 {
        return Err(MarketError::Slot("SlotBlob too short".to_string()));
    }

    if &blob[0..8] != SLOT_MAGIC {
        check_future_magic_2digit(&blob[0..8], b"HMSLOT", 2, "SlotBlob")?;
        check_future_multi_magic(&blob[0..8])?;
        return Err(MarketError::Slot(
            "Invalid SlotBlob magic header".to_string(),
        ));
    }

    let recipient_count = u16::from_be_bytes([blob[8], blob[9]]) as usize;
    if !matches!(recipient_count, 16 | 32 | 64 | 128 | 256) {
        return Err(MarketError::Slot(format!(
            "Invalid SlotBlob recipient bucket count: {}",
            recipient_count
        )));
    }

    let recipients_end = 10 + recipient_count * RECIPIENT_ENTRY_SIZE;
    let min_len = recipients_end + 24 + 16;
    if blob.len() < min_len {
        return Err(MarketError::Slot(format!(
            "SlotBlob too short for {} recipients: {} < {}",
            recipient_count,
            blob.len(),
            min_len
        )));
    }

    let payload_nonce_bytes = &blob[recipients_end..recipients_end + 24];
    let payload_ciphertext = &blob[recipients_end + 24..];
    let payload_nonce = XNonce::from_slice(payload_nonce_bytes);

    let entries_bytes = &blob[10..recipients_end];

    // Trial decryption over all recipient entries
    for chunk in entries_bytes.chunks_exact(RECIPIENT_ENTRY_SIZE) {
        let eph_pub_bytes: [u8; 32] = chunk[..32].try_into().unwrap();
        let nonce_bytes: [u8; 12] = chunk[32..44].try_into().unwrap();
        let enc_k = &chunk[44..92];

        let eph_pub = X25519PublicKey::from(eph_pub_bytes);
        let shared = my_x25519_secret.diffie_hellman(&eph_pub);
        if !shared.was_contributory() {
            continue;
        }

        let hkdf = Hkdf::<Sha256>::new(None, shared.as_bytes());
        let mut kek = Zeroizing::new([0u8; 32]);
        if hkdf
            .expand(b"humoco-slot-recipient-kek", &mut *kek)
            .is_err()
        {
            continue;
        }

        let kek_cipher = match ChaCha20Poly1305::new_from_slice(&*kek) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let nonce = Nonce::from_slice(&nonce_bytes);

        if let Ok(decrypted_k) = kek_cipher.decrypt(nonce, enc_k).map(Zeroizing::new) {
            if decrypted_k.len() == 32 {
                let payload_cipher = XChaCha20Poly1305::new_from_slice(&decrypted_k)
                    .map_err(|e| MarketError::Crypto(e.to_string()))?;
                let compressed_bytes = Zeroizing::new(
                    payload_cipher
                        .decrypt(payload_nonce, payload_ciphertext)
                        .map_err(|_| {
                            MarketError::Crypto("Slot payload authentication failed".to_string())
                        })?,
                );
                let decompressed =
                    deflate_decompress_bounded(&compressed_bytes, MAX_DECOMPRESSED_SLOT_BYTES)?;
                return Ok(Some(decompressed));
            }
        }
    }

    Ok(None)
}

pub fn open_slot_payload(
    blob: &[u8],
    my_x25519_secret: &StaticSecret,
) -> Result<Option<Vec<u8>>, MarketError> {
    if blob.len() < 10 {
        return Err(MarketError::Slot("SlotBlob too short".to_string()));
    }

    if &blob[0..8] == SLOT_MULTI_MAGIC {
        return open_multi_class_slot_blob(blob, my_x25519_secret);
    }

    open_single_class_slot_payload(blob, my_x25519_secret)
}

pub fn open_slot_blob(
    blob: &[u8],
    my_x25519_secret: &StaticSecret,
) -> Result<Option<CardBundle>, MarketError> {
    match open_slot_payload(blob, my_x25519_secret)? {
        Some(bytes) => Ok(Some(decode_and_verify_card_bundle(&bytes)?)),
        None => Ok(None),
    }
}

/// Seals up to 4 distance-class payloads into a single multi-class `SlotBlob`.
///
/// Multi-class slot format:
/// `[b"HMSLOTM2" (8B) || count: u8 || for each class: (blob_len: u32_be || sub_blob_bytes)]`
///
/// Guarantees that a reader in Class 2 cannot decrypt the payload of Class 1.
pub fn seal_multi_class_slot_blob(
    classes: &[(&[u8], &[VerifyingKey])],
    max_total_bytes: usize,
) -> Result<Vec<u8>, MarketError> {
    if classes.is_empty() || classes.len() > 5 {
        return Err(MarketError::Validation(format!(
            "Classes count must be between 1 and 5, got {}",
            classes.len()
        )));
    }

    let mut sub_blobs = Vec::with_capacity(classes.len());
    for (idx, (plaintext, readers)) in classes.iter().enumerate() {
        if readers.is_empty() {
            return Err(MarketError::Validation(format!(
                "Class {} has empty reader list",
                idx + 1
            )));
        }
        let sub_blob = seal_slot_payload(plaintext, readers, max_total_bytes)?;
        sub_blobs.push(sub_blob);
    }

    let total_len: usize = 9 + sub_blobs.iter().map(|b| 4 + b.len()).sum::<usize>();
    if total_len > max_total_bytes {
        return Err(MarketError::PayloadTooLarge(format!(
            "Sealed multi-class slot blob length {} exceeds max_total_bytes {}",
            total_len, max_total_bytes
        )));
    }

    let mut encoded = Vec::with_capacity(total_len);
    encoded.extend_from_slice(SLOT_MULTI_MAGIC);
    encoded.push(classes.len() as u8);

    for sub_blob in &sub_blobs {
        let len_u32 = u32::try_from(sub_blob.len()).map_err(|_| {
            MarketError::PayloadTooLarge(format!(
                "Sub-blob length {} exceeds 32-bit limit",
                sub_blob.len()
            ))
        })?;
        encoded.extend_from_slice(&len_u32.to_be_bytes());
        encoded.extend_from_slice(sub_blob);
    }

    Ok(encoded)
}

fn parse_multi_class_sub_blobs(blob: &[u8]) -> Result<Vec<&[u8]>, MarketError> {
    if blob.len() < 9 {
        return Err(MarketError::Slot(
            "Multi-class SlotBlob too short".to_string(),
        ));
    }

    if &blob[0..8] != SLOT_MULTI_MAGIC {
        check_future_multi_magic(&blob[0..8])?;
        return Err(MarketError::Slot(
            "Invalid multi-class SlotBlob magic header".to_string(),
        ));
    }

    let count = blob[8] as usize;
    if !(1..=5).contains(&count) {
        return Err(MarketError::Slot(format!(
            "Invalid multi-class count: {}",
            count
        )));
    }

    let mut offset = 9usize;
    let mut sub_blobs: Vec<&[u8]> = Vec::with_capacity(count);
    for _ in 0..count {
        let len_end = offset.checked_add(4).ok_or_else(|| {
            MarketError::Slot("Integer overflow in multi-class SlotBlob header".to_string())
        })?;
        if len_end > blob.len() {
            return Err(MarketError::Slot(
                "Truncated class length in multi-class SlotBlob".to_string(),
            ));
        }
        let sub_len = u32::from_be_bytes([
            blob[offset],
            blob[offset + 1],
            blob[offset + 2],
            blob[offset + 3],
        ]) as usize;
        offset = len_end;

        let sub_end = offset.checked_add(sub_len).ok_or_else(|| {
            MarketError::Slot("Integer overflow in multi-class SlotBlob length".to_string())
        })?;
        if sub_end > blob.len() {
            return Err(MarketError::Slot(
                "Truncated sub-blob in multi-class SlotBlob".to_string(),
            ));
        }

        sub_blobs.push(&blob[offset..sub_end]);
        offset = sub_end;
    }

    if offset != blob.len() {
        return Err(MarketError::Slot(
            "Trailing unexpected bytes in multi-class SlotBlob".to_string(),
        ));
    }

    Ok(sub_blobs)
}

/// Opens a multi-class `SlotBlob` and returns the first subpackage decrypted by `my_x25519_secret`.
///
/// Returns `Ok(Some(plaintext))` on the first decrypted class payload, or `Ok(None)` if no class
/// payload was decryptable by this secret. Returns `Err(MarketError::Slot(...))` on invalid magic
/// or truncated/malformed buffers without panicking.
pub fn open_multi_class_slot_blob(
    blob: &[u8],
    my_x25519_secret: &StaticSecret,
) -> Result<Option<Vec<u8>>, MarketError> {
    let sub_blobs = parse_multi_class_sub_blobs(blob)?;
    for sub_blob in sub_blobs {
        if let Some(plaintext) = open_single_class_slot_payload(sub_blob, my_x25519_secret)? {
            return Ok(Some(plaintext));
        }
    }

    Ok(None)
}

/// Opens a multi-class `SlotBlob` (or falls back to single-class) and returns all subpackages decryptable by `my_x25519_secret`.
pub fn open_all_multi_class_slot_blobs(
    blob: &[u8],
    my_x25519_secret: &StaticSecret,
) -> Result<Vec<Vec<u8>>, MarketError> {
    if blob.len() >= 8 && &blob[0..8] != SLOT_MULTI_MAGIC {
        if blob.len() < 10 {
            return Err(MarketError::Slot("SlotBlob too short".to_string()));
        }
        return Ok(open_single_class_slot_payload(blob, my_x25519_secret)?
            .into_iter()
            .collect());
    }
    let sub_blobs = parse_multi_class_sub_blobs(blob)?;
    let mut results = Vec::new();
    for sub_blob in sub_blobs {
        if let Some(plaintext) = open_single_class_slot_payload(sub_blob, my_x25519_secret)? {
            results.push(plaintext);
        }
    }
    Ok(results)
}

fn validate_backup_channel(channel: &str) -> Result<(), MarketError> {
    if matches!(channel, "backup" | "backup_delta") {
        Ok(())
    } else {
        Err(MarketError::Validation(format!(
            "Invalid backup slot channel '{}' (expected 'backup' or 'backup_delta')",
            channel
        )))
    }
}

fn derive_backup_slot_key(master_seed: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>, MarketError> {
    let hk = Hkdf::<Sha256>::new(None, master_seed);
    let mut key = Zeroizing::new([0u8; 32]);
    hk.expand(BACKUP_SLOT_AEAD_DOMAIN, key.as_mut())
        .map_err(|_| MarketError::Crypto("HKDF failed for backup slot key".to_string()))?;
    Ok(key)
}

fn build_backup_slot_aad(channel: &str, ct_len: u32, padded_len: u32) -> Vec<u8> {
    let mut aad = Vec::with_capacity(8 + channel.len() + 1 + 4 + 4);
    aad.extend_from_slice(BACKUP_SLOT_MAGIC);
    aad.extend_from_slice(channel.as_bytes());
    aad.push(0x00);
    aad.extend_from_slice(&ct_len.to_be_bytes());
    aad.extend_from_slice(&padded_len.to_be_bytes());
    aad
}

/// Deflate-compresses, XChaCha20-Poly1305 encrypts (with key derived from `master_seed`),
/// and pads backup container bytes into a fixed 64 KB-multiple slot blob.
///
/// Output format:
/// `[b"HMBKP002" (8B) || ct_len: u32_be (4B) || XNonce (24B) || ciphertext+tag (ct_len B) || CSPRNG pad]`
pub fn seal_backup_slot_bytes(
    hmcbackup_bytes: &[u8],
    max_bytes: usize,
    master_seed: &[u8; 32],
    channel: &str,
) -> Result<Vec<u8>, MarketError> {
    validate_backup_channel(channel)?;
    if hmcbackup_bytes.is_empty() {
        return Err(MarketError::Validation(
            "Backup payload cannot be empty".to_string(),
        ));
    }
    if hmcbackup_bytes.len() > MAX_DECOMPRESSED_BACKUP_BYTES {
        return Err(MarketError::PayloadTooLarge(format!(
            "Backup payload length {} exceeds {} bytes limit",
            hmcbackup_bytes.len(),
            MAX_DECOMPRESSED_BACKUP_BYTES
        )));
    }
    let compressed = deflate_compress(hmcbackup_bytes)?;
    let ct_len = compressed
        .len()
        .checked_add(BACKUP_SLOT_TAG_BYTES)
        .filter(|&len| len <= u32::MAX as usize)
        .ok_or_else(|| {
            MarketError::PayloadTooLarge(
                "Encrypted backup payload exceeds 32-bit limit".to_string(),
            )
        })?;

    let unpadded_len = BACKUP_SLOT_HEADER_AND_NONCE_BYTES + ct_len;
    let remainder = unpadded_len % BACKUP_PAD_BLOCK_BYTES;
    let padded_len = if remainder == 0 {
        unpadded_len
    } else {
        unpadded_len + (BACKUP_PAD_BLOCK_BYTES - remainder)
    };

    if padded_len > max_bytes {
        return Err(MarketError::PayloadTooLarge(format!(
            "Padded backup slot size {} exceeds max allowed {}",
            padded_len, max_bytes
        )));
    }
    let padded_len_u32 = u32::try_from(padded_len).map_err(|_| {
        MarketError::PayloadTooLarge("Padded backup slot size exceeds 32-bit limit".to_string())
    })?;
    let ct_len_u32 = ct_len as u32;

    let key = derive_backup_slot_key(master_seed)?;
    let cipher = XChaCha20Poly1305::new(key.as_ref().into());
    let mut nonce_bytes = [0u8; 24];
    OsRng.fill_bytes(&mut nonce_bytes);
    let aad = build_backup_slot_aad(channel, ct_len_u32, padded_len_u32);
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce_bytes),
            chacha20poly1305::aead::Payload {
                msg: &compressed,
                aad: &aad,
            },
        )
        .map_err(|e| MarketError::Crypto(format!("Backup slot AEAD encryption failed: {}", e)))?;
    if ciphertext.len() != ct_len {
        return Err(MarketError::Crypto(
            "Unexpected backup ciphertext length".to_string(),
        ));
    }

    let mut out = Vec::with_capacity(padded_len);
    out.extend_from_slice(BACKUP_SLOT_MAGIC);
    out.extend_from_slice(&ct_len_u32.to_be_bytes());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);

    let pad_len = padded_len - out.len();
    if pad_len > 0 {
        let mut pad = vec![0u8; pad_len];
        OsRng.fill_bytes(&mut pad);
        out.extend_from_slice(&pad);
    }

    Ok(out)
}

/// Verifies format/version, decrypts XChaCha20-Poly1305 (`master_seed`, `channel`),
/// and bounded-decompresses an encrypted `HMBKP002` backup slot blob.
pub fn open_backup_slot_bytes(
    slot_bytes: &[u8],
    master_seed: &[u8; 32],
    channel: &str,
) -> Result<Vec<u8>, MarketError> {
    if slot_bytes.len() >= 8 {
        check_future_magic_2digit(&slot_bytes[0..8], b"HMBKP0", 2, "BackupSlot")?;
    }
    validate_backup_channel(channel)?;
    if slot_bytes.len() < BACKUP_PAD_BLOCK_BYTES
        || !slot_bytes.len().is_multiple_of(BACKUP_PAD_BLOCK_BYTES)
    {
        return Err(MarketError::Slot(format!(
            "Invalid backup slot size: {} (must be a non-empty multiple of {} bytes)",
            slot_bytes.len(),
            BACKUP_PAD_BLOCK_BYTES
        )));
    }

    if &slot_bytes[0..8] != BACKUP_SLOT_MAGIC {
        return Err(MarketError::Slot(
            "Invalid backup slot magic header".to_string(),
        ));
    }

    let ct_len =
        u32::from_be_bytes([slot_bytes[8], slot_bytes[9], slot_bytes[10], slot_bytes[11]]) as usize;
    let padded_len_u32 = u32::try_from(slot_bytes.len())
        .map_err(|_| MarketError::Slot("Backup slot exceeds 32-bit length".to_string()))?;

    if ct_len <= BACKUP_SLOT_TAG_BYTES
        || BACKUP_SLOT_HEADER_AND_NONCE_BYTES
            .checked_add(ct_len)
            .is_none_or(|end| end > slot_bytes.len())
    {
        return Err(MarketError::Slot(format!(
            "Invalid inner backup payload length: {} in slot size {}",
            ct_len,
            slot_bytes.len()
        )));
    }

    let key = derive_backup_slot_key(master_seed)?;
    let cipher = XChaCha20Poly1305::new(key.as_ref().into());
    let nonce = XNonce::from_slice(&slot_bytes[12..BACKUP_SLOT_HEADER_AND_NONCE_BYTES]);
    let ciphertext = &slot_bytes
        [BACKUP_SLOT_HEADER_AND_NONCE_BYTES..BACKUP_SLOT_HEADER_AND_NONCE_BYTES + ct_len];
    let aad = build_backup_slot_aad(channel, ct_len as u32, padded_len_u32);
    let compressed = cipher
        .decrypt(
            nonce,
            chacha20poly1305::aead::Payload {
                msg: ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| {
            MarketError::Crypto("Backup slot AEAD decryption failed or wrong seed".to_string())
        })?;

    deflate_decompress_bounded(&compressed, MAX_DECOMPRESSED_BACKUP_BYTES)
}
