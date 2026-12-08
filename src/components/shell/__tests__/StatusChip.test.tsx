import { render, screen, waitFor, fireEvent, act, within } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { StatusChip } from '../StatusChip';
import { backupService } from '../../../services/backupService';
import { marketService } from '../../../services/marketService';
import { integrityService } from '../../../services/integrityService';
import { postService } from '../../../services/postService';
import { settingsService } from '../../../services/settingsService';
import { APP_EVENTS, emitAppEvent } from '../../../utils/appEvents';
import { notifySyncStatusUpdated } from '../../../utils/syncEvents';
import { rateLimitManager } from '../../../sync/rateLimitManager';

vi.mock('../../../services/backupService');
vi.mock('../../../services/marketService');
vi.mock('../../../services/integrityService');
vi.mock('../../../services/postService', () => ({
    postService: {
        syncPostChannels: vi.fn().mockResolvedValue(undefined),
    },
}));

const mockNavigateToSettingsSection = vi.fn();
const mockNavigate = vi.fn();

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigateToSettingsSection: mockNavigateToSettingsSection,
        navigate: mockNavigate,
        appState: { view: 'logged_in' },
    }),
}));

const mockTriggerSecurityLockdown = vi.fn();

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        isAuthenticated: true,
        hasCachedSession: true,
        triggerSecurityLockdown: mockTriggerSecurityLockdown,
    }),
}));

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (key: string, defaultOrOptions?: string | Record<string, unknown>, options?: Record<string, unknown>) => {
            if (typeof defaultOrOptions === 'string') {
                if (!options) return defaultOrOptions;
                return defaultOrOptions.replace(/\{\{(\w+)\}\}/g, (_, k) =>
                    k in options ? String(options[k]) : `{{${k}}}`
                );
            }
            if (defaultOrOptions && typeof defaultOrOptions === 'object') {
                if ('count' in defaultOrOptions) {
                    return `${key}:${String(defaultOrOptions.count)}`;
                }
                if ('days' in defaultOrOptions) {
                    return `${key}:${String(defaultOrOptions.days)}`;
                }
            }
            if (options && 'count' in options) {
                return `${key}:${String(options.count)}`;
            }
            return key;
        },
    }),
}));

describe('StatusChip Component', () => {
    const healthyBackup = {
        status: 'synced' as const,
        lastBackupAt: new Date().toISOString(),
        backupDirty: false,
        syncFolder: '/path/backup',
        changedBlobs: 0,
        syncBackupEnabled: true,
        lastSyncBackupAt: new Date().toISOString(),
        hasAuthorizedSyncBackupTarget: true,
    };

    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(integrityService.getDoubleSpendConflicts).mockResolvedValue([]);
        vi.mocked(marketService.getMyMarketProfile).mockResolvedValue(undefined as never);
        vi.mocked(marketService.syncMarketChannels).mockReset();
        vi.mocked(postService.syncPostChannels).mockResolvedValue(undefined as never);
    });

    it('renders "Alles in Ordnung" when backup, sync, and voucher protection are healthy', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 2,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 1,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('Alles in Ordnung')).toBeInTheDocument();
        });
    });

    it('stays healthy ("Alles in Ordnung") in local mode when sync service is simply optional', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 0,
            pendingCount: 0,
            pendingAuthCount: 0,
            failingCount: 0,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: null,
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('Alles in Ordnung')).toBeInTheDocument();
        });
    });

    it('renders "1 Empfehlung" when a configured sync service is failing', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            failingCount: 1,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('1 Empfehlung')).toBeInTheDocument();
        });
    });

    it('renders calm "1 Empfehlung" warning when no backup exists yet, and "Handlung nötig" when backup folder is disconnected', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue({
            status: 'notConfigured',
            lastBackupAt: null,
            backupDirty: false,
            syncFolder: null,
            changedBlobs: null,
            syncBackupEnabled: false,
            lastSyncBackupAt: null,
            hasAuthorizedSyncBackupTarget: false,
        });
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });

        const { unmount } = render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('1 Empfehlung')).toBeInTheDocument();
        });
        unmount();

        vi.mocked(backupService.getBackupStatus).mockResolvedValue({
            ...healthyBackup,
            status: 'folderDisconnected',
        });

        render(<StatusChip />);
        await waitFor(() => {
            expect(screen.getByText('Handlung nötig')).toBeInTheDocument();
        });
    });

    it('opens popover on click and deep-links to settings and wallet sections', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue({
            status: 'notConfigured',
            lastBackupAt: null,
            backupDirty: false,
            syncFolder: null,
            changedBlobs: null,
            syncBackupEnabled: false,
            lastSyncBackupAt: null,
            hasAuthorizedSyncBackupTarget: false,
        });
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 0,
            pendingCount: 0,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: null,
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByTestId('status-chip-button')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));

        await waitFor(() => {
            expect(screen.getByTestId('status-chip-popover')).toBeInTheDocument();
        });

        expect(screen.getByTestId('status-chip-row-backup')).toBeInTheDocument();
        expect(screen.getByTestId('status-chip-row-sync')).toBeInTheDocument();
        expect(screen.getByTestId('status-chip-row-protection')).toBeInTheDocument();

        const backupRow = screen.getByTestId('status-chip-row-backup');
        const backupBtn = within(backupRow).getByRole('button', { name: 'Einrichten' });
        fireEvent.click(backupBtn);
        expect(mockNavigateToSettingsSection).toHaveBeenCalledWith('backup');
        expect(screen.queryByTestId('status-chip-popover')).toBeNull();
    });

    it('renders "Handlung nötig" and routes to conflict_list when double-spend conflicts exist', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });
        vi.mocked(integrityService.getDoubleSpendConflicts).mockResolvedValue([
            { proofId: 'proof-1' } as never,
        ]);

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('Handlung nötig')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));
        const protRow = screen.getByTestId('status-chip-row-protection');
        const protBtn = within(protRow).getByRole('button', { name: 'Konflikte prüfen' });
        fireEvent.click(protBtn);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'conflict_list' });
        expect(screen.queryByTestId('status-chip-popover')).toBeNull();
    });

    it('does not show expiring ads in the system StatusChip popover', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });
        vi.mocked(marketService.getMyMarketProfile).mockResolvedValue({
            profile: { id: 'did:key:test' },
            visibility: {
                name: 'everyone',
                organization: 'everyone',
                community: 'everyone',
                city: 'everyone',
                url: 'everyone',
                picture: 'everyone',
                street: 'contacts',
                email: 'contacts',
                phone: 'contacts',
                coordinates: 'contacts',
                gender: 'nobody',
            },
            skills: [],
            ads: [
                {
                    id: 'ad1',
                    kind: 'offer',
                    title: 'Honey',
                    publishedAt: 100,
                    expiresAt: 200,
                    allowInquiries: true,
                    status: 'active',
                    daysLeft: 7,
                    published: true,
                },
            ],
            maxHops: 2,
            allowInquiries: true,
            published: true,
            qrIsPartial: false,
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('Alles in Ordnung')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));
        expect(screen.queryByTestId('status-chip-row-ads')).not.toBeInTheDocument();
        expect(marketService.getMyMarketProfile).not.toHaveBeenCalled();
    });

    it('refreshes status via APP_EVENTS and triggers gentle daily sync at most once', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: null,
        });
        vi.mocked(marketService.syncMarketChannels).mockResolvedValue({
            status: 'completed',
            uploadedTo: 0,
            polledSyncs: 1,
            decryptedSlots: 0,
            importedCards: 0,
            importedWotLists: 0,
            errors: [],
        });
        vi.mocked(postService.syncPostChannels).mockResolvedValue({
            uploadedTo: 0,
            polledSyncs: 1,
            importedPayments: 0,
            importedReceipts: 0,
            importedSignatures: 0,
            newSignRequests: 0,
            newWotHandshakes: 0,
            newMessageThreads: 0,
            newThreadMessages: 0,
            prunedBoxes: 0,
            errors: [],
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(marketService.syncMarketChannels).toHaveBeenCalledTimes(1);
            expect(postService.syncPostChannels).toHaveBeenCalledTimes(1);
        });

        const backupCallsBefore = vi.mocked(backupService.getBackupStatus).mock.calls.length;
        const syncCallsBefore = vi.mocked(marketService.getSyncOverviewStatus).mock.calls.length;

        await act(async () => {
            emitAppEvent(APP_EVENTS.SYNC_COMPLETED, { source: 'post' });
        });

        await waitFor(() => {
            expect(backupService.getBackupStatus).toHaveBeenCalledTimes(backupCallsBefore + 1);
            expect(marketService.getSyncOverviewStatus).toHaveBeenCalledTimes(syncCallsBefore + 1);
        });
        // Daily sync must not re-fire on subsequent refreshes
        expect(marketService.syncMarketChannels).toHaveBeenCalledTimes(1);
    });

    it('ignores witness and locally overridden conflicts and routes protection button to wallet', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });
        vi.mocked(integrityService.getDoubleSpendConflicts).mockResolvedValue([
            { proofId: 'witness-1', conflictRole: 'witness' } as never,
            { proofId: 'override-1', conflictRole: 'victim', localOverride: 'dismissed' } as never,
        ]);

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('Alles in Ordnung')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));
        const protRow = screen.getByTestId('status-chip-row-protection');
        fireEvent.click(within(protRow).getByRole('button', { name: 'Meine Gutscheine' }));
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'wallet' });
    });

    it('keeps manual pull-sync disabled while in-flight and prevents duplicate triggers', async () => {
        let resolveMarket!: (value: Awaited<ReturnType<typeof marketService.syncMarketChannels>>) => void;
        let resolvePost!: (value: Awaited<ReturnType<typeof postService.syncPostChannels>>) => void;

        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 2,
            pendingCount: 0,
            friendSyncs: 2,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });
        vi.mocked(marketService.syncMarketChannels).mockImplementation(
            () => new Promise((resolve) => { resolveMarket = resolve; })
        );
        vi.mocked(postService.syncPostChannels).mockImplementation(
            () => new Promise((resolve) => { resolvePost = resolve; })
        );

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('Alles in Ordnung')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));
        const syncBtn = screen.getByTestId('status-chip-sync-now-btn');
        fireEvent.click(syncBtn);
        expect(syncBtn).toBeDisabled();
        fireEvent.click(syncBtn);
        expect(marketService.syncMarketChannels).toHaveBeenCalledTimes(1);
        expect(postService.syncPostChannels).toHaveBeenCalledTimes(1);

        await act(async () => {
            resolveMarket({
                status: 'completed',
                uploadedTo: 0,
                polledSyncs: 1,
                decryptedSlots: 0,
                importedCards: 0,
                importedWotLists: 0,
                errors: [],
            });
            resolvePost({
                uploadedTo: 0,
                polledSyncs: 1,
                importedPayments: 0,
                importedReceipts: 0,
                importedSignatures: 0,
                newSignRequests: 0,
                newWotHandshakes: 0,
                newMessageThreads: 0,
                newThreadMessages: 0,
                prunedBoxes: 0,
                errors: [],
            });
        });

        await waitFor(() => {
            expect(syncBtn).not.toBeDisabled();
        });
    });

    it('renders critical folderDisconnected state and aggregated multi-warning recommendations with ad routing', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue({
            ...healthyBackup,
            status: 'folderDisconnected',
        });
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 0,
            pendingCount: 1,
            pendingAuthCount: 1,
            failingCount: 0,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: null,
        });
        vi.mocked(marketService.getMyMarketProfile).mockResolvedValue({
            profile: { id: 'did:key:test' },
            visibility: {
                name: 'everyone',
                organization: 'everyone',
                community: 'everyone',
                city: 'everyone',
                url: 'everyone',
                picture: 'everyone',
                street: 'contacts',
                email: 'contacts',
                phone: 'contacts',
                coordinates: 'contacts',
                gender: 'nobody',
            },
            skills: [],
            ads: [
                {
                    id: 'ad1',
                    kind: 'offer',
                    title: 'Apples',
                    publishedAt: 100,
                    expiresAt: 200,
                    allowInquiries: true,
                    status: 'active',
                    daysLeft: 12,
                    published: true,
                },
                {
                    id: 'ad2',
                    kind: 'request',
                    title: 'Repair',
                    publishedAt: 100,
                    expiresAt: 200,
                    allowInquiries: true,
                    status: 'active',
                    daysLeft: 4,
                    published: true,
                },
            ],
            maxHops: 2,
            allowInquiries: true,
            published: true,
            qrIsPartial: false,
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('Handlung nötig')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));
        expect(screen.getByText('Backup-Ordner ist nicht erreichbar.')).toBeInTheDocument();
        expect(screen.getByText('Sync wartet auf Freigabe.')).toBeInTheDocument();
        expect(screen.queryByTestId('status-chip-row-ads')).not.toBeInTheDocument();

        // Transition backup via BACKUP_UPDATED event into dirty warning state -> 2 warnings total (backup + sync)
        await act(async () => {
            emitAppEvent(APP_EVENTS.BACKUP_UPDATED, {
                ...healthyBackup,
                status: 'synced',
                backupDirty: true,
            });
        });

        await waitFor(() => {
            expect(screen.getByText('2 Empfehlungen')).toBeInTheDocument();
        });
        expect(screen.queryByTestId('status-chip-row-ads')).not.toBeInTheDocument();
        const syncRow = screen.getByTestId('status-chip-row-sync');
        fireEvent.click(within(syncRow).getByRole('button', { name: /Öffnen|Open/i }));
        expect(mockNavigateToSettingsSection).toHaveBeenCalledWith('sync');
    });

    it('closes popover on Escape or outside mousedown and updates via SYNC_STATUS_UPDATED_EVENT', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByText('Alles in Ordnung')).toBeInTheDocument();
        });

        const trigger = screen.getByTestId('status-chip-button');
        fireEvent.click(trigger);
        expect(screen.getByTestId('status-chip-popover')).toBeInTheDocument();

        fireEvent.keyDown(document, { key: 'Escape' });
        expect(screen.queryByTestId('status-chip-popover')).toBeNull();
        expect(document.activeElement).toBe(trigger);

        fireEvent.click(trigger);
        expect(screen.getByTestId('status-chip-popover')).toBeInTheDocument();

        fireEvent.mouseDown(document.body);
        expect(screen.queryByTestId('status-chip-popover')).toBeNull();

        await act(async () => {
            notifySyncStatusUpdated({
                connectedCount: 1,
                pendingCount: 0,
                failingCount: 1,
                friendSyncs: 1,
                publicSyncs: 0,
                hasOwnSync: true,
                lastSyncAt: Math.floor(Date.now() / 1000),
            });
        });

        await waitFor(() => {
            expect(screen.getByText('1 Empfehlung')).toBeInTheDocument();
        });
    });

    it('emits unified transient toast feedback on manual sync via status-chip-sync-now-btn', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });
        vi.mocked(marketService.syncMarketChannels).mockResolvedValue({
            status: 'completed',
            uploadedTo: 0,
            polledSyncs: 1,
            decryptedSlots: 0,
            importedCards: 0,
            newAds: 0,
            importedWotLists: 0,
            errors: [],
        });
        const onToast = vi.fn();
        window.addEventListener('humoco:transient-sync-toast', onToast);
        try {
            render(<StatusChip />);
            await waitFor(() => {
                expect(screen.getByTestId('status-chip-button')).toBeInTheDocument();
            });
            fireEvent.click(screen.getByTestId('status-chip-button'));
            fireEvent.click(screen.getByTestId('status-chip-sync-now-btn'));

            await waitFor(() => {
                expect(onToast).toHaveBeenCalledTimes(1);
            });
            const detail = (onToast.mock.calls[0][0] as CustomEvent).detail;
            expect(detail.variant).toBe('info');

            vi.mocked(marketService.syncMarketChannels).mockRejectedValueOnce(new Error('offline'));
            vi.mocked(postService.syncPostChannels).mockRejectedValueOnce(new Error('offline'));
            fireEvent.click(screen.getByTestId('status-chip-sync-now-btn'));

            await waitFor(() => {
                expect(onToast).toHaveBeenCalledTimes(2);
            });
            expect((onToast.mock.calls[1][0] as CustomEvent).detail.variant).toBe('error');
        } finally {
            window.removeEventListener('humoco:transient-sync-toast', onToast);
        }
    });

    it('P1: probes contact syncs before manual sync when failingCount > 0 so status recovers immediately', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            failingCount: 1,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });
        vi.mocked(marketService.probeContactSyncs).mockResolvedValueOnce([]);
        vi.mocked(marketService.syncMarketChannels).mockResolvedValue({
            status: 'completed',
            uploadedTo: 0,
            polledSyncs: 1,
            decryptedSlots: 0,
            importedCards: 0,
            newAds: 0,
            importedWotLists: 0,
            errors: [],
        });

        render(<StatusChip />);
        await waitFor(() => {
            expect(screen.getByTestId('status-chip-button')).toBeInTheDocument();
        });
        fireEvent.click(screen.getByTestId('status-chip-button'));
        fireEvent.click(screen.getByTestId('status-chip-sync-now-btn'));

        await waitFor(() => {
            expect(marketService.probeContactSyncs).toHaveBeenCalledWith(true);
            expect(marketService.syncMarketChannels).toHaveBeenCalled();
        });
    });

    it('reports critical status instead of healthy when lifecycle.walletSyncAlert is fork_detected', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            failingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });
        const configSpy = vi.spyOn(settingsService, 'getConfig').mockResolvedValue({
            uiPreferences: {
                uiMode: 'simple',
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
                sessionTimeoutSeconds: 900,
                privacyDefault: 'ask',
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
                walletSyncAlert: {
                    kind: 'fork_detected',
                    mirrorWriteUrl: 'http://127.0.0.1:18081/sync.php',
                    remoteEpoch: 1,
                    remoteTxNonce: 7,
                    localEpoch: 0,
                    localTxNonce: 157,
                    detectedAt: '2026-11-29T16:00:00Z',
                    hasSignedAckProof: false,
                },
            },
        });

        try {
            render(<StatusChip />);
            await waitFor(() => {
                expect(screen.getByTestId('status-chip-button')).toHaveTextContent('Handlung nötig');
            });
            expect(screen.getByTestId('status-chip-button')).not.toHaveTextContent('Alles in Ordnung');

            fireEvent.click(screen.getByTestId('status-chip-button'));
            expect(screen.getByTestId('status-chip-row-sync')).toHaveTextContent('Profilstand abgewichen');
            fireEvent.click(screen.getByRole('button', { name: 'Sicherung öffnen' }));
            expect(mockNavigateToSettingsSection).toHaveBeenCalledWith('backup');
        } finally {
            configSpy.mockRestore();
        }
    });

    it('opens the setup checklist modal from the footer link and closes the popover', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });

        const checklistListener = vi.fn();
        window.addEventListener('humoco:open-setup-checklist', checklistListener);
        try {
            render(<StatusChip />);

            await waitFor(() => {
                expect(screen.getByTestId('status-chip-button')).toBeInTheDocument();
            });

            fireEvent.click(screen.getByTestId('status-chip-button'));
            const checklistBtn = screen.getByTestId('status-chip-checklist-btn');
            expect(checklistBtn).toBeInTheDocument();

            fireEvent.click(checklistBtn);
            expect(checklistListener).toHaveBeenCalledTimes(1);
            expect(screen.queryByTestId('status-chip-popover')).not.toBeInTheDocument();
        } finally {
            window.removeEventListener('humoco:open-setup-checklist', checklistListener);
        }
    });

    it('hides sync timestamp and shows neutral grey dots and honest offline protection text when connectedCount is 0', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 0,
            pendingCount: 0,
            failingCount: 0,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: Math.floor(Date.now() / 1000) - 600,
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByTestId('status-chip-button')).toHaveTextContent('Alles in Ordnung');
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));

        const syncRow = screen.getByTestId('status-chip-row-sync');
        const protRow = screen.getByTestId('status-chip-row-protection');

        expect(screen.queryByText(/Zuletzt aktualisiert:/i)).not.toBeInTheDocument();
        expect(syncRow.querySelector('.bg-slate-400')).toBeInTheDocument();
        expect(syncRow.querySelector('.bg-emerald-500')).not.toBeInTheDocument();

        expect(protRow.querySelector('.bg-slate-400')).toBeInTheDocument();
        expect(protRow.querySelector('.bg-emerald-500')).not.toBeInTheDocument();
        expect(protRow).toHaveTextContent(
            'Offline-Schutz aktiv (Fälschungsschutz) – ohne Sync-Dienst keine Online-Konfliktprüfung.',
        );
    });

    it('renders green dot and online+offline protection text when connectedCount > 0 and no conflicts exist', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            failingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByTestId('status-chip-button')).toHaveTextContent('Alles in Ordnung');
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));
        const protRow = screen.getByTestId('status-chip-row-protection');

        expect(protRow.querySelector('.bg-emerald-500')).toBeInTheDocument();
        expect(protRow.querySelector('.bg-slate-400')).not.toBeInTheDocument();
        expect(protRow).toHaveTextContent(
            'Gutscheinschutz aktiv – Fälschungsschutz & Konfliktprüfung bereit.',
        );
    });

    it('renders red dot and "Handlung nötig" when conflicts exist even in offline mode (connectedCount: 0)', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 0,
            pendingCount: 0,
            failingCount: 0,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: null,
        });
        vi.mocked(integrityService.getDoubleSpendConflicts).mockResolvedValue([
            {
                proofId: 'proof-offline-1',
                offenderId: 'did:key:offender',
                forkPointPrevHash: 'hash-1',
                reportTimestamp: '2026-11-30T10:00:00Z',
                localOverride: false,
                endorsementCount: 0,
                conflictRole: 'victim',
                isTestVoucher: false,
            },
        ]);

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByTestId('status-chip-button')).toHaveTextContent('Handlung nötig');
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));
        const protRow = screen.getByTestId('status-chip-row-protection');

        expect(protRow.querySelector('.bg-rose-500')).toBeInTheDocument();
        expect(protRow.querySelector('.bg-slate-400')).not.toBeInTheDocument();
        expect(protRow).toHaveTextContent('1 Gutschein-Konflikt(e) erkannt – bitte prüfen.');
    });

    it('shows failing summary, last updated timestamp, pull button, and "Öffnen" when connectedCount is 0 and failingCount > 0', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 0,
            pendingCount: 0,
            pendingAuthCount: 0,
            failingCount: 1,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: Math.floor(Date.now() / 1000) - 300,
        });

        render(<StatusChip />);

        await waitFor(() => {
            expect(screen.getByTestId('status-chip-button')).toHaveTextContent('1 Empfehlung');
        });

        fireEvent.click(screen.getByTestId('status-chip-button'));
        const syncRow = screen.getByTestId('status-chip-row-sync');

        expect(syncRow).toHaveTextContent('Mindestens ein Sync-Dienst ist derzeit nicht erreichbar.');
        expect(syncRow).not.toHaveTextContent('Optional: Sync-Dienst');
        expect(syncRow).toHaveTextContent(/Zuletzt aktualisiert:/i);
        expect(within(syncRow).getByTestId('status-chip-sync-now-btn')).toBeInTheDocument();
        expect(within(syncRow).getByRole('button', { name: 'Öffnen' })).toBeInTheDocument();
        expect(within(syncRow).queryByRole('button', { name: 'Einrichten' })).not.toBeInTheDocument();
    });

    it('shows warning recommendation and rate-limit countdown instead of "Alles in Ordnung" during HTTP 429 cooldown', async () => {
        vi.mocked(backupService.getBackupStatus).mockResolvedValue(healthyBackup);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            failingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: true,
            lastSyncAt: Math.floor(Date.now() / 1000),
        });

        rateLimitManager.setCooldown(45);
        try {
            render(<StatusChip />);

            await waitFor(() => {
                expect(screen.getByTestId('status-chip-button')).toHaveTextContent('1 Empfehlung');
            });
            expect(screen.getByTestId('status-chip-button')).not.toHaveTextContent('Alles in Ordnung');

            fireEvent.click(screen.getByTestId('status-chip-button'));
            const syncRow = screen.getByTestId('status-chip-row-sync');
            expect(syncRow).toHaveTextContent(/vorübergehend ab/i);
            expect(syncRow).toHaveTextContent(/\d+s/);
        } finally {
            rateLimitManager.clearCooldown();
        }
    });
});
