// src/components/settings/sync/useSyncServiceAdmin.ts
import { useState, useEffect, useCallback, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import {
    AppConfigDto,
    FrontendDiscoveredSync,
    FrontendMemberPolicyDto,
    FrontendSyncAdminStatus,
    FrontendSyncDescriptor,
    StoredPublicSync,
} from '../../../types';
import { marketService } from '../../../services/marketService';
import { settingsService } from '../../../services/settingsService';
import { protectCommandOptions } from '../../../services/commandPolicy';
import { useSession, type ProtectActionOptions } from '../../../context/SessionContext';
import { copyToClipboard } from '../../../utils/clipboard';
import { runSyncBackupPass } from '../../../sync/syncBridge';
import { notifySyncStatusUpdated, SYNC_STATUS_UPDATED_EVENT } from '../../../utils/syncEvents';
import { translateError } from '../../../utils/errorHelper';
import { useRateLimitCooldown } from '../../../hooks/useRateLimitCooldown';
import { isSyncListJsonUrl } from '../../../utils/syncUrl';
import { openUrl } from '@tauri-apps/plugin-opener';
import type { SyncListConnectTarget } from './StarterSyncConfirmModal';
import {
    ChannelSettingsState,
    CONSUMER_SYNC_DRAFT_KEY,
    HOST_SYNC_DRAFT_KEY,
    HostQuotasState,
    isSafeExternalSyncUrl,
    SyncFeedback,
    SyncProbeResult,
    buildChannelSettings,
    getSyncEndpointKey,
    mergeUnifiedSyncEntries,
    normalizeHostQuotas,
    resolveNormalizedSyncUrl,
    useSessionDraft,
} from './syncHelpers';

export interface UseSyncServiceAdminOptions {
    config: AppConfigDto | null;
    onConfigUpdated?: (newConfig: AppConfigDto) => void;
}

/**
 * Manages sync drop discovery, channel settings, public sync registration, and active hosted sync admin actions.
 */
export function useSyncServiceAdmin({ config, onConfigUpdated }: UseSyncServiceAdminOptions) {
    const { t } = useTranslation();
    const { protectAction } = useSession();

    const [isLoading, setIsLoading] = useState(false);
    const [feedback, setFeedback] = useState<SyncFeedback | null>(null);

    const [discoveredDrops, setDiscoveredDrops] = useState<FrontendDiscoveredSync[]>([]);
    const [configuredPublicDrops, setConfiguredPublicDrops] = useState<StoredPublicSync[]>([]);
    const [inputUrl, setInputUrl] = useSessionDraft(CONSUMER_SYNC_DRAFT_KEY);
    const [isProbing, setIsProbing] = useState(false);
    const [isProbingContacts, setIsProbingContacts] = useState(false);
    const [probeResult, setProbeResult] = useState<SyncProbeResult | null>(null);
    const [pendingListConnect, setPendingListConnect] = useState<SyncListConnectTarget | null>(null);
    const { cooldownSeconds, isCoolingDown, checkAndTriggerCooldown } = useRateLimitCooldown();

    const [channelSettings, setChannelSettings] = useState<ChannelSettingsState>(() =>
        buildChannelSettings(config?.uiPreferences)
    );
    const [isDeletingPublicDrop, setIsDeletingPublicDrop] = useState(false);
    const [isDeletingPublicAccount, setIsDeletingPublicAccount] = useState(false);
    const [deletePublicDropError, setDeletePublicDropError] = useState<string | null>(null);
    const [checkingPublicUrl, setCheckingPublicUrl] = useState<string | null>(null);

    const [adminStatus, setAdminStatus] = useState<FrontendSyncAdminStatus | null>(null);
    const [hostPolicy, setHostPolicy] = useState<FrontendMemberPolicyDto>({
        directMin: 2,
        hop2Enabled: true,
        bridgeMin: 2,
        hop2Min: 2,
    });
    const [hostQuotas, setHostQuotas] = useState<HostQuotasState>({
        maxMembers: 300,
        maxTotalStorageMb: 2048,
        maxUserStorageMb: 25,
    });
    const [hostWebspaceUrl, setHostWebspaceUrl] = useSessionDraft(HOST_SYNC_DRAFT_KEY);
    const [isCopyingRustConfig, setIsCopyingRustConfig] = useState(false);
    const [isUpdatingPolicy, setIsUpdatingPolicy] = useState(false);
    const [isDeletingAdmin, setIsDeletingAdmin] = useState(false);
    const [isRevokingServer, setIsRevokingServer] = useState(false);

    const mountedRef = useRef(true);
    const loadSeqRef = useRef(0);
    const isHostDirtyRef = useRef(false);
    const probeInFlightRef = useRef<Promise<unknown> | null>(null);
    const timersRef = useRef<Set<ReturnType<typeof setTimeout>>>(new Set());

    useEffect(() => {
        mountedRef.current = true;
        const timers = timersRef.current;
        return () => {
            mountedRef.current = false;
            timers.forEach((id) => clearTimeout(id));
            timers.clear();
        };
    }, []);

    const scheduleBackupPass = useCallback(() => {
        const timerId = setTimeout(() => {
            timersRef.current.delete(timerId);
            if (!mountedRef.current) return;
            runSyncBackupPass(true).catch(() => {});
        }, 1000);
        timersRef.current.add(timerId);
    }, []);

    const setHostPolicyDraft: typeof setHostPolicy = useCallback((next) => {
        isHostDirtyRef.current = true;
        setHostPolicy(next);
    }, []);

    const setHostQuotasDraft: typeof setHostQuotas = useCallback((next) => {
        isHostDirtyRef.current = true;
        setHostQuotas(next);
    }, []);

    useEffect(() => {
        if (!config) return;
        setChannelSettings(buildChannelSettings(config.uiPreferences));
        if (Array.isArray(config.securityPolicy.publicSyncs)) {
            setConfiguredPublicDrops(config.securityPolicy.publicSyncs);
        }
    }, [config]);

    const hasPublicSyncsRef = useRef(Boolean(config?.securityPolicy.publicSyncs?.length));
    useEffect(() => {
        hasPublicSyncsRef.current = Boolean(config?.securityPolicy.publicSyncs?.length);
    }, [config]);

    const runCoordinatedContactProbe = useCallback((expectedSeq: number) => {
        if (probeInFlightRef.current || typeof marketService.probeContactSyncs !== 'function') {
            return;
        }
        const probePromise = marketService
            .probeContactSyncs(false)
            .then(() => {
                if (!mountedRef.current || expectedSeq !== loadSeqRef.current) return;
                return marketService.discoverAvailableSyncs().then((refreshed) => {
                    if (mountedRef.current && expectedSeq === loadSeqRef.current && Array.isArray(refreshed)) {
                        setDiscoveredDrops(refreshed);
                    }
                });
            })
            .catch(() => {})
            .finally(() => {
                if (probeInFlightRef.current === probePromise) {
                    probeInFlightRef.current = null;
                }
            });
        probeInFlightRef.current = probePromise;
    }, []);

    const loadData = useCallback(async (allowMountProbe = false) => {
        const seq = ++loadSeqRef.current;
        setIsLoading(true);
        try {
            const [discovered, admin, freshConfig] = await Promise.all([
                marketService.discoverAvailableSyncs().catch(() => []),
                marketService.getSyncAdminStatus().catch(() => null),
                settingsService.getConfig().catch(() => null),
            ]);
            if (!mountedRef.current || seq !== loadSeqRef.current) return;
            const discList = Array.isArray(discovered) ? discovered : [];
            setDiscoveredDrops(discList);
            setAdminStatus(admin || null);
            if (admin && !isHostDirtyRef.current) {
                if (admin.cardPolicy) setHostPolicy(admin.cardPolicy);
                setHostQuotas({
                    maxMembers: admin.maxMembers || 300,
                    maxTotalStorageMb: admin.maxTotalStorageMb || 2048,
                    maxUserStorageMb: admin.maxUserStorageMb || 25,
                });
            }
            if (Array.isArray(freshConfig?.securityPolicy.publicSyncs)) {
                setConfiguredPublicDrops(freshConfig.securityPolicy.publicSyncs);
            } else if (!hasPublicSyncsRef.current) {
                setConfiguredPublicDrops([]);
            }

            if (allowMountProbe || discList.some((d) => d.status === 'unverified')) {
                runCoordinatedContactProbe(seq);
            }
        } catch {
            // Silently retain last known data
        } finally {
            if (mountedRef.current && seq === loadSeqRef.current) {
                setIsLoading(false);
            }
        }
    }, [runCoordinatedContactProbe]);

    useEffect(() => {
        void loadData(true);
        const handleSyncUpdated = () => {
            void loadData(false);
        };
        window.addEventListener(SYNC_STATUS_UPDATED_EVENT, handleSyncUpdated);
        return () => {
            window.removeEventListener(SYNC_STATUS_UPDATED_EVENT, handleSyncUpdated);
        };
    }, [loadData]);

    const runAction = async (
        setBusy: ((busy: boolean) => void) | null,
        fn: () => Promise<boolean | void>
    ): Promise<boolean> => {
        setBusy?.(true);
        setFeedback(null);
        try {
            const result = await fn();
            return result !== false;
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
            return false;
        } finally {
            setBusy?.(false);
        }
    };

    const runProtected = (
        setBusy: ((busy: boolean) => void) | null,
        fn: (pwd: string | undefined) => Promise<boolean | void>,
        options?: ProtectActionOptions,
    ) =>
        runAction(setBusy, async () => {
            let ok = false;
            await protectAction(async (pwd) => {
                ok = (await fn(pwd || undefined)) !== false;
            }, options);
            return ok;
        });

    const refreshDiscoveredDrops = async () => {
        const fresh = await marketService.discoverAvailableSyncs().catch(() => []);
        setDiscoveredDrops(fresh);
        notifySyncStatusUpdated();
        return fresh;
    };

    const updateChannelSetting = async <K extends keyof ChannelSettingsState>(
        key: K,
        value: ChannelSettingsState[K]
    ) => {
        let prevValue: ChannelSettingsState[K] | undefined;
        setChannelSettings((prev) => {
            prevValue = prev[key];
            return { ...prev, [key]: value };
        });
        let executed = false;
        try {
            const updatedUi = await protectAction(async (pwd) => {
                executed = true;
                return await settingsService.patchUiPreferences(
                    { [key]: value },
                    pwd || undefined,
                );
            });
            if (!mountedRef.current) return;
            if (!executed) {
                if (prevValue !== undefined) {
                    setChannelSettings((prev) => ({ ...prev, [key]: prevValue! }));
                }
                return;
            }
            if (updatedUi && config) {
                onConfigUpdated?.({ ...config, uiPreferences: updatedUi });
            }
            notifySyncStatusUpdated();
        } catch (err) {
            if (!mountedRef.current) return;
            if (prevValue !== undefined) {
                setChannelSettings((prev) => ({ ...prev, [key]: prevValue! }));
            }
            setFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const refreshPublicSyncSettings = async () => {
        const freshConfig = await settingsService.getConfig();
        if (freshConfig.securityPolicy.publicSyncs) {
            setConfiguredPublicDrops(freshConfig.securityPolicy.publicSyncs);
        }
        onConfigUpdated?.(freshConfig);
        notifySyncStatusUpdated();
    };

    const probeAndSavePublicSync = async (
        targetUrl: string,
        fallbackRegisterUrl?: string | null,
        password?: string
    ) => {
        const info = await marketService.probePublicSync(targetUrl, password);
        if (!info) return null;
        const hasAuth = (info.authorizedChannels || []).length > 0;
        await marketService.savePublicSync(
            {
                writeUrl: info.writeUrl,
                readUrl: info.readUrl,
                dropPub: info.dropPub,
                registerUrl: info.registerUrl ?? fallbackRegisterUrl,
                enabled: hasAuth,
            },
            password
        );
        await Promise.all([refreshPublicSyncSettings(), refreshDiscoveredDrops()]);
        return { info, hasAuth };
    };

    const handleStarterOrListConnected = async () => {
        await Promise.all([refreshPublicSyncSettings(), refreshDiscoveredDrops()]);
        setInputUrl('');
        setProbeResult({ status: 'success', message: t('settings.syncProbeSuccess') });
    };

    const handleProbeAndAdd = async () => {
        const targetUrl = resolveNormalizedSyncUrl(inputUrl, setInputUrl);
        if (!targetUrl) return;
        setIsProbing(true);
        setProbeResult(null);
        try {
            if (isSyncListJsonUrl(targetUrl)) {
                const probeRes = await marketService.probeSyncOrList(targetUrl);
                if (probeRes?.kind === 'list') {
                    setPendingListConnect({
                        listUrl: probeRes.listUrl,
                        title: probeRes.title,
                        serverCount: probeRes.serverCount,
                        verifiedManifest: probeRes.verifiedManifest,
                    });
                    return;
                }
            }
            const res = await protectAction(async (pwd) => {
                return await probeAndSavePublicSync(targetUrl, undefined, pwd || undefined);
            }, protectCommandOptions('save_public_sync'));
            if (res) {
                setInputUrl('');
                if (res.hasAuth) {
                    setProbeResult({ status: 'success', message: t('settings.syncProbeSuccess') });
                    if (res.info.authorizedChannels.includes('backup')) {
                        scheduleBackupPass();
                    }
                } else {
                    setProbeResult({
                        status: 'unauthorized',
                        message: res.info.registerUrl
                            ? t('settings.syncProbeUnauthorizedPublic')
                            : t('settings.syncProbeUnauthorized'),
                    });
                }
            }
        } catch (err) {
            checkAndTriggerCooldown(err);
            setProbeResult({
                status: 'error',
                message: `${t('settings.syncProbeError')}: ${translateError(err, t)}`,
            });
        } finally {
            setIsProbing(false);
        }
    };

    const handleActivateDiscoveredSync = async (writeUrl: string, registerUrl?: string | null) => {
        setFeedback(null);
        setCheckingPublicUrl(writeUrl);
        try {
            const res = await protectAction(
                async (pwd) => await probeAndSavePublicSync(writeUrl, registerUrl, pwd || undefined),
                protectCommandOptions('save_public_sync'),
            );
            if (!res) return;
            if (res.hasAuth) {
                setFeedback({ type: 'success', message: t('settings.syncProbeSuccess') });
                if (res.info.authorizedChannels.includes('backup')) {
                    scheduleBackupPass();
                }
                return;
            }
            const targetRegUrl = res.info.registerUrl ?? registerUrl;
            const accessPubkey = (res.info.accessPubkey || '').trim();
            if (isSafeExternalSyncUrl(targetRegUrl) && accessPubkey) {
                const sep = targetRegUrl.includes('?') ? '&' : '?';
                await openUrl(`${targetRegUrl}${sep}key=${encodeURIComponent(accessPubkey)}`);
                setFeedback({ type: 'info', message: t('settings.syncProbeUnauthorizedPublic') });
            } else {
                setFeedback({ type: 'info', message: t('settings.syncProbeUnauthorized') });
            }
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        } finally {
            setCheckingPublicUrl((prev) => (prev === writeUrl ? null : prev));
        }
    };

    const handleTogglePublicDrop = (drop: StoredPublicSync) =>
        runProtected(null, async (pwd) => {
            await marketService.savePublicSync(
                {
                    writeUrl: drop.writeUrl,
                    readUrl: drop.readUrl,
                    dropPub: drop.dropPub,
                    registerUrl: drop.registerUrl,
                    enabled: !drop.enabled,
                },
                pwd
            );
            await refreshPublicSyncSettings();
        }, protectCommandOptions('save_public_sync'));

    const handleRemovePublicSync = async (writeUrl: string, deleteRemoteSlots: boolean) => {
        setDeletePublicDropError(null);
        setIsDeletingPublicDrop(true);
        setFeedback(null);
        try {
            let completed = false;
            await protectAction(async (pwd) => {
                await marketService.removePublicSync(writeUrl, deleteRemoteSlots, pwd || undefined);
                await refreshPublicSyncSettings();
                setFeedback({ type: 'success', message: t('settings.syncPublicRemovedSuccess') });
                completed = true;
            }, protectCommandOptions('remove_public_sync'));
            return completed;
        } catch (err) {
            const msg = translateError(err, t);
            setDeletePublicDropError(msg);
            setFeedback({ type: 'error', message: msg });
            return false;
        } finally {
            setIsDeletingPublicDrop(false);
        }
    };

    const handleDeletePublicSyncAccount = async (writeUrl: string) => {
        setDeletePublicDropError(null);
        setIsDeletingPublicAccount(true);
        setFeedback(null);
        try {
            let completed = false;
            await protectAction(async (pwd) => {
                await marketService.deletePublicSyncAccount(writeUrl, pwd || undefined);
                await Promise.all([refreshPublicSyncSettings(), refreshDiscoveredDrops()]);
                setFeedback({
                    type: 'success',
                    message: t('settings.syncPublicAccountDeletedSuccess'),
                });
                completed = true;
            }, protectCommandOptions('delete_public_sync_account'));
            return completed;
        } catch (err) {
            const msg = translateError(err, t);
            setDeletePublicDropError(msg);
            setFeedback({ type: 'error', message: msg });
            return false;
        } finally {
            setIsDeletingPublicAccount(false);
        }
    };

    const handleConnectAsMemberFromHost = async (targetUrl: string) => {
        setIsProbing(true);
        setFeedback(null);
        try {
            const res = await protectAction(async (pwd) => {
                return await probeAndSavePublicSync(targetUrl, undefined, pwd || undefined);
            }, protectCommandOptions('save_public_sync'));
            if (res) {
                setFeedback({
                    type: res.hasAuth ? 'success' : 'info',
                    message: res.hasAuth
                        ? t('settings.syncProbeSuccess')
                        : res.info?.registerUrl
                          ? t('settings.syncProbeUnauthorizedPublic')
                          : t('settings.syncProbeUnauthorized'),
                });
                return true;
            }
            return false;
        } catch (err) {
            checkAndTriggerCooldown(err);
            setFeedback({
                type: 'error',
                message: `${t('settings.syncProbeError')}: ${translateError(err, t)}`,
            });
            return false;
        } finally {
            setIsProbing(false);
        }
    };

    const handleAdoptReplacementUrl = async (targetUrl: string) => {
        const normalized = resolveNormalizedSyncUrl(targetUrl, () => {});
        if (!normalized) return;
        setIsProbing(true);
        setFeedback(null);
        try {
            const res = await protectAction(async (pwd) => {
                return await probeAndSavePublicSync(normalized, undefined, pwd || undefined);
            }, protectCommandOptions('save_public_sync'));
            if (res) {
                setFeedback({
                    type: res.hasAuth ? 'success' : 'info',
                    message: res.hasAuth
                        ? t('settings.syncProbeSuccess')
                        : res.info?.registerUrl
                          ? t('settings.syncProbeUnauthorizedPublic')
                          : t('settings.syncProbeUnauthorized'),
                });
            }
        } catch (err) {
            checkAndTriggerCooldown(err);
            setFeedback({
                type: 'error',
                message: `${t('settings.syncProbeError')}: ${translateError(err, t)}`,
            });
        } finally {
            setIsProbing(false);
        }
    };

    const handleCheckPublicDropAuth = async (drop: StoredPublicSync) => {
        setCheckingPublicUrl(drop.writeUrl);
        setFeedback(null);
        setProbeResult(null);
        try {
            const res = await protectAction(async (pwd) => {
                return await probeAndSavePublicSync(drop.writeUrl, drop.registerUrl, pwd || undefined);
            }, protectCommandOptions('save_public_sync'));
            if (res) {
                setFeedback({
                    type: res.hasAuth ? 'success' : 'info',
                    message: res.hasAuth
                        ? t('settings.syncProbeSuccess')
                        : res.info.registerUrl || drop.registerUrl
                          ? t('settings.syncProbeUnauthorizedPublic')
                          : t('settings.syncProbeUnauthorized'),
                });
            }
        } catch (err) {
            checkAndTriggerCooldown(err);
            setFeedback({
                type: 'error',
                message: `${t('settings.syncProbeError')}: ${translateError(err, t)}`,
            });
        } finally {
            setCheckingPublicUrl(null);
        }
    };

    const unifiedSyncs = mergeUnifiedSyncEntries(discoveredDrops, configuredPublicDrops);
    const hasCustomPriority =
        Boolean(config?.securityPolicy.syncPriorityUrls?.length) ||
        unifiedSyncs.some((d) => Boolean(d.hasCustomPriority));

    const buildSelectedContactDescriptors = (entries: FrontendDiscoveredSync[]): FrontendSyncDescriptor[] => {
        const selected: FrontendSyncDescriptor[] = [];
        for (const item of entries) {
            const st = item.status || item.descriptor.status;
            const kind = item.kind || 'contact';
            if (kind === 'own' || kind === 'public') continue;
            if (item.isPaused || st === 'revoked' || st === 'pending_auth') continue;
            if (!item.descriptor.writeUrl?.trim() || !item.descriptor.readUrl?.trim() || !item.descriptor.dropPub?.trim()) {
                continue;
            }
            if ((item.isSelected || item.activeRank != null || item.isAuthorized) && selected.length < 3) {
                selected.push(item.descriptor);
            }
        }
        return selected;
    };

    const persistSyncOrderAndPauses = async (
        nextEntries: FrontendDiscoveredSync[],
        priorityUrls: string[] | undefined,
        disabledUrls: string[],
    ) => {
        const selectedDescriptors = buildSelectedContactDescriptors(nextEntries);
        await protectAction(async (pwd) => {
            await marketService.setSelectedUploadSyncs(selectedDescriptors, pwd || undefined, {
                priorityUrls,
                disabledUrls,
            });
        }, protectCommandOptions('set_selected_upload_syncs'));
        const freshCfg = await settingsService.getConfig().catch(() => null);
        if (freshCfg) {
            if (Array.isArray(freshCfg.securityPolicy.publicSyncs)) {
                setConfiguredPublicDrops(freshCfg.securityPolicy.publicSyncs);
            }
            onConfigUpdated?.(freshCfg);
        }
        await refreshDiscoveredDrops();
        scheduleBackupPass();
    };

    const collectDisabledKeys = (entries: FrontendDiscoveredSync[]): string[] => {
        const keys = new Set<string>(
            (config?.securityPolicy.disabledSyncUrls || [])
                .map((u) => getSyncEndpointKey({ writeUrl: u }))
                .filter(Boolean)
        );
        for (const item of entries) {
            const key = getSyncEndpointKey(item.descriptor);
            if (!key) continue;
            if (item.isPaused) {
                keys.add(key);
            } else {
                keys.delete(key);
            }
        }
        return Array.from(keys);
    };

    const handleMoveSync = async (index: number, direction: -1 | 1) => {
        const targetIndex = index + direction;
        if (index < 0 || targetIndex < 0 || index >= unifiedSyncs.length || targetIndex >= unifiedSyncs.length) {
            return;
        }
        const reordered = [...unifiedSyncs];
        const [moved] = reordered.splice(index, 1);
        reordered.splice(targetIndex, 0, moved);
        const priorityUrls = reordered
            .map((item) => getSyncEndpointKey(item.descriptor))
            .filter(Boolean);
        try {
            await persistSyncOrderAndPauses(reordered, priorityUrls, collectDisabledKeys(reordered));
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const handleToggleSyncPause = async (entry: FrontendDiscoveredSync) => {
        try {
            const targetKey = getSyncEndpointKey(entry.descriptor);
            const nextPaused = !entry.isPaused;
            const currentDisabled = new Set(collectDisabledKeys(unifiedSyncs));
            if (nextPaused) {
                if (targetKey) currentDisabled.add(targetKey);
            } else if (targetKey) {
                currentDisabled.delete(targetKey);
            }
            const nextEntries = unifiedSyncs.map((item) =>
                getSyncEndpointKey(item.descriptor) === targetKey
                    ? { ...item, isPaused: nextPaused }
                    : item
            );
            const currentPriority = hasCustomPriority
                ? unifiedSyncs.map((item) => getSyncEndpointKey(item.descriptor)).filter(Boolean)
                : undefined;
            await persistSyncOrderAndPauses(nextEntries, currentPriority, Array.from(currentDisabled));
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const handleResetSyncPriority = async () => {
        try {
            await persistSyncOrderAndPauses(unifiedSyncs, [], collectDisabledKeys(unifiedSyncs));
        } catch (err) {
            setFeedback({ type: 'error', message: translateError(err, t) });
        }
    };

    const handleProbeContactSyncs = () =>
        runAction(setIsProbingContacts, async () => {
            setProbeResult(null);
            await marketService.syncMarketChannels?.({
                forceUpload: false,
                background: false,
            }).catch(() => null);
            await marketService.probeContactSyncs(true);
            const list = await marketService.discoverAvailableSyncs().catch(() => []);
            const nextList = Array.isArray(list) ? list : [];
            setDiscoveredDrops(nextList);
            notifySyncStatusUpdated();
            const hasUnreachable = nextList.some((item) => {
                const st = (item.status || item.descriptor?.status || '').toLowerCase();
                return (
                    !item.isPaused &&
                    st !== 'revoked' &&
                    st !== 'pending_auth' &&
                    (st === 'unreachable' || (item.descriptor?.failCount ?? 0) > 0)
                );
            });
            setFeedback(
                hasUnreachable
                    ? {
                          type: 'error',
                          message: t('statusChip.syncFailing'),
                      }
                    : {
                          type: 'success',
                          message: t('settings.syncProbeSuccess', 'Sync-Dienste erfolgreich geprüft.'),
                      },
            );
        });

    const handleToggleDiscoveredDrop = async (discovered: FrontendDiscoveredSync) => {
        await handleToggleSyncPause(discovered);
    };

    const handleCopyRustConfig = (useWizardPolicy: boolean, syncIndex = 0) =>
        runProtected(setIsCopyingRustConfig, async (pwd) => {
            let toml = '';
            if (useWizardPolicy) {
                const draft = await marketService.prepareSyncSetup(
                    { policy: hostPolicy, syncIndex, ...normalizeHostQuotas(hostQuotas) },
                    pwd
                );
                toml = draft?.rustConfigToml || '';
            }
            if (!toml) toml = await marketService.getRustSyncConfig(pwd);
            await copyToClipboard(toml);
            setFeedback({ type: 'success', message: t('settings.syncHostRustConfigCopied') });
        }, protectCommandOptions('get_rust_sync_config'));

    const handleUpdateHostPolicy = () =>
        runProtected(setIsUpdatingPolicy, async (pwd) => {
            const updated = await marketService.updateSyncAdminConfig(
                { cardPolicy: hostPolicy, ...normalizeHostQuotas(hostQuotas) },
                true,
                pwd
            );
            isHostDirtyRef.current = false;
            setAdminStatus(updated);
            setHostQuotas({
                maxMembers: updated.maxMembers,
                maxTotalStorageMb: updated.maxTotalStorageMb,
                maxUserStorageMb: updated.maxUserStorageMb,
            });
            setFeedback({ type: 'success', message: t('settings.syncHostPolicyUpdated') });
        }, protectCommandOptions('update_sync_admin_config'));

    const handleDeleteHost = () =>
        runProtected(setIsDeletingAdmin, async (pwd) => {
            await marketService.deleteSyncAdmin(pwd);
            isHostDirtyRef.current = false;
            setAdminStatus(null);
            notifySyncStatusUpdated();
            setFeedback({ type: 'success', message: t('settings.syncHostDeletedSuccess') });
        }, protectCommandOptions('delete_sync_admin'));

    const handleRevokeServer = (opts: {
        clearRevocation: boolean;
        graceDays?: '30' | '14' | '0';
        reason?: string;
        replacementUrl?: string;
    }) =>
        runProtected(setIsRevokingServer, async (pwd) => {
            const nowSec = Math.floor(Date.now() / 1000);
            const days = parseInt(opts.graceDays || '0', 10) || 0;
            const effectiveAt = opts.clearRevocation ? null : days > 0 ? nowSec + days * 86400 : nowSec;
            const updated = await marketService.revokeOwnSyncServer(
                effectiveAt,
                opts.clearRevocation ? undefined : opts.reason?.trim() || undefined,
                opts.clearRevocation ? undefined : opts.replacementUrl?.trim() || undefined,
                pwd
            );
            if (updated) setAdminStatus(updated);
            notifySyncStatusUpdated();
            setFeedback({
                type: 'success',
                message: opts.clearRevocation
                    ? t('settings.syncHostRevokeCleared', 'Abkündigung für Sync-Dienst wurde aufgehoben.')
                    : t('settings.syncHostRevokeSaved', 'Abkündigung für Sync-Dienst wurde veröffentlicht.'),
            });
        }, protectCommandOptions('revoke_own_sync_server'));

    return {
        isLoading, feedback, setFeedback,
        discoveredDrops, configuredPublicDrops, unifiedSyncs, hasCustomPriority,
        inputUrl, setInputUrl, isProbing, isProbingContacts, probeResult,
        pendingListConnect, setPendingListConnect, handleStarterOrListConnected,
        cooldownSeconds, isCoolingDown,
        channelSettings, updateChannelSetting,
        isDeletingPublicDrop, isDeletingPublicAccount, deletePublicDropError, clearDeletePublicDropError: () => setDeletePublicDropError(null),
        checkingPublicUrl,
        adminStatus, setAdminStatus,
        hostPolicy, setHostPolicy: setHostPolicyDraft, hostQuotas, setHostQuotas: setHostQuotasDraft,
        hostWebspaceUrl, setHostWebspaceUrl,
        isCopyingRustConfig, isUpdatingPolicy, isDeletingAdmin, isRevokingServer,
        handleProbeAndAdd, handleActivateDiscoveredSync, handleTogglePublicDrop, handleRemovePublicSync, handleDeletePublicSyncAccount,
        handleConnectAsMemberFromHost, handleAdoptReplacementUrl,
        handleCheckPublicDropAuth, handleProbeContactSyncs, handleToggleDiscoveredDrop,
        handleMoveSync, handleToggleSyncPause, handleResetSyncPriority,
        handleCopyRustConfig, handleUpdateHostPolicy, handleDeleteHost, handleRevokeServer,
    };
}
