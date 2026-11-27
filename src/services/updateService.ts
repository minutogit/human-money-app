// src/services/updateService.ts
import { invoke } from '@tauri-apps/api/core';
import type {
    FrontendUpdateDownloadResultDto,
    FrontendUpdateSettingsDto,
    FrontendUpdateStatusDto,
} from '../types';

export const updateService = {
    getUpdateSettings: async (): Promise<FrontendUpdateSettingsDto> => {
        return await invoke<FrontendUpdateSettingsDto>('get_update_settings');
    },

    setUpdateAutoCheck: async (enabled: boolean): Promise<FrontendUpdateSettingsDto> => {
        return await invoke<FrontendUpdateSettingsDto>('set_update_auto_check', { enabled });
    },

    checkForUpdates: async (forceManual: boolean): Promise<FrontendUpdateStatusDto> => {
        return await invoke<FrontendUpdateStatusDto>('check_for_updates', { forceManual });
    },

    downloadVerifiedUpdate: async (): Promise<FrontendUpdateDownloadResultDto> => {
        return await invoke<FrontendUpdateDownloadResultDto>('download_verified_update');
    },
};
