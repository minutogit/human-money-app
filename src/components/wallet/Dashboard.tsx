// src/components/wallet/Dashboard.tsx
import { useState } from 'react';
import { useContactResolver } from '../../hooks/useContactResolver';
import { IntegrityReportModal } from './IntegrityReportModal';
import { RecoveryRehearsalModal } from '../auth/RecoveryRehearsalModal';
import { FirstStepsChecklist } from './FirstStepsChecklist';
import { StarterSyncConfirmModal } from '../settings/sync/StarterSyncConfirmModal';
import { deriveHasBackup } from '../../utils/setupChecklist';
import { PageLayout } from '../ui/PageLayout';
import { useDashboardData } from './dashboard/useDashboardData';
import { DashboardActionsGrid } from './dashboard/DashboardActionsGrid';
import { DashboardBanners } from './dashboard/DashboardBanners';
import { BalanceSummaryCards } from './dashboard/BalanceSummaryCards';
import { ActiveVouchersDisclosure } from './dashboard/ActiveVouchersDisclosure';
import { RecentActivitySection } from './dashboard/RecentActivitySection';

export function Dashboard() {
    const { resolveIdentity } = useContactResolver();
    const data = useDashboardData();
    const [showIntegrityModal, setShowIntegrityModal] = useState(false);
    const [showRehearsalModal, setShowRehearsalModal] = useState(false);
    const [showStarterSyncModal, setShowStarterSyncModal] = useState(false);

    const showZeroSyncOnboarding =
        !data.isLoading &&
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
                    hasSync={data.syncConnectedCount > 0}
                    userId={data.userId}
                    profileScope={data.profileScope}
                    showZeroSyncQuickStart={showZeroSyncOnboarding}
                    onConnectStarterSync={() => setShowStarterSyncModal(true)}
                />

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
            />
        </PageLayout>
    );
}
