// src-tauri/src/services/release_keys.rs
//
// Shared by both `build.rs` (compile-time release channel guard) and `update_service.rs`
// (runtime Ed25519 manifest signature verification). Must stay pure `std` with zero crate imports.

#[allow(dead_code)]
pub const ACTIVE_RELEASE_KEY_ID: &str = "release-v1";
#[allow(dead_code)]
pub const BACKUP_RELEASE_KEY_ID: &str = "backup-v1";

/// Deterministic dev/test placeholder Ed25519 public key (seed `0x51 * 32`, NEVER valid for releases).
pub const PLACEHOLDER_ACTIVE_RELEASE_PUBKEY_HEX: &str =
    "c050c5637a44fa8629fff3cccce2300cb362a63d99d95fc54145266f4332445a";

/// Deterministic dev/test placeholder Ed25519 public key (seed `0x52 * 32`, NEVER valid for releases).
pub const PLACEHOLDER_BACKUP_RELEASE_PUBKEY_HEX: &str =
    "2012cb90ca60e8e5d8daf66e2272d2233e0486d557e8c66141ed8920177d7eb7";

// TODO(v1.0-launch): Replace both placeholder public keys with offline-generated production
// Ed25519 release public keys before building any release channel binary.
pub const ACTIVE_RELEASE_PUBKEY_HEX: &str = PLACEHOLDER_ACTIVE_RELEASE_PUBKEY_HEX;
pub const BACKUP_RELEASE_PUBKEY_HEX: &str = PLACEHOLDER_BACKUP_RELEASE_PUBKEY_HEX;

pub const RELEASE_CHANNELS: &[&str] = &[
    "nsis", "dmg", "appimage", "deb", "apk", "fdroid", "play", "ios",
];

pub fn is_release_channel(channel: &str) -> bool {
    RELEASE_CHANNELS.contains(&channel)
}

fn is_valid_pubkey_hex(hex_str: &str) -> bool {
    hex_str.len() == 64 && hex_str.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn validate_channel_key_configuration(
    channel: &str,
    active_hex: &str,
    backup_hex: &str,
) -> Result<(), String> {
    if !is_release_channel(channel) {
        return Ok(());
    }
    if active_hex.is_empty()
        || backup_hex.is_empty()
        || !is_valid_pubkey_hex(active_hex)
        || !is_valid_pubkey_hex(backup_hex)
    {
        return Err(format!(
            "Invalid Ed25519 release public key format for release channel '{channel}'."
        ));
    }
    if active_hex.eq_ignore_ascii_case(PLACEHOLDER_ACTIVE_RELEASE_PUBKEY_HEX)
        || backup_hex.eq_ignore_ascii_case(PLACEHOLDER_BACKUP_RELEASE_PUBKEY_HEX)
        || active_hex.eq_ignore_ascii_case(PLACEHOLDER_BACKUP_RELEASE_PUBKEY_HEX)
        || backup_hex.eq_ignore_ascii_case(PLACEHOLDER_ACTIVE_RELEASE_PUBKEY_HEX)
    {
        return Err(format!(
            "Refusing to build release channel '{channel}' with placeholder release public keys. Generate real offline release keys (`release-v1` + `backup-v1`) and update `src-tauri/src/services/release_keys.rs`."
        ));
    }
    if active_hex.eq_ignore_ascii_case(backup_hex) {
        return Err(format!(
            "Active and backup release public keys must be distinct for release channel '{channel}'."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_channel_rejects_placeholder_keys_and_accepts_dev() {
        assert!(validate_channel_key_configuration(
            "dev",
            PLACEHOLDER_ACTIVE_RELEASE_PUBKEY_HEX,
            PLACEHOLDER_BACKUP_RELEASE_PUBKEY_HEX
        )
        .is_ok());

        for ch in RELEASE_CHANNELS {
            let err = validate_channel_key_configuration(
                ch,
                PLACEHOLDER_ACTIVE_RELEASE_PUBKEY_HEX,
                PLACEHOLDER_BACKUP_RELEASE_PUBKEY_HEX,
            )
            .expect_err("release channel must reject placeholder keys");
            assert!(
                err.contains("placeholder release public keys"),
                "unexpected error for {ch}: {err}"
            );
        }

        let real_a = "11".repeat(32);
        let real_b = "22".repeat(32);
        for ch in RELEASE_CHANNELS {
            assert!(validate_channel_key_configuration(ch, &real_a, &real_b).is_ok());
        }
        let dup_err = validate_channel_key_configuration("apk", &real_a, &real_a)
            .expect_err("duplicate active/backup keys must be rejected");
        assert!(
            dup_err.contains("must be distinct"),
            "unexpected error: {dup_err}"
        );

        let fmt_err = validate_channel_key_configuration("apk", "short", &real_b)
            .expect_err("malformed hex key must be rejected");
        assert!(
            fmt_err.contains("Invalid Ed25519 release public key format"),
            "unexpected error: {fmt_err}"
        );
    }
}
