// src/hooks/useCreatorBalances.ts
import { useCallback, useEffect, useState } from 'react';
import { voucherService } from '../services/voucherService';
import { APP_EVENTS, useAppEvent } from '../utils/appEvents';
import { isExactSameUserId, isSameRootIdentity } from '../utils/userIdHelper';
import type { CreatorBalanceSummary } from '../types';

export interface ResolvedCreatorBalance {
    creatorDid: string;
    amount: string;
    unit: string;
    activeCount: number;
    expiredAmount?: string;
    expiredCount: number;
}

/**
 * Loads aggregated local voucher balances grouped by creator DID and refreshes automatically
 * when the local wallet or sync state mutates. Zero network calls, zero extra popups.
 */
export function useCreatorBalances() {
    const [summaries, setSummaries] = useState<CreatorBalanceSummary[]>([]);

    const refresh = useCallback(async () => {
        if (typeof voucherService?.getCreatorBalances !== 'function') return;
        try {
            const list = await voucherService.getCreatorBalances();
            setSummaries(Array.isArray(list) ? list : []);
        } catch {
            // Best-effort passive badge; ignore before wallet unlock or in mocked unit tests
        }
    }, []);

    useEffect(() => {
        void refresh();
    }, [refresh]);

    useAppEvent(APP_EVENTS.SYNC_COMPLETED, () => {
        void refresh();
    });

    useAppEvent(APP_EVENTS.CONFLICTS_UPDATED, () => {
        void refresh();
    });

    const getActiveBalanceForDid = useCallback(
        (targetDid: string | undefined | null): ResolvedCreatorBalance | null => {
            if (!targetDid || summaries.length === 0) return null;
            const summary =
                summaries.find((s) => isExactSameUserId(s.creatorDid, targetDid)) ||
                summaries.find((s) => isSameRootIdentity(s.creatorDid, targetDid));
            if (!summary) return null;
            const preferred =
                summary.balances.find((b) => !b.isTestVoucher && b.activeCount > 0) ||
                summary.balances.find((b) => b.activeCount > 0);
            if (!preferred) return null;
            return {
                creatorDid: summary.creatorDid,
                amount: preferred.activeAmount,
                unit: preferred.abbreviation || preferred.unit,
                activeCount: preferred.activeCount,
                expiredAmount: preferred.expiredCount > 0 ? preferred.expiredAmount : undefined,
                expiredCount: preferred.expiredCount,
            };
        },
        [summaries],
    );

    return {
        summaries,
        refresh,
        getActiveBalanceForDid,
    };
}
