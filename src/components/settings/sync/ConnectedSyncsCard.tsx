// src/components/settings/sync/ConnectedSyncsCard.tsx
import React, { useState, useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { openUrl } from '@tauri-apps/plugin-opener';
import {
    Users,
    Globe,
    RefreshCw,
    CheckCircle2,
    AlertTriangle,
    Trash2,
    Copy,
    Check,
    ExternalLink,
    ArrowUp,
    ArrowDown,
    Pause,
    Play,
    RotateCcw,
} from 'lucide-react';
import {
    FrontendDiscoveredSync,
    StoredPublicSync,
} from '../../../types';
import { normalizeSyncUrlInput } from '../../../utils/humocoUri';
import { formatSyncHostLabel } from '../../../utils/syncUrl';
import { copyToClipboard } from '../../../utils/clipboard';
import { translateError } from '../../../utils/errorHelper';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { InfoHint } from '../../ui/InfoHint';
import { ConfirmationModal } from '../../ui/ConfirmationModal';
import { SyncChannelPanel } from './SyncChannelPanel';
import {
    COMMUNITY_SYNC_PRESET_URL,
    ChannelSettingsState,
    SyncFeedback,
    SyncProbeResult,
    getDiscoveredDropBadge,
    isSafeExternalSyncUrl,
    isSameSyncEndpoint,
    mergeUnifiedSyncEntries,
} from './syncHelpers';

export interface ConnectedSyncsCardProps {
    discoveredDrops: FrontendDiscoveredSync[];
    configuredPublicDrops: StoredPublicSync[];
    unifiedSyncs?: FrontendDiscoveredSync[];
    hasCustomPriority?: boolean;
    inputUrl: string;
    onInputUrlChange: (val: string) => void;
    isProbing: boolean;
    isProbingContacts: boolean;
    probeResult: SyncProbeResult | null;
    cooldownSeconds: number;
    isCoolingDown: boolean;
    channelSettings: ChannelSettingsState;
    onChannelSettingChange: <K extends keyof ChannelSettingsState>(
        key: K,
        value: ChannelSettingsState[K]
    ) => void;
    onProbeAndAdd: () => void;
    onProbeContactSyncs: () => void;
    onToggleDiscoveredDrop?: (drop: FrontendDiscoveredSync) => void;
    onTogglePublicDrop?: (drop: StoredPublicSync) => void;
    onMoveSync?: (index: number, direction: -1 | 1) => void;
    onToggleSyncPause?: (drop: FrontendDiscoveredSync) => void;
    onResetSyncPriority?: () => void;
    onRemovePublicSync: (writeUrl: string, deleteRemote: boolean) => Promise<boolean>;
    onDeletePublicSyncAccount?: (writeUrl: string) => Promise<boolean>;
    onCheckPublicDropAuth: (drop: StoredPublicSync) => void;
    onFeedback: (feedback: SyncFeedback | null) => void;
    checkingPublicUrl: string | null;
    isDeletingPublicDrop: boolean;
    isDeletingPublicAccount?: boolean;
    deletePublicDropError?: string | null;
    onClearDeletePublicDropError?: () => void;
}

/**
 * Renders channel settings, manual sync URL probing, and one unified ordered sync priority list.
 */
export const ConnectedSyncsCard: React.FC<ConnectedSyncsCardProps> = ({
    discoveredDrops,
    configuredPublicDrops,
    unifiedSyncs: unifiedSyncsProp,
    hasCustomPriority = false,
    inputUrl,
    onInputUrlChange,
    isProbing,
    isProbingContacts,
    probeResult,
    cooldownSeconds,
    isCoolingDown,
    channelSettings,
    onChannelSettingChange,
    onProbeAndAdd,
    onProbeContactSyncs,
    onToggleDiscoveredDrop,
    onTogglePublicDrop,
    onMoveSync,
    onToggleSyncPause,
    onResetSyncPriority,
    onRemovePublicSync,
    onDeletePublicSyncAccount,
    onCheckPublicDropAuth,
    onFeedback,
    checkingPublicUrl,
    isDeletingPublicDrop,
    isDeletingPublicAccount = false,
    deletePublicDropError = null,
    onClearDeletePublicDropError,
}) => {
    const { t } = useTranslation();
    const [pendingPublicDelete, setPendingPublicDelete] = useState<StoredPublicSync | null>(null);
    const [deletePublicRemoteData, setDeletePublicRemoteData] = useState(true);
    const [copiedPublicKeyUrl, setCopiedPublicKeyUrl] = useState<string | null>(null);

    const handleOpenRegister = async (drop: StoredPublicSync) => {
        if (!isSafeExternalSyncUrl(drop.registerUrl)) return;
        const sep = drop.registerUrl.includes('?') ? '&' : '?';
        const fullUrl = `${drop.registerUrl}${sep}key=${encodeURIComponent(drop.accessPubkey)}`;
        try {
            await openUrl(fullUrl);
        } catch (err) {
            onFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const handleCopyKey = async (drop: StoredPublicSync) => {
        try {
            await copyToClipboard(drop.accessPubkey);
            setCopiedPublicKeyUrl(drop.writeUrl);
            onFeedback({ type: 'success', message: t('settings.syncPublicKeyCopied') });
            setTimeout(() => {
                setCopiedPublicKeyUrl((prev) => (prev === drop.writeUrl ? null : prev));
            }, 2000);
        } catch (err) {
            onFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const clearDeleteErrorRef = useRef(onClearDeletePublicDropError);
    clearDeleteErrorRef.current = onClearDeletePublicDropError;

    useEffect(() => {
        return () => {
            clearDeleteErrorRef.current?.();
        };
    }, []);

    const handleConfirmDelete = async () => {
        if (!pendingPublicDelete || isDeletingPublicDrop || isDeletingPublicAccount) return;
        const ok = await onRemovePublicSync(pendingPublicDelete.writeUrl, deletePublicRemoteData);
        if (ok) setPendingPublicDelete(null);
    };

    const handleConfirmDeleteAccount = async () => {
        if (
            !pendingPublicDelete ||
            !onDeletePublicSyncAccount ||
            isDeletingPublicDrop ||
            isDeletingPublicAccount
        ) {
            return;
        }
        const ok = await onDeletePublicSyncAccount(pendingPublicDelete.writeUrl);
        if (ok) setPendingPublicDelete(null);
    };

    const unifiedList = unifiedSyncsProp ?? mergeUnifiedSyncEntries(discoveredDrops, configuredPublicDrops);
    const showResetPriority =
        hasCustomPriority || unifiedList.some((d) => Boolean(d.hasCustomPriority));

    const resolveMatchingPublicSync = (entry: FrontendDiscoveredSync): StoredPublicSync | null => {
        const matched = (configuredPublicDrops || []).find((p) =>
            isSameSyncEndpoint(p, entry.descriptor)
        );
        if (matched) return matched;
        if (entry.kind === 'public') {
            return {
                writeUrl: entry.descriptor.writeUrl,
                readUrl: entry.descriptor.readUrl,
                dropPub: entry.descriptor.dropPub,
                registerUrl: entry.registerUrl ?? null,
                accessPubkey: entry.accessPubkey || '',
                enabled: !entry.isPaused && entry.isAuthorized,
                authorizedChannels: entry.authorizedChannels || [],
                status: entry.status || entry.descriptor.status,
            };
        }
        return null;
    };

    return (
        <div className="space-y-6 animate-in fade-in duration-200">
            <InfoHint topic="connection" />

            <SyncChannelPanel
                channelSettings={channelSettings}
                onChannelSettingChange={onChannelSettingChange}
            />

            {/* Manual Sync URL Input */}
            <div className="p-4 bg-white rounded-2xl border border-theme-subtle shadow-xs space-y-3">
                <div>
                    <h4 className="text-xs font-bold text-theme-secondary uppercase tracking-wider">
                        {t('settings.syncAddTitle')}
                    </h4>
                    <p className="text-[11px] text-theme-light mt-0.5">{t('settings.syncAddDesc')}</p>
                </div>

                <div className="flex flex-col gap-2">
                    <div className="flex flex-col sm:flex-row gap-2">
                        <Input
                            value={inputUrl}
                            onChange={(e) => onInputUrlChange(e.target.value)}
                            placeholder={t('settings.syncAddPlaceholder')}
                            className="text-xs flex-1 font-mono"
                            onKeyDown={(e) => {
                                if (e.key === 'Enter') {
                                    e.preventDefault();
                                    onProbeAndAdd();
                                }
                            }}
                        />
                        <Button
                            type="button"
                            variant="primary"
                            size="sm"
                            onClick={onProbeAndAdd}
                            disabled={isProbing || !inputUrl.trim() || isCoolingDown}
                            className="gap-1.5 shrink-0"
                        >
                            <RefreshCw size={13} className={isProbing ? 'animate-spin' : ''} />
                            <span>
                                {isCoolingDown
                                    ? t('settings.syncRateLimitWait', { seconds: cooldownSeconds })
                                    : isProbing
                                    ? t('common.testing')
                                    : t('settings.syncAddBtn')}
                            </span>
                        </Button>
                    </div>

                    {inputUrl.trim() && (
                        <div className="flex items-center gap-1.5 text-[11px] text-theme-light pl-1">
                            <span className="font-semibold text-theme-secondary">{t('settings.syncDetectedUrl')}</span>
                            <span className="font-mono text-theme-primary bg-bg-app px-2 py-0.5 rounded-lg border border-theme-subtle break-all">
                                {normalizeSyncUrlInput(inputUrl)}
                            </span>
                        </div>
                    )}

                    <div className="flex items-center flex-wrap gap-2 pt-0.5">
                        <button
                            type="button"
                            onClick={() => onInputUrlChange(COMMUNITY_SYNC_PRESET_URL)}
                            className="text-[11px] text-theme-primary hover:underline flex items-center gap-1 font-medium"
                        >
                            <Globe size={12} />
                            <span>{t('settings.syncCommunityQuickSelect')}</span>
                        </button>
                    </div>
                </div>

                {probeResult && (
                    <div
                        role={probeResult.status === 'error' ? 'alert' : 'status'}
                        data-testid="sync-probe-result"
                        className={`p-2.5 rounded-xl border text-xs flex items-start gap-2 ${
                            probeResult.status === 'success'
                                ? 'bg-emerald-50 text-emerald-800 border-emerald-200'
                                : probeResult.status === 'unauthorized'
                                ? 'bg-amber-50 text-amber-800 border-amber-200'
                                : 'bg-rose-50 text-rose-800 border-rose-200'
                        }`}
                    >
                        {probeResult.status === 'success' ? (
                            <CheckCircle2 size={16} className="shrink-0 mt-0.5 text-emerald-600" />
                        ) : (
                            <AlertTriangle size={16} className="shrink-0 mt-0.5 text-amber-600" />
                        )}
                        <span className="leading-relaxed">{probeResult.message}</span>
                    </div>
                )}
            </div>

            {/* Unified Ordered Sync Priority List */}
            <div className="space-y-3" data-testid="unified-sync-priority-list">
                <div className="flex items-start justify-between gap-2">
                    <div>
                        <h4 className="text-xs font-bold text-theme-secondary uppercase tracking-wider flex items-center gap-1.5">
                            <Users size={14} className="text-theme-primary" />
                            <span>{t('settings.syncPriorityListTitle')}</span>
                        </h4>
                        <p className="text-[11px] text-theme-light mt-0.5 leading-snug">
                            {t('settings.syncPriorityListDesc')}
                        </p>
                    </div>
                    <Button
                        size="xs"
                        variant="outline"
                        disabled={isProbingContacts}
                        onClick={onProbeContactSyncs}
                        className="text-[11px] h-7 px-2 flex items-center gap-1 shrink-0"
                        data-testid="probe-contact-syncs-btn"
                    >
                        <RefreshCw size={12} className={isProbingContacts ? 'animate-spin' : ''} />
                        <span>{t('settings.syncProbeNow', 'Jetzt prüfen')}</span>
                    </Button>
                </div>

                {showResetPriority && onResetSyncPriority && (
                    <div className="flex justify-end">
                        <button
                            type="button"
                            onClick={onResetSyncPriority}
                            className="inline-flex items-center gap-1 text-[11px] font-semibold text-theme-primary hover:underline"
                            data-testid="reset-sync-priority-btn"
                        >
                            <RotateCcw size={11} />
                            <span>{t('settings.syncPriorityReset')}</span>
                        </button>
                    </div>
                )}

                {unifiedList.length === 0 ? (
                    <div className="p-4 bg-bg-app rounded-2xl border border-theme-subtle text-xs text-theme-light text-center leading-relaxed">
                        {t('settings.syncPriorityListEmpty')}
                    </div>
                ) : (
                    <div className="space-y-2">
                        {unifiedList.map((drop, idx) => {
                            const { status, badgeColor, statusText, statusTooltip } = getDiscoveredDropBadge(drop, t);
                            const displayUrl = drop.descriptor.writeUrl || drop.descriptor.readUrl;
                            const matchingPublic = resolveMatchingPublicSync(drop);
                            const isPublic = drop.kind === 'public' || matchingPublic !== null;
                            const isOwn = drop.kind === 'own';
                            const isChecking = matchingPublic ? checkingPublicUrl === matchingPublic.writeUrl : false;
                            const isCopied = matchingPublic ? copiedPublicKeyUrl === matchingPublic.writeUrl : false;
                            const registerUrl = matchingPublic?.registerUrl ?? drop.registerUrl;
                            const hasRegisterUrl = isSafeExternalSyncUrl(registerUrl);
                            const localizedSourceLabel = (() => {
                                const raw = drop.sourceLabel?.trim();
                                if (!raw) return displayUrl;
                                if (raw === 'Eigener Sync-Dienst') {
                                    return t('settings.syncBadgeKindOwn', 'Eigener Dienst');
                                }
                                if (raw === 'Öffentlicher Sync-Dienst' || raw === 'Ausgewählter Sync-Dienst') {
                                    return displayUrl;
                                }
                                if (raw === 'Unbenannter Kontakt' || raw === 'Visitenkarte' || raw === 'Kontakt') {
                                    return t('contacts.unknownPerson', 'Unbekannte Person');
                                }
                                return raw;
                            })();
                            const isRawUrlLabel = drop.sourceLabel?.trim() === 'Ausgewählter Sync-Dienst';
                            const isContactDiscovered = !isOwn && !isPublic && !isRawUrlLabel;
                            const additionalCount = drop.additionalSourceCount ?? 0;
                            const kindLabel = isOwn
                                ? t('settings.syncBadgeKindOwn')
                                : isPublic
                                ? t('settings.syncBadgeKindPublic')
                                : isContactDiscovered
                                ? (additionalCount > 0
                                    ? t('settings.syncViaContactMultiple', {
                                        name: localizedSourceLabel,
                                        count: additionalCount,
                                    })
                                    : t('settings.syncViaContact', { name: localizedSourceLabel }))
                                : t('settings.syncBadgeKindContact');
                            const canPauseToggle = status !== 'revoked' && status !== 'pending_auth';
                            const titleLabel = formatSyncHostLabel(displayUrl) || localizedSourceLabel;

                            return (
                                <div
                                    key={drop.descriptor.writeUrl || drop.descriptor.readUrl || idx}
                                    data-testid={`unified-sync-row-${idx}`}
                                    className={`p-3 bg-white rounded-xl border border-theme-subtle space-y-2 text-xs ${
                                        drop.isPaused ? 'opacity-75' : ''
                                    }`}
                                >
                                    <div className="flex items-start justify-between gap-2">
                                        <div className="min-w-0 flex-1">
                                            <div className="flex items-center flex-wrap gap-1.5 min-w-0">
                                                <span
                                                    data-testid={`unified-sync-title-${idx}`}
                                                    className="font-bold text-theme-primary truncate"
                                                >
                                                    {titleLabel}
                                                </span>
                                                <span className="px-1.5 py-0.5 rounded bg-slate-100 text-slate-600 text-[10px] font-semibold">
                                                    {kindLabel}
                                                </span>
                                                {typeof drop.trustLevel === 'number' && drop.trustLevel > 0 && (
                                                    <span className="px-1.5 py-0.5 rounded bg-indigo-50 text-indigo-700 text-[10px] font-semibold">
                                                        {t('settings.syncBadgeTrustLevel', { level: drop.trustLevel })}
                                                    </span>
                                                )}
                                                <span
                                                    className={`px-2 py-0.5 rounded-full text-[10px] font-bold shrink-0 ${badgeColor}`}
                                                    title={statusTooltip}
                                                >
                                                    {statusText}
                                                </span>
                                            </div>
                                            <span className="font-mono text-[10px] text-theme-light truncate block mt-0.5">
                                                {displayUrl}
                                            </span>
                                            {matchingPublic && (matchingPublic.authorizedChannels || []).length > 0 && (
                                                <span className="text-[10px] text-theme-light block mt-0.5">
                                                    {t('settings.syncPublicChannelsLabel', {
                                                        channels: (matchingPublic.authorizedChannels || []).join(', '),
                                                    })}
                                                </span>
                                            )}
                                            {matchingPublic && status === 'pending_auth' && (matchingPublic.authorizedChannels || []).length === 0 && (
                                                <span className="text-[10px] text-theme-light block mt-0.5">
                                                    {!matchingPublic.accessPubkey && !hasRegisterUrl
                                                        ? t(
                                                              'settings.syncPrivatePendingHint',
                                                              'Privater Dienst: Bitte den Betreiber, dich als Kontakt hinzuzufügen (Stufe ≥ 2), und klicke dann auf „Freischaltung prüfen“.',
                                                          )
                                                        : t('settings.syncPublicPendingKey')}
                                                </span>
                                            )}
                                        </div>

                                        <div className="flex items-center gap-1 shrink-0">
                                            {onMoveSync && (
                                                <>
                                                    <button
                                                        type="button"
                                                        disabled={idx === 0}
                                                        onClick={() => onMoveSync(idx, -1)}
                                                        className="p-1 rounded text-theme-light hover:text-theme-primary hover:bg-bg-app disabled:opacity-30 disabled:pointer-events-none"
                                                        title={t('settings.syncMoveUp')}
                                                        aria-label={t('settings.syncMoveUp')}
                                                    >
                                                        <ArrowUp size={13} />
                                                    </button>
                                                    <button
                                                        type="button"
                                                        disabled={idx === unifiedList.length - 1}
                                                        onClick={() => onMoveSync(idx, 1)}
                                                        className="p-1 rounded text-theme-light hover:text-theme-primary hover:bg-bg-app disabled:opacity-30 disabled:pointer-events-none"
                                                        title={t('settings.syncMoveDown')}
                                                        aria-label={t('settings.syncMoveDown')}
                                                    >
                                                        <ArrowDown size={13} />
                                                    </button>
                                                </>
                                            )}
                                            {canPauseToggle && (onToggleSyncPause || onToggleDiscoveredDrop || onTogglePublicDrop) && (
                                                <Button
                                                    type="button"
                                                    variant="outline"
                                                    size="sm"
                                                    onClick={() => {
                                                        if (onToggleSyncPause) {
                                                            onToggleSyncPause(drop);
                                                        } else if (matchingPublic && onTogglePublicDrop) {
                                                            onTogglePublicDrop(matchingPublic);
                                                        } else if (onToggleDiscoveredDrop) {
                                                            onToggleDiscoveredDrop(drop);
                                                        }
                                                    }}
                                                    className="text-[11px] h-7 px-2 gap-1"
                                                >
                                                    {drop.isPaused ? <Play size={11} /> : <Pause size={11} />}
                                                    <span>
                                                        {drop.isPaused
                                                            ? t('settings.syncResumeBtn')
                                                            : t('settings.syncPauseBtn')}
                                                    </span>
                                                </Button>
                                            )}
                                            {matchingPublic && (
                                                <button
                                                    type="button"
                                                    onClick={() => {
                                                        onClearDeletePublicDropError?.();
                                                        setDeletePublicRemoteData(Boolean(matchingPublic.accessPubkey));
                                                        setPendingPublicDelete(matchingPublic);
                                                    }}
                                                    className="text-theme-placeholder hover:text-rose-600 p-1 rounded transition-colors"
                                                    title={t('common.delete')}
                                                    aria-label={t('common.delete')}
                                                >
                                                    <Trash2 size={14} />
                                                </button>
                                            )}
                                        </div>
                                    </div>

                                    {matchingPublic && status === 'pending_auth' && (
                                        <div className="flex flex-wrap items-center gap-2 pt-1.5 border-t border-theme-subtle/40">
                                            {hasRegisterUrl && (
                                                <Button
                                                    type="button"
                                                    variant="primary"
                                                    size="sm"
                                                    onClick={() => handleOpenRegister(matchingPublic)}
                                                    className="gap-1.5 text-[11px] h-7 px-2.5"
                                                >
                                                    <ExternalLink size={12} />
                                                    <span>{t('settings.syncPublicOpenRegister')}</span>
                                                </Button>
                                            )}
                                            {matchingPublic.accessPubkey && (
                                                <Button
                                                    type="button"
                                                    variant="outline"
                                                    size="sm"
                                                    onClick={() => handleCopyKey(matchingPublic)}
                                                    className="gap-1.5 text-[11px] h-7 px-2.5"
                                                >
                                                    {isCopied ? <Check size={12} className="text-emerald-600" /> : <Copy size={12} />}
                                                    <span>{t('settings.syncPublicCopyKey')}</span>
                                                </Button>
                                            )}
                                            <Button
                                                type="button"
                                                variant="outline"
                                                size="sm"
                                                onClick={() => onCheckPublicDropAuth(matchingPublic)}
                                                disabled={isChecking}
                                                className="gap-1.5 text-[11px] h-7 px-2.5"
                                            >
                                                <RefreshCw size={12} className={isChecking ? 'animate-spin' : ''} />
                                                <span>{t('settings.syncPublicCheckAuth')}</span>
                                            </Button>
                                        </div>
                                    )}
                                </div>
                            );
                        })}
                    </div>
                )}
            </div>

            <ConfirmationModal
                isOpen={pendingPublicDelete !== null}
                title={t('settings.syncPublicDeleteConfirmTitle')}
                description={
                    <div className="space-y-3 text-sm text-theme-secondary">
                        <p>{t('settings.syncPublicDeleteConfirmDesc')}</p>
                        {pendingPublicDelete && (
                            <p className="font-mono text-xs bg-bg-app px-2.5 py-1.5 rounded-lg border border-theme-subtle break-all">
                                {pendingPublicDelete.writeUrl}
                            </p>
                        )}
                        {pendingPublicDelete?.accessPubkey && (
                            <label className={`flex items-start gap-2 text-xs text-theme-primary pt-1 ${isDeletingPublicDrop || isDeletingPublicAccount ? 'opacity-60 cursor-not-allowed' : 'cursor-pointer'}`}>
                                <input
                                    type="checkbox"
                                    checked={deletePublicRemoteData}
                                    disabled={isDeletingPublicDrop || isDeletingPublicAccount}
                                    onChange={(e) => {
                                        onClearDeletePublicDropError?.();
                                        setDeletePublicRemoteData(e.target.checked);
                                    }}
                                    className="mt-0.5 rounded border-theme-subtle text-theme-primary focus:ring-theme-primary disabled:opacity-50"
                                />
                                <span>{t('settings.syncPublicDeleteRemoteLabel')}</span>
                            </label>
                        )}
                        {pendingPublicDelete?.accessPubkey && onDeletePublicSyncAccount && (
                            <div
                                data-testid="public-sync-account-danger-zone"
                                className="p-3 rounded-xl border border-rose-200 bg-rose-50/70 space-y-2 text-xs"
                            >
                                <p className="font-bold text-rose-800">
                                    {t('settings.syncPublicDangerZoneTitle')}
                                </p>
                                <p className="text-rose-700 leading-snug">
                                    {t('settings.syncPublicDangerZoneDesc')}
                                </p>
                                <Button
                                    type="button"
                                    variant="danger"
                                    size="sm"
                                    data-testid="delete-public-sync-account-btn"
                                    disabled={isDeletingPublicDrop || isDeletingPublicAccount}
                                    onClick={() => void handleConfirmDeleteAccount()}
                                >
                                    {isDeletingPublicAccount
                                        ? t('common.loading')
                                        : t('settings.syncPublicDeleteAccountBtn')}
                                </Button>
                            </div>
                        )}
                        {deletePublicDropError && (
                            <div
                                data-testid="public-sync-delete-error"
                                className="p-2.5 rounded-lg border border-rose-200 bg-rose-50 text-rose-800 text-xs flex items-start gap-2"
                            >
                                <AlertTriangle size={14} className="shrink-0 mt-0.5 text-rose-600" />
                                <span>{deletePublicDropError}</span>
                            </div>
                        )}
                    </div>
                }
                confirmVariant="danger"
                confirmText={t('common.delete')}
                isProcessing={isDeletingPublicDrop || isDeletingPublicAccount}
                onConfirm={handleConfirmDelete}
                onCancel={() => {
                    if (!isDeletingPublicDrop && !isDeletingPublicAccount) {
                        onClearDeletePublicDropError?.();
                        setPendingPublicDelete(null);
                    }
                }}
            />
        </div>
    );
};
