// src/components/settings/UpdateSettingsCard.tsx
import React, { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { RefreshCw, ArrowUpCircle, CheckCircle2 } from 'lucide-react';
import type { FrontendUpdateSettingsDto, FrontendUpdateStatusDto } from '../../types';
import { updateService } from '../../services/updateService';
import { translateError } from '../../utils/errorHelper';
import { Card } from '../ui/Card';
import { Button } from '../ui/Button';
import { AlertBanner } from '../ui/AlertBanner';
import { UpdateBanner } from '../ui/UpdateBanner';

export interface UpdateSettingsCardProps {
    appVersion: string;
}

export const UpdateSettingsCard: React.FC<UpdateSettingsCardProps> = ({ appVersion }) => {
    const { t } = useTranslation();
    const [settings, setSettings] = useState<FrontendUpdateSettingsDto | null>(null);
    const [status, setStatus] = useState<FrontendUpdateStatusDto | null>(null);
    const [isChecking, setIsChecking] = useState(false);
    const [isTogglingAutoCheck, setIsTogglingAutoCheck] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [checkedNoUpdate, setCheckedNoUpdate] = useState(false);

    useEffect(() => {
        let mounted = true;
        updateService
            .getUpdateSettings()
            .then((res) => {
                if (mounted) setSettings(res);
            })
            .catch(() => {
                // Non-fatal in mocked or pre-initialized environments
            });
        return () => {
            mounted = false;
        };
    }, []);

    const handleManualCheck = async () => {
        setError(null);
        setCheckedNoUpdate(false);
        setIsChecking(true);
        try {
            const res = await updateService.checkForUpdates(true);
            setStatus(res);
            setSettings((prev) =>
                prev
                    ? {
                          ...prev,
                          autoCheckOptIn: res.autoCheckOptIn,
                          lastCheckedAt: res.lastCheckedAt,
                          distChannel: res.distChannel,
                          canDownloadInstaller: res.canDownloadInstaller,
                          syncLatestVersion: res.syncLatestVersion,
                          syncReleaseUrl: res.syncReleaseUrl,
                      }
                    : {
                          autoCheckOptIn: res.autoCheckOptIn,
                          lastCheckedAt: res.lastCheckedAt,
                          distChannel: res.distChannel,
                          canDownloadInstaller: res.canDownloadInstaller,
                          syncLatestVersion: res.syncLatestVersion,
                          syncReleaseUrl: res.syncReleaseUrl,
                      },
            );
            if (!res.updateAvailable) {
                setCheckedNoUpdate(true);
            }
        } catch (err) {
            setError(translateError(err, t));
        } finally {
            setIsChecking(false);
        }
    };

    const handleToggleAutoCheck = async () => {
        if (isTogglingAutoCheck) return;
        const nextVal = !(settings?.autoCheckOptIn ?? false);
        setError(null);
        setIsTogglingAutoCheck(true);
        try {
            const updated = await updateService.setUpdateAutoCheck(nextVal);
            setSettings(updated);
        } catch (err) {
            setError(translateError(err, t));
        } finally {
            setIsTogglingAutoCheck(false);
        }
    };

    const channelLabel = settings?.distChannel || 'dev';

    return (
        <div id="settings-updates-section">
            <Card
                header={
                    <div className="flex items-center justify-between gap-3 w-full">
                        <div className="flex items-center gap-2">
                            <ArrowUpCircle size={18} className="text-theme-primary" />
                            <span className="font-black text-xs uppercase tracking-widest">
                                {t('settings.updatesTitle', 'App updates')}
                            </span>
                        </div>
                        <span
                            data-testid="update-channel-badge"
                            className="font-mono text-[10px] px-2 py-0.5 rounded-full bg-slate-100 border border-theme-subtle text-theme-secondary"
                        >
                            v{appVersion} · {channelLabel}
                        </span>
                    </div>
                }
            >
                <div className="space-y-4">
                    <p className="text-xs text-theme-light leading-relaxed">
                        {t(
                            'settings.updatesDescription',
                            'Check manually for cryptographically signed releases without background telemetry.',
                        )}
                    </p>

                    <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 p-3.5 rounded-2xl bg-bg-app border border-theme-subtle">
                        <div className="space-y-0.5">
                            <label
                                htmlFor="update-auto-check-toggle"
                                className="text-xs font-bold text-theme-secondary cursor-pointer block"
                            >
                                {t(
                                    'settings.updateAutoCheckLabel',
                                    'Occasionally check for updates (at most once per week)',
                                )}
                            </label>
                            <p className="text-[11px] text-theme-light/80">
                                {t(
                                    'settings.updateAutoCheckHint',
                                    'Off by default. Sends only a neutral version manifest request without cookies or profile IDs.',
                                )}
                            </p>
                        </div>
                        <input
                            id="update-auto-check-toggle"
                            data-testid="update-auto-check-toggle"
                            type="checkbox"
                            role="switch"
                            aria-checked={settings?.autoCheckOptIn ?? false}
                            checked={settings?.autoCheckOptIn ?? false}
                            disabled={isTogglingAutoCheck}
                            onChange={() => void handleToggleAutoCheck()}
                            className="h-5 w-5 accent-theme-primary cursor-pointer shrink-0"
                        />
                    </div>

                    <div className="flex flex-wrap items-center gap-3">
                        <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            onClick={() => void handleManualCheck()}
                            disabled={isChecking}
                            data-testid="update-check-now-button"
                            className="gap-1.5 text-xs"
                        >
                            <RefreshCw size={13} className={isChecking ? 'animate-spin' : ''} />
                            <span>
                                {isChecking
                                    ? t('settings.updateChecking', 'Checking for updates…')
                                    : t('settings.updateCheckNowButton', 'Check for updates now')}
                            </span>
                        </Button>
                    </div>

                    {error && (
                        <AlertBanner variant="error" data-testid="update-check-error">
                            {error}
                        </AlertBanner>
                    )}

                    {checkedNoUpdate && !status?.updateAvailable && (
                        <AlertBanner
                            variant="success"
                            icon={<CheckCircle2 size={16} className="text-emerald-600 shrink-0" />}
                            data-testid="update-up-to-date-banner"
                        >
                            {t('settings.updateUpToDate', {
                                version: appVersion,
                                defaultValue: 'Your app (v{{version}}) is up to date.',
                            })}
                        </AlertBanner>
                    )}

                    {status?.updateAvailable && <UpdateBanner status={status} />}
                </div>
            </Card>
        </div>
    );
};
