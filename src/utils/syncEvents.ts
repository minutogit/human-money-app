// src/utils/syncEvents.ts

import {
    FrontendAppNoticesResponse,
    FrontendMarketSyncResult,
    FrontendMyMarketProfile,
    FrontendPostSyncResult,
    FrontendSyncOverviewStatus,
} from '../types';
import { APP_EVENTS, emitAppEvent } from './appEvents';

export const SYNC_STATUS_UPDATED_EVENT = 'humoco:sync-status-updated';
export const MY_PROFILE_UPDATED_EVENT = 'humoco:my-profile-updated';
export const OPEN_PROFILE_EDITOR_EVENT = 'humoco:open-profile-editor';
export const OPEN_SETUP_CHECKLIST_EVENT = 'humoco:open-setup-checklist';
export const APP_NOTICES_UPDATED_EVENT = 'humoco:app-notices-updated';
export const TRANSIENT_SYNC_TOAST_EVENT = 'humoco:transient-sync-toast';

export interface TransientSyncToastDetail {
    message: string;
    variant?: 'info' | 'success' | 'error';
}

export function notifySyncStatusUpdated(detail?: FrontendSyncOverviewStatus): void {
    if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent(SYNC_STATUS_UPDATED_EVENT, { detail }));
    }
}

export function notifyMyProfileUpdated(detail?: FrontendMyMarketProfile): void {
    if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent(MY_PROFILE_UPDATED_EVENT, { detail }));
    }
}

export function openOwnProfileEditor(): void {
    if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent(OPEN_PROFILE_EDITOR_EVENT));
    }
}

export function openSetupChecklist(): void {
    if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent(OPEN_SETUP_CHECKLIST_EVENT));
    }
}

export function notifyAppNoticesUpdated(detail?: FrontendAppNoticesResponse): void {
    if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent(APP_NOTICES_UPDATED_EVENT, { detail }));
    }
}

export function showTransientSyncToast(detail: TransientSyncToastDetail): void {
    if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent(TRANSIENT_SYNC_TOAST_EVENT, { detail }));
    }
}

export function dispatchPostSyncEvents(res: FrontendPostSyncResult | null | undefined): {
    hasBackupChanges: boolean;
} {
    if (!res) {
        return { hasBackupChanges: false };
    }
    const hasBackupChanges =
        res.uploadedTo > 0 ||
        res.importedPayments > 0 ||
        res.importedReceipts > 0 ||
        res.importedSignatures > 0 ||
        res.newSignRequests > 0 ||
        res.newWotHandshakes > 0 ||
        (res.newPaymentRequests ?? 0) > 0 ||
        (res.importedWotLists ?? 0) > 0 ||
        res.newMessageThreads > 0 ||
        res.newThreadMessages > 0 ||
        (res.newTolerancePayments ?? 0) > 0;
    const hasInboxChanges = hasBackupChanges || res.prunedBoxes > 0;

    if (hasInboxChanges) {
        emitAppEvent(APP_EVENTS.POST_INBOX_UPDATED);
        emitAppEvent(APP_EVENTS.SYNC_COMPLETED, { source: 'post' });
    }
    if (res.newWotHandshakes > 0 || (res.importedWotLists ?? 0) > 0) {
        emitAppEvent(APP_EVENTS.WOT_UPDATED);
    }
    if (hasInboxChanges || res.polledSyncs > 0) {
        notifyAppNoticesUpdated();
    }
    return { hasBackupChanges };
}

export function dispatchMarketSyncEvents(res: FrontendMarketSyncResult | null | undefined): void {
    if (!res) {
        notifyAppNoticesUpdated();
        return;
    }
    const hasRevokedOwnSyncs = (res.revokedOwnSyncs?.length ?? 0) > 0;
    if (hasRevokedOwnSyncs) {
        notifySyncStatusUpdated();
    }
    const tombstones = res.appliedTombstones ?? 0;
    if (res.importedCards > 0 || tombstones > 0 || (res.newAds ?? 0) > 0) {
        emitAppEvent(APP_EVENTS.MARKET_CARD_UPDATED);
    }
    if (res.importedCards > 0 || tombstones > 0) {
        emitAppEvent(APP_EVENTS.CONTACTS_UPDATED);
    }
    if (res.importedWotLists > 0) {
        emitAppEvent(APP_EVENTS.WOT_UPDATED);
    }
    if (
        res.uploadedTo > 0 ||
        res.polledSyncs > 0 ||
        res.importedCards > 0 ||
        tombstones > 0 ||
        res.importedWotLists > 0 ||
        hasRevokedOwnSyncs
    ) {
        emitAppEvent(APP_EVENTS.SYNC_COMPLETED, { source: 'market' });
    }
    if (
        res.polledSyncs > 0 ||
        res.importedCards > 0 ||
        (res.newAds ?? 0) > 0 ||
        tombstones > 0 ||
        res.importedWotLists > 0 ||
        hasRevokedOwnSyncs
    ) {
        notifyAppNoticesUpdated();
    }
}
