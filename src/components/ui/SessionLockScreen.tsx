import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { Lock, LogOut } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { authService, SessionStatusDto } from '../../services/authService';
import { isBackendError, stringifyError, translateError } from '../../utils/errorHelper';
import { registerBackHandler } from '../../utils/mobileBackHandler';
import { Button } from './Button';
import { Input } from './Input';

interface SessionLockScreenProps {
    profileName: string;
    folderName?: string;
    credentialKind: 'password' | 'pin';
    onUnlocked: (status: SessionStatusDto) => void;
    onLogout: () => void;
}

/**
 * Fullscreen opaque lock screen shown immediately when the user locks the session manually.
 */
export function SessionLockScreen({
    profileName,
    folderName,
    credentialKind,
    onUnlocked,
    onLogout,
}: SessionLockScreenProps) {
    const { t } = useTranslation();
    const [activeKind, setActiveKind] = useState<'password' | 'pin'>(credentialKind);
    const [credential, setCredential] = useState('');
    const [isSubmitting, setIsSubmitting] = useState(false);
    const [errorMsg, setErrorMsg] = useState('');

    useEffect(() => {
        setActiveKind(credentialKind);
        setCredential('');
        setErrorMsg('');
    }, [credentialKind]);

    useEffect(() => registerBackHandler(() => true), []);

    const isPin = activeKind === 'pin';

    const handleSubmit = async (e: React.FormEvent) => {
        e.preventDefault();
        if (isSubmitting) return;
        setIsSubmitting(true);
        setErrorMsg('');
        try {
            let status: SessionStatusDto;
            if (isPin) {
                status = await authService.unlockSessionWithPin(credential, folderName);
            } else if (credentialKind === 'pin') {
                // Quick-PIN sessions have baseAccessMode !== 'full', so password unlock must elevate.
                status = await authService.elevateSessionWithPassword(credential);
            } else {
                status = await authService.unlockSession(credential);
            }
            onUnlocked(status);
        } catch (err) {
            const code = isBackendError(err) ? err.code : '';
            const msg = stringifyError(err);
            const isPinWiped =
                code === 'error.auth.pinWipedMaxAttempts' || msg.includes('pinWipedMaxAttempts');
            if (isPinWiped) {
                setActiveKind('password');
                setCredential('');
            }
            setErrorMsg(translateError(err, t));
        } finally {
            setIsSubmitting(false);
        }
    };

    const handleSwitchToPassword = () => {
        setActiveKind('password');
        setCredential('');
        setErrorMsg('');
    };

    return createPortal(
        <div
            data-testid="session-lock-screen"
            role="dialog"
            aria-modal="true"
            aria-labelledby="session-lock-title"
            className="fixed inset-0 z-[115] bg-bg-app flex items-center justify-center p-4"
        >
            <div className="w-full max-w-md rounded-3xl bg-white border border-theme-subtle shadow-xl p-6 space-y-5">
                <div className="flex flex-col items-center text-center gap-3">
                    <div className="w-14 h-14 rounded-2xl bg-theme-primary/10 text-theme-primary flex items-center justify-center">
                        <Lock size={26} />
                    </div>
                    <div className="space-y-1">
                        <h2 id="session-lock-title" className="text-xl font-black text-theme-secondary">
                            {t('auth.lockSession')}
                        </h2>
                        {profileName && (
                            <p className="text-xs font-bold text-theme-primary uppercase tracking-wider">
                                {profileName}
                            </p>
                        )}
                        <p className="text-xs text-theme-light">
                            {isPin ? t('auth.pinReauthDesc') : t('auth.enterPasswordToContinue')}
                        </p>
                    </div>
                </div>

                {errorMsg && (
                    <div
                        role="alert"
                        className="rounded-xl border border-rose-200 bg-rose-50 px-3 py-2 text-xs font-semibold text-rose-700"
                    >
                        {errorMsg}
                    </div>
                )}

                <form onSubmit={(e) => void handleSubmit(e)} className="space-y-4">
                    <Input
                        type="password"
                        showToggle={!isPin}
                        inputMode={isPin ? 'numeric' : undefined}
                        maxLength={isPin ? 8 : undefined}
                        value={credential}
                        disabled={isSubmitting}
                        data-testid="session-lock-credential-input"
                        onChange={(e) => {
                            const val = e.target.value;
                            setCredential(isPin ? val.replace(/\D/g, '').slice(0, 8) : val);
                        }}
                        placeholder={
                            isPin ? t('auth.enterQuickPinPlaceholder') : t('auth.walletPasswordPlaceholder')
                        }
                        autoFocus
                    />

                    {isPin && (
                        <div className="text-center">
                            <button
                                type="button"
                                data-testid="session-lock-switch-password"
                                disabled={isSubmitting}
                                onClick={handleSwitchToPassword}
                                className="text-xs font-semibold text-theme-primary hover:underline cursor-pointer disabled:opacity-50"
                            >
                                {t('auth.useMasterPasswordInstead')}
                            </button>
                        </div>
                    )}

                    <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                        <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            data-testid="session-lock-logout-btn"
                            disabled={isSubmitting}
                            onClick={onLogout}
                            className="gap-1.5"
                        >
                            <LogOut size={14} />
                            <span>{t('auth.logout')}</span>
                        </Button>

                        <Button
                            type="submit"
                            variant="primary"
                            size="sm"
                            data-testid="session-lock-unlock-btn"
                            disabled={isSubmitting || (isPin ? credential.length < 6 : !credential)}
                        >
                            {t('common.confirm')}
                        </Button>
                    </div>
                </form>
            </div>
        </div>,
        document.body,
    );
}
