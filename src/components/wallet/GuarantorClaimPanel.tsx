// src/components/wallet/GuarantorClaimPanel.tsx
import { useState, useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { X, AlertTriangle, Save, RefreshCw } from 'lucide-react';
import { voucherService } from '../../services/voucherService';
import { backupService } from '../../services/backupService';
import { protectCommandOptions } from '../../services/commandPolicy';
import { saveBytesToFile, type ProtectActionFn } from '../../utils/fileIo';
import { translateError } from '../../utils/errorHelper';
import { evaluateWalletSyncAlert } from '../../utils/walletSyncAlert';
import { notifySyncStatusUpdated } from '../../utils/syncEvents';
import { Button } from '../ui/Button';
import { Card } from '../ui/Card';
import { ConfirmationModal } from '../ui/ConfirmationModal';
import { ConfirmSummaryList, ConfirmSummaryRow } from '../ui/ConfirmSummary';
import type {
    AppConfigDto,
    ClaimBundleDto,
    VoucherDetails,
    VoucherSignature,
} from '../../types';

interface GuarantorClaimPanelProps {
    details: VoucherDetails;
    guarantorSignatures: VoucherSignature[];
    allowPartialTransfers: boolean;
    config: AppConfigDto | null;
    protectAction: ProtectActionFn;
    findMatchingStandardToml: () => Promise<string>;
    onClose: () => void;
    onFeedback: (feedback: { type: 'success' | 'error'; msg: string } | null) => void;
    onRefreshDetails: () => Promise<void>;
}

export function GuarantorClaimPanel({
    details,
    guarantorSignatures,
    allowPartialTransfers,
    config,
    protectAction,
    findMatchingStandardToml,
    onClose,
    onFeedback,
    onRefreshDetails,
}: GuarantorClaimPanelProps) {
    const { t } = useTranslation();
    const voucher = details.voucher;
    const [selectedGuarantorId, setSelectedGuarantorId] = useState(
        () => guarantorSignatures[0]?.signerId || '',
    );
    const [claimAmount, setClaimAmount] = useState(
        () => details.currentAmount ?? voucher.nominalValue.amount,
    );
    const [isClaimingGuarantor, setIsClaimingGuarantor] = useState(false);
    const [showConfirm, setShowConfirm] = useState(false);
    const [pendingBundle, setPendingBundle] = useState<ClaimBundleDto | null>(null);
    const [saveRequiredWarning, setSaveRequiredWarning] = useState(false);
    const [isReconcilingL2, setIsReconcilingL2] = useState(false);
    const [reconciledLocally, setReconciledLocally] = useState(false);

    const syncAlertSummary = evaluateWalletSyncAlert(config?.lifecycle, t);
    const isSpendBlocked = syncAlertSummary.isSpendBlocked && !reconciledLocally;
    const needsL2Reconcile = syncAlertSummary.needsL2Reconcile && !reconciledLocally;

    useEffect(() => {
        if (!selectedGuarantorId && guarantorSignatures.length > 0) {
            setSelectedGuarantorId(guarantorSignatures[0].signerId);
        }
    }, [guarantorSignatures, selectedGuarantorId]);

    useEffect(() => {
        setClaimAmount(details.currentAmount ?? voucher.nominalValue.amount);
    }, [details.localInstanceId, details.currentAmount, voucher.nominalValue.amount]);

    const formatSignerLabel = (sig?: VoucherSignature, fallbackIndex?: number) => {
        if (!sig) return '';
        const fullName = `${sig.details?.firstName || ''} ${sig.details?.lastName || ''}`.trim();
        if (fullName) return fullName;
        const orgOrCommunity = (sig.details?.organization || sig.details?.community || '').trim();
        if (orgOrCommunity) return orgOrCommunity;
        return fallbackIndex !== undefined
            ? `${t('voucher.role.guarantor', 'Bürge')} #${fallbackIndex + 1}`
            : t('voucher.role.guarantor', 'Bürge');
    };

    const selectedIndex = guarantorSignatures.findIndex(
        (s) => s.signerId === (selectedGuarantorId || guarantorSignatures[0]?.signerId),
    );
    const selectedSigner = selectedIndex >= 0 ? guarantorSignatures[selectedIndex] : undefined;
    const normalizedAmount = (claimAmount.trim() || (details.currentAmount ?? voucher.nominalValue.amount)).replace(',', '.');

    const handleSavePendingBundle = async () => {
        if (!pendingBundle) return;
        const saved = await saveBytesToFile(pendingBundle.bundleData, {
            defaultFilename: `claim-${voucher.voucherId.slice(0, 8)}.hmcbundle`,
            filters: [
                { name: t('voucher.export.allFiles'), extensions: ['hmcbundle', '*'] },
            ],
            uiPreferences: config?.uiPreferences,
            protectAction,
        });
        if (saved) {
            setPendingBundle(null);
            setSaveRequiredWarning(false);
            await onRefreshDetails();
            onFeedback({ type: 'success', msg: t('voucher.claimBundleSaved') });
            onClose();
        }
    };

    const handleReconcileL2 = async () => {
        setIsReconcilingL2(true);
        onFeedback(null);
        try {
            await protectAction(async (pwd) => {
                const res = await backupService.reconcileRestoredWalletL2(pwd || undefined);
                notifySyncStatusUpdated();
                if (!res.pendingRestoreL2Reconciliation) {
                    setReconciledLocally(true);
                    await onRefreshDetails();
                } else {
                    onFeedback({
                        type: 'error',
                        msg: t(
                            'transfer.pendingL2ReconciliationStillBlocked',
                            'Der Online-Sicherheitsabgleich konnte die Sperre noch nicht aufheben, da ungesicherte Offline-Gutscheine oder ein Konflikt vorliegen. Bitte stelle zuerst die aktuellste Sicherung wieder her.',
                        ),
                    });
                }
            }, protectCommandOptions('reconcile_restored_wallet_l2'));
        } catch (err) {
            onFeedback({ type: 'error', msg: translateError(err, t) });
        } finally {
            setIsReconcilingL2(false);
        }
    };

    const handleCreateGuarantorClaim = async () => {
        const targetGuarantor = selectedGuarantorId || guarantorSignatures[0]?.signerId;
        if (!targetGuarantor || isSpendBlocked) return;

        setShowConfirm(false);
        setIsClaimingGuarantor(true);
        setSaveRequiredWarning(false);
        onFeedback(null);
        try {
            const standardToml = await findMatchingStandardToml();
            const bundleRes = await protectAction(async (pwd) => {
                return await voucherService.createGuarantorClaimBundle({
                    localInstanceId: details.localInstanceId,
                    guarantorId: targetGuarantor,
                    amount: normalizedAmount,
                    standardToml,
                    notes: t('voucher.claimNoteDefault'),
                    depositToPost: true,
                    password: pwd || null,
                });
            });
            const res = bundleRes;
            const postRes = bundleRes?.postDeposit ?? null;
            if (res) {
                const deliveredToPost = postRes?.recipientDepositedTo ?? 0;
                if (deliveredToPost > 0) {
                    setPendingBundle(null);
                    await onRefreshDetails();
                    onFeedback({
                        type: 'success',
                        msg: t('voucher.claimSentViaPostOnly', { count: deliveredToPost }),
                    });
                    onClose();
                    return;
                }
                setPendingBundle(res);
                const saved = await saveBytesToFile(res.bundleData, {
                    defaultFilename: `claim-${voucher.voucherId.slice(0, 8)}.hmcbundle`,
                    filters: [
                        { name: t('voucher.export.allFiles'), extensions: ['hmcbundle', '*'] },
                    ],
                    uiPreferences: config?.uiPreferences,
                    protectAction,
                });
                if (saved) {
                    setPendingBundle(null);
                    await onRefreshDetails();
                    onFeedback({ type: 'success', msg: t('voucher.claimBundleSaved') });
                    onClose();
                } else {
                    setSaveRequiredWarning(true);
                    onFeedback({ type: 'error', msg: t('voucher.claimSaveRequiredWarning') });
                }
            }
        } catch (e) {
            onFeedback({ type: 'error', msg: translateError(e, t) });
        } finally {
            setIsClaimingGuarantor(false);
        }
    };

    return (
        <Card className="p-5 sm:p-6 border border-amber-200 bg-amber-50/50 shadow-premium">
            <div className="space-y-4">
                <div className="flex items-start justify-between gap-2">
                    <div>
                        <h3 className="text-sm font-black text-amber-950 uppercase tracking-wider">
                            {t('voucher.claimAtGuarantorTitle')}
                        </h3>
                        <p className="text-xs text-amber-900/80 mt-0.5">
                            {t('voucher.claimAtGuarantorDesc')}
                        </p>
                    </div>
                    <button
                        type="button"
                        onClick={onClose}
                        className="p-1 text-amber-800 hover:bg-amber-100 rounded-lg"
                        aria-label={t('common.close')}
                    >
                        <X size={16} />
                    </button>
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <div>
                        <label className="block text-[10px] font-bold uppercase text-amber-950 mb-1">
                            {t('voucher.claimGuarantorSelectLabel')}
                        </label>
                        <select
                            value={selectedGuarantorId || guarantorSignatures[0]?.signerId || ''}
                            onChange={(e) => setSelectedGuarantorId(e.target.value)}
                            className="w-full px-3 py-2 text-xs font-medium rounded-xl border border-amber-300 bg-white"
                        >
                            {guarantorSignatures.map((sig, idx) => (
                                <option key={sig.signerId} value={sig.signerId}>
                                    {formatSignerLabel(sig, idx)}
                                </option>
                            ))}
                        </select>
                    </div>
                    <div>
                        <label className="block text-[10px] font-bold uppercase text-amber-950 mb-1">
                            {t('voucher.claimAmountLabel')} ({details.displayCurrency})
                        </label>
                        <input
                            type="text"
                            data-testid="guarantor-claim-amount-input"
                            value={claimAmount}
                            onChange={(e) => setClaimAmount(e.target.value)}
                            disabled={!allowPartialTransfers}
                            className="w-full px-3 py-2 text-xs font-bold rounded-xl border border-amber-300 bg-white disabled:opacity-70"
                        />
                    </div>
                </div>
                {isSpendBlocked && (
                    <div
                        className={`p-3 rounded-xl border text-xs space-y-2 ${
                            syncAlertSummary.isForkDetected
                                ? 'bg-rose-50 border-rose-300 text-rose-950'
                                : 'bg-amber-100/80 border-amber-300 text-amber-950'
                        }`}
                    >
                        <div
                            className={`flex items-center gap-2 font-bold ${
                                syncAlertSummary.isForkDetected ? 'text-rose-900' : 'text-amber-900'
                            }`}
                        >
                            <AlertTriangle size={15} className="shrink-0" />
                            <span>{syncAlertSummary.title}</span>
                        </div>
                        <p className="leading-relaxed">{syncAlertSummary.description}</p>
                        {needsL2Reconcile && (
                            <Button
                                type="button"
                                variant="secondary"
                                size="sm"
                                disabled={isReconcilingL2}
                                onClick={handleReconcileL2}
                                className="w-full"
                            >
                                <RefreshCw
                                    size={14}
                                    className={isReconcilingL2 ? 'animate-spin mr-2' : 'mr-2'}
                                />
                                {isReconcilingL2
                                    ? t('profile.backupRestoreReconcilingL2')
                                    : t('profile.backupRestoreReconcileL2Btn')}
                            </Button>
                        )}
                    </div>
                )}
                {saveRequiredWarning && pendingBundle && (
                    <div className="p-3 rounded-xl border border-rose-300 bg-rose-50 text-xs text-rose-900 flex flex-col sm:flex-row sm:items-center justify-between gap-2">
                        <div className="flex items-start gap-2">
                            <AlertTriangle size={15} className="shrink-0 mt-0.5 text-rose-600" />
                            <span>{t('voucher.claimSaveRequiredWarning')}</span>
                        </div>
                        <Button
                            type="button"
                            size="sm"
                            variant="primary"
                            onClick={handleSavePendingBundle}
                            className="shrink-0 gap-1.5"
                        >
                            <Save size={14} />
                            {t('voucher.claimSaveAgainBtn')}
                        </Button>
                    </div>
                )}
                <div className="flex justify-end gap-2">
                    <Button type="button" size="sm" variant="secondary" onClick={onClose}>
                        {t('common.cancel')}
                    </Button>
                    {!pendingBundle && (
                        <Button
                            type="button"
                            size="sm"
                            onClick={() => setShowConfirm(true)}
                            disabled={isClaimingGuarantor || isSpendBlocked}
                        >
                            {isClaimingGuarantor ? t('common.saving') : t('voucher.claimExportBtn')}
                        </Button>
                    )}
                </div>
            </div>
            <ConfirmationModal
                isOpen={showConfirm}
                title={t('voucher.claimConfirmTitle')}
                confirmVariant="danger"
                description={t('voucher.claimConfirmDesc', {
                    amount: `${normalizedAmount} ${details.displayCurrency}`,
                    guarantor: formatSignerLabel(selectedSigner, selectedIndex >= 0 ? selectedIndex : undefined),
                })}
                confirmText={t('voucher.claimExportBtn')}
                onConfirm={handleCreateGuarantorClaim}
                onCancel={() => setShowConfirm(false)}
                isProcessing={isClaimingGuarantor}
            >
                <ConfirmSummaryList>
                    <ConfirmSummaryRow
                        label={t('voucher.signRequest.confirmAmountLabel', 'Betrag')}
                        value={`${normalizedAmount} ${details.displayCurrency}`}
                        emphasize
                    />
                    <ConfirmSummaryRow
                        label={t('voucher.role.guarantor', 'Bürge')}
                        value={formatSignerLabel(selectedSigner, selectedIndex >= 0 ? selectedIndex : undefined)}
                    />
                </ConfirmSummaryList>
            </ConfirmationModal>
        </Card>
    );
}
