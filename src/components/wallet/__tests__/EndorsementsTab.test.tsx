import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { EndorsementsTab } from '../EndorsementsTab';
import { voucherService } from '../../../services/voucherService';
import type { EndorsementOverview } from '../../../types';

const mockNavigate = vi.fn();

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
        appState: { view: 'wallet' },
    }),
}));

vi.mock('../../../services/voucherService', () => ({
    voucherService: {
        getEndorsementOverview: vi.fn(),
    },
}));

const sampleOverview: EndorsementOverview = {
    ownIncompleteDraftsCount: 1,
    groups: [
        {
            standardUuid: 'minuto-uuid',
            displayStandardName: 'Minuto',
            displayCurrency: 'MIN',
            isTestVoucher: false,
            role: 'guarantor',
            roleCategory: 'liability',
            carriesLiability: true,
            givenActiveTotal: '120',
            givenActiveCount: 1,
            receivedActiveTotal: '80',
            receivedActiveCount: 1,
            givenAllTotal: '120',
            givenAllCount: 1,
            receivedAllTotal: '130',
            receivedAllCount: 2,
            draftCount: 1,
            counterparties: [
                {
                    counterpartyKeyHex: 'alice-hex',
                    counterpartyDid: 'did:key:zAlice',
                    counterpartyName: 'Alice',
                    givenActiveAmount: '120',
                    givenActiveCount: 1,
                    receivedActiveAmount: '80',
                    receivedActiveCount: 1,
                    netActiveBalance: '-40',
                    givenAllAmount: '120',
                    givenAllCount: 1,
                    receivedAllAmount: '130',
                    receivedAllCount: 2,
                    netAllBalance: '10',
                    draftCount: 1,
                    earliestActiveValidUntil: '2027-06-01T00:00:00Z',
                    latestActiveValidUntil: '2027-12-01T00:00:00Z',
                    entries: [
                        {
                            localInstanceId: 'local-g1',
                            voucherId: 'v-g1',
                            direction: 'given',
                            status: 'active',
                            role: 'guarantor',
                            nominalAmount: '120',
                            validUntil: '2027-12-01T00:00:00Z',
                            signatureTime: '2026-01-10T00:00:00Z',
                            statement: 'Trusted neighbor',
                            counterpartyDid: 'did:key:zAlice',
                            counterpartyName: 'Alice',
                            isFullyRedeemed: false,
                        },
                        {
                            localInstanceId: 'local-r1',
                            voucherId: 'v-r1',
                            direction: 'received',
                            status: 'active',
                            role: 'guarantor',
                            nominalAmount: '80',
                            validUntil: '2027-06-01T00:00:00Z',
                            signatureTime: '2026-01-12T00:00:00Z',
                            statement: null,
                            counterpartyDid: 'did:key:zAlice',
                            counterpartyName: 'Alice',
                            isFullyRedeemed: false,
                        },
                        {
                            localInstanceId: 'local-d1',
                            voucherId: 'v-d1',
                            direction: 'received',
                            status: 'draft',
                            role: 'guarantor',
                            nominalAmount: '50',
                            validUntil: '2027-03-01T00:00:00Z',
                            signatureTime: null,
                            statement: null,
                            counterpartyDid: 'did:key:zAlice',
                            counterpartyName: 'Alice',
                            isFullyRedeemed: false,
                        },
                    ],
                },
            ],
            allEntries: [
                {
                    localInstanceId: 'local-d1',
                    voucherId: 'v-d1',
                    direction: 'received',
                    status: 'draft',
                    role: 'guarantor',
                    nominalAmount: '50',
                    validUntil: '2027-03-01T00:00:00Z',
                    signatureTime: null,
                    statement: null,
                    counterpartyDid: 'did:key:zAlice',
                    counterpartyName: 'Alice',
                    isFullyRedeemed: false,
                },
                {
                    localInstanceId: 'local-r1',
                    voucherId: 'v-r1',
                    direction: 'received',
                    status: 'active',
                    role: 'guarantor',
                    nominalAmount: '80',
                    validUntil: '2027-06-01T00:00:00Z',
                    signatureTime: '2026-01-12T00:00:00Z',
                    statement: null,
                    counterpartyDid: 'did:key:zAlice',
                    counterpartyName: 'Alice',
                    isFullyRedeemed: false,
                },
                {
                    localInstanceId: 'local-g1',
                    voucherId: 'v-g1',
                    direction: 'given',
                    status: 'active',
                    role: 'guarantor',
                    nominalAmount: '120',
                    validUntil: '2027-12-01T00:00:00Z',
                    signatureTime: '2026-01-10T00:00:00Z',
                    statement: 'Trusted neighbor',
                    counterpartyDid: 'did:key:zAlice',
                    counterpartyName: 'Alice',
                    isFullyRedeemed: false,
                },
            ],
        },
        {
            standardUuid: 'minuto-uuid',
            displayStandardName: 'Minuto',
            displayCurrency: 'MIN',
            isTestVoucher: false,
            role: 'witness',
            roleCategory: 'verification',
            carriesLiability: false,
            givenActiveTotal: '200',
            givenActiveCount: 1,
            receivedActiveTotal: '0',
            receivedActiveCount: 0,
            givenAllTotal: '200',
            givenAllCount: 1,
            receivedAllTotal: '0',
            receivedAllCount: 0,
            draftCount: 0,
            counterparties: [
                {
                    counterpartyKeyHex: 'bob-hex',
                    counterpartyDid: 'did:key:zBob',
                    counterpartyName: 'Bob',
                    givenActiveAmount: '200',
                    givenActiveCount: 1,
                    receivedActiveAmount: '0',
                    receivedActiveCount: 0,
                    netActiveBalance: '200',
                    givenAllAmount: '200',
                    givenAllCount: 1,
                    receivedAllAmount: '0',
                    receivedAllCount: 0,
                    netAllBalance: '200',
                    draftCount: 0,
                    earliestActiveValidUntil: '2027-09-01T00:00:00Z',
                    latestActiveValidUntil: '2027-09-01T00:00:00Z',
                    entries: [
                        {
                            localInstanceId: 'local-w1',
                            voucherId: 'v-w1',
                            direction: 'given',
                            status: 'active',
                            role: 'witness',
                            nominalAmount: '200',
                            validUntil: '2027-09-01T00:00:00Z',
                            signatureTime: '2026-02-01T00:00:00Z',
                            statement: 'Confirmed ID',
                            counterpartyDid: 'did:key:zBob',
                            counterpartyName: 'Bob',
                            isFullyRedeemed: false,
                        },
                    ],
                },
            ],
            allEntries: [
                {
                    localInstanceId: 'local-w1',
                    voucherId: 'v-w1',
                    direction: 'given',
                    status: 'active',
                    role: 'witness',
                    nominalAmount: '200',
                    validUntil: '2027-09-01T00:00:00Z',
                    signatureTime: '2026-02-01T00:00:00Z',
                    statement: 'Confirmed ID',
                    counterpartyDid: 'did:key:zBob',
                    counterpartyName: 'Bob',
                    isFullyRedeemed: false,
                },
            ],
        },
    ],
};

describe('EndorsementsTab', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it('renders empty state and pending drafts banner when no endorsement groups exist', async () => {
        vi.mocked(voucherService.getEndorsementOverview).mockResolvedValue({
            groups: [],
            ownIncompleteDraftsCount: 2,
        });

        render(<EndorsementsTab />);

        expect(await screen.findByTestId('endorsements-empty-state')).toBeInTheDocument();
        expect(screen.getByTestId('endorsements-drafts-banner')).toHaveTextContent('2');
    });

    it('separates liability and non-liability roles strictly without mixing totals', async () => {
        vi.mocked(voucherService.getEndorsementOverview).mockResolvedValue(sampleOverview);

        render(<EndorsementsTab />);

        const givenCard = await screen.findByTestId('endorsement-summary-given');
        expect(givenCard).toHaveTextContent('120 MIN');
        expect(givenCard).not.toHaveTextContent('320 MIN');

        fireEvent.click(screen.getByTestId('endorsement-role-witness'));
        expect(screen.getByTestId('endorsement-summary-given')).toHaveTextContent(/1 voucher|1 Gutschein/i);
        expect(screen.getByTestId('endorsements-person-list')).toHaveTextContent('Bob');
    });

    it('renders loading and error states via externalState without falling back to empty state', () => {
        const { rerender } = render(
            <EndorsementsTab externalState={{ loading: true, overview: null, error: null }} />,
        );
        expect(screen.getByTestId('endorsements-loading-state')).toBeInTheDocument();
        expect(screen.queryByTestId('endorsements-empty-state')).not.toBeInTheDocument();

        rerender(
            <EndorsementsTab
                externalState={{ loading: false, overview: null, error: 'Wallet locked' }}
            />,
        );
        expect(screen.getByTestId('endorsements-error-banner')).toHaveTextContent('Wallet locked');
        expect(screen.queryByTestId('endorsements-empty-state')).not.toBeInTheDocument();
    });

    it('toggles active-only filter and deduplicates multi-guarantor group totals', async () => {
        const multiGuarantorOverview: EndorsementOverview = {
            ownIncompleteDraftsCount: 0,
            groups: [
                {
                    standardUuid: 'minuto-uuid',
                    displayStandardName: 'Minuto',
                    displayCurrency: 'MIN',
                    isTestVoucher: false,
                    role: 'guarantor',
                    roleCategory: 'liability',
                    carriesLiability: true,
                    givenActiveTotal: '0',
                    givenActiveCount: 0,
                    receivedActiveTotal: '100',
                    receivedActiveCount: 1,
                    givenAllTotal: '0',
                    givenAllCount: 0,
                    receivedAllTotal: '100',
                    receivedAllCount: 1,
                    draftCount: 0,
                    counterparties: [
                        {
                            counterpartyKeyHex: 'g1-hex',
                            counterpartyDid: 'did:key:zG1',
                            counterpartyName: 'Alice',
                            givenActiveAmount: '0',
                            givenActiveCount: 0,
                            receivedActiveAmount: '100',
                            receivedActiveCount: 1,
                            netActiveBalance: '100',
                            givenAllAmount: '0',
                            givenAllCount: 0,
                            receivedAllAmount: '100',
                            receivedAllCount: 1,
                            netAllBalance: '100',
                            draftCount: 0,
                            earliestActiveValidUntil: '2027-06-01T00:00:00Z',
                            latestActiveValidUntil: '2027-06-01T00:00:00Z',
                            entries: [
                                {
                                    localInstanceId: 'local-shared',
                                    voucherId: 'v-shared',
                                    direction: 'received',
                                    status: 'active',
                                    role: 'guarantor',
                                    nominalAmount: '100',
                                    validUntil: '2027-06-01T00:00:00Z',
                                    signatureTime: '2026-01-12T00:00:00Z',
                                    statement: null,
                                    counterpartyDid: 'did:key:zG1',
                                    counterpartyName: 'Alice',
                                    isFullyRedeemed: false,
                                },
                            ],
                        },
                        {
                            counterpartyKeyHex: 'g2-hex',
                            counterpartyDid: 'did:key:zG2',
                            counterpartyName: 'Bob',
                            givenActiveAmount: '0',
                            givenActiveCount: 0,
                            receivedActiveAmount: '100',
                            receivedActiveCount: 1,
                            netActiveBalance: '100',
                            givenAllAmount: '0',
                            givenAllCount: 0,
                            receivedAllAmount: '100',
                            receivedAllCount: 1,
                            netAllBalance: '100',
                            draftCount: 0,
                            earliestActiveValidUntil: '2027-06-01T00:00:00Z',
                            latestActiveValidUntil: '2027-06-01T00:00:00Z',
                            entries: [
                                {
                                    localInstanceId: 'local-shared',
                                    voucherId: 'v-shared',
                                    direction: 'received',
                                    status: 'active',
                                    role: 'guarantor',
                                    nominalAmount: '100',
                                    validUntil: '2027-06-01T00:00:00Z',
                                    signatureTime: '2026-01-13T00:00:00Z',
                                    statement: null,
                                    counterpartyDid: 'did:key:zG2',
                                    counterpartyName: 'Bob',
                                    isFullyRedeemed: false,
                                },
                            ],
                        },
                    ],
                    allEntries: [
                        {
                            localInstanceId: 'local-shared',
                            voucherId: 'v-shared',
                            direction: 'received',
                            status: 'active',
                            role: 'guarantor',
                            nominalAmount: '100',
                            validUntil: '2027-06-01T00:00:00Z',
                            signatureTime: '2026-01-12T00:00:00Z',
                            statement: null,
                            counterpartyDid: 'did:key:zG1',
                            counterpartyName: 'Alice',
                            isFullyRedeemed: false,
                        },
                        {
                            localInstanceId: 'local-shared',
                            voucherId: 'v-shared',
                            direction: 'received',
                            status: 'active',
                            role: 'guarantor',
                            nominalAmount: '100',
                            validUntil: '2027-06-01T00:00:00Z',
                            signatureTime: '2026-01-13T00:00:00Z',
                            statement: null,
                            counterpartyDid: 'did:key:zG2',
                            counterpartyName: 'Bob',
                            isFullyRedeemed: false,
                        },
                    ],
                },
            ],
        };
        vi.mocked(voucherService.getEndorsementOverview).mockResolvedValue(multiGuarantorOverview);

        render(<EndorsementsTab />);

        await screen.findByTestId('endorsement-summary-received');
        expect(screen.getByTestId('endorsement-summary-received')).toHaveTextContent('100 MIN');
        // Single standard & single role hide redundant filter pills
        expect(screen.queryByTestId('endorsement-std-minuto-uuid::real')).not.toBeInTheDocument();
        expect(screen.queryByTestId('endorsement-role-guarantor')).not.toBeInTheDocument();

        // Turning off active-only still deduplicates v-shared to 100 MIN (not 200 MIN)
        fireEvent.click(screen.getByTestId('endorsements-active-toggle'));
        expect(screen.getByTestId('endorsement-summary-received')).toHaveTextContent('100 MIN');

        // Expiry view renders distinct counterparty-scoped buttons without duplicate testid/key collisions
        fireEvent.click(screen.getByTestId('endorsements-view-expiry'));
        expect(screen.getByTestId('open-expiry-endorsement-local-shared-did:key:zG1')).toBeInTheDocument();
        expect(screen.getByTestId('open-expiry-endorsement-local-shared-did:key:zG2')).toBeInTheDocument();
    });

    it('expands counterparty rows, includes drafts when active-only is toggled off, sorts by expiry, and navigates to voucher details', async () => {
        vi.mocked(voucherService.getEndorsementOverview).mockResolvedValue(sampleOverview);

        render(<EndorsementsTab />);

        await screen.findByTestId('endorsement-summary-given');
        expect(screen.getByTestId('endorsement-summary-received')).toHaveTextContent('80 MIN');

        fireEvent.click(screen.getByTestId('counterparty-toggle-alice-hex'));
        expect(screen.getByTestId('open-endorsement-local-g1')).toBeInTheDocument();
        expect(screen.queryByTestId('open-endorsement-local-d1')).not.toBeInTheDocument();

        fireEvent.click(screen.getByTestId('endorsements-active-toggle'));
        expect(screen.getByTestId('endorsement-summary-received')).toHaveTextContent('130 MIN');
        expect(screen.getByTestId('open-endorsement-local-d1')).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('open-endorsement-local-g1'));
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'voucher_details',
            voucherId: 'local-g1',
            previousView: { view: 'wallet' },
        });

        fireEvent.click(screen.getByTestId('endorsements-view-expiry'));
        const expiryList = screen.getByTestId('endorsements-expiry-list');
        const buttons = expiryList.querySelectorAll('button[data-testid^="open-expiry-endorsement-"]');
        expect(buttons[0].getAttribute('data-testid')).toBe('open-expiry-endorsement-local-d1-did:key:zAlice');
        expect(buttons[1].getAttribute('data-testid')).toBe('open-expiry-endorsement-local-r1-did:key:zAlice');
        expect(buttons[2].getAttribute('data-testid')).toBe('open-expiry-endorsement-local-g1-did:key:zAlice');
    });

    it('renders Core all-mode high-precision totals (>8 decimals), handles "-0"/"0.00" balanced netAllBalance, and keeps count-based reciprocity for non-liability roles', async () => {
        const precisionAndZeroOverview: EndorsementOverview = {
            ownIncompleteDraftsCount: 0,
            groups: [
                {
                    standardUuid: 'minuto-uuid',
                    displayStandardName: 'Minuto',
                    displayCurrency: 'MIN',
                    isTestVoucher: false,
                    role: 'guarantor',
                    roleCategory: 'liability',
                    carriesLiability: true,
                    givenActiveTotal: '10',
                    givenActiveCount: 1,
                    receivedActiveTotal: '10',
                    receivedActiveCount: 1,
                    givenAllTotal: '10.123456789',
                    givenAllCount: 2,
                    receivedAllTotal: '120.123456789',
                    receivedAllCount: 2,
                    draftCount: 1,
                    counterparties: [
                        {
                            counterpartyKeyHex: 'cp-prec-hex',
                            counterpartyDid: 'did:key:zPrec',
                            counterpartyName: 'Clara',
                            givenActiveAmount: '10',
                            givenActiveCount: 1,
                            receivedActiveAmount: '10',
                            receivedActiveCount: 1,
                            netActiveBalance: '0.00',
                            givenAllAmount: '10.123456789',
                            givenAllCount: 2,
                            receivedAllAmount: '120.123456789',
                            receivedAllCount: 2,
                            netAllBalance: '110',
                            draftCount: 1,
                            earliestActiveValidUntil: '2027-06-01T00:00:00Z',
                            latestActiveValidUntil: '2027-06-01T00:00:00Z',
                            entries: [
                                {
                                    localInstanceId: 'local-p1',
                                    voucherId: 'v-p1',
                                    direction: 'received',
                                    status: 'active',
                                    role: 'guarantor',
                                    nominalAmount: '10',
                                    validUntil: '2027-06-01T00:00:00Z',
                                    signatureTime: '2026-01-01T00:00:00Z',
                                    statement: null,
                                    counterpartyDid: 'did:key:zPrec',
                                    counterpartyName: 'Clara',
                                    isFullyRedeemed: false,
                                },
                                {
                                    localInstanceId: 'local-p2',
                                    voucherId: 'v-p2',
                                    direction: 'received',
                                    status: 'draft',
                                    role: 'guarantor',
                                    nominalAmount: '110.123456789',
                                    validUntil: '2027-07-01T00:00:00Z',
                                    signatureTime: null,
                                    statement: null,
                                    counterpartyDid: 'did:key:zPrec',
                                    counterpartyName: 'Clara',
                                    isFullyRedeemed: false,
                                },
                            ],
                        },
                        {
                            counterpartyKeyHex: 'cp-negzero-hex',
                            counterpartyDid: 'did:key:zNegZero',
                            counterpartyName: 'Dora',
                            givenActiveAmount: '0',
                            givenActiveCount: 0,
                            receivedActiveAmount: '0',
                            receivedActiveCount: 0,
                            netActiveBalance: '0',
                            givenAllAmount: '5',
                            givenAllCount: 1,
                            receivedAllAmount: '5',
                            receivedAllCount: 1,
                            netAllBalance: '-0',
                            draftCount: 0,
                            earliestActiveValidUntil: null,
                            latestActiveValidUntil: null,
                            entries: [
                                {
                                    localInstanceId: 'local-nz',
                                    voucherId: 'v-nz',
                                    direction: 'given',
                                    status: 'expiredOrSettled',
                                    role: 'guarantor',
                                    nominalAmount: '5',
                                    validUntil: '2025-01-01T00:00:00Z',
                                    signatureTime: '2024-01-01T00:00:00Z',
                                    statement: null,
                                    counterpartyDid: 'did:key:zNegZero',
                                    counterpartyName: 'Dora',
                                    isFullyRedeemed: true,
                                },
                            ],
                        },
                    ],
                    allEntries: [],
                },
                {
                    standardUuid: 'minuto-uuid',
                    displayStandardName: 'Minuto',
                    displayCurrency: 'MIN',
                    isTestVoucher: false,
                    role: 'witness',
                    roleCategory: 'verification',
                    carriesLiability: false,
                    givenActiveTotal: '10',
                    givenActiveCount: 1,
                    receivedActiveTotal: '10',
                    receivedActiveCount: 1,
                    givenAllTotal: '10',
                    givenAllCount: 1,
                    receivedAllTotal: '210',
                    receivedAllCount: 2,
                    draftCount: 1,
                    counterparties: [
                        {
                            counterpartyKeyHex: 'cp-wit-hex',
                            counterpartyDid: 'did:key:zWit',
                            counterpartyName: 'Emil',
                            givenActiveAmount: '10',
                            givenActiveCount: 1,
                            receivedActiveAmount: '10',
                            receivedActiveCount: 1,
                            netActiveBalance: '0',
                            givenAllAmount: '10',
                            givenAllCount: 1,
                            receivedAllAmount: '210',
                            receivedAllCount: 2,
                            netAllBalance: '200',
                            draftCount: 1,
                            earliestActiveValidUntil: null,
                            latestActiveValidUntil: null,
                            entries: [
                                {
                                    localInstanceId: 'local-w-act',
                                    voucherId: 'v-w-act',
                                    direction: 'given',
                                    status: 'active',
                                    role: 'witness',
                                    nominalAmount: '10',
                                    validUntil: '2027-06-01T00:00:00Z',
                                    signatureTime: '2026-01-01T00:00:00Z',
                                    statement: null,
                                    counterpartyDid: 'did:key:zWit',
                                    counterpartyName: 'Emil',
                                    isFullyRedeemed: false,
                                },
                                {
                                    localInstanceId: 'local-w-exp',
                                    voucherId: 'v-w-exp',
                                    direction: 'received',
                                    status: 'expiredOrSettled',
                                    role: 'witness',
                                    nominalAmount: '200',
                                    validUntil: '2025-01-01T00:00:00Z',
                                    signatureTime: '2024-01-01T00:00:00Z',
                                    statement: null,
                                    counterpartyDid: 'did:key:zWit',
                                    counterpartyName: 'Emil',
                                    isFullyRedeemed: true,
                                },
                            ],
                        },
                    ],
                    allEntries: [],
                },
            ],
        };
        vi.mocked(voucherService.getEndorsementOverview).mockResolvedValue(precisionAndZeroOverview);

        render(<EndorsementsTab />);

        // Active mode: 0.00 netActiveBalance renders balanced badge
        await screen.findByTestId('endorsement-summary-given');
        expect(screen.getByTestId('endorsements-person-list')).toHaveTextContent(/Balanced|Ausgeglichen/i);

        // Toggle active-only off: exact 9-decimal totals from Core + "-0" balanced badge for Dora
        fireEvent.click(screen.getByTestId('endorsements-active-toggle'));
        expect(screen.getByTestId('endorsement-summary-given')).toHaveTextContent('10.123456789 MIN');
        expect(screen.getByTestId('endorsement-summary-received')).toHaveTextContent('120.123456789 MIN');
        expect(screen.getByTestId('endorsements-person-list')).toHaveTextContent(/Balanced|Ausgeglichen/i);
        expect(screen.getByTestId('endorsements-person-list')).toHaveTextContent('110 MIN');

        // Non-liability role (witness): reciprocity badge uses voucher count (1), NOT currency (200 MIN)
        fireEvent.click(screen.getByTestId('endorsement-role-witness'));
        expect(screen.getByTestId('endorsements-person-list')).toHaveTextContent(/1 voucher|1 Gutschein/i);
        expect(screen.getByTestId('endorsements-person-list')).not.toHaveTextContent(/200 MIN more|200 MIN mehr/i);
    });

    it('retains quarantined guarantee entries with quarantine pill and conservative liability total', async () => {
        const quarantinedOverview: EndorsementOverview = {
            ownIncompleteDraftsCount: 0,
            groups: [
                {
                    standardUuid: 'minuto-uuid',
                    displayStandardName: 'Minuto',
                    displayCurrency: 'MIN',
                    isTestVoucher: false,
                    role: 'guarantor',
                    roleCategory: 'liability',
                    carriesLiability: true,
                    givenActiveTotal: '100',
                    givenActiveCount: 1,
                    receivedActiveTotal: '0',
                    receivedActiveCount: 0,
                    givenAllTotal: '100',
                    givenAllCount: 1,
                    receivedAllTotal: '0',
                    receivedAllCount: 0,
                    draftCount: 0,
                    counterparties: [
                        {
                            counterpartyKeyHex: 'cp-quar-hex',
                            counterpartyDid: 'did:key:zQuarCreator',
                            counterpartyName: 'Malory',
                            givenActiveAmount: '100',
                            givenActiveCount: 1,
                            receivedActiveAmount: '0',
                            receivedActiveCount: 0,
                            netActiveBalance: '-100',
                            givenAllAmount: '100',
                            givenAllCount: 1,
                            receivedAllAmount: '0',
                            receivedAllCount: 0,
                            netAllBalance: '-100',
                            draftCount: 0,
                            earliestActiveValidUntil: '2027-06-01T00:00:00Z',
                            latestActiveValidUntil: '2027-06-01T00:00:00Z',
                            entries: [
                                {
                                    localInstanceId: 'local-quar-1',
                                    voucherId: 'v-quar-1',
                                    direction: 'given',
                                    status: 'active',
                                    role: 'guarantor',
                                    nominalAmount: '100',
                                    validUntil: '2027-06-01T00:00:00Z',
                                    signatureTime: '2026-01-01T00:00:00Z',
                                    statement: null,
                                    counterpartyDid: 'did:key:zQuarCreator',
                                    counterpartyName: 'Malory',
                                    isFullyRedeemed: false,
                                    isQuarantined: true,
                                },
                            ],
                        },
                    ],
                    allEntries: [],
                },
            ],
        };
        vi.mocked(voucherService.getEndorsementOverview).mockResolvedValue(quarantinedOverview);

        render(<EndorsementsTab />);

        await screen.findByTestId('endorsement-summary-given');
        expect(screen.getByTestId('endorsement-summary-given')).toHaveTextContent('100 MIN');
        fireEvent.click(screen.getByText('Malory'));
        expect(screen.getByTestId('endorsements-person-list')).toHaveTextContent(/Quarantined|In Quarantäne/i);
    });
});
