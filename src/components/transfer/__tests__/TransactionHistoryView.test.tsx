// src/components/__tests__/TransactionHistoryView.test.tsx
import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { TransactionHistoryView } from '../TransactionHistoryView';
import { UiModeProvider } from '../../../context/UiModeContext';
import { transferService } from '../../../services/transferService';
import { contactService } from '../../../services/contactService';
import { settingsService } from '../../../services/settingsService';
import { AppConfigDto, TransactionRecord, Contact, WalletEvent } from '../../../types';
import { writeText } from '@tauri-apps/plugin-clipboard-manager';
import { save } from '@tauri-apps/plugin-dialog';
import { writeFile } from '@tauri-apps/plugin-fs';

vi.mock('../../../services/transferService');
vi.mock('../../../services/contactService');
vi.mock('../../../services/settingsService');
vi.mock('@tauri-apps/plugin-clipboard-manager', () => ({
    writeText: vi.fn(),
    readText: vi.fn(),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({
    save: vi.fn(),
}));
vi.mock('@tauri-apps/plugin-fs', () => ({
    writeFile: vi.fn(),
}));

const mockNavigate = vi.fn();
const mockGoBack = vi.fn();

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
        goBack: mockGoBack,
        appState: { view: 'transaction_history' },
    }),
}));

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (key: string, options?: Record<string, unknown>) => {
            if (key === 'error.sync.payloadTooLarge') return 'Payload exceeds sync size limit';
            if (options?.count !== undefined) return `${key}:${options.count}`;
            if (options?.details !== undefined) return `${key}:${options.details}`;
            if (options?.error !== undefined) return `${key}:${options.error}`;
            return key;
        },
        i18n: { language: 'de' },
    }),
}));

const mockRecords: TransactionRecord[] = [
    {
        id: 'tx-1-rec',
        direction: 'received',
        senderId: 'did:key:z6MkhaXG',
        senderProfileName: 'Alice Wonder',
        timestamp: '2026-06-01T12:00:00.000Z',
        summableAmounts: { 'Minuto': '100.00' },
        countableItems: {},
        involvedVouchers: ['v-1'],
        bundleId: 'bundle-alice-1111',
        notes: 'Honig und Apfelsaft',
        bundleData: [1, 2, 3]
    },
    {
        id: 'tx-2-sent',
        direction: 'sent',
        recipientId: 'did:key:z6MkpTHR',
        timestamp: '2026-06-02T15:30:00.000Z',
        summableAmounts: { 'Minuto': '30.00' },
        countableItems: {},
        involvedVouchers: ['v-2'],
        bundleId: 'bundle-bob-2222',
        notes: 'Werkstattmiete Juni',
        bundleData: [4, 5, 6]
    },
    {
        id: 'tx-3-sent-freetaler',
        direction: 'sent',
        recipientId: 'did:key:z6Mkunknown',
        timestamp: '2025-01-01T10:00:00.000Z',
        summableAmounts: { 'FreeTaler': '15.00' },
        countableItems: {},
        involvedVouchers: ['v-3'],
        bundleId: 'bundle-charlie-3333',
        notes: 'Alte Zahlung aus 2025'
    }
];

const mockContacts: Contact[] = [
    {
        did: 'did:key:z6MkpTHR',
        profile: {
            id: 'did:key:z6MkpTHR',
            firstName: 'Bob',
            lastName: 'Baumeister'
        },
        tags: [],
        addedAt: '2026-01-01T00:00:00.000Z',
        trustLevel: 2,
        desiredHops: 3
    }
];

const mockOfflineConfig: AppConfigDto = {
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
        autoBackupEnabled: false,
        syncBackupEnabled: false,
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

const mockSyncEnabledConfig: AppConfigDto = {
    ...mockOfflineConfig,
    securityPolicy: {
        ...mockOfflineConfig.securityPolicy,
        publicSyncs: [
            {
                writeUrl: 'https://sync.example',
                readUrl: 'https://sync.example',
                dropPub: 'drop-pub-1',
                accessPubkey: 'acc-pub-1',
                enabled: true,
                authorizedChannels: ['post'],
            },
        ],
    },
};

describe('TransactionHistoryView', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        localStorage.clear();
        vi.mocked(transferService.getHistory).mockResolvedValue([...mockRecords]);
        vi.mocked(transferService.getEventHistory).mockResolvedValue([]);
        vi.mocked(contactService.getContacts).mockResolvedValue([...mockContacts]);
        vi.mocked(contactService.saveContact).mockResolvedValue();
        vi.mocked(settingsService.getConfig).mockResolvedValue(mockSyncEnabledConfig);
    });

    const renderWithMode = (mode: 'simple' | 'expert') => {
        return render(
            <UiModeProvider initialMode={mode}>
                <TransactionHistoryView />
            </UiModeProvider>
        );
    };

    it('renders transaction records cleanly in simple mode without raw receipt hashes or open secondary filters', async () => {
        renderWithMode('simple');

        await waitFor(() => {
            expect(screen.getByText('Bob Baumeister')).toBeInTheDocument();
        });

        expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        expect(screen.getByText('"Honig und Apfelsaft"')).toBeInTheDocument();
        expect(screen.getByText('"Werkstattmiete Juni"')).toBeInTheDocument();

        // Receipt numbers & secondary filters hidden in simple mode by default
        expect(screen.queryByText('#bundle-a')).not.toBeInTheDocument();
        expect(screen.queryByTestId('history-filters-content')).not.toBeInTheDocument();
        expect(screen.getByTestId('history-filters-toggle')).toBeInTheDocument();
        expect(screen.getByTestId('page-header-more-actions')).toBeInTheDocument();
    });

    it('renders short receipt numbers and open secondary filters in expert mode', async () => {
        renderWithMode('expert');

        await waitFor(() => {
            expect(screen.getByText('Bob Baumeister')).toBeInTheDocument();
        });

        expect(screen.getByText('#bundle-a')).toBeInTheDocument();
        expect(screen.getByText('#bundle-b')).toBeInTheDocument();
        expect(screen.getByTestId('history-filters-content')).toBeInTheDocument();
    });

    it('toggles transaction details open and closed on row click with full IDs in expert mode', async () => {
        renderWithMode('expert');

        await waitFor(() => {
            expect(screen.getByText('Bob Baumeister')).toBeInTheDocument();
        });

        // Initially expanded details not shown
        expect(screen.queryByText('bundle-alice-1111')).not.toBeInTheDocument();

        // Click on Alice's row
        const aliceRow = screen.getByText('Alice Wonder').closest('.p-4');
        expect(aliceRow).toBeInstanceOf(HTMLElement);
        fireEvent.click(aliceRow as HTMLElement);

        // Expanded details now visible
        await waitFor(() => {
            expect(screen.getByText('bundle-alice-1111')).toBeInTheDocument();
            expect(screen.getByText('did:key:z6MkhaXG')).toBeInTheDocument();
        });

        // Click on the same row again -> closes it
        fireEvent.click(aliceRow as HTMLElement);
        await waitFor(() => {
            expect(screen.queryByText('bundle-alice-1111')).not.toBeInTheDocument();
        });
    });

    it('hides transaction and counterparty IDs in simple mode while keeping TechIds available in expert mode', async () => {
        const { unmount } = renderWithMode('simple');

        await waitFor(() => {
            expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        });

        // Open Alice's row in simple mode
        const aliceRow = screen.getByText('Alice Wonder').closest('.p-4');
        expect(aliceRow).toBeInstanceOf(HTMLElement);
        fireEvent.click(aliceRow as HTMLElement);

        await waitFor(() => {
            expect(screen.getByText('history.txStatus')).toBeInTheDocument();
        });

        // Neither full IDs nor truncated TechId fingerprints should leak in simple mode
        expect(screen.queryByTestId('tech-id-copy')).not.toBeInTheDocument();
        expect(screen.queryByText('bundle-alice-1111')).not.toBeInTheDocument();
        expect(screen.queryByText('did:key:z6MkhaXG')).not.toBeInTheDocument();
        expect(screen.queryByText('…MkhaXG')).not.toBeInTheDocument();
        unmount();

        // Expert mode exposes both TechId values and copy actions
        renderWithMode('expert');
        const expertRow = (await screen.findByText('Alice Wonder')).closest('.p-4') as HTMLElement;
        fireEvent.click(expertRow);
        await waitFor(() => {
            expect(screen.getAllByTestId('tech-id-copy')).toHaveLength(2);
        });
        const [copyTxBtn, copyDidBtn] = screen.getAllByTestId('tech-id-copy');
        fireEvent.click(copyTxBtn);
        expect(writeText).toHaveBeenCalledWith('bundle-alice-1111');
        fireEvent.click(copyDidBtn);
        expect(writeText).toHaveBeenCalledWith('did:key:z6MkhaXG');
    });

    it('filters transactions by direction (all, inbound, outbound)', async () => {
        renderWithMode('simple');

        await waitFor(() => {
            expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
            expect(screen.getByText('Bob Baumeister')).toBeInTheDocument();
        });

        // Filter only received (inbound)
        const inboundBtn = screen.getByText('history.filterInbound');
        fireEvent.click(inboundBtn);

        expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        expect(screen.queryByText('Bob Baumeister')).not.toBeInTheDocument();

        // Filter only sent (outbound)
        const outboundBtn = screen.getByText('history.filterOutbound');
        fireEvent.click(outboundBtn);

        expect(screen.queryByText('Alice Wonder')).not.toBeInTheDocument();
        expect(screen.getByText('Bob Baumeister')).toBeInTheDocument();

        // Reset to all
        const allBtn = screen.getByText('history.filterAllDirections');
        fireEvent.click(allBtn);

        expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        expect(screen.getByText('Bob Baumeister')).toBeInTheDocument();
    });

    it('filters transactions by search query matching contact name or notes', async () => {
        renderWithMode('simple');

        await waitFor(() => {
            expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        });

        const searchInput = screen.getByPlaceholderText('history.searchPlaceholder');
        
        // Search by resolved contact name
        fireEvent.change(searchInput, { target: { value: 'Baumeister' } });
        expect(screen.getByText('Bob Baumeister')).toBeInTheDocument();
        expect(screen.queryByText('Alice Wonder')).not.toBeInTheDocument();

        // Search by notes
        fireEvent.change(searchInput, { target: { value: 'Apfelsaft' } });
        expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        expect(screen.queryByText('Bob Baumeister')).not.toBeInTheDocument();

        // Search by bundle ID
        fireEvent.change(searchInput, { target: { value: 'bundle-bob' } });
        expect(screen.getByText('Bob Baumeister')).toBeInTheDocument();
        expect(screen.queryByText('Alice Wonder')).not.toBeInTheDocument();
    });

    it('shows "+ Als Kontakt speichern" only for unknown counterparties and opens dialog', async () => {
        renderWithMode('simple');

        await waitFor(() => {
            expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        });

        // 1. Open Bob's row (Bob is already in mockContacts)
        const bobRow = screen.getByText('Bob Baumeister').closest('.p-4');
        expect(bobRow).toBeInstanceOf(HTMLElement);
        fireEvent.click(bobRow as HTMLElement);

        await waitFor(() => {
            expect(screen.getByText('history.txStatus')).toBeInTheDocument();
        });
        // Bob is known -> no save contact button
        expect(screen.queryByText('history.saveAsContact')).not.toBeInTheDocument();

        // Close Bob's row
        fireEvent.click(bobRow as HTMLElement);

        // 2. Open Alice's row (Alice's DID is NOT in mockContacts)
        const aliceRow = screen.getByText('Alice Wonder').closest('.p-4');
        expect(aliceRow).toBeInstanceOf(HTMLElement);
        fireEvent.click(aliceRow as HTMLElement);

        await waitFor(() => {
            expect(screen.getByText('history.saveAsContact')).toBeInTheDocument();
        });

        // Click save contact -> opens ContactDialog
        fireEvent.click(screen.getByText('history.saveAsContact'));

        await waitFor(() => {
            expect(screen.getByText('contacts.addNewContact')).toBeInTheDocument();
        });
    });

    it('does not show deprecated Activities button or event log disclosures in simple mode', async () => {
        const mockEvents: WalletEvent[] = [
            {
                eventId: 'ev-1',
                localInstanceId: 'v-1',
                voucherId: 'voucher-1',
                timestamp: '2026-06-01T12:00:00.000Z',
                eventType: 'transferReceived',
                bffData: {
                    displayCurrency: 'Minuto',
                    amount: '100.00',
                    isTestVoucher: false,
                    counterpartyId: 'did:key:z6MkhaXG',
                    counterpartyName: 'Alice Wonder',
                },
            },
        ];
        vi.mocked(transferService.getEventHistory).mockResolvedValue(mockEvents);

        renderWithMode('simple');

        await waitFor(() => {
            expect(screen.getByTestId('page-header-more-actions')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByTestId('page-header-more-actions'));
        expect(screen.getByText('history.exportCsv')).toBeInTheDocument();
        expect(screen.queryByText('history.eventLogButton')).not.toBeInTheDocument();
        expect(screen.queryByTestId('history-event-log-toggle')).not.toBeInTheDocument();

        // Expand transaction row: per-tx event log remains expert-only
        fireEvent.click(screen.getByText('Alice Wonder'));
        await waitFor(() => {
            expect(screen.getByText('history.txStatus')).toBeInTheDocument();
        });
        expect(screen.queryByTestId('tx-event-log-toggle')).not.toBeInTheDocument();
    });

    it('renders global and per-transaction event log disclosures in expert mode', async () => {
        const mockEvents: WalletEvent[] = [
            {
                eventId: 'ev-1',
                localInstanceId: 'v-1',
                voucherId: 'voucher-1',
                timestamp: '2026-06-01T12:00:00.000Z',
                eventType: 'transferReceived',
                bffData: {
                    displayCurrency: 'Minuto',
                    amount: '100.00',
                    isTestVoucher: false,
                    counterpartyId: 'did:key:z6MkhaXG',
                    counterpartyName: 'Alice Wonder',
                },
            },
            {
                eventId: 'ev-2',
                localInstanceId: 'v-created-99',
                voucherId: 'voucher-99',
                timestamp: '2026-05-01T09:00:00.000Z',
                eventType: 'voucherCreated',
                bffData: {
                    displayCurrency: 'Minuto',
                    amount: '50.00',
                    isTestVoucher: false,
                },
            },
        ];
        vi.mocked(transferService.getEventHistory).mockResolvedValue(mockEvents);

        renderWithMode('expert');

        const globalToggle = await screen.findByTestId('history-event-log-toggle');
        expect(screen.queryByTestId('history-event-log-content')).not.toBeInTheDocument();

        fireEvent.click(globalToggle);
        await waitFor(() => {
            expect(screen.getByTestId('history-event-log-content')).toBeInTheDocument();
            expect(screen.getByText('history.eventCreated')).toBeInTheDocument();
        });

        // Expand tx-1-rec and inspect per-transaction event log
        fireEvent.click(screen.getByText('Alice Wonder'));
        const txToggle = await screen.findByTestId('tx-event-log-toggle');
        fireEvent.click(txToggle);

        await waitFor(() => {
            expect(screen.getByTestId('tx-event-log-content')).toBeInTheDocument();
            expect(screen.getByTestId('tx-event-log-content')).toHaveTextContent('#v-1');
        });
    });

    it('triggers CSV export from the header more menu in expert mode', async () => {
        vi.mocked(save).mockResolvedValue('/path/to/kontoauszug.csv');
        vi.mocked(writeFile).mockResolvedValue();

        renderWithMode('expert');

        await waitFor(() => {
            expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByTestId('page-header-more-actions'));
        const exportBtn = await screen.findByText('history.exportCsv');
        fireEvent.click(exportBtn);

        await waitFor(() => {
            expect(save).toHaveBeenCalledWith(expect.objectContaining({
                filters: [{ name: 'CSV (*.csv)', extensions: ['csv'] }]
            }));
            expect(writeFile).toHaveBeenCalled();
            expect(screen.getByText('history.exportCsvSuccess')).toBeInTheDocument();
        });
    });

    it('renders per-currency summary entries even when a currency has only outbound amounts', async () => {
        vi.mocked(transferService.getHistory).mockResolvedValue([
            {
                id: 'tx-in-ft',
                direction: 'received',
                senderId: 'did:key:zBob123456',
                recipientId: 'did:key:zMe',
                timestamp: '2026-11-10T10:00:00Z',
                summableAmounts: { FreeTaler: '10' },
                countableItems: {},
                bundleId: 'bundle-ft-in',
                involvedVouchers: [],
            },
            {
                id: 'tx-out-min',
                direction: 'sent',
                senderId: 'did:key:zMe',
                recipientId: 'did:key:zAlice123456',
                timestamp: '2026-11-11T10:00:00Z',
                summableAmounts: { Minuto: '60' },
                countableItems: {},
                bundleId: 'bundle-min-out',
                involvedVouchers: [],
            },
        ]);

        render(<TransactionHistoryView />);

        await waitFor(() => {
            const summaryLabel = screen.getByText('history.summaryBookings:2');
            const summaryBar = summaryLabel.parentElement?.parentElement;
            expect(summaryBar).toBeInstanceOf(HTMLElement);
            const summaryText = (summaryBar as HTMLElement).textContent ?? '';
            expect(summaryText).toMatch(/\+10[.,]00\s*\/\s*-0[.,]00 FreeTaler/);
            expect(summaryText).toMatch(/\+0[.,]00\s*\/\s*-60[.,]00 Minuto/);
        });
    });

    it('renders empty state CTAs when history is empty, filter-empty hint when filtered out, and surfaces load error when getHistory rejects', async () => {
        vi.mocked(transferService.getHistory).mockResolvedValue([]);

        const { unmount } = renderWithMode('simple');
        expect(await screen.findByText('history.emptyTitle')).toBeInTheDocument();
        expect(screen.getByText('history.emptyDesc')).toBeInTheDocument();
        expect(screen.queryByText('history.noMatchingTx')).not.toBeInTheDocument();

        fireEvent.click(screen.getByRole('button', { name: 'voucher.create' }));
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'create_voucher',
            previousView: { view: 'transaction_history' },
        });
        unmount();

        // Non-empty history filtered down to zero matches shows noMatchingTx + adjustFilter
        vi.mocked(transferService.getHistory).mockResolvedValue([
            {
                id: 'tx-1',
                direction: 'received',
                senderId: 'did:key:zBob123456',
                recipientId: 'did:key:zMe',
                timestamp: '2026-11-10T10:00:00Z',
                summableAmounts: { Minuto: '10' },
                countableItems: {},
                bundleId: 'bundle-1',
                involvedVouchers: [],
            },
        ]);
        const { unmount: unmountFiltered } = renderWithMode('simple');
        const searchInput = await screen.findByPlaceholderText('history.searchPlaceholder');
        fireEvent.change(searchInput, { target: { value: 'does-not-match-anything' } });
        expect(await screen.findByText('history.noMatchingTx')).toBeInTheDocument();
        expect(screen.getByText('history.adjustFilter')).toBeInTheDocument();
        unmountFiltered();

        vi.mocked(transferService.getHistory).mockRejectedValue(new Error('storage failure'));
        renderWithMode('simple');
        expect(await screen.findByText('history.loadFailed:storage failure')).toBeInTheDocument();
    });

    it('skips writeFile when CSV save dialog is cancelled', async () => {
        vi.mocked(save).mockResolvedValueOnce(null);

        renderWithMode('expert');
        await waitFor(() => {
            expect(screen.getByText('Alice Wonder')).toBeInTheDocument();
        });
        fireEvent.click(screen.getByTestId('page-header-more-actions'));
        fireEvent.click(await screen.findByText('history.exportCsv'));

        await waitFor(() => {
            expect(save).toHaveBeenCalledTimes(1);
        });
        expect(writeFile).not.toHaveBeenCalled();
    });

    it('shows acknowledged badge and detail timestamp on sent Sync payments once PostDeliveryReceipt was recorded', async () => {
        const ackedTs = 1795600000;
        vi.mocked(transferService.getHistory).mockResolvedValue([
            {
                id: 'tx-sent-acked',
                direction: 'sent',
                senderId: 'did:key:zMe',
                recipientId: 'did:key:z6MkpTHR',
                timestamp: '2026-11-20T10:00:00.000Z',
                summableAmounts: { Minuto: '25.00' },
                countableItems: {},
                involvedVouchers: ['v-1'],
                bundleId: 'bundle-acked-1',
                bundleData: [1, 2, 3],
                acknowledgedAt: ackedTs,
            },
            {
                id: 'tx-sent-pending',
                direction: 'sent',
                senderId: 'did:key:zMe',
                recipientId: 'did:key:z6MkpTHR',
                timestamp: '2026-11-21T10:00:00.000Z',
                summableAmounts: { Minuto: '10.00' },
                countableItems: {},
                involvedVouchers: ['v-2'],
                bundleId: 'bundle-pending-2',
                bundleData: [4, 5, 6],
            },
        ]);
        const { postService } = await import('../../../services/postService');
        const postSummarySpy = vi.spyOn(postService, 'getPostInboxSummary').mockResolvedValueOnce({
            pendingSignRequests: [],
            pendingWotHandshakes: [],
            pendingTolerancePayments: [],
            messageThreads: [],
            unsupportedMessages: [],
            unacknowledgedPayments: ['bundle-pending-2'],
        });

        try {
            renderWithMode('simple');

            expect(await screen.findByTestId('acknowledged-payment-badge')).toHaveTextContent(
                'history.postAcknowledgedBadge',
            );
            expect(screen.getByTestId('unacknowledged-payment-badge')).toHaveTextContent(
                'history.postWaitingForPickup',
            );

            // Expanding the acknowledged row shows detail notice and hides redeposit CTA
            fireEvent.click(screen.getByTestId('acknowledged-payment-badge'));
            expect(await screen.findByTestId('acknowledged-payment-detail')).toHaveTextContent(
                'history.postAcknowledgedAt',
            );
            expect(screen.queryByTestId('history-redeposit-button')).not.toBeInTheDocument();

            // Expanding the unacknowledged row shows redeposit CTA
            fireEvent.click(screen.getByTestId('unacknowledged-payment-badge'));
            expect(await screen.findByTestId('history-redeposit-button')).toBeInTheDocument();
        } finally {
            postSummarySpy.mockRestore();
        }
    });

    it('translates backend redeposit error codes into partial warning feedback on history redeposit', async () => {
        vi.mocked(transferService.getHistory).mockResolvedValue([
            {
                id: 'tx-sent-redeposit',
                direction: 'sent',
                senderId: 'did:key:zMe',
                recipientId: 'did:key:z6MkpTHR',
                timestamp: '2026-11-21T10:00:00.000Z',
                summableAmounts: { Minuto: '10.00' },
                countableItems: {},
                involvedVouchers: ['v-2'],
                bundleId: 'bundle-redeposit-err',
                bundleData: [4, 5, 6],
            },
        ]);
        const { postService } = await import('../../../services/postService');
        const postSummarySpy = vi.spyOn(postService, 'getPostInboxSummary').mockResolvedValueOnce({
            pendingSignRequests: [],
            pendingWotHandshakes: [],
            pendingTolerancePayments: [],
            messageThreads: [],
            unsupportedMessages: [],
            unacknowledgedPayments: ['bundle-redeposit-err'],
        });
        const redepositSpy = vi.spyOn(postService, 'depositTransferToPost').mockResolvedValueOnce({
            depositedTo: 1,
            recipientDepositedTo: 1,
            msgId: 'msg-redeposited',
            deferredCount: 0,
            queuedForNextFlush: false,
            errors: ['error.sync.payloadTooLarge'],
        });

        try {
            renderWithMode('simple');
            fireEvent.click(await screen.findByTestId('unacknowledged-payment-badge'));
            fireEvent.click(await screen.findByTestId('history-redeposit-button'));

            expect(
                await screen.findByText(
                    /transfer\.depositedPartialWarning:Payload exceeds sync size limit/,
                ),
            ).toBeInTheDocument();
            expect(screen.queryByText(/error\.sync\.payloadTooLarge/)).not.toBeInTheDocument();
        } finally {
            redepositSpy.mockRestore();
            postSummarySpy.mockRestore();
        }
    });

    it('renders translated redeposit error without partial-warning wrapper when zero deposits succeeded', async () => {
        vi.mocked(transferService.getHistory).mockResolvedValue([
            {
                id: 'tx-sent-redeposit-fail',
                direction: 'sent',
                senderId: 'did:key:zMe',
                recipientId: 'did:key:z6MkpTHR',
                timestamp: '2026-11-21T10:00:00.000Z',
                summableAmounts: { Minuto: '10.00' },
                countableItems: {},
                involvedVouchers: ['v-2'],
                bundleId: 'bundle-redeposit-fail',
                bundleData: [4, 5, 6],
            },
        ]);
        const { postService } = await import('../../../services/postService');
        const postSummarySpy = vi.spyOn(postService, 'getPostInboxSummary').mockResolvedValueOnce({
            pendingSignRequests: [],
            pendingWotHandshakes: [],
            pendingTolerancePayments: [],
            messageThreads: [],
            unsupportedMessages: [],
            unacknowledgedPayments: ['bundle-redeposit-fail'],
        });
        const redepositSpy = vi.spyOn(postService, 'depositTransferToPost').mockResolvedValueOnce({
            depositedTo: 0,
            recipientDepositedTo: 0,
            msgId: 'msg-redeposit-fail',
            deferredCount: 0,
            queuedForNextFlush: false,
            errors: ['error.sync.payloadTooLarge'],
        });

        try {
            renderWithMode('simple');
            fireEvent.click(await screen.findByTestId('unacknowledged-payment-badge'));
            fireEvent.click(await screen.findByTestId('history-redeposit-button'));

            expect(await screen.findByText(/Payload exceeds sync size limit/)).toBeInTheDocument();
            expect(screen.queryByText(/transfer\.depositedPartialWarning/)).not.toBeInTheDocument();
            expect(screen.queryByText(/error\.sync\.payloadTooLarge/)).not.toBeInTheDocument();
        } finally {
            redepositSpy.mockRestore();
            postSummarySpy.mockRestore();
        }
    });

    it('uses stacked mobile row layout (flex-col sm:flex-row) so short contact names do not truncate on 360px', async () => {
        renderWithMode('simple');

        const counterparty = await screen.findByText('Bob Baumeister');
        const rowButton = counterparty.closest('[role="button"]');
        expect(rowButton).toHaveClass('flex-col', 'sm:flex-row');
    });

    it('hides history-redeposit-button for offline-only outgoing transfers when neither local nor recipient syncs exist', async () => {
        vi.mocked(transferService.getHistory).mockResolvedValue([
            {
                id: 'tx-sent-offline',
                direction: 'sent',
                senderId: 'did:key:zMe',
                recipientId: 'did:key:z6MkpTHR',
                timestamp: '2026-11-21T10:00:00.000Z',
                summableAmounts: { Minuto: '15.50' },
                countableItems: {},
                involvedVouchers: ['v-1'],
                bundleId: 'bundle-offline-1234',
                bundleData: [4, 5, 6],
            },
        ]);
        vi.mocked(settingsService.getConfig).mockResolvedValue(mockOfflineConfig);
        const { postService } = await import('../../../services/postService');
        const postSummarySpy = vi.spyOn(postService, 'getPostInboxSummary').mockResolvedValueOnce({
            pendingSignRequests: [],
            pendingWotHandshakes: [],
            pendingTolerancePayments: [],
            messageThreads: [],
            unsupportedMessages: [],
            unacknowledgedPayments: [],
        });

        try {
            renderWithMode('simple');
            fireEvent.click(await screen.findByText('Bob Baumeister'));
            await waitFor(() => {
                expect(screen.getByText('history.txStatus')).toBeInTheDocument();
            });
            expect(screen.queryByTestId('history-redeposit-button')).not.toBeInTheDocument();
        } finally {
            postSummarySpy.mockRestore();
        }
    });
});
