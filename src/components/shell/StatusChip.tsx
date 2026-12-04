// src/components/StatusChip.tsx
import React, { useState, useEffect, useCallback, useRef } from "react";
import { useTranslation } from "react-i18next";
import {
    HardDrive,
    Cloud,
    Shield,
    ShieldAlert,
    ChevronDown,
    X,
    Tag,
    RefreshCw,
    ListChecks,
    ArrowRight,
} from "lucide-react";
import { backupService } from "../../services/backupService";
import { marketService } from "../../services/marketService";
import { postService } from "../../services/postService";
import { integrityService } from "../../services/integrityService";
import { voucherService } from "../../services/voucherService";
import { settingsService } from "../../services/settingsService";
import { useNavigation } from "../../context/NavigationContext";
import { useSession } from "../../context/SessionContext";
import {
    FrontendAutoBackupStatusDto,
    FrontendLifecycleStateDto,
    FrontendSyncOverviewStatus,
} from "../../types";
import { evaluateWalletSyncAlert } from "../../utils/walletSyncAlert";
import { APP_EVENTS, useAppEvent } from "../../utils/appEvents";
import {
    notifySyncStatusUpdated,
    openSetupChecklist,
    SYNC_STATUS_UPDATED_EVENT,
} from "../../utils/syncEvents";
import { formatLastSyncLabel } from "../../utils/appNotices";
import { useRateLimitCooldown } from "../../hooks/useRateLimitCooldown";
import { rateLimitManager } from "../../sync/rateLimitManager";
import { Button } from "../ui/Button";
import { runManualSyncChannelsWithFeedback } from "./manualSyncToast";

export interface StatusChipProps {
    className?: string;
}

export type StatusLevel = "healthy" | "warning" | "critical";

export const StatusChip: React.FC<StatusChipProps> = ({ className = "" }) => {
    const { t } = useTranslation();
    const { navigateToSettingsSection, navigate } = useNavigation();
    const { isAuthenticated } = useSession();

    // 1. Backup state
    const [backupStatus, setBackupStatus] = useState<FrontendAutoBackupStatusDto>({
        status: "notConfigured",
        lastBackupAt: null,
        backupDirty: false,
        syncFolder: null,
        changedBlobs: null,
        syncBackupEnabled: false,
        lastSyncBackupAt: null,
        hasAuthorizedSyncBackupTarget: false,
    });

    // 2. Sync overview state
    const [syncOverview, setSyncOverview] = useState<FrontendSyncOverviewStatus>({
        connectedCount: 0,
        pendingCount: 0,
        friendSyncs: 0,
        publicSyncs: 0,
        hasOwnSync: false,
        lastSyncAt: null,
    });
    const [isManualSyncing, setIsManualSyncing] = useState(false);

    // 3. Voucher conflicts state
    const [conflictsCount, setConflictsCount] = useState<number>(0);

    // 4. Expiring ads state
    const [expiringAdsCount, setExpiringAdsCount] = useState<number>(0);
    const [minExpiringDays, setMinExpiringDays] = useState<number>(0);

    // 5. Lifecycle sync lock / fork state
    const [lifecycleState, setLifecycleState] = useState<FrontendLifecycleStateDto | null>(null);

    // Popover state
    const [isOpen, setIsOpen] = useState(false);
    const popoverRef = useRef<HTMLDivElement>(null);
    const triggerRef = useRef<HTMLButtonElement>(null);
    const hasTriggeredDailySyncRef = useRef(false);
    const { checkAndTriggerCooldown } = useRateLimitCooldown({ trackCountdown: false });

    const maybeTriggerGentleDailySync = useCallback((overview: FrontendSyncOverviewStatus) => {
        if (hasTriggeredDailySyncRef.current || overview.connectedCount <= 0 || !navigator.onLine) {
            return;
        }
        const nowSecs = Math.floor(Date.now() / 1000);
        const isOutdated = overview.lastSyncAt == null || (nowSecs - overview.lastSyncAt >= 86400);
        hasTriggeredDailySyncRef.current = true;
        if (isOutdated && !rateLimitManager.isCoolingDown()) {
            Promise.resolve(marketService.syncMarketChannels())
                .then((res) => {
                    if (res) checkAndTriggerCooldown(res);
                })
                .catch((err) => {
                    checkAndTriggerCooldown(err);
                });
            Promise.resolve(
                postService.syncPostChannels(undefined, undefined, { respectCooldown: true }),
            ).catch((err) => {
                checkAndTriggerCooldown(err);
            });
        }
    }, [checkAndTriggerCooldown]);

    // Fetch backup status
    const refreshBackup = useCallback(async () => {
        if (!isAuthenticated) return;
        try {
            const current = await backupService.getBackupStatus();
            if (current) {
                setBackupStatus(current);
            }
        } catch {
            // Silently retain last known status
        }
    }, [isAuthenticated]);

    // Fetch sync status & daily sync throttle
    const refreshSync = useCallback(async () => {
        if (!isAuthenticated) return;
        try {
            const current = await marketService.getSyncOverviewStatus();
            if (!current) return;
            setSyncOverview(current);

            if (current.connectedCount === 0 && typeof marketService?.probeContactSyncs === "function") {
                Promise.resolve(marketService.probeContactSyncs(false))
                    .then(() => marketService.getSyncOverviewStatus())
                    .then((fresh) => {
                        if (!fresh) return;
                        setSyncOverview(fresh);
                        if (
                            fresh.connectedCount !== current.connectedCount ||
                            fresh.pendingAuthCount !== current.pendingAuthCount ||
                            fresh.failingCount !== current.failingCount
                        ) {
                            notifySyncStatusUpdated(fresh);
                        }
                        maybeTriggerGentleDailySync(fresh);
                    })
                    .catch(() => {});
            }

            // Gentle Daily Sync on App Open (§3.2)
            maybeTriggerGentleDailySync(current);
        } catch {
            // Silently retain last known status
        }
    }, [isAuthenticated, maybeTriggerGentleDailySync]);

    // Fetch voucher conflicts count (unresolved victim conflicts + locally quarantined vouchers)
    const refreshConflicts = useCallback(async () => {
        if (!isAuthenticated || typeof integrityService?.getDoubleSpendConflicts !== "function") {
            setConflictsCount(0);
            return;
        }
        try {
            const [conflicts, summaries] = await Promise.all([
                integrityService.getDoubleSpendConflicts(),
                typeof voucherService?.getSummaries === "function"
                    ? Promise.resolve(voucherService.getSummaries()).catch(() => [])
                    : Promise.resolve([]),
            ]);
            const unresolved = Array.isArray(conflicts)
                ? conflicts.filter(
                      (c) => !c.localOverride && (!c.conflictRole || c.conflictRole === "victim")
                  ).length
                : 0;
            const quarantined = Array.isArray(summaries)
                ? summaries.filter((v) => v.status === "quarantined").length
                : 0;
            setConflictsCount(Math.max(unresolved, quarantined));
        } catch {
            // Retain last known count
        }
    }, [isAuthenticated]);

    // Fetch expiring ads
    const refreshAds = useCallback(async () => {
        if (!isAuthenticated) {
            return;
        }
        try {
            const profile = await marketService.getMyMarketProfile();
            if (!profile?.ads) return;
            const expiring = profile.ads.filter(
                (a) => a.status === "active" && a.daysLeft <= 14
            );
            setExpiringAdsCount(expiring.length);
            setMinExpiringDays(
                expiring.length > 0 ? Math.min(...expiring.map((a) => a.daysLeft)) : 0
            );
        } catch {
            // Silently retain last known status
        }
    }, [isAuthenticated]);

    const refreshLifecycle = useCallback(async () => {
        if (!isAuthenticated || typeof settingsService?.getConfig !== "function") {
            return;
        }
        try {
            const cfg = await settingsService.getConfig();
            setLifecycleState(cfg?.lifecycle ?? null);
        } catch {
            // Silently retain last known lifecycle state
        }
    }, [isAuthenticated]);

    const refreshAll = useCallback(() => {
        if (!isAuthenticated) return;
        void refreshBackup();
        void refreshSync();
        void refreshConflicts();
        void refreshAds();
        void refreshLifecycle();
    }, [isAuthenticated, refreshBackup, refreshSync, refreshConflicts, refreshAds, refreshLifecycle]);

    useEffect(() => {
        if (!isAuthenticated) {
            hasTriggeredDailySyncRef.current = false;
            setLifecycleState(null);
            setBackupStatus({
                status: "notConfigured",
                lastBackupAt: null,
                backupDirty: false,
                syncFolder: null,
                changedBlobs: null,
                syncBackupEnabled: false,
                lastSyncBackupAt: null,
                hasAuthorizedSyncBackupTarget: false,
            });
            setSyncOverview({
                connectedCount: 0,
                pendingCount: 0,
                friendSyncs: 0,
                publicSyncs: 0,
                hasOwnSync: false,
                lastSyncAt: null,
            });
            setConflictsCount(0);
            setExpiringAdsCount(0);
            return;
        }

        refreshAll();

        const refreshInterval = window.setInterval(refreshAll, 30000);

        const onSyncUpdated = (e: Event) => {
            const custom = e as CustomEvent<FrontendSyncOverviewStatus | undefined>;
            if (custom.detail) {
                setSyncOverview(custom.detail);
            } else {
                void refreshSync();
            }
            void refreshLifecycle();
        };

        window.addEventListener(SYNC_STATUS_UPDATED_EVENT, onSyncUpdated);

        return () => {
            window.clearInterval(refreshInterval);
            window.removeEventListener(SYNC_STATUS_UPDATED_EVENT, onSyncUpdated);
        };
    }, [isAuthenticated, refreshAll, refreshLifecycle, refreshSync]);

    useAppEvent(
        APP_EVENTS.BACKUP_UPDATED,
        (detail) => {
            if (detail) {
                setBackupStatus(detail);
            } else {
                void refreshBackup();
            }
        },
        isAuthenticated,
    );

    useAppEvent(
        APP_EVENTS.POST_INBOX_UPDATED,
        () => {
            void refreshBackup();
            void refreshConflicts();
        },
        isAuthenticated,
    );

    useAppEvent(
        APP_EVENTS.SYNC_COMPLETED,
        () => {
            void refreshBackup();
            void refreshSync();
            void refreshAds();
            void refreshLifecycle();
        },
        isAuthenticated,
    );

    useAppEvent(
        APP_EVENTS.CONFLICTS_UPDATED,
        () => {
            void refreshConflicts();
        },
        isAuthenticated,
    );

    useAppEvent(
        APP_EVENTS.MARKET_CARD_UPDATED,
        () => {
            void refreshAds();
        },
        isAuthenticated,
    );

    // Close on outside click or Escape
    useEffect(() => {
        if (!isOpen) return;

        const handleOutsideClick = (e: MouseEvent) => {
            if (
                popoverRef.current &&
                !popoverRef.current.contains(e.target as Node) &&
                triggerRef.current &&
                !triggerRef.current.contains(e.target as Node)
            ) {
                setIsOpen(false);
            }
        };

        const handleEscape = (e: KeyboardEvent) => {
            if (e.key === "Escape") {
                setIsOpen(false);
                triggerRef.current?.focus();
            }
        };

        document.addEventListener("mousedown", handleOutsideClick);
        document.addEventListener("keydown", handleEscape);
        return () => {
            document.removeEventListener("mousedown", handleOutsideClick);
            document.removeEventListener("keydown", handleEscape);
        };
    }, [isOpen]);

    // Row 1: Backup
    const hasAnyBackup = !!backupStatus.lastBackupAt || !!backupStatus.lastSyncBackupAt;

    const backupIsCritical =
        backupStatus.status === "disconnected" ||
        backupStatus.status === "folderDisconnected";

    const backupIsWarning =
        !backupIsCritical &&
        ((!hasAnyBackup && backupStatus.status === "notConfigured") ||
            backupStatus.backupDirty ||
            backupStatus.status === "outdated" ||
            backupStatus.status === "warning" ||
            (backupStatus.changedBlobs != null && backupStatus.changedBlobs > 0) ||
            backupStatus.status === "pending");

    const backupLevel: StatusLevel = backupIsCritical
        ? "critical"
        : backupIsWarning
        ? "warning"
        : "healthy";

    const getBackupSummary = (): string => {
        if (backupStatus.status === "folderDisconnected") {
            return t("statusChip.backupFolderDisconnected", "Backup-Ordner ist nicht erreichbar.");
        }
        if (backupStatus.status === "disconnected") {
            return t("statusChip.backupFailed", "Backup-Erstellung fehlgeschlagen.");
        }
        if (!hasAnyBackup && backupStatus.status === "notConfigured") {
            return t("statusChip.backupNone", "Noch kein Backup vorhanden.");
        }
        if (backupIsWarning) {
            return t("statusChip.backupDue", "Backup fällig oder neue Änderungen vorhanden.");
        }
        return t("statusChip.backupOk", "Profil ist gesichert.");
    };

    // Row 2: Sync-Dienst (unconfigured local mode is neutral info, not a warning)
    const walletSyncAlert = lifecycleState?.walletSyncAlert ?? null;
    const syncAlertSummary = evaluateWalletSyncAlert(lifecycleState, t);
    const syncHasQuotaExceeded = (syncOverview.quotaExceededHosts?.length ?? 0) > 0;
    const syncHasIssue =
        syncAlertSummary.isCriticalLock ||
        (syncOverview.failingCount ?? 0) > 0 ||
        syncHasQuotaExceeded ||
        (syncOverview.connectedCount === 0 && (syncOverview.pendingAuthCount ?? 0) > 0);
    const syncIsOptional = syncOverview.connectedCount === 0 && !syncHasIssue;
    const syncLevel: StatusLevel = syncAlertSummary.isCriticalLock
        ? "critical"
        : syncHasIssue
        ? "warning"
        : "healthy";

    const handlePullSyncNow = async () => {
        if (isManualSyncing || !isAuthenticated) return;
        setIsManualSyncing(true);
        try {
            if (
                (syncOverview.failingCount ?? 0) > 0 &&
                typeof marketService?.probeContactSyncs === "function"
            ) {
                await Promise.resolve(marketService.probeContactSyncs(true)).catch(() => null);
                await refreshSync();
            }
            await runManualSyncChannelsWithFeedback(t);
            await refreshSync();
        } finally {
            setIsManualSyncing(false);
        }
    };

    const getSyncSummary = (): string => {
        if (syncAlertSummary.isCriticalLock && syncAlertSummary.statusChipLabel) {
            return syncAlertSummary.statusChipLabel;
        }
        if (syncHasQuotaExceeded) {
            return t(
                "statusChip.syncQuotaExceeded",
                "Speicherplatz beim Sync-Dienst voll ({{hosts}}).",
                { hosts: (syncOverview.quotaExceededHosts || []).join(", ") },
            );
        }
        if ((syncOverview.failingCount ?? 0) > 0) {
            return t("statusChip.syncFailing", "Mindestens ein Sync-Dienst ist derzeit nicht erreichbar.");
        }
        if (syncOverview.connectedCount === 0) {
            if ((syncOverview.pendingAuthCount ?? 0) > 0) {
                return t("statusChip.syncPendingAuth", "Sync wartet auf Freigabe.");
            }
            return t("statusChip.syncOptionalHint", "Optional: Sync-Dienst für automatischen Abgleich einrichten.");
        }
        if (syncOverview.isStarterOnly) {
            return t(
                "statusChip.syncStarterOnly",
                "Starthilfe-Sync aktiv (vorübergehend) – bald Gemeinschaftsserver nutzen.",
            );
        }
        return t("statusChip.syncOk", "Verbunden mit {{count}} Sync-Dienst(en).", {
            count: syncOverview.connectedCount,
        });
    };

    // Row 3: Voucher protection & conflict check
    const protectionLevel: StatusLevel = conflictsCount > 0 ? "critical" : "healthy";
    const protectionIsOfflineOnly = conflictsCount === 0 && syncOverview.connectedCount === 0;

    const getProtectionSummary = (): string => {
        if (conflictsCount > 0) {
            return t("statusChip.conflictsFound", "{{count}} Gutschein-Konflikt(e) erkannt – bitte prüfen.", {
                count: conflictsCount,
            });
        }
        if (protectionIsOfflineOnly) {
            return t(
                "statusChip.voucherProtectionOffline",
                "Offline-Schutz aktiv (Fälschungsschutz) – ohne Sync-Dienst keine Online-Konfliktprüfung.",
            );
        }
        return t("statusChip.voucherProtectionOk", "Gutscheinschutz aktiv – Fälschungsschutz & Konfliktprüfung bereit.");
    };

    // Overall count & level
    const criticalCount =
        (backupLevel === "critical" ? 1 : 0) +
        (syncLevel === "critical" ? 1 : 0) +
        (protectionLevel === "critical" ? 1 : 0);

    const adsIsWarning = expiringAdsCount > 0;

    const warningCount =
        (backupLevel === "warning" ? 1 : 0) +
        (syncLevel === "warning" ? 1 : 0) +
        (adsIsWarning ? 1 : 0);

    const overallLevel: StatusLevel =
        criticalCount > 0 ? "critical" : warningCount > 0 ? "warning" : "healthy";

    const getPillText = (): string => {
        if (overallLevel === "critical") {
            return t("statusChip.actionRequired", "Handlung nötig");
        }
        if (overallLevel === "warning") {
            return warningCount === 1
                ? t("statusChip.recommendation", "1 Empfehlung")
                : t("statusChip.recommendations", "{{count}} Empfehlungen", { count: warningCount });
        }
        return t("statusChip.allGood", "Alles in Ordnung");
    };

    const pillStyle =
        overallLevel === "critical"
            ? "bg-rose-50 hover:bg-rose-100 text-rose-700 border-rose-200"
            : overallLevel === "warning"
            ? "bg-amber-50 hover:bg-amber-100 text-amber-700 border-amber-200"
            : "bg-emerald-50 hover:bg-emerald-100 text-emerald-700 border-emerald-200";

    const dotStyle =
        overallLevel === "critical"
            ? "bg-rose-500"
            : overallLevel === "warning"
            ? "bg-amber-500"
            : "bg-emerald-500";

    const getRowDot = (level: StatusLevel, neutral = false) => {
        if (neutral) return "bg-slate-400";
        if (level === "critical") return "bg-rose-500";
        if (level === "warning") return "bg-amber-500";
        return "bg-emerald-500";
    };

    return (
        <div className={`relative inline-block ${className}`}>
            <button
                ref={triggerRef}
                type="button"
                onClick={() => setIsOpen((prev) => !prev)}
                aria-haspopup="dialog"
                aria-expanded={isOpen}
                aria-label={`${t("statusChip.ariaLabel", "Systemstatus anzeigen")}: ${getPillText()}`}
                className={`flex items-center gap-2 px-3 py-1.5 rounded-full border text-xs font-semibold transition-all duration-150 cursor-pointer shadow-xs focus:outline-none focus:ring-2 focus:ring-theme-accent ${pillStyle}`}
                data-testid="status-chip-button"
            >
                <span className={`w-2 h-2 rounded-full shrink-0 ${dotStyle}`} />
                <span className="hidden sm:inline">{getPillText()}</span>
                <ChevronDown
                    size={14}
                    className={`transition-transform duration-200 opacity-60 ${isOpen ? "rotate-180" : ""}`}
                />
            </button>

            {isOpen && (
                <div
                    ref={popoverRef}
                    role="dialog"
                    aria-label={t("statusChip.dialogTitle", "Systemstatus")}
                    className="fixed inset-x-3 top-16 w-auto sm:inset-auto sm:right-0 sm:top-auto sm:absolute sm:mt-2 sm:w-96 p-4 rounded-2xl bg-white border border-theme-subtle shadow-2xl z-50 animate-in fade-in zoom-in-95 duration-150 text-theme-secondary"
                    data-testid="status-chip-popover"
                >
                    <div className="flex items-center justify-between pb-3 border-b border-theme-subtle/50 mb-3">
                        <div className="flex items-center gap-2">
                            <span className={`w-2.5 h-2.5 rounded-full shrink-0 ${dotStyle}`} />
                            <h3 className="text-sm font-bold text-theme-primary">
                                {t("statusChip.dialogTitle", "Systemstatus")}
                            </h3>
                        </div>
                        <button
                            type="button"
                            onClick={() => setIsOpen(false)}
                            className="p-1 rounded-lg text-theme-light hover:text-theme-secondary hover:bg-bg-app transition-colors"
                            aria-label={t("common.close", "Schließen")}
                        >
                            <X size={16} />
                        </button>
                    </div>

                    <div className="space-y-3">
                        {/* Row 1: Backup */}
                        <div
                            className="p-3 rounded-xl bg-bg-app/40 border border-theme-subtle/30 flex items-start justify-between gap-3"
                            data-testid="status-chip-row-backup"
                        >
                            <div className="flex items-start gap-2.5 min-w-0">
                                <div className="p-1.5 rounded-lg bg-theme-subtle/30 text-theme-primary shrink-0 mt-0.5">
                                    <HardDrive size={16} />
                                </div>
                                <div className="min-w-0">
                                    <div className="flex items-center gap-1.5">
                                        <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${getRowDot(backupLevel)}`} />
                                        <p className="text-xs font-bold text-theme-primary">
                                            {t("statusChip.backupTitle", "Backup")}
                                        </p>
                                    </div>
                                    <p className="text-xs text-theme-light mt-0.5 leading-tight">
                                        {getBackupSummary()}
                                    </p>
                                </div>
                            </div>
                            <Button
                                size="xs"
                                variant={backupLevel === "critical" ? "primary" : "outline"}
                                onClick={() => {
                                    setIsOpen(false);
                                    navigateToSettingsSection("backup");
                                }}
                                className="shrink-0"
                            >
                                {backupStatus.status === "notConfigured" && !hasAnyBackup
                                    ? t("statusChip.setup", "Einrichten")
                                    : t("statusChip.open", "Öffnen")}
                            </Button>
                        </div>

                        {/* Row 2: Sync-Dienst */}
                        <div
                            className="p-3 rounded-xl bg-bg-app/40 border border-theme-subtle/30 flex items-start justify-between gap-3"
                            data-testid="status-chip-row-sync"
                        >
                            <div className="flex items-start gap-2.5 min-w-0">
                                <div className="p-1.5 rounded-lg bg-theme-subtle/30 text-theme-primary shrink-0 mt-0.5">
                                    <Cloud size={16} />
                                </div>
                                <div className="min-w-0">
                                    <div className="flex items-center gap-1.5">
                                        <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${getRowDot(syncLevel, syncIsOptional)}`} />
                                        <p className="text-xs font-bold text-theme-primary">
                                            {t("statusChip.syncTitle", "Sync-Dienst")}
                                        </p>
                                    </div>
                                    <p className="text-xs text-theme-light mt-0.5 leading-tight">
                                        {getSyncSummary()}
                                    </p>
                                    {!syncIsOptional && (syncOverview.connectedCount > 0 || syncOverview.lastSyncAt != null) && (
                                        <p className="text-[11px] text-theme-light/80 mt-0.5">
                                            {t("common.lastUpdatedPrefix", "Zuletzt aktualisiert:")}{" "}
                                            {formatLastSyncLabel(syncOverview.lastSyncAt, t)}
                                        </p>
                                    )}
                                </div>
                            </div>
                            <div className="flex flex-col items-end gap-1.5 shrink-0">
                                {(syncOverview.connectedCount > 0 || (syncOverview.failingCount ?? 0) > 0) && (
                                    <Button
                                        size="xs"
                                        variant="outline"
                                        onClick={() => void handlePullSyncNow()}
                                        disabled={isManualSyncing}
                                        data-testid="status-chip-sync-now-btn"
                                    >
                                        <RefreshCw size={11} className={isManualSyncing ? "animate-spin mr-1" : "mr-1"} />
                                        {t("statusChip.pullNowBtn", "Jetzt abrufen")}
                                    </Button>
                                )}
                                <Button
                                    size="xs"
                                    variant={syncAlertSummary.isCriticalLock ? "primary" : "outline"}
                                    onClick={() => {
                                        setIsOpen(false);
                                        navigateToSettingsSection(
                                            syncAlertSummary.isForkDetected && walletSyncAlert
                                                ? "backup"
                                                : "sync",
                                        );
                                    }}
                                >
                                    {syncAlertSummary.isForkDetected
                                        ? t("dashboard.syncAlertOpenBackup", "Sicherung öffnen")
                                        : syncOverview.connectedCount === 0 &&
                                            (syncOverview.failingCount ?? 0) === 0 &&
                                            (syncOverview.pendingAuthCount ?? 0) === 0
                                        ? t("statusChip.setup", "Einrichten")
                                        : t("statusChip.open", "Öffnen")}
                                </Button>
                            </div>
                        </div>

                        {/* Row 3: Voucher Protection & Conflicts */}
                        <div
                            className="p-3 rounded-xl bg-bg-app/40 border border-theme-subtle/30 flex items-start justify-between gap-3"
                            data-testid="status-chip-row-protection"
                        >
                            <div className="flex items-start gap-2.5 min-w-0">
                                <div className="p-1.5 rounded-lg bg-theme-subtle/30 text-theme-primary shrink-0 mt-0.5">
                                    {protectionLevel === "critical" ? (
                                        <ShieldAlert size={16} className="text-rose-500" />
                                    ) : (
                                        <Shield size={16} />
                                    )}
                                </div>
                                <div className="min-w-0">
                                    <div className="flex items-center gap-1.5">
                                        <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${getRowDot(protectionLevel, protectionIsOfflineOnly)}`} />
                                        <p className="text-xs font-bold text-theme-primary">
                                            {t("statusChip.voucherProtectionTitle", "Gutscheinschutz")}
                                        </p>
                                    </div>
                                    <p className="text-xs text-theme-light mt-0.5 leading-tight">
                                        {getProtectionSummary()}
                                    </p>
                                </div>
                            </div>
                            <Button
                                size="xs"
                                variant={protectionLevel === "critical" ? "primary" : "outline"}
                                onClick={() => {
                                    setIsOpen(false);
                                    navigate(
                                        protectionLevel === "critical"
                                            ? { view: "conflict_list" }
                                            : { view: "wallet" }
                                    );
                                }}
                                className="shrink-0"
                            >
                                {protectionLevel === "critical"
                                    ? t("statusChip.checkConflictsBtn", "Konflikte prüfen")
                                    : t("statusChip.myVouchersBtn", "Meine Gutscheine")}
                            </Button>
                        </div>

                        {/* Row 4: Ablaufende Inserate */}
                        {expiringAdsCount > 0 && (
                            <div
                                className="p-3 rounded-xl bg-amber-50/50 border border-amber-200/60 flex items-start justify-between gap-3"
                                data-testid="status-chip-row-ads"
                            >
                                <div className="flex items-start gap-2.5 min-w-0">
                                    <div className="p-1.5 rounded-lg bg-amber-100 text-amber-700 shrink-0 mt-0.5">
                                        <Tag size={16} />
                                    </div>
                                    <div className="min-w-0">
                                        <div className="flex items-center gap-1.5">
                                            <span className="w-1.5 h-1.5 rounded-full shrink-0 bg-amber-500" />
                                            <p className="text-xs font-bold text-theme-primary">
                                                {t("statusChip.adsTitle", "Inserate")}
                                            </p>
                                        </div>
                                        <p className="text-xs text-theme-light mt-0.5 leading-tight">
                                            {expiringAdsCount === 1
                                                ? t("statusChip.oneAdExpiring", { days: minExpiringDays })
                                                : t("statusChip.adsExpiring", { count: expiringAdsCount, days: minExpiringDays })}
                                        </p>
                                    </div>
                                </div>
                                <Button
                                    size="xs"
                                    variant="outline"
                                    onClick={() => {
                                        setIsOpen(false);
                                        navigate({ view: 'marketplace', initialTab: 'mine' });
                                    }}
                                    className="shrink-0"
                                >
                                    {t("statusChip.open", "Öffnen")}
                                </Button>
                            </div>
                        )}
                    </div>

                    <div className="mt-3 pt-2.5 border-t border-theme-subtle/50">
                        <button
                            type="button"
                            onClick={() => {
                                setIsOpen(false);
                                openSetupChecklist();
                            }}
                            data-testid="status-chip-checklist-btn"
                            className="w-full flex items-center justify-between gap-2 px-2.5 py-2 rounded-xl text-xs font-semibold text-theme-secondary hover:text-theme-primary hover:bg-bg-app/70 transition-colors cursor-pointer"
                        >
                            <span className="flex items-center gap-2">
                                <ListChecks size={14} className="text-theme-primary shrink-0" />
                                <span>
                                    {t("statusChip.openSetupChecklistBtn", "Einrichtungs-Checkliste öffnen")}
                                </span>
                            </span>
                            <ArrowRight size={14} className="text-theme-light shrink-0" />
                        </button>
                    </div>
                </div>
            )}
        </div>
    );
};

export default StatusChip;
