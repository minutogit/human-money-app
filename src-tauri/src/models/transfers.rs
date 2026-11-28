// src-tauri/src/models/transfers.rs
use human_money_core::wallet::coin_selection::{
    RankedVoucher, RoundUpOption, ScoreBreakdown, SelectionReason, TransferPlan,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendScoreBreakdown {
    pub s_closure: i64,
    pub s_wot: i64,
    pub s_geo: i64,
    pub s_routing: i64,
    pub s_eigen: i64,
    pub s_age: i64,
    pub s_chain: i64,
    pub s_fit: i64,
}

impl From<ScoreBreakdown> for FrontendScoreBreakdown {
    fn from(b: ScoreBreakdown) -> Self {
        Self {
            s_closure: b.s_closure,
            s_wot: b.s_wot,
            s_geo: b.s_geo,
            s_routing: b.s_routing,
            s_eigen: b.s_eigen,
            s_age: b.s_age,
            s_chain: b.s_chain,
            s_fit: b.s_fit,
        }
    }
}

fn reason_to_string(r: &SelectionReason) -> String {
    match r {
        SelectionReason::ExactMatch => "exactMatch".to_string(),
        SelectionReason::SubsetExact => "subsetExact".to_string(),
        SelectionReason::Greedy => "greedy".to_string(),
        SelectionReason::NotSelected => "notSelected".to_string(),
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendRankedVoucher {
    pub local_instance_id: String,
    pub score: i64,
    pub breakdown: FrontendScoreBreakdown,
    pub reason: String,
    pub amount: String,
    pub standard_uuid: String,
}

impl From<RankedVoucher> for FrontendRankedVoucher {
    fn from(r: RankedVoucher) -> Self {
        Self {
            local_instance_id: r.local_instance_id,
            score: r.score,
            breakdown: r.breakdown.into(),
            reason: reason_to_string(&r.reason),
            amount: r.amount.to_string(),
            standard_uuid: r.standard_uuid,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendRoundUpOption {
    pub amount: String,
    pub delta: String,
    pub voucher_count: usize,
}

impl From<RoundUpOption> for FrontendRoundUpOption {
    fn from(o: RoundUpOption) -> Self {
        Self {
            amount: o.amount.to_string(),
            delta: o.delta.to_string(),
            voucher_count: o.voucher_count,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendTransferPlan {
    pub selected: Vec<FrontendRankedVoucher>,
    pub total_selected: String,
    pub target: String,
    pub needs_split: bool,
    pub plan_reason: String,
    pub min_recipient_trust_percent: Option<u8>,
    pub round_up_options: Vec<FrontendRoundUpOption>,
}

impl From<TransferPlan> for FrontendTransferPlan {
    fn from(p: TransferPlan) -> Self {
        Self {
            selected: p.selected.into_iter().map(|r| r.into()).collect(),
            total_selected: p.total_selected.to_string(),
            target: p.target.to_string(),
            needs_split: p.needs_split,
            plan_reason: reason_to_string(&p.plan_reason),
            min_recipient_trust_percent: None,
            round_up_options: p.round_up_options.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendCheckoutReleaseVerdict {
    pub outcome: String,
    pub can_release_goods_automatically: bool,
    pub requires_merchant_approval: bool,
    pub is_goods_release_authorized: bool,
    pub merchant_warning: Option<String>,
    pub reduced_guarantor_protection: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest_revision: Option<u64>,
}

impl From<human_money_core::models::layer2_api::CheckoutReleaseVerdict>
    for FrontendCheckoutReleaseVerdict
{
    fn from(v: human_money_core::models::layer2_api::CheckoutReleaseVerdict) -> Self {
        let outcome_str = match &v.outcome {
            human_money_core::models::layer2_api::L2ProcessingOutcome::Confirmed { .. } => {
                "Confirmed".to_string()
            }
            human_money_core::models::layer2_api::L2ProcessingOutcome::OfflineOnly => {
                "OfflineOnly".to_string()
            }
            human_money_core::models::layer2_api::L2ProcessingOutcome::Yellow { reason } => {
                format!("Yellow:{}", reason)
            }
            human_money_core::models::layer2_api::L2ProcessingOutcome::Quarantined { reason } => {
                format!("Quarantined:{}", reason)
            }
        };

        Self {
            outcome: outcome_str,
            can_release_goods_automatically: v.can_release_goods_automatically,
            requires_merchant_approval: v.requires_merchant_approval,
            is_goods_release_authorized: v.is_goods_release_authorized,
            merchant_warning: v.merchant_warning,
            reduced_guarantor_protection: false,
            manifest_revision: None,
        }
    }
}
