#[path = "src/services/release_keys.rs"]
mod release_keys;

fn main() {
    println!("cargo:rerun-if-env-changed=HUMOCO_DIST_CHANNEL");
    println!("cargo:rerun-if-changed=src/services/release_keys.rs");

    let channel = std::env::var("HUMOCO_DIST_CHANNEL").unwrap_or_else(|_| "dev".to_string());
    if let Err(err) = release_keys::validate_channel_key_configuration(
        &channel,
        release_keys::ACTIVE_RELEASE_PUBKEY_HEX,
        release_keys::BACKUP_RELEASE_PUBKEY_HEX,
    ) {
        panic!("{err}");
    }

    tauri_build::build()
}
