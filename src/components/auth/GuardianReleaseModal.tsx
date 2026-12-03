// src/components/GuardianReleaseModal.tsx
import React, { useState, useEffect, useCallback, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { ModalShell } from '../ui/ModalShell';
import { QrScannerModal } from '../ui/QrScannerModal';
import { QrCodeDisplay } from '../ui/QrCodeDisplay';
import { CopyButton } from '../ui/CopyButton';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { AlertBanner } from '../ui/AlertBanner';
import { useOptionalSession } from '../../context/SessionContext';
import { recoveryService } from '../../services/recoveryService';
import { postService } from '../../services/postService';
import { GuardianRecoveryRequestInspectionDto, ApproveGuardianRecoveryResultDto } from '../../types';
import { copyToClipboard } from '../../utils/clipboard';
import { extractUserIdPrefix } from '../../utils/userIdHelper';
import { translateError } from '../../utils/errorHelper';
import { openFileAsBytes, saveBytesToFile } from '../../utils/fileIo';
import {
    CheckCircle2,
    Copy,
    AlertTriangle,
    KeyRound,
    UserCheck,
    Clock,
    RefreshCw,
    QrCode,
    Upload,
} from 'lucide-react';

interface GuardianReleaseModalProps {
    isOpen: boolean;
    onClose: () => void;
    initialRequestUri?: string;
    initialOwnerDid?: string;
}

export const GuardianReleaseModal: React.FC<GuardianReleaseModalProps> = ({
    isOpen,
    onClose,
    initialRequestUri,
    initialOwnerDid,
}) => {
    const { t } = useTranslation();
    const session = useOptionalSession();
    const [requestUri, setRequestUri] = useState<string>(initialRequestUri || '');
    const [isQrScannerOpen, setIsQrScannerOpen] = useState<boolean>(false);
    const [password, setPassword] = useState<string>('');
    const [selectedOwnerDid, setSelectedOwnerDid] = useState<string>(initialOwnerDid || '');
    const [inspection, setInspection] = useState<GuardianRecoveryRequestInspectionDto | null>(null);
    const [approvalResult, setApprovalResult] = useState<ApproveGuardianRecoveryResultDto | null>(null);

    const [isInspecting, setIsInspecting] = useState<boolean>(false);
    const [isSyncingInbox, setIsSyncingInbox] = useState<boolean>(false);
    const [isImportingPackage, setIsImportingPackage] = useState<boolean>(false);
    const [packageImportedHint, setPackageImportedHint] = useState<string>('');
    const [isApproving, setIsApproving] = useState<boolean>(false);
    const [errorMsg, setErrorMsg] = useState<string>('');
    const [copied, setCopied] = useState<boolean>(false);
    const [copiedReplyChat, setCopiedReplyChat] = useState<boolean>(false);
    const openCycleRef = useRef(0);
    const inspectSeqRef = useRef(0);
    const approveSeqRef = useRef(0);

    const inspectUri = useCallback(async (uriToInspect: string, promptIfLocked: boolean = false) => {
        if (!uriToInspect.trim()) return;
        const cycle = openCycleRef.current;
        const seq = ++inspectSeqRef.current;
        const isCurrent = () => openCycleRef.current === cycle && inspectSeqRef.current === seq;
        setIsInspecting(true);
        setErrorMsg('');

        try {
            const dto = promptIfLocked && session?.protectAction
                ? await session.protectAction(async (pwd) => {
                      return await recoveryService.inspectGuardianRecoveryRequest(
                          uriToInspect,
                          pwd || undefined
                      );
                  })
                : await recoveryService.inspectGuardianRecoveryRequest(uriToInspect);
            if (!isCurrent() || !dto) return;
            setInspection(dto);
            const wards = dto.wards || [];
            if (wards.length === 1) {
                setSelectedOwnerDid(wards[0].ownerDid);
            } else if (wards.length > 1) {
                const matchedWard = initialOwnerDid
                    ? wards.find((w) => w.ownerDid.trim() === initialOwnerDid.trim())
                    : undefined;
                if (matchedWard) {
                    setSelectedOwnerDid(matchedWard.ownerDid);
                } else if (dto.nameHint && dto.nameHint.trim().length >= 2) {
                    const hint = dto.nameHint.trim().toLowerCase();
                    const matches = wards.filter((w) =>
                        w.ownerDisplayName.toLowerCase().includes(hint)
                    );
                    setSelectedOwnerDid(matches.length === 1 ? matches[0].ownerDid : '');
                } else {
                    setSelectedOwnerDid('');
                }
            } else {
                setSelectedOwnerDid('');
            }
        } catch (err) {
            if (!isCurrent()) return;
            setErrorMsg(translateError(err, t));
        } finally {
            if (isCurrent()) {
                setIsInspecting(false);
            }
        }
    }, [initialOwnerDid, session, t]);

    const inspectUriRef = useRef(inspectUri);
    inspectUriRef.current = inspectUri;

    useEffect(() => {
        openCycleRef.current += 1;
        inspectSeqRef.current += 1;
        approveSeqRef.current += 1;
        if (!isOpen) {
            setRequestUri('');
            setPassword('');
            setSelectedOwnerDid('');
            setInspection(null);
            setApprovalResult(null);
            setIsInspecting(false);
            setIsSyncingInbox(false);
            setIsImportingPackage(false);
            setPackageImportedHint('');
            setIsApproving(false);
            setErrorMsg('');
            setCopied(false);
            setCopiedReplyChat(false);
            return;
        }

        const uri = initialRequestUri || '';
        setRequestUri(uri);
        setPassword('');
        setSelectedOwnerDid(initialOwnerDid || '');
        setInspection(null);
        setApprovalResult(null);
        setIsInspecting(false);
        setIsSyncingInbox(false);
        setIsApproving(false);
        setErrorMsg('');
        setCopied(false);
        setCopiedReplyChat(false);

        if (uri.toLowerCase().includes('humoco://recovery-req?')) {
            inspectUriRef.current(uri, true);
        }
    }, [isOpen, initialRequestUri, initialOwnerDid]);

    const handleApprove = async (e: React.FormEvent) => {
        e.preventDefault();
        if (!requestUri || !selectedOwnerDid || !password || isApproving) return;

        const cycle = openCycleRef.current;
        const seq = ++approveSeqRef.current;
        const isCurrent = () => openCycleRef.current === cycle && approveSeqRef.current === seq;
        setIsApproving(true);
        setErrorMsg('');

        try {
            const res = await recoveryService.approveGuardianRecoveryRequest(
                requestUri,
                selectedOwnerDid,
                password
            );
            if (!isCurrent()) return;
            setApprovalResult(res);
        } catch (err) {
            if (!isCurrent()) return;
            setErrorMsg(translateError(err, t));
        } finally {
            if (isCurrent()) {
                setIsApproving(false);
            }
        }
    };

    const handleCopy = async () => {
        if (!approvalResult?.replyUri) return;
        await copyToClipboard(approvalResult.replyUri);
        setCopied(true);
        setTimeout(() => setCopied(false), 3000);
    };

    const handleCopyReplyChatMessage = async () => {
        if (!approvalResult?.replyUri) return;
        const msg = t('backup.replyChatTemplate', {
            replyUri: approvalResult.replyUri,
        });
        await copyToClipboard(msg);
        setCopiedReplyChat(true);
        setTimeout(() => setCopiedReplyChat(false), 3000);
    };

    const handleSyncInboxForWards = async () => {
        setIsSyncingInbox(true);
        setErrorMsg('');
        try {
            if (session?.protectAction) {
                await session.protectAction(async (pwd) => {
                    await postService.syncPostChannels(undefined, pwd || undefined);
                });
            } else {
                await postService.syncPostChannels();
            }
            if (requestUri.trim()) {
                await inspectUri(requestUri);
            }
        } catch (err) {
            setErrorMsg(translateError(err, t));
        } finally {
            setIsSyncingInbox(false);
        }
    };

    const handleImportWardPackage = async () => {
        setIsImportingPackage(true);
        setErrorMsg('');
        setPackageImportedHint('');
        try {
            const file = await openFileAsBytes({
                filters: [
                    {
                        name: t('transfer.importFile.recoveryFilter', {
                            defaultValue: 'Wiederherstellungs-Paket (.hmcrec)',
                        }),
                        extensions: ['hmcrec'],
                    },
                ],
                protectAction: session?.protectAction,
            });
            if (!file) return;
            if (!session?.protectAction) {
                setErrorMsg(t('auth.unlockFullAccess'));
                return;
            }
            const imported = await session.protectAction(
                async (pwd) => {
                    return await recoveryService.importRecoveryPackage(
                        file.bytes,
                        pwd || undefined,
                    );
                },
                { requireFullAccess: true },
            );
            if (!imported) return;
            if (imported.ackPackageBytes && imported.ackPackageBytes.length > 0) {
                await saveBytesToFile(imported.ackPackageBytes, {
                    defaultFilename: imported.suggestedAckFilename || 'recovery_ack.hmcrec',
                    filters: [
                        {
                            name: t('transfer.importFile.recoveryFilter', {
                                defaultValue: 'Wiederherstellungs-Paket (.hmcrec)',
                            }),
                            extensions: ['hmcrec'],
                        },
                    ],
                    protectAction: session?.protectAction,
                });
            }
            setPackageImportedHint(
                imported.kind === 'guardian_ack'
                    ? t('backup.recoveryAckImportedDesc', {
                          confirmed: imported.confirmedCount ?? 0,
                          threshold: imported.requiredThreshold ?? 0,
                      })
                    : t('backup.recoveryShareImportedDesc', {
                          name: imported.ownerName || imported.ownerDid || '',
                      }),
            );
            if (requestUri.trim()) {
                await inspectUri(requestUri, true);
            }
        } catch (err) {
            setErrorMsg(translateError(err, t));
        } finally {
            setIsImportingPackage(false);
        }
    };

    if (!isOpen) return null;

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={onClose}
            title={t('backup.releaseModalTitle')}
        >
            <div className="space-y-6">
                {errorMsg && (
                    <AlertBanner
                        variant="error"
                        onDismiss={() => setErrorMsg('')}
                    >
                        {errorMsg}
                    </AlertBanner>
                )}

                {/* State A: Result Screen */}
                {approvalResult ? (
                    <div className="space-y-5 animate-in fade-in duration-300">
                        <div className="p-4 bg-emerald-500/10 border border-emerald-500/20 rounded-2xl flex items-center gap-3">
                            <CheckCircle2 size={24} className="text-emerald-500 shrink-0" />
                            <div>
                                <h4 className="text-xs font-bold text-emerald-800">
                                    {t('backup.releaseSuccessTitle')}
                                </h4>
                                <p className="text-xs text-theme-secondary mt-0.5 font-medium">
                                    {t('backup.releaseSuccessDesc')}
                                </p>
                            </div>
                        </div>

                        {approvalResult.sasCode && (
                            <div className="p-3.5 bg-theme-primary/10 border border-theme-primary/20 rounded-2xl text-center space-y-1">
                                <span className="text-[11px] font-bold text-theme-light uppercase tracking-wider block">
                                    {t('backup.releaseSasCodeLabel')}
                                </span>
                                <div className="flex items-center justify-center gap-2">
                                    <p className="text-2xl font-black tracking-widest text-theme-primary font-mono">
                                        {approvalResult.sasCode}
                                    </p>
                                    <CopyButton
                                        value={approvalResult.sasCode}
                                        size="xs"
                                        title={t('common.copy', 'Kopieren')}
                                    />
                                </div>
                            </div>
                        )}

                        <div className="flex justify-center">
                            <QrCodeDisplay
                                svg={approvalResult.replyQrSvg}
                                value={approvalResult.replyUri}
                                size={256}
                                ariaLabel={t('backup.releaseSuccessTitle')}
                                qrTestId="guardian-reply-qr"
                            />
                        </div>

                        <div className="space-y-2">
                            <Input
                                readOnly
                                value={approvalResult.replyUri}
                                className="text-xs font-mono select-all"
                            />
                            <div className="flex flex-col sm:flex-row gap-2">
                                <Button
                                    type="button"
                                    variant="primary"
                                    data-testid="copy-reply-chat-msg-btn"
                                    onClick={handleCopyReplyChatMessage}
                                    className="flex-1 flex items-center justify-center gap-2"
                                >
                                    <Copy size={16} />
                                    {copiedReplyChat
                                        ? t('backup.replyChatMessageCopied')
                                        : t('backup.copyReplyChatMessage')}
                                </Button>
                                <Button
                                    type="button"
                                    variant="secondary"
                                    onClick={handleCopy}
                                    className="flex-1 flex items-center justify-center gap-2"
                                >
                                    <Copy size={16} />
                                    {copied ? t('backup.replyLinkCopied') : t('backup.copyReplyLink')}
                                </Button>
                            </div>
                        </div>

                        <div className="p-3 bg-bg-app/60 border border-theme-subtle rounded-xl space-y-1 text-xs text-theme-secondary">
                            <p className="font-bold">{t('backup.releaseNextStepsTitle', 'So gibst du die Freigabe zurück:')}</p>
                            <ol className="list-decimal list-inside space-y-0.5 text-[11px] text-theme-light">
                                <li>{t('backup.releaseNextStep1')}</li>
                                <li>{t('backup.releaseNextStep2', 'Klicke auf „Chat-Nachricht kopieren“ oder lasse den QR-Code direkt scannen.')}</li>
                                <li>{t('backup.releaseNextStep3', 'Sende die Nachricht zurück – der Schutz gilt, sobald genügend Vertrauenskontakte geantwortet haben.')}</li>
                            </ol>
                        </div>

                        <div className="flex justify-end pt-2">
                            <Button type="button" variant="outline" onClick={onClose}>
                                {t('common.close')}
                            </Button>
                        </div>
                    </div>
                ) : (
                    /* State B: Input & Confirmation Form */
                    <form onSubmit={handleApprove} className="space-y-5">
                        {/* Request URI input if not already loaded */}
                        {!inspection && (
                            <div className="space-y-2">
                                <label className="text-xs font-bold text-theme-secondary uppercase tracking-wider block">
                                    {t('backup.pasteRequestLinkLabel')}
                                </label>
                                <div className="flex flex-wrap gap-2">
                                    <div className="flex-1 min-w-[180px]">
                                        <Input
                                            type="text"
                                            data-testid="guardian-request-uri-input"
                                            value={requestUri}
                                            onChange={(e) => setRequestUri(e.target.value)}
                                            placeholder="humoco://recovery-req?v=1&..."
                                            className="text-xs font-mono"
                                        />
                                    </div>
                                    <Button
                                        type="button"
                                        variant="outline"
                                        data-testid="guardian-scan-request-qr-btn"
                                        onClick={() => setIsQrScannerOpen(true)}
                                        title={t('common.scanQrCode')}
                                        className="shrink-0 gap-1.5"
                                    >
                                        <QrCode size={15} />
                                        <span className="hidden sm:inline">{t('common.scanQrCode')}</span>
                                    </Button>
                                    <Button
                                        type="button"
                                        variant="secondary"
                                        data-testid="guardian-inspect-request-btn"
                                        disabled={!requestUri.trim() || isInspecting}
                                        onClick={() => void inspectUri(requestUri, true)}
                                    >
                                        {isInspecting ? t('common.loading') : t('backup.inspectRequestButton')}
                                    </Button>
                                </div>
                                <p className="text-[11px] text-theme-light">
                                    {t('backup.pasteRequestChatHint')}
                                </p>
                            </div>
                        )}

                        {inspection && (
                            <div className="space-y-4">
                                {/* 6-Digit Verification Code display */}
                                <div className="p-4 bg-theme-primary/10 border border-theme-primary/20 rounded-2xl text-center space-y-1">
                                    <span className="text-xs font-bold text-theme-light uppercase tracking-wider block">
                                        {t('backup.releaseSasCodeLabel')}
                                    </span>
                                    <div className="flex items-center justify-center gap-2">
                                        <p className="text-3xl font-black tracking-widest text-theme-primary font-mono">
                                            {inspection.sasCode}
                                        </p>
                                        <CopyButton
                                            value={inspection.sasCode}
                                            size="xs"
                                            title={t('common.copy', 'Kopieren')}
                                        />
                                    </div>
                                </div>

                                {/* Warning */}
                                <div className="p-3 bg-rose-500/10 border border-rose-500/20 rounded-xl flex items-start gap-2.5">
                                    <AlertTriangle className="text-rose-500 shrink-0 mt-0.5" size={16} />
                                    <p className="text-xs text-theme-secondary font-medium">
                                        {t('backup.releaseSasWarning')}
                                    </p>
                                </div>

                                {/* Stale 48h warning (only if actually > 48h old) */}
                                {inspection.isStale48h && (
                                    <div className="p-3 bg-amber-500/10 border border-amber-500/20 rounded-xl flex items-start gap-2.5">
                                        <Clock className="text-amber-500 shrink-0 mt-0.5" size={16} />
                                        <p className="text-xs text-theme-secondary font-medium">
                                            {t('backup.releaseStale48hWarning')}
                                        </p>
                                    </div>
                                )}

                                {/* Empty vault fallback */}
                                {(!inspection.wards || inspection.wards.length === 0) && (
                                    <AlertBanner
                                        variant="warning"
                                        data-testid="guardian-no-wards-banner"
                                        action={
                                            <div className="flex flex-wrap gap-2">
                                                <Button
                                                    type="button"
                                                    variant="secondary"
                                                    size="xs"
                                                    data-testid="sync-inbox-for-ward-btn"
                                                    disabled={isSyncingInbox || isInspecting || isImportingPackage}
                                                    onClick={() => void handleSyncInboxForWards()}
                                                >
                                                    <RefreshCw
                                                        size={12}
                                                        className={`mr-1 ${isSyncingInbox ? 'animate-spin' : ''}`}
                                                    />
                                                    {t('backup.syncInboxNowButton')}
                                                </Button>
                                                <Button
                                                    type="button"
                                                    variant="outline"
                                                    size="xs"
                                                    data-testid="import-recovery-package-in-release-btn"
                                                    disabled={isSyncingInbox || isInspecting || isImportingPackage}
                                                    onClick={() => void handleImportWardPackage()}
                                                >
                                                    <Upload size={12} className="mr-1" />
                                                    {t('backup.importRecoveryShareFileButton')}
                                                </Button>
                                            </div>
                                        }
                                    >
                                        {packageImportedHint || t('backup.noWardsInVaultHint')}
                                    </AlertBanner>
                                )}

                                {/* Ward Selector if multiple */}
                                {inspection.wards && inspection.wards.length > 1 && (
                                    <div className="space-y-1.5">
                                        <label className="text-xs font-bold text-theme-secondary uppercase tracking-wider block">
                                            {t('backup.selectWardLabel')}
                                        </label>
                                        <select
                                            data-testid="guardian-ward-select"
                                            value={selectedOwnerDid}
                                            onChange={(e) => setSelectedOwnerDid(e.target.value)}
                                            className="w-full text-xs font-bold bg-bg-surface border border-theme-subtle rounded-lg p-2.5 text-theme-secondary"
                                        >
                                            <option value="">
                                                {t('backup.selectWardPlaceholder')}
                                            </option>
                                            {inspection.wards.map((ward) => {
                                                const pfx = extractUserIdPrefix(ward.ownerDid);
                                                return (
                                                    <option key={ward.ownerDid} value={ward.ownerDid}>
                                                        {pfx
                                                            ? `${ward.ownerDisplayName} [${pfx}] (${ward.thresholdM}/${ward.totalN})`
                                                            : `${ward.ownerDisplayName} (${ward.thresholdM}/${ward.totalN})`}
                                                    </option>
                                                );
                                            })}
                                        </select>
                                    </div>
                                )}

                                {inspection.wards && inspection.wards.length === 1 && (
                                    <div className="p-3 bg-bg-app rounded-xl border border-theme-subtle flex items-center justify-between gap-2 text-xs">
                                        <div className="flex items-center gap-2 min-w-0">
                                            <span className="font-bold text-theme-secondary truncate">
                                                {inspection.wards[0].ownerDisplayName}
                                            </span>
                                            {extractUserIdPrefix(inspection.wards[0].ownerDid) && (
                                                <span
                                                    data-testid="guardian-ward-prefix-badge"
                                                    className="px-2 py-0.5 rounded-full text-[10px] font-bold bg-indigo-50 text-indigo-700 border border-indigo-200 font-mono shrink-0"
                                                >
                                                    {extractUserIdPrefix(inspection.wards[0].ownerDid)}
                                                </span>
                                            )}
                                        </div>
                                        <span className="text-theme-light shrink-0">
                                            {t('backup.wardThresholdInfo', {
                                                threshold: inspection.wards[0].thresholdM,
                                                total: inspection.wards[0].totalN,
                                            })}
                                        </span>
                                    </div>
                                )}

                                {inspection.wards && inspection.wards.length > 0 && (
                                    <div className="flex justify-end">
                                        <Button
                                            type="button"
                                            variant="outline"
                                            size="xs"
                                            data-testid="sync-inbox-for-ward-btn"
                                            disabled={isSyncingInbox || isInspecting}
                                            onClick={() => void handleSyncInboxForWards()}
                                        >
                                            <RefreshCw
                                                size={12}
                                                className={`mr-1 ${isSyncingInbox ? 'animate-spin' : ''}`}
                                            />
                                            {t('backup.syncInboxNowButton')}
                                        </Button>
                                    </div>
                                )}

                                {/* Password Input */}
                                <div className="space-y-1.5">
                                    <label className="text-xs font-bold text-theme-secondary uppercase tracking-wider flex items-center gap-1.5">
                                        <KeyRound size={15} className="text-theme-primary" />
                                        {t('profile.accessPassword')}
                                    </label>
                                    <Input
                                        type="password"
                                        showToggle
                                        value={password}
                                        onChange={(e) => setPassword(e.target.value)}
                                        placeholder={t('auth.enterAccessPassword')}
                                        className="text-xs"
                                    />
                                </div>

                                <div className="flex justify-end gap-3 pt-3">
                                    <Button
                                        type="button"
                                        variant="outline"
                                        onClick={onClose}
                                        disabled={isApproving}
                                    >
                                        {t('common.cancel')}
                                    </Button>
                                    <Button
                                        type="submit"
                                        variant="primary"
                                        data-testid="guardian-release-approve-btn"
                                        disabled={!password || !selectedOwnerDid || isApproving}
                                        className="flex items-center gap-2"
                                    >
                                        <UserCheck size={16} />
                                        {isApproving
                                            ? t('common.loading')
                                            : t('backup.releaseApproveButton')}
                                    </Button>
                                </div>
                            </div>
                        )}
                    </form>
                )}
            </div>

            <QrScannerModal
                isOpen={isQrScannerOpen}
                onClose={() => setIsQrScannerOpen(false)}
                onScan={(decoded) => {
                    setRequestUri(decoded);
                    void inspectUri(decoded, true);
                }}
            />
        </ModalShell>
    );
};
