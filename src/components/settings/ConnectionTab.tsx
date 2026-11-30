// src/components/settings/ConnectionTab.tsx
import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Radio } from 'lucide-react';
import { AppConfigDto, UiPreferencesPatch } from '../../types';
import { ProtectActionFn } from '../../utils/fileIo';
import { AutoSyncSummaryCard } from './AutoSyncSummaryCard';
import { SyncServiceSettingsCard } from './SyncServiceSettingsCard';
import { ReachPresetSelector, ReachSyncExpertControls } from './ReachPresetSelector';
import { Advanced } from '../ui/Advanced';
import { Card } from '../ui/Card';
import { HelpIcon } from '../ui/HelpIcon';

export interface ConnectionTabProps {
    config: AppConfigDto | null;
    protectAction?: ProtectActionFn;
    onPatchUiPreferences: (patch: UiPreferencesPatch) => Promise<void> | void;
    onConfigUpdated?: (newConfig: AppConfigDto) => void;
}

export const ConnectionTab: React.FC<ConnectionTabProps> = ({
    config,
    protectAction,
    onPatchUiPreferences,
    onConfigUpdated,
}) => {
    const { t } = useTranslation();
    const [reachRefreshKey, setReachRefreshKey] = useState(0);
    const reachRefreshToken = `${reachRefreshKey}:${String(config?.uiPreferences.wotShareViaSync ?? '')}`;

    return (
        <div
            id="settings-sync-section"
            className="space-y-6 animate-in fade-in slide-in-from-bottom-4 duration-500"
        >
            <AutoSyncSummaryCard
                config={config}
                onPatchUiPreferences={onPatchUiPreferences}
                onConfigUpdated={onConfigUpdated}
                showQuickConnect={false}
            />
            <div id="settings-connection-section">
                <SyncServiceSettingsCard
                    config={config}
                    onConfigUpdated={onConfigUpdated}
                />
            </div>
            <div id="settings-reach-section">
                <Card
                    header={
                        <div className="flex items-center gap-2">
                            <Radio size={18} className="text-theme-primary" />
                            <span className="font-black text-xs uppercase tracking-widest">
                                {t('help.visibilityReach.title')}
                            </span>
                            <HelpIcon topic="visibilityReach" size={14} />
                        </div>
                    }
                >
                    <ReachPresetSelector
                        scope="marketplace"
                        protectAction={protectAction}
                        showExpertExtras={false}
                        refreshTrigger={reachRefreshToken}
                        onChanged={() => setReachRefreshKey((k) => k + 1)}
                    />
                    <div className="border-t border-theme-subtle/50 pt-4 mt-4">
                        <ReachPresetSelector
                            scope="wot"
                            protectAction={protectAction}
                            refreshTrigger={reachRefreshToken}
                            onChanged={() => setReachRefreshKey((k) => k + 1)}
                        />
                    </div>
                    <Advanced>
                        <ReachSyncExpertControls
                            protectAction={protectAction}
                            refreshTrigger={reachRefreshToken}
                            onChanged={() => setReachRefreshKey((k) => k + 1)}
                        />
                    </Advanced>
                </Card>
            </div>
        </div>
    );
};

export default ConnectionTab;
