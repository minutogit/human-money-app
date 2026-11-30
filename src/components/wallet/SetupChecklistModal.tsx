// src/components/wallet/SetupChecklistModal.tsx
import React, { useState, useEffect, useCallback, useRef } from "react";
import { useTranslation } from "react-i18next";
import { CheckCircle2, ListChecks, Sparkles } from "lucide-react";
import { ModalShell } from "../ui/ModalShell";
import { Button } from "../ui/Button";
import { useSession } from "../../context/SessionContext";
import { useNavigation } from "../../context/NavigationContext";
import { APP_EVENTS } from "../../utils/appEvents";
import {
    MY_PROFILE_UPDATED_EVENT,
    OPEN_SETUP_CHECKLIST_EVENT,
    SYNC_STATUS_UPDATED_EVENT,
} from "../../utils/syncEvents";
import {
    evaluateSetupChecklist,
    loadSetupChecklistInput,
    SetupChecklistInput,
    SetupChecklistStep,
} from "../../utils/setupChecklist";
import {
    executeSetupChecklistAction,
    SetupChecklistStepRow,
} from "./FirstStepsChecklist";

const EMPTY_INPUT: SetupChecklistInput = {
    profile: null,
    hasBackup: false,
    hasIdentityRecovery: false,
    hasQuickPin: false,
    contactsCount: 0,
    hasRatedContact: false,
    hasVoucher: false,
    syncConnectedCount: 0,
};

export const SetupChecklistModal: React.FC = () => {
    const { t } = useTranslation();
    const { isAuthenticated, folderName } = useSession();
    const { navigate } = useNavigation();

    const [isOpen, setIsOpen] = useState(false);
    const [isLoading, setIsLoading] = useState(false);
    const [input, setInput] = useState<SetupChecklistInput | null>(null);
    const mountedRef = useRef(true);
    const fetchSeqRef = useRef(0);

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
        };
    }, []);

    const refreshChecklist = useCallback(async () => {
        if (!isAuthenticated) return;
        const seq = ++fetchSeqRef.current;
        setIsLoading(true);
        try {
            const loaded = await loadSetupChecklistInput(folderName);
            if (!mountedRef.current || seq !== fetchSeqRef.current) return;
            setInput(loaded);
        } finally {
            if (mountedRef.current && seq === fetchSeqRef.current) {
                setIsLoading(false);
            }
        }
    }, [isAuthenticated, folderName]);

    useEffect(() => {
        fetchSeqRef.current += 1;
        setInput(null);
    }, [folderName]);

    useEffect(() => {
        const handleOpen = () => {
            if (!isAuthenticated) return;
            setIsOpen(true);
        };
        window.addEventListener(OPEN_SETUP_CHECKLIST_EVENT, handleOpen);
        return () => {
            window.removeEventListener(OPEN_SETUP_CHECKLIST_EVENT, handleOpen);
        };
    }, [isAuthenticated]);

    useEffect(() => {
        if (!isAuthenticated) {
            fetchSeqRef.current += 1;
            setIsOpen(false);
            setInput(null);
            return;
        }
        if (!isOpen) return;

        void refreshChecklist();

        const handleLiveUpdate = () => {
            void refreshChecklist();
        };
        window.addEventListener(MY_PROFILE_UPDATED_EVENT, handleLiveUpdate);
        window.addEventListener(SYNC_STATUS_UPDATED_EVENT, handleLiveUpdate);
        window.addEventListener(APP_EVENTS.POST_INBOX_UPDATED, handleLiveUpdate);
        window.addEventListener(APP_EVENTS.BACKUP_UPDATED, handleLiveUpdate);
        window.addEventListener(APP_EVENTS.CONTACTS_UPDATED, handleLiveUpdate);
        return () => {
            fetchSeqRef.current += 1;
            window.removeEventListener(MY_PROFILE_UPDATED_EVENT, handleLiveUpdate);
            window.removeEventListener(SYNC_STATUS_UPDATED_EVENT, handleLiveUpdate);
            window.removeEventListener(APP_EVENTS.POST_INBOX_UPDATED, handleLiveUpdate);
            window.removeEventListener(APP_EVENTS.BACKUP_UPDATED, handleLiveUpdate);
            window.removeEventListener(APP_EVENTS.CONTACTS_UPDATED, handleLiveUpdate);
        };
    }, [isAuthenticated, isOpen, refreshChecklist]);

    if (!isOpen || !isAuthenticated) {
        return null;
    }

    const evaluation = evaluateSetupChecklist(input ?? EMPTY_INPUT);
    const progressPercent = Math.round(
        (evaluation.completedCount / Math.max(evaluation.totalCount, 1)) * 100,
    );

    const handleSelectStep = (step: SetupChecklistStep) => {
        setIsOpen(false);
        executeSetupChecklistAction(step.action, navigate);
    };

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={() => setIsOpen(false)}
            maxWidth="lg"
            title={
                <div className="flex items-center gap-3">
                    <div className="w-10 h-10 rounded-xl bg-theme-primary/10 text-theme-primary flex items-center justify-center shrink-0">
                        <ListChecks size={20} />
                    </div>
                    <div className="min-w-0">
                        <div className="flex items-center gap-2 flex-wrap">
                            <h2 className="text-base font-bold text-theme-primary">
                                {t("dashboard.setupChecklist.modalTitle", "Einrichtungs-Checkliste")}
                            </h2>
                            <span
                                data-testid="setup-checklist-progress-badge"
                                className="text-[11px] font-semibold text-theme-light bg-theme-subtle/30 px-2 py-0.5 rounded-full"
                            >
                                {t("dashboard.stepsProgress", {
                                    completed: evaluation.completedCount,
                                    total: evaluation.totalCount,
                                })}
                            </span>
                        </div>
                        <p className="text-xs text-theme-light mt-0.5">
                            {t(
                                "dashboard.setupChecklist.modalSubtitle",
                                "Alle wichtigen Punkte auf einen Blick – dein Status aktualisiert sich automatisch.",
                            )}
                        </p>
                    </div>
                </div>
            }
            footer={
                <div className="flex justify-end">
                    <Button
                        type="button"
                        variant="secondary"
                        onClick={() => setIsOpen(false)}
                        data-testid="setup-checklist-close-btn"
                    >
                        {t("common.close", "Schließen")}
                    </Button>
                </div>
            }
        >
            <div className="space-y-5" data-testid="setup-checklist-modal">
                <div className="w-full h-2 rounded-full bg-theme-subtle/30 overflow-hidden">
                    <div
                        className={`h-full rounded-full transition-all duration-300 ${
                            evaluation.allDone ? "bg-emerald-500" : "bg-theme-primary"
                        }`}
                        style={{ width: `${progressPercent}%` }}
                    />
                </div>

                {isLoading && input === null ? (
                    <div
                        className="py-8 text-center text-xs text-theme-light animate-pulse"
                        data-testid="setup-checklist-loading"
                    >
                        {t("common.loading", "Wird geladen...")}
                    </div>
                ) : (
                    <>
                        {evaluation.allDone ? (
                            <div
                                data-testid="setup-checklist-optimal-banner"
                                className="p-3.5 rounded-2xl bg-emerald-50 dark:bg-emerald-950/30 border border-emerald-200 dark:border-emerald-800/60 flex items-start gap-3"
                            >
                                <CheckCircle2
                                    size={18}
                                    className="text-emerald-600 dark:text-emerald-400 shrink-0 mt-0.5"
                                />
                                <div>
                                    <p className="text-xs font-bold text-emerald-900 dark:text-emerald-200">
                                        {t(
                                            "dashboard.setupChecklist.statusAllDoneTitle",
                                            "Alles optimal eingerichtet – du hast an alles gedacht!",
                                        )}
                                    </p>
                                    <p className="text-[11px] text-emerald-800/80 dark:text-emerald-300/80 mt-0.5">
                                        {t(
                                            "dashboard.setupChecklist.statusAllDoneDesc",
                                            "Sicherung, Notfallschutz, Visitenkarte, Standort, Kontakte und Komfort-Extras sind vollständig eingerichtet.",
                                        )}
                                    </p>
                                </div>
                            </div>
                        ) : evaluation.coreDone ? (
                            <div
                                data-testid="setup-checklist-core-done-banner"
                                className="p-3.5 rounded-2xl bg-sky-50 dark:bg-sky-950/30 border border-sky-200 dark:border-sky-800/60 flex items-start gap-3"
                            >
                                <Sparkles
                                    size={18}
                                    className="text-sky-600 dark:text-sky-400 shrink-0 mt-0.5"
                                />
                                <div>
                                    <p className="text-xs font-bold text-sky-950 dark:text-sky-200">
                                        {t(
                                            "dashboard.setupChecklist.statusCoreDoneTitle",
                                            "Alles Wichtige ist eingerichtet",
                                        )}
                                    </p>
                                    <p className="text-[11px] text-sky-900/80 dark:text-sky-300/80 mt-0.5">
                                        {t(
                                            "dashboard.setupChecklist.statusCoreDoneDesc",
                                            "Deine Basis steht vollständig. Optional kannst du unten noch die Komfort-Extras für den Alltag aktivieren.",
                                        )}
                                    </p>
                                </div>
                            </div>
                        ) : null}

                        <div className="space-y-2.5">
                            <h3 className="text-[11px] font-black uppercase tracking-wider text-theme-light">
                                {t(
                                    "dashboard.setupChecklist.coreSectionTitle",
                                    "Wichtig für einen sicheren Start",
                                )}
                            </h3>
                            <div className="space-y-2">
                                {evaluation.coreSteps.map((step) => (
                                    <SetupChecklistStepRow
                                        key={step.id}
                                        step={step}
                                        onSelect={handleSelectStep}
                                        testIdPrefix="modal-checklist-step"
                                        showDoneBadge
                                    />
                                ))}
                            </div>
                        </div>

                        <div className="space-y-2.5 pt-2 border-t border-theme-subtle/40">
                            <h3 className="text-[11px] font-black uppercase tracking-wider text-theme-light">
                                {t(
                                    "dashboard.setupChecklist.extraSectionTitle",
                                    "Empfohlene Komfort-Extras",
                                )}
                            </h3>
                            <div className="space-y-2">
                                {evaluation.extraSteps.map((step) => (
                                    <SetupChecklistStepRow
                                        key={step.id}
                                        step={step}
                                        onSelect={handleSelectStep}
                                        testIdPrefix="modal-checklist-step"
                                        showDoneBadge
                                    />
                                ))}
                            </div>
                        </div>
                    </>
                )}
            </div>
        </ModalShell>
    );
};

export default SetupChecklistModal;
