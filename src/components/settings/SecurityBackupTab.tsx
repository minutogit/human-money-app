// src/components/settings/SecurityBackupTab.tsx
import React from 'react';
import { AppConfigDto, SecurityPolicyPatch } from '../../types';
import { BackupSettingsCard } from './BackupSettingsCard';
import { QuickPinCard } from './QuickPinCard';
import { IdentityRecoveryCard } from './IdentityRecoveryCard';
import { DangerZoneCard } from './DangerZoneCard';
import { SessionTimeoutControl } from './ViewAndLockCard';

export interface SecurityBackupTabProps {
    config: AppConfigDto | null;
    hasQuickPin?: boolean;
    onPinStatusChange?: (enabled: boolean) => void;
    onPatchSecurityPolicy: (patch: SecurityPolicyPatch) => Promise<boolean | void> | void;
    onConfigUpdated: (newConfig: AppConfigDto) => void;
}

export const SecurityBackupTab: React.FC<SecurityBackupTabProps> = ({
    config,
    hasQuickPin = false,
    onPinStatusChange,
    onPatchSecurityPolicy,
    onConfigUpdated,
}) => {
    return (
        <div className="space-y-8 animate-in fade-in slide-in-from-bottom-4 duration-500">
            {/* 1. Encrypted Profile Backups */}
            <div id="settings-backup-section">
                <BackupSettingsCard
                    config={config}
                    onConfigUpdated={onConfigUpdated}
                />
            </div>

            {/* 2. Identity Recovery Section */}
            <div id="settings-security-section">
                <IdentityRecoveryCard />
            </div>

            {/* 3. App Access & Lock (Quick PIN + Session Timeout bundled directly after backup) */}
            <div id="settings-access-section">
                <QuickPinCard
                    titleKey="settings.appAccessTitle"
                    onPinStatusChange={onPinStatusChange}
                    footer={
                        <div className="pt-4 border-t border-theme-subtle/50">
                            <SessionTimeoutControl
                                inputId="securityBackupTimeoutInput"
                                sessionTimeoutSeconds={config?.securityPolicy.sessionTimeoutSeconds ?? 600}
                                hasQuickPin={hasQuickPin}
                                onSaveTimeout={(seconds) =>
                                    onPatchSecurityPolicy({ sessionTimeoutSeconds: seconds })
                                }
                            />
                        </div>
                    }
                />
            </div>

            {/* 4. Danger Zone */}
            <div id="settings-danger-section">
                <DangerZoneCard />
            </div>
        </div>
    );
};

export default SecurityBackupTab;
