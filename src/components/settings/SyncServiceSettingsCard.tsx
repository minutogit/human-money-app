// src/components/settings/SyncServiceSettingsCard.tsx
import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
    Cloud,
    Server,
    Users,
    RefreshCw,
    CheckCircle2,
    AlertTriangle,
    HeartHandshake,
} from 'lucide-react';
import { AppConfigDto } from '../../types';
import { normalizeSyncUrlInput } from '../../utils/humocoUri';
import { Card } from '../ui/Card';
import { SegmentedTabs } from '../ui/SegmentedTabs';
import { Advanced } from '../ui/Advanced';
import {
    HOST_SYNC_DRAFT_KEY,
    CONSUMER_SYNC_DRAFT_KEY,
    isSameSyncEndpoint,
} from './sync/syncHelpers';
import { useSyncServiceAdmin } from './sync/useSyncServiceAdmin';
import { ConnectedSyncsCard } from './sync/ConnectedSyncsCard';
import { HostSyncSetupWizard } from './sync/HostSyncSetupWizard';
import { HostSyncAdminPanel } from './sync/HostSyncAdminPanel';

export {
    normalizeSyncUrlInput,
    HOST_SYNC_DRAFT_KEY,
    CONSUMER_SYNC_DRAFT_KEY,
    isSameSyncEndpoint,
};

export interface SyncServiceSettingsCardProps {
    config: AppConfigDto | null;
    onConfigUpdated?: (newConfig: AppConfigDto) => void;
}

/**
 * Orchestrates connected sync endpoints, sync channel settings, and own-hosted sync administration.
 */
export const SyncServiceSettingsCard: React.FC<SyncServiceSettingsCardProps> = ({
    config,
    onConfigUpdated,
}) => {
    const { t } = useTranslation();
    const [activeTab, setActiveTab] = useState<'connected' | 'host'>('connected');
    const admin = useSyncServiceAdmin({ config, onConfigUpdated });

    const connectedCard = (
        <ConnectedSyncsCard
            discoveredDrops={admin.discoveredDrops}
            configuredPublicDrops={admin.configuredPublicDrops}
            unifiedSyncs={admin.unifiedSyncs}
            hasCustomPriority={admin.hasCustomPriority}
            inputUrl={admin.inputUrl}
            onInputUrlChange={admin.setInputUrl}
            isProbing={admin.isProbing}
            isProbingContacts={admin.isProbingContacts}
            probeResult={admin.probeResult}
            cooldownSeconds={admin.cooldownSeconds}
            isCoolingDown={admin.isCoolingDown}
            channelSettings={admin.channelSettings}
            onChannelSettingChange={admin.updateChannelSetting}
            onProbeAndAdd={admin.handleProbeAndAdd}
            onProbeContactSyncs={admin.handleProbeContactSyncs}
            onToggleDiscoveredDrop={admin.handleToggleDiscoveredDrop}
            onTogglePublicDrop={admin.handleTogglePublicDrop}
            onMoveSync={admin.handleMoveSync}
            onToggleSyncPause={admin.handleToggleSyncPause}
            onResetSyncPriority={admin.handleResetSyncPriority}
            onRemovePublicSync={admin.handleRemovePublicSync}
            onDeletePublicSyncAccount={admin.handleDeletePublicSyncAccount}
            onCheckPublicDropAuth={admin.handleCheckPublicDropAuth}
            onFeedback={admin.setFeedback}
            checkingPublicUrl={admin.checkingPublicUrl}
            isDeletingPublicDrop={admin.isDeletingPublicDrop}
            isDeletingPublicAccount={admin.isDeletingPublicAccount}
            deletePublicDropError={admin.deletePublicDropError}
            onClearDeletePublicDropError={admin.clearDeletePublicDropError}
            onAdoptReplacementUrl={admin.handleAdoptReplacementUrl}
            onActivateDiscoveredSync={admin.handleActivateDiscoveredSync}
            pendingListConnect={admin.pendingListConnect}
            onClearPendingListConnect={() => admin.setPendingListConnect(null)}
            onStarterConnected={admin.handleStarterOrListConnected}
        />
    );

    return (
        <Card
            header={
                <div className="flex items-center justify-between gap-3 w-full">
                    <div className="flex items-center gap-2">
                        <Cloud size={18} className="text-theme-primary" />
                        <span className="font-black text-xs uppercase tracking-widest">
                            {t('settings.syncServiceCardTitle')}
                        </span>
                    </div>
                    {admin.isLoading && <RefreshCw size={14} className="animate-spin text-theme-light" />}
                </div>
            }
        >
            <div className="space-y-6">
                <p className="text-xs text-theme-light font-medium">
                    {t('settings.syncServiceCardSubtitle')}
                </p>

                {admin.feedback && (
                    <div
                        className={`p-3 rounded-xl border text-xs flex items-center gap-2 ${
                            admin.feedback.type === 'success'
                                ? 'bg-emerald-50 text-emerald-800 border-emerald-200'
                                : admin.feedback.type === 'info'
                                ? 'bg-amber-50 text-amber-800 border-amber-200'
                                : 'bg-rose-50 text-rose-800 border-rose-200'
                        }`}
                    >
                        {admin.feedback.type === 'success' ? (
                            <CheckCircle2 size={16} />
                        ) : (
                            <AlertTriangle size={16} />
                        )}
                        <span>{admin.feedback.message}</span>
                    </div>
                )}

                <Advanced>
                    <SegmentedTabs
                        activeTab={activeTab}
                        onChange={(id) => setActiveTab(id as 'connected' | 'host')}
                        tabs={[
                            {
                                id: 'connected',
                                label: t('settings.syncTabConnected'),
                                icon: <Users size={16} />,
                            },
                            {
                                id: 'host',
                                label: t('settings.syncTabHost'),
                                icon: <Server size={16} />,
                            },
                        ]}
                    />
                </Advanced>

                <Advanced fallback={connectedCard}>
                    {activeTab === 'connected' && connectedCard}

                    {activeTab === 'host' && (
                        <div className="space-y-6 animate-in fade-in duration-200">
                            <div className="p-4 bg-emerald-500/10 rounded-2xl border border-emerald-500/20 space-y-1.5 text-xs text-theme-secondary">
                                <h4 className="font-bold text-emerald-800 text-sm flex items-center gap-1.5">
                                    <HeartHandshake size={16} />
                                    <span>{t('settings.syncHostCommunityTitle')}</span>
                                </h4>
                                <p className="leading-relaxed text-emerald-900/90 font-medium">
                                    {t('settings.syncHostCommunityDesc')}
                                </p>
                            </div>

                            {admin.adminStatus == null ? (
                                <HostSyncSetupWizard
                                    hostPolicy={admin.hostPolicy}
                                    onHostPolicyChange={admin.setHostPolicy}
                                    hostQuotas={admin.hostQuotas}
                                    onHostQuotasChange={admin.setHostQuotas}
                                    hostWebspaceUrl={admin.hostWebspaceUrl}
                                    onHostWebspaceUrlChange={admin.setHostWebspaceUrl}
                                    isCopyingRustConfig={admin.isCopyingRustConfig}
                                    onCopyRustConfig={admin.handleCopyRustConfig}
                                    onConnectAsMember={admin.handleConnectAsMemberFromHost}
                                    onFeedback={admin.setFeedback}
                                    onActivated={admin.setAdminStatus}
                                />
                            ) : (
                                <HostSyncAdminPanel
                                    adminStatus={admin.adminStatus}
                                    hostPolicy={admin.hostPolicy}
                                    onHostPolicyChange={admin.setHostPolicy}
                                    hostQuotas={admin.hostQuotas}
                                    onHostQuotasChange={admin.setHostQuotas}
                                    isUpdatingPolicy={admin.isUpdatingPolicy}
                                    isCopyingRustConfig={admin.isCopyingRustConfig}
                                    isRevokingServer={admin.isRevokingServer}
                                    isDeletingAdmin={admin.isDeletingAdmin}
                                    onUpdateHostPolicy={admin.handleUpdateHostPolicy}
                                    onCopyRustConfig={admin.handleCopyRustConfig}
                                    onRevokeServer={admin.handleRevokeServer}
                                    onDeleteHost={admin.handleDeleteHost}
                                />
                            )}
                        </div>
                    )}
                </Advanced>
            </div>
        </Card>
    );
};

export default SyncServiceSettingsCard;
