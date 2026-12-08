import React from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, CheckCircle2, RefreshCw } from 'lucide-react';
import { RestoreOutcomeDto } from '../../../types';
import { Button } from '../../ui/Button';

export interface PostRestoreSummaryProps {
    outcome: RestoreOutcomeDto;
    isReconcilingL2: boolean;
    onReconcileL2: () => void;
    onOpenWallet: () => void;
}

/**
 * Unified restore completion summary showing restored voucher/standard counts
 * and optional Layer-2 online reconciliation trigger.
 */
export const PostRestoreSummary: React.FC<PostRestoreSummaryProps> = ({
    outcome,
    isReconcilingL2,
    onReconcileL2,
    onOpenWallet,
}) => {
    const { t } = useTranslation();

    return (
        <div className="space-y-6 text-center animate-in zoom-in-95 duration-300">
            <div className="w-16 h-16 rounded-full bg-emerald-100 text-emerald-600 flex items-center justify-center mx-auto shadow-inner">
                <CheckCircle2 size={36} />
            </div>

            {outcome.seedOnly ? (
                <div className="space-y-1">
                    <h2 className="text-2xl font-black text-theme-secondary">
                        {t('backup.restoreSeedOnlyTitle', 'Neues leeres Profil eingerichtet')}
                    </h2>
                    <p className="text-xs text-theme-light max-w-md mx-auto leading-relaxed">
                        {t(
                            'backup.restoreSeedOnlyDesc',
                            'Deine Identität wurde wiederhergestellt, aber es wurde keine Sicherungsdatei geladen. Bereits früher versendete oder erhaltene Gutscheine sind nicht enthalten.',
                        )}
                    </p>
                </div>
            ) : (
                <>
                    <div className="space-y-1">
                        <h2 className="text-2xl font-black text-theme-secondary">
                            {t('profile.backupRestoreSuccessTitle')}
                        </h2>
                        <p className="text-xs text-theme-light max-w-md mx-auto">
                            {t('profile.backupRestoreSuccessDesc')}
                        </p>
                    </div>

                    <div className="grid grid-cols-3 gap-3 p-4 bg-slate-50 border border-slate-200 rounded-2xl max-w-md mx-auto">
                        <div>
                            <p className="text-lg font-black text-theme-primary">
                                {outcome.restoredActiveVouchersCount ?? outcome.activeVoucherQueriesCount}
                            </p>
                            <p className="text-[10px] uppercase font-bold text-theme-light">
                                {t('backup.active')}
                            </p>
                        </div>
                        <div>
                            <p className="text-lg font-black text-slate-700">
                                {outcome.reconciledSpentCount}
                            </p>
                            <p className="text-[10px] uppercase font-bold text-theme-light">
                                {t('backup.spent')}
                            </p>
                        </div>
                        <div>
                            <p className="text-lg font-black text-slate-700">
                                {outcome.restoredStandardsCount}
                            </p>
                            <p className="text-[10px] uppercase font-bold text-theme-light">
                                {t('backup.standards')}
                            </p>
                        </div>
                    </div>

                    <div className="p-3.5 rounded-xl bg-slate-100 text-xs text-theme-secondary max-w-md mx-auto leading-relaxed space-y-1.5">
                        {(() => {
                            const noAnchorCount = outcome.restoredActiveVouchersCount ?? 0;
                            return outcome.l2ReconciliationStatus === 'no_servers'
                                ? t('profile.backupRestoreOfflineNotice')
                                : outcome.l2ReconciliationStatus === 'no_anchored_vouchers'
                                  ? noAnchorCount === 1
                                      ? t(
                                            'profile.backupRestoreNoAnchoredNoticeOne',
                                            'Der wiederhergestellte Gutschein wird rein offline genutzt (ohne zusätzlichen Online-Schutz).',
                                        )
                                      : t(
                                            'profile.backupRestoreNoAnchoredNotice',
                                            'Alle {{count}} wiederhergestellten Gutscheine werden rein offline genutzt (ohne zusätzlichen Online-Schutz).',
                                            { count: noAnchorCount },
                                        )
                                  : outcome.l2ReconciliationStatus === 'reconciled'
                                    ? t('profile.backupRestoreReconciledNotice', {
                                          active:
                                              outcome.restoredActiveVouchersCount ??
                                              outcome.activeVoucherQueriesCount,
                                          spent: outcome.reconciledSpentCount,
                                      })
                                    : t('profile.backupRestorePendingNotice');
                        })()}
                        <p
                            data-testid="restore-other-device-tip"
                            className="text-[11px] text-theme-light pt-1 border-t border-slate-200/70"
                        >
                            {t(
                                'profile.backupRestoreOtherDeviceTip',
                                'Hinweis für Zweitgeräte: Falls dasselbe Profil noch auf einem früheren Gerät aktiv ist, melde dich dort ab oder deaktiviere dort den automatischen Abgleich, damit keine Schutzsperre ausgelöst wird.',
                            )}
                        </p>
                    </div>

                    {outcome.l2ReconciliationStatus !== 'reconciled' &&
                        outcome.l2ReconciliationStatus !== 'no_anchored_vouchers' &&
                        outcome.activeVoucherQueriesCount > 0 && (
                            <div className="p-4 rounded-2xl bg-amber-50 border border-amber-200 text-amber-900 text-xs text-left space-y-2 max-w-md mx-auto">
                                <div className="flex items-center gap-2 font-bold text-amber-800">
                                    <AlertTriangle size={16} className="shrink-0" />
                                    <span>{t('profile.backupRestoreL2WarningTitle')}</span>
                                </div>
                                <p className="leading-relaxed">
                                    {t('profile.backupRestoreL2WarningDesc')}
                                </p>
                                <Button
                                    data-testid="restore-reconcile-l2-btn"
                                    variant="secondary"
                                    size="sm"
                                    disabled={isReconcilingL2}
                                    onClick={onReconcileL2}
                                    className="w-full mt-1"
                                >
                                    {isReconcilingL2 ? (
                                        <>
                                            <RefreshCw size={14} className="animate-spin mr-2" />
                                            {t('profile.backupRestoreReconcilingL2')}
                                        </>
                                    ) : (
                                        <>
                                            <RefreshCw size={14} className="mr-2" />
                                            {t('profile.backupRestoreReconcileL2Btn')}
                                        </>
                                    )}
                                </Button>
                            </div>
                        )}
                </>
            )}

            <Button
                variant="primary"
                onClick={onOpenWallet}
                className="w-full max-w-xs mx-auto py-3 text-sm shadow-md"
            >
                {t('profile.backupRestoreOpenWallet')}
            </Button>
        </div>
    );
};
