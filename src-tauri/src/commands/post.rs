use tauri::State;

use crate::models::{
    FrontendError, FrontendMessageThread, FrontendPostDepositResult, FrontendPostInboxSummary,
    FrontendPostSyncResult, FrontendSyncDescriptor, FrontendThreadContext, ReceiveSuccessPayload,
};
use crate::services::post_service::{
    accept_wot_handshake_impl, confirm_pending_post_payment_impl, deposit_transfer_to_post_impl,
    dismiss_message_thread_impl, dismiss_pending_post_item_impl, get_post_inbox_summary_impl,
    mark_message_thread_read_impl, reply_detached_signature_via_post_impl,
    send_payment_request_via_post_impl, send_signing_request_via_post_impl,
    send_thread_reply_via_post_impl, start_message_thread_via_post_impl,
    sync_post_channels_with_options_impl,
};
use crate::state::AppState;

#[tauri::command]
pub async fn deposit_transfer_to_post(
    bundle_id: String,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendPostDepositResult, FrontendError> {
    deposit_transfer_to_post_impl(bundle_id, password, &state).await
}

#[tauri::command]
pub async fn send_signing_request_via_post(
    recipient_did: String,
    container_bytes: Vec<u8>,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendPostDepositResult, FrontendError> {
    send_signing_request_via_post_impl(recipient_did, container_bytes, password, &state).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn send_payment_request_via_post(
    recipient_did: String,
    standard_uuid: Option<String>,
    standard_name: Option<String>,
    unit: Option<String>,
    amount: Option<String>,
    note: Option<String>,
    is_test: Option<bool>,
    include_geo: bool,
    include_own_wot_list: bool,
    recipient_syncs: Vec<FrontendSyncDescriptor>,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendPostDepositResult, FrontendError> {
    send_payment_request_via_post_impl(
        recipient_did,
        standard_uuid,
        standard_name,
        unit,
        amount,
        note,
        is_test,
        include_geo,
        include_own_wot_list,
        recipient_syncs,
        password,
        &state,
    )
    .await
}

#[tauri::command]
pub async fn reply_detached_signature_via_post(
    request_msg_id: Option<String>,
    recipient_did: String,
    container_bytes: Vec<u8>,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendPostDepositResult, FrontendError> {
    reply_detached_signature_via_post_impl(
        request_msg_id,
        recipient_did,
        container_bytes,
        password,
        &state,
    )
    .await
}

#[tauri::command]
pub async fn accept_wot_handshake(
    msg_id: String,
    trust_level: u8,
    send_return_handshake: bool,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendPostDepositResult, FrontendError> {
    accept_wot_handshake_impl(msg_id, trust_level, send_return_handshake, password, &state).await
}

#[tauri::command]
pub async fn start_message_thread_via_post(
    recipient_did: String,
    context: FrontendThreadContext,
    text: String,
    recipient_syncs: Vec<FrontendSyncDescriptor>,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendMessageThread, FrontendError> {
    start_message_thread_via_post_impl(
        recipient_did,
        context,
        text,
        recipient_syncs,
        password,
        &state,
    )
    .await
}

#[tauri::command]
pub async fn send_thread_reply_via_post(
    thread_id: String,
    text: String,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendMessageThread, FrontendError> {
    send_thread_reply_via_post_impl(thread_id, text, password, &state).await
}

#[tauri::command]
pub fn mark_message_thread_read(
    thread_id: String,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), FrontendError> {
    mark_message_thread_read_impl(thread_id, password, &state)
}

#[tauri::command]
pub fn dismiss_message_thread(
    thread_id: String,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), FrontendError> {
    dismiss_message_thread_impl(thread_id, password, &state)
}

#[tauri::command]
pub fn dismiss_pending_post_item(
    item_kind: String,
    id: String,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), FrontendError> {
    dismiss_pending_post_item_impl(item_kind, id, password, &state)
}

#[tauri::command]
pub async fn confirm_pending_post_payment(
    app: tauri::AppHandle,
    msg_id: String,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<ReceiveSuccessPayload, FrontendError> {
    confirm_pending_post_payment_impl(Some(&app), msg_id, password, &state).await
}

#[tauri::command]
pub fn get_post_inbox_summary(
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendPostInboxSummary, FrontendError> {
    get_post_inbox_summary_impl(password, &state)
}

#[tauri::command]
pub async fn sync_post_channels(
    app: tauri::AppHandle,
    is_wifi: Option<bool>,
    respect_cooldown: Option<bool>,
    password: Option<String>,
    state: State<'_, AppState>,
) -> Result<FrontendPostSyncResult, FrontendError> {
    sync_post_channels_with_options_impl(
        Some(&app),
        is_wifi,
        None,
        respect_cooldown.unwrap_or(false),
        password,
        &state,
    )
    .await
}
