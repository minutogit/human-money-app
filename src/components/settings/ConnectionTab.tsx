// src/components/settings/ConnectionTab.tsx
import React from 'react';
import { useTranslation } from 'react-i18next';
import { Radio } from 'lucide-react';
import { AppConfigDto, UiPreferencesPatch } from '../../types';
import { ProtectActionFn } from '../../utils/fileIo';
import { AutoSyncSummaryCard } from './AutoSyncSummaryCard';
import { SyncServiceSettingsCard } from './SyncServiceSettingsCard';
import { ReachPresetSelector } from './ReachPresetSelector';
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
                                {t('settings.reachTitle')}
                            </span>
                            <HelpIcon topic="visibilityReach" size={14} />
                        </div>
                    }
                >
                    <p className="text-xs text-theme-light leading-relaxed mb-4">
                        {t('settings.reachSubtitle')}
                    </p>
                    <ReachPresetSelector protectAction={protectAction} showHeader={false} />
                </Card>
            </div>
        </div>
    );
};

export default ConnectionTab;
