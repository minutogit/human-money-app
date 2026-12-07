import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { Dashboard } from '../Dashboard';
import { UiModeProvider } from '../../../context/UiModeContext';
import { profileService } from '../../../services/profileService';
import { voucherService } from '../../../services/voucherService';
import { settingsService } from '../../../services/settingsService';
import { transferService } from '../../../services/transferService';
import { contactService } from '../../../services/contactService';
import { marketService } from '../../../services/marketService';
import { postService } from '../../../services/postService';
import { recoveryService } from '../../../services/recoveryService';
import { backupService } from '../../../services/backupService';
import { writeText } from '@tauri-apps/plugin-clipboard-manager';
import { AggregatedBalance, VoucherSummary, AppConfigDto, IntegrityReport } from '../../../types';

vi.mock('../../../services/profileService');
vi.mock('../../../services/voucherService');
vi.mock('../../../services/settingsService');
vi.mock('../../../services/transferService');
vi.mock('../../../services/contactService');
vi.mock('../../../services/marketService');
vi.mock('../../../services/postService');
vi.mock('../../../services/recoveryService');
vi.mock('../../../services/backupService');
vi.mock('@tauri-apps/plugin-clipboard-manager', () => ({
    writeText: vi.fn(),
}));

const mockNavigate = vi.fn();
const mockGoBack = vi.fn();

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
        goBack: mockGoBack,
        appState: { view: 'logged_in' },
    }),
}));

let mockIntegrityReport: IntegrityReport | null = null;

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        isAuthenticated: true,
        hasCachedSession: true,
        profileName: 'Alice',
        integrityReport: mockIntegrityReport,
        protectAction: vi.fn((fn: (pwd: string | null) => unknown) => fn('pwd')),
        lockSession: vi.fn(),
    }),
    useOptionalSession: () => null,
}));

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (key: string, defaultOrOptions?: string | Record<string, unknown>, options?: Record<string, unknown>) => {
            const opts = (typeof defaultOrOptions === 'object' ? defaultOrOptions : options) || {};
            if (opts.amount !== undefined) return `${key}:${String(opts.amount)}`;
            if (opts.count !== undefined) return `${key}:${String(opts.count)}`;
            if (typeof defaultOrOptions === 'string') return defaultOrOptions;
            return key;
        },
        i18n: { language: 'en' },
    }),
}));

const mockBalances: AggregatedBalance[] = [
    {
        standardName: 'Minuto Standard',
        standardUuid: 'uuid-minuto',
        unit: 'MIN',
        totalAmount: '700',
        displayCurrency: 'Minuto',
        displayStandardName: 'Minuto Standard',
        isTestVoucher: false,
        receivedAmount: '0',
        ownAvailableAmount: '700',
        ownCirculatingAmount: '300',
        netBalance: '-300',
    }
];

const mockVouchers: VoucherSummary[] = [
    {
        localInstanceId: 'inst-1',
        creatorId: 'did:key:own',
        currentAmount: '700',
        unit: 'MIN',
        displayCurrency: 'Minuto',
        displayStandardName: 'Minuto Standard',
        rawStandardName: 'Minuto Standard',
        voucherStandardUuid: 'uuid-minuto',
        status: 'active',
        isTestVoucher: false,
        validUntil: new Date(Date.now() + 15 * 24 * 60 * 60 * 1000).toISOString(), // 15 days -> expiring soon!
        description: 'Test voucher',
        transactionCount: 1,
        signaturesCount: 2,
        hasCollateral: false,
        allowPartialTransfers: true,
    }
];

const mockConfig: AppConfigDto = {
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
        sessionTimeoutSeconds: 600,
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
        lastBackupAt: null,
        lastSyncBackupAt: null,
    },
};

describe('Dashboard Component', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        localStorage.clear();
        mockIntegrityReport = null;
        vi.mocked(writeText).mockResolvedValue(undefined);
        vi.mocked(recoveryService.getRecoveryProtectionStatus).mockResolvedValue(null as never);
        vi.mocked(postService.getPostInboxSummary).mockResolvedValue({
            pendingSignRequests: [],
            pendingWotHandshakes: [],
            messageThreads: [],
            unacknowledgedPayments: [],
        });
        vi.mocked(postService.syncPostChannels).mockResolvedValue({
            uploadedTo: 0,
            polledSyncs: 0,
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
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 0,
            pendingCount: 0,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: null,
        });
        vi.mocked(profileService.getUserId).mockResolvedValue('did:key:own');
        vi.mocked(profileService.getProfile).mockResolvedValue({
            id: 'did:key:own',
            firstName: 'Alice',
            lastName: 'Tester',
        });
        vi.mocked(voucherService.getTotalBalanceByCurrency).mockResolvedValue(mockBalances);
        vi.mocked(voucherService.getSummaries).mockResolvedValue(mockVouchers);
        vi.mocked(settingsService.getConfig).mockResolvedValue(mockConfig);
        vi.mocked(settingsService.patchUiPreferences).mockResolvedValue(mockConfig.uiPreferences);
        vi.mocked(transferService.getHistory).mockResolvedValue([]);
        vi.mocked(transferService.getEventHistory).mockResolvedValue([]);
        vi.mocked(contactService.getContacts).mockResolvedValue([]);
    });

    it('renders spendable balance by default and toggles to net balance mode in expert mode', async () => {
        render(
            <UiModeProvider initialMode="expert">
                <Dashboard />
            </UiModeProvider>
        );

        await waitFor(() => {
            // Spendable mode shows totalAmount = 700.00 (or 700,00 depending on environment locale)
            expect(screen.getByText(/700[.,]00/)).toBeInTheDocument();
        });

        // Click Net Balance toggle button
        const netModeBtn = screen.getByText('dashboard.modeNet');
        fireEvent.click(netModeBtn);

        await waitFor(() => {
            // In net balance mode, it displays netBalance = -300.00
            expect(screen.getByText(/-300[.,]00/)).toBeInTheDocument();
            // And shows own available frame
            expect(screen.getByText(/dashboard\.ownFrameAvailable.*700[.,]00/i)).toBeInTheDocument();
        });

        // Preference change should persist via UI preferences instead of localStorage
        await waitFor(() => {
            expect(settingsService.patchUiPreferences).toHaveBeenCalledWith({ balanceViewMode: 'net' });
        });
    });

    it('hides net balance toggle and omits duplicate top identity header in simple mode', async () => {
        render(
            <UiModeProvider initialMode="simple">
                <Dashboard />
            </UiModeProvider>
        );

        await waitFor(() => {
            expect(screen.getByText(/700[.,]00/)).toBeInTheDocument();
        });

        expect(screen.queryByText('dashboard.modeNet')).not.toBeInTheDocument();
        expect(screen.queryByTestId('tech-id')).not.toBeInTheDocument();
        expect(screen.queryByText('Alice')).not.toBeInTheDocument();
    });

    it('shows balance breakdown popover only in expert mode and hides info button in simple mode', async () => {
        const simpleRender = render(
            <UiModeProvider initialMode="simple">
                <Dashboard />
            </UiModeProvider>
        );

        await waitFor(() => {
            expect(screen.getByText('Minuto Standard')).toBeInTheDocument();
        });
        expect(screen.queryByLabelText('dashboard.balanceDetailsTooltip')).not.toBeInTheDocument();
        simpleRender.unmount();

        render(
            <UiModeProvider initialMode="expert">
                <Dashboard />
            </UiModeProvider>
        );

        await waitFor(() => {
            expect(screen.getByText('Minuto Standard')).toBeInTheDocument();
        });

        const infoBtn = screen.getByLabelText('dashboard.balanceDetailsTooltip');
        fireEvent.click(infoBtn);

        await waitFor(() => {
            expect(screen.getByText('dashboard.balanceBreakdownTitle')).toBeInTheDocument();
            expect(screen.getByText(/dashboard\.breakdownReceived/i)).toBeInTheDocument();
            expect(screen.getByText(/dashboard\.breakdownOwnAvailable/i)).toBeInTheDocument();
            expect(screen.getByText(/dashboard\.breakdownOwnCirculating/i)).toBeInTheDocument();
            expect(screen.getByText(/\+0[.,]00/)).toBeInTheDocument();
            expect(screen.getByText(/\+700[.,]00/)).toBeInTheDocument();
            expect(screen.getAllByText(/-300[.,]00/)).toHaveLength(2);
        });
        expect(mockNavigate).not.toHaveBeenCalled();
    });

    it('displays expiring soon warning banner and navigates to wallet with filter', async () => {
        render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByText('dashboard.expiringSoonTitle:1')).toBeInTheDocument();
        });

        const bannerText = screen.getByText('dashboard.expiringSoonTitle:1');
        const bannerCard = bannerText.closest('.cursor-pointer');
        expect(bannerCard).not.toBeNull();
        fireEvent.click(bannerCard as HTMLElement);
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'wallet',
            initialStatusFilter: 'active',
            initialFilter: 'expiringSoon',
        });
    });

    it('counts active vouchers expiring within 180 days (120d included, 200d excluded) in dashboard banner', async () => {
        const dayMs = 24 * 60 * 60 * 1000;
        vi.mocked(voucherService.getSummaries).mockResolvedValue([
            {
                ...mockVouchers[0],
                localInstanceId: 'inst-120d',
                validUntil: new Date(Date.now() + 120 * dayMs).toISOString(),
            },
            {
                ...mockVouchers[0],
                localInstanceId: 'inst-200d',
                validUntil: new Date(Date.now() + 200 * dayMs).toISOString(),
            },
        ]);

        render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByText('dashboard.expiringSoonTitle:1')).toBeInTheDocument();
        });
    });

    it('omits duplicate TechId and profile header pill even in expert mode because Sidebar shows identity', async () => {
        render(
            <UiModeProvider initialMode="expert">
                <Dashboard />
            </UiModeProvider>
        );
        await waitFor(() => {
            expect(screen.getByText(/700[.,]00/)).toBeInTheDocument();
        });

        expect(screen.queryByTestId('tech-id')).not.toBeInTheDocument();
        expect(screen.queryByText('Alice')).not.toBeInTheDocument();
    });

    it('renders primary action bar at the top with send, receive, and create buttons', async () => {
        render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByTestId('dashboard-primary-actions')).toBeInTheDocument();
        });

        const sendBtn = screen.getByTestId('dashboard-action-send');
        const receiveBtn = screen.getByTestId('dashboard-action-receive');
        const createBtn = screen.getByTestId('dashboard-action-create');

        expect(sendBtn).toBeInTheDocument();
        expect(receiveBtn).toBeInTheDocument();
        expect(createBtn).toBeInTheDocument();

        fireEvent.click(sendBtn);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'send_vouchers' });

        fireEvent.click(receiveBtn);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'receive_bundle' });

        fireEvent.click(createBtn);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'create_voucher', previousView: { view: 'logged_in' } });
    });

    it('displays concrete cause-based security warning with "Jetzt beheben" button and info hint', async () => {
        mockIntegrityReport = { type: 'manipulatedItems', items: ['item-1'] };
        render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByTestId('security-warning-card')).toBeInTheDocument();
        });

        expect(screen.getByText('Gutschein-Konflikt oder Datenabweichung erkannt')).toBeInTheDocument();
        expect(screen.getByTestId('fix-integrity-button')).toBeInTheDocument();

        // Clicking "Jetzt beheben" opens the integrity report modal
        fireEvent.click(screen.getByTestId('fix-integrity-button'));
        await waitFor(() => {
            expect(screen.getByText('integrity.manipulatedItemsTitle')).toBeInTheDocument();
        });
    });

    it('displays explanatory empty balance state with voucherBasics hint when balances are empty', async () => {
        vi.mocked(voucherService.getTotalBalanceByCurrency).mockResolvedValue([]);
        vi.mocked(voucherService.getSummaries).mockResolvedValue([]);

        render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByTestId('dashboard-empty-balances')).toBeInTheDocument();
        });

        expect(screen.getByText('Noch keine Gutscheine')).toBeInTheDocument();
        expect(screen.getByText(/Gutscheine sind Versprechen von Menschen/i)).toBeInTheDocument();

        // Check empty state buttons
        const createBtn = screen.getByTestId('empty-balance-create-btn');
        fireEvent.click(createBtn);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'create_voucher', previousView: { view: 'logged_in' } });
    });

    it('shows collapsible voucher overview with issuer and expiry, hiding full wallet button in simple mode and showing it in expert mode', async () => {
        const simpleRender = render(
            <UiModeProvider initialMode="simple">
                <Dashboard />
            </UiModeProvider>
        );

        const toggleBtn = await screen.findByTestId('dashboard-vouchers-toggle');
        expect(screen.queryByTestId('dashboard-vouchers-list')).not.toBeInTheDocument();

        fireEvent.click(toggleBtn);

        await waitFor(() => {
            expect(screen.getByTestId('dashboard-vouchers-list')).toBeInTheDocument();
        });

        const row = screen.getByTestId('dashboard-voucher-row');
        expect(row).toHaveTextContent(/700[.,]00 Minuto/);
        expect(row).toHaveTextContent('dashboard.voucherIssuedBy');
        expect(row).toHaveTextContent('dashboard.expiresInDays:15');
        expect(screen.queryByTestId('dashboard-open-wallet-btn')).not.toBeInTheDocument();

        fireEvent.click(row);
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'voucher_details',
            voucherId: 'inst-1',
            previousView: { view: 'logged_in' },
        });

        simpleRender.unmount();

        // Expert mode exposes button to open full voucher list with filters
        render(
            <UiModeProvider initialMode="expert">
                <Dashboard />
            </UiModeProvider>
        );

        fireEvent.click(await screen.findByTestId('dashboard-vouchers-toggle'));
        const openWalletBtn = await screen.findByTestId('dashboard-open-wallet-btn');
        fireEvent.click(openWalletBtn);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'wallet' });
    });

    it('hides security warning card when integrityReport is null and maps invalidSignature report', async () => {
        mockIntegrityReport = null;
        const firstRender = render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByText('Minuto Standard')).toBeInTheDocument();
        });
        expect(screen.queryByTestId('security-warning-card')).not.toBeInTheDocument();
        firstRender.unmount();

        mockIntegrityReport = { type: 'invalidSignature' };
        const sigRender = render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByTestId('security-warning-card')).toBeInTheDocument();
        });
        expect(screen.getByText('Ungültige Profil-Signatur erkannt')).toBeInTheDocument();
        sigRender.unmount();

        mockIntegrityReport = { type: 'missingIntegrityRecord' };
        render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByTestId('security-warning-card')).toBeInTheDocument();
        });
        expect(screen.getByText('Profil-Integrität muss aktualisiert werden')).toBeInTheDocument();
    });

    it('wires FirstStepsChecklist completion props and hides checklist when all setup steps are complete', async () => {
        const firstRender = render(<Dashboard />);

        expect(await screen.findByTestId('first-steps-checklist')).toBeInTheDocument();
        firstRender.unmount();

        vi.mocked(profileService.getProfile).mockResolvedValue({
            id: 'did:key:own',
            firstName: 'Alice',
            lastName: 'Tester',
            geo: ['48.13:11.58:20'],
        });
        vi.mocked(contactService.getContacts).mockResolvedValue([
            {
                did: 'did:key:contact1',
                profile: { id: 'did:key:contact1', firstName: 'Bob' },
                tags: [],
                addedAt: '2024-01-01T00:00:00Z',
                trustLevel: 1,
            },
        ]);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 1,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: 1700000000,
        });
        vi.mocked(recoveryService.getRecoveryProtectionStatus).mockResolvedValue({
            hasVoucher: true,
            confirmedGuardiansCount: 0,
            requiredThreshold: 0,
            guardians: [],
            emergencySheetConfirmedAt: 1700000000,
            hasIdentityRecovery: true,
            syncBackupCount: 1,
            hasSyncBackup: true,
            hasLocalBackup: true,
            hasVoucherBackup: true,
            guardianWards: [],
            rehearsalDue: false,
        });
        vi.mocked(settingsService.getConfig).mockResolvedValue({
            ...mockConfig,
            lifecycle: {
                ...mockConfig.lifecycle,
                lastBackupAt: '2026-01-01T00:00:00Z',
            },
        });

        render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByText('Minuto Standard')).toBeInTheDocument();
        });
        expect(screen.queryByTestId('first-steps-checklist')).not.toBeInTheDocument();
    });

    it('refreshes FirstStepsChecklist live when MY_PROFILE_UPDATED_EVENT fires', async () => {
        render(<Dashboard />);

        expect(await screen.findByTestId('first-steps-checklist')).toBeInTheDocument();
        expect(screen.getByTestId('checklist-step-location')).toBeInTheDocument();

        vi.mocked(profileService.getProfile).mockResolvedValue({
            id: 'did:key:own',
            firstName: 'Alice',
            lastName: 'Tester',
            geo: ['48.13:11.58:20'],
        });

        fireEvent(window, new CustomEvent('humoco:my-profile-updated'));

        await waitFor(() => {
            expect(screen.queryByTestId('checklist-step-location')).not.toBeInTheDocument();
        });
    });

    it('omits unread-messages-dashboard-card even when inbox has unread threads', async () => {
        vi.mocked(postService.getPostInboxSummary).mockResolvedValue({
            pendingSignRequests: [],
            pendingWotHandshakes: [],
            messageThreads: [
                {
                    threadId: 'thr-dash-1',
                    counterpartyDid: 'did:key:zBob',
                    counterpartyName: 'Bob',
                    context: { kind: 'direct' },
                    messages: [{ msgId: 'm1', sender: 'peer', text: 'Hi', createdAt: 1000 }],
                    createdAt: 1000,
                    updatedAt: 1000,
                    unread: true,
                    replySyncs: [],
                    isContact: true,
                },
            ],
            unacknowledgedPayments: [],
        });

        render(<Dashboard />);

        await waitFor(() => {
            expect(screen.getByText(/700[.,]00/)).toBeInTheDocument();
        });
        expect(screen.queryByTestId('unread-messages-dashboard-card')).not.toBeInTheDocument();
    });

    it('shows risk-based backup warning at zero balance when contacts exist, and omits it on zero-risk empty wallet', async () => {
        vi.mocked(voucherService.getTotalBalanceByCurrency).mockResolvedValue([]);
        vi.mocked(voucherService.getSummaries).mockResolvedValue([]);
        vi.mocked(contactService.getContacts).mockResolvedValue([]);

        const zeroRiskRender = render(<Dashboard />);
        await waitFor(() => {
            expect(screen.getByTestId('dashboard-empty-balances')).toBeInTheDocument();
        });
        expect(screen.queryByTestId('protection-warning-banner')).not.toBeInTheDocument();
        zeroRiskRender.unmount();

        vi.mocked(contactService.getContacts).mockResolvedValue([
            {
                did: 'did:key:alice',
                profile: { id: 'did:key:alice', firstName: 'Alice' },
                tags: [],
                addedAt: '2026-01-01T00:00:00Z',
            },
        ]);

        render(<Dashboard />);
        const banner = await screen.findByTestId('protection-warning-banner');
        fireEvent.click(banner);
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'settings',
            initialSection: 'backup',
        });
    });

    it('routes protection-warning-banner to security when voucher backup is healthy and only identity recovery is missing', async () => {
        vi.mocked(recoveryService.getRecoveryProtectionStatus).mockResolvedValue({
            hasVoucher: true,
            confirmedGuardiansCount: 0,
            requiredThreshold: 0,
            guardians: [],
            emergencySheetConfirmedAt: null,
            hasIdentityRecovery: false,
            syncBackupCount: 1,
            hasSyncBackup: true,
            hasLocalBackup: true,
            hasVoucherBackup: true,
            guardianWards: [],
            rehearsalDue: false,
        });
        vi.mocked(settingsService.getConfig).mockResolvedValue({
            ...mockConfig,
            lifecycle: {
                ...mockConfig.lifecycle,
                lastBackupAt: new Date().toISOString(),
            },
        });

        render(<Dashboard />);
        const banner = await screen.findByTestId('protection-warning-banner');
        fireEvent.click(banner);
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'settings',
            initialSection: 'security',
        });
    });

    it('groups multiple pending sign requests into one expandable banner', async () => {
        vi.mocked(postService.getPostInboxSummary).mockResolvedValue({
            pendingSignRequests: [
                {
                    msgId: 'sig-1',
                    senderDid: 'did:key:z1',
                    senderName: 'Bob',
                    createdAt: 1000,
                    replySyncs: [],
                    containerBytes: [1, 2],
                },
                {
                    msgId: 'sig-2',
                    senderDid: 'did:key:z2',
                    senderName: 'Clara',
                    createdAt: 1001,
                    replySyncs: [],
                    containerBytes: [3, 4],
                },
            ],
            pendingWotHandshakes: [],
            messageThreads: [],
            unacknowledgedPayments: [],
        });

        render(<Dashboard />);

        const groupCard = await screen.findByTestId('pending-sign-requests-group-card');
        expect(groupCard).toHaveTextContent('dashboard.pendingSignRequestsGroupTitle:2');
        expect(screen.queryAllByTestId('pending-sign-request-card')).toHaveLength(0);

        fireEvent.click(screen.getByTestId('toggle-sign-requests-group-button'));
        expect(screen.getAllByTestId('pending-sign-request-card')).toHaveLength(2);
    });

    it('handleReconcileSyncAlert shows still-blocked feedback and keeps stale alert when pendingRestoreL2Reconciliation stays true', async () => {
        const staleConfig: AppConfigDto = {
            ...mockConfig,
            lifecycle: {
                ...mockConfig.lifecycle,
                pendingRestoreL2Reconciliation: true,
                walletSyncAlert: {
                    kind: 'stale_local_backup',
                    mirrorWriteUrl: 'https://sync.example/sync.php',
                    localEpoch: 1,
                    localTxNonce: 2,
                    remoteEpoch: 2,
                    remoteTxNonce: 5,
                    detectedAt: '2026-11-30T00:00:00Z',
                    hasSignedAckProof: false,
                },
            },
        };
        vi.mocked(settingsService.getConfig)
            .mockResolvedValueOnce(staleConfig)
            // Fallback branch test when refreshed getConfig fails while pending stays true
            .mockRejectedValueOnce(new Error('transient config error'))
            .mockResolvedValueOnce({
                ...mockConfig,
                lifecycle: {
                    ...mockConfig.lifecycle,
                    pendingRestoreL2Reconciliation: false,
                    walletSyncAlert: null,
                },
            });
        vi.mocked(backupService.reconcileRestoredWalletL2)
            .mockResolvedValueOnce({
                activeVoucherQueriesCount: 0,
                reconciledSpentCount: 0,
                l2ReconciliationStatus: 'reconciled',
                pendingRestoreL2Reconciliation: true,
            })
            .mockResolvedValueOnce({
                activeVoucherQueriesCount: 1,
                reconciledSpentCount: 0,
                l2ReconciliationStatus: 'reconciled',
                pendingRestoreL2Reconciliation: false,
            });

        render(<Dashboard />);

        const reconcileBtn = await screen.findByRole('button', {
            name: /Gutscheine jetzt abgleichen|dashboard\.syncAlertReconcileBtn/i,
        });
        fireEvent.click(reconcileBtn);

        await waitFor(() => {
            expect(
                screen.getByText(/Online-Sicherheitsabgleich ist noch nicht abgeschlossen/i)
            ).toBeInTheDocument();
        });
        expect(
            screen.getByRole('button', {
                name: /Gutscheine jetzt abgleichen|dashboard\.syncAlertReconcileBtn/i,
            })
        ).toBeInTheDocument();

        // Positive control: once pendingRestoreL2Reconciliation becomes false, alert clears
        fireEvent.click(reconcileBtn);
        await waitFor(() => {
            expect(
                screen.queryByRole('button', {
                    name: /Gutscheine jetzt abgleichen|dashboard\.syncAlertReconcileBtn/i,
                })
            ).not.toBeInTheDocument();
        });
    });

    it('renders zero-sync quick start inside first-steps-checklist when 0 syncs exist and hides on live sync status update', async () => {
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValueOnce({
            connectedCount: 0,
            pendingCount: 0,
            failingCount: 0,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: null,
        });

        render(<Dashboard />);

        const checklist = await screen.findByTestId('first-steps-checklist');
        const quickStart = await screen.findByTestId('dashboard-zero-sync-card');
        expect(checklist).toContainElement(quickStart);

        // Clicking connect opens StarterSyncConfirmModal
        fireEvent.click(screen.getByTestId('dashboard-connect-starter-btn'));
        expect(await screen.findByRole('dialog')).toBeInTheDocument();

        // Live sync update event hides the zero-sync quick start without requiring full page reload
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValueOnce({
            connectedCount: 1,
            pendingCount: 0,
            failingCount: 0,
            friendSyncs: 0,
            publicSyncs: 1,
            hasOwnSync: false,
            lastSyncAt: 1700000000,
        });
        window.dispatchEvent(new Event('humoco:sync-status-updated'));

        await waitFor(() => {
            expect(screen.queryByTestId('dashboard-zero-sync-card')).not.toBeInTheDocument();
        });
    });

    it('hides zero-sync quick start when syncOverview has connected, pending, or failing syncs', async () => {
        const cases = [
            { connectedCount: 1, pendingCount: 0, failingCount: 0 },
            { connectedCount: 0, pendingCount: 1, failingCount: 0 },
            { connectedCount: 0, pendingCount: 0, failingCount: 1 },
        ];

        for (const syncCase of cases) {
            vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValueOnce({
                ...syncCase,
                friendSyncs: 0,
                publicSyncs: syncCase.connectedCount,
                hasOwnSync: false,
                lastSyncAt: null,
            });

            const { unmount } = render(<Dashboard />);
            await screen.findByTestId('first-steps-checklist');
            expect(screen.queryByTestId('dashboard-zero-sync-card')).not.toBeInTheDocument();
            unmount();
        }
    });

    it('keeps newer SYNC_STATUS_UPDATED_EVENT syncOverview when an older in-flight fetchData resolves afterwards', async () => {
        let resolveSlowBalances!: (val: AggregatedBalance[]) => void;
        vi.mocked(voucherService.getTotalBalanceByCurrency).mockImplementationOnce(
            () =>
                new Promise((resolve) => {
                    resolveSlowBalances = resolve;
                }),
        );
        vi.mocked(marketService.getSyncOverviewStatus)
            // Initial fetchData resolves quickly with stale connectedCount: 0 while balances is still in flight
            .mockResolvedValueOnce({
                connectedCount: 0,
                pendingCount: 0,
                failingCount: 0,
                friendSyncs: 0,
                publicSyncs: 0,
                hasOwnSync: false,
                lastSyncAt: null,
            })
            // Live SYNC_STATUS_UPDATED_EVENT arrives with connectedCount: 1 before fetchData settles
            .mockResolvedValueOnce({
                connectedCount: 1,
                pendingCount: 0,
                failingCount: 0,
                friendSyncs: 0,
                publicSyncs: 1,
                hasOwnSync: false,
                lastSyncAt: 1700000100,
            });

        render(<Dashboard />);

        // Trigger the newer sync event while initial fetchData is still blocked on balances
        await waitFor(() => {
            expect(marketService.getSyncOverviewStatus).toHaveBeenCalledTimes(1);
        });
        window.dispatchEvent(new Event('humoco:sync-status-updated'));
        await waitFor(() => {
            expect(marketService.getSyncOverviewStatus).toHaveBeenCalledTimes(2);
        });

        // Now settle the older in-flight fetchData — it must NOT overwrite syncOverview back to 0
        resolveSlowBalances(mockBalances);

        await screen.findByTestId('first-steps-checklist');
        expect(screen.queryByTestId('dashboard-zero-sync-card')).not.toBeInTheDocument();
    });
});
