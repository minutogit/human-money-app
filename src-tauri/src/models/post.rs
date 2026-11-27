use serde::{Deserialize, Serialize};

use crate::models::FrontendSyncDescriptor;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPostDepositResult {
    pub deposited_to: usize,
    #[serde(default)]
    pub recipient_deposited_to: usize,
    pub msg_id: String,
    #[serde(default)]
    pub deferred_count: usize,
    #[serde(default)]
    pub queued_for_next_flush: bool,
    pub errors: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPendingSignRequest {
    pub msg_id: String,
    pub sender_did: String,
    pub sender_name: Option<String>,
    pub created_at: u64,
    pub reply_syncs: Vec<FrontendSyncDescriptor>,
    pub container_bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPendingWotHandshake {
    pub msg_id: String,
    pub sender_did: String,
    pub sender_name: Option<String>,
    pub proposed_level: u8,
    pub reply_requested: bool,
    pub created_at: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendThreadMessage {
    pub msg_id: String,
    pub sender: String, // "me" | "them"
    pub text: String,
    pub created_at: u64,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FrontendThreadContext {
    Direct,
    Ad {
        #[serde(rename = "adId")]
        ad_id: String,
        #[serde(rename = "adTitle")]
        ad_title: String,
    },
    Skill {
        #[serde(rename = "skillTitle")]
        skill_title: String,
    },
}

impl<'de> serde::Deserialize<'de> for FrontendThreadContext {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
        enum FrontendThreadContextWire {
            Direct {},
            Ad {
                #[serde(rename = "adId")]
                ad_id: String,
                #[serde(rename = "adTitle")]
                ad_title: String,
            },
            Skill {
                #[serde(rename = "skillTitle")]
                skill_title: String,
            },
        }

        match FrontendThreadContextWire::deserialize(deserializer)? {
            FrontendThreadContextWire::Direct {} => Ok(Self::Direct),
            FrontendThreadContextWire::Ad { ad_id, ad_title } => Ok(Self::Ad { ad_id, ad_title }),
            FrontendThreadContextWire::Skill { skill_title } => Ok(Self::Skill { skill_title }),
        }
    }
}

impl From<FrontendThreadContext> for humoco_market::ThreadContext {
    fn from(ctx: FrontendThreadContext) -> Self {
        match ctx {
            FrontendThreadContext::Direct => Self::Direct,
            FrontendThreadContext::Ad { ad_id, ad_title } => Self::Ad { ad_id, ad_title },
            FrontendThreadContext::Skill { skill_title } => Self::Skill { skill_title },
        }
    }
}

impl From<humoco_market::ThreadContext> for FrontendThreadContext {
    fn from(ctx: humoco_market::ThreadContext) -> Self {
        match ctx {
            humoco_market::ThreadContext::Direct => Self::Direct,
            humoco_market::ThreadContext::Ad { ad_id, ad_title } => Self::Ad { ad_id, ad_title },
            humoco_market::ThreadContext::Skill { skill_title } => Self::Skill { skill_title },
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendMessageThread {
    pub thread_id: String,
    pub context: FrontendThreadContext,
    pub counterparty_did: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterparty_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterparty_picture_url: Option<String>,
    pub is_contact: bool,
    pub created_at: u64,
    pub updated_at: u64,
    pub unread: bool,
    pub reply_syncs: Vec<FrontendSyncDescriptor>,
    pub messages: Vec<FrontendThreadMessage>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendUnsupportedPostItem {
    pub msg_id: String,
    pub sender_did: String,
    pub sender_name: Option<String>,
    pub payload_type: String,
    pub created_at: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPendingTolerancePayment {
    pub msg_id: String,
    pub sender_did: String,
    pub sender_name: Option<String>,
    pub created_at: u64,
    pub zone: String, // "soft" | "critical"
    pub error_message: String,
    pub has_conflict: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPendingPaymentRequest {
    pub msg_id: String,
    pub request_id: String,
    pub sender_did: String,
    pub sender_name: Option<String>,
    pub name: Option<String>,
    pub standard_uuid: Option<String>,
    pub standard_name: Option<String>,
    pub unit: Option<String>,
    pub amount: Option<String>,
    pub note: Option<String>,
    pub is_test: Option<bool>,
    #[serde(default)]
    pub geo: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ephemeral_wot_list: Option<String>,
    pub created_at: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPostInboxSummary {
    pub pending_sign_requests: Vec<FrontendPendingSignRequest>,
    pub pending_wot_handshakes: Vec<FrontendPendingWotHandshake>,
    #[serde(default)]
    pub pending_payment_requests: Vec<FrontendPendingPaymentRequest>,
    pub message_threads: Vec<FrontendMessageThread>,
    pub unacknowledged_payments: Vec<String>,
    #[serde(default)]
    pub unsupported_messages: Vec<FrontendUnsupportedPostItem>,
    #[serde(default)]
    pub pending_tolerance_payments: Vec<FrontendPendingTolerancePayment>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPostSyncResult {
    pub uploaded_to: usize,
    pub polled_syncs: usize,
    pub imported_payments: usize,
    pub imported_receipts: usize,
    pub imported_signatures: usize,
    pub new_sign_requests: usize,
    pub new_wot_handshakes: usize,
    #[serde(default)]
    pub new_payment_requests: usize,
    #[serde(default)]
    pub imported_wot_lists: usize,
    pub new_message_threads: usize,
    pub new_thread_messages: usize,
    #[serde(default)]
    pub new_tolerance_payments: usize,
    pub pruned_boxes: usize,
    #[serde(default)]
    pub deferred_outbox_boxes: usize,
    #[serde(default)]
    pub skipped_wifi_only: bool,
    pub errors: Vec<String>,
    pub retry_after_secs: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::FrontendThreadContext;

    #[test]
    fn s10_x1_frontend_thread_context_camel_case_wire_format_and_deny_unknown_fields() {
        let ad = FrontendThreadContext::Ad {
            ad_id: "0123456789abcdef".to_string(),
            ad_title: "Forest Honey".to_string(),
        };
        let ad_json = serde_json::to_string(&ad).unwrap();
        assert_eq!(
            ad_json,
            r#"{"kind":"ad","adId":"0123456789abcdef","adTitle":"Forest Honey"}"#
        );
        assert_eq!(
            serde_json::from_str::<FrontendThreadContext>(&ad_json).unwrap(),
            ad
        );

        let skill = FrontendThreadContext::Skill {
            skill_title: "Carpentry".to_string(),
        };
        let skill_json = serde_json::to_string(&skill).unwrap();
        assert_eq!(skill_json, r#"{"kind":"skill","skillTitle":"Carpentry"}"#);
        assert_eq!(
            serde_json::from_str::<FrontendThreadContext>(&skill_json).unwrap(),
            skill
        );

        let direct = FrontendThreadContext::Direct;
        let direct_json = serde_json::to_string(&direct).unwrap();
        assert_eq!(direct_json, r#"{"kind":"direct"}"#);
        assert_eq!(
            serde_json::from_str::<FrontendThreadContext>(&direct_json).unwrap(),
            direct
        );

        // Zero-Compat: snake_case fields and unknown fields must be rejected.
        let snake_ad_err = serde_json::from_str::<FrontendThreadContext>(
            r#"{"kind":"ad","ad_id":"0123456789abcdef","adTitle":"Forest Honey"}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            snake_ad_err.contains("unknown field") && snake_ad_err.contains("ad_id"),
            "unexpected snake_case ad error: {snake_ad_err}"
        );

        let snake_skill_err = serde_json::from_str::<FrontendThreadContext>(
            r#"{"kind":"skill","skill_title":"Carpentry"}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            snake_skill_err.contains("unknown field") && snake_skill_err.contains("skill_title"),
            "unexpected snake_case skill error: {snake_skill_err}"
        );

        let extra_direct_err =
            serde_json::from_str::<FrontendThreadContext>(r#"{"kind":"direct","extra":1}"#)
                .unwrap_err()
                .to_string();
        assert!(
            extra_direct_err.contains("unknown field") && extra_direct_err.contains("extra"),
            "unexpected extra field error on direct: {extra_direct_err}"
        );

        let extra_ad_err = serde_json::from_str::<FrontendThreadContext>(
            r#"{"kind":"ad","adId":"0123456789abcdef","adTitle":"Forest Honey","extra":1}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            extra_ad_err.contains("unknown field") && extra_ad_err.contains("extra"),
            "unexpected extra field error on ad: {extra_ad_err}"
        );
    }

    #[test]
    fn test_frontend_thread_context_market_roundtrip() {
        let ad = FrontendThreadContext::Ad {
            ad_id: "0123456789abcdef".into(),
            ad_title: "Organic Apples".into(),
        };
        let market_ad = humoco_market::ThreadContext::from(ad.clone());
        assert_eq!(
            market_ad,
            humoco_market::ThreadContext::Ad {
                ad_id: "0123456789abcdef".into(),
                ad_title: "Organic Apples".into(),
            }
        );
        assert_eq!(FrontendThreadContext::from(market_ad), ad);

        for ctx in [
            FrontendThreadContext::Skill {
                skill_title: "Plumbing".into(),
            },
            FrontendThreadContext::Direct,
        ] {
            let market_ctx = humoco_market::ThreadContext::from(ctx.clone());
            assert_eq!(FrontendThreadContext::from(market_ctx), ctx);
        }
    }
}
