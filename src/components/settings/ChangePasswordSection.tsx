import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { KeyRound, CheckCircle2, AlertTriangle } from 'lucide-react';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { AlertBanner } from '../ui/AlertBanner';
import { PasswordPairFields } from '../ui/PasswordPairFields';
import { authService } from '../../services/authService';
import { useSession } from '../../context/SessionContext';
import { isBackendError, translateError } from '../../utils/errorHelper';

export interface ChangePasswordSectionProps {
    hasQuickPin?: boolean;
    onPinReset?: () => void;
}

/**
 * Collapsible master-password rotation form.
 * Intentionally does NOT wrap the submission in `protectAction` because the user
 * supplies their current master password directly (`EXPLICIT_PASSWORD_REAUTH_COMMANDS`).
 * Passwords are never trimmed so whitespace remains significant.
 */
export const ChangePasswordSection: React.FC<ChangePasswordSectionProps> = ({
    hasQuickPin = false,
    onPinReset,
}) => {
    const { t } = useTranslation();
    const { folderName, refreshSessionStatus } = useSession();

    const [isOpen, setIsOpen] = useState(false);
    const [oldPassword, setOldPassword] = useState('');
    const [newPassword, setNewPassword] = useState('');
    const [confirmPassword, setConfirmPassword] = useState('');
    const [isSaving, setIsSaving] = useState(false);
    const [errorMsg, setErrorMsg] = useState('');
    const [successMsg, setSuccessMsg] = useState('');

    const isSameAsCurrent = oldPassword.length > 0 && newPassword.length > 0 && oldPassword === newPassword;
    const canSubmit =
        !isSaving &&
        oldPassword.length > 0 &&
        newPassword.length >= 8 &&
        newPassword === confirmPassword &&
        !isSameAsCurrent;

    const resetFields = () => {
        setOldPassword('');
        setNewPassword('');
        setConfirmPassword('');
    };

    const handleSubmit = async (e: React.FormEvent) => {
        e.preventDefault();
        setErrorMsg('');
        setSuccessMsg('');

        if (!oldPassword || newPassword.length < 8 || newPassword !== confirmPassword) {
            return;
        }
        if (oldPassword === newPassword) {
            setErrorMsg(t('settings.changePasswordSameAsCurrentError'));
            return;
        }

        setIsSaving(true);
        try {
            const result = await authService.changeProfilePassword(
                oldPassword,
                newPassword,
                folderName || undefined
            );
            await refreshSessionStatus?.();
            if (result.pinWasReset) {
                onPinReset?.();
                setSuccessMsg(t('settings.changePasswordSuccessPinReset'));
            } else {
                setSuccessMsg(t('settings.changePasswordSuccess'));
            }
            resetFields();
            setIsOpen(false);
        } catch (err) {
            if (isBackendError(err) && err.code === 'error.storage.uncertainOutcome') {
                await refreshSessionStatus?.();
                onPinReset?.();
            }
            setErrorMsg(translateError(err, t));
        } finally {
            setIsSaving(false);
        }
    };

    return (
        <div className="pt-4 border-t border-theme-subtle/50 space-y-3" data-testid="change-password-section">
            <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-0">
                    <h4 className="text-xs font-bold text-theme-secondary uppercase tracking-wider">
                        {t('settings.changePasswordTitle')}
                    </h4>
                    <p className="text-xs text-theme-light mt-0.5">
                        {t('settings.changePasswordDesc')}
                    </p>
                </div>
                {!isOpen && (
                    <Button
                        type="button"
                        variant="secondary"
                        size="sm"
                        onClick={() => {
                            setErrorMsg('');
                            setSuccessMsg('');
                            setIsOpen(true);
                        }}
                        data-testid="change-password-open-btn"
                        className="gap-2 shrink-0"
                    >
                        <KeyRound size={14} />
                        <span>{t('settings.changePasswordButton')}</span>
                    </Button>
                )}
            </div>

            {errorMsg && <AlertBanner variant="error">{errorMsg}</AlertBanner>}
            {successMsg && (
                <AlertBanner variant="success">
                    <span className="flex items-center gap-2" data-testid="change-password-success">
                        <CheckCircle2 size={16} className="shrink-0" />
                        <span>{successMsg}</span>
                    </span>
                </AlertBanner>
            )}

            {isOpen && (
                <form
                    onSubmit={handleSubmit}
                    className="space-y-4 pt-2 border-t border-theme-subtle/50"
                    data-testid="change-password-form"
                >
                    {hasQuickPin && (
                        <AlertBanner variant="warning">
                            <span className="flex items-start gap-2 text-xs" data-testid="change-password-pin-warning">
                                <AlertTriangle size={15} className="shrink-0 mt-0.5" />
                                <span>{t('settings.changePasswordPinResetHint')}</span>
                            </span>
                        </AlertBanner>
                    )}

                    <div className="space-y-1.5">
                        <label
                            htmlFor="change-pw-current-input"
                            className="block text-xs font-bold text-theme-secondary"
                        >
                            {t('settings.changePasswordCurrentLabel')}
                        </label>
                        <Input
                            id="change-pw-current-input"
                            data-testid="change-password-current-input"
                            type="password"
                            showToggle
                            value={oldPassword}
                            onChange={(e) => setOldPassword(e.target.value)}
                            placeholder={t('settings.changePasswordCurrentPlaceholder')}
                            autoComplete="current-password"
                            disabled={isSaving}
                            required
                        />
                    </div>

                    <PasswordPairFields
                        password={newPassword}
                        confirmPassword={confirmPassword}
                        onPasswordChange={setNewPassword}
                        onConfirmPasswordChange={setConfirmPassword}
                        passwordLabel={t('settings.changePasswordNewLabel')}
                        confirmLabel={t('settings.changePasswordNewConfirmLabel')}
                        passwordPlaceholder={t('settings.changePasswordNewPlaceholder')}
                        confirmPlaceholder={t('settings.changePasswordNewConfirmPlaceholder')}
                        minLength={8}
                        required
                        disabled={isSaving}
                        autoComplete="new-password"
                        passwordId="change-pw-new-input"
                        confirmId="change-pw-confirm-input"
                        passwordTestId="change-password-new-input"
                        confirmTestId="change-password-confirm-input"
                    />

                    {isSameAsCurrent && (
                        <p role="alert" data-testid="change-password-same-error" className="text-xs font-semibold text-theme-error">
                            {t('settings.changePasswordSameAsCurrentError')}
                        </p>
                    )}

                    <div className="flex flex-wrap justify-end gap-2 pt-1">
                        <Button
                            type="button"
                            variant="secondary"
                            size="sm"
                            onClick={() => {
                                setIsOpen(false);
                                resetFields();
                                setErrorMsg('');
                            }}
                            disabled={isSaving}
                            data-testid="change-password-cancel-btn"
                        >
                            {t('common.cancel')}
                        </Button>
                        <Button
                            type="submit"
                            variant="primary"
                            size="sm"
                            disabled={!canSubmit}
                            data-testid="change-password-submit-btn"
                        >
                            {isSaving ? t('common.saving') : t('settings.changePasswordButton')}
                        </Button>
                    </div>
                </form>
            )}
        </div>
    );
};
