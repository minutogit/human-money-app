import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { UpdateSettingsCard } from '../UpdateSettingsCard';
import { UpdateBanner } from '../../ui/UpdateBanner';
import { updateService } from '../../../services/updateService';
import { openUrl } from '@tauri-apps/plugin-opener';
import type { FrontendUpdateStatusDto } from '../../../types';

vi.mock('react-i18next', async () => {
    const { default: enTranslations } = await import('../../../locales/en.json');
    const translations = enTranslations as Record<string, string>;
    const stableT = (
        key: string,
        defaultOrOptions?: string | Record<string, unknown>,
        options?: Record<string, unknown>,
    ) => {
        const opts = typeof defaultOrOptions === 'object' ? defaultOrOptions : options;
        let val =
            translations[key] ||
            (typeof defaultOrOptions === 'string'
                ? defaultOrOptions
                : opts && typeof opts.defaultValue === 'string'
                  ? opts.defaultValue
                  : key);
        if (opts) {
            for (const [k, v] of Object.entries(opts)) {
                val = val.replace(new RegExp(`\\{\\{\\s*${k}\\s*\\}\\}`, 'g'), String(v));
            }
        }
        return val;
    };

    return {
        useTranslation: () => ({
            t: stableT,
            i18n: { language: 'de', changeLanguage: vi.fn() },
            ready: true,
        }),
    };
});

vi.mock('@tauri-apps/plugin-opener', () => ({
    openUrl: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('../../../services/updateService', () => ({
    updateService: {
        getUpdateSettings: vi.fn(),
        setUpdateAutoCheck: vi.fn(),
        checkForUpdates: vi.fn(),
        downloadVerifiedUpdate: vi.fn(),
    },
}));

function makeStatus(overrides: Partial<FrontendUpdateStatusDto> = {}): FrontendUpdateStatusDto {
    return {
        checked: true,
        currentVersion: '0.5.16',
        updateAvailable: true,
        latestVersion: '1.0.0',
        security: true,
        requiresBackupNotice: true,
        notesI18n: {
            de: 'Deutsche Release-Notiz',
            en: 'English release note',
        },
        distChannel: 'appimage',
        canDownloadInstaller: true,
        hasMatchingArtifact: true,
        artifactFilename: 'Human-Money-App_1.0.0_amd64.AppImage',
        artifactBytes: 42000000,
        releaseUrl: 'https://github.com/minutogit/human-money-app/releases/tag/v1.0.0',
        syncLatestVersion: '0.1.6',
        syncReleaseUrl: 'https://github.com/minutogit/humoco-sync/releases/tag/v0.1.6',
        lastCheckedAt: 1700000000,
        autoCheckOptIn: false,
        ...overrides,
    };
}

describe('UpdateSettingsCard & UpdateBanner', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(updateService.getUpdateSettings).mockResolvedValue({
            autoCheckOptIn: false,
            lastCheckedAt: null,
            distChannel: 'appimage',
            canDownloadInstaller: true,
            syncLatestVersion: null,
            syncReleaseUrl: null,
        });
    });

    it('renders installed version, opt-in toggle defaulting off, and triggers manual check', async () => {
        vi.mocked(updateService.checkForUpdates).mockResolvedValueOnce(
            makeStatus({ updateAvailable: false, latestVersion: '0.5.16' }),
        );
        vi.mocked(updateService.setUpdateAutoCheck).mockResolvedValueOnce({
            autoCheckOptIn: true,
            lastCheckedAt: null,
            distChannel: 'appimage',
            canDownloadInstaller: true,
            syncLatestVersion: null,
            syncReleaseUrl: null,
        });

        render(<UpdateSettingsCard appVersion="0.5.16" />);

        await waitFor(() => {
            expect(screen.getByTestId('update-channel-badge')).toHaveTextContent('v0.5.16 · appimage');
        });

        const toggle = screen.getByTestId('update-auto-check-toggle') as HTMLInputElement;
        expect(toggle.checked).toBe(false);

        fireEvent.click(toggle);
        await waitFor(() => {
            expect(updateService.setUpdateAutoCheck).toHaveBeenCalledWith(true);
            expect(toggle.checked).toBe(true);
        });

        fireEvent.click(screen.getByTestId('update-check-now-button'));
        await waitFor(() => {
            expect(updateService.checkForUpdates).toHaveBeenCalledWith(true);
            expect(screen.getByTestId('update-up-to-date-banner')).toBeInTheDocument();
        });
    });

    it('shows security badge, backup notice, localized notes, and desktop download flow', async () => {
        vi.mocked(updateService.downloadVerifiedUpdate).mockResolvedValueOnce({
            savedPath: '/home/alice/Downloads/Human-Money-App_1.0.0_amd64.AppImage',
            sha256: 'ab'.repeat(32),
            bytes: 42000000,
            openedInstaller: true,
            savedToDownloadsOnly: false,
            distChannel: 'appimage',
        });

        render(<UpdateBanner status={makeStatus({ distChannel: 'appimage' })} />);

        expect(screen.getByTestId('update-security-badge')).toBeInTheDocument();
        expect(screen.getByTestId('update-backup-notice')).toBeInTheDocument();
        expect(screen.getByText('Deutsche Release-Notiz')).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('update-download-button'));
        await waitFor(() => {
            expect(updateService.downloadVerifiedUpdate).toHaveBeenCalledTimes(1);
            expect(screen.getByTestId('update-download-success')).toHaveTextContent(
                '/home/alice/Downloads/Human-Money-App_1.0.0_amd64.AppImage',
            );
        });
    });

    it('shows Downloads-only APK guidance on apk channel and store hint without download on fdroid/deb', async () => {
        vi.mocked(updateService.downloadVerifiedUpdate).mockResolvedValueOnce({
            savedPath: '/storage/emulated/0/Download/Human-Money-App_1.0.0.apk',
            sha256: 'cd'.repeat(32),
            bytes: 30000000,
            openedInstaller: false,
            savedToDownloadsOnly: true,
            distChannel: 'apk',
        });

        const { rerender } = render(<UpdateBanner status={makeStatus({ distChannel: 'apk' })} />);
        const apkBtn = screen.getByTestId('update-download-button');
        expect(apkBtn).toHaveTextContent(/Download verified APK|Geprüfte APK/i);
        fireEvent.click(apkBtn);

        await waitFor(() => {
            expect(screen.getByTestId('update-download-success')).toHaveTextContent(/Downloads/i);
        });

        for (const storeChannel of ['fdroid', 'deb']) {
            rerender(
                <UpdateBanner
                    status={makeStatus({
                        distChannel: storeChannel,
                        canDownloadInstaller: false,
                        hasMatchingArtifact: false,
                    })}
                />,
            );
            expect(screen.queryByTestId('update-download-button')).not.toBeInTheDocument();
            expect(screen.getByTestId('update-store-hint')).toBeInTheDocument();
        }

        fireEvent.click(screen.getByTestId('update-release-link'));
        await waitFor(() => {
            expect(openUrl).toHaveBeenCalledWith(
                'https://github.com/minutogit/human-money-app/releases/tag/v1.0.0',
            );
        });
    });

    it('falls back to English release notes when locale is absent and displays translated check/download errors', async () => {
        vi.mocked(updateService.checkForUpdates).mockRejectedValueOnce({
            code: 'error.update.networkFailed',
            message: 'Network error',
            details: {},
        });

        render(<UpdateSettingsCard appVersion="0.5.16" />);

        fireEvent.click(screen.getByTestId('update-check-now-button'));
        await waitFor(() => {
            expect(screen.getByTestId('update-check-error')).toHaveTextContent(
                /network error|Netzwerk/i,
            );
        });

        vi.mocked(updateService.downloadVerifiedUpdate).mockRejectedValueOnce({
            code: 'error.update.hashMismatch',
            message: 'SHA-256 mismatch',
            details: {},
        });
        const enOnlyStatus = makeStatus({
            notesI18n: { en: 'Fallback English release note' },
            security: false,
            requiresBackupNotice: false,
        });
        render(<UpdateBanner status={enOnlyStatus} />);

        expect(screen.getByText('Fallback English release note')).toBeInTheDocument();
        expect(screen.queryByTestId('update-security-badge')).not.toBeInTheDocument();
        expect(screen.queryByTestId('update-backup-notice')).not.toBeInTheDocument();

        fireEvent.click(screen.getByTestId('update-download-button'));
        await waitFor(() => {
            expect(screen.getByTestId('update-download-error')).toHaveTextContent(/damaged or altered|beschädigt oder verändert/i);
        });
    });
});
