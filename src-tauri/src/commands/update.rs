// src-tauri/src/commands/update.rs
use tauri::{AppHandle, State};

use crate::models::FrontendError;
use crate::services::update_service::{
    check_for_updates_impl, download_verified_update_for_channel, get_update_settings_impl,
    set_update_auto_check_impl, FrontendUpdateDownloadResultDto, FrontendUpdateSettingsDto,
    FrontendUpdateStatusDto, DIST_CHANNEL,
};
use crate::AppState;

#[tauri::command]
pub fn get_update_settings(app: AppHandle) -> Result<FrontendUpdateSettingsDto, FrontendError> {
    get_update_settings_impl(&app)
}

#[tauri::command]
pub fn set_update_auto_check(
    enabled: bool,
    app: AppHandle,
) -> Result<FrontendUpdateSettingsDto, FrontendError> {
    set_update_auto_check_impl(&app, enabled)
}

#[tauri::command]
pub async fn check_for_updates(
    force_manual: bool,
    app: AppHandle,
) -> Result<FrontendUpdateStatusDto, FrontendError> {
    check_for_updates_impl(&app, force_manual).await
}

#[tauri::command]
pub async fn download_verified_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FrontendUpdateDownloadResultDto, FrontendError> {
    download_verified_update_for_channel(&app, &state, DIST_CHANNEL).await
}
