// src/components/wallet/Dashboard.tsx
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Cloud, X } from 'lucide-react';
import { useContactResolver } from '../../hooks/useContactResolver';
import { IntegrityReportModal } from './IntegrityReportModal';
import { RecoveryRehearsalModal } from '../auth/RecoveryRehearsalModal';
import { FirstStepsChecklist } from './FirstStepsChecklist';
import { StarterSyncConfirmModal } from '../settings/sync/StarterSyncConfirmModal';
import { Card } from '../ui/Card';
import { Button } from '../ui/Button';
import { deriveHasBackup } from '../../utils/setupChecklist';
import { PageLayout } from '../ui/PageLayout';
import { useDashboardData } from './dashboard/useDashboardData';
import { DashboardActionsGrid } from './dashboard/DashboardActionsGrid';
import { DashboardBanners } from './dashboard/DashboardBanners';
import { BalanceSummaryCards } from './dashboard/BalanceSummaryCards';
import { ActiveVouchersDisclosure } from './dashboard/ActiveVouchersDisclosure';
import { RecentActivitySection } from './dashboard/RecentActivitySection';

const DISMISS_STARTER_SYNC_CARD_KEY = 'humoco_dismiss_starter_sync_card';

export function Dashboard() {
    const { t } = useTranslation();
    const { resolveIdentity } = useContactResolver();
    const data = useDashboardData();
    const [showIntegrityModal, setShowIntegrityModal] = useState(false);
    const [showRehearsalModal, setShowRehearsalModal] = useState(false);
    const [showStarterSyncModal, setShowStarterSyncModal] = useState(false);
    const [starterConnectedLocally, setStarterConnectedLocally] = useState(false);
    const [starterCardDismissed, setStarterCardDismissed] = useState<boolean>(() => {
        try {
            return window.localStorage?.getItem(DISMISS_STARTER_SYNC_CARD_KEY) === '1';
        } catch {
            return false;
        }
    });

    const handleDismissStarterCard = () => {
        setStarterCardDismissed(true);
        try {
            window.localStorage?.setItem(DISMISS_STARTER_SYNC_CARD_KEY, '1');
        } catch {
            // Best-effort persistence only
        }
    };

    const showZeroSyncOnboarding =
        !data.isLoading &&
        !starterConnectedLocally &&
        !starterCardDismissed &&
        data.syncOverview !== null &&
        data.syncOverview.connectedCount === 0 &&
        data.syncOverview.pendingCount === 0 &&
        (data.syncOverview.failingCount ?? 0) === 0;

    return (
        <PageLayout>
            <div className="max-w-5xl mx-auto space-y-6 pb-8">
                <DashboardActionsGrid
                    balances={data.balances}
                    feedbackMsg={data.feedbackMsg}
                    onProtectedNavigate={data.handleProtectedNavigate}
                    onNavigate={data.navigate}
                />

                <DashboardBanners
                    incompleteCount={data.incompleteCount}
                    firstIncompleteVoucherId={data.firstIncompleteVoucherId}
                    quarantinedCount={data.quarantinedCount}
                    expiringSoonCount={data.expiringSoonCount}
                    pendingSignRequests={data.pendingSignRequests}
                    pendingWotHandshakes={data.pendingWotHandshakes}
                    pendingTolerancePayments={data.pendingTolerancePayments}
                    unsupportedMessages={data.unsupportedMessages}
                    isOpeningSignRequest={data.isOpeningSignRequest}
                    integrityReport={data.integrityReport}
                    protectionStatus={data.protectionStatus}
                    walletSyncAlert={data.walletSyncAlert}
                    isReconcilingSyncAlert={data.isReconcilingSyncAlert}
                    hasProtectionRisk={data.hasProtectionRisk}
                    isBackupOutdated={data.isBackupOutdated}
                    rehearsalSnoozed={data.rehearsalSnoozed}
                    resolveIdentity={resolveIdentity}
                    onNavigate={data.navigate}
                    onOpenSignRequest={data.handleOpenSignRequest}
                    onDismissSignRequest={data.handleDismissSignRequest}
                    onConfirmTolerancePayment={data.handleConfirmTolerancePayment}
                    onDismissTolerancePayment={data.handleDismissTolerancePayment}
                    onDismissUnsupportedPost={data.handleDismissUnsupportedPost}
                    onOpenIntegrityModal={() => setShowIntegrityModal(true)}
                    onSnoozeRehearsal={() => data.setRehearsalSnoozed(true)}
                    onOpenRehearsalModal={() => setShowRehearsalModal(true)}
                    onReconcileL2={data.handleReconcileSyncAlert}
                    onDismissSyncAlert={data.handleDismissSyncAlert}
                />

                <FirstStepsChecklist
                    isLoading={data.isLoading}
                    profile={data.userProfile}
                    hasBackup={deriveHasBackup(data.appConfig, data.protectionStatus)}
                    hasIdentityRecovery={Boolean(data.protectionStatus?.hasIdentityRecovery)}
                    hasQuickPin={data.hasQuickPin}
                    contactsCount={data.contactsCount}
                    hasContact={data.contactsCount > 0}
                    hasRatedContact={data.hasRatedContact}
                    hasVoucher={data.hasVoucher}
                    hasSync={data.syncConnectedCount > 0 || starterConnectedLocally}
                    userId={data.userId}
                    profileScope={data.profileScope}
                />

                {showZeroSyncOnboarding && (
                    <Card
                        data-testid="dashboard-zero-sync-card"
                        className="border-amber-200/80 bg-amber-50/40"
                    >
                        <div className="flex items-start justify-between gap-3">
                            <div className="flex items-start gap-3">
                                <Cloud size={20} className="text-amber-600 shrink-0 mt-0.5" />
                                <div className="space-y-1.5">
                                    <h3 className="text-sm font-bold text-theme-primary">
                                        {t(
                                            'dashboard.zeroSyncCardTitle',
                                            'Schnellstart ohne eigenen Sync-Dienst',
                                        )}
                                    </h3>
                                    <p className="text-xs text-theme-secondary leading-relaxed">
                                        {t(
                                            'dashboard.zeroSyncCardDesc',
                                            'Du kannst sofort loslegen – auch 100 % offline. Für automatische Übertragungen und verschlüsselte Online-Backups kannst du dich kostenlos mit einem öffentlichen Starthilfe-Sync verbinden.',
                                        )}
                                    </p>
                                    <div className="flex flex-wrap items-center gap-2 pt-1">
                                        <Button
                                            type="button"
                                            size="sm"
                                            variant="primary"
                                            onClick={() => setShowStarterSyncModal(true)}
                                            data-testid="dashboard-connect-starter-btn"
                                        >
                                            {t(
                                                'settings.syncConnectStarterBtn',
                                                'Starthilfe-Sync verbinden',
                                            )}
                                        </Button>
                                        <Button
                                            type="button"
                                            size="sm"
                                            variant="outline"
                                            onClick={() =>
                                                data.navigate({
                                                    view: 'settings',
                                                    initialSection: 'sync',
                                                })
                                            }
                                        >
                                            {t('dashboard.openSyncSettings', 'Sync-Einstellungen')}
                                        </Button>
                                    </div>
                                </div>
                            </div>
                            <button
                                type="button"
                                onClick={handleDismissStarterCard}
                                aria-label={t('common.close', 'Schließen')}
                                className="p-1 rounded text-theme-light hover:text-theme-primary"
                                data-testid="dashboard-zero-sync-dismiss-btn"
                            >
                                <X size={16} />
                            </button>
                        </div>
                    </Card>
                )}

                <BalanceSummaryCards
                    isLoading={data.isLoading}
                    balances={data.balances}
                    voucherCountsByStandard={data.voucherCountsByStandard}
                    balanceViewMode={data.balanceViewMode}
                    onViewModeChange={data.handleViewModeChange}
                    onProtectedNavigate={data.handleProtectedNavigate}
                    onNavigate={data.navigate}
                />

                {!data.isLoading && (
                    <ActiveVouchersDisclosure
                        activeVouchers={data.activeVouchers}
                        resolveIdentity={resolveIdentity}
                        onNavigate={data.navigate}
                    />
                )}

                <RecentActivitySection
                    recentEvents={data.recentEvents}
                    resolveIdentity={resolveIdentity}
                    onNavigate={data.navigate}
                />
            </div>

            {showIntegrityModal && data.integrityReport && (
                <IntegrityReportModal
                    report={data.integrityReport}
                    onClose={() => setShowIntegrityModal(false)}
                />
            )}

            {showRehearsalModal && data.protectionStatus?.questionIds && (
                <RecoveryRehearsalModal
                    isOpen={showRehearsalModal}
                    questionIds={data.protectionStatus.questionIds}
                    onClose={() => setShowRehearsalModal(false)}
                    onVerified={() => {
                        data.setProtectionStatus((prev) =>
                            prev ? { ...prev, rehearsalDue: false } : prev,
                        );
                    }}
                    onResetQuestions={() => {
                        setShowRehearsalModal(false);
                        data.navigate({ view: 'settings', initialSection: 'security' });
                    }}
                />
            )}

            <StarterSyncConfirmModal
                isOpen={showStarterSyncModal}
                onClose={() => setShowStarterSyncModal(false)}
                onConnected={() => {
                    setStarterConnectedLocally(true);
                }}
            />
        </PageLayout>
    );
}
