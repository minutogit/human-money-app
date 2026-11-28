// src/components/transfer/ReceiveView.tsx
import { useState, useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { QrCode, Inbox } from 'lucide-react';
import { PageLayout } from '../ui/PageLayout';
import { AlertBanner } from '../ui/AlertBanner';
import { SegmentedTabs } from '../ui/SegmentedTabs';
import type { PendingReceiveCommit, ReceiveSuccessPayload, VoucherDetails } from '../../types';
import { useReceiveFlow } from './receive/useReceiveFlow';
import { ReceivePaymentRequestCard } from './receive/ReceivePaymentRequestCard';
import { ReceiveInputStep } from './receive/ReceiveInputStep';
import { ReceivePreviewStep } from './receive/ReceivePreviewStep';

type ReceiveTabId = 'request' | 'import';

interface ReceiveViewProps {
    onBack: () => void;
    onReceiveSuccess: (
        payload: ReceiveSuccessPayload | VoucherDetails,
        pendingCommit?: PendingReceiveCommit,
    ) => void;
    droppedFile?: { name: string; bytes: number[]; launchItem?: string };
    onFinishLaunchItem?: (launchItem: string) => void;
}

export function ReceiveView({ onBack, onReceiveSuccess, droppedFile, onFinishLaunchItem }: ReceiveViewProps) {
    const { t } = useTranslation();
    const flow = useReceiveFlow({ onBack, onReceiveSuccess, droppedFile, onFinishLaunchItem });
    const [activeTab, setActiveTab] = useState<ReceiveTabId>(() => (droppedFile ? 'import' : 'request'));
    const lastPostStatusRef = useRef(flow.postCheckStatus);

    useEffect(() => {
        const postBecameSuccess =
            flow.postCheckStatus?.variant === 'success' &&
            lastPostStatusRef.current !== flow.postCheckStatus;
        lastPostStatusRef.current = flow.postCheckStatus;

        if (
            droppedFile ||
            flow.bundleName ||
            flow.isProcessing ||
            flow.showConfirm ||
            Boolean(flow.pendingPasswordImport) ||
            Boolean(flow.toleranceModal) ||
            postBecameSuccess
        ) {
            setActiveTab('import');
        }
    }, [
        droppedFile,
        flow.bundleName,
        flow.isProcessing,
        flow.showConfirm,
        flow.pendingPasswordImport,
        flow.toleranceModal,
        flow.postCheckStatus,
    ]);

    return (
        <PageLayout
            title={t('transfer.receiveTitle')}
            description={t('transfer.myCodeDesc')}
            onBack={flow.handleBack}
        >
            <div className="max-w-3xl mx-auto space-y-6">
                <SegmentedTabs
                    fullWidth
                    activeTab={activeTab}
                    onChange={setActiveTab}
                    tabs={[
                        {
                            id: 'request',
                            label: t('transfer.receiveTabRequest', 'Geld anfordern (QR)'),
                            icon: <QrCode size={15} />,
                            testId: 'receive-tab-request',
                        },
                        {
                            id: 'import',
                            label: t('transfer.receiveTabImport', 'Datei / Postfach öffnen'),
                            icon: <Inbox size={15} />,
                            testId: 'receive-tab-import',
                        },
                    ]}
                />

                {flow.feedbackMsg && (
                    <AlertBanner variant="error">{flow.feedbackMsg}</AlertBanner>
                )}

                <div className={activeTab === 'request' ? '' : 'hidden'}>
                    <ReceivePaymentRequestCard
                        ownUserId={flow.ownUserId}
                        ownProfile={flow.ownProfile}
                        voucherStandards={flow.voucherStandards}
                        onCopyError={flow.setFeedbackMsg}
                    />
                </div>
                <div className={activeTab === 'import' ? '' : 'hidden'}>
                    <ReceiveInputStep
                        isProcessing={flow.isProcessing}
                        isCheckingPost={flow.isCheckingPost}
                        postCheckStatus={flow.postCheckStatus}
                        onCheckPostNow={() => void flow.handleCheckPostNow()}
                        onPasteRawInput={flow.handlePasteRawInput}
                        isDragOver={flow.isDragOver}
                        bundleName={flow.bundleName}
                        onDragOver={(e) => {
                            e.preventDefault();
                            e.stopPropagation();
                            flow.setIsDragOver(true);
                        }}
                        onDragLeave={(e) => {
                            e.preventDefault();
                            e.stopPropagation();
                            flow.setIsDragOver(false);
                        }}
                        onDrop={flow.handleDrop}
                        onSelectFile={flow.handleFileSelect}
                        onClearSelection={flow.clearSelection}
                    />
                </div>
            </div>

            <ReceivePreviewStep
                showConfirm={flow.showConfirm}
                pendingPasswordImport={flow.pendingPasswordImport}
                bundlePassword={flow.bundlePassword}
                onBundlePasswordChange={flow.setBundlePassword}
                onConfirmPassword={flow.handleConfirmPassword}
                onCancelPassword={flow.handleCancelPassword}
                isProcessing={flow.isProcessing}
                toleranceModal={flow.toleranceModal}
                confirmText={flow.confirmText}
                onConfirmTextChange={flow.setConfirmText}
                onConfirmTolerance={flow.confirmToleranceImport}
                onCancelTolerance={flow.cancelToleranceImport}
                resultModal={flow.resultModal}
                onSetResultModal={flow.setResultModal}
                onConfirmResult={flow.confirmResultModal}
                onDismissResult={flow.dismissResultModal}
                importStandardModalData={flow.importStandardModalData}
                onCloseImportStandard={flow.closeImportStandardModal}
                onRefreshStandards={flow.refreshStandards}
                wotImportModalData={flow.wotImportModalData}
                selectedProviderLevel={flow.selectedProviderLevel}
                onSelectProviderLevel={flow.setSelectedProviderLevel}
                isSavingProviderTrust={flow.isSavingProviderTrust}
                onSaveProviderTrust={flow.handleSaveProviderTrust}
                onOpenContactFromWot={flow.handleOpenContactFromWot}
                onCloseWotModal={flow.handleCloseWotModal}
                wotContactDialogOpen={flow.wotContactDialogOpen}
                onCloseWotContactDialog={() => flow.setWotContactDialogOpen(false)}
                wotExistingContact={flow.wotExistingContact}
                onSaveContactFromWot={flow.handleSaveContactFromWot}
            />
        </PageLayout>
    );
}
