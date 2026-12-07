// src/components/settings/SecurityBackupTab.tsx
import React from 'react';
import { AppConfigDto, SecurityPolicyPatch } from '../../types';
import { BackupSettingsCard } from './BackupSettingsCard';
import { AppAccessCard } from './AppAccessCard';
import { IdentityRecoveryCard } from './IdentityRecoveryCard';
import { DangerZoneCard } from './DangerZoneCard';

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

            {/* 3. App Access & Lock (Quick PIN + Change Password + Session Timeout bundled directly after backup) */}
            <AppAccessCard
                inputId="securityBackupTimeoutInput"
                sessionTimeoutSeconds={config?.securityPolicy.sessionTimeoutSeconds ?? 600}
                hasQuickPin={hasQuickPin}
                onPinStatusChange={onPinStatusChange}
                onSaveTimeout={(seconds) =>
                    onPatchSecurityPolicy({ sessionTimeoutSeconds: seconds })
                }
            />

            {/* 4. Danger Zone */}
            <div id="settings-danger-section">
                <DangerZoneCard />
            </div>
        </div>
    );
};

export default SecurityBackupTab;
