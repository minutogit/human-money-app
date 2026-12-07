import { useState, useEffect, useMemo, useRef } from 'react';
import { voucherService } from '../../services/voucherService';
import { postService } from '../../services/postService';
import { settingsService } from '../../services/settingsService';
import { triggerAutoBackup } from '../../sync/syncBridge';
import { standardsService } from '../../services/standardsService';
import { profileService } from '../../services/profileService';
import { marketService } from '../../services/marketService';
import { wotService } from '../../services/wotService';
import { revealItemInDir } from '@tauri-apps/plugin-opener';
import { logger } from '../../utils/log';
import { translateError, stringifyError } from '../../utils/errorHelper';
import { translateRuleMessage, translateGentleHint, getRequiredSignatureProgress, getRoleMeta } from '../../utils/signatureHints';
import { isExactSameUserId } from '../../utils/userIdHelper';
import {
    clearSignerFields,
    createEmptyIdentity,
    fillSignerFromProfile,
    hasClearableSignerFields,
    listExtendedFieldLabels,
    prefillSignerFromProfile,
    sanitizeEmbeddedProfile,
    summarizeDisclosedFields,
} from '../../utils/profileDisclosure';
import { VoucherDetails, VoucherStandardInfo, AppConfigDto, SignatureImpact, VoucherTrustDto, PublicProfile, CreatorData, VoucherStandardDefinition, GuarantorAnchorCheckDto } from '../../types';
import { canRevealInDir, saveBytesToFile } from '../../utils/fileIo';
import { Button } from '../ui/Button';
import { Card } from '../ui/Card';
import { Input } from '../ui/Input';
import { Disclosure } from '../ui/Disclosure';
import { HelpIcon } from '../ui/HelpIcon';
import { PageLayout } from '../ui/PageLayout';
import { SignConfirmModal, SignConfirmMode, SignConfirmSnapshot } from './SignConfirmModal';
import { AlertBanner } from '../ui/AlertBanner';
import { TrustBadge } from '../ui/TrustBadge';
import { Advanced } from '../ui/Advanced';
import { formatAmount, getDecimalFractionLength } from '../../utils/format';
import { useTranslation } from 'react-i18next';
import { useSession } from '../../context/SessionContext';
import { 
    PenTool, 
    ShieldCheck, 
    ShieldAlert, 
    Info, 
    Lightbulb, 
    CheckCircle2, 
    XCircle,
    User,
    Calendar,
    UserCheck,
    FileText,
    ArrowRight,
    Lock,
    AlertCircle,
    FolderOpen,
    Edit3,
    Eraser,
    Building2,
    Mail,
    Phone,
    Globe
} from 'lucide-react';

interface SignRequestViewProps {
    voucherData: VoucherDetails;
    requestMsgId?: string;
    senderDid?: string;
    anchorManifestJson?: string;
    anchorDelegationsJson?: string;
    onBack: () => void;
}

export function SignRequestView({ voucherData, requestMsgId, senderDid, anchorManifestJson, anchorDelegationsJson, onBack }: SignRequestViewProps) {
    const { t } = useTranslation();
    const { protectAction } = useSession();
    const [allowedRoles, setAllowedRoles] = useState<string[]>([]);
    const [selectedRole, setSelectedRole] = useState<string>('');
    const [statement, setStatement] = useState<string>('');
    const [ownUserId, setOwnUserId] = useState<string>('');
    const [signerIdentity, setSignerIdentity] = useState<CreatorData>(() => createEmptyIdentity());
    const [isEditingSignerDetails, setIsEditingSignerDetails] = useState(false);
    const [feedbackMsg, setFeedbackMsg] = useState('');
    const [feedbackType, setFeedbackType] = useState<'error' | 'success' | null>(null);
    const [isSigning, setIsSigning] = useState(false);
    const [config, setConfig] = useState<AppConfigDto | null>(null);
    const [standardContent, setStandardContent] = useState<string | null>(null);
    const [parsedStandard, setParsedStandard] = useState<VoucherStandardDefinition | null>(null);
    const [userProfile, setUserProfile] = useState<PublicProfile | null>(null);
    const [impact, setImpact] = useState<SignatureImpact | null>(null);
    const [isImpactLoading, setIsImpactLoading] = useState(false);
    const [previewTrust, setPreviewTrust] = useState<VoucherTrustDto | null>(null);
    const [savedSigFilePath, setSavedSigFilePath] = useState<string | null>(null);
    const [postSentSuccess, setPostSentSuccess] = useState(false);
    const [cachedSigBundle, setCachedSigBundle] = useState<{ key: string; bytes: number[] } | null>(null);
    const [isSavingGender, setIsSavingGender] = useState(false);
    const [standardsLoaded, setStandardsLoaded] = useState(false);
    const [guarantorCheck, setGuarantorCheck] = useState<GuarantorAnchorCheckDto | null>(null);
    const [isGuarantorCheckLoading, setIsGuarantorCheckLoading] = useState(false);
    const [guarantorCheckError, setGuarantorCheckError] = useState<string | null>(null);
    const [isTrustingServers, setIsTrustingServers] = useState(false);
    const [discoveredManifestJson, setDiscoveredManifestJson] = useState<string | null>(null);
    const [signConfirmSnapshot, setSignConfirmSnapshot] = useState<SignConfirmSnapshot | null>(null);
    const signInFlightRef = useRef(false);

    const effectiveManifestJson =
        anchorManifestJson ?? voucherData.anchorManifestJson ?? discoveredManifestJson;
    const effectiveDelegationsJson =
        anchorDelegationsJson ?? voucherData.anchorDelegationsJson ?? null;




    useEffect(() => {
        let active = true;
        const creatorId = voucherData.voucher?.creator?.id;
        if (!creatorId) return;

        const guarantorIds = (voucherData.voucher.signatures || [])
            .filter(s => s.role && s.role.toLowerCase() === 'guarantor')
            .map(s => s.signerId);

        wotService.evaluateVoucherTrustPreview(creatorId, guarantorIds)
            .then(res => {
                if (active) setPreviewTrust(res);
            })
            .catch(e => logger.error(`Failed to evaluate trust preview: ${stringifyError(e)}`));
        return () => { active = false; };
    }, [voucherData.voucher]);

    useEffect(() => {
        let active = true;
        async function fetchData() {
            try {
                logger.info("SignRequestView opened, fetching standards and roles.");
                const [standards, currentConfig, profile, fetchedOwnId, marketProf] = await Promise.all([
                    standardsService.getStandards(),
                    settingsService.getConfig().catch(() => null),
                    profileService.getProfile().catch(() => null),
                    voucherService.getUserId().catch(() => ''),
                    typeof marketService?.getMyMarketProfile === 'function'
                        ? marketService.getMyMarketProfile().catch(() => null)
                        : Promise.resolve(null),
                ]);
                if (!active) return;
                setConfig(currentConfig);
                setUserProfile(profile);
                setOwnUserId(fetchedOwnId || profile?.id || '');

                let stdRequiresGender = false;
                const matchingStandard = standards.find((s: VoucherStandardInfo) => {
                    const uuidMatch = s.content.match(/uuid\s*=\s*["']([^"']+)["']/);
                    return uuidMatch && uuidMatch[1] === voucherData.voucher.voucherStandard.uuid;
                });

                if (matchingStandard) {
                    setStandardContent(matchingStandard.content);
                    try {
                        const parsed = await standardsService.parseStandard(matchingStandard.content);
                        if (!active) return;
                        setParsedStandard(parsed);
                        const customRules = parsed.immutable?.customRules || {};
                        stdRequiresGender = Object.values(customRules).some((r) =>
                            r.expression?.includes('details.gender'),
                        );
                        
                        // Extract roles from allowedSignatureRoles
                        const roles = parsed.immutable.issuance?.allowedSignatureRoles || [];
                        setAllowedRoles(roles);
                        if (roles.length === 1) {
                            setSelectedRole(roles[0]);
                        }
                    } catch (e) {
                        if (!active) return;
                        setFeedbackMsg(t('voucher.signRequest.parseFailed', { error: translateError(e, t) }));
                        setFeedbackType('error');
                    }
                } else {
                    setSelectedRole((prev) => prev || 'guarantor');
                }
                setSignerIdentity(prefillSignerFromProfile(profile, marketProf, stdRequiresGender));
            } catch (e) {
                if (!active) return;
                setFeedbackMsg(t('voucher.signRequest.initError', { error: translateError(e, t) }));
                setFeedbackType('error');
            } finally {
                if (active) setStandardsLoaded(true);
            }
        }
        fetchData();
        return () => { active = false; };
    }, [voucherData.voucher.voucherStandard.uuid, t]);

    const requiresGender = useMemo(() => {
        if (!parsedStandard) return false;
        const customRules = parsedStandard.immutable?.customRules || {};
        return Object.values(customRules).some(r => r.expression?.includes('details.gender'));
    }, [parsedStandard]);

    const requiredSignatureProgress = useMemo(
        () => getRequiredSignatureProgress(voucherData.voucher, parsedStandard, t),
        [voucherData.voucher, parsedStandard, t],
    );

    useEffect(() => {
        if (!parsedStandard || allowedRoles.length <= 1 || selectedRole) return;
        const unfulfilledAllowed = requiredSignatureProgress.items
            .filter((item) => !item.satisfied && allowedRoles.includes(item.role))
            .map((item) => item.role);
        if (unfulfilledAllowed.length === 1) {
            setSelectedRole(unfulfilledAllowed[0]);
        }
    }, [parsedStandard, allowedRoles, selectedRole, requiredSignatureProgress]);

    const alreadySignedBySelf = useMemo(() => {
        const myDid = ownUserId || userProfile?.id || '';
        if (!myDid) return false;
        return (voucherData.voucher.signatures || []).some(
            (sig) => sig.signerId && isExactSameUserId(sig.signerId, myDid),
        );
    }, [ownUserId, userProfile?.id, voucherData.voucher.signatures]);

    const sanitizedSignerDetails = useMemo(
        () => sanitizeEmbeddedProfile(signerIdentity, { includeGender: requiresGender }),
        [signerIdentity, requiresGender],
    );
    const signerDetailsKey = useMemo(
        () => JSON.stringify(sanitizedSignerDetails ?? null),
        [sanitizedSignerDetails],
    );
    const disclosedSignerItems = useMemo(
        () => summarizeDisclosedFields(signerIdentity, { includeGender: requiresGender }, t),
        [signerIdentity, requiresGender, t],
    );
    const extendedSignerLabels = useMemo(
        () => listExtendedFieldLabels(signerIdentity, t),
        [signerIdentity, t],
    );
    const hasValidSignerGender =
        signerIdentity.gender === '1' || signerIdentity.gender === '2';
    const canClearSignerFields = useMemo(
        () => hasClearableSignerFields(signerIdentity),
        [signerIdentity],
    );

    const handleSignerFieldChange = (field: keyof CreatorData, value: string) => {
        setSignerIdentity((prev) => ({ ...prev, [field]: value }));
    };

    const handleSignerAddressChange = (field: string, value: string) => {
        setSignerIdentity((prev) => ({
            ...prev,
            address: { ...prev.address, [field]: value },
        }));
    };

    const handleFillSignerFromProfile = () => {
        setSignerIdentity(fillSignerFromProfile(userProfile, requiresGender));
    };

    const handleClearSignerDetails = () => {
        setSignerIdentity((prev) => clearSignerFields(prev, requiresGender));
    };

    const handleSaveGenderToProfile = async () => {
        if (!hasValidSignerGender) return;
        setIsSavingGender(true);
        try {
            await protectAction(async (pwd) => {
                const updated: PublicProfile = {
                    ...(userProfile || { id: "" }),
                    gender: signerIdentity.gender
                };
                await profileService.saveProfile(updated, pwd || undefined);
                setUserProfile(updated);
            }, { requireFullAccess: true });
        } catch (e) {
            logger.error(`Failed to save gender to profile: ${stringifyError(e)}`);
            setFeedbackMsg(translateError(e, t));
            setFeedbackType('error');
        } finally {
            setIsSavingGender(false);
        }
    };

    useEffect(() => {
        let active = true;
        if (!selectedRole || !standardContent) {
            setImpact(null);
            return;
        }

        async function fetchImpact() {
            setIsImpactLoading(true);
            try {
                const impactResult = await standardsService.evaluateSignatureSuitability({
                    voucher: voucherData.voucher,
                    role: selectedRole,
                    standardTomlContent: standardContent as string,
                    signerDetails: sanitizedSignerDetails,
                });
                if (!active) return;
                setImpact(impactResult);
            } catch (e) {
                if (!active) return;
                logger.error(`Failed to evaluate impact: ${stringifyError(e)}`);
                setImpact(null);
            } finally {
                if (active) setIsImpactLoading(false);
            }
        }

        fetchImpact();
        return () => { active = false; };
    }, [selectedRole, standardContent, voucherData, signerDetailsKey, sanitizedSignerDetails]);

    useEffect(() => {
        let active = true;
        if (!selectedRole || !standardContent) {
            setGuarantorCheck(null);
            setIsGuarantorCheckLoading(false);
            setGuarantorCheckError(null);
            return;
        }

        const shouldCheckCosignerAnchor = Boolean(selectedRole.trim());
        if (shouldCheckCosignerAnchor) {
            setGuarantorCheck(null);
            setGuarantorCheckError(null);
            setIsGuarantorCheckLoading(true);
            const runAnchorCheck = async () => {
                let manifestToUse = effectiveManifestJson ?? null;
                if (!manifestToUse && voucherData.voucher.layer2Anchor && typeof settingsService?.discoverAnchorManifest === 'function') {
                    const discovered = await settingsService
                        .discoverAnchorManifest({
                            anchorIdHex: voucherData.voucher.layer2Anchor,
                            creatorDid: voucherData.voucher?.creator?.id ?? null,
                            guarantorDids: [],
                        })
                        .catch(() => null);
                    if (active && discovered?.manifestJson) {
                        manifestToUse = discovered.manifestJson;
                        setDiscoveredManifestJson(discovered.manifestJson);
                    }
                }
                const res = await voucherService.evaluateGuarantorAnchorCheck({
                    voucher: voucherData.voucher,
                    standardTomlContent: standardContent!,
                    manifestJson: manifestToUse,
                    anchorDelegationsJson: effectiveDelegationsJson,
                });
                if (!active) return;
                if (res && typeof res.required === 'boolean') {
                    setGuarantorCheck(res);
                } else {
                    setGuarantorCheck(null);
                    setGuarantorCheckError(t('voucher.signRequest.guarantorAnchorCheckFailed', 'L2-Anker-Prüfung konnte nicht ausgewertet werden.'));
                }
            };
            runAnchorCheck()
                .catch((err) => {
                    if (active) {
                        setGuarantorCheck(null);
                        setGuarantorCheckError(
                            translateError(err, t) ||
                            t('voucher.signRequest.guarantorAnchorCheckFailed', 'L2-Anker-Prüfung fehlgeschlagen.')
                        );
                    }
                })
                .finally(() => {
                    if (active) setIsGuarantorCheckLoading(false);
                });
        } else {
            setGuarantorCheck(null);
            setIsGuarantorCheckLoading(false);
            setGuarantorCheckError(null);
        }

        return () => { active = false; };
    }, [selectedRole, standardContent, voucherData, effectiveManifestJson, effectiveDelegationsJson, t]);

    const shouldCheckCosignerAnchor = Boolean(selectedRole.trim());
    const isGuarantorAnchorBlocked =
        shouldCheckCosignerAnchor &&
        (isGuarantorCheckLoading ||
            Boolean(guarantorCheckError) ||
            (Boolean(standardContent) && !guarantorCheck) ||
            (!standardContent && Boolean(voucherData.voucher.layer2Anchor)) ||
            Boolean(guarantorCheck?.required && !guarantorCheck.passed));

    async function handleSign(
        serversToTrustBeforeSign?: Array<{ adminPub: string }>,
        onServerTrusted?: (adminPub: string) => void,
    ) {
        if (!selectedRole) {
            setFeedbackMsg(t('voucher.signRequest.pleaseSelectRole'));
            setFeedbackType('error');
            return;
        }

        setIsSigning(true);
        setFeedbackMsg('');
        setFeedbackType(null);
        let trustSetupFailed = false;
        try {
            const targetCreatorDid = senderDid || voucherData.voucher?.creator?.id;
            const trimmedStatement = statement.trim();
            const bundleKey = `${voucherData.voucher.voucherId}:${selectedRole}:${signerDetailsKey}:${trimmedStatement}`;
            const recipient = senderDid || voucherData.voucher?.creator?.id;
            const needsPostReply = Boolean((senderDid || requestMsgId) && recipient);
            let bundleBytes: number[] | undefined =
                cachedSigBundle?.key === bundleKey ? cachedSigBundle.bytes : undefined;
            let capturedPassword: string | undefined;
            let postDeposited = false;

            if (!bundleBytes || needsPostReply || Boolean(serversToTrustBeforeSign?.length)) {
                const outcome = await protectAction(async (password) => {
                    capturedPassword = password || undefined;
                    if (serversToTrustBeforeSign && serversToTrustBeforeSign.length > 0) {
                        try {
                            for (const s of serversToTrustBeforeSign) {
                                await settingsService.setLockServerTrust(
                                    s.adminPub,
                                    true,
                                    password ?? null
                                );
                                onServerTrusted?.(s.adminPub);
                            }
                        } catch (setupErr) {
                            trustSetupFailed = true;
                            throw setupErr;
                        }
                    }
                    let signedBytes = bundleBytes;
                    if (!signedBytes) {
                        const generatedBytes = await voucherService.createDetachedSignatureResponseBundle({
                            voucher: voucherData.voucher,
                            role: selectedRole,
                            statement: trimmedStatement || null,
                            signerDetails: sanitizedSignerDetails,
                            config: { type: "TargetDid", value: [targetCreatorDid!, "TrialDecryption"] },
                            password: password || undefined,
                            anchorManifestJson: effectiveManifestJson ?? null,
                            anchorDelegationsJson: effectiveDelegationsJson,
                        });
                        if (Array.isArray(generatedBytes)) {
                            signedBytes = generatedBytes;
                            setCachedSigBundle({ key: bundleKey, bytes: generatedBytes });
                        }
                    }
                    if (!signedBytes) {
                        return { bytes: undefined as number[] | undefined, postDeposited: false };
                    }
                    let delivered = false;
                    if (needsPostReply && recipient) {
                        try {
                            const res = await postService.replyDetachedSignatureViaPost(
                                requestMsgId || undefined,
                                recipient,
                                signedBytes,
                                password || undefined
                            );
                            const deliveredCount = res?.recipientDepositedTo ?? res?.depositedTo ?? 0;
                            if (deliveredCount > 0) {
                                delivered = true;
                            }
                        } catch (err) {
                            logger.warn(`Failed to reply detached signature via post: ${stringifyError(err)}`);
                        }
                    }
                    return { bytes: signedBytes, postDeposited: delivered };
                }, { requireFullAccess: true });

                if (!outcome) return;
                bundleBytes = outcome.bytes;
                postDeposited = outcome.postDeposited;
            }

            if (!bundleBytes) return;
            if (postDeposited) {
                triggerAutoBackup();
                setPostSentSuccess(true);
            }

            // Asymmetry Rule (§6.2): If not deposited to any sync endpoint (Bob has NO writable sync endpoint or network error)
            // OR pure offline file flow, immediately offer the 1-click .sig file save dialog:
            if (!postDeposited) {
                const saveResult = await saveBytesToFile(bundleBytes, {
                    defaultFilename: `signature-${voucherData.voucher.voucherId.slice(0, 8)}.sig`,
                    filters: [
                        { name: t('voucher.signRequest.signatureResponseFilter'), extensions: ['sig'] },
                        { name: t('voucher.export.allFiles'), extensions: ['*'] },
                    ],
                    uiPreferences: config?.uiPreferences,
                    protectAction,
                });

                if (saveResult) {
                    if (saveResult.path) {
                        if (config) {
                            settingsService.getConfig().then(setConfig).catch(() => {});
                        }
                        setSavedSigFilePath(saveResult.path);
                    } else if (saveResult.downloaded) {
                        setFeedbackMsg(t('voucher.signRequest.signatureSavedTitle'));
                        setFeedbackType('success');
                    }
                    if (requestMsgId) {
                        if (capturedPassword !== undefined) {
                            await postService
                                .dismissPendingPostItem('sign_request', requestMsgId, capturedPassword)
                                .catch(() => {});
                        } else {
                            await protectAction(async (pwd) => {
                                await postService.dismissPendingPostItem(
                                    'sign_request',
                                    requestMsgId,
                                    pwd || undefined
                                );
                            }).catch(() => {});
                        }
                    }
                }
            }
        } catch (e) {
            setFeedbackMsg(
                trustSetupFailed
                    ? translateError(e, t)
                    : t('voucher.signRequest.signFailed', { error: translateError(e, t) })
            );
            setFeedbackType('error');
        } finally {
            setIsSigning(false);
        }
    }

    const formatDateTime = (iso?: string) => iso ? new Date(iso).toLocaleString() : t('common.na');

    const openSignConfirm = (mode: SignConfirmMode) => {
        if (signInFlightRef.current || isSigning || isTrustingServers || !selectedRole) {
            return;
        }
        const untrustedCount =
            mode === 'trustAndSign'
                ? (guarantorCheck?.servers.filter((s) => !s.trusted).length ?? 0)
                : 0;
        if (mode === 'trustAndSign' && untrustedCount === 0) {
            return;
        }
        const roleMeta = getRoleMeta(selectedRole);
        const roleLabel = t(`voucher.role.${selectedRole}`, { defaultValue: selectedRole });
        const creatorParts = [
            voucherData.voucher.creator.firstName,
            voucherData.voucher.creator.lastName,
        ]
            .filter(Boolean)
            .join(' ')
            .trim();
        const creatorName =
            creatorParts ||
            voucherData.voucher.creator.organization ||
            t('common.na');
        const decimalPlaces =
            parsedStandard?.immutable?.features?.amountDecimalPlaces ??
            getDecimalFractionLength(voucherData.voucher.nominalValue.amount, false);
        const formattedAmount = formatAmount(
            voucherData.voucher.nominalValue.amount,
            decimalPlaces,
        );
        const validUntilLabel = voucherData.voucher.validUntil
            ? formatDateTime(voucherData.voucher.validUntil)
            : null;

        setSignConfirmSnapshot({
            mode,
            roleLabel,
            carriesLiability: roleMeta.carriesLiability,
            creatorName,
            formattedAmount,
            currency: voucherData.displayCurrency,
            validUntilLabel,
            untrustedServicesCount: untrustedCount,
        });
    };

    const handleConfirmSign = async () => {
        const snapshot = signConfirmSnapshot;
        if (!snapshot || signInFlightRef.current) return;

        // Close confirmation modal BEFORE protectAction / file-save dialogs can appear
        signInFlightRef.current = true;
        setSignConfirmSnapshot(null);

        try {
            if (snapshot.mode === 'trustAndSign') {
                const untrusted = guarantorCheck?.servers.filter((s) => !s.trusted) ?? [];
                if (untrusted.length === 0) return;
                setIsTrustingServers(true);
                const succeededAdminPubs = new Set<string>();
                try {
                    await handleSign(untrusted, (adminPub) => {
                        succeededAdminPubs.add(adminPub);
                    });
                } finally {
                    if (succeededAdminPubs.size > 0) {
                        setGuarantorCheck((prev) => {
                            if (!prev) return prev;
                            const updatedServers = prev.servers.map((s) =>
                                succeededAdminPubs.has(s.adminPub)
                                    ? { ...s, trusted: true }
                                    : s
                            );
                            return {
                                ...prev,
                                untrustedServersCount: updatedServers.filter((s) => !s.trusted).length,
                                servers: updatedServers,
                            };
                        });
                    }
                    setIsTrustingServers(false);
                }
            } else {
                await handleSign();
            }
        } finally {
            signInFlightRef.current = false;
        }
    };

    if (postSentSuccess) {
        return (
            <PageLayout 
                title={t('voucher.signRequest.title')} 
                onBack={onBack}
            >
                <div className="max-w-xl mx-auto space-y-6 py-12 text-center animate-in fade-in">
                    <div className="w-20 h-20 bg-emerald-100 text-emerald-600 rounded-3xl mx-auto flex items-center justify-center shadow-premium-sm border border-emerald-200">
                        <CheckCircle2 size={40} />
                    </div>
                    <div className="space-y-2">
                        <h2 className="text-2xl font-black text-theme-primary">
                            {t('voucher.signRequest.postSentTitle')}
                        </h2>
                        <p className="text-sm font-medium text-theme-secondary max-w-md mx-auto leading-relaxed">
                            {t('voucher.signRequest.postSentDesc')}
                        </p>
                    </div>
                    <div className="pt-4">
                        <Button onClick={onBack} className="flex items-center justify-center gap-2 mx-auto">
                            {t('common.done')}
                        </Button>
                    </div>
                </div>
            </PageLayout>
        );
    }

    if (savedSigFilePath) {
        return (
            <PageLayout 
                title={t('voucher.signRequest.title')} 
                onBack={onBack}
            >
                <div className="max-w-xl mx-auto space-y-6 py-12 text-center">
                    <div className="w-20 h-20 bg-emerald-100 text-emerald-600 rounded-3xl mx-auto flex items-center justify-center shadow-premium-sm border border-emerald-200">
                        <CheckCircle2 size={40} />
                    </div>
                    <div className="space-y-2">
                        <h2 className="text-2xl font-black text-theme-primary">
                            {t('voucher.signRequest.signatureSavedTitle')}
                        </h2>
                        <p className="text-sm font-medium text-theme-secondary max-w-md mx-auto leading-relaxed">
                            {t('voucher.signRequest.signatureSavedDesc')}
                        </p>
                    </div>
                    {canRevealInDir(savedSigFilePath) && (
                        <div className="p-4 bg-white/60 border border-theme-subtle rounded-2xl break-all font-mono text-xs text-theme-secondary">
                            {savedSigFilePath}
                        </div>
                    )}
                    <div className="flex flex-col sm:flex-row gap-3 justify-center pt-4">
                        {canRevealInDir(savedSigFilePath) && (
                            <Button
                                variant="secondary"
                                onClick={() => revealItemInDir(savedSigFilePath).catch(() => {})}
                                className="flex items-center justify-center gap-2"
                            >
                                <FolderOpen size={18} />
                                {t('transfer.success.revealInFolder')}
                            </Button>
                        )}
                        <Button
                            onClick={onBack}
                            className="flex items-center justify-center gap-2"
                        >
                            {t('common.done')}
                        </Button>
                    </div>
                </div>
            </PageLayout>
        );
    }

    return (
        <PageLayout 
            title={t('voucher.signRequest.title')} 
            description={t('voucher.signRequest.description')} 
            onBack={onBack}
        >
            <div className="max-w-4xl mx-auto space-y-8 pb-10">
                {feedbackMsg && (
                    <AlertBanner variant={feedbackType || undefined}>{feedbackMsg}</AlertBanner>
                )}

                {(alreadySignedBySelf || impact?.alreadySigned) && (
                    <AlertBanner variant="warning" data-testid="already-signed-notice">
                        {t('voucher.signRequest.alreadySignedNotice')}
                    </AlertBanner>
                )}

                {impact?.maxSignaturesReached && (
                    <AlertBanner variant="warning" data-testid="max-signatures-reached-notice">
                        {t('voucher.signRequest.maxSignaturesReachedNotice')}
                    </AlertBanner>
                )}

                <div className="grid grid-cols-1 lg:grid-cols-2 gap-6 lg:gap-8">
                    {/* Voucher Summary */}
                    <Card header={
                        <div className="flex items-center gap-2">
                            <FileText size={18} className="text-theme-primary" />
                            <span className="font-black text-xs uppercase tracking-widest text-theme-primary">{t('voucher.detailsTitle')}</span>
                        </div>
                    }>
                        <div className="space-y-4">
                            <div className="p-4 bg-theme-primary/5 rounded-2xl border border-theme-primary/10">
                                <div className="flex flex-wrap items-center justify-between gap-2 mb-1">
                                    <span className="text-[10px] font-black uppercase tracking-widest text-theme-light">{t('voucher.signRequest.value')}</span>
                                    <div className="bg-emerald-500 text-white px-2 py-0.5 rounded text-[9px] font-black uppercase tracking-widest shrink-0">{t('voucher.signRequest.validAsset')}</div>
                                </div>
                                <p className="text-2xl font-black text-theme-primary tracking-tight break-words">
                                    {formatAmount(
                                        voucherData.voucher.nominalValue.amount,
                                        parsedStandard?.immutable?.features?.amountDecimalPlaces ??
                                            getDecimalFractionLength(voucherData.voucher.nominalValue.amount, false),
                                    )}{' '}
                                    <span className="text-theme-secondary opacity-60 font-medium">{voucherData.displayCurrency}</span>
                                </p>
                            </div>
                            
                            <div className="space-y-3 px-1">
                                <div className="flex flex-wrap items-center justify-between gap-2 text-xs font-medium">
                                    <span className="text-theme-light flex items-center gap-1.5 shrink-0"><ShieldCheck size={14}/> {t('voucher.standardLabel')}</span>
                                    <span className="text-theme-secondary font-bold min-w-0 break-words text-right">{voucherData.displayStandardName}</span>
                                </div>
                                <div className="flex flex-wrap items-center justify-between gap-2 text-xs font-medium">
                                    <span className="text-theme-light flex items-center gap-1.5 shrink-0"><User size={14}/> {t('voucher.creatorHeader')}</span>
                                    <span className="text-theme-secondary font-bold min-w-0 break-words text-right">{voucherData.voucher.creator.firstName} {voucherData.voucher.creator.lastName}</span>
                                </div>
                                <div className="flex flex-wrap items-center justify-between gap-2 text-xs font-medium">
                                    <span className="text-theme-light flex items-center gap-1.5 shrink-0"><Calendar size={14}/> {t('voucher.signRequest.created')}</span>
                                    <span className="text-theme-secondary font-bold min-w-0 text-right">{formatDateTime(voucherData.voucher.creationDate)}</span>
                                </div>
                                <div className="flex flex-wrap items-center justify-between gap-2 text-xs font-medium">
                                    <span className="text-theme-light flex items-center gap-1.5 shrink-0"><ShieldCheck size={14}/> {t('voucher.signRequest.requesterTrustLabel')}</span>
                                    <TrustBadge trust={previewTrust} size="sm" />
                                </div>
                            </div>
                        </div>
                    </Card>

                    {/* Role Selection */}
                    <Card header={
                        <div className="flex items-center gap-2">
                            <UserCheck size={18} className="text-theme-primary" />
                            <span className="font-black text-xs uppercase tracking-widest text-theme-primary">{t('voucher.signRequest.signatureRole')}</span>
                        </div>
                    }>
                        <div className="space-y-6">
                            <div className="space-y-3">
                                <label className="text-[10px] font-black text-theme-light uppercase tracking-widest">{t('voucher.signRequest.selectRole')}</label>
                                {!standardsLoaded ? (
                                    <div className="py-2 animate-pulse flex items-center gap-2">
                                        <div className="h-4 w-4 bg-theme-subtle rounded-full"></div>
                                        <div className="h-4 w-32 bg-theme-subtle rounded-full"></div>
                                    </div>
                                ) : allowedRoles.length === 0 ? (
                                    <div className="space-y-3">
                                        <p className="text-xs text-amber-800 bg-amber-50 border border-amber-200 rounded-xl p-3 leading-relaxed">
                                            {t('voucher.unknownStandardRoleHint')}
                                        </p>
                                        <select
                                            value={selectedRole || 'guarantor'}
                                            onChange={(e) => setSelectedRole(e.target.value)}
                                            className="w-full bg-white border border-theme-subtle rounded-2xl px-4 py-3 text-sm font-bold text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft appearance-none transition-all"
                                        >
                                            <option value="guarantor">
                                                {t('voucher.role.guarantor', { defaultValue: 'guarantor' })}
                                            </option>
                                        </select>
                                    </div>
                                ) : allowedRoles.length === 1 ? (
                                    <div className="p-4 bg-white border-2 border-theme-primary rounded-2xl flex items-center justify-between shadow-sm">
                                        <span className="font-black text-theme-primary tracking-tight">
                                            {t(`voucher.role.${selectedRole}`, { defaultValue: selectedRole })}
                                        </span>
                                        <CheckCircle2 size={18} className="text-theme-primary" />
                                    </div>
                                ) : (
                                    <select
                                        value={selectedRole}
                                        onChange={(e) => setSelectedRole(e.target.value)}
                                        className="w-full bg-white border border-theme-subtle rounded-2xl px-4 py-3 text-sm font-bold text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft appearance-none transition-all"
                                    >
                                        <option value="">{t('voucher.signRequest.chooseRole')}</option>
                                        {allowedRoles.map(role => {
                                            const roleProgress = requiredSignatureProgress?.items.find((i) => i.role === role);
                                            const fulfilledSuffix = roleProgress?.satisfied ? t('voucher.signRequest.roleFulfilledSuffix') : '';
                                            return (
                                                <option key={role} value={role}>
                                                    {t(`voucher.role.${role}`, { defaultValue: role })}{fulfilledSuffix}
                                                </option>
                                            );
                                        })}
                                    </select>
                                )}
                                {selectedRole && (() => {
                                    const roleMeta = getRoleMeta(selectedRole);
                                    return (
                                        <div
                                            data-testid="role-meta-banner"
                                            className={`mt-2.5 p-3 rounded-2xl border flex flex-col gap-1.5 text-xs ${
                                                roleMeta.carriesLiability
                                                    ? 'bg-amber-50/70 border-amber-200 text-amber-900'
                                                    : 'bg-sky-50/70 border-sky-200 text-sky-900'
                                            }`}
                                        >
                                            <div className="flex items-center gap-2">
                                                <span
                                                    className={`inline-flex items-center px-2 py-0.5 rounded-full text-[10px] font-black uppercase tracking-wider ${
                                                        roleMeta.carriesLiability
                                                            ? 'bg-amber-200/80 text-amber-950'
                                                            : 'bg-sky-200/80 text-sky-950'
                                                    }`}
                                                >
                                                    {t(roleMeta.carriesLiability ? 'voucher.roleLiabilityYes' : 'voucher.roleLiabilityNo')}
                                                </span>
                                            </div>
                                            <p className="font-medium leading-relaxed">{t(roleMeta.descriptionKey)}</p>
                                        </div>
                                    );
                                })()}
                            </div>

                            {/* Transparent Signer Identity Disclosure (WYSIWYS) */}
                            <div
                                data-testid="signer-disclosure-section"
                                className="p-4 bg-bg-app/50 border border-theme-subtle rounded-2xl space-y-3"
                            >
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                    <div className="flex items-center gap-1.5">
                                        <span className="text-[10px] font-black text-theme-primary uppercase tracking-widest">
                                            {t(
                                                'voucher.signRequest.yourDisclosedDetails',
                                                'Deine Angaben auf diesem Gutschein',
                                            )}
                                        </span>
                                        <HelpIcon topic="voucherDisclosure" size={14} />
                                    </div>
                                    <div className="flex flex-wrap items-center gap-1.5">
                                        <Button
                                            type="button"
                                            variant="secondary"
                                            size="xs"
                                            onClick={handleFillSignerFromProfile}
                                            data-testid="signer-fill-profile-btn"
                                            className="rounded-lg text-[10px]"
                                        >
                                            {t('voucher.creator.syncFromProfile')}
                                        </Button>
                                        {canClearSignerFields && (
                                            <Button
                                                type="button"
                                                variant="outline"
                                                size="xs"
                                                onClick={handleClearSignerDetails}
                                                data-testid="signer-clear-details-btn"
                                                className="rounded-lg text-[10px] gap-1"
                                            >
                                                <Eraser size={11} />
                                                <span>
                                                    {t('voucher.signRequest.clearDetails', 'Felder leeren')}
                                                </span>
                                            </Button>
                                        )}
                                    </div>
                                </div>

                                <p className="text-[11px] text-theme-secondary leading-relaxed">
                                    {t(
                                        'voucher.signRequest.disclosureHint',
                                        'Ausgefüllte Angaben und dein Statement stehen dauerhaft im Klartext am Gutschein. Name und PLZ/Ort stärken Vertrauen und Zuordenbarkeit — gerade bei einer Bürgschaft. Du kannst Felder jederzeit anpassen oder leeren.',
                                    )}
                                </p>

                                {!isEditingSignerDetails ? (
                                    <div
                                        data-testid="signer-disclosure-summary"
                                        className="space-y-2.5 pt-2 border-t border-theme-subtle/60"
                                    >
                                        {disclosedSignerItems.length > 0 ? (
                                            <div className="flex flex-wrap gap-1.5">
                                                {disclosedSignerItems.map((item) => (
                                                    <span
                                                        key={item.key}
                                                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-white border border-theme-subtle text-[11px] text-theme-secondary"
                                                    >
                                                        <span className="font-bold text-theme-light">
                                                            {item.label}:
                                                        </span>
                                                        <span className="font-medium truncate max-w-[200px]">
                                                            {item.value}
                                                        </span>
                                                    </span>
                                                ))}
                                            </div>
                                        ) : (
                                            <p className="text-xs italic text-theme-light">
                                                {t(
                                                    'voucher.signRequest.noDisclosedDetails',
                                                    'Keine persönlichen Angaben (nur kryptografische Kennung).',
                                                )}
                                            </p>
                                        )}
                                        <div className="flex justify-end">
                                            <Button
                                                type="button"
                                                variant="outline"
                                                size="xs"
                                                onClick={() => setIsEditingSignerDetails(true)}
                                                data-testid="signer-edit-details-btn"
                                                className="gap-1.5"
                                            >
                                                <Edit3 size={12} />
                                                <span>{t('common.edit', 'Bearbeiten')}</span>
                                            </Button>
                                        </div>
                                    </div>
                                ) : (
                                    <div
                                        data-testid="signer-details-editor"
                                        className="space-y-3 pt-2 border-t border-theme-subtle/60"
                                    >
                                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                                            <div className="space-y-1">
                                                <label
                                                    htmlFor="signer-first-name"
                                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                >
                                                    {t('voucher.create.firstName')}
                                                </label>
                                                <Input
                                                    id="signer-first-name"
                                                    value={signerIdentity.firstName}
                                                    onChange={(e) =>
                                                        handleSignerFieldChange('firstName', e.target.value)
                                                    }
                                                />
                                            </div>
                                            <div className="space-y-1">
                                                <label
                                                    htmlFor="signer-last-name"
                                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                >
                                                    {t('voucher.create.lastName')}
                                                </label>
                                                <Input
                                                    id="signer-last-name"
                                                    value={signerIdentity.lastName}
                                                    onChange={(e) =>
                                                        handleSignerFieldChange('lastName', e.target.value)
                                                    }
                                                />
                                            </div>
                                        </div>
                                        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                                            <div className="space-y-1">
                                                <label
                                                    htmlFor="signer-zip"
                                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                >
                                                    {t('profile.zipCode')}
                                                </label>
                                                <Input
                                                    id="signer-zip"
                                                    value={signerIdentity.address.zipCode || ''}
                                                    onChange={(e) =>
                                                        handleSignerAddressChange('zipCode', e.target.value)
                                                    }
                                                />
                                            </div>
                                            <div className="sm:col-span-2 space-y-1">
                                                <label
                                                    htmlFor="signer-city"
                                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                >
                                                    {t('profile.city')}
                                                </label>
                                                <Input
                                                    id="signer-city"
                                                    value={signerIdentity.address.city || ''}
                                                    onChange={(e) =>
                                                        handleSignerAddressChange('city', e.target.value)
                                                    }
                                                />
                                            </div>
                                        </div>

                                        <Disclosure
                                            title={
                                                <span className="text-xs font-bold text-theme-secondary">
                                                    {t(
                                                        'voucher.signRequest.moreDetailsTitle',
                                                        'Weitere Angaben (Firma, Anschrift & Kontakt)',
                                                    )}
                                                </span>
                                            }
                                            subtitle={
                                                extendedSignerLabels.length > 0
                                                    ? t('voucher.creator.moreDetailsActiveSubtitle', {
                                                          fields: extendedSignerLabels.join(', '),
                                                          defaultValue: 'Enthalten: {{fields}}',
                                                      })
                                                    : t('common.optional')
                                            }
                                            badge={
                                                extendedSignerLabels.length > 0 ? (
                                                    <span className="px-2 py-0.5 rounded-full bg-theme-primary/10 text-theme-primary text-[10px] font-black">
                                                        {extendedSignerLabels.length}
                                                    </span>
                                                ) : undefined
                                            }
                                            icon={<Building2 size={13} className="text-theme-primary" />}
                                            defaultOpen={extendedSignerLabels.length > 0}
                                            toggleTestId="signer-extended-toggle"
                                            contentTestId="signer-extended-content"
                                            className="border border-theme-subtle rounded-xl overflow-hidden bg-white"
                                            buttonClassName="w-full flex items-center justify-between gap-2 p-2.5 bg-slate-50/70 hover:bg-slate-100/70 transition-colors text-left cursor-pointer"
                                            contentClassName="p-3 border-t border-theme-subtle space-y-3"
                                        >
                                            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                                                <div className="space-y-1">
                                                    <label
                                                        htmlFor="signer-org"
                                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                    >
                                                        {t('profile.organizationCompany')}
                                                    </label>
                                                    <Input
                                                        id="signer-org"
                                                        value={signerIdentity.organization || ''}
                                                        onChange={(e) =>
                                                            handleSignerFieldChange(
                                                                'organization',
                                                                e.target.value,
                                                            )
                                                        }
                                                    />
                                                </div>
                                                <div className="space-y-1">
                                                    <label
                                                        htmlFor="signer-community"
                                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                    >
                                                        {t('profile.community')}
                                                    </label>
                                                    <Input
                                                        id="signer-community"
                                                        value={signerIdentity.community || ''}
                                                        onChange={(e) =>
                                                            handleSignerFieldChange(
                                                                'community',
                                                                e.target.value,
                                                            )
                                                        }
                                                    />
                                                </div>
                                            </div>
                                            <div className="grid grid-cols-1 sm:grid-cols-4 gap-3">
                                                <div className="sm:col-span-2 space-y-1">
                                                    <label
                                                        htmlFor="signer-street"
                                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                    >
                                                        {t('profile.street')}
                                                    </label>
                                                    <Input
                                                        id="signer-street"
                                                        value={signerIdentity.address.street || ''}
                                                        onChange={(e) =>
                                                            handleSignerAddressChange('street', e.target.value)
                                                        }
                                                    />
                                                </div>
                                                <div className="space-y-1">
                                                    <label
                                                        htmlFor="signer-house"
                                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                    >
                                                        {t('profile.houseNumber')}
                                                    </label>
                                                    <Input
                                                        id="signer-house"
                                                        value={signerIdentity.address.houseNumber || ''}
                                                        onChange={(e) =>
                                                            handleSignerAddressChange(
                                                                'houseNumber',
                                                                e.target.value,
                                                            )
                                                        }
                                                    />
                                                </div>
                                                <div className="space-y-1">
                                                    <label
                                                        htmlFor="signer-country"
                                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                    >
                                                        {t('profile.country')}
                                                    </label>
                                                    <Input
                                                        id="signer-country"
                                                        value={signerIdentity.address.country || ''}
                                                        onChange={(e) =>
                                                            handleSignerAddressChange('country', e.target.value)
                                                        }
                                                    />
                                                </div>
                                            </div>
                                            <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                                                <div className="space-y-1">
                                                    <label
                                                        htmlFor="signer-email"
                                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1"
                                                    >
                                                        <Mail size={10} /> {t('profile.publicEmail')}
                                                    </label>
                                                    <Input
                                                        id="signer-email"
                                                        type="email"
                                                        value={signerIdentity.email || ''}
                                                        onChange={(e) =>
                                                            handleSignerFieldChange('email', e.target.value)
                                                        }
                                                    />
                                                </div>
                                                <div className="space-y-1">
                                                    <label
                                                        htmlFor="signer-phone"
                                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1"
                                                    >
                                                        <Phone size={10} /> {t('profile.publicPhone')}
                                                    </label>
                                                    <Input
                                                        id="signer-phone"
                                                        type="tel"
                                                        value={signerIdentity.phone || ''}
                                                        onChange={(e) =>
                                                            handleSignerFieldChange('phone', e.target.value)
                                                        }
                                                    />
                                                </div>
                                                <div className="space-y-1">
                                                    <label
                                                        htmlFor="signer-url"
                                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1"
                                                    >
                                                        <Globe size={10} /> {t('profile.website')}
                                                    </label>
                                                    <Input
                                                        id="signer-url"
                                                        value={signerIdentity.url || ''}
                                                        onChange={(e) =>
                                                            handleSignerFieldChange('url', e.target.value)
                                                        }
                                                    />
                                                </div>
                                            </div>
                                        </Disclosure>

                                        {requiresGender && (
                                            <div className="space-y-1">
                                                <label
                                                    htmlFor="signer-editor-gender"
                                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                                >
                                                    {t('profile.gender')}
                                                </label>
                                                <select
                                                    id="signer-editor-gender"
                                                    data-testid="signer-editor-gender-select"
                                                    value={
                                                        signerIdentity.gender === '1' ||
                                                        signerIdentity.gender === '2'
                                                            ? signerIdentity.gender
                                                            : ''
                                                    }
                                                    onChange={(e) =>
                                                        handleSignerFieldChange(
                                                            'gender',
                                                            e.target.value || '0',
                                                        )
                                                    }
                                                    className="w-full bg-white border border-theme-subtle rounded-xl px-3 py-2 text-xs font-bold text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none"
                                                >
                                                    <option value="">
                                                        {t('profile.genderSelectPlaceholder', {
                                                            defaultValue: 'Bitte Geschlecht wählen...',
                                                        })}
                                                    </option>
                                                    <option value="1">
                                                        {t('profile.genderMale', {
                                                            defaultValue: 'Männlich',
                                                        })}
                                                    </option>
                                                    <option value="2">
                                                        {t('profile.genderFemale', {
                                                            defaultValue: 'Weiblich',
                                                        })}
                                                    </option>
                                                </select>
                                            </div>
                                        )}

                                        <div className="flex items-center justify-between gap-2 pt-1">
                                            <span className="text-[11px] text-theme-light">
                                                {t(
                                                    'voucher.signRequest.signatureOnlyHint',
                                                    'Änderungen gelten nur für diese Unterschrift.',
                                                )}
                                            </span>
                                            <Button
                                                type="button"
                                                variant="secondary"
                                                size="xs"
                                                onClick={() => setIsEditingSignerDetails(false)}
                                                data-testid="signer-done-details-btn"
                                            >
                                                {t('common.done', 'Fertig')}
                                            </Button>
                                        </div>
                                    </div>
                                )}
                            </div>

                            <div className="space-y-1.5">
                                <div className="flex items-center justify-between px-1">
                                    <label
                                        htmlFor="signature-statement-input"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                    >
                                        {t('voucher.statementLabel')}
                                    </label>
                                    <span className="text-[10px] font-bold text-theme-light tabular-nums">
                                        {statement.length}/200
                                    </span>
                                </div>
                                <input
                                    id="signature-statement-input"
                                    data-testid="signature-statement-input"
                                    type="text"
                                    maxLength={200}
                                    value={statement}
                                    onChange={(e) => {
                                        const next = e.target.value;
                                        if (new TextEncoder().encode(next).length <= 256) {
                                            setStatement(next);
                                        }
                                    }}
                                    placeholder={t('voucher.statementPlaceholder')}
                                    className="w-full bg-white border border-theme-subtle rounded-2xl px-4 py-2.5 text-xs font-medium text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft transition-all"
                                />
                                <p className="text-[11px] text-theme-light px-1">
                                    {t(
                                        'voucher.signRequest.statementPublicHint',
                                        'Wird dauerhaft im Klartext auf dem Gutschein gespeichert.',
                                    )}
                                </p>
                            </div>

                            {/* Schutz: Wenn Standard details.gender verlangt und noch nicht im Profil gespeichert */}
                            {requiresGender &&
                                (!hasValidSignerGender ||
                                    userProfile?.gender !== signerIdentity.gender) && (
                                <div
                                    data-testid="signer-gender-card"
                                    className={`p-4 border rounded-2xl space-y-3 ${
                                        hasValidSignerGender
                                            ? 'bg-emerald-50/70 border-emerald-200'
                                            : 'bg-amber-50 border-amber-200'
                                    }`}
                                >
                                    <div className="flex items-start gap-3">
                                        {hasValidSignerGender ? (
                                            <CheckCircle2 size={18} className="text-emerald-600 shrink-0 mt-0.5" />
                                        ) : (
                                            <AlertCircle size={18} className="text-amber-600 shrink-0 mt-0.5" />
                                        )}
                                        <div>
                                            <p
                                                className={`text-xs font-black uppercase tracking-wider ${
                                                    hasValidSignerGender
                                                        ? 'text-emerald-900'
                                                        : 'text-amber-900'
                                                }`}
                                            >
                                                {t('voucher.signRequest.genderRequiredTitle')}
                                            </p>
                                            <p
                                                className={`text-xs font-medium mt-0.5 ${
                                                    hasValidSignerGender
                                                        ? 'text-emerald-800'
                                                        : 'text-amber-800'
                                                }`}
                                            >
                                                {t('voucher.signRequest.genderRequiredDesc')}
                                            </p>
                                        </div>
                                    </div>
                                    <div className="flex items-center gap-3 pt-1">
                                        <select
                                            data-testid="signer-gender-select"
                                            value={signerIdentity.gender === '1' || signerIdentity.gender === '2' ? signerIdentity.gender : ''}
                                            onChange={(e) => handleSignerFieldChange('gender', e.target.value || '0')}
                                            className="flex-1 bg-white border border-amber-300 rounded-xl px-3 py-2 text-xs font-bold text-theme-secondary focus:ring-2 focus:ring-amber-400 outline-none"
                                        >
                                            <option value="">{t('profile.genderSelectPlaceholder', { defaultValue: 'Bitte Geschlecht wählen...' })}</option>
                                            <option value="1">{t('profile.genderMale', { defaultValue: 'Männlich' })}</option>
                                            <option value="2">{t('profile.genderFemale', { defaultValue: 'Weiblich' })}</option>
                                        </select>
                                        <Button
                                            size="sm"
                                            onClick={handleSaveGenderToProfile}
                                            disabled={isSavingGender || !hasValidSignerGender}
                                            className="text-xs shrink-0"
                                        >
                                            {isSavingGender ? t('common.loading') : t('voucher.signRequest.saveGenderAndVerify')}
                                        </Button>
                                    </div>
                                </div>
                            )}

                            {voucherData.voucher.requiredSignatures &&
                                Object.keys(voucherData.voucher.requiredSignatures).length > 0 &&
                                requiredSignatureProgress.summary && (
                                    <div
                                        data-testid="sign-request-required-signatures"
                                        className="p-4 bg-sky-50 border border-sky-200 rounded-2xl flex items-start gap-3"
                                    >
                                        <Info size={18} className="text-sky-700 shrink-0 mt-0.5" />
                                        <div className="text-xs text-sky-900 leading-relaxed space-y-1">
                                            <p className="font-bold">
                                                {t(
                                                    'voucher.signRequest.requiredSignaturesTitle',
                                                    'Required signatures for activation',
                                                )}
                                            </p>
                                            <p>{requiredSignatureProgress.summary}</p>
                                            <p className="text-[11px] text-sky-800/90">
                                                {t(
                                                    'voucher.signRequest.requiredSignaturesHint',
                                                    'The voucher only becomes valid once at least these signatures are present.',
                                                )}
                                            </p>
                                        </div>
                                    </div>
                                )}

                            {selectedRole.toLowerCase() === 'guarantor' && (
                                <div className="p-4 bg-amber-50/70 border border-amber-200 rounded-2xl flex items-start gap-3">
                                    <Info size={18} className="text-amber-700 shrink-0 mt-0.5" />
                                    <p className="text-xs font-medium text-amber-900 leading-relaxed">
                                        {t('voucher.signRequest.guarantorHumanHint').replace(/guarantor/gi, (m) => m[0] + '\u200B' + m.slice(1))}
                                    </p>
                                </div>
                            )}

                            {shouldCheckCosignerAnchor && isGuarantorCheckLoading && (
                                <div
                                    data-testid="guarantor-anchor-check-loading"
                                    className="p-4 rounded-2xl border border-theme-subtle bg-theme-subtle/10 flex items-center gap-2.5 text-xs font-semibold text-theme-secondary"
                                >
                                    <ShieldCheck size={16} className="text-theme-primary animate-pulse shrink-0" />
                                    <Advanced
                                        fallback={
                                            <span>{t('voucher.signRequest.guarantorAnchorCheckingSimple', 'Online-Schutz wird geprüft…')}</span>
                                        }
                                    >
                                        <span>{t('voucher.signRequest.guarantorAnchorChecking', 'L2-Anker-Prüfung läuft…')}</span>
                                    </Advanced>
                                </div>
                            )}

                            {shouldCheckCosignerAnchor && !isGuarantorCheckLoading && guarantorCheckError && (
                                <div
                                    data-testid="guarantor-anchor-check-error"
                                    className="p-4 rounded-2xl border border-rose-200 bg-rose-50 text-rose-900 flex items-start gap-2.5 text-xs font-semibold"
                                >
                                    <ShieldAlert size={16} className="text-rose-600 shrink-0 mt-0.5" />
                                    <Advanced
                                        fallback={
                                            <span>{t('voucher.signRequest.guarantorAnchorCheckFailedSimple', 'Online-Schutz-Prüfung fehlgeschlagen. Signieren vorerst gesperrt.')}</span>
                                        }
                                    >
                                        <span>{guarantorCheckError}</span>
                                    </Advanced>
                                </div>
                            )}

                            {shouldCheckCosignerAnchor && guarantorCheck?.required && (
                                <div
                                    data-testid="guarantor-anchor-check"
                                    className={`p-4 rounded-2xl border space-y-2 ${
                                        guarantorCheck.passed
                                            ? 'bg-emerald-50 border-emerald-200 text-emerald-900'
                                            : 'bg-rose-50 border-rose-200 text-rose-900'
                                    }`}
                                >
                                    <div className="flex items-center justify-between gap-2">
                                        <span className="text-xs font-black uppercase tracking-wider flex items-center gap-1.5">
                                            {guarantorCheck.passed ? (
                                                <ShieldCheck size={16} className="text-emerald-600" />
                                            ) : (
                                                <ShieldAlert size={16} className="text-rose-600" />
                                            )}
                                            <Advanced
                                                fallback={t('voucher.signRequest.guarantorAnchorTitleSimple', 'Online protection check')}
                                            >
                                                {t('voucher.signRequest.guarantorAnchorTitle', 'L2 Anchor Verification')}
                                            </Advanced>
                                        </span>
                                        <Advanced>
                                            <span className="text-[11px] font-mono font-bold">
                                                Sybil: {guarantorCheck.sybilIndependentCount}/{guarantorCheck.threshold}
                                            </span>
                                        </Advanced>
                                    </div>
                                    <Advanced
                                        fallback={
                                            <p className="text-[11px] font-medium">
                                                {guarantorCheck.passed
                                                    ? t(
                                                          'voucher.signRequest.guarantorAnchorSimpleOk',
                                                          'Online protection requirements are satisfied.'
                                                      )
                                                    : t(
                                                          'voucher.signRequest.guarantorAnchorSimpleFail',
                                                          'Online protection requirements are incomplete for guarantor signing.'
                                                      )}
                                            </p>
                                        }
                                    >
                                        <div className="flex flex-wrap gap-2 text-[11px]">
                                            <span>Anchor: {guarantorCheck.hasLayer2Anchor ? '✓' : '✕'}</span>
                                            {guarantorCheck.retentionOk !== null && guarantorCheck.retentionOk !== undefined && (
                                                <span>Retention: {guarantorCheck.retentionOk ? '✓' : '✕'}</span>
                                            )}
                                            <span>
                                                {t('voucher.signRequest.serversCount', '{{count}} Services', {
                                                    count: guarantorCheck.serverCount,
                                                })}
                                            </span>
                                        </div>
                                    </Advanced>
                                    {guarantorCheck.passed && guarantorCheck.untrustedServersCount > 0 && (
                                        <div className="mt-2 p-3 rounded-xl bg-amber-50 border border-amber-200 text-amber-900 space-y-2">
                                            <p className="text-[11px] font-semibold">
                                                {t(
                                                    'voucher.signRequest.untrustedServersHint',
                                                    '{{count}} protection services in this voucher are not yet marked as trusted for Sync-Locks.',
                                                    { count: guarantorCheck.untrustedServersCount }
                                                )}
                                            </p>
                                            <Advanced>
                                                <ul className="text-[10px] font-mono space-y-0.5 text-amber-800">
                                                    {guarantorCheck.servers
                                                        .filter((s) => !s.trusted)
                                                        .map((s) => (
                                                            <li key={s.lockPub} className="truncate">
                                                                • {s.writeUrl}
                                                            </li>
                                                        ))}
                                                </ul>
                                            </Advanced>
                                            <Button
                                                type="button"
                                                size="xs"
                                                variant="primary"
                                                disabled={
                                                    isTrustingServers ||
                                                    isSigning ||
                                                    alreadySignedBySelf ||
                                                    !selectedRole ||
                                                    isGuarantorAnchorBlocked ||
                                                    isImpactLoading ||
                                                    (impact !== null &&
                                                        (!impact.isAllowedRole ||
                                                            Boolean(impact.alreadySigned) ||
                                                            Boolean(impact.maxSignaturesReached) ||
                                                            impact.fatalConflicts.length > 0))
                                                }
                                                onClick={() => openSignConfirm('trustAndSign')}
                                            >
                                                {t(
                                                    'voucher.signRequest.trustAndSignBtn',
                                                    'Trust these services & sign'
                                                )}
                                            </Button>
                                        </div>
                                    )}
                                    {guarantorCheck.issues.length > 0 && (
                                        <Advanced>
                                            <ul className="list-disc list-inside text-[11px] font-semibold space-y-0.5">
                                                {guarantorCheck.issues.map((issue) => (
                                                    <li key={issue}>{t(`voucher.signRequest.anchorIssue.${issue}`, issue)}</li>
                                                ))}
                                            </ul>
                                        </Advanced>
                                    )}
                                </div>
                            )}
                        </div>
                    </Card>
                </div>

                {/* Impact Analysis */}
                <Card header={
                    <div className="flex items-center gap-2">
                        <PenTool size={18} className="text-theme-primary" />
                        <span className="font-black text-xs uppercase tracking-widest text-theme-primary">{t('voucher.signRequest.impactEvaluation')}</span>
                    </div>
                }>
                    <div className="min-h-[120px] flex flex-col justify-center">
                        {isImpactLoading ? (
                            <div className="flex flex-col items-center gap-3 animate-pulse">
                                <div className="w-10 h-10 bg-theme-subtle/20 rounded-full border border-theme-subtle/30 flex items-center justify-center">
                                    <ArrowRight className="text-theme-light animate-bounce" size={20} />
                                </div>
                                <p className="text-[10px] font-black uppercase tracking-widest text-theme-light">{t('voucher.signRequest.checkingValidity')}</p>
                            </div>
                        ) : impact ? (
                            <div className="space-y-4">
                                {!impact.isAllowedRole && (
                                    <div className="p-4 bg-rose-50 border border-rose-100 rounded-2xl flex items-start gap-3">
                                        <XCircle size={20} className="text-rose-500 shrink-0" />
                                        <p className="text-sm font-bold text-rose-800">{t('voucher.signRequest.standardViolation')}</p>
                                    </div>
                                )}
                                
                                {impact.fatalConflicts.length > 0 && (
                                    <div className="p-4 bg-rose-50 border border-rose-100 rounded-2xl space-y-2">
                                        <div className="flex items-center gap-2 text-rose-600 font-black text-[10px] uppercase tracking-widest">
                                            <ShieldAlert size={14} /> {t('voucher.signRequest.profileConflicts')}
                                        </div>
                                        <ul className="space-y-1.5">
                                            {impact.fatalConflicts.map((conflict, i) => (
                                                <li key={i} className="text-sm font-bold text-rose-800 flex items-start gap-2">
                                                    <span className="text-rose-400 mt-1.5 flex-shrink-0 w-1 h-1 bg-rose-400 rounded-full"></span>
                                                    {translateRuleMessage(conflict, t)}
                                                </li>
                                            ))}
                                        </ul>
                                    </div>
                                )}

                                {impact.resolvedRules.length > 0 && (
                                    <div className="p-4 bg-emerald-50 border border-emerald-100 rounded-2xl space-y-2">
                                        <div className="flex items-center gap-2 text-emerald-600 font-black text-[10px] uppercase tracking-widest">
                                            <CheckCircle2 size={14} /> {t('voucher.signRequest.rulesFulfilled')}
                                        </div>
                                        <ul className="space-y-1.5">
                                            {impact.resolvedRules.map((rule, i) => (
                                                <li key={i} className="text-sm font-bold text-emerald-800 flex items-start gap-2">
                                                    <span className="text-emerald-400 mt-1.5 flex-shrink-0 w-1 h-1 bg-emerald-400 rounded-full"></span>
                                                    {translateRuleMessage(rule, t)}
                                                </li>
                                            ))}
                                        </ul>
                                    </div>
                                )}

                                {impact.gentleHints.length > 0 && impact.fatalConflicts.length === 0 && (
                                    <div className="space-y-2">
                                        {impact.gentleHints.map((hint, i) => (
                                            <div key={i} className="p-4 bg-blue-50/50 border border-blue-100 rounded-2xl flex items-start gap-3">
                                                <Lightbulb size={20} className="text-blue-500 shrink-0" />
                                                <p className="text-sm font-bold text-blue-800">{translateGentleHint(hint, t)}</p>
                                            </div>
                                        ))}
                                    </div>
                                )}

                                {impact.isAllowedRole && impact.fatalConflicts.length === 0 && impact.resolvedRules.length === 0 && impact.gentleHints.length === 0 && (
                                    <div className="p-4 bg-gray-50 border border-gray-100 rounded-2xl flex items-start gap-3">
                                        <Info size={20} className="text-gray-400 shrink-0" />
                                        <p className="text-sm font-bold text-gray-600">{t('voucher.signRequest.signatureValid')}</p>
                                    </div>
                                )}
                            </div>
                        ) : selectedRole ? (
                            <div className="text-center py-4">
                                <p className="text-sm font-bold text-theme-light italic">{t('voucher.signRequest.impactUnavailable')}</p>
                            </div>
                        ) : (
                            <div className="text-center py-4">
                                <p className="text-sm font-bold text-theme-light/60 italic">{t('voucher.signRequest.selectRoleForImpact')}</p>
                            </div>
                        )}
                    </div>
                </Card>

                <div className="flex flex-col gap-4">
                    <Button
                        size="lg"
                        onClick={() => openSignConfirm('sign')}
                        disabled={
                            !selectedRole ||
                            isSigning ||
                            isTrustingServers ||
                            alreadySignedBySelf ||
                            isGuarantorAnchorBlocked ||
                            (impact !== null &&
                                (!impact.isAllowedRole ||
                                    Boolean(impact.alreadySigned) ||
                                    Boolean(impact.maxSignaturesReached) ||
                                    impact.fatalConflicts.length > 0))
                        }
                        className="w-full py-5 rounded-3xl shadow-premium-lg text-lg gap-3 disabled:opacity-30 disabled:grayscale transition-all"
                    >
                        {isSigning ? <ShieldCheck className="animate-pulse" size={24} /> : <PenTool size={24} />}
                        {isSigning ? t('voucher.signRequest.signing') : t('voucher.signRequest.signNow')}
                    </Button>
                    <p className="text-[10px] font-bold text-theme-light text-center flex items-center justify-center gap-2">
                        <Lock size={12} />
                        {t('voucher.signRequest.localSignatureNotice')}
                    </p>
                </div>
            </div>
            <SignConfirmModal
                snapshot={signConfirmSnapshot}
                onConfirm={() => {
                    void handleConfirmSign();
                }}
                onCancel={() => setSignConfirmSnapshot(null)}
            />
        </PageLayout>
    );
}
