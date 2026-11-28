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
                    netActiveBalance: '40',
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
            givenActiveCount: 2,
            receivedActiveTotal: '0',
            receivedActiveCount: 0,
            draftCount: 0,
            counterparties: [
                {
                    counterpartyKeyHex: 'bob-hex',
                    counterpartyDid: 'did:key:zBob',
                    counterpartyName: 'Bob',
                    givenActiveAmount: '200',
                    givenActiveCount: 2,
                    receivedActiveAmount: '0',
                    receivedActiveCount: 0,
                    netActiveBalance: '200',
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
        expect(screen.getByTestId('endorsement-summary-given')).toHaveTextContent(/2 voucher|2 Gutschein/i);
        expect(screen.getByTestId('endorsements-person-list')).toHaveTextContent('Bob');
    });

    it('toggles active-only filter, expands counterparty rows, switches to expiry view, and navigates to voucher details', async () => {
        vi.mocked(voucherService.getEndorsementOverview).mockResolvedValue(sampleOverview);

        render(<EndorsementsTab />);

        await screen.findByTestId('endorsement-summary-given');
        // Active-only is default true (120 given, 80 received)
        expect(screen.getByTestId('endorsement-summary-received')).toHaveTextContent('80 MIN');

        // Expand Alice and verify draft is hidden while active-only is enabled
        fireEvent.click(screen.getByTestId('counterparty-toggle-alice-hex'));
        expect(screen.getByTestId('open-endorsement-local-g1')).toBeInTheDocument();
        expect(screen.queryByTestId('open-endorsement-local-d1')).not.toBeInTheDocument();

        // Turn off active-only toggle -> Draft entry appears and total updates to 130 MIN
        fireEvent.click(screen.getByTestId('endorsements-active-toggle'));
        expect(screen.getByTestId('endorsement-summary-received')).toHaveTextContent('130 MIN');
        expect(screen.getByTestId('open-endorsement-local-d1')).toBeInTheDocument();

        // Click open details -> navigates to voucher_details
        fireEvent.click(screen.getByTestId('open-endorsement-local-g1'));
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'voucher_details',
            voucherId: 'local-g1',
            previousView: { view: 'wallet' },
        });

        // Switch to By expiry view -> entries sorted by validUntil ascending (d1 2027-03 before r1 2027-06 before g1 2027-12)
        fireEvent.click(screen.getByTestId('endorsements-view-expiry'));
        const expiryList = screen.getByTestId('endorsements-expiry-list');
        const buttons = expiryList.querySelectorAll('button[data-testid^="open-expiry-endorsement-"]');
        expect(buttons[0].getAttribute('data-testid')).toBe('open-expiry-endorsement-local-d1');
        expect(buttons[1].getAttribute('data-testid')).toBe('open-expiry-endorsement-local-r1');
        expect(buttons[2].getAttribute('data-testid')).toBe('open-expiry-endorsement-local-g1');
    });
});
