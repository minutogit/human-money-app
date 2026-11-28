// src/components/settings/sync/SyncChannelPanel.tsx
import React from 'react';
import { useTranslation } from 'react-i18next';
import { ChannelSettingsState } from './syncHelpers';

export interface SyncChannelPanelProps {
    channelSettings: ChannelSettingsState;
    onChannelSettingChange: <K extends keyof ChannelSettingsState>(
        key: K,
        value: ChannelSettingsState[K]
    ) => void;
}

/**
 * Renders per-channel sync preference toggles without duplicating top-level revocation, reach, or WiFi controls.
 */
export const SyncChannelPanel: React.FC<SyncChannelPanelProps> = ({
    channelSettings,
    onChannelSettingChange,
}) => {
    const { t } = useTranslation();

    const primaryChannels: Array<{
        key: 'postAcceptFromContacts' | 'marketSyncEnabled' | 'wotShareViaSync';
        label: string;
        desc: string;
    }> = [
        {
            key: 'postAcceptFromContacts',
            label: t('settings.syncChannelPostLabel'),
            desc: t('settings.syncChannelPostDesc'),
        },
        {
            key: 'marketSyncEnabled',
            label: t('settings.syncChannelMarketLabel'),
            desc: t('settings.syncChannelMarketDesc'),
        },
        {
            key: 'wotShareViaSync',
            label: t('settings.syncChannelWotLabel'),
            desc: t('settings.syncChannelWotDesc'),
        },
    ];

    return (
        <div className="p-4 bg-bg-app rounded-2xl border border-theme-subtle space-y-3">
            <h4 className="text-xs font-bold text-theme-secondary uppercase tracking-wider">
                {t('settings.syncChannelsTitle')}
            </h4>

            <div className="space-y-2.5 pt-1">
                {primaryChannels.map((ch, idx) => (
                    <label
                        key={ch.key}
                        className={`flex items-start gap-3 cursor-pointer group ${
                            idx > 0 ? 'pt-1 border-t border-theme-subtle/50' : ''
                        }`}
                    >
                        <input
                            type="checkbox"
                            checked={channelSettings[ch.key]}
                            onChange={(e) => onChannelSettingChange(ch.key, e.target.checked)}
                            className="mt-0.5 rounded border-theme-subtle text-theme-primary focus:ring-theme-primary"
                        />
                        <div>
                            <span className="text-xs font-bold text-theme-primary group-hover:text-theme-accent">
                                {ch.label}
                            </span>
                            <p className="text-[11px] text-theme-light mt-0.5">{ch.desc}</p>
                        </div>
                    </label>
                ))}
            </div>
        </div>
    );
};
