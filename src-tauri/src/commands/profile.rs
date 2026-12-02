// src-tauri/src/commands/profile.rs
use crate::models::{FrontendError, FrontendQuickContact};
use crate::AppState;

#[tauri::command]
pub fn get_my_quick_contact(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
) -> Result<FrontendQuickContact, FrontendError> {
    get_my_quick_contact_impl(&state, Some(&app))
}

fn compact_sync_url_for_contact_uri(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_https = if let Some(rest) = trimmed.strip_prefix("https://") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("HTTPS://") {
        rest
    } else {
        trimmed
    };
    let no_trailing = without_https.trim_end_matches('/');
    no_trailing
        .strip_suffix("/sync.php")
        .unwrap_or(no_trailing)
        .trim_end_matches('/')
        .to_string()
}

fn resolve_profile_name_fallback(
    service: &human_money_core::app_service::AppService,
    app: Option<&tauri::AppHandle>,
) -> Option<String> {
    use tauri::Manager;
    let profiles = service.list_profiles().unwrap_or_default();
    let candidate = if let Some(app_handle) = app {
        app_handle
            .path()
            .app_data_dir()
            .ok()
            .and_then(|app_dir| {
                let wallet_dir = app_dir.join("wallet_data");
                crate::commands::auth::resolve_active_profile_folder(service, None, &wallet_dir)
                    .ok()
            })
            .and_then(|folder| {
                profiles
                    .iter()
                    .find(|p| p.folder_name == folder)
                    .map(|p| p.profile_name.clone())
            })
    } else if profiles.len() == 1 {
        Some(profiles[0].profile_name.clone())
    } else {
        None
    };
    candidate
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn get_my_quick_contact_impl(
    state: &AppState,
    app: Option<&tauri::AppHandle>,
) -> Result<FrontendQuickContact, FrontendError> {
    let mut service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let (raw_did, profile_display_name) = service
        .with_wallet(|w| {
            let did = w.get_user_id().to_string();
            let p = w.profile.to_public_profile();
            let mut parts = Vec::new();
            if let Some(ref f) = p.first_name {
                let trimmed = f.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
            }
            if let Some(ref l) = p.last_name {
                let trimmed = l.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
            }
            if parts.is_empty() {
                if let Some(ref org) = p.organization {
                    let trimmed = org.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_string());
                    }
                }
            }
            (did, parts.join(" "))
        })
        .map_err(FrontendError::from)?;
    let full_name = if profile_display_name.is_empty() {
        resolve_profile_name_fallback(&service, app).unwrap_or_default()
    } else {
        profile_display_name
    };

    let can_did = crate::state::canonicalize_did(&raw_did)
        .map_err(|e| FrontendError::from(format!("Invalid own user ID: {}", e)))?;
    let trimmed_raw = raw_did.trim();
    let own_did = if let Some((prefix_part, _)) = trimmed_raw.rsplit_once('@') {
        format!("{}@{}", prefix_part, can_did)
    } else {
        can_did
    };
    let my_prefix = human_money_core::crypto::get_prefix_from_user_id(&own_did);

    let policy = state
        .get_or_load_security_policy(&mut service, None)
        .map_err(FrontendError::from)?;
    let own_sync_fe = state
        .get_or_load_own_sync_descriptor(&mut service, None)
        .ok()
        .flatten()
        .map(|d| {
            let mut fe: crate::models::FrontendSyncDescriptor = d.into();
            if fe.status.trim().is_empty() || fe.status.eq_ignore_ascii_case("unverified") {
                fe.status = "active".to_string();
            }
            fe
        });
    let mut sync_urls: Vec<String> =
        crate::services::sync_endpoints::resolve_active_prioritized_sync_descriptors(
            &policy,
            own_sync_fe.as_ref(),
            &[],
            my_prefix,
            None,
            Some(humoco_market::MAX_CARD_DROPS),
        )
        .into_iter()
        .map(|d| compact_sync_url_for_contact_uri(d.write_url.trim()))
        .filter(|u| !u.is_empty())
        .collect();

    const MAX_CONTACT_QR_URI_BYTES: usize = humoco_market::MAX_SCREEN_QR_BYTES;
    let mut qr_name: String = full_name.trim().chars().take(40).collect();
    let build_uri = |urls: &[String], name_val: &str| -> String {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer.append_pair("did", &own_did);
        if !name_val.is_empty() {
            serializer.append_pair("name", name_val);
        }
        for u in urls {
            serializer.append_pair("sync", u);
        }
        format!("humoco://contact?{}", serializer.finish())
    };

    let mut uri = build_uri(&sync_urls, &qr_name);
    while sync_urls.len() > 1 && uri.len() > MAX_CONTACT_QR_URI_BYTES {
        sync_urls.pop();
        uri = build_uri(&sync_urls, &qr_name);
    }
    if uri.len() > MAX_CONTACT_QR_URI_BYTES && !qr_name.is_empty() {
        qr_name.clear();
        uri = build_uri(&sync_urls, &qr_name);
    }

    let qr_svg = humoco_market::encode_qr_svg(uri.as_bytes()).ok();

    Ok(FrontendQuickContact {
        did: own_did,
        name: full_name,
        sync_urls,
        uri,
        qr_svg,
    })
}

/// Encodes a short arbitrary text payload (e.g. a humoco://pay URI or base64 bundle)
/// into a crisp black-and-white QR code SVG string using humoco_market.
#[tauri::command]
pub fn encode_text_qr_svg(text: String) -> Result<String, FrontendError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(FrontendError::from(
            "QR payload must not be empty".to_string(),
        ));
    }
    if trimmed.len() > humoco_market::MAX_SCREEN_QR_BYTES {
        return Err(FrontendError::from(format!(
            "QR payload exceeds maximum QR capacity of {} bytes",
            humoco_market::MAX_SCREEN_QR_BYTES
        )));
    }
    humoco_market::encode_qr_svg(trimmed.as_bytes()).map_err(FrontendError::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_get_my_quick_contact_formats_uri_and_svg() {
        let temp_dir = TempDirGuard(std::env::temp_dir().join(format!(
            "humoco_quick_contact_test_{}",
            uuid::Uuid::new_v4()
        )));
        let password = "test-password-123";
        let mut alice_service = crate::test_support::setup_test_app(
            &temp_dir.0,
            "Alice Schnell",
            crate::test_support::ALICE_PHRASE,
            password,
        );

        alice_service
            .update_public_profile(
                human_money_core::models::profile::PublicProfile {
                    first_name: Some("Alice".to_string()),
                    last_name: Some("Schnell".to_string()),
                    ..Default::default()
                },
                Some(password),
            )
            .unwrap();

        let state = crate::test_support::create_test_state(alice_service);

        // Add both a selected friend/own sync and a public sync with distinct read_url vs write_url
        state.set_cached_security_policy(Some(crate::settings::SecurityPolicy {
            market_selected_syncs: vec![crate::models::FrontendSyncDescriptor {
                write_url: "https://own.example.com/sync.php".to_string(),
                read_url: "https://own.example.com/d-own12345".to_string(),
                drop_pub: crate::test_support::test_ed25519_pub_hex(0x11),
                status: "active".to_string(),
                ..Default::default()
            }],
            public_syncs: vec![crate::settings::StoredPublicSync {
                write_url: "https://sync.example.com/sync.php".to_string(),
                read_url: "https://sync.example.com/d-pub67890".to_string(),
                access_pubkey: crate::test_support::test_ed25519_pub_hex(0x22),
                drop_pub: crate::test_support::test_ed25519_pub_hex(0x33),
                enabled: true,
                authorized_channels: vec!["card".to_string()],
                register_url: None,
                ..Default::default()
            }],
            ..Default::default()
        }));

        let quick =
            get_my_quick_contact_impl(&state, None).expect("get_my_quick_contact should succeed");

        assert!(
            quick.did.starts_with("pc:") && quick.did.contains("@did:key:"),
            "Expected subaccount prefix from setup_test_app in quick.did, got {}",
            quick.did
        );
        assert_eq!(quick.name, "Alice Schnell");
        assert_eq!(
            quick.sync_urls,
            vec![
                "own.example.com".to_string(),
                "sync.example.com".to_string(),
            ],
            "QuickContact must export compact write_url without https:// and /sync.php"
        );
        assert!(quick.uri.starts_with("humoco://contact?"));
        assert!(quick.uri.contains("did=pc%3A") && quick.uri.contains("%40did%3Akey%3A"));
        assert!(quick.uri.contains("name=Alice+Schnell"));
        assert!(quick.uri.contains("sync=own.example.com"));
        assert!(quick.uri.contains("sync=sync.example.com"));
        assert!(!quick.uri.contains("d-own12345"));
        assert!(!quick.uri.contains("d-pub67890"));
        let svg = quick.qr_svg.expect("quick contact must produce QR SVG");
        assert!(svg.contains("<svg") && svg.contains("</svg>"));
    }

    #[test]
    fn test_encode_text_qr_svg_valid_and_limits() {
        let valid = encode_text_qr_svg("humoco://pay?to=did:key:z6MkpAlice&amount=10".to_string())
            .expect("valid URI should encode as QR SVG");
        assert!(valid.contains("<svg"));

        let max_valid = encode_text_qr_svg("a".repeat(humoco_market::MAX_SCREEN_QR_BYTES))
            .expect("exact MAX_SCREEN_QR_BYTES boundary must succeed");
        assert!(max_valid.contains("<svg"));

        let empty_err = encode_text_qr_svg("   ".to_string()).unwrap_err();
        assert!(empty_err.message.contains("empty"));

        let oversized = "x".repeat(humoco_market::MAX_SCREEN_QR_BYTES + 1);
        let size_err = encode_text_qr_svg(oversized).unwrap_err();
        assert!(size_err.message.contains("capacity"));
    }

    #[test]
    fn test_get_my_quick_contact_preserves_subaccount_prefix() {
        let temp_dir = TempDirGuard(
            std::env::temp_dir().join(format!("humoco_quick_sub_test_{}", uuid::Uuid::new_v4())),
        );
        let password = "test-password-123";
        let mut service = human_money_core::app_service::AppService::new(&temp_dir.0).unwrap();
        service
            .create_profile(
                "Alice Laden",
                crate::test_support::ALICE_PHRASE,
                None,
                Some("laden"),
                password,
                human_money_core::MnemonicLanguage::English,
                "inst-sub-1".to_string(),
                true,
                human_money_core::ProfileCreationOrigin::Fresh,
            )
            .unwrap();
        service.unlock_session(password, 3600).unwrap();

        let state = crate::test_support::create_test_state(service);
        let quick = get_my_quick_contact_impl(&state, None)
            .expect("subaccount quick contact should succeed");
        assert!(
            quick.did.starts_with("laden:"),
            "Expected subaccount prefix in quick.did, got {}",
            quick.did
        );
        assert!(quick.did.contains("@did:key:"));
        assert!(
            quick.uri.contains("did=laden%3A"),
            "Expected URL-encoded prefix in URI, got {}",
            quick.uri
        );

        // Also explicitly verify a pure root profile (prefix = None) exports bare did:key:...
        let root_dir = TempDirGuard(
            std::env::temp_dir().join(format!("humoco_quick_root_test_{}", uuid::Uuid::new_v4())),
        );
        let mut root_service = human_money_core::app_service::AppService::new(&root_dir.0).unwrap();
        root_service
            .create_profile(
                "Alice Pure Root",
                crate::test_support::ALICE_PHRASE,
                None,
                None,
                password,
                human_money_core::MnemonicLanguage::English,
                "inst-root-1".to_string(),
                true,
                human_money_core::ProfileCreationOrigin::Fresh,
            )
            .unwrap();
        root_service.unlock_session(password, 3600).unwrap();
        let root_state = crate::test_support::create_test_state(root_service);
        let root_quick = get_my_quick_contact_impl(&root_state, None)
            .expect("root quick contact should succeed");
        assert!(
            root_quick.did.starts_with("did:key:"),
            "Root profile must export bare did:key, got {}",
            root_quick.did
        );
    }

    #[test]
    fn s11_f2_quick_contact_excludes_revoked_and_accepts_uppercase_scheme() {
        let dir = TempDirGuard(
            std::env::temp_dir().join(format!("humoco_quick_revoked_{}", uuid::Uuid::new_v4())),
        );
        let pw = "pw123";
        let mut service = human_money_core::app_service::AppService::new(&dir.0).unwrap();
        service
            .create_profile(
                "Alice Quick",
                crate::test_support::ALICE_PHRASE,
                None,
                None,
                pw,
                human_money_core::MnemonicLanguage::English,
                "inst-q-1".to_string(),
                true,
                human_money_core::ProfileCreationOrigin::Fresh,
            )
            .unwrap();
        service.unlock_session(pw, 3600).unwrap();
        let state = crate::test_support::create_test_state(service);
        {
            let mut svc = state.service.lock().unwrap();
            let pol = crate::settings::SecurityPolicy {
                market_selected_syncs: vec![
                    crate::models::FrontendSyncDescriptor {
                        write_url: "https://revoked-selected.example/sync.php".to_string(),
                        read_url: "https://revoked-selected.example/data".to_string(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0x11),
                        status: "revoked".to_string(),
                        ..Default::default()
                    },
                    crate::models::FrontendSyncDescriptor {
                        write_url: "HTTPS://UPPER.EXAMPLE/sync.php".to_string(),
                        read_url: "https://upper.example/data".to_string(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0x22),
                        status: "active".to_string(),
                        ..Default::default()
                    },
                ],
                public_syncs: vec![
                    crate::settings::StoredPublicSync {
                        write_url: "https://revoked-public.example/sync.php".to_string(),
                        read_url: "https://revoked-public.example/data".to_string(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0x33),
                        access_pubkey: crate::test_support::test_ed25519_pub_hex(0x34),
                        enabled: true,
                        status: "revoked".to_string(),
                        ..Default::default()
                    },
                    crate::settings::StoredPublicSync {
                        write_url: "https://active-public.example/sync.php".to_string(),
                        read_url: "https://active-public.example/data".to_string(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0x44),
                        access_pubkey: crate::test_support::test_ed25519_pub_hex(0x45),
                        enabled: true,
                        status: "active".to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            state.save_security_policy(&mut svc, pol, Some(pw)).unwrap();
        }

        let quick = get_my_quick_contact_impl(&state, None).unwrap();
        assert_eq!(
            quick.sync_urls,
            vec![
                "UPPER.EXAMPLE".to_string(),
                "active-public.example".to_string()
            ]
        );
    }

    #[test]
    fn test_compact_sync_url_and_quick_contact_dedup_cap_and_org_fallback() {
        assert_eq!(
            compact_sync_url_for_contact_uri(" https://a.example/sync.php/ "),
            "a.example"
        );
        assert_eq!(
            compact_sync_url_for_contact_uri("HTTPS://B.EXAMPLE/sub/sync.php"),
            "B.EXAMPLE/sub"
        );
        assert_eq!(
            compact_sync_url_for_contact_uri("http://c.example/path///"),
            "http://c.example/path"
        );

        let dir = TempDirGuard(crate::test_support::temp_test_dir(
            "quick_contact_dedup_org",
        ));
        let pw = "pw-dedup";
        let mut svc = crate::test_support::setup_test_app(
            &dir.0,
            "Org User",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        svc.update_public_profile(
            human_money_core::models::profile::PublicProfile {
                first_name: Some("  ".to_string()),
                last_name: None,
                organization: Some(" Bakery Co ".to_string()),
                ..Default::default()
            },
            Some(pw),
        )
        .unwrap();
        let state = crate::test_support::create_test_state(svc);
        state.set_cached_security_policy(Some(crate::settings::SecurityPolicy {
            market_selected_syncs: vec![crate::models::FrontendSyncDescriptor {
                write_url: "https://one.example/sync.php".to_string(),
                read_url: "https://one.example/d".to_string(),
                drop_pub: crate::test_support::test_ed25519_pub_hex(0x11),
                status: "active".to_string(),
                ..Default::default()
            }],
            public_syncs: vec![
                crate::settings::StoredPublicSync {
                    write_url: "https://disabled.example/sync.php".to_string(),
                    read_url: "https://disabled.example/d".to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x12),
                    access_pubkey: crate::test_support::test_ed25519_pub_hex(0x51),
                    enabled: false,
                    status: "active".to_string(),
                    ..Default::default()
                },
                crate::settings::StoredPublicSync {
                    write_url: "https://one.example/sync.php/".to_string(),
                    read_url: "https://one.example/d".to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x11),
                    access_pubkey: crate::test_support::test_ed25519_pub_hex(0x52),
                    enabled: true,
                    status: "active".to_string(),
                    ..Default::default()
                },
                crate::settings::StoredPublicSync {
                    write_url: "https://two.example/sync.php".to_string(),
                    read_url: "https://two.example/d".to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x13),
                    access_pubkey: crate::test_support::test_ed25519_pub_hex(0x53),
                    enabled: true,
                    status: "active".to_string(),
                    ..Default::default()
                },
                crate::settings::StoredPublicSync {
                    write_url: "https://three.example/sync.php".to_string(),
                    read_url: "https://three.example/d".to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x14),
                    access_pubkey: crate::test_support::test_ed25519_pub_hex(0x54),
                    enabled: true,
                    status: "active".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }));

        let quick = get_my_quick_contact_impl(&state, None).unwrap();
        assert_eq!(quick.name, "Bakery Co");
        assert_eq!(
            quick.sync_urls,
            vec![
                "one.example".to_string(),
                "two.example".to_string(),
                "three.example".to_string(),
            ]
        );
        assert!(quick.uri.len() <= 600);

        // Overlong URLs force URI trim from 3 down while preserving <= 600B and >= 1 URL
        let long_host_a = format!("https://{}.example/sync.php", "a".repeat(160));
        let long_host_b = format!("https://{}.example/sync.php", "b".repeat(160));
        let long_host_c = format!("https://{}.example/sync.php", "c".repeat(160));
        state.set_cached_security_policy(Some(crate::settings::SecurityPolicy {
            market_selected_syncs: vec![
                crate::models::FrontendSyncDescriptor {
                    write_url: long_host_a,
                    read_url: "https://a.example/d".to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x11),
                    status: "active".to_string(),
                    ..Default::default()
                },
                crate::models::FrontendSyncDescriptor {
                    write_url: long_host_b,
                    read_url: "https://b.example/d".to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x12),
                    status: "active".to_string(),
                    ..Default::default()
                },
                crate::models::FrontendSyncDescriptor {
                    write_url: long_host_c,
                    read_url: "https://c.example/d".to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x13),
                    status: "active".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }));
        let trimmed = get_my_quick_contact_impl(&state, None).unwrap();
        assert!(!trimmed.sync_urls.is_empty());
        assert!(trimmed.sync_urls.len() < 3);
        assert!(trimmed.uri.len() <= 600);
        assert!(trimmed.sync_urls[0].starts_with("aaaaaaaaaa"));
    }

    #[test]
    fn test_get_my_quick_contact_falls_back_to_profile_name_when_public_profile_empty() {
        let root_dir = TempDirGuard(
            std::env::temp_dir().join(format!("humoco_quick_name_fb_{}", uuid::Uuid::new_v4())),
        );
        let password = "test-password-123";
        let mut root_service = human_money_core::app_service::AppService::new(&root_dir.0).unwrap();
        root_service
            .create_profile(
                "Alice Fallback",
                crate::test_support::ALICE_PHRASE,
                None,
                None,
                password,
                human_money_core::MnemonicLanguage::English,
                "inst-fb-1".to_string(),
                true,
                human_money_core::ProfileCreationOrigin::Fresh,
            )
            .unwrap();
        root_service.unlock_session(password, 3600).unwrap();

        let state = crate::test_support::create_test_state(root_service);
        let quick = get_my_quick_contact_impl(&state, None).unwrap();
        assert_eq!(quick.name, "Alice Fallback");
        assert!(
            quick.uri.contains("name=Alice+Fallback"),
            "Expected fallback profile_name in URI, got {}",
            quick.uri
        );
    }
}
