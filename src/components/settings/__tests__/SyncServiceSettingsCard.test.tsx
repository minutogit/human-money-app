import { render, screen, waitFor, fireEvent, within, act } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { SyncServiceSettingsCard, normalizeSyncUrlInput } from '../SyncServiceSettingsCard';
import { UiModeProvider } from '../../../context/UiModeContext';
import { marketService } from '../../../services/marketService';
import { settingsService } from '../../../services/settingsService';
import { updateService } from '../../../services/updateService';
import { save } from '@tauri-apps/plugin-dialog';
import { writeFile } from '@tauri-apps/plugin-fs';
import { openUrl } from '@tauri-apps/plugin-opener';
import { copyToClipboard } from '../../../utils/clipboard';
import { SYNC_STATUS_UPDATED_EVENT } from '../../../utils/syncEvents';
import {
    AppConfigDto,
    FrontendDiscoveredSync,
    FrontendPublicSyncInfo,
    FrontendSyncAdminStatus,
    FrontendSyncDescriptor,
} from '../../../types';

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
            i18n: { language: 'en', changeLanguage: vi.fn() },
            ready: true,
        }),
    };
});

vi.mock('@tauri-apps/plugin-dialog', () => ({
    save: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-opener', () => ({
    openUrl: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('../../../utils/clipboard', () => ({
    copyToClipboard: vi.fn().mockResolvedValue(true),
}));

vi.mock('../../../services/marketService', () => ({
    marketService: {
        discoverAvailableSyncs: vi.fn(),
        getSyncAdminStatus: vi.fn(),
        probePublicSync: vi.fn(),
        savePublicSync: vi.fn(),
        removePublicSync: vi.fn(),
        deletePublicSyncAccount: vi.fn(),
        prepareSyncSetup: vi.fn(),
        getRustSyncConfig: vi.fn(),
        testSyncConnection: vi.fn(),
        finalizeSyncSetup: vi.fn(),
        updateSyncAdminConfig: vi.fn(),
        deleteSyncAdmin: vi.fn(),
        getSyncOverviewStatus: vi.fn(),
        probeContactSyncs: vi.fn().mockResolvedValue([]),
        setSelectedUploadSyncs: vi.fn().mockResolvedValue([]),
        exportSyncUpdateZip: vi.fn().mockResolvedValue([80, 75, 5, 6]),
    },
}));

vi.mock('../../../services/updateService', () => ({
    updateService: {
        getUpdateSettings: vi.fn().mockResolvedValue({
            autoCheckOptIn: false,
            lastCheckedAt: null,
            distChannel: 'dev',
            canDownloadInstaller: false,
            syncLatestVersion: null,
            syncReleaseUrl: null,
        }),
    },
}));

vi.mock('../../../services/settingsService', () => ({
    settingsService: {
        getConfig: vi.fn(),
        patchUiPreferences: vi.fn(),
    },
}));

const mockProtectAction = vi.fn(async <T,>(cb: (pw: string) => Promise<T>) => cb('mock-wallet-pw'));

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        protectAction: mockProtectAction,
    }),
    useOptionalSession: () => null,
}));

describe('SyncServiceSettingsCard Component', () => {
    const createDefaultConfig = (): AppConfigDto => ({
        uiPreferences: {
            uiMode: 'expert',
            lastUsedDirectory: null,
            balanceViewMode: 'spendable',
            marketShowUnknown: true,
            maxStoredCards: 2000,
            marketSendCardOnPayment: false,
            marketSyncEnabled: true,
            shareMinLevel: 1,
            marketPollWifiOnly: false,
            wotShareViaSync: true,
            postAcceptFromContacts: true,
            mediaAutoLoadMaxHops: 2,
        },
        securityPolicy: {
            sessionTimeoutSeconds: 300,
            privacyDefault: 'public',
            devModeUnlocked: false,
            autoBackupEnabled: true,
            syncBackupEnabled: true,
            backupSyncFolder: null,
            backupProtectionMode: null,
            marketSelectedSyncs: [],
            publicSyncs: [],
        },
        lifecycle: {
            pendingRestoreL2Reconciliation: false,
            backupDirty: false,
            lastBackupAt: null,
            lastSyncBackupAt: null,
        },
    });

    beforeEach(() => {
        vi.clearAllMocks();
        const cfg = createDefaultConfig();
        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([]);
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(null);
        vi.mocked(settingsService.getConfig).mockResolvedValue(cfg);
        vi.mocked(settingsService.patchUiPreferences).mockImplementation(async (patch) => ({
            ...cfg.uiPreferences,
            ...patch,
        }));
    });

    it('renders card header and default connected tab with channel toggles', async () => {
        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        expect(screen.getByText(/^(Sync-Dienst|Sync Service)$/i)).toBeInTheDocument();
        expect(screen.getByText(/Verbundene Dienste|Connected Services/i)).toBeInTheDocument();
        expect(screen.getByText(/Eigenen Dienst bereitstellen|Host Own Service/i)).toBeInTheDocument();

        // Check channel labels (Allow Backups duplicate removed in APP-UX-09 P6)
        expect(screen.getByText(/Postfach aktivieren|mailbox/i)).toBeInTheDocument();
        expect(screen.getByText(/Marktplatz.*synchronisieren|marketplace/i)).toBeInTheDocument();
        expect(screen.getAllByText(/Vertrauens(liste|einstufungen).*teilen|web of trust|trust ratings/i).length).toBeGreaterThan(0);
        expect(screen.queryByText(/Backups erlauben|Cloud-Sicherung nutzen|Allow Backups|Use Cloud Backup/i)).not.toBeInTheDocument();
    });

    it('toggles channel switch and calls settingsService.patchUiPreferences', async () => {
        const onUpdated = vi.fn();
        render(
            <SyncServiceSettingsCard
                config={createDefaultConfig()}
                onConfigUpdated={onUpdated}
            />
        );

        const mailboxToggle = screen.getByLabelText(/Postfach aktivieren|mailbox/i);
        expect(mailboxToggle).toBeChecked();

        fireEvent.click(mailboxToggle);

        await waitFor(() => {
            expect(settingsService.patchUiPreferences).toHaveBeenCalledWith(
                { postAcceptFromContacts: false },
                'mock-wallet-pw'
            );
            expect(onUpdated).toHaveBeenCalled();
        });
    });

    it('probes a public sync drop URL and adds it to publicSyncs', async () => {
        const probeInfo: FrontendPublicSyncInfo = {
            writeUrl: 'https://test-drop.org/sync.php',
            readUrl: 'https://test-drop.org/sync.php',
            dropPub: 'test-pubkey',
            accessPubkey: 'test-access-pubkey',
            authorizedChannels: ['mailbox', 'market', 'backup'],
        };
        vi.mocked(marketService.probePublicSync).mockResolvedValue(probeInfo);
        vi.mocked(marketService.savePublicSync).mockResolvedValue(probeInfo);

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const input = screen.getByPlaceholderText(/https:\/\//i);
        fireEvent.change(input, { target: { value: 'https://test-drop.org/sync.php' } });

        const probeBtn = screen.getByRole('button', { name: /Verbinden & Prüfen|Connect & Probe/i });
        fireEvent.click(probeBtn);

        await waitFor(() => {
            expect(marketService.probePublicSync).toHaveBeenCalledWith('https://test-drop.org/sync.php', 'mock-wallet-pw');
            expect(marketService.savePublicSync).toHaveBeenCalledWith(
                expect.objectContaining({
                    writeUrl: 'https://test-drop.org/sync.php',
                    enabled: true,
                }),
                'mock-wallet-pw'
            );
        });
    });

    it('switches to host tab and triggers setup ZIP generation', async () => {
        vi.mocked(save).mockResolvedValue('/tmp/humoco-sync-setup.zip');
        vi.mocked(writeFile).mockResolvedValue(undefined);
        vi.mocked(marketService.prepareSyncSetup).mockResolvedValue({
            descriptor: {
                writeUrl: '',
                readUrl: '',
                dropPub: 'abcd',
            },
            syncIndex: 0,
            dataDir: 'd-1234',
            adminPubkey: 'abcd',
            maxMembers: 300,
            maxTotalStorageMb: 2048,
            maxUserStorageMb: 25,
            policy: {
                directMin: 2,
                hop2Enabled: true,
                bridgeMin: 2,
                hop2Min: 2,
            },
            zipBase64: globalThis.btoa('PK\x03\x04test'),
            rustConfigToml: '',
        });

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const hostTabBtn = screen.getByRole('tab', { name: /Eigenen Dienst bereitstellen|Host Own Service/i });
        fireEvent.click(hostTabBtn);

        await waitFor(() => {
            expect(screen.getByRole('button', { name: /humoco-sync-setup\.zip herunterladen|Download humoco-sync-setup\.zip/i })).toBeInTheDocument();
        });

        expect(screen.getByLabelText(/Gesamtspeicher \(MB\)|Total Storage \(MB\)/i)).toHaveValue(2048);
        expect(screen.getByLabelText(/Max\. Mitglieder|Max Members/i)).toHaveValue(300);
        expect(screen.getByLabelText(/Limit pro Nutzer \(MB\)|Limit per User \(MB\)/i)).toHaveValue(25);

        const downloadBtn = screen.getByRole('button', { name: /humoco-sync-setup\.zip herunterladen|Download humoco-sync-setup\.zip/i });
        fireEvent.click(downloadBtn);

        await waitFor(() => {
            expect(marketService.prepareSyncSetup).toHaveBeenCalledWith(
                expect.objectContaining({
                    maxMembers: 300,
                    maxTotalStorageMb: 2048,
                    maxUserStorageMb: 25,
                }),
                'mock-wallet-pw'
            );
            expect(save).toHaveBeenCalled();
            expect(writeFile).toHaveBeenCalledWith(
                '/tmp/humoco-sync-setup.zip',
                Uint8Array.from('PK\x03\x04test', (c) => c.charCodeAt(0))
            );
        });
    });

    it('renders active admin dashboard when admin status is returned', async () => {
        const mockAdmin: FrontendSyncAdminStatus = {
            descriptor: {
                readUrl: 'https://my-space.org/sync.php',
                writeUrl: 'https://my-space.org/sync.php',
                dropPub: 'ed25519-public-key',
            },
            adminPubkey: 'admin-pubkey',
            dataDir: 'data',
            maxMembers: 300,
            maxTotalStorageMb: 50,
            maxUserStorageMb: 25,
            usedBytes: 10 * 1024 * 1024,
            softWarning: false,
            cardPolicy: {
                directMin: 2,
                hop2Enabled: true,
                bridgeMin: 2,
                hop2Min: 2,
            },
            allow: [],
            totalMemberCount: 15,
        };

        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(mockAdmin);

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const hostTabBtn = screen.getByRole('tab', { name: /Eigenen Dienst bereitstellen|Host Own Service/i });
        fireEvent.click(hostTabBtn);

        await waitFor(() => {
            expect(screen.getByText(/Eigener Sync-Dienst ist aktiv|Own Sync Service Active/i)).toBeInTheDocument();
            expect(screen.getByText(/15 \/ 300/)).toBeInTheDocument();
            expect(screen.getByText(/10 \/ 50 MB/)).toBeInTheDocument();
            expect(screen.getByText(/Zugriffsregeln.*aktualisieren|Update Access Rules on Server/i)).toBeInTheDocument();
            expect(screen.getByText(/Dienst löschen|Delete/i)).toBeInTheDocument();
        });
    });

    it('allows editing policy options and updates them on the active server', async () => {
        const mockAdmin: FrontendSyncAdminStatus = {
            descriptor: {
                readUrl: 'https://my-space.org/sync.php',
                writeUrl: 'https://my-space.org/sync.php',
                dropPub: 'ed25519-public-key',
            },
            adminPubkey: 'admin-pubkey',
            dataDir: 'data',
            maxMembers: 300,
            maxTotalStorageMb: 50,
            maxUserStorageMb: 25,
            usedBytes: 10 * 1024 * 1024,
            softWarning: false,
            cardPolicy: {
                directMin: 2,
                hop2Enabled: true,
                bridgeMin: 2,
                hop2Min: 2,
            },
            allow: [],
            totalMemberCount: 15,
        };

        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(mockAdmin);
        vi.mocked(marketService.updateSyncAdminConfig).mockResolvedValue({
            ...mockAdmin,
            cardPolicy: {
                directMin: 3,
                hop2Enabled: true,
                bridgeMin: 3,
                hop2Min: 1,
            },
        });

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const hostTabBtn = screen.getByRole('tab', { name: /Eigenen Dienst bereitstellen|Host Own Service/i });
        fireEvent.click(hostTabBtn);

        await waitFor(() => {
            expect(screen.getByText(/Zugriffsregeln|Access Rules/i)).toBeInTheDocument();
        });

        // Select level 3 and update storage/member quotas
        const directMinSelect = screen.getByRole('combobox', { name: /Welche deiner Kontakte|Which contacts/i });
        fireEvent.change(directMinSelect, { target: { value: '3' } });
        expect(directMinSelect).toHaveValue('3');

        const totalStorageInput = screen.getByLabelText(/Gesamtspeicher \(MB\)|Total Storage \(MB\)/i);
        fireEvent.change(totalStorageInput, { target: { value: '4096' } });
        const maxMembersInput = screen.getByLabelText(/Max\. Mitglieder|Max Members/i);
        fireEvent.change(maxMembersInput, { target: { value: '500' } });
        const maxUserInput = screen.getByLabelText(/Limit pro Nutzer \(MB\)|Limit per User \(MB\)/i);
        fireEvent.change(maxUserInput, { target: { value: '30' } });

        // Click update rules
        const updateBtn = screen.getByRole('button', { name: /Zugriffsregeln.*aktualisieren|Update Access Rules on Server/i });
        fireEvent.click(updateBtn);

        await waitFor(() => {
            expect(marketService.updateSyncAdminConfig).toHaveBeenCalledWith(
                expect.objectContaining({
                    cardPolicy: expect.objectContaining({
                        directMin: 3,
                    }),
                    maxMembers: 500,
                    maxTotalStorageMb: 4096,
                    maxUserStorageMb: 30,
                }),
                true,
                'mock-wallet-pw'
            );
        });
    });

    it('intelligently auto-completes https and sync.php in host setup and does not remove url on failure', async () => {
        vi.mocked(marketService.testSyncConnection).mockResolvedValueOnce({
            success: false,
            message: 'Server unreachable',
            writeOk: false,
            readOk: false,
        });

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const hostTabBtn = screen.getByRole('tab', { name: /Eigenen Dienst bereitstellen|Host Own Service/i });
        fireEvent.click(hostTabBtn);

        // Find the host url input
        const input = screen.getByPlaceholderText(/your-domain\.com\/sync|dein-webspace\.de\/sync/i);
        expect(input).toBeInTheDocument();

        // Enter domain without https and without sync.php
        fireEvent.change(input, { target: { value: 'my-custom-host.org/sync' } });

        // Check that detected sync url preview is displayed
        await waitFor(() => {
            expect(screen.getByText('https://my-custom-host.org/sync/sync.php')).toBeInTheDocument();
        });

        // Click test connection & activate
        const testBtn = screen.getByRole('button', { name: /Test Connection & Activate|Verbindung testen & aktivieren/i });
        fireEvent.click(testBtn);

        await waitFor(() => {
            expect(marketService.testSyncConnection).toHaveBeenCalledWith('https://my-custom-host.org/sync/sync.php', 'mock-wallet-pw');
        });

        // Verify the input still contains the entered/normalized URL (NOT cleared/removed!)
        expect(input).toHaveValue('https://my-custom-host.org/sync/sync.php');
        expect(screen.getByText(/Server unreachable/i)).toBeInTheDocument();
    });

    it('normalizes various input formats with normalizeSyncUrlInput helper', () => {
        expect(normalizeSyncUrlInput('')).toBe('');
        expect(normalizeSyncUrlInput('   ')).toBe('');
        expect(normalizeSyncUrlInput('dein-webspace.de')).toBe('https://dein-webspace.de/sync.php');
        expect(normalizeSyncUrlInput('dein-webspace.de/')).toBe('https://dein-webspace.de/sync.php');
        expect(normalizeSyncUrlInput('dein-webspace.de/sync')).toBe('https://dein-webspace.de/sync/sync.php');
        expect(normalizeSyncUrlInput('dein-webspace.de/sync/')).toBe('https://dein-webspace.de/sync/sync.php');
        expect(normalizeSyncUrlInput('https://dein-webspace.de/sync/sync.php')).toBe('https://dein-webspace.de/sync/sync.php');
        expect(normalizeSyncUrlInput('https://dein-webspace.de/sync/sync.php/')).toBe('https://dein-webspace.de/sync/sync.php');
        expect(normalizeSyncUrlInput('http://mein-server.de/sync')).toBe('https://mein-server.de/sync/sync.php');
        expect(normalizeSyncUrlInput('http://localhost:8080/sync')).toBe('http://localhost:8080/sync/sync.php');
        expect(normalizeSyncUrlInput('http://127.0.0.1:9000')).toBe('http://127.0.0.1:9000/sync.php');
        expect(normalizeSyncUrlInput('https://example.com:443/sync')).toBe('https://example.com/sync/sync.php');
        expect(normalizeSyncUrlInput('Hier mein Sync: https://sync.example.org/sync.php!')).toBe('https://sync.example.org/sync.php');
        expect(normalizeSyncUrlInput('Sync-Link: https://example.org/test?foo=1)')).toBe('https://example.org/test/sync.php');
    });

    it('renders discovered drops with non-contradictory titles and status badges', async () => {
        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([
            {
                descriptor: {
                    readUrl: 'https://friend1.org/data',
                    writeUrl: 'https://friend1.org/sync.php',
                    dropPub: 'pk1',
                    status: 'pending_auth',
                    failCount: 0,
                },
                isAuthorized: false,
                isSelected: false,
                sourceLabel: 'Alice',
                status: 'pending_auth',
            },
            {
                descriptor: {
                    readUrl: 'https://friend2.org/data',
                    writeUrl: 'https://friend2.org/sync.php',
                    dropPub: 'pk2',
                    status: 'unreachable',
                    failCount: 1,
                },
                isAuthorized: false,
                isSelected: false,
                sourceLabel: 'Bob',
                status: 'unreachable',
            },
            {
                descriptor: {
                    readUrl: 'https://friend3.org/data',
                    writeUrl: 'https://friend3.org/sync.php',
                    dropPub: 'pk3',
                    status: 'active',
                    failCount: 0,
                },
                isAuthorized: true,
                isSelected: true,
                sourceLabel: 'Carol',
                status: 'active',
            },
        ]);

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        await waitFor(() => {
            // Host/port shown as primary title with honest "Via <Contact>" provenance badge
            expect(screen.getByText('friend1.org')).toBeInTheDocument();
            expect(screen.getByText('friend2.org')).toBeInTheDocument();
            expect(screen.getByText('friend3.org')).toBeInTheDocument();
            expect(screen.getByText('Via Alice')).toBeInTheDocument();
            expect(screen.getByText('Via Bob')).toBeInTheDocument();
            expect(screen.getByText('Via Carol')).toBeInTheDocument();
            expect(screen.queryByText(/Sync service of/i)).not.toBeInTheDocument();

            // Check badges
            expect(screen.getByText('Reachable, not authorized')).toBeInTheDocument();
            expect(screen.getByText('Unreachable (offline)')).toBeInTheDocument();
            expect(screen.getAllByText('Connected').length).toBeGreaterThan(0);
        });
    });

    it('opens registration URL with key and re-checks authorization for public syncs', async () => {
        const publicConfig = createDefaultConfig();
        publicConfig.securityPolicy.publicSyncs = [
            {
                writeUrl: 'https://community.example.org/sync.php',
                readUrl: 'https://community.example.org/data',
                dropPub: 'a'.repeat(64),
                registerUrl: 'https://community.example.org/register',
                accessPubkey: 'b'.repeat(64),
                enabled: false,
                authorizedChannels: [],
                status: 'pending_auth',
            },
        ];
        vi.mocked(settingsService.getConfig).mockResolvedValue(publicConfig);
        vi.mocked(marketService.probePublicSync).mockResolvedValue({
            writeUrl: 'https://community.example.org/sync.php',
            readUrl: 'https://community.example.org/data',
            dropPub: 'a'.repeat(64),
            registerUrl: 'https://community.example.org/register',
            accessPubkey: 'b'.repeat(64),
            authorizedChannels: ['card', 'wot', 'backup', 'post'],
        });
        vi.mocked(marketService.savePublicSync).mockResolvedValue({
            writeUrl: 'https://community.example.org/sync.php',
            readUrl: 'https://community.example.org/data',
            dropPub: 'a'.repeat(64),
            registerUrl: 'https://community.example.org/register',
            accessPubkey: 'b'.repeat(64),
            authorizedChannels: ['card', 'wot', 'backup', 'post'],
        });

        render(
            <SyncServiceSettingsCard
                config={publicConfig}
                onConfigUpdated={vi.fn()}
            />
        );

        const openRegBtn = await screen.findByRole('button', { name: /Unlock on website/i });
        fireEvent.click(openRegBtn);
        await waitFor(() => {
            expect(openUrl).toHaveBeenCalledWith(
                `https://community.example.org/register?key=${'b'.repeat(64)}`
            );
        });

        const copyKeyBtn = screen.getByRole('button', { name: /Copy key/i });
        fireEvent.click(copyKeyBtn);
        await waitFor(() => {
            expect(copyToClipboard).toHaveBeenCalledWith('b'.repeat(64));
        });

        const checkAuthBtn = screen.getByRole('button', { name: /Check activation/i });
        fireEvent.click(checkAuthBtn);
        await waitFor(() => {
            expect(marketService.probePublicSync).toHaveBeenCalledWith('https://community.example.org/sync.php', 'mock-wallet-pw');
            expect(marketService.savePublicSync).toHaveBeenCalledWith(
                expect.objectContaining({
                    writeUrl: 'https://community.example.org/sync.php',
                    enabled: true,
                }),
                'mock-wallet-pw'
            );
        });
    });

    it('opens delete confirmation dialog for public syncs and respects deleteRemoteSlots checkbox', async () => {
        const publicConfig = createDefaultConfig();
        publicConfig.securityPolicy.publicSyncs = [
            {
                writeUrl: 'https://community.example.org/sync.php',
                readUrl: 'https://community.example.org/data',
                dropPub: 'a'.repeat(64),
                accessPubkey: 'b'.repeat(64),
                enabled: true,
                authorizedChannels: ['card', 'post'],
                status: 'active',
            },
        ];
        let currentConfig: AppConfigDto = publicConfig;
        vi.mocked(settingsService.getConfig).mockImplementation(async () => currentConfig);
        vi.mocked(marketService.removePublicSync).mockImplementation(async () => {
            currentConfig = {
                ...publicConfig,
                securityPolicy: {
                    ...publicConfig.securityPolicy,
                    publicSyncs: [],
                },
            };
        });

        render(
            <SyncServiceSettingsCard
                config={publicConfig}
                onConfigUpdated={vi.fn()}
            />
        );

        const deleteTrigger = await screen.findByRole('button', { name: 'Delete' });
        fireEvent.click(deleteTrigger);

        const dialog = await screen.findByRole('dialog');
        const remoteCheckbox = within(dialog).getByRole('checkbox', {
            name: /Also delete all my stored data/i,
        });
        expect(remoteCheckbox).toBeChecked();

        // Uncheck and verify false is passed
        fireEvent.click(remoteCheckbox);
        expect(remoteCheckbox).not.toBeChecked();

        const confirmBtn = within(dialog).getByRole('button', { name: /^Delete$/i });
        fireEvent.click(confirmBtn);

        await waitFor(() => {
            expect(marketService.removePublicSync).toHaveBeenCalledWith(
                'https://community.example.org/sync.php',
                false,
                'mock-wallet-pw'
            );
        });
    });

    it('copies Rust config.toml from the Host setup wizard', async () => {
        const sampleToml = '[server]\nadmin_pubkey = "abcd"\n';
        vi.mocked(marketService.prepareSyncSetup).mockResolvedValue({
            descriptor: {
                writeUrl: '',
                readUrl: '',
                dropPub: 'abcd',
            },
            syncIndex: 0,
            dataDir: 'd-1234',
            adminPubkey: 'abcd',
            maxMembers: 300,
            maxTotalStorageMb: 2048,
            maxUserStorageMb: 25,
            policy: {
                directMin: 2,
                hop2Enabled: true,
                bridgeMin: 2,
                hop2Min: 2,
            },
            zipBase64: '',
            rustConfigToml: sampleToml,
        });

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const hostTabBtn = screen.getByRole('tab', { name: /Eigenen Dienst bereitstellen|Host Own Service/i });
        fireEvent.click(hostTabBtn);

        const copyTomlBtn = await screen.findByRole('button', { name: /Copy Rust config\.toml/i });
        fireEvent.click(copyTomlBtn);

        await waitFor(() => {
            expect(marketService.prepareSyncSetup).toHaveBeenCalled();
            expect(copyToClipboard).toHaveBeenCalledWith(sampleToml);
        });
    });

    it('renders concise PHP ZIP and Rust config.toml setup instructions in host wizard', async () => {
        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const hostTabBtn = screen.getByRole('tab', { name: /Eigenen Dienst bereitstellen|Host Own Service/i });
        fireEvent.click(hostTabBtn);

        expect(await screen.findByText(/Next steps before entering the URL below:/i)).toBeInTheDocument();
        expect(screen.getByText(/PHP webspace \(humoco-sync-setup\.zip\)/i)).toBeInTheDocument();
        expect(screen.getByText(/Rust server \(config\.toml\)/i)).toBeInTheDocument();
    });

    it('H13: keeps delete confirmation dialog open and renders remote error when remote delete fails', async () => {
        const publicConfig = createDefaultConfig();
        publicConfig.securityPolicy.publicSyncs = [
            {
                writeUrl: 'https://community.example.org/sync.php',
                readUrl: 'https://community.example.org/data',
                dropPub: 'a'.repeat(64),
                accessPubkey: 'b'.repeat(64),
                enabled: true,
                authorizedChannels: ['card', 'post'],
                status: 'active',
            },
        ];
        vi.mocked(settingsService.getConfig).mockResolvedValue(publicConfig);
        const remoteErr = {
            code: 'error.sync.remoteDeleteFailed',
            message: 'Remote cleanup HTTP 500',
            details: { error: 'Remote cleanup HTTP 500' },
        };
        vi.mocked(marketService.removePublicSync).mockRejectedValue(remoteErr);

        render(
            <SyncServiceSettingsCard
                config={publicConfig}
                onConfigUpdated={vi.fn()}
            />
        );

        const deleteTrigger = await screen.findByRole('button', { name: 'Delete' });
        fireEvent.click(deleteTrigger);

        const dialog = await screen.findByRole('dialog');
        const confirmBtn = within(dialog).getByRole('button', { name: /^Delete$/i });
        fireEvent.click(confirmBtn);

        await waitFor(() => {
            expect(marketService.removePublicSync).toHaveBeenCalledWith(
                'https://community.example.org/sync.php',
                true,
                'mock-wallet-pw'
            );
        });

        const errBanner = await within(dialog).findByTestId('public-sync-delete-error');
        expect(errBanner).toHaveTextContent(
            'Remote sync deletion failed; local sync settings were preserved: Remote cleanup HTTP 500'
        );
        expect(screen.getByRole('dialog')).toBeInTheDocument();

        fireEvent.click(within(dialog).getByRole('button', { name: /Cancel/i }));
        await waitFor(() => {
            expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
        });

        fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
        const reopenedDialog = await screen.findByRole('dialog');
        expect(within(reopenedDialog).queryByTestId('public-sync-delete-error')).not.toBeInTheDocument();
    });

    it('S11-F1: renders camelCase SyncRevocationNotice fields on host admin panel', async () => {
        const mockAdmin: FrontendSyncAdminStatus = {
            descriptor: {
                readUrl: 'https://my-space.org/sync.php',
                writeUrl: 'https://my-space.org/sync.php',
                dropPub: 'ed25519-public-key',
            },
            adminPubkey: 'admin-pubkey',
            dataDir: 'data',
            maxMembers: 300,
            maxTotalStorageMb: 50,
            maxUserStorageMb: 25,
            usedBytes: 10 * 1024 * 1024,
            softWarning: false,
            cardPolicy: {
                directMin: 2,
                hop2Enabled: true,
                bridgeMin: 2,
                hop2Min: 2,
            },
            allow: [],
            totalMemberCount: 15,
            revocation: {
                dropPub: 'ed25519-public-key',
                writeUrl: 'https://my-space.org/sync.php',
                issuedAt: 1700000000,
                effectiveAt: 1700100000,
                reason: 'Server migration to new host',
                replacement: {
                    writeUrl: 'https://replacement.example/sync.php',
                    readUrl: 'https://replacement.example/data',
                    dropPub: 'replacement-drop-pub',
                },
                signature: 'sig-hex',
            },
        };

        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(mockAdmin);

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const hostTabBtn = screen.getByRole('tab', { name: /Eigenen Dienst bereitstellen|Host Own Service/i });
        fireEvent.click(hostTabBtn);

        expect(await screen.findByText('Server migration to new host')).toBeInTheDocument();
        expect(screen.getByText(/→ https:\/\/replacement\.example\/sync\.php/)).toBeInTheDocument();
    });

    it('probes contact syncs at most once on mount even when discovered drops are unverified', async () => {
        const unverifiedDrop: FrontendDiscoveredSync = {
            descriptor: {
                readUrl: 'https://friend.example/data',
                writeUrl: 'https://friend.example/sync.php',
                dropPub: 'c'.repeat(64),
                status: 'unverified',
                failCount: 0,
            },
            status: 'unverified',
            sourceLabel: 'Bob',
            isSelected: false,
            isAuthorized: false,
        };
        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([unverifiedDrop]);

        let resolveProbe!: (val: FrontendSyncDescriptor[]) => void;
        vi.mocked(marketService.probeContactSyncs).mockImplementationOnce(
            () =>
                new Promise((resolve) => {
                    resolveProbe = resolve;
                })
        );

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        await waitFor(() => {
            expect(marketService.probeContactSyncs).toHaveBeenCalledTimes(1);
        });

        // A sync-status update event while probe is in-flight reloads discovery
        // without triggering a duplicate probeContactSyncs call.
        act(() => {
            window.dispatchEvent(new CustomEvent(SYNC_STATUS_UPDATED_EVENT));
        });

        await waitFor(() => {
            expect(marketService.discoverAvailableSyncs).toHaveBeenCalledTimes(2);
        });
        expect(marketService.probeContactSyncs).toHaveBeenCalledTimes(1);

        await act(async () => {
            resolveProbe([]);
        });

        expect(marketService.probeContactSyncs).toHaveBeenCalledTimes(1);
    });

    it('saves unauthorized public sync drop with enabled=false and shows unauthorized status', async () => {
        const unauthInfo: FrontendPublicSyncInfo = {
            writeUrl: 'https://unauth.example/sync.php',
            readUrl: 'https://unauth.example/data',
            dropPub: 'pk-unauth',
            accessPubkey: 'ak-unauth',
            authorizedChannels: [],
        };
        vi.mocked(marketService.probePublicSync).mockResolvedValue(unauthInfo);
        vi.mocked(marketService.savePublicSync).mockResolvedValue(unauthInfo);

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        fireEvent.change(screen.getByPlaceholderText(/https:\/\//i), {
            target: { value: 'https://unauth.example/sync.php' },
        });
        fireEvent.click(screen.getByRole('button', { name: /Verbinden & Prüfen|Connect & Probe/i }));

        await waitFor(() => {
            expect(marketService.savePublicSync).toHaveBeenCalledWith(
                {
                    writeUrl: 'https://unauth.example/sync.php',
                    readUrl: 'https://unauth.example/data',
                    dropPub: 'pk-unauth',
                    registerUrl: undefined,
                    enabled: false,
                },
                'mock-wallet-pw'
            );
            expect(
                screen.getByText(
                    'Server reachable, but your key is not authorized yet. Ask the operator to set your contact to trusted.'
                )
            ).toBeInTheDocument();
        });
    });

    it('reverts channel toggle and renders error feedback when patchUiPreferences rejects', async () => {
        vi.mocked(settingsService.patchUiPreferences).mockRejectedValueOnce({
            code: 'error.auth.sessionTimeout',
            message: 'raw session error',
        });

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard
                    config={createDefaultConfig()}
                    onConfigUpdated={vi.fn()}
                />
            </UiModeProvider>
        );

        const mailboxToggle = screen.getByLabelText(/Postfach aktivieren|mailbox/i) as HTMLInputElement;
        expect(mailboxToggle).toBeChecked();

        fireEvent.click(mailboxToggle);

        await waitFor(() => {
            expect(mailboxToggle).toBeChecked();
            expect(
                screen.getByText('Session timed out. Please provide your password.')
            ).toBeInTheDocument();
        });
        expect(screen.queryByText('raw session error')).not.toBeInTheDocument();
    });

    it('renders unified priority badges, reorders entries, pauses #1, and resets custom priority', async () => {
        const cfg = createDefaultConfig();
        const mkDrop = (
            url: string,
            label: string,
            rank: number | null,
            isPaused = false,
            hasCustomPriority = false,
        ): FrontendDiscoveredSync => ({
            descriptor: {
                readUrl: `${url}/d`,
                writeUrl: `${url}/sync.php`,
                dropPub: 'a'.repeat(64),
                status: 'active',
                failCount: 0,
            },
            isAuthorized: true,
            isSelected: rank !== null,
            sourceLabel: label,
            status: 'active',
            kind: label === 'Own' ? 'own' : 'contact',
            trustLevel: label === 'Own' ? null : 3,
            isPaused,
            activeRank: rank,
            hasCustomPriority,
        });

        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([
            mkDrop('https://own.example', 'Own', 1, false, true),
            mkDrop('https://alice.example', 'Alice', 2, false, true),
            mkDrop('https://bob.example', 'Bob', 3, false, true),
            mkDrop('https://carol.example', 'Carol', null, false, true),
        ]);
        const setSelectedMock = vi.mocked(marketService.setSelectedUploadSyncs);
        setSelectedMock.mockResolvedValue([]);

        render(
            <SyncServiceSettingsCard
                config={cfg}
                onConfigUpdated={vi.fn()}
            />
        );

        await waitFor(() => {
            expect(screen.getByText('#1 Active')).toBeInTheDocument();
            expect(screen.getByText('#2 Active')).toBeInTheDocument();
            expect(screen.getByText('#3 Active (Reserve)')).toBeInTheDocument();
            expect(screen.getByText('Ready (Standby)')).toBeInTheDocument();
        });

        // Reorder Alice up above Own
        const aliceRow = screen.getByTestId('unified-sync-row-1');
        fireEvent.click(within(aliceRow).getByRole('button', { name: /Move up/i }));

        await waitFor(() => {
            expect(setSelectedMock).toHaveBeenCalledWith(
                expect.arrayContaining([
                    expect.objectContaining({ writeUrl: 'https://alice.example/sync.php' }),
                ]),
                'mock-wallet-pw',
                expect.objectContaining({
                    priorityUrls: [
                        'https://alice.example/sync.php',
                        'https://own.example/sync.php',
                        'https://bob.example/sync.php',
                        'https://carol.example/sync.php',
                    ],
                }),
            );
        });

        // Pause #1 Own -> Own URL added to disabledUrls
        const ownRow = screen.getByTestId('unified-sync-row-0');
        fireEvent.click(within(ownRow).getByRole('button', { name: /^Pause$/i }));

        await waitFor(() => {
            expect(setSelectedMock).toHaveBeenCalledWith(
                expect.any(Array),
                'mock-wallet-pw',
                expect.objectContaining({
                    disabledUrls: ['https://own.example/sync.php'],
                }),
            );
        });

        // Reset custom priority -> priorityUrls: []
        fireEvent.click(screen.getByTestId('reset-sync-priority-btn'));
        await waitFor(() => {
            expect(setSelectedMock).toHaveBeenCalledWith(
                expect.any(Array),
                'mock-wallet-pw',
                expect.objectContaining({
                    priorityUrls: [],
                }),
            );
        });
    });

    it('preserves mixed-case URL paths in priorityUrls and disabledUrls', async () => {
        const cfg = createDefaultConfig();
        const mkDrop = (
            baseUrl: string,
            label: string,
            rank: number | null,
        ): FrontendDiscoveredSync => ({
            descriptor: {
                readUrl: `${baseUrl}/d`,
                writeUrl: `${baseUrl}/sync.php`,
                dropPub: 'b'.repeat(64),
                status: 'active',
                failCount: 0,
            },
            isAuthorized: true,
            isSelected: rank !== null,
            sourceLabel: label,
            status: 'active',
            kind: label === 'Own' ? 'own' : 'contact',
            trustLevel: label === 'Own' ? null : 2,
            isPaused: false,
            activeRank: rank,
            hasCustomPriority: true,
        });

        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([
            mkDrop('https://Own.Example.org/HuMoCo', 'Own', 1),
            mkDrop('https://Peer.Example.org/CasePath', 'Ausgewählter Sync-Dienst', 2),
            mkDrop('https://Anon.Example.org', 'Kontakt', 3),
        ]);
        const setSelectedMock = vi.mocked(marketService.setSelectedUploadSyncs);
        setSelectedMock.mockResolvedValue([]);

        render(
            <SyncServiceSettingsCard
                config={cfg}
                onConfigUpdated={vi.fn()}
            />
        );

        await waitFor(() => {
            expect(screen.getByText('#1 Active')).toBeInTheDocument();
            expect(screen.getByText('#2 Active')).toBeInTheDocument();
        });
        expect(screen.queryByText(/Ausgewählter Sync-Dienst/)).not.toBeInTheDocument();
        expect(screen.queryByText(/Via https:\/\/peer/i)).not.toBeInTheDocument();
        const peerRow = screen.getByTestId('unified-sync-row-1');
        expect(within(peerRow).getAllByText('https://peer.example.org/CasePath')[0]).toBeInTheDocument();
        expect(screen.getByText(/Unknown person/)).toBeInTheDocument();

        // Reorder Peer above Own -> path casing MUST stay intact (only host lowercased)
        fireEvent.click(within(peerRow).getByRole('button', { name: /Move up/i }));

        await waitFor(() => {
            expect(setSelectedMock).toHaveBeenCalledWith(
                expect.any(Array),
                'mock-wallet-pw',
                expect.objectContaining({
                    priorityUrls: [
                        'https://peer.example.org/CasePath/sync.php',
                        'https://own.example.org/HuMoCo/sync.php',
                        'https://anon.example.org/sync.php',
                    ],
                }),
            );
        });

        // Pause Own -> disabledUrls must preserve /HuMoCo/sync.php path case
        const ownRow = screen.getByTestId('unified-sync-row-0');
        fireEvent.click(within(ownRow).getByRole('button', { name: /^Pause$/i }));

        await waitFor(() => {
            expect(setSelectedMock).toHaveBeenCalledWith(
                expect.any(Array),
                'mock-wallet-pw',
                expect.objectContaining({
                    disabledUrls: ['https://own.example.org/HuMoCo/sync.php'],
                }),
            );
        });
    });

    it('displays host server version, outdated notice when syncLatestVersion is newer, and exports humoco-sync-update.zip', async () => {
        const cfg = createDefaultConfig();
        const adminStatus: FrontendSyncAdminStatus = {
            descriptor: {
                writeUrl: 'https://host.example.org/sync.php',
                readUrl: 'https://host.example.org/data',
                dropPub: 'c'.repeat(64),
                status: 'active',
                failCount: 0,
            },
            adminPubkey: 'd'.repeat(64),
            dataDir: 'd-1234',
            maxMembers: 50,
            maxTotalStorageMb: 500,
            maxUserStorageMb: 20,
            usedBytes: 1024,
            maxBytes: 500 * 1024 * 1024,
            softWarning: false,
            cardPolicy: { directMin: 2, hop2Enabled: true, bridgeMin: 2, hop2Min: 2 },
            allow: [],
            totalMemberCount: 1,
            revocation: null,
            protocolVersion: 1,
            serverVersion: '0.1.5',
            serverRuntime: 'php',
        };
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(adminStatus);
        vi.mocked(updateService.getUpdateSettings).mockResolvedValueOnce({
            autoCheckOptIn: false,
            lastCheckedAt: 1700000000,
            distChannel: 'appimage',
            canDownloadInstaller: true,
            syncLatestVersion: '0.1.6',
            syncReleaseUrl: 'https://github.com/minutogit/humoco-sync/releases/tag/v0.1.6',
        });
        vi.mocked(save).mockResolvedValueOnce('/tmp/humoco-sync-update.zip');

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard config={cfg} onConfigUpdated={vi.fn()} />
            </UiModeProvider>
        );

        fireEvent.click(screen.getByText(/Eigenen Dienst bereitstellen|Host Own Service/i));

        await waitFor(() => {
            expect(screen.getByTestId('sync-host-server-version')).toHaveTextContent('v0.1.5 (php)');
            expect(screen.getByTestId('sync-host-outdated-banner')).toHaveTextContent('0.1.6');
        });

        fireEvent.click(screen.getByTestId('export-sync-update-zip-button'));

        await waitFor(() => {
            expect(marketService.exportSyncUpdateZip).toHaveBeenCalledTimes(1);
            expect(writeFile).toHaveBeenCalledWith(
                '/tmp/humoco-sync-update.zip',
                new Uint8Array([80, 75, 5, 6]),
            );
            expect(screen.getByTestId('sync-host-update-zip-feedback')).toBeInTheDocument();
        });
    });

    it('hides outdated banner when host matches syncLatestVersion and hides PHP ZIP export on rust runtime', async () => {
        const cfg = createDefaultConfig();
        const rustStatus: FrontendSyncAdminStatus = {
            descriptor: {
                writeUrl: 'https://rust-host.example.org/sync.php',
                readUrl: 'https://rust-host.example.org/data',
                dropPub: 'e'.repeat(64),
                status: 'active',
                failCount: 0,
            },
            adminPubkey: 'f'.repeat(64),
            dataDir: 'd-rust',
            maxMembers: 50,
            maxTotalStorageMb: 500,
            maxUserStorageMb: 20,
            usedBytes: 1024,
            maxBytes: 500 * 1024 * 1024,
            softWarning: false,
            cardPolicy: { directMin: 2, hop2Enabled: true, bridgeMin: 2, hop2Min: 2 },
            allow: [],
            totalMemberCount: 1,
            revocation: null,
            protocolVersion: 1,
            serverVersion: '0.1.6',
            serverRuntime: 'rust',
        };
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(rustStatus);
        vi.mocked(updateService.getUpdateSettings).mockResolvedValueOnce({
            autoCheckOptIn: false,
            lastCheckedAt: 1700000000,
            distChannel: 'appimage',
            canDownloadInstaller: true,
            syncLatestVersion: '0.1.6',
            syncReleaseUrl: 'https://github.com/minutogit/humoco-sync/releases/tag/v0.1.6',
        });

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard config={cfg} onConfigUpdated={vi.fn()} />
            </UiModeProvider>
        );

        fireEvent.click(screen.getByText(/Eigenen Dienst bereitstellen|Host Own Service/i));

        await waitFor(() => {
            expect(screen.getByTestId('sync-host-server-version')).toHaveTextContent('v0.1.6 (rust)');
        });
        expect(screen.queryByTestId('sync-host-outdated-banner')).not.toBeInTheDocument();
        expect(screen.queryByTestId('export-sync-update-zip-button')).not.toBeInTheDocument();
        expect(screen.getByTestId('sync-host-rust-release-link')).toBeInTheDocument();
    });

    it('QuotaNumberField allows typing multi-digit values like 50 without snapping to min=10 and guards zero division', async () => {
        const cfg = createDefaultConfig();
        const zeroQuotaStatus: FrontendSyncAdminStatus = {
            descriptor: {
                readUrl: 'https://sync.example/zero',
                writeUrl: 'https://sync.example/zero',
                dropPub: 'pub-zero',
                status: 'active',
                failCount: 0,
            },
            adminPubkey: 'a'.repeat(64),
            dataDir: 'd-zero',
            maxMembers: 0,
            maxTotalStorageMb: 0,
            maxUserStorageMb: 20,
            usedBytes: 0,
            maxBytes: 0,
            softWarning: false,
            cardPolicy: { directMin: 2, hop2Enabled: true, bridgeMin: 2, hop2Min: 2 },
            allow: [],
            totalMemberCount: 0,
            revocation: null,
        };
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(zeroQuotaStatus);
        vi.mocked(marketService.updateSyncAdminConfig).mockResolvedValue({
            ...zeroQuotaStatus,
            maxTotalStorageMb: 50,
            maxUserStorageMb: 20,
        });

        const { container } = render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard config={cfg} onConfigUpdated={vi.fn()} />
            </UiModeProvider>
        );

        fireEvent.click(screen.getByText(/Eigenen Dienst bereitstellen|Host Own Service/i));
        await screen.findByText(/0 \/ 0 MB/);
        expect(container.innerHTML).not.toContain('NaN%');

        const storageInput = document.getElementById('admin-maxTotalStorageMb') as HTMLInputElement;
        expect(storageInput).toBeInTheDocument();

        fireEvent.change(storageInput, { target: { value: '5' } });
        expect(storageInput.value).toBe('5');

        fireEvent.change(storageInput, { target: { value: '50' } });
        expect(storageInput.value).toBe('50');

        const updatePolicyBtn = screen.getByRole('button', {
            name: /Update Access Rules on Server|Zugriffsregeln auf dem Server aktualisieren/i,
        });
        fireEvent.click(updatePolicyBtn);
        await waitFor(() => {
            expect(marketService.updateSyncAdminConfig).toHaveBeenCalledWith(
                expect.objectContaining({ maxTotalStorageMb: 50 }),
                true,
                'mock-wallet-pw',
            );
        });

        fireEvent.change(storageInput, { target: { value: '3' } });
        fireEvent.blur(storageInput);
        expect(storageInput.value).toBe('10');

        fireEvent.click(updatePolicyBtn);
        await waitFor(() => {
            // Host policy clamps maxTotalStorageMb >= maxUserStorageMb (20), proving onBlur committed 10 instead of leaving 50
            expect(marketService.updateSyncAdminConfig).toHaveBeenLastCalledWith(
                expect.objectContaining({ maxTotalStorageMb: 20 }),
                true,
                'mock-wallet-pw',
            );
        });
    });

    it('preserves sub-min user draft across background SYNC_STATUS_UPDATED_EVENT refresh while applying committed server updates', async () => {
        const cfg = createDefaultConfig();
        const initialStatus: FrontendSyncAdminStatus = {
            descriptor: {
                readUrl: 'https://sync.example/draft',
                writeUrl: 'https://sync.example/draft',
                dropPub: 'pub-draft',
                status: 'active',
                failCount: 0,
            },
            adminPubkey: 'a'.repeat(64),
            dataDir: 'd-draft',
            maxMembers: 50,
            maxTotalStorageMb: 500,
            maxUserStorageMb: 20,
            usedBytes: 0,
            maxBytes: 500 * 1024 * 1024,
            softWarning: false,
            cardPolicy: { directMin: 2, hop2Enabled: true, bridgeMin: 2, hop2Min: 2 },
            allow: [],
            totalMemberCount: 0,
            revocation: null,
        };
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(initialStatus);
        vi.mocked(marketService.updateSyncAdminConfig).mockResolvedValue({
            ...initialStatus,
            maxTotalStorageMb: 200,
            maxBytes: 200 * 1024 * 1024,
        });

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard config={cfg} onConfigUpdated={vi.fn()} />
            </UiModeProvider>
        );

        fireEvent.click(screen.getByText(/Eigenen Dienst bereitstellen|Host Own Service/i));
        await screen.findByText(/0 \/ 500 MB/);

        const storageInput = document.getElementById('admin-maxTotalStorageMb') as HTMLInputElement;
        expect(storageInput.value).toBe('500');

        // Sub-min partial input keeps isHostDirtyRef false while user is mid-typing "5" -> "50"
        fireEvent.change(storageInput, { target: { value: '5' } });
        expect(storageInput.value).toBe('5');

        const callsBeforeRefresh = vi.mocked(marketService.getSyncAdminStatus).mock.calls.length;
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue({
            ...initialStatus,
            maxTotalStorageMb: 1024,
            maxBytes: 1024 * 1024 * 1024,
        });
        act(() => {
            window.dispatchEvent(new Event(SYNC_STATUS_UPDATED_EVENT));
        });
        await waitFor(() => {
            expect(vi.mocked(marketService.getSyncAdminStatus).mock.calls.length).toBeGreaterThan(
                callsBeforeRefresh
            );
        });
        await screen.findByText(/0 \/ 1024 MB/);

        // Background refresh must NOT overwrite the user's in-progress sub-min draft
        expect(storageInput.value).toBe('5');

        // Completing valid input clears draft, commits, and adopts the server response without blur
        fireEvent.change(storageInput, { target: { value: '50' } });
        expect(storageInput.value).toBe('50');

        const updatePolicyBtn = screen.getByRole('button', {
            name: /Update Access Rules on Server|Zugriffsregeln auf dem Server aktualisieren/i,
        });
        fireEvent.click(updatePolicyBtn);
        await waitFor(() => {
            expect(storageInput.value).toBe('200');
        });
    });

    it('hides Host Own Service tab in Simple mode and gates public sync auth buttons on pending_auth', async () => {
        const cfg = createDefaultConfig();
        cfg.securityPolicy.publicSyncs = [
            {
                readUrl: 'https://active.example/sync.php',
                writeUrl: 'https://active.example/sync.php',
                dropPub: 'pub-active',
                registerUrl: 'https://active.example/register',
                accessPubkey: 'c'.repeat(64),
                enabled: true,
                authorizedChannels: ['card', 'wot', 'backup', 'post'],
                status: 'active',
            },
            {
                readUrl: 'https://pending.example/sync.php',
                writeUrl: 'https://pending.example/sync.php',
                dropPub: 'pub-pending',
                registerUrl: 'https://pending.example/register',
                accessPubkey: 'd'.repeat(64),
                enabled: false,
                authorizedChannels: [],
                status: 'pending_auth',
            },
        ];
        vi.mocked(settingsService.getConfig).mockResolvedValue(cfg);

        render(
            <UiModeProvider initialMode="simple">
                <SyncServiceSettingsCard config={cfg} onConfigUpdated={vi.fn()} />
            </UiModeProvider>
        );

        expect(screen.queryByRole('tab', { name: /Eigenen Dienst bereitstellen|Host Own Service/i })).not.toBeInTheDocument();

        await waitFor(() => {
            expect(screen.getByText('https://pending.example')).toBeInTheDocument();
        });
        expect(screen.getAllByRole('button', { name: /Unlock on website/i })).toHaveLength(1);
        expect(screen.getAllByRole('button', { name: /Check activation/i })).toHaveLength(1);
    });

    it('P0: copies writeUrl as friend link, renders probe 404 as role=alert, and hides key/remote-delete for private pending_auth', async () => {
        const adminStatus: FrontendSyncAdminStatus = {
            descriptor: {
                writeUrl: 'https://alice.example/sync.php',
                readUrl: 'https://alice.example/d-0123456789abcdef',
                dropPub: 'c'.repeat(64),
                status: 'active',
                failCount: 0,
            },
            adminPubkey: 'd'.repeat(64),
            dataDir: 'd-0123456789abcdef',
            maxMembers: 50,
            maxTotalStorageMb: 500,
            maxUserStorageMb: 20,
            usedBytes: 1024,
            maxBytes: 500 * 1024 * 1024,
            softWarning: false,
            cardPolicy: { directMin: 2, hop2Enabled: true, bridgeMin: 2, hop2Min: 2 },
            allow: [],
            totalMemberCount: 1,
            revocation: null,
        };
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(adminStatus);
        vi.mocked(marketService.probePublicSync).mockRejectedValueOnce(new Error('HTTP 404 Not Found'));

        const cfg = createDefaultConfig();
        cfg.securityPolicy.publicSyncs = [
            {
                readUrl: 'https://priv.example/d-1111222233334444',
                writeUrl: 'https://priv.example/sync.php',
                dropPub: 'e'.repeat(64),
                registerUrl: null,
                accessPubkey: '',
                enabled: false,
                authorizedChannels: [],
                status: 'pending_auth',
            },
        ];
        vi.mocked(settingsService.getConfig).mockResolvedValue(cfg);

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard config={cfg} onConfigUpdated={vi.fn()} />
            </UiModeProvider>
        );

        await waitFor(() => {
            expect(screen.getByText('https://priv.example')).toBeInTheDocument();
        });
        expect(screen.getByText(/ask the operator to add you as a trusted contact/i)).toBeInTheDocument();
        expect(screen.queryByRole('button', { name: /Copy key/i })).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: /Unlock on website/i })).not.toBeInTheDocument();
        expect(screen.getByRole('button', { name: /Check activation/i })).toBeInTheDocument();

        // Deleting a private pending_auth sync must not offer remote deletion checkbox (no accessPubkey)
        fireEvent.click(screen.getByRole('button', { name: /Delete/i }));
        expect(screen.queryByLabelText(/Also delete all my stored data/i)).not.toBeInTheDocument();
        fireEvent.click(screen.getByRole('button', { name: /Cancel/i }));

        // Probing a 404 endpoint must display a role="alert" error
        const urlInput = screen.getByPlaceholderText(/https:\/\//i);
        fireEvent.change(urlInput, { target: { value: 'https://bad.example/sync.php' } });
        fireEvent.click(screen.getByRole('button', { name: /Verbinden & Prüfen|Connect & Probe/i }));
        const alertEl = await screen.findByRole('alert');
        expect(alertEl).toHaveTextContent(/404/i);

        // Host tab: Copy friend link copies shortened writeUrl (NOT readUrl)
        fireEvent.click(screen.getByRole('tab', { name: /Host Own Service/i }));
        fireEvent.click(screen.getByRole('button', { name: /Copy Link for Friends/i }));
        await waitFor(() => {
            expect(copyToClipboard).toHaveBeenCalledWith('https://alice.example');
        });
    });

    it('uses website-activation copy for pending public sync with registerUrl and clears stale probeResult once activated', async () => {
        const cfg = createDefaultConfig();
        const pendingUrl = 'http://127.0.0.1:18082/sync.php';
        const registerUrl = 'http://127.0.0.1:18082/register';

        vi.mocked(settingsService.getConfig).mockResolvedValue(cfg);
        vi.mocked(marketService.probePublicSync)
            .mockResolvedValueOnce({
                writeUrl: pendingUrl,
                readUrl: 'http://127.0.0.1:18082/d',
                dropPub: 'a'.repeat(64),
                registerUrl,
                accessPubkey: 'b'.repeat(64),
                authorizedChannels: [],
            })
            .mockResolvedValueOnce({
                writeUrl: pendingUrl,
                readUrl: 'http://127.0.0.1:18082/d',
                dropPub: 'a'.repeat(64),
                registerUrl,
                accessPubkey: 'b'.repeat(64),
                authorizedChannels: ['card', 'post'],
            });
        vi.mocked(marketService.savePublicSync)
            .mockImplementationOnce(async () => {
                cfg.securityPolicy.publicSyncs = [
                    {
                        writeUrl: pendingUrl,
                        readUrl: 'http://127.0.0.1:18082/d',
                        dropPub: 'a'.repeat(64),
                        registerUrl,
                        accessPubkey: 'b'.repeat(64),
                        enabled: false,
                        authorizedChannels: [],
                        status: 'pending_auth',
                    },
                ];
                return {
                    writeUrl: pendingUrl,
                    readUrl: 'http://127.0.0.1:18082/d',
                    dropPub: 'a'.repeat(64),
                    registerUrl,
                    accessPubkey: 'b'.repeat(64),
                    authorizedChannels: [],
                };
            })
            .mockImplementationOnce(async () => {
                cfg.securityPolicy.publicSyncs = [
                    {
                        writeUrl: pendingUrl,
                        readUrl: 'http://127.0.0.1:18082/d',
                        dropPub: 'a'.repeat(64),
                        registerUrl,
                        accessPubkey: 'b'.repeat(64),
                        enabled: true,
                        authorizedChannels: ['card', 'post'],
                        status: 'active',
                    },
                ];
                return {
                    writeUrl: pendingUrl,
                    readUrl: 'http://127.0.0.1:18082/d',
                    dropPub: 'a'.repeat(64),
                    registerUrl,
                    accessPubkey: 'b'.repeat(64),
                    authorizedChannels: ['card', 'post'],
                };
            });

        render(
            <UiModeProvider initialMode="simple">
                <SyncServiceSettingsCard config={cfg} onConfigUpdated={vi.fn()} />
            </UiModeProvider>
        );

        const urlInput = screen.getByPlaceholderText(/https:\/\//i);
        fireEvent.change(urlInput, { target: { value: pendingUrl } });
        fireEvent.click(screen.getByRole('button', { name: /Connect & Probe/i }));

        const pendingAlert = await screen.findByText(/Click "Unlock on website"/i);
        expect(pendingAlert).toBeInTheDocument();

        const checkBtn = await screen.findByRole('button', { name: /Check activation/i });
        fireEvent.click(checkBtn);
        await waitFor(() => {
            expect(screen.queryByText(/Click "Unlock on website"/i)).not.toBeInTheDocument();
        });
    });

    it('renders host:port titleLabel, reports unreachable status on Jetzt pruefen, and broadcasts SYNC_STATUS_UPDATED_EVENT', async () => {
        const cfg = createDefaultConfig();
        vi.mocked(settingsService.getConfig).mockResolvedValue(cfg);
        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([]);

        render(
            <UiModeProvider initialMode="simple">
                <SyncServiceSettingsCard config={cfg} onConfigUpdated={vi.fn()} />
            </UiModeProvider>
        );

        const probeBtn = await screen.findByTestId('probe-contact-syncs-btn');
        await waitFor(() => expect(probeBtn).not.toBeDisabled());

        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([
            {
                descriptor: {
                    writeUrl: 'http://127.0.0.1:18081/sync.php',
                    readUrl: 'http://127.0.0.1:18081/d',
                    dropPub: 'c'.repeat(64),
                    status: 'unreachable',
                    failCount: 1,
                },
                kind: 'contact',
                sourceLabel: 'Alice',
                status: 'unreachable',
                isAuthorized: false,
                isPaused: false,
                isSelected: false,
                activeRank: null,
                additionalSourceCount: 0,
            },
        ]);

        let statusEvents = 0;
        const onStatusEvent = () => {
            statusEvents += 1;
        };
        window.addEventListener('humoco:sync-status-updated', onStatusEvent);
        try {
            fireEvent.click(probeBtn);
            await waitFor(() => {
                expect(screen.getByTestId('unified-sync-title-0')).toHaveTextContent('127.0.0.1:18081');
                expect(screen.getByText(/At least one sync service is currently unreachable/i)).toBeInTheDocument();
                expect(statusEvents).toBeGreaterThanOrEqual(1);
            });
        } finally {
            window.removeEventListener('humoco:sync-status-updated', onStatusEvent);
        }
    });

    it('passes custom syncIndex and handles ownServerAlreadyActive conflict with member or takeover actions', async () => {
        const cfg = createDefaultConfig();
        vi.mocked(settingsService.getConfig).mockResolvedValue(cfg);
        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([]);
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(null);
        vi.mocked(marketService.prepareSyncSetup).mockResolvedValue({
            descriptor: {
                writeUrl: '',
                readUrl: '',
                dropPub: 'd'.repeat(64),
                status: 'pending',
            },
            syncIndex: 3,
            dataDir: 'd',
            zipBase64: globalThis.btoa('PK-mock'),
            rustConfigToml: 'sync_index = 3',
            adminPubkey: 'd'.repeat(64),
            maxMembers: 300,
            maxTotalStorageMb: 2048,
            maxUserStorageMb: 25,
            policy: {
                directMin: 2,
                hop2Enabled: true,
                bridgeMin: 2,
                hop2Min: 2,
            },
        });
        vi.mocked(marketService.testSyncConnection).mockResolvedValue({
            success: true,
            writeOk: true,
            readOk: true,
            message: 'ok',
        });
        vi.mocked(marketService.finalizeSyncSetup)
            .mockRejectedValueOnce({
                code: 'error.sync.ownServerAlreadyActive',
                message: 'Already active',
            })
            .mockResolvedValueOnce({
                descriptor: {
                    writeUrl: 'https://own.example.org/sync.php',
                    readUrl: 'https://own.example.org/d',
                    dropPub: 'd'.repeat(64),
                    status: 'active',
                },
                adminPubkey: 'd'.repeat(64),
                dataDir: 'd',
                usedBytes: 0,
                maxBytes: 2048 * 1024 * 1024,
                softWarning: false,
                totalMemberCount: 0,
                maxMembers: 300,
                maxTotalStorageMb: 2048,
                maxUserStorageMb: 25,
                cardPolicy: { directMin: 2, hop2Enabled: true, bridgeMin: 2, hop2Min: 2 },
                allow: [],
            });

        render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard config={cfg} />
            </UiModeProvider>
        );

        fireEvent.click(await screen.findByRole('tab', { name: /Host Own Service/i }));
        const idxInput = await screen.findByTestId('host-sync-index-input');
        fireEvent.change(idxInput, { target: { value: '3' } });

        fireEvent.click(screen.getByRole('button', { name: /Copy Rust config\.toml/i }));
        await waitFor(() => {
            expect(marketService.prepareSyncSetup).toHaveBeenCalledWith(
                expect.objectContaining({ syncIndex: 3 }),
                'mock-wallet-pw'
            );
        });

        const urlInput = screen.getByPlaceholderText(/https:\/\/your-domain\.com\/sync/i);
        fireEvent.change(urlInput, { target: { value: 'https://own.example.org/sync.php' } });
        fireEvent.click(screen.getByRole('button', { name: /Test Connection & Activate/i }));

        const takeoverBtn = await screen.findByTestId('host-conflict-takeover-admin-btn');
        fireEvent.click(takeoverBtn);

        await waitFor(() => {
            expect(marketService.finalizeSyncSetup).toHaveBeenNthCalledWith(
                2,
                'https://own.example.org/sync.php',
                'mock-wallet-pw',
                true
            );
        });
    });

    it('invokes deletePublicSyncAccount from Danger Zone inside public sync removal modal', async () => {
        const cfg = createDefaultConfig();
        cfg.securityPolicy.publicSyncs = [
            {
                writeUrl: 'https://pub.example.org/sync.php',
                readUrl: 'https://pub.example.org/d',
                dropPub: 'e'.repeat(64),
                registerUrl: null,
                accessPubkey: 'f'.repeat(64),
                enabled: true,
                authorizedChannels: ['card'],
                status: 'active',
            },
        ];
        vi.mocked(settingsService.getConfig).mockResolvedValue(cfg);
        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([]);
        vi.mocked(marketService.getSyncAdminStatus).mockResolvedValue(null);
        vi.mocked(marketService.deletePublicSyncAccount).mockResolvedValue(undefined);

        render(
            <UiModeProvider>
                <SyncServiceSettingsCard config={cfg} />
            </UiModeProvider>
        );

        const row = await screen.findByTestId('unified-sync-row-0');
        fireEvent.click(within(row).getByLabelText('Delete'));

        const dangerBtn = await screen.findByTestId('delete-public-sync-account-btn');
        fireEvent.click(dangerBtn);

        await waitFor(() => {
            expect(marketService.deletePublicSyncAccount).toHaveBeenCalledWith(
                'https://pub.example.org/sync.php',
                'mock-wallet-pw'
            );
        });
    });

    it('labels manually added private sync without registerUrl/accessPubkey as Private (manual) and renders rate-limit badge during cooldown', async () => {
        const cfg = createDefaultConfig();
        cfg.securityPolicy.publicSyncs = [
            {
                writeUrl: 'https://priv.example.org/sync.php',
                readUrl: 'https://priv.example.org/d',
                dropPub: 'a'.repeat(64),
                registerUrl: null,
                accessPubkey: '',
                enabled: false,
                authorizedChannels: [],
                status: 'pending_auth',
            },
        ];
        vi.mocked(settingsService.getConfig).mockResolvedValue(cfg);
        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([
            {
                descriptor: {
                    writeUrl: 'https://priv.example.org/sync.php',
                    readUrl: 'https://priv.example.org/d',
                    dropPub: 'a'.repeat(64),
                    status: 'pending_auth',
                },
                kind: 'public',
                sourceLabel: 'Ausgewählter Sync-Dienst',
                trustLevel: null,
                activeRank: null,
                isPaused: false,
                isAuthorized: false,
                status: 'pending_auth',
                isSelected: false,
            },
        ]);

        const { rateLimitManager } = await import('../../../sync/rateLimitManager');
        const { unmount } = render(
            <UiModeProvider initialMode="expert">
                <SyncServiceSettingsCard config={cfg} />
            </UiModeProvider>
        );

        const row = await screen.findByTestId('unified-sync-row-0');
        expect(within(row).getByText('Private (manual)')).toBeInTheDocument();
        expect(within(row).queryByText('Public')).not.toBeInTheDocument();
        expect(within(row).getByText('Reachable, not authorized')).toBeInTheDocument();
        unmount();

        // Active sync under rate-limit cooldown must show throttled countdown instead of Offline
        vi.mocked(marketService.discoverAvailableSyncs).mockResolvedValue([
            {
                descriptor: {
                    writeUrl: 'https://priv.example.org/sync.php',
                    readUrl: 'https://priv.example.org/d',
                    dropPub: 'a'.repeat(64),
                    status: 'active',
                },
                kind: 'friend',
                sourceLabel: 'Alice',
                trustLevel: 2,
                activeRank: 1,
                isPaused: false,
                isAuthorized: true,
                status: 'active',
                isSelected: true,
            },
        ]);
        rateLimitManager.setCooldown(45);
        try {
            render(
                <UiModeProvider initialMode="expert">
                    <SyncServiceSettingsCard config={cfg} />
                </UiModeProvider>
            );
            const activeRow = await screen.findByTestId('unified-sync-row-0');
            expect(within(activeRow).getByText(/Temporarily throttled/i)).toBeInTheDocument();
            expect(within(activeRow).queryByText(/Offline/i)).not.toBeInTheDocument();
        } finally {
            rateLimitManager.clearCooldown();
        }
    });
});
