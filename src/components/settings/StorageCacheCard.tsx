// src/components/settings/StorageCacheCard.tsx
import React, { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertCircle, CheckCircle2, HardDrive, Trash2 } from 'lucide-react';
import { useOptionalSession } from '../../context/SessionContext';
import { protectCommandOptions } from '../../services/commandPolicy';
import { settingsService } from '../../services/settingsService';
import type { StorageUsageDto } from '../../types';
import { APP_EVENTS, emitAppEvent } from '../../utils/appEvents';
import { translateError } from '../../utils/errorHelper';
import { clearAdImageCache } from '../marketplace/AdCard';
import { Button } from '../ui/Button';
import { Card } from '../ui/Card';

function formatByteSize(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes < 1024) {
        return `${Math.max(0, Math.round(bytes))} B`;
    }
    const units = ['KB', 'MB', 'GB', 'TB'];
    let value = bytes / 1024;
    let unitIdx = 0;
    while (value >= 1024 && unitIdx < units.length - 1) {
        value /= 1024;
        unitIdx += 1;
    }
    const decimals = value >= 100 ? 0 : value >= 10 ? 1 : 2;
    return `${value.toFixed(decimals)} ${units[unitIdx]}`;
}

export const StorageCacheCard: React.FC = () => {
    const { t } = useTranslation();
    const session = useOptionalSession();

    const [usage, setUsage] = useState<StorageUsageDto | null>(null);
    const [clearing, setClearing] = useState(false);
    const [clearedCount, setClearedCount] = useState<number | null>(null);
    const [errorMsg, setErrorMsg] = useState<string | null>(null);

    const refreshUsage = useCallback(async () => {
        try {
            const next = await settingsService.getStorageUsageSummary?.();
            if (next) {
                setUsage(next);
            }
        } catch {
            // Best-effort refresh when session locks concurrently.
        }
    }, []);

    useEffect(() => {
        void refreshUsage();
        const handleRefresh = () => {
            void refreshUsage();
        };
        window.addEventListener(APP_EVENTS.MARKET_CARD_UPDATED, handleRefresh);
        window.addEventListener(APP_EVENTS.BACKUP_UPDATED, handleRefresh);
        return () => {
            window.removeEventListener(APP_EVENTS.MARKET_CARD_UPDATED, handleRefresh);
            window.removeEventListener(APP_EVENTS.BACKUP_UPDATED, handleRefresh);
        };
    }, [refreshUsage]);

    const handleClearCache = async () => {
        if (clearing) {
            return;
        }
        setClearing(true);
        setClearedCount(null);
        setErrorMsg(null);
        try {
            const runClear = (pw: string | null = null) => settingsService.clearLocalCache(pw);
            const removed = session?.protectAction
                ? await session.protectAction(
                      (pw) => runClear(pw),
                      protectCommandOptions('clear_local_cache'),
                  )
                : await runClear();
            if (typeof removed !== 'number') {
                return;
            }
            clearAdImageCache();
            emitAppEvent(APP_EVENTS.MARKET_CARD_UPDATED);
            setClearedCount(removed);
        } catch (err) {
            setErrorMsg(translateError(err, t));
        } finally {
            setClearing(false);
        }
    };

    return (
        <Card
            header={
                <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                        <HardDrive size={18} className="text-theme-primary" />
                        <span className="font-black text-xs uppercase tracking-widest">
                            {t('settings.storageSectionTitle')}
                        </span>
                    </div>
                </div>
            }
        >
            <div className="space-y-4">
                <p className="text-xs text-theme-light font-medium">
                    {t('settings.storageSectionSubtitle')}
                </p>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                    <div className="p-4 rounded-2xl border border-theme-subtle bg-white">
                        <div className="text-[11px] font-bold uppercase tracking-wider text-theme-light">
                            {t('settings.storageSealedLabel')}
                        </div>
                        <div
                            className="mt-1 text-lg font-black text-theme-secondary tabular-nums"
                            data-testid="storage-sealed-bytes"
                        >
                            {usage ? formatByteSize(usage.sealedBytes) : '—'}
                        </div>
                    </div>

                    <div className="p-4 rounded-2xl border border-theme-subtle bg-white">
                        <div className="text-[11px] font-bold uppercase tracking-wider text-theme-light">
                            {t('settings.storageCacheLabel')}
                        </div>
                        <div
                            className="mt-1 text-lg font-black text-theme-secondary tabular-nums"
                            data-testid="storage-cache-bytes"
                        >
                            {usage ? formatByteSize(usage.cacheBytes) : '—'}
                        </div>
                    </div>
                </div>

                <div className="flex flex-wrap items-center gap-3">
                    <Button
                        type="button"
                        variant="secondary"
                        size="sm"
                        disabled={clearing}
                        onClick={() => void handleClearCache()}
                        data-testid="clear-local-cache-btn"
                    >
                        <Trash2 size={14} className="mr-1.5 inline" />
                        {clearing
                            ? t('settings.storageCacheClearing')
                            : t('settings.storageClearCacheBtn')}
                    </Button>
                </div>

                {clearedCount !== null && (
                    <div
                        className="flex items-center gap-2 rounded-xl bg-emerald-50 border border-emerald-200 px-3 py-2 text-xs font-medium text-emerald-800"
                        role="status"
                    >
                        <CheckCircle2 size={15} className="shrink-0" />
                        <span>{t('settings.storageCacheCleared', { count: clearedCount })}</span>
                    </div>
                )}

                {errorMsg && (
                    <div
                        className="flex items-center gap-2 rounded-xl bg-rose-50 border border-rose-200 px-3 py-2 text-xs font-medium text-rose-800"
                        role="alert"
                    >
                        <AlertCircle size={15} className="shrink-0" />
                        <span>{t('settings.storageCacheClearFailed', { error: errorMsg })}</span>
                    </div>
                )}
            </div>
        </Card>
    );
};

export default StorageCacheCard;
