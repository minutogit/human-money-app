// src/services/postService.ts

import { invoke } from "@tauri-apps/api/core";
import {
    FrontendMessageThread,
    FrontendPostDepositResult,
    FrontendPostInboxSummary,
    FrontendPostSyncResult,
    FrontendSyncDescriptor,
    ReceiveSuccessPayload,
    ThreadContext,
} from "../types";
import { afterWalletMutation, triggerAutoBackup } from "../sync/syncBridge";
import { APP_EVENTS, emitAppEvent } from "../utils/appEvents";
import { detectIsWifiConnection } from "../utils/networkStatus";
import { notifyAppNoticesUpdated } from "../utils/syncEvents";

export function notifyPostInboxUpdated(): void {
    emitAppEvent(APP_EVENTS.POST_INBOX_UPDATED);
}

export const postService = {
    depositTransferToPost: async (
        bundleId: string,
        password?: string
    ): Promise<FrontendPostDepositResult> => {
        const res = await invoke<FrontendPostDepositResult>("deposit_transfer_to_post", {
            bundleId,
            password: password || undefined,
        });
        notifyPostInboxUpdated();
        return res;
    },

    sendSigningRequestViaPost: async (
        recipientDid: string,
        containerBytes: number[] | Uint8Array,
        password?: string
    ): Promise<FrontendPostDepositResult> => {
        const bytes = Array.isArray(containerBytes) ? containerBytes : Array.from(containerBytes);
        const res = await invoke<FrontendPostDepositResult>("send_signing_request_via_post", {
            recipientDid,
            containerBytes: bytes,
            password: password || undefined,
        });
        notifyPostInboxUpdated();
        return res;
    },

    replyDetachedSignatureViaPost: async (
        requestMsgId: string | null | undefined,
        recipientDid: string,
        containerBytes: number[] | Uint8Array,
        password?: string
    ): Promise<FrontendPostDepositResult> => {
        const bytes = Array.isArray(containerBytes) ? containerBytes : Array.from(containerBytes);
        const res = await invoke<FrontendPostDepositResult>("reply_detached_signature_via_post", {
            requestMsgId: requestMsgId || undefined,
            recipientDid,
            containerBytes: bytes,
            password: password || undefined,
        });
        notifyPostInboxUpdated();
        return res;
    },

    acceptWotHandshake: async (
        msgId: string,
        trustLevel: number,
        sendReturnHandshake: boolean = true,
        password?: string
    ): Promise<FrontendPostDepositResult> => {
        const res = await invoke<FrontendPostDepositResult>("accept_wot_handshake", {
            msgId,
            trustLevel,
            sendReturnHandshake,
            password: password || undefined,
        });
        afterWalletMutation(password, {
            syncMembers: true,
            scheduleMarket: trustLevel >= 1,
            contactsUpdated: true,
            wotUpdated: true,
        });
        notifyPostInboxUpdated();
        return res;
    },

    startMessageThreadViaPost: async (
        recipientDid: string,
        context: ThreadContext,
        text: string,
        recipientSyncs: FrontendSyncDescriptor[],
        password?: string
    ): Promise<FrontendMessageThread> => {
        const res = await invoke<FrontendMessageThread>("start_message_thread_via_post", {
            recipientDid,
            context,
            text,
            recipientSyncs,
            password: password || undefined,
        });
        notifyPostInboxUpdated();
        return res;
    },

    sendThreadReplyViaPost: async (
        threadId: string,
        text: string,
        password?: string
    ): Promise<FrontendMessageThread> => {
        const res = await invoke<FrontendMessageThread>("send_thread_reply_via_post", {
            threadId,
            text,
            password: password || undefined,
        });
        notifyPostInboxUpdated();
        return res;
    },

    markMessageThreadRead: async (
        threadId: string,
        password?: string
    ): Promise<void> => {
        await invoke<void>("mark_message_thread_read", {
            threadId,
            password: password || undefined,
        });
        notifyPostInboxUpdated();
    },

    dismissMessageThread: async (
        threadId: string,
        password?: string
    ): Promise<void> => {
        await invoke<void>("dismiss_message_thread", {
            threadId,
            password: password || undefined,
        });
        notifyPostInboxUpdated();
    },

    dismissPendingPostItem: async (
        itemKind: 'sign_request' | 'wot_handshake' | 'unsupported' | 'tolerance_payment' | 'payment_request',
        id: string,
        password?: string
    ): Promise<void> => {
        await invoke<void>("dismiss_pending_post_item", {
            itemKind,
            id,
            password: password || undefined,
        });
        notifyPostInboxUpdated();
    },

    sendPaymentRequestViaPost: async (args: {
        recipientDid: string;
        standardUuid?: string | null;
        standardName?: string | null;
        unit?: string | null;
        amount?: string | null;
        note?: string | null;
        isTest?: boolean | null;
        includeGeo: boolean;
        includeOwnWotList: boolean;
        recipientSyncs?: FrontendSyncDescriptor[];
        password?: string;
    }): Promise<FrontendPostDepositResult> => {
        const res = await invoke<FrontendPostDepositResult>("send_payment_request_via_post", {
            recipientDid: args.recipientDid,
            standardUuid: args.standardUuid ?? null,
            standardName: args.standardName ?? null,
            unit: args.unit ?? null,
            amount: args.amount ?? null,
            note: args.note ?? null,
            isTest: args.isTest ?? null,
            includeGeo: args.includeGeo,
            includeOwnWotList: args.includeOwnWotList,
            recipientSyncs: args.recipientSyncs ?? [],
            password: args.password || undefined,
        });
        notifyPostInboxUpdated();
        return res;
    },

    confirmPendingPostPayment: async (
        msgId: string,
        password?: string
    ): Promise<ReceiveSuccessPayload> => {
        const res = await invoke<ReceiveSuccessPayload>("confirm_pending_post_payment", {
            msgId,
            password: password || undefined,
        });
        if (res?.newlyCommitted !== false) {
            afterWalletMutation(password);
        }
        notifyPostInboxUpdated();
        return res;
    },

    getPostInboxSummary: async (
        password?: string
    ): Promise<FrontendPostInboxSummary> => {
        return await invoke<FrontendPostInboxSummary>("get_post_inbox_summary", password ? { password } : {});
    },

    syncPostChannels: async (
        isWifi?: boolean,
        password?: string,
        options?: { respectCooldown?: boolean }
    ): Promise<FrontendPostSyncResult> => {
        const res = await invoke<FrontendPostSyncResult>("sync_post_channels", {
            isWifi: typeof isWifi === 'boolean' ? isWifi : detectIsWifiConnection(),
            respectCooldown: options?.respectCooldown,
            password: password || undefined,
        });
        if (!res) {
            return res;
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

        if (hasBackupChanges) {
            triggerAutoBackup();
        }
        if (hasInboxChanges) {
            notifyPostInboxUpdated();
            emitAppEvent(APP_EVENTS.SYNC_COMPLETED, { source: 'post' });
        }
        if (res.newWotHandshakes > 0 || (res.importedWotLists ?? 0) > 0) {
            emitAppEvent(APP_EVENTS.WOT_UPDATED);
        }
        if (hasInboxChanges || res.polledSyncs > 0) {
            notifyAppNoticesUpdated();
        }
        return res;
    },
};
