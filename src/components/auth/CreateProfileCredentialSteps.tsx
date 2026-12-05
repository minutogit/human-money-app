import React, { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
    Fingerprint,
    Info,
    Lock,
    RefreshCw,
    ShieldCheck,
    User,
} from 'lucide-react';
import { Button } from '../ui/Button';
import { Card } from '../ui/Card';
import { Input } from '../ui/Input';
import { PasswordPairFields } from '../ui/PasswordPairFields';

export interface ProfileCredentialsCardProps {
    profileName: string;
    password: string;
    confirmPassword: string;
    onProfileNameChange: (value: string) => void;
    onPasswordChange: (value: string) => void;
    onConfirmPasswordChange: (value: string) => void;
    passwordRef?: React.Ref<HTMLInputElement>;
}

/**
 * Shared profile name and access password pair card used across both standard
 * quick start and expert onboarding step 3.
 */
export const ProfileCredentialsCard: React.FC<ProfileCredentialsCardProps> = ({
    profileName,
    password,
    confirmPassword,
    onProfileNameChange,
    onPasswordChange,
    onConfirmPasswordChange,
    passwordRef,
}) => {
    const { t } = useTranslation();

    return (
        <Card
            header={
                <div className="flex items-center gap-2">
                    <Lock size={14} />
                    <span className="font-black text-[10px] uppercase tracking-widest">
                        {t('profile.profileDetails')}
                    </span>
                </div>
            }
        >
            <div className="space-y-4">
                <div className="space-y-2">
                    <label className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1.5">
                        <User size={10} /> {t('profile.profileLabel')}
                    </label>
                    <Input
                        value={profileName}
                        onChange={(e) => onProfileNameChange(e.target.value)}
                        placeholder={t('profile.profileNamePlaceholder')}
                        required
                    />
                </div>
                <PasswordPairFields
                    password={password}
                    confirmPassword={confirmPassword}
                    onPasswordChange={onPasswordChange}
                    onConfirmPasswordChange={onConfirmPasswordChange}
                    passwordLabel={t('profile.accessPassword')}
                    confirmLabel={t('profile.confirmPassword')}
                    passwordPlaceholder="••••••••"
                    confirmPlaceholder="••••••••"
                    passwordRef={passwordRef}
                    minLength={8}
                    showToggle
                    required
                />
            </div>
        </Card>
    );
};

export interface StandardQuickCreateStepProps {
    profileName: string;
    password: string;
    confirmPassword: string;
    isLoading: boolean;
    onProfileNameChange: (value: string) => void;
    onPasswordChange: (value: string) => void;
    onConfirmPasswordChange: (value: string) => void;
    onSubmit: (e: FormEvent) => void;
    onEnterExpertMode: () => void;
    onSwitchToLogin?: () => void;
}

/**
 * Standard beginner-friendly quick profile creation view.
 */
export const StandardQuickCreateStep: React.FC<StandardQuickCreateStepProps> = ({
    profileName,
    password,
    confirmPassword,
    isLoading,
    onProfileNameChange,
    onPasswordChange,
    onConfirmPasswordChange,
    onSubmit,
    onEnterExpertMode,
    onSwitchToLogin,
}) => {
    const { t } = useTranslation();

    return (
        <div className="space-y-6 sm:space-y-8 animate-in fade-in duration-500">
            <div className="text-center space-y-2">
                <h2 className="text-2xl font-black text-theme-primary tracking-tight">
                    {t('auth.standardCreationTitle')}
                </h2>
                <p className="text-sm font-medium text-theme-light">
                    {t('auth.standardCreationSubtitle')}
                </p>
            </div>

            <form onSubmit={onSubmit} className="space-y-6">
                <ProfileCredentialsCard
                    profileName={profileName}
                    password={password}
                    confirmPassword={confirmPassword}
                    onProfileNameChange={onProfileNameChange}
                    onPasswordChange={onPasswordChange}
                    onConfirmPasswordChange={onConfirmPasswordChange}
                />

                <div
                    data-testid="simple-mode-notice"
                    className="p-3.5 rounded-2xl bg-theme-primary/5 border border-theme-primary/15 text-xs text-theme-secondary leading-relaxed flex items-start gap-2.5"
                >
                    <Info size={16} className="text-theme-primary shrink-0 mt-0.5" />
                    <span>{t('profile.simpleModeNotice')}</span>
                </div>

                <Button
                    type="submit"
                    disabled={isLoading || !password || password !== confirmPassword}
                    data-testid="onboarding-finish-button"
                    className="w-full py-4 rounded-3xl shadow-premium-lg text-base gap-3"
                >
                    {isLoading ? (
                        <RefreshCw className="animate-spin" size={20} />
                    ) : (
                        <Fingerprint size={20} />
                    )}
                    {isLoading ? t('profile.creating') : t('profile.create')}
                </Button>
            </form>

            <div className="pt-4 border-t border-theme-primary/10 text-center space-y-3">
                <button
                    type="button"
                    onClick={onEnterExpertMode}
                    className="text-xs font-bold text-theme-light hover:text-theme-primary transition-colors underline cursor-pointer"
                >
                    {t('auth.expertOptionsLink')}
                </button>

                {onSwitchToLogin && (
                    <div>
                        <button
                            type="button"
                            onClick={onSwitchToLogin}
                            className="text-xs text-theme-light hover:text-theme-secondary transition-colors cursor-pointer"
                        >
                            {t('auth.backToLogin')}
                        </button>
                    </div>
                )}
            </div>
        </div>
    );
};

export interface ExpertDeviceSettingsCardProps {
    retainMnemonic: boolean;
    onRetainMnemonicChange: (retain: boolean) => void;
}

/**
 * Expert onboarding step 3 device settings card (mnemonic retention).
 */
export const ExpertDeviceSettingsCard: React.FC<ExpertDeviceSettingsCardProps> = ({
    retainMnemonic,
    onRetainMnemonicChange,
}) => {
    const { t } = useTranslation();

    return (
        <Card
            header={
                <div className="flex items-center gap-2">
                    <ShieldCheck size={14} />
                    <span className="font-black text-[10px] uppercase tracking-widest">
                        {t('profile.deviceSettings')}
                    </span>
                </div>
            }
        >
            <div className="space-y-4">
                <div className="flex items-start gap-2.5 py-1">
                    <input
                        id="checkbox-retain-mnemonic"
                        type="checkbox"
                        checked={!retainMnemonic}
                        onChange={(e) => onRetainMnemonicChange(!e.target.checked)}
                        className="mt-1 h-4.5 w-4.5 rounded border-theme-subtle text-theme-primary focus:ring-theme-primary/30 cursor-pointer"
                    />
                    <div className="flex flex-col">
                        <label
                            htmlFor="checkbox-retain-mnemonic"
                            className="text-xs font-bold text-theme-secondary cursor-pointer select-none"
                        >
                            {t('auth.doNotRetainMnemonic')}
                        </label>
                        <p className="text-[10px] font-medium text-theme-light leading-normal mt-0.5">
                            {t('auth.doNotRetainMnemonicHint')}
                        </p>
                    </div>
                </div>
            </div>
        </Card>
    );
};
