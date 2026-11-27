// src/components/ui/UpdateBanner.tsx
import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Download, ExternalLink, ShieldAlert, CheckCircle2 } from 'lucide-react';
import { openUrl } from '@tauri-apps/plugin-opener';
import type { FrontendUpdateDownloadResultDto, FrontendUpdateStatusDto } from '../../types';
import { updateService } from '../../services/updateService';
import { translateError } from '../../utils/errorHelper';
import { AlertBanner } from './AlertBanner';
import { Button } from './Button';

export interface UpdateBannerProps {
    status: FrontendUpdateStatusDto;
    onDismiss?: () => void;
    compact?: boolean;
}

export const UpdateBanner: React.FC<UpdateBannerProps> = ({
    status,
    onDismiss,
    compact = false,
}) => {
    const { t, i18n } = useTranslation();
    const [isDownloading, setIsDownloading] = useState(false);
    const [downloadResult, setDownloadResult] = useState<FrontendUpdateDownloadResultDto | null>(null);
    const [downloadError, setDownloadError] = useState<string | null>(null);

    if (!status.updateAvailable || !status.latestVersion) {
        return null;
    }

    const baseLang = (i18n.language || 'en').split('-')[0].toLowerCase();
    const notes =
        status.notesI18n[baseLang] ||
        status.notesI18n.en ||
        '';

    const canDownload = status.canDownloadInstaller && status.hasMatchingArtifact;
    const isAndroidApk = status.distChannel === 'apk';

    const handleDownload = async () => {
        setDownloadError(null);
        setIsDownloading(true);
        try {
            const res = await updateService.downloadVerifiedUpdate();
            setDownloadResult(res);
        } catch (err) {
            setDownloadError(translateError(err, t));
        } finally {
            setIsDownloading(false);
        }
    };

    const handleOpenRelease = async () => {
        if (!status.releaseUrl) return;
        try {
            await openUrl(status.releaseUrl);
        } catch {
            // Fallback silently if opener unavailable in test/web preview
        }
    };

    const ctaLabel = isAndroidApk
        ? t('settings.updateDownloadApkButton', 'Download verified APK')
        : t('settings.updateDownloadInstallerButton', 'Download & verify installer');

    return (
        <AlertBanner
            variant={status.security ? 'warning' : 'info'}
            onDismiss={onDismiss}
            data-testid="update-available-banner"
            title={
                <div className="flex flex-wrap items-center gap-2">
                    <span>
                        {t('settings.updateAvailableTitle', {
                            version: status.latestVersion,
                            defaultValue: 'Update available: v{{version}}',
                        })}
                    </span>
                    {status.security && (
                        <span
                            data-testid="update-security-badge"
                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-bold uppercase tracking-wide bg-amber-600 text-white"
                        >
                            <ShieldAlert size={11} />
                            {t('settings.updateSecurityBadge', 'Security update')}
                        </span>
                    )}
                </div>
            }
        >
            <div className={compact ? 'space-y-2' : 'space-y-2.5'}>
                {notes && <p className="text-xs leading-relaxed opacity-90">{notes}</p>}

                {status.requiresBackupNotice && (
                    <p
                        data-testid="update-backup-notice"
                        className="text-xs font-semibold px-2.5 py-1.5 rounded-lg bg-amber-500/15 border border-amber-500/30 text-amber-950"
                    >
                        {t(
                            'settings.updateBackupNotice',
                            'Recommended before updating: verify your recent backup copy.',
                        )}
                    </p>
                )}

                {downloadResult && (
                    <p
                        data-testid="update-download-success"
                        className="text-xs font-semibold flex items-center gap-1.5 text-emerald-800 bg-emerald-50 border border-emerald-200 px-2.5 py-1.5 rounded-lg"
                    >
                        <CheckCircle2 size={14} className="shrink-0" />
                        <span>
                            {downloadResult.savedToDownloadsOnly
                                ? t('settings.updateApkSavedNotice', {
                                      path: downloadResult.savedPath,
                                      defaultValue:
                                          'Verified APK saved — tap in Downloads to install ({{path}}).',
                                  })
                                : downloadResult.openedInstaller
                                  ? t('settings.updateInstallerOpened', {
                                        path: downloadResult.savedPath,
                                        defaultValue: 'Verified installer started ({{path}}).',
                                    })
                                  : t('settings.updateInstallerSavedOnly', {
                                        path: downloadResult.savedPath,
                                        defaultValue: 'Verified installer saved to {{path}}.',
                                    })}
                        </span>
                    </p>
                )}

                {downloadError && (
                    <p data-testid="update-download-error" className="text-xs font-semibold text-rose-700">
                        {downloadError}
                    </p>
                )}

                <div className="flex flex-wrap items-center gap-2 pt-0.5">
                    {canDownload ? (
                        <Button
                            type="button"
                            size="sm"
                            variant="primary"
                            onClick={() => void handleDownload()}
                            disabled={isDownloading}
                            data-testid="update-download-button"
                            className="gap-1.5 text-xs"
                        >
                            <Download size={13} />
                            <span>
                                {isDownloading
                                    ? t('settings.updateDownloading', 'Downloading & verifying…')
                                    : ctaLabel}
                            </span>
                        </Button>
                    ) : (
                        <span
                            data-testid="update-store-hint"
                            className="text-xs font-medium opacity-90"
                        >
                            {t(
                                'settings.updateStoreManagedHint',
                                'Update via your app store or package manager.',
                            )}
                        </span>
                    )}

                    {status.releaseUrl && (
                        <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            onClick={() => void handleOpenRelease()}
                            data-testid="update-release-link"
                            className="gap-1 text-xs bg-white/80"
                        >
                            <ExternalLink size={12} />
                            <span>{t('settings.updateReleaseNotesLink', 'Release notes')}</span>
                        </Button>
                    )}
                </div>
            </div>
        </AlertBanner>
    );
};
