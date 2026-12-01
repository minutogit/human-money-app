// src/components/transfer/SendConfirmPanel.tsx
import { useTranslation } from 'react-i18next';
import { Shield, Send } from 'lucide-react';
import { Button } from '../ui/Button';
import { ConfirmationModal } from '../ui/ConfirmationModal';
import { Advanced } from '../ui/Advanced';
import { TechId } from '../ui/TechId';
import { UserAvatar } from '../ui/UserAvatar';
import { formatAmount, getDecimalFractionLength } from '../../utils/format';
import { findContactByDid } from '../../utils/userIdHelper';
import { useContactResolver } from '../../hooks/useContactResolver';
import type { ConfirmedTransferSnapshot } from './sendTransferHelpers';
import type { Contact, VoucherSummary } from '../../types';

interface SendConfirmPanelProps {
    recipientId: string;
    contacts: Contact[];
    selectedMap: Map<string, string>;
    selectionStats: Record<string, { totalExact: string; count: number }>;
    availableVouchers: VoucherSummary[];
    uuidToPrecisionMap: Map<string, number>;
    privacyMode: 'public' | 'stealth' | null;
    isProcessing: boolean;
    isPreviewPending: boolean;
    isSpendBlocked?: boolean;
    showConfirm: boolean;
    confirmedSnapshot: ConfirmedTransferSnapshot | null;
    courtesyRedeemMeta?: {
        localInstanceId: string;
        expiredDays: number;
        pastL2Retention: boolean;
        creatorId: string;
    } | null;
    onPrepareTransfer: (e: React.FormEvent) => void;
    onConfirmExecute: () => void;
    onCancelConfirm: () => void;
}

export function SendConfirmPanel({
    recipientId,
    contacts,
    selectedMap,
    selectionStats,
    availableVouchers,
    uuidToPrecisionMap,
    privacyMode,
    isProcessing,
    isPreviewPending,
    isSpendBlocked = false,
    showConfirm,
    confirmedSnapshot,
    courtesyRedeemMeta,
    onPrepareTransfer,
    onConfirmExecute,
    onCancelConfirm,
}: SendConfirmPanelProps) {
    const { t } = useTranslation();
    const { resolveIdentity } = useContactResolver();
    const modalRecipientId = confirmedSnapshot?.recipientId ?? recipientId;
    const modalStats = confirmedSnapshot?.selectionStats ?? selectionStats;
    const modalPrivacyMode = confirmedSnapshot?.privacyMode ?? privacyMode;
    const modalRoundUpSummary = confirmedSnapshot?.roundUpSummary ?? null;
    const matched = findContactByDid(contacts, modalRecipientId);
    const matchedName = matched
        ? [`${matched.profile.firstName || ''}`, `${matched.profile.lastName || ''}`]
              .join(' ')
              .trim() ||
          matched.profile.organization ||
          matched.profile.community
        : undefined;
    const displayRecipientName = matchedName || resolveIdentity(modalRecipientId);

    return (
        <>
            <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 bg-white border border-theme-subtle rounded-3xl p-4 shadow-sm">
                <div className="min-w-0">
                    <p className="text-[10px] font-black uppercase tracking-widest text-theme-light">
                        {t('transfer.disbursementSummary')}
                    </p>
                    <div className="text-xl font-black tracking-tighter text-theme-primary flex flex-wrap gap-x-3 gap-y-0.5">
                        {selectedMap.size > 0 ? (
                            Object.entries(selectionStats).map(([unit, stat]) => {
                                const voucher = availableVouchers.find(
                                    (v) => v.displayCurrency === unit,
                                );
                                const precision = voucher
                                    ? (uuidToPrecisionMap.get(voucher.voucherStandardUuid) ?? 2)
                                    : 2;
                                return (
                                    <span key={unit} className="inline-flex items-baseline gap-1">
                                        {formatAmount(stat.totalExact, precision)}
                                        <span className="text-xs font-bold uppercase tracking-widest text-theme-light">
                                            {unit}
                                        </span>
                                    </span>
                                );
                            })
                        ) : (
                            <span className="text-theme-light">{formatAmount('0', 2)}</span>
                        )}
                    </div>
                </div>
                <Button
                    type="button"
                    variant="primary"
                    onClick={onPrepareTransfer}
                    disabled={isProcessing || isPreviewPending || isSpendBlocked}
                    className="gap-2 rounded-2xl px-6 py-3 font-black text-xs uppercase tracking-widest shrink-0"
                >
                    <Send size={15} />
                    <span>{isProcessing ? t('transfer.sending') : t('transfer.sendVoucher')}</span>
                </Button>
            </div>

            <ConfirmationModal
                isOpen={showConfirm && Boolean(confirmedSnapshot)}
                title={t('transfer.confirmTitle')}
                description={
                    <div className="space-y-4 pt-2 text-left">
                        <div className="flex items-center gap-3 p-4 bg-theme-primary/5 rounded-2xl border border-theme-primary/10">
                            <UserAvatar
                                size={40}
                                pictureUrl={matched?.profile.pictureUrl}
                                name={displayRecipientName}
                            />
                            <div className="min-w-0 flex-1 space-y-1">
                                <p className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                                    {t('transfer.confirmRecipient')}
                                </p>
                                <p className="text-sm font-black text-theme-secondary truncate">
                                    {displayRecipientName}
                                </p>
                                <Advanced>
                                    <TechId value={modalRecipientId} kind="did" />
                                </Advanced>
                            </div>
                        </div>
                        <div className="p-4 bg-slate-50 rounded-2xl border border-slate-100">
                            <p className="text-[10px] font-black text-theme-light uppercase tracking-widest mb-2">
                                {t('transfer.confirmAssets')}
                            </p>
                            <div className="text-lg font-black tracking-tighter text-theme-primary">
                                {Object.entries(modalStats)
                                    .map(([displayCurrency, stat]) => {
                                        const valStr = stat.totalExact;
                                        const voucher = availableVouchers.find(
                                            (v) => v.displayCurrency === displayCurrency,
                                        );
                                        const stdPrecision = voucher
                                            ? (uuidToPrecisionMap.get(voucher.voucherStandardUuid) ?? 2)
                                            : 2;
                                        const precision = Math.min(
                                            18,
                                            Math.max(stdPrecision, getDecimalFractionLength(valStr, true)),
                                        );
                                        return `${formatAmount(valStr, precision)} ${displayCurrency}`;
                                    })
                                    .join(', ')}
                            </div>
                            {modalRoundUpSummary && (() => {
                                const firstEntry = Object.entries(modalStats)[0];
                                const unit = firstEntry?.[0] ?? '';
                                const voucher = unit
                                    ? availableVouchers.find((v) => v.displayCurrency === unit)
                                    : undefined;
                                const stdPrecision = voucher
                                    ? (uuidToPrecisionMap.get(voucher.voucherStandardUuid) ?? 2)
                                    : 2;
                                const basePrecision = Math.min(
                                    18,
                                    Math.max(
                                        stdPrecision,
                                        getDecimalFractionLength(modalRoundUpSummary.baseAmount, true),
                                    ),
                                );
                                const deltaPrecision = Math.min(
                                    18,
                                    Math.max(
                                        stdPrecision,
                                        getDecimalFractionLength(modalRoundUpSummary.delta, true),
                                    ),
                                );
                                return (
                                    <p
                                        data-testid="confirm-round-up-hint"
                                        className="text-[11px] text-emerald-700 font-medium mt-1"
                                    >
                                        {t('transfer.confirmRoundUpHint', {
                                            baseAmount: formatAmount(
                                                modalRoundUpSummary.baseAmount,
                                                basePrecision,
                                            ),
                                            delta: formatAmount(modalRoundUpSummary.delta, deltaPrecision),
                                            unit,
                                        })}
                                    </p>
                                );
                            })()}
                        </div>
                        {courtesyRedeemMeta && (
                            <div
                                data-testid="confirm-courtesy-redeem-notice"
                                className="p-3 rounded-2xl bg-sky-50 border border-sky-200 text-xs text-sky-900 leading-relaxed space-y-1"
                            >
                                <p>
                                    {t('voucher.courtesyRedeemConfirmHint', {
                                        days: courtesyRedeemMeta.expiredDays,
                                        defaultValue:
                                            'Abgelaufener Gutschein ({{days}} Tage nach Ablauf): Kulanz-Rückgabe direkt an den Ersteller.',
                                    })}
                                </p>
                                {courtesyRedeemMeta.pastL2Retention && (
                                    <p className="text-[11px] text-amber-800 font-medium">
                                        {t(
                                            'voucher.courtesyRedeemPastRetentionHint',
                                            'Hinweis: Das Online-Prüffenster ist bereits abgelaufen. Bitte nur als freiwillige Kulanz annehmen.',
                                        )}
                                    </p>
                                )}
                            </div>
                        )}
                        <Advanced>
                            <div className="flex items-center gap-2 px-1">
                                <Shield
                                    size={14}
                                    className={
                                        modalPrivacyMode === 'stealth'
                                            ? 'text-purple-500'
                                            : 'text-blue-500'
                                    }
                                />
                                <p className="text-[10px] font-black uppercase tracking-widest text-theme-light">
                                    {t('transfer.confirmPrivacy')}{' '}
                                    <span
                                        className={
                                            modalPrivacyMode === 'stealth'
                                                ? 'text-purple-600'
                                                : 'text-blue-600'
                                        }
                                    >
                                        {modalPrivacyMode === 'stealth'
                                            ? t('transfer.stealth')
                                            : t('transfer.public')}
                                    </span>
                                </p>
                            </div>
                        </Advanced>
                    </div>
                }
                confirmText={t('transfer.confirmExecute')}
                onConfirm={onConfirmExecute}
                onCancel={onCancelConfirm}
            />
        </>
    );
}
