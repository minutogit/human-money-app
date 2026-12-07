// src/components/wallet/FirstStepsChecklist.tsx
import React, { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import {
    CheckCircle2,
    Circle,
    X,
    HardDrive,
    ShieldCheck,
    UserSquare2,
    MapPin,
    UserPlus,
    Ticket,
    Cloud,
    KeyRound,
    ArrowRight,
    ListChecks,
} from "lucide-react";
import { Card } from "../ui/Card";
import { Button } from "../ui/Button";
import { useNavigation } from "../../context/NavigationContext";
import { PublicProfile } from "../../types";
import { openOwnProfileEditor, openSetupChecklist } from "../../utils/syncEvents";
import {
    evaluateSetupChecklist,
    SetupChecklistAction,
    SetupChecklistStep,
    SetupChecklistStepId,
} from "../../utils/setupChecklist";

export const SETUP_STEP_ICONS: Record<
    SetupChecklistStepId,
    React.ComponentType<{ size?: number; className?: string }>
> = {
    backup: HardDrive,
    recovery: ShieldCheck,
    profileCard: UserSquare2,
    location: MapPin,
    contact: UserPlus,
    voucher: Ticket,
    sync: Cloud,
    quickPin: KeyRound,
};

export function executeSetupChecklistAction(
    action: SetupChecklistAction,
    navigate: ReturnType<typeof useNavigation>["navigate"],
): void {
    if (action.kind === "open_profile_editor") {
        openOwnProfileEditor();
        return;
    }
    navigate(action.target);
}

export interface SetupChecklistStepRowProps {
    step: SetupChecklistStep;
    onSelect: (step: SetupChecklistStep) => void;
    testIdPrefix?: string;
    showDoneBadge?: boolean;
}

export const SetupChecklistStepRow: React.FC<SetupChecklistStepRowProps> = ({
    step,
    onSelect,
    testIdPrefix = "checklist-step",
    showDoneBadge = false,
}) => {
    const { t } = useTranslation();
    const Icon = SETUP_STEP_ICONS[step.id];

    return (
        <button
            type="button"
            onClick={() => onSelect(step)}
            onKeyDown={(e) => {
                if (!e.repeat && (e.key === "Enter" || e.key === " ")) {
                    e.preventDefault();
                    onSelect(step);
                }
            }}
            data-testid={`${testIdPrefix}-${step.id}`}
            className={`w-full p-3 rounded-xl border transition-all duration-150 flex items-center justify-between gap-3 text-left cursor-pointer group ${
                step.done
                    ? "bg-emerald-50/50 border-emerald-200/60 opacity-85 hover:opacity-100"
                    : "bg-white/80 border-theme-subtle/60 hover:border-theme-primary hover:shadow-xs"
            }`}
        >
            <div className="flex items-start gap-3 min-w-0">
                <div className="shrink-0 mt-0.5">
                    {step.done ? (
                        <CheckCircle2 size={18} className="text-emerald-500" />
                    ) : (
                        <Circle
                            size={18}
                            className="text-theme-placeholder group-hover:text-theme-primary transition-colors"
                        />
                    )}
                </div>
                <div className="min-w-0">
                    <div className="flex items-center gap-1.5 flex-wrap">
                        <Icon size={14} className="text-theme-light shrink-0" />
                        <p
                            className={`text-xs font-bold leading-snug ${
                                step.done
                                    ? "text-emerald-800"
                                    : "text-theme-primary"
                            }`}
                        >
                            {t(step.titleKey)}
                        </p>
                        {showDoneBadge && step.done && (
                            <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-emerald-100 text-emerald-700">
                                {t("dashboard.setupChecklist.doneBadge", "Erledigt")}
                            </span>
                        )}
                    </div>
                    <p className="text-[11px] text-theme-light leading-snug mt-0.5">
                        {t(step.descKey)}
                    </p>
                    {step.hintKey && (
                        <p className="text-[11px] font-medium text-amber-700 leading-snug mt-1">
                            {t(step.hintKey)}
                        </p>
                    )}
                </div>
            </div>
            <div className="shrink-0 text-theme-placeholder group-hover:text-theme-primary transition-colors">
                <ArrowRight size={14} />
            </div>
        </button>
    );
};

export interface FirstStepsChecklistProps {
    hasBackup: boolean;
    hasContact: boolean;
    hasVoucher: boolean;
    hasSync: boolean;
    hasIdentityRecovery?: boolean;
    profile?: PublicProfile | null;
    hasRatedContact?: boolean;
    hasQuickPin?: boolean;
    contactsCount?: number;
    isLoading?: boolean;
    userId?: string;
    profileScope?: string;
    onDismiss?: () => void;
    onOpenFullChecklist?: () => void;
    showZeroSyncQuickStart?: boolean;
    onConnectStarterSync?: () => void;
}

export const FirstStepsChecklist: React.FC<FirstStepsChecklistProps> = ({
    hasBackup,
    hasContact,
    hasVoucher,
    hasSync,
    hasIdentityRecovery,
    profile,
    hasRatedContact,
    hasQuickPin = false,
    contactsCount,
    isLoading = false,
    userId,
    profileScope,
    onDismiss,
    onOpenFullChecklist,
    showZeroSyncQuickStart = false,
    onConnectStarterSync,
}) => {
    const { t } = useTranslation();
    const { navigate } = useNavigation();

    const scope = userId || profileScope;
    const storageKey = scope ? `humoco_first_steps_dismissed_${scope}` : "humoco_first_steps_dismissed";

    const [isDismissed, setIsDismissed] = useState<boolean>(() => {
        try {
            return localStorage.getItem(storageKey) === "true";
        } catch {
            return false;
        }
    });

    useEffect(() => {
        try {
            setIsDismissed(localStorage.getItem(storageKey) === "true");
        } catch {
            setIsDismissed(false);
        }
    }, [storageKey]);

    if (isLoading) {
        return null;
    }

    const resolvedContactsCount = contactsCount ?? (hasContact ? 1 : 0);
    const resolvedHasRatedContact = hasRatedContact ?? hasContact;

    const evaluation = evaluateSetupChecklist({
        profile,
        hasBackup,
        hasIdentityRecovery: Boolean(hasIdentityRecovery),
        hasQuickPin,
        contactsCount: resolvedContactsCount,
        hasRatedContact: resolvedHasRatedContact,
        hasVoucher,
        syncConnectedCount: hasSync ? 1 : 0,
    });

    const handleDismiss = () => {
        setIsDismissed(true);
        try {
            localStorage.setItem(storageKey, "true");
        } catch {
            // ignore best-effort storage
        }
        onDismiss?.();
    };

    if (isDismissed || evaluation.coreDone) {
        return null;
    }

    const progressPercent = Math.round(
        (evaluation.completedCount / Math.max(evaluation.totalCount, 1)) * 100,
    );

    const handleOpenAll = () => {
        if (onOpenFullChecklist) {
            onOpenFullChecklist();
            return;
        }
        openSetupChecklist();
    };

    const visiblePreviewSteps = showZeroSyncQuickStart
        ? [
              ...evaluation.coreSteps.filter((step) => !step.done),
              ...evaluation.extraSteps.filter((step) => !step.done && step.id !== "sync"),
          ].slice(0, 3)
        : evaluation.dashboardPreviewSteps;

    return (
        <div data-testid="first-steps-checklist">
            <Card
                variant="glass"
                className="p-4 sm:p-5 border border-theme-subtle/60 bg-gradient-to-br from-white/90 to-theme-subtle/10 shadow-sm"
            >
                <div className="flex flex-wrap items-center justify-between gap-2 pb-3 border-b border-theme-subtle/40 mb-3">
                    <div className="flex items-center gap-2 min-w-0">
                        <h3 className="text-sm font-bold text-theme-primary">
                            {t("dashboard.firstStepsTitle")}
                        </h3>
                        <span className="text-[11px] font-semibold text-theme-light bg-theme-subtle/30 px-2 py-0.5 rounded-full whitespace-nowrap">
                            {t("dashboard.stepsProgress", {
                                completed: evaluation.completedCount,
                                total: evaluation.totalCount,
                            })}
                        </span>
                    </div>
                    <div className="flex items-center gap-1.5">
                        <button
                            type="button"
                            onClick={handleOpenAll}
                            data-testid="open-full-checklist-button"
                            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs font-semibold text-theme-primary hover:bg-theme-primary/10 transition-colors cursor-pointer"
                        >
                            <ListChecks size={14} />
                            <span>{t("dashboard.setupChecklist.showAllBtn", "Alle anzeigen")}</span>
                        </button>
                        <button
                            type="button"
                            onClick={handleDismiss}
                            aria-label={t("dashboard.dismissChecklist")}
                            title={t("dashboard.dismissChecklist")}
                            className="p-1 rounded-lg text-theme-light hover:text-theme-secondary hover:bg-bg-app transition-colors cursor-pointer"
                            data-testid="dismiss-checklist-button"
                        >
                            <X size={16} />
                        </button>
                    </div>
                </div>

                <div className="w-full h-1.5 rounded-full bg-theme-subtle/30 overflow-hidden mb-3">
                    <div
                        className="h-full rounded-full bg-theme-primary transition-all duration-300"
                        style={{ width: `${progressPercent}%` }}
                    />
                </div>

                {showZeroSyncQuickStart && (
                    <div
                        data-testid="dashboard-zero-sync-card"
                        className="mb-3 p-3.5 sm:p-4 rounded-xl border border-amber-200/80 bg-amber-50/70 space-y-2.5"
                    >
                        <div className="flex items-start gap-2.5 min-w-0">
                            <Cloud size={18} className="text-amber-600 shrink-0 mt-0.5" />
                            <div className="min-w-0 flex-1 space-y-1">
                                <h4 className="text-sm font-bold text-theme-primary">
                                    {t(
                                        "dashboard.zeroSyncCardTitle",
                                        "Schnellstart ohne eigenen Sync-Dienst",
                                    )}
                                </h4>
                                <p className="text-xs text-theme-secondary leading-relaxed">
                                    {t(
                                        "dashboard.zeroSyncCardDesc",
                                        "Du kannst sofort loslegen – auch 100 % offline. Für automatische Übertragungen und verschlüsselte Online-Backups kannst du dich kostenlos mit einem öffentlichen Starthilfe-Sync verbinden.",
                                    )}
                                </p>
                            </div>
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                            <Button
                                type="button"
                                size="sm"
                                variant="primary"
                                onClick={onConnectStarterSync}
                                data-testid="dashboard-connect-starter-btn"
                                className="whitespace-normal text-center"
                            >
                                {t("settings.syncConnectStarterBtn", "Starthilfe-Sync verbinden")}
                            </Button>
                            <Button
                                type="button"
                                size="sm"
                                variant="outline"
                                onClick={() =>
                                    navigate({
                                        view: "settings",
                                        initialSection: "sync",
                                    })
                                }
                                data-testid="dashboard-open-sync-settings-btn"
                                className="whitespace-normal text-center"
                            >
                                {t("dashboard.openSyncSettings", "Sync-Einstellungen")}
                            </Button>
                        </div>
                    </div>
                )}

                <div className="grid grid-cols-1 lg:grid-cols-3 gap-2.5">
                    {visiblePreviewSteps.map((step) => (
                        <SetupChecklistStepRow
                            key={step.id}
                            step={step}
                            onSelect={(s) => executeSetupChecklistAction(s.action, navigate)}
                        />
                    ))}
                </div>
            </Card>
        </div>
    );
};

export default FirstStepsChecklist;
