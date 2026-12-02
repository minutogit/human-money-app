// src/components/wallet/useVoucherDetails.ts
import { useState, useEffect, useCallback, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { voucherService } from '../../services/voucherService';
import { settingsService } from '../../services/settingsService';
import { profileService } from '../../services/profileService';
import { standardsService } from '../../services/standardsService';
import { contactService } from '../../services/contactService';
import { useNavigation } from '../../context/NavigationContext';
import { useSession } from '../../context/SessionContext';
import { parseStandardInfo } from '../../hooks/useParsedStandards';
import { openFileAsBytes } from '../../utils/fileIo';
import { logger } from '../../utils/log';
import { stringifyError, translateError } from '../../utils/errorHelper';
import { APP_EVENTS, emitAppEvent } from '../../utils/appEvents';
import type {
    AppConfigDto,
    VoucherDetails,
    Contact,
    TrustStatus,
    PublicProfile,
    VoucherStandardDefinition,
    VoucherL2StatusDto,
} from '../../types';

export function useVoucherDetails(voucherId: string) {
    const { t, i18n } = useTranslation();
    const { navigate, goBack, appState } = useNavigation();
    const { protectAction } = useSession();

    const [details, setDetails] = useState<VoucherDetails | null>(null);
    const [config, setConfig] = useState<AppConfigDto | null>(null);
    const [isLoading, setIsLoading] = useState(true);
    const [errorMsg, setErrorMsg] = useState('');
    const [showJson, setShowJson] = useState(false);
    const [showExportModal, setShowExportModal] = useState(false);
    const [showContactDialog, setShowContactDialog] = useState(false);
    const [pendingContactDID, setPendingContactDID] = useState<string | null>(null);
    const [existingContact, setExistingContact] = useState<Contact | null>(null);
    const [showRemoveSignatureModal, setShowRemoveSignatureModal] = useState<string | null>(null);
    const [isRemovingSignature, setIsRemovingSignature] = useState(false);
    const [proofId, setProofId] = useState<string | null>(null);
    const [trustStatus, setTrustStatus] = useState<TrustStatus>('clean');
    const [userProfile, setUserProfile] = useState<PublicProfile | null>(null);
    const [parsedStandards, setParsedStandards] = useState<Record<string, VoucherStandardDefinition>>({});
    const [contacts, setContacts] = useState<Contact[]>([]);
    const [ownUserId, setOwnUserId] = useState('');
    const [savedAskFilePath, setSavedAskFilePath] = useState<string | null>(null);
    const [signatureImportFeedback, setSignatureImportFeedback] = useState<{
        type: 'success' | 'error';
        msg: string;
    } | null>(null);
    const [pendingSigImport, setPendingSigImport] = useState<{
        fileBytes: Uint8Array;
    } | null>(null);
    const [sigContainerPassword, setSigContainerPassword] = useState('');
    const [sigPasswordError, setSigPasswordError] = useState('');
    const [isCheckingL2, setIsCheckingL2] = useState(false);
    const [l2Status, setL2Status] = useState<VoucherL2StatusDto | null>(null);
    const [l2Error, setL2Error] = useState<string | null>(null);
    const [claimPanelOpen, setClaimPanelOpen] = useState(false);
    const [claimFeedback, setClaimFeedback] = useState<{
        type: 'success' | 'error';
        msg: string;
    } | null>(null);
    const [isConfirmingUnspent, setIsConfirmingUnspent] = useState(false);
    const [confirmUnspentError, setConfirmUnspentError] = useState<string | null>(null);

    const mountedRef = useRef(true);
    const detailsSeqRef = useRef(0);
    const l2CheckSeqRef = useRef(0);
    const sigAttachSeqRef = useRef(0);

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
        };
    }, []);

    const voucher = details?.voucher;
    const isQuarantined = Boolean(details && details.status === 'quarantined');

    useEffect(() => {
        let active = true;
        if (voucher?.creator.id) {
            voucherService
                .checkReputation(voucher.creator.id)
                .then((res) => {
                    if (active) setTrustStatus(res);
                })
                .catch((e) => logger.error(`Reputation check error: ${stringifyError(e)}`));
        }
        return () => {
            active = false;
        };
    }, [voucher?.creator.id]);

    useEffect(() => {
        let active = true;
        const seq = ++detailsSeqRef.current;
        async function fetchDetails() {
            setIsLoading(true);
            setErrorMsg('');
            try {
                const [result, currentConfig, profile, standards, uid] = await Promise.all([
                    voucherService.getDetails(voucherId),
                    settingsService.getConfig().catch(() => null),
                    profileService.getProfile().catch(() => null),
                    standardsService.getStandards().catch(() => []),
                    profileService.getUserId().catch(() => ''),
                ]);
                if (!active || seq !== detailsSeqRef.current) return;
                setDetails(result);
                setConfig(currentConfig);
                setUserProfile(profile);
                setOwnUserId(uid || '');

                const parsed: Record<string, VoucherStandardDefinition> = {};
                for (const s of standards) {
                    try {
                        parsed[s.id] = await standardsService.parseStandard(s.content);
                    } catch (e) {
                        logger.error(`Failed to parse standard ${s.id}: ${stringifyError(e)}`);
                    }
                }
                if (!active) return;
                setParsedStandards(parsed);
            } catch (e) {
                if (!active) return;
                logger.error(`${t('voucher.errorFetchingDetails')}: ${stringifyError(e)}`);
                setErrorMsg(`${t('voucher.errorFetchingDetails')}: ${translateError(e, t)}`);
            } finally {
                if (active) setIsLoading(false);
            }
        }
        fetchDetails();
        return () => {
            active = false;
        };
    }, [voucherId, t]);

    useEffect(() => {
        let active = true;
        contactService
            .getContacts()
            .then((res) => {
                if (active) setContacts(res);
            })
            .catch((e) => logger.error(`Failed to fetch contacts: ${stringifyError(e)}`));
        return () => {
            active = false;
        };
    }, []);

    useEffect(() => {
        let active = true;
        if (!isQuarantined) {
            setProofId(null);
            return () => {
                active = false;
            };
        }
        setProofId(null);
        voucherService
            .getProofId(voucherId)
            .then((id) => {
                if (active) setProofId(id);
            })
            .catch((e) =>
                logger.error(
                    `Failed to fetch proof ID for voucher ${voucherId}: ${stringifyError(e)}`,
                ),
            );
        return () => {
            active = false;
        };
    }, [isQuarantined, voucherId]);

    const refreshDetails = useCallback(async () => {
        const seq = ++detailsSeqRef.current;
        try {
            const result = await voucherService.getDetails(voucherId);
            if (mountedRef.current && seq === detailsSeqRef.current) {
                setDetails(result);
            }
        } catch (e) {
            logger.error(`Failed to refresh voucher details: ${stringifyError(e)}`);
        }
    }, [voucherId]);

    useEffect(() => {
        const handleRefreshEvent = () => {
            void refreshDetails();
        };
        window.addEventListener(APP_EVENTS.POST_INBOX_UPDATED, handleRefreshEvent);
        window.addEventListener(APP_EVENTS.CONFLICTS_UPDATED, handleRefreshEvent);
        return () => {
            window.removeEventListener(APP_EVENTS.POST_INBOX_UPDATED, handleRefreshEvent);
            window.removeEventListener(APP_EVENTS.CONFLICTS_UPDATED, handleRefreshEvent);
        };
    }, [refreshDetails]);

    const handleCheckL2Status = async () => {
        if (!details) return;
        const seq = ++l2CheckSeqRef.current;
        setIsCheckingL2(true);
        setL2Error(null);
        try {
            const statusDto = await protectAction(async (pwd) => {
                return await settingsService.checkVoucherL2Status(
                    details.localInstanceId,
                    pwd || null,
                );
            });
            if (!mountedRef.current || seq !== l2CheckSeqRef.current) return;
            if (statusDto) {
                setL2Status(statusDto);
                if (statusDto.status === 'conflict') {
                    emitAppEvent(APP_EVENTS.CONFLICTS_UPDATED);
                }
                if (statusDto.status === 'spent' || statusDto.status === 'conflict') {
                    await refreshDetails();
                }
            }
        } catch (e) {
            if (!mountedRef.current || seq !== l2CheckSeqRef.current) return;
            setL2Error(translateError(e, t));
        } finally {
            if (mountedRef.current && seq === l2CheckSeqRef.current) {
                setIsCheckingL2(false);
            }
        }
    };

    const targetUuid = voucher?.voucherStandard.uuid || '';
    const findMatchingStandardToml = async (): Promise<string> => {
        const standardsList = await standardsService.getStandards();
        const matchingStd = standardsList.find((s) => parseStandardInfo(s).uuid === targetUuid);
        return matchingStd?.content || '';
    };

    const handleConfirmRestoredUnspent = async () => {
        if (!details || isConfirmingUnspent) return;
        setIsConfirmingUnspent(true);
        setConfirmUnspentError(null);
        try {
            const confirmedStatus = await protectAction(
                async (walletPassword) => {
                    return await voucherService.confirmRestoredVoucherUnspent(
                        details.localInstanceId,
                        walletPassword || undefined,
                    );
                },
                { requireFullAccess: true },
            );
            if (!confirmedStatus || !mountedRef.current) return;
            await refreshDetails();
        } catch (e) {
            if (!mountedRef.current) return;
            setConfirmUnspentError(translateError(e, t));
        } finally {
            if (mountedRef.current) {
                setIsConfirmingUnspent(false);
            }
        }
    };

    const executeSignatureAttachment = async (
        fileBytes: Uint8Array,
        containerPwd?: string,
    ) => {
        const seq = ++sigAttachSeqRef.current;
        try {
            await protectAction(async (walletPassword) => {
                return await voucherService.processAndAttachSignature(
                    Array.from(fileBytes),
                    containerPwd || undefined,
                    walletPassword || undefined,
                );
            });
            if (!mountedRef.current || seq !== sigAttachSeqRef.current) return;
            const updatedDetails = await voucherService.getDetails(voucherId);
            if (!mountedRef.current || seq !== sigAttachSeqRef.current) return;
            setDetails(updatedDetails);
            setPendingSigImport(null);
            setSigContainerPassword('');
            setSigPasswordError('');
            setSignatureImportFeedback({
                type: 'success',
                msg:
                    updatedDetails.status === 'active'
                        ? t('voucher.allSignaturesComplete')
                        : t('voucher.signatureAttachedTitle'),
            });
        } catch (e) {
            if (!mountedRef.current || seq !== sigAttachSeqRef.current) return;
            const errStr = stringifyError(e);
            const isPasswordRequired =
                errStr.includes('Password required') ||
                errStr.toLowerCase().includes('decrypt') ||
                errStr.includes('SymmetricEncryption') ||
                errStr.includes('MacError');
            if (isPasswordRequired && !containerPwd) {
                setPendingSigImport({ fileBytes });
                setSigPasswordError('');
            } else {
                setSignatureImportFeedback({
                    type: 'error',
                    msg: t('voucher.signatureAttachFailed', { error: translateError(e, t) }),
                });
            }
        }
    };

    const handleImportSignatureFile = async () => {
        try {
            setSignatureImportFeedback(null);
            const opened = await openFileAsBytes({
                uiPreferences: config?.uiPreferences,
                protectAction,
                filters: [
                    {
                        name: t('voucher.signRequest.signatureResponseFilter'),
                        extensions: ['sig', 'humocosig'],
                    },
                    { name: t('voucher.export.allFiles'), extensions: ['*'] },
                ],
            });
            if (!opened || !mountedRef.current) return;
            await executeSignatureAttachment(new Uint8Array(opened.bytes));
        } catch (e) {
            if (!mountedRef.current) return;
            setSignatureImportFeedback({
                type: 'error',
                msg: t('voucher.signatureAttachFailed', { error: translateError(e, t) }),
            });
        }
    };

    const handleRemoveSignature = async () => {
        if (!showRemoveSignatureModal) return;
        setIsRemovingSignature(true);
        try {
            await protectAction(async (pwd) => {
                await voucherService.removeSignature(
                    voucherId,
                    showRemoveSignatureModal,
                    pwd || undefined,
                );
            });
            setShowRemoveSignatureModal(null);
            await refreshDetails();
        } catch (e) {
            logger.error(`Failed to remove signature: ${stringifyError(e)}`);
            setSignatureImportFeedback({
                type: 'error',
                msg: `${t('voucher.failedRemoveSignature')}: ${translateError(e, t)}`,
            });
        } finally {
            setIsRemovingSignature(false);
        }
    };

    return {
        i18n,
        navigate,
        goBack,
        appState,
        protectAction,
        details,
        config,
        setConfig,
        isLoading,
        errorMsg,
        showJson,
        setShowJson,
        showExportModal,
        setShowExportModal,
        showContactDialog,
        setShowContactDialog,
        pendingContactDID,
        setPendingContactDID,
        existingContact,
        setExistingContact,
        showRemoveSignatureModal,
        setShowRemoveSignatureModal,
        isRemovingSignature,
        proofId,
        trustStatus,
        userProfile,
        parsedStandards,
        contacts,
        setContacts,
        ownUserId,
        savedAskFilePath,
        setSavedAskFilePath,
        signatureImportFeedback,
        setSignatureImportFeedback,
        pendingSigImport,
        setPendingSigImport,
        sigContainerPassword,
        setSigContainerPassword,
        sigPasswordError,
        setSigPasswordError,
        isCheckingL2,
        l2Status,
        l2Error,
        isConfirmingUnspent,
        confirmUnspentError,
        setConfirmUnspentError,
        claimPanelOpen,
        setClaimPanelOpen,
        claimFeedback,
        setClaimFeedback,
        isQuarantined,
        refreshDetails,
        handleCheckL2Status,
        handleConfirmRestoredUnspent,
        findMatchingStandardToml,
        executeSignatureAttachment,
        handleImportSignatureFile,
        handleRemoveSignature,
    };
}
