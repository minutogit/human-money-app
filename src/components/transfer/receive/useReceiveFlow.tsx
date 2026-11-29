// src/components/transfer/receive/useReceiveFlow.ts
import React, { useState, useEffect, useCallback, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { settingsService } from '../../../services/settingsService';
import { voucherService } from '../../../services/voucherService';
import { standardsService } from '../../../services/standardsService';
import { profileService } from '../../../services/profileService';
import { postService } from '../../../services/postService';
import { backupService } from '../../../services/backupService';
import { useSession } from '../../../context/SessionContext';
import { useOptionalNavigation } from '../../../context/NavigationContext';
import { openFileAsBytes, saveBytesToFile } from '../../../utils/fileIo';
import {
    classifyHumocoFile,
    extractHumocoDeepLink,
    getReceiveFileDialogFilters,
    isReceiveImportKind,
    ReceiveImportKind,
} from '../../../utils/humocoFileClassifier';
import { parseContactCard } from '../../../utils/humocoUri';
import { logger } from '../../../utils/log';
import { translateError, stringifyError } from '../../../utils/errorHelper';
import {
    buildStandardDefinitionsToml,
    classifyToleranceError,
    executeReceiveImport,
} from './receiveImportService';
import { useReceiveWotImport } from './useReceiveWotImport';
import { useReceiveModals } from './useReceiveModals';
import {
    VoucherStandardInfo,
    AppConfigDto,
    PendingReceiveCommit,
    ReceiveSuccessPayload,
    VoucherDetails,
    PublicProfile,
} from '../../../types';

export type {
    PendingPasswordImportState,
    ResultModalState,
} from './useReceiveModals';

export interface UseReceiveFlowOptions {
    onBack: () => void;
    onReceiveSuccess: (
        payload: ReceiveSuccessPayload | VoucherDetails,
        pendingCommit?: PendingReceiveCommit,
    ) => void;
    droppedFile?: { name: string; bytes: number[]; launchItem?: string };
    onFinishLaunchItem?: (launchItem: string) => void;
}

export function useReceiveFlow({ onBack, onReceiveSuccess, droppedFile, onFinishLaunchItem }: UseReceiveFlowOptions) {
    const { t } = useTranslation();
    const { protectAction } = useSession();
    const nav = useOptionalNavigation();
    const navigate = nav?.navigate;

    const [ownUserId, setOwnUserId] = useState('');
    const [ownProfile, setOwnProfile] = useState<PublicProfile | null>(null);
    const [bundleName, setBundleName] = useState<string | null>(null);
    const [voucherStandards, setVoucherStandards] = useState<VoucherStandardInfo[]>([]);
    const [feedbackMsg, setFeedbackMsg] = useState('');
    const [isProcessing, setIsProcessing] = useState(false);
    const [isDragOver, setIsDragOver] = useState(false);
    const [config, setConfig] = useState<AppConfigDto | null>(null);
    const [isCheckingPost, setIsCheckingPost] = useState(false);
    const [postCheckStatus, setPostCheckStatus] = useState<{ variant: 'info' | 'success' | 'error'; message: string } | null>(null);
    const processedDroppedFileRef = useRef<{ name: string; bytes: number[]; launchItem?: string } | null>(null);
    const activeLaunchItemRef = useRef<string | null>(null);
    const execInFlightRef = useRef(false);

    const modalsRef = useRef<ReturnType<typeof useReceiveModals> | null>(null);
    const wotRef = useRef<ReturnType<typeof useReceiveWotImport> | null>(null);

    const finishPendingLaunchItem = useCallback(() => {
        const item = activeLaunchItemRef.current;
        if (item) {
            activeLaunchItemRef.current = null;
            onFinishLaunchItem?.(item);
        }
    }, [onFinishLaunchItem]);

    const clearSelection = useCallback(() => {
        setBundleName(null);
        modalsRef.current?.clearModalSelections();
        finishPendingLaunchItem();
    }, [finishPendingLaunchItem]);

    const resetAllSelections = useCallback(() => {
        clearSelection();
        wotRef.current?.handleCloseWotModal();
    }, [clearSelection]);

    const ensureStandardsToml = useCallback(async (): Promise<Record<string, string>> => {
        let currentStandards = voucherStandards;
        if (currentStandards.length === 0) {
            try {
                currentStandards = await standardsService.getStandards();
                setVoucherStandards(currentStandards);
            } catch {
                // Ignore standards fetch fallback error
            }
        }
        return buildStandardDefinitionsToml(currentStandards);
    }, [voucherStandards]);

    const executeReceiveDirectly = useCallback(
        async (
            fileData: number[],
            type: ReceiveImportKind,
            name: string,
            password?: string,
        ) => {
            if (execInFlightRef.current) return;
            execInFlightRef.current = true;
            setIsProcessing(true);
            setFeedbackMsg('');
            try {
                const outcome = await executeReceiveImport({
                    fileData,
                    type,
                    password,
                    ensureStandardsToml,
                    protectAction,
                });

                if (outcome.kind === 'success') {
                    if (outcome.pendingCommit) {
                        // ReceiveSuccessView owns finishing the launchItem once committed/dismissed
                        activeLaunchItemRef.current = null;
                    } else {
                        finishPendingLaunchItem();
                    }
                    onReceiveSuccess(outcome.payload, outcome.pendingCommit);
                } else if (outcome.kind === 'signatureAttached') {
                    modalsRef.current?.setResultModal({
                        isOpen: true,
                        title: t('voucher.signatureAttachedTitle'),
                        content: (
                            <p className="text-sm font-medium text-theme-secondary">
                                {t('voucher.signatureAttachedDesc')}
                            </p>
                        ),
                        confirmText: t('transfer.importFile.viewDetails'),
                        voucherId: outcome.voucherId,
                    });
                } else if (outcome.kind === 'wotImported') {
                    finishPendingLaunchItem();
                    wotRef.current?.openWotImportResult(outcome.result);
                } else if (outcome.kind === 'proofImported') {
                    modalsRef.current?.setResultModal({
                        isOpen: true,
                        title: t('conflict.proofImportedTitle'),
                        content: (
                            <p className="text-sm font-medium text-theme-secondary">
                                {t('conflict.proofImportedDesc')}
                            </p>
                        ),
                        confirmText: t('conflict.viewProofBtn'),
                        proofId: outcome.proofId,
                    });
                } else if (outcome.kind === 'cardImported') {
                    finishPendingLaunchItem();
                    if (outcome.status === 'accepted' && outcome.did && navigate) {
                        navigate({ view: 'marketplace', selectedDid: outcome.did });
                    } else {
                        const statusMsgMap: Record<string, string> = {
                            ignored_stale: t('marketplace.importIgnoredDesc'),
                            rejected_expired: t('marketplace.importExpiredDesc'),
                            rejected_hops: t('marketplace.importHopsDesc'),
                            rejected_offender: t('marketplace.importOffenderDesc'),
                        };
                        setFeedbackMsg(statusMsgMap[outcome.status] ?? outcome.status);
                    }
                } else if (outcome.kind === 'recoveryImported') {
                    finishPendingLaunchItem();
                    const rec = outcome.result;
                    if (rec.kind === 'guardian_assign') {
                        const ackBytes = rec.ackPackageBytes;
                        const ackName = rec.suggestedAckFilename || 'recovery_ack.hmcrec';
                        const saveAck = async () => {
                            if (!ackBytes || ackBytes.length === 0) return;
                            try {
                                const saved = await saveBytesToFile(ackBytes, {
                                    defaultFilename: ackName,
                                    filters: [
                                        {
                                            name: t('transfer.importFile.recoveryFilter', {
                                                defaultValue: 'Wiederherstellungs-Paket (.hmcrec)',
                                            }),
                                            extensions: ['hmcrec'],
                                        },
                                    ],
                                    uiPreferences: config?.uiPreferences,
                                    protectAction,
                                });
                                if (saved) {
                                    setFeedbackMsg(
                                        t('backup.recoveryAckExportedFeedback', {
                                            filename: ackName,
                                        }),
                                    );
                                }
                            } catch (saveErr) {
                                setFeedbackMsg(translateError(saveErr, t));
                            }
                        };
                        modalsRef.current?.setResultModal({
                            isOpen: true,
                            title: t('backup.recoveryShareImportedTitle'),
                            content: (
                                <div className="space-y-2 text-sm font-medium text-theme-secondary">
                                    <p>
                                        {t('backup.recoveryShareImportedDesc', {
                                            name: rec.ownerName || rec.ownerDid || '',
                                        })}
                                    </p>
                                    {ackBytes && ackBytes.length > 0 && (
                                        <p className="text-xs text-theme-light">
                                            {t('backup.recoveryShareImportedAckHint')}
                                        </p>
                                    )}
                                </div>
                            ),
                            confirmText:
                                ackBytes && ackBytes.length > 0
                                    ? t('backup.saveAckPackageButton')
                                    : t('common.ok'),
                            onConfirmAction: ackBytes && ackBytes.length > 0 ? saveAck : undefined,
                        });
                    } else {
                        modalsRef.current?.setResultModal({
                            isOpen: true,
                            title: t('backup.recoveryAckImportedTitle'),
                            content: (
                                <p className="text-sm font-medium text-theme-secondary">
                                    {t('backup.recoveryAckImportedDesc', {
                                        confirmed: rec.confirmedCount ?? 0,
                                        threshold: rec.requiredThreshold ?? 0,
                                    })}
                                </p>
                            ),
                            confirmText: t('common.ok'),
                        });
                    }
                }
            } catch (e) {
                const errorStr = stringifyError(e);
                const supportsBundlePassword =
                    type === 'transfer' || type === 'ask' || type === 'sig' || type === 'wot';
                const isPasswordRequired =
                    supportsBundlePassword &&
                    (errorStr.includes('Password required') ||
                        errorStr.toLowerCase().includes('decrypt') ||
                        errorStr.includes('SymmetricEncryption') ||
                        errorStr.includes('MacError'));
                if (isPasswordRequired) {
                    modalsRef.current?.setPendingPasswordImport({ fileData, type, name });
                    modalsRef.current?.setShowConfirm(true);
                    return;
                }

                const toleranceZone = classifyToleranceError(e);
                if (toleranceZone) {
                    const standardDefinitionsToml = await ensureStandardsToml();
                    modalsRef.current?.setToleranceModal({
                        type: toleranceZone,
                        message: translateError(e, t),
                        pendingCommit: {
                            bundleData: fileData,
                            standardDefinitionsToml,
                            bundlePassword: password || undefined,
                            forceAcceptToleranceBundle: true,
                        },
                    });
                    return;
                }

                if (errorStr.includes('already attached')) {
                    const match = errorStr.match(/\[LOCAL_ID:([\w-]+)]/);
                    if (match) {
                        modalsRef.current?.setResultModal({
                            isOpen: true,
                            title: t('transfer.importFile.duplicateSignature'),
                            content: (
                                <p className="text-sm font-medium text-theme-secondary">
                                    {t('transfer.importFile.duplicateSignatureDesc')}
                                </p>
                            ),
                            confirmText: t('transfer.importFile.goToAsset'),
                            voucherId: match[1],
                        });
                        return;
                    }
                }

                setFeedbackMsg(translateError(e, t));
                clearSelection();
            } finally {
                execInFlightRef.current = false;
                setIsProcessing(false);
            }
        },
        [
            clearSelection,
            config?.uiPreferences,
            ensureStandardsToml,
            finishPendingLaunchItem,
            navigate,
            onReceiveSuccess,
            protectAction,
            t,
        ],
    );

    const modals = useReceiveModals({
        onBack,
        onReceiveSuccess,
        onFinishPendingLaunchItem: finishPendingLaunchItem,
        navigate,
        protectAction,
        setFeedbackMsg,
        setIsProcessing,
        resetAllSelections,
        executeReceiveDirectly,
    });
    modalsRef.current = modals;

    const wot = useReceiveWotImport({
        protectAction,
        clearSelection,
        setResultModal: modals.setResultModal,
    });
    wotRef.current = wot;

    useEffect(() => {
        void settingsService.prewarmL2Checkout?.().catch(() => undefined);
    }, []);

    useEffect(() => {
        let active = true;
        async function fetchData() {
            try {
                logger.info('ReceiveView opened, fetching initial data.');
                const [standards, currentConfig, userId, profile] = await Promise.all([
                    standardsService.getStandards(),
                    settingsService.getConfig().catch((e) => {
                        logger.warn(`Failed to fetch app config: ${translateError(e, t)}`);
                        return null;
                    }),
                    voucherService.getUserId().catch(() => ''),
                    profileService.getProfile().catch(() => null),
                ]);
                if (!active) return;
                setVoucherStandards(standards);
                setConfig(currentConfig);
                setOwnUserId(userId);
                setOwnProfile(profile);
            } catch (e) {
                if (!active) return;
                const msg = `Failed to fetch initial data: ${translateError(e, t)}`;
                logger.error(msg);
                setFeedbackMsg(msg);
            }
        }
        fetchData();
        return () => {
            active = false;
        };
    }, [t]);

    const processStandardFile = useCallback(async (fileData: number[]) => {
        setIsProcessing(true);
        try {
            const def = await standardsService.inspectStandardFile(fileData, null);
            modalsRef.current?.setImportStandardModalData({ containerBytes: fileData, definition: def });
        } catch {
            modalsRef.current?.setImportStandardModalData({ containerBytes: fileData });
        } finally {
            setIsProcessing(false);
        }
    }, []);

    const processIncomingFile = useCallback(
        async (fileName: string, bytes: number[]) => {
            setBundleName(fileName);
            const classification = classifyHumocoFile({ fileName, bytes });
            if (classification.kind === 'deeplink' && classification.deepLink) {
                clearSelection();
                window.dispatchEvent(new CustomEvent('humoco:deeplink', { detail: classification.deepLink }));
                return true;
            }
            if (classification.kind === 'backup') {
                clearSelection();
                const stagedPath = await backupService.stageDroppedBackupBytes(bytes);
                navigate?.({
                    view: 'restore_backup',
                    initialMethod: 'file_or_folder',
                    initialBackupPath: stagedPath,
                });
                return true;
            }
            if (classification.kind === 'standard') {
                await processStandardFile(bytes);
                return true;
            }
            if (isReceiveImportKind(classification.kind)) {
                await executeReceiveDirectly(bytes, classification.kind, fileName);
                return true;
            }
            return false;
        },
        [clearSelection, executeReceiveDirectly, navigate, processStandardFile],
    );

    useEffect(() => {
        if (droppedFile && processedDroppedFileRef.current !== droppedFile) {
            processedDroppedFileRef.current = droppedFile;
            activeLaunchItemRef.current = droppedFile.launchItem ?? null;
            void processIncomingFile(droppedFile.name, droppedFile.bytes).then((handled) => {
                if (!handled) {
                    finishPendingLaunchItem();
                }
            });
        }
    }, [droppedFile, finishPendingLaunchItem, processIncomingFile]);

    useEffect(() => {
        const preventGlobalDefaults = (e: Event) => e.preventDefault();
        document.addEventListener('dragenter', preventGlobalDefaults, true);
        document.addEventListener('dragover', preventGlobalDefaults, true);
        document.addEventListener('dragleave', preventGlobalDefaults, true);
        document.addEventListener('drop', preventGlobalDefaults, true);
        return () => {
            document.removeEventListener('dragenter', preventGlobalDefaults, true);
            document.removeEventListener('dragover', preventGlobalDefaults, true);
            document.removeEventListener('dragleave', preventGlobalDefaults, true);
            document.removeEventListener('drop', preventGlobalDefaults, true);
        };
    }, []);

    const handleFileSelect = async () => {
        setFeedbackMsg('');
        try {
            const opened = await openFileAsBytes({
                uiPreferences: config?.uiPreferences,
                protectAction,
                filters: getReceiveFileDialogFilters(t),
            });
            if (!opened) return;
            logger.debug("File selected via dialog.");
            if (config) settingsService.getConfig().then(setConfig).catch(() => {});
            const fileName = opened.path.split(/[/\\]/).pop() || '';
            const handled = await processIncomingFile(fileName, opened.bytes);
            if (!handled) {
                clearSelection();
                setFeedbackMsg(t('transfer.importFile.invalidFileType'));
            }
        } catch (e) {
            setFeedbackMsg(translateError(e, t));
        }
    };

    const handleDrop = async (e: React.DragEvent<HTMLDivElement>) => {
        e.preventDefault();
        e.stopPropagation();
        setIsDragOver(false);
        const files = e.dataTransfer.files;
        if (files.length === 0) return;
        const file = files[0];
        try {
            const buf = await file.arrayBuffer();
            const handled = await processIncomingFile(file.name, Array.from(new Uint8Array(buf)));
            if (!handled) {
                clearSelection();
                setFeedbackMsg(t('transfer.importFile.invalidFileType'));
            }
        } catch (error) {
            setFeedbackMsg(translateError(error, t));
        }
    };

    const handleCheckPostNow = async () => {
        if (isCheckingPost) return;
        setIsCheckingPost(true);
        setPostCheckStatus(null);
        setFeedbackMsg('');
        try {
            const res = await postService.syncPostChannels();
            const incomingCount =
                (res.importedPayments ?? 0) +
                (res.newSignRequests ?? 0) +
                (res.importedSignatures ?? 0);
            if (incomingCount > 0) {
                setPostCheckStatus({
                    variant: 'success',
                    message: t('transfer.receivePostFound', '{{count}} neue Eingänge im Postfach abgerufen.', {
                        count: incomingCount,
                    }),
                });
            } else if ((res.errors?.length ?? 0) > 0) {
                setPostCheckStatus({
                    variant: 'error',
                    message: res.errors[0],
                });
            } else {
                setPostCheckStatus({
                    variant: 'info',
                    message: t('transfer.receivePostEmpty', 'Postfach geprüft – keine neuen Zahlungen oder Anfragen gefunden.'),
                });
            }
        } catch (err) {
            setPostCheckStatus({
                variant: 'error',
                message: translateError(err, t),
            });
        } finally {
            setIsCheckingPost(false);
        }
    };

    const handlePasteRawInput = async (rawText: string): Promise<boolean> => {
        const trimmed = rawText.trim();
        if (!trimmed) {
            setFeedbackMsg(t('common.pasteEmptyInput', 'Bitte zuerst einen Link, Code oder Inhalt einfügen.'));
            return false;
        }
        setFeedbackMsg('');
        const deepLink = extractHumocoDeepLink(trimmed);
        if (deepLink) {
            window.dispatchEvent(new CustomEvent('humoco:deeplink', { detail: deepLink }));
            return true;
        }
        const bytes = Array.from(new TextEncoder().encode(trimmed));
        const handled = await processIncomingFile('eingefuegt.humoco', bytes);
        if (handled) {
            return true;
        }
        const contact = parseContactCard(trimmed);
        if (contact && navigate) {
            navigate({ view: 'address_book', initialContactPayload: trimmed });
            return true;
        }
        setFeedbackMsg(t('transfer.importFile.invalidFileType'));
        return false;
    };

    return {
        ownUserId,
        ownProfile,
        voucherStandards,
        bundleName,
        feedbackMsg,
        setFeedbackMsg,
        isProcessing,
        isCheckingPost,
        postCheckStatus,
        isDragOver,
        setIsDragOver,
        config,
        handleFileSelect,
        handleDrop,
        handleCheckPostNow,
        handlePasteRawInput,
        clearSelection: resetAllSelections,
        handleBack: () => {
            finishPendingLaunchItem();
            onBack();
        },
        closeImportStandardModal: () => {
            modals.setImportStandardModalData(null);
            finishPendingLaunchItem();
        },
        refreshStandards: () => {
            standardsService.getStandards().then(setVoucherStandards).catch(() => {});
        },
        ...modals,
        ...wot,
    };
}
