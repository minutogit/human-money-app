const REHEARSAL_INTERVAL_SECS: [u64; 5] =
    [86_400, 7 * 86_400, 30 * 86_400, 90 * 86_400, 180 * 86_400];

mod complete;
mod emergency_kit;
mod guardian_approval;
mod package;
mod session;
mod setup;
mod storage;

#[cfg(test)]
mod tests;

pub use complete::*;
pub use emergency_kit::*;
pub use guardian_approval::*;
pub use package::*;
pub(crate) use package::{verify_and_apply_guardian_ack, verify_and_store_guardian_assign};
pub use session::*;
pub(crate) use session::{
    delete_active_session_from_path, get_session_file_path, load_active_session_from_path,
};
pub use setup::*;
pub(crate) use storage::save_guardian_vault_with_cache;
pub use storage::*;

pub(super) fn map_recovery_market_error(
    err: humoco_market::MarketError,
    validation_code: &'static str,
) -> crate::models::FrontendError {
    if matches!(
        err,
        humoco_market::MarketError::UnsupportedFutureFormat { .. }
    ) {
        return crate::models::FrontendError::from(err);
    }
    let message = err.to_string();
    let code = match &err {
        humoco_market::MarketError::Crypto(_) => "error.recovery.cryptoFailed",
        humoco_market::MarketError::PayloadTooLarge(_) => "error.recovery.payloadTooLarge",
        _ => validation_code,
    };
    crate::models::FrontendError::with_code(code, message)
}
