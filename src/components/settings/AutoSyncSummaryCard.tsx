// src/components/settings/AutoSyncSummaryCard.tsx
import React, { useState, useEffect, useCallback, useMemo, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { Cloud, RefreshCw, CheckCircle2, AlertTriangle, Wifi, ExternalLink, Copy } from 'lucide-react';
import { openUrl } from '@tauri-apps/plugin-opener';
import {
    AppConfigDto,
    FrontendDiscoveredSync,
    FrontendSyncOverviewStatus,
    StoredPublicSync,
    UiPreferencesPatch,
} from '../../types';
import { marketService } from '../../services/marketService';
import { settingsService } from '../../services/settingsService';
import { protectCommandOptions } from '../../services/commandPolicy';
import { useOptionalSession } from '../../context/SessionContext';
import { notifySyncStatusUpdated, SYNC_STATUS_UPDATED_EVENT } from '../../utils/syncEvents';
import { copyToClipboard } from '../../utils/clipboard';
import { translateError } from '../../utils/errorHelper';
import { formatSyncHostLabel } from '../../utils/syncUrl';
import { collectRevokedNotices, isSafeExternalSyncUrl, normalizeEndpointUrl } from './sync/syncHelpers';
import { StarterSyncConfirmModal } from './sync/StarterSyncConfirmModal';
import { Card } from '../ui/Card';
import { Button } from '../ui/Button';

function extractHostname(rawUrl?: string | null): string | null {
    if (!rawUrl) return null;
    const formatted = formatSyncHostLabel(rawUrl);
    return formatted || rawUrl;
}

export interface AutoSyncSummaryCardProps {
    config: AppConfigDto | null;
    onPatchUiPreferences?: (patch: UiPreferencesPatch) => Promise<void> | void;
    onConfigUpdated?: (newConfig: AppConfigDto) => void;
    showQuickConnect?: boolean;
}

export const AutoSyncSummaryCard: React.FC<AutoSyncSummaryCardProps> = ({
    config,
    onPatchUiPreferences,
    onConfigUpdated,
    showQuickConnect = true,
}) => {
    const { t } = useTranslation();
    const session = useOptionalSession();
    const [discoveredSyncs, setDiscoveredSyncs] = useState<FrontendDiscoveredSync[]>([]);
    const [syncOverview, setSyncOverview] = useState<FrontendSyncOverviewStatus | null>(null);
    const [isStarterModalOpen, setIsStarterModalOpen] = useState(false);
    const [isConnecting, setIsConnecting] = useState(false);
    const [isTogglingMaster, setIsTogglingMaster] = useState(false);
    const [feedback, setFeedback] = useState<{ type: 'success' | 'error' | 'info'; message: string } | null>(null);
    const isMountedRef = useRef(true);
    const isTogglingMasterRef = useRef(false);
    const masterCheckboxRef = useRef<HTMLInputElement | null>(null);

    useEffect(() => {
        isMountedRef.current = true;
        return () => {
            isMountedRef.current = false;
        };
    }, []);

    const loadDiscovered = useCallback(async () => {
        try {
            const [list, overview] = await Promise.all([
                typeof marketService?.discoverAvailableSyncs === 'function'
                    ? marketService.discoverAvailableSyncs().catch(() => null)
                    : Promise.resolve(null),
                typeof marketService?.getSyncOverviewStatus === 'function'
                    ? marketService.getSyncOverviewStatus().catch(() => null)
                    : Promise.resolve(null),
            ]);
            if (isMountedRef.current) {
                if (Array.isArray(list)) setDiscoveredSyncs(list);
                if (overview) setSyncOverview(overview);
            }
        } catch {
            // Keep existing discovered sync state
        }
    }, []);

    useEffect(() => {
        loadDiscovered();
        const onSyncUpdate = () => {
            loadDiscovered();
        };
        window.addEventListener(SYNC_STATUS_UPDATED_EVENT, onSyncUpdate);
        return () => {
            window.removeEventListener(SYNC_STATUS_UPDATED_EVENT, onSyncUpdate);
        };
    }, [loadDiscovered]);

    const { connectedHosts, unreachableHosts } = useMemo(() => {
        const connected: string[] = [];
        const unreachable: string[] = [];
        const seenConnected = new Set<string>();
        const seenUnreachable = new Set<string>();

        const disabledSet = new Set(
            (config?.securityPolicy.disabledSyncUrls || [])
                .map((u) => normalizeEndpointUrl(u))
                .filter(Boolean),
        );

        const pushUnique = (list: string[], seen: Set<string>, url?: string | null) => {
            const host = extractHostname(url);
            if (host && !seen.has(host)) {
                seen.add(host);
                list.push(host);
            }
        };

        const discoveredUrls = new Set<string>();
        for (const disc of discoveredSyncs) {
            const w = normalizeEndpointUrl(disc.descriptor?.writeUrl);
            const r = normalizeEndpointUrl(disc.descriptor?.readUrl);
            if (w) discoveredUrls.add(w);
            if (r) discoveredUrls.add(r);

            const st = (disc.status || disc.descriptor?.status || '').trim().toLowerCase();
            if (st === 'revoked' || st === 'pending_auth' || disc.isPaused) {
                continue;
            }
            const targetUrl = disc.descriptor?.readUrl || disc.descriptor?.writeUrl;
            if (st === 'unreachable' || (disc.descriptor?.failCount ?? 0) > 0) {
                pushUnique(unreachable, seenUnreachable, targetUrl);
            } else if (disc.isAuthorized) {
                pushUnique(connected, seenConnected, targetUrl);
            }
        }

        for (const pub of config?.securityPolicy.publicSyncs || []) {
            const pubStatus = (pub.status || '').trim().toLowerCase();
            if (
                pub.enabled === false ||
                pubStatus === 'revoked' ||
                pubStatus === 'pending_auth' ||
                (pub.authorizedChannels?.length ?? 0) === 0
            ) {
                continue;
            }
            const w = normalizeEndpointUrl(pub.writeUrl);
            const r = normalizeEndpointUrl(pub.readUrl);
            if ((w && disabledSet.has(w)) || (r && disabledSet.has(r))) {
                continue;
            }
            if ((w && discoveredUrls.has(w)) || (r && discoveredUrls.has(r))) {
                continue;
            }
            const targetUrl = pub.readUrl || pub.writeUrl;
            if (pubStatus === 'unreachable') {
                pushUnique(unreachable, seenUnreachable, targetUrl);
            } else {
                pushUnique(connected, seenConnected, targetUrl);
            }
        }

        return { connectedHosts: connected, unreachableHosts: unreachable };
    }, [config?.securityPolicy.disabledSyncUrls, config?.securityPolicy.publicSyncs, discoveredSyncs]);

    const postEnabled = config?.uiPreferences.postAcceptFromContacts ?? true;
    const marketEnabled = config?.uiPreferences.marketSyncEnabled ?? true;
    const wotEnabled = config?.uiPreferences.wotShareViaSync ?? true;
    const backupEnabled = config?.securityPolicy.syncBackupEnabled ?? true;

    const allChannelsOn = postEnabled && marketEnabled && wotEnabled && backupEnabled;
    const anyChannelOn = postEnabled || marketEnabled || wotEnabled || backupEnabled;
    const isPartiallyActive = anyChannelOn && !allChannelsOn;

    useEffect(() => {
        if (masterCheckboxRef.current) {
            masterCheckboxRef.current.indeterminate = isPartiallyActive;
        }
    }, [isPartiallyActive]);

    const handlePatchUi = async (patch: UiPreferencesPatch) => {
        if (onPatchUiPreferences) {
            await onPatchUiPreferences(patch);
            return;
        }
        setFeedback(null);
        try {
            const runPatch = async (pwd?: string | null) =>
                await settingsService.patchUiPreferences(patch, pwd || undefined);
            const updatedUi = session?.protectAction
                ? await session.protectAction((pwd) => runPatch(pwd))
                : await runPatch();
            if (updatedUi && config && onConfigUpdated) {
                onConfigUpdated({ ...config, uiPreferences: updatedUi });
            }
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const handleMasterToggle = async (enabled: boolean) => {
        if (isTogglingMasterRef.current) return;
        isTogglingMasterRef.current = true;
        setIsTogglingMaster(true);
        setFeedback(null);
        try {
            const runToggle = async (pwd?: string | null) => {
                const updatedSec = await settingsService.patchSecurityPolicy(
                    { syncBackupEnabled: enabled },
                    pwd || undefined,
                );
                const updatedUi = await settingsService.patchUiPreferences(
                    {
                        postAcceptFromContacts: enabled,
                        marketSyncEnabled: enabled,
                        wotShareViaSync: enabled,
                    },
                    pwd || undefined,
                );
                return { updatedSec, updatedUi };
            };
            const result = session?.protectAction
                ? await session.protectAction(
                      (pwd) => runToggle(pwd),
                      protectCommandOptions('patch_security_policy'),
                  )
                : await runToggle();
            if (!isMountedRef.current) return;
            if (result && onConfigUpdated) {
                if (config) {
                    onConfigUpdated({
                        ...config,
                        securityPolicy: result.updatedSec,
                        uiPreferences: result.updatedUi,
                    });
                } else {
                    const fresh = await settingsService.getConfig().catch(() => null);
                    if (isMountedRef.current && fresh) onConfigUpdated(fresh);
                }
            }
            notifySyncStatusUpdated();
        } catch (err) {
            if (!isMountedRef.current) return;
            setFeedback({ type: 'error', message: translateError(err, t) });
            if (onConfigUpdated) {
                const fresh = await settingsService.getConfig().catch(() => null);
                if (isMountedRef.current && fresh) onConfigUpdated(fresh);
            }
        } finally {
            isTogglingMasterRef.current = false;
            if (isMountedRef.current) {
                setIsTogglingMaster(false);
            }
        }
    };

    const pendingPublicSyncs = useMemo(() => {
        return (config?.securityPolicy.publicSyncs || []).filter(
            (pub) =>
                pub.status !== 'revoked' &&
                (!pub.enabled || pub.status === 'pending_auth' || (pub.authorizedChannels?.length ?? 0) === 0)
        );
    }, [config?.securityPolicy.publicSyncs]);

    const revokedNotices = useMemo(
        () => collectRevokedNotices(discoveredSyncs, config?.securityPolicy.publicSyncs || []),
        [discoveredSyncs, config?.securityPolicy.publicSyncs]
    );

    const handleAdoptReplacementUrl = async (url: string) => {
        if (typeof marketService?.probePublicSync !== 'function') return;
        setIsConnecting(true);
        setFeedback(null);
        try {
            const runSave = async (pwd?: string | null) => {
                const info = await marketService.probePublicSync(url, pwd || undefined);
                if (!info) return null;
                const hasAuth = (info.authorizedChannels || []).length > 0;
                await marketService.savePublicSync(
                    {
                        writeUrl: info.writeUrl,
                        readUrl: info.readUrl,
                        dropPub: info.dropPub,
                        registerUrl: info.registerUrl,
                        enabled: hasAuth,
                    },
                    pwd || undefined
                );
                return { hasAuth, hasRegisterUrl: Boolean(info.registerUrl) };
            };
            const saveResult = session?.protectAction
                ? await session.protectAction(
                      (pwd) => runSave(pwd),
                      protectCommandOptions('save_public_sync'),
                  )
                : await runSave();
            if (saveResult) {
                const fresh = await settingsService.getConfig().catch(() => null);
                if (fresh) {
                    onConfigUpdated?.(fresh);
                }
                await loadDiscovered();
                notifySyncStatusUpdated();
                setFeedback({
                    type: saveResult.hasAuth ? 'success' : 'info',
                    message: saveResult.hasAuth
                        ? t('settings.syncProbeSuccess')
                        : saveResult.hasRegisterUrl
                          ? t('settings.syncProbeUnauthorizedPublic')
                          : t('settings.syncProbeUnauthorized'),
                });
            }
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        } finally {
            setIsConnecting(false);
        }
    };

    const handleOpenPendingRegister = async (drop: StoredPublicSync) => {
        if (!isSafeExternalSyncUrl(drop.registerUrl) || !drop.registerUrl) {
            return;
        }
        const sep = drop.registerUrl.includes('?') ? '&' : '?';
        const fullUrl = `${drop.registerUrl}${sep}key=${encodeURIComponent(drop.accessPubkey)}`;
        try {
            await openUrl(fullUrl);
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const handleCopyPendingKey = async (drop: StoredPublicSync) => {
        try {
            await copyToClipboard(drop.accessPubkey);
            setFeedback({ type: 'success', message: t('settings.syncPublicKeyCopied') });
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const handleRecheckPendingDrop = async (drop: StoredPublicSync) => {
        if (typeof marketService?.probePublicSync !== 'function') return;
        setIsConnecting(true);
        setFeedback(null);
        try {
            const action = async (pwd: string | null) => {
                const info = await marketService.probePublicSync(drop.writeUrl, pwd || undefined);
                if (!info) return null;
                const hasAuth = (info.authorizedChannels || []).length > 0;
                await marketService.savePublicSync(
                    {
                        writeUrl: info.writeUrl,
                        readUrl: info.readUrl,
                        dropPub: info.dropPub,
                        registerUrl: info.registerUrl,
                        enabled: hasAuth,
                    },
                    pwd || undefined,
                );
                return { info, hasAuth };
            };
            const res = session?.protectAction
                ? await session.protectAction(action, protectCommandOptions('save_public_sync'))
                : await action(null);
            if (res) {
                const fresh = await settingsService.getConfig().catch(() => null);
                if (fresh) {
                    onConfigUpdated?.(fresh);
                }
                await loadDiscovered();
                notifySyncStatusUpdated();
                setFeedback({
                    type: res.hasAuth ? 'success' : 'info',
                    message: res.hasAuth
                        ? t('settings.syncProbeSuccess')
                        : res.info.registerUrl
                          ? t('settings.syncProbeUnauthorizedPublic')
                          : t('settings.syncProbeUnauthorized'),
                });
            }
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        } finally {
            setIsConnecting(false);
        }
    };

    const handleQuickConnectCommunity = () => {
        setFeedback(null);
        setIsStarterModalOpen(true);
    };

    const handleStarterConnected = async () => {
        const fresh = await settingsService.getConfig().catch(() => null);
        if (fresh) {
            onConfigUpdated?.(fresh);
        }
        await loadDiscovered();
        notifySyncStatusUpdated();
        setFeedback({
            type: 'success',
            message: t('settings.syncProbeSuccess'),
        });
    };

    const hasOutageOnly = connectedHosts.length === 0 && unreachableHosts.length > 0;
    const statusText =
        connectedHosts.length === 1
            ? t('settings.autoSyncConnectedHost', { host: connectedHosts[0] })
            : connectedHosts.length > 1
            ? t('settings.autoSyncConnectedMultiple', {
                  host: connectedHosts[0],
                  more: connectedHosts.length - 1,
              })
            : hasOutageOnly
            ? t('statusChip.syncFailing')
            : t('settings.autoSyncDisconnected');

    return (
        <Card
            header={
                <div className="flex items-center justify-between w-full">
                    <div className="flex items-center gap-2">
                        <Cloud size={18} className="text-theme-primary" />
                        <span className="font-black text-xs uppercase tracking-widest">
                            {t('settings.autoSyncTitle')}
                        </span>
                    </div>
                    <span className="text-[11px] font-semibold text-theme-secondary flex items-center gap-1.5">
                        <span
                            className={`w-2 h-2 rounded-full ${
                                connectedHosts.length > 0
                                    ? 'bg-emerald-500'
                                    : hasOutageOnly
                                      ? 'bg-amber-500'
                                      : 'bg-slate-400'
                            }`}
                        />
                        <span data-testid="auto-sync-connection-status">{statusText}</span>
                    </span>
                </div>
            }
        >
            <div className="space-y-4">
                {showQuickConnect && connectedHosts.length === 0 && !hasOutageOnly && (
                    <div className="flex flex-wrap items-center justify-between gap-3 p-3 rounded-xl bg-amber-50/70 border border-amber-200/70">
                        <p className="text-xs text-amber-900 font-medium">
                            {t('settings.autoSyncDisconnected')}
                        </p>
                        <Button
                            type="button"
                            size="sm"
                            variant="secondary"
                            disabled={isConnecting}
                            onClick={handleQuickConnectCommunity}
                            data-testid="auto-sync-quick-connect-btn"
                            className="gap-1.5 text-xs shrink-0"
                        >
                            {isConnecting ? (
                                <RefreshCw size={13} className="animate-spin" />
                            ) : (
                                <Cloud size={13} />
                            )}
                            <span>{t('settings.autoSyncConnectCommunityBtn')}</span>
                        </Button>
                    </div>
                )}

                {syncOverview?.isStarterOnly && (
                    <div
                        data-testid="auto-sync-starter-only-notice"
                        className="p-3 rounded-xl border border-amber-200 bg-amber-50/70 text-xs text-amber-950 flex items-start gap-2"
                    >
                        <AlertTriangle size={15} className="text-amber-600 shrink-0 mt-0.5" />
                        <span>
                            {t('settings.starterOnlyNotice', {
                                days: syncOverview.starterBackupTtlDays ?? 90,
                                defaultValue:
                                    'Nur öffentlicher Starthilfe-Sync aktiv – Backups werden nach {{days}} Tagen ohne Nutzung gelöscht. Bitte besorge dir bald einen Gemeinschaftsserver über Freunde oder eine lokale Gruppe.',
                            })}
                        </span>
                    </div>
                )}

                {(syncOverview?.quotaExceededHosts?.length ?? 0) > 0 && (
                    <div
                        data-testid="auto-sync-quota-exceeded-notice"
                        className="p-3 rounded-xl border border-amber-300 bg-amber-50 text-xs text-amber-950 flex items-start gap-2"
                    >
                        <AlertTriangle size={15} className="text-amber-600 shrink-0 mt-0.5" />
                        <span>
                            {t('settings.syncQuotaExceededNotice', {
                                hosts: syncOverview!.quotaExceededHosts!.join(', '),
                                defaultValue:
                                    'Speicherplatz beim Sync-Dienst voll ({{hosts}}). Bitte nutze oder ergänze einen Gemeinschaftsserver.',
                            })}
                        </span>
                    </div>
                )}

                {feedback && (
                    <div
                        className={`p-3 rounded-xl border text-xs flex items-center gap-2 ${
                            feedback.type === 'success'
                                ? 'bg-emerald-50 text-emerald-800 border-emerald-200'
                                : feedback.type === 'info'
                                ? 'bg-amber-50 text-amber-800 border-amber-200'
                                : 'bg-rose-50 text-rose-800 border-rose-200'
                        }`}
                    >
                        {feedback.type === 'success' ? (
                            <CheckCircle2 size={15} className="shrink-0" />
                        ) : (
                            <AlertTriangle size={15} className="shrink-0" />
                        )}
                        <span>{feedback.message}</span>
                    </div>
                )}

                {revokedNotices.length > 0 && (
                    <div
                        data-testid="auto-sync-revocation-alert"
                        className="p-3 rounded-xl border border-amber-300 bg-amber-50/90 space-y-2 text-xs text-amber-950"
                    >
                        <div className="font-bold flex items-center gap-1.5">
                            <AlertTriangle size={14} className="text-amber-600 shrink-0" />
                            <span>{t('settings.syncRevocationBannerTitle')}</span>
                        </div>
                        {revokedNotices.map((item, idx) => (
                            <div key={item.url + idx} className="pt-1 border-t border-amber-200/70 space-y-1">
                                <div className="font-mono text-[11px] break-all font-semibold">{item.url}</div>
                                <div>
                                    {item.status === 'revoked'
                                        ? t('settings.syncStatusRevoked')
                                        : item.sunsetAt
                                        ? t('settings.syncStatusDeprecatingDate', {
                                              date: new Date(item.sunsetAt * 1000).toLocaleDateString(),
                                          })
                                        : t('settings.syncStatusDeprecating')}
                                    {item.reason ? ` — ${item.reason}` : ''}
                                </div>
                                {item.replacement?.writeUrl && (
                                    <div className="flex flex-wrap items-center gap-2 pt-1">
                                        <span className="font-mono text-[11px] break-all">
                                            → {item.replacement.writeUrl}
                                        </span>
                                        <Button
                                            type="button"
                                            size="xs"
                                            variant="secondary"
                                            disabled={isConnecting}
                                            onClick={() => void handleAdoptReplacementUrl(item.replacement!.writeUrl)}
                                            className="text-xs"
                                        >
                                            {t('settings.syncUseReplacement')}
                                        </Button>
                                    </div>
                                )}
                            </div>
                        ))}
                    </div>
                )}

                {pendingPublicSyncs.length > 0 && (
                    <div
                        data-testid="auto-sync-pending-auth-actions"
                        className="p-3 rounded-xl border border-amber-200/80 bg-amber-50/70 space-y-2.5"
                    >
                        {pendingPublicSyncs.map((drop) => (
                            <div key={drop.writeUrl} className="space-y-2">
                                <p className="text-xs font-medium text-amber-900">
                                    {drop.registerUrl
                                        ? t('settings.syncProbeUnauthorizedPublic')
                                        : t('settings.syncProbeUnauthorized')}
                                </p>
                                <div className="flex flex-wrap gap-2">
                                    {isSafeExternalSyncUrl(drop.registerUrl) && (
                                        <Button
                                            type="button"
                                            size="xs"
                                            variant="primary"
                                            onClick={() => void handleOpenPendingRegister(drop)}
                                            data-testid="auto-sync-open-register-btn"
                                            className="gap-1.5 text-xs"
                                        >
                                            <ExternalLink size={12} />
                                            <span>{t('settings.syncPublicOpenRegister')}</span>
                                        </Button>
                                    )}
                                    {drop.accessPubkey && (
                                        <Button
                                            type="button"
                                            size="xs"
                                            variant="secondary"
                                            onClick={() => void handleCopyPendingKey(drop)}
                                            data-testid="auto-sync-copy-access-key-btn"
                                            className="gap-1.5 text-xs"
                                        >
                                            <Copy size={12} />
                                            <span>{t('settings.syncPublicCopyKey')}</span>
                                        </Button>
                                    )}
                                    <Button
                                        type="button"
                                        size="xs"
                                        variant="outline"
                                        disabled={isConnecting}
                                        onClick={() => void handleRecheckPendingDrop(drop)}
                                        data-testid="auto-sync-recheck-auth-btn"
                                        className="gap-1.5 text-xs"
                                    >
                                        <RefreshCw size={12} className={isConnecting ? 'animate-spin' : ''} />
                                        <span>{t('settings.syncPublicCheckAuth')}</span>
                                    </Button>
                                </div>
                            </div>
                        ))}
                    </div>
                )}

                {/* Master toggle for background sync */}
                <label className={`flex items-start gap-3 p-3.5 rounded-xl border border-theme-subtle bg-white hover:border-theme-primary/40 transition-colors ${isTogglingMaster ? 'opacity-60 cursor-wait' : 'cursor-pointer'}`}>
                    <input
                        ref={masterCheckboxRef}
                        type="checkbox"
                        data-testid="auto-sync-master-toggle"
                        checked={allChannelsOn}
                        aria-checked={isPartiallyActive ? 'mixed' : allChannelsOn}
                        disabled={isTogglingMaster}
                        onChange={(e) => void handleMasterToggle(e.target.checked)}
                        className="mt-0.5 rounded border-theme-subtle text-theme-primary focus:ring-theme-primary cursor-pointer disabled:cursor-wait"
                    />
                    <div className="flex-1 space-y-1">
                        <div className="flex flex-wrap items-center gap-2">
                            <span className="text-xs font-bold text-theme-secondary">
                                {t('settings.autoSyncLabel')}
                            </span>
                            {isPartiallyActive && (
                                <span
                                    data-testid="auto-sync-custom-badge"
                                    className="text-[10px] font-bold px-2 py-0.5 rounded-full bg-amber-100 text-amber-800 border border-amber-200"
                                >
                                    {t('settings.autoSyncCustomBadge')}
                                </span>
                            )}
                        </div>
                        <p className="text-[11px] text-theme-light leading-relaxed">
                            {t('settings.autoSyncDesc')}
                        </p>
                    </div>
                </label>

                {/* WiFi-only toggle */}
                <label className="flex items-start gap-3 p-3 rounded-xl border border-theme-subtle/70 bg-bg-app/50 hover:border-theme-primary/30 transition-colors cursor-pointer">
                    <input
                        type="checkbox"
                        data-testid="settings-wifi-only-toggle"
                        checked={config?.uiPreferences.marketPollWifiOnly ?? false}
                        onChange={(e) => void handlePatchUi({ marketPollWifiOnly: e.target.checked })}
                        className="mt-0.5 rounded border-theme-subtle text-theme-primary focus:ring-theme-primary cursor-pointer"
                    />
                    <div className="flex-1">
                        <span className="text-xs font-bold text-theme-secondary flex items-center gap-1.5">
                            <Wifi size={13} className="text-theme-primary" />
                            <span>{t('settings.marketPollWifiOnly')}</span>
                        </span>
                        <p className="text-[11px] text-theme-light mt-0.5">
                            {t('settings.marketPollWifiOnlyDesc')}
                        </p>
                    </div>
                </label>
            </div>

            <StarterSyncConfirmModal
                isOpen={isStarterModalOpen}
                onClose={() => setIsStarterModalOpen(false)}
                onConnected={handleStarterConnected}
            />
        </Card>
    );
};

export default AutoSyncSummaryCard;
