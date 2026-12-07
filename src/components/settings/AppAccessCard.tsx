import React, { useCallback, useState } from 'react';
import { QuickPinCard } from './QuickPinCard';
import { ChangePasswordSection } from './ChangePasswordSection';
import { SessionTimeoutControl } from './ViewAndLockCard';

export interface AppAccessCardProps {
    inputId: string;
    sessionTimeoutSeconds: number;
    hasQuickPin?: boolean;
    onPinStatusChange?: (enabled: boolean) => void;
    onSaveTimeout: (seconds: number) => Promise<boolean | void> | void;
}

/**
 * Unified App Access & Lock card combining Quick-PIN management, master password
 * rotation, and session timeout settings for both Simple and Expert settings layouts.
 */
export const AppAccessCard: React.FC<AppAccessCardProps> = ({
    inputId,
    sessionTimeoutSeconds,
    hasQuickPin = false,
    onPinStatusChange,
    onSaveTimeout,
}) => {
    const [pinResetVersion, setPinResetVersion] = useState(0);

    const handlePinReset = useCallback(() => {
        setPinResetVersion((v) => v + 1);
        onPinStatusChange?.(false);
    }, [onPinStatusChange]);

    return (
        <div id="settings-access-section">
            <QuickPinCard
                titleKey="settings.appAccessTitle"
                pinResetVersion={pinResetVersion}
                onPinStatusChange={onPinStatusChange}
                footer={
                    <div className="space-y-4">
                        <ChangePasswordSection
                            hasQuickPin={hasQuickPin}
                            onPinReset={handlePinReset}
                        />
                        <div className="pt-4 border-t border-theme-subtle/50">
                            <SessionTimeoutControl
                                inputId={inputId}
                                sessionTimeoutSeconds={sessionTimeoutSeconds}
                                hasQuickPin={hasQuickPin}
                                onSaveTimeout={onSaveTimeout}
                            />
                        </div>
                    </div>
                }
            />
        </div>
    );
};
