import { render, screen, waitFor, fireEvent, within, act } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { VoucherDetailsView } from '../VoucherDetailsView';
import { UiModeProvider } from '../../../context/UiModeContext';
import { voucherService } from '../../../services/voucherService';
import { settingsService } from '../../../services/settingsService';
import { profileService } from '../../../services/profileService';
import { standardsService } from '../../../services/standardsService';
import { contactService } from '../../../services/contactService';
import { marketService } from '../../../services/marketService';
import { APP_EVENTS, emitAppEvent } from '../../../utils/appEvents';
import type { VoucherDetails, VoucherL2StatusDto } from '../../../types';

const { mockNavigate, mockGoBack } = vi.hoisted(() => ({
    mockNavigate: vi.fn(),
    mockGoBack: vi.fn(),
}));

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
        goBack: mockGoBack,
        appState: { view: 'voucher_details', voucherId: 'local-v1' },
    }),
}));

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        protectAction: async (fn: (pwd: string | null) => unknown) => fn('pw'),
    }),
    useOptionalSession: () => null,
}));

vi.mock('../../../utils/log', () => ({
    logger: {
        debug: vi.fn(),
        info: vi.fn(),
        warn: vi.fn(),
        error: vi.fn(),
    },
}));

vi.mock('../../../services/voucherService', () => ({
    voucherService: {
        getDetails: vi.fn(),
        checkReputation: vi.fn(),
        getProofId: vi.fn(),
        createGuarantorClaimBundle: vi.fn(),
        confirmRestoredVoucherUnspent: vi.fn(),
    },
}));

vi.mock('../../../services/settingsService', () => ({
    settingsService: {
        getConfig: vi.fn(),
        checkVoucherL2Status: vi.fn(),
    },
}));

vi.mock('../../../services/profileService', () => ({
    profileService: {
        getProfile: vi.fn(),
        getUserId: vi.fn(),
    },
}));

vi.mock('../../../services/standardsService', () => ({
    standardsService: {
        getStandards: vi.fn(),
        parseStandard: vi.fn(),
    },
}));

vi.mock('../../../services/contactService', () => ({
    contactService: {
        getContacts: vi.fn(),
    },
}));

vi.mock('../../../services/marketService', () => ({
    marketService: {
        getMarketView: vi.fn(),
        previewContactTrustChange: vi.fn().mockResolvedValue({
            targetDid: 'did:key:zAliceIssuer',
            willBecomeForwarder: false,
            impactedContactsCount: 0,
            warnings: [],
        }),
    },
}));

const mockAnchoredDetails: VoucherDetails = {
    localInstanceId: 'local-v1',
    status: 'active',
    currentAmount: '50',
    displayCurrency: 'Taler',
    displayStandardName: 'FreeTaler',
    isTestVoucher: false,
    voucher: {
        voucherStandard: {
            name: 'FreeTaler',
            uuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            standardDefinitionHash: 'std-hash',
        },
        voucherId: 'v-12345678-abcd',
        voucherNonce: 'nonce-1',
        creationDate: '2026-01-01T00:00:00Z',
        validUntil: '2028-01-01T00:00:00Z',
        nonRedeemableTestVoucher: false,
        nominalValue: {
            amount: '50',
            unit: 'Taler',
            abbreviation: 'Taler',
        },
        creator: {
            id: 'did:key:zIssuer',
            firstName: 'Alice',
            lastName: 'Issuer',
        },
        signatures: [],
        transactions: [],
        layer2Anchor: 'aa'.repeat(32),
    },
};

describe('VoucherDetailsView L2 unreachable holder guidance (S04-Q2)', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(voucherService.getDetails).mockResolvedValue(mockAnchoredDetails);
        vi.mocked(voucherService.checkReputation).mockResolvedValue('clean');
        vi.mocked(voucherService.getProofId).mockResolvedValue(null);
        vi.mocked(settingsService.getConfig).mockRejectedValue(new Error('not needed'));
        vi.mocked(profileService.getProfile).mockRejectedValue(new Error('not needed'));
        vi.mocked(profileService.getUserId).mockResolvedValue('did:key:zHolder');
        vi.mocked(standardsService.getStandards).mockResolvedValue([]);
        vi.mocked(contactService.getContacts).mockResolvedValue([]);
        vi.mocked(marketService.getMarketView).mockResolvedValue({
            board: [],
            people: [],
            now: 1000,
        });
    });

    it('renders actionable 3-step guidance, recheck button, and issuer return CTA on offline L2 status', async () => {
        const offlineStatus: VoucherL2StatusDto = {
            status: 'offline',
            archived: false,
        };
        vi.mocked(settingsService.checkVoucherL2Status).mockResolvedValue(offlineStatus);

        render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const headerCheckBtn = await screen.findByRole('button', { name: /Check online status/i });
        fireEvent.click(headerCheckBtn);

        const banner = await screen.findByTestId('voucher-l2-unreachable-banner');
        expect(banner).toBeInTheDocument();
        expect(within(banner).getAllByRole('listitem')).toHaveLength(3);

        fireEvent.click(screen.getByTestId('voucher-l2-recheck-btn'));
        await waitFor(() => {
            expect(settingsService.checkVoucherL2Status).toHaveBeenCalledTimes(2);
        });

        fireEvent.click(screen.getByTestId('voucher-l2-return-issuer-btn'));
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'send_vouchers',
            initialRecipientId: 'did:key:zIssuer',
            initialVoucherId: 'local-v1',
            initialNote: expect.stringContaining('v-123456'),
        });
    });

    it.each(['inconclusive', 'no_servers'] as const)(
        'also renders holder guidance banner for %s L2 status',
        async (status) => {
            vi.mocked(settingsService.checkVoucherL2Status).mockResolvedValue({
                status,
                archived: false,
            });

            render(
                <UiModeProvider initialMode="expert">
                    <VoucherDetailsView />
                </UiModeProvider>,
            );

            const headerCheckBtn = await screen.findByRole('button', {
                name: /Check online status/i,
            });
            fireEvent.click(headerCheckBtn);

            expect(await screen.findByTestId('voucher-l2-unreachable-banner')).toBeInTheDocument();
        },
    );

    it.each(['unspent', 'offline_only'] as const)(
        'does not render unreachable guidance banner for %s L2 status',
        async (status) => {
            vi.mocked(settingsService.checkVoucherL2Status).mockResolvedValue({
                status,
                archived: false,
            });

            render(
                <UiModeProvider initialMode="expert">
                    <VoucherDetailsView />
                </UiModeProvider>,
            );

            const headerCheckBtn = await screen.findByRole('button', { name: /Check online status/i });
            fireEvent.click(headerCheckBtn);

            await waitFor(() => {
                expect(settingsService.checkVoucherL2Status).toHaveBeenCalledTimes(1);
            });
            expect(screen.queryByTestId('voucher-l2-unreachable-banner')).not.toBeInTheDocument();
        },
    );

    it('does not render unreachable guidance banner when voucher has no layer2Anchor', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            voucher: {
                ...mockAnchoredDetails.voucher,
                layer2Anchor: undefined,
            },
        });
        vi.mocked(settingsService.checkVoucherL2Status).mockResolvedValue({
            status: 'offline',
            archived: false,
        });

        render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const headerCheckBtn = await screen.findByRole('button', { name: /Check online status/i });
        fireEvent.click(headerCheckBtn);

        await waitFor(() => {
            expect(settingsService.checkVoucherL2Status).toHaveBeenCalledTimes(1);
        });
        expect(screen.queryByTestId('voucher-l2-unreachable-banner')).not.toBeInTheDocument();
    });

    it('hides issuer redemption and return CTAs for own vouchers', async () => {
        vi.mocked(profileService.getUserId).mockResolvedValue('did:key:zIssuer');
        vi.mocked(settingsService.checkVoucherL2Status).mockResolvedValue({
            status: 'offline',
            archived: false,
        });

        render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const headerCheckBtn = await screen.findByRole('button', { name: /Check online status/i });
        fireEvent.click(headerCheckBtn);

        expect(await screen.findByTestId('voucher-l2-unreachable-banner')).toBeInTheDocument();
        expect(screen.queryByTestId('voucher-l2-return-issuer-btn')).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: /Redeem at Issuer/i })).not.toBeInTheDocument();
    });

    it('shows claim-at-guarantor button only when a non-self guarantor signature exists and opens claim panel', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            voucher: {
                ...mockAnchoredDetails.voucher,
                signatures: [
                    {
                        signatureId: 'sig-self',
                        voucherId: 'v-12345678-abcd',
                        signerId: 'did:key:zHolder',
                        role: 'guarantor',
                        signature: 'self-sig',
                        signatureTime: '2026-01-01T00:00:00Z',
                        details: { id: 'did:key:zHolder', firstName: 'Self', lastName: 'Holder' },
                    },
                ],
            },
        });

        const firstRender = render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        await screen.findByRole('button', { name: /Check online status/i });
        expect(screen.queryByTestId('claim-at-guarantor-btn')).not.toBeInTheDocument();
        firstRender.unmount();

        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            voucher: {
                ...mockAnchoredDetails.voucher,
                signatures: [
                    {
                        signatureId: 'sig-guarantor',
                        voucherId: 'v-12345678-abcd',
                        signerId: 'did:key:zGuarantor',
                        role: 'guarantor',
                        signature: 'guarantor-sig',
                        signatureTime: '2026-01-01T00:00:00Z',
                        details: { id: 'did:key:zGuarantor', firstName: 'Greta', lastName: 'Guarantor' },
                    },
                ],
            },
        });

        render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const claimBtn = await screen.findByTestId('claim-at-guarantor-btn');
        fireEvent.click(claimBtn);

        expect(await screen.findByText('Claim Guarantee at Guarantor')).toBeInTheDocument();
        expect(screen.getByRole('option', { name: 'Greta Guarantor' })).toBeInTheDocument();
    });

    it('shows reducedGuarantorProtection badge from L2 status and hides it when false', async () => {
        vi.mocked(settingsService.checkVoucherL2Status).mockResolvedValue({
            status: 'unspent',
            archived: false,
            reducedGuarantorProtection: true,
        });

        render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const headerCheckBtn = await screen.findByRole('button', { name: /Check online status/i });
        expect(screen.queryByTestId('reduced-guarantor-protection-badge')).not.toBeInTheDocument();

        fireEvent.click(headerCheckBtn);

        const badges = await screen.findAllByTestId('reduced-guarantor-protection-badge');
        expect(badges.length).toBeGreaterThanOrEqual(1);
        expect(badges[0]).toHaveTextContent('Reduced Guarantor Protection');
    });

    it('renders translated error state when voucher details fail to load', async () => {
        vi.mocked(voucherService.getDetails).mockRejectedValue({
            code: 'error.auth.sessionTimeout',
            message: 'raw session timeout',
        });

        render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        expect(
            await screen.findByText(
                'Failed to fetch voucher details: Session timed out. Please provide your password.',
            ),
        ).toBeInTheDocument();
        expect(screen.queryByText(/raw session timeout/)).not.toBeInTheDocument();
    });

    it('redacts did:key entries in trust bestPathNames in Simple mode and reveals them in Expert mode', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            trust: {
                score: 0.6,
                trustPercent: 60,
                shortestHops: 2,
                primaryBridgeName: 'Maria Brücke',
                bestPathNames: ['Maria Brücke', 'did:key:z6MkuHiddenBridge99999999999'],
                additionalPathsCount: 0,
                viaGuarantor: false,
                isOwnVoucher: false,
                blockedByOffender: false,
            },
        });

        const simpleRender = render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        expect(await screen.findByText(/Maria Brücke → Unknown person → Alice Issuer/)).toBeInTheDocument();
        expect(screen.queryByText(/did:key:z6MkuHiddenBridge/)).not.toBeInTheDocument();
        simpleRender.unmount();

        render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        expect(
            await screen.findByText(/Maria Brücke → did:key:z6MkuHiddenBridge99999999999 → Alice Issuer/),
        ).toBeInTheDocument();
    });

    it('keeps redeem-at-issuer visible on expired vouchers, hides guarantor claim, shows courtesy banner and creator marketplace link', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'expired',
            currentAmount: '0',
            isExpired: true,
            expiredDays: 12,
            pastL2Retention: true,
            canCourtesyRedeem: true,
            voucher: {
                ...mockAnchoredDetails.voucher,
                validUntil: '2025-01-01T00:00:00Z',
                signatures: [
                    {
                        voucherId: 'v-12345678-abcd',
                        signatureId: 'sig-g1',
                        signerId: 'did:key:zGuarantor1',
                        signature: 'sig-val',
                        signatureTime: '2025-01-01T00:00:00Z',
                        role: 'guarantor',
                    },
                ],
            },
        });
        vi.mocked(marketService.getMarketView).mockResolvedValue({
            people: [
                {
                    did: 'did:key:zIssuer',
                    profile: { id: 'did:key:zIssuer', firstName: 'Alice', lastName: 'Issuer' },
                    skills: [],
                    activeAds: [{ id: 'ad-1', kind: 'offer', title: 'Bread', publishedAt: 1000, expiresAt: 9999999999, allowInquiries: true }],
                    adsPending: 0,
                    sources: [],
                    asOf: 1000,
                    standards: [],
                    canForward: false,
                    allowInquiries: true,
                    trust: 'trusted',
                    isInAddressBook: true,
                    cardSyncs: [],
                },
            ],
            board: [],
            now: 1000,
        });

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const banner = await screen.findByTestId('voucher-expired-courtesy-banner');
        expect(banner).toHaveTextContent(/12/);
        expect(banner).toHaveTextContent(/Online-Prüffenster|online verification window/i);

        expect(screen.getByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i })).toBeInTheDocument();
        expect(screen.queryByTestId('claim-at-guarantor-btn')).not.toBeInTheDocument();

        const marketLink = await screen.findByTestId('voucher-creator-market-link');
        fireEvent.click(marketLink);
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'marketplace',
            selectedDid: 'did:key:zIssuer',
        });
    });

    it('renders requiredSignatures progress row when present and omits it when absent', async () => {
        const incompleteDetails: VoucherDetails = {
            ...mockAnchoredDetails,
            status: 'incomplete',
            voucher: {
                ...mockAnchoredDetails.voucher,
                requiredSignatures: { guarantor: 5 },
                signatures: [
                    {
                        voucherId: mockAnchoredDetails.voucher.voucherId,
                        signatureId: 'sig-1',
                        signerId: 'did:key:g1',
                        signature: 's1',
                        signatureTime: '2026-01-01T00:01:00Z',
                        role: 'guarantor',
                    },
                    {
                        voucherId: mockAnchoredDetails.voucher.voucherId,
                        signatureId: 'sig-2',
                        signerId: 'did:key:g2',
                        signature: 's2',
                        signatureTime: '2026-01-01T00:02:00Z',
                        role: 'guarantor',
                    },
                ],
            },
        };
        vi.mocked(voucherService.getDetails).mockResolvedValue(incompleteDetails);

        const { unmount } = render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const reqRow = await screen.findByTestId('voucher-details-required-signatures');
        expect(reqRow).toHaveTextContent(/2\s*(of|von)\s*5/i);
        unmount();

        // Baseline: voucher without requiredSignatures does not render the InfoRow
        vi.mocked(voucherService.getDetails).mockResolvedValue(mockAnchoredDetails);
        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const matches = await screen.findAllByText(/FreeTaler/);
        expect(matches.length).toBeGreaterThan(0);
        expect(screen.queryByTestId('voucher-details-required-signatures')).not.toBeInTheDocument();
    });

    it('hides redeem CTA and courtesy banner on expired endorsed record while keeping courtesy banner on active holder expired voucher', async () => {
        const endorsedExpired: VoucherDetails = {
            ...mockAnchoredDetails,
            status: 'endorsed',
            isExpired: true,
        };
        vi.mocked(voucherService.getDetails).mockResolvedValue(endorsedExpired);

        const { unmount } = render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        expect(await screen.findByTestId('voucher-endorsed-record-banner')).toBeInTheDocument();
        expect(screen.queryByTestId('voucher-expired-courtesy-banner')).not.toBeInTheDocument();
        expect(
            screen.queryByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i }),
        ).not.toBeInTheDocument();
        unmount();

        // Positive baseline: non-endorsed expired holder voucher still shows courtesy banner and redeem CTA
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'expired',
            isExpired: true,
            canCourtesyRedeem: true,
        });
        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        expect(await screen.findByTestId('voucher-expired-courtesy-banner')).toBeInTheDocument();
        expect(
            screen.getByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i }),
        ).toBeInTheDocument();
    });

    it('treats own bare root creator.id as own voucher across actions and market banner', async () => {
        vi.mocked(profileService.getUserId).mockResolvedValue('did:key:zSelfRoot');
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'expired',
            isExpired: true,
            expiredDays: 5,
            voucher: {
                ...mockAnchoredDetails.voucher,
                validUntil: '2025-01-01T00:00:00Z',
                creator: {
                    id: 'did:key:zSelfRoot',
                    firstName: 'Self',
                    lastName: 'Creator',
                },
                signatures: [
                    {
                        voucherId: 'v-12345678-abcd',
                        signatureId: 'sig-g1',
                        signerId: 'did:key:zGuarantor1',
                        signature: 'sig-val',
                        signatureTime: '2025-01-01T00:00:00Z',
                        role: 'guarantor',
                    },
                ],
            },
        });
        vi.mocked(marketService.getMarketView).mockResolvedValue({
            people: [
                {
                    did: 'did:key:zSelfRoot',
                    profile: { id: 'did:key:zSelfRoot', firstName: 'Self', lastName: 'Creator' },
                    skills: [],
                    activeAds: [
                        {
                            id: 'ad-self',
                            kind: 'offer',
                            title: 'Own ad',
                            publishedAt: 1000,
                            expiresAt: 9999999999,
                            allowInquiries: true,
                        },
                    ],
                    adsPending: 0,
                    sources: [],
                    asOf: 1000,
                    standards: [],
                    canForward: false,
                    allowInquiries: true,
                    trust: 'trusted',
                    isInAddressBook: false,
                    cardSyncs: [],
                },
            ],
            board: [],
            now: 1000,
        });

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        expect(await screen.findByText(/Self Creator/)).toBeInTheDocument();
        await waitFor(() => {
            expect(marketService.getMarketView).not.toHaveBeenCalled();
        });
        expect(screen.queryByTestId('voucher-creator-market-banner')).not.toBeInTheDocument();
        expect(screen.queryByTestId('voucher-expired-courtesy-banner')).not.toBeInTheDocument();
        expect(screen.queryByTestId('creator-manage-contact-btn')).not.toBeInTheDocument();
        expect(
            screen.queryByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i }),
        ).not.toBeInTheDocument();
        expect(screen.queryByTestId('claim-at-guarantor-btn')).not.toBeInTheDocument();
    });

    it('excludes own guarantor signature when checking claim eligibility', async () => {
        vi.mocked(profileService.getUserId).mockResolvedValue('did:key:zSelfGuarantor');
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'active',
            isExpired: false,
            voucher: {
                ...mockAnchoredDetails.voucher,
                signatures: [
                    {
                        voucherId: 'v-12345678-abcd',
                        signatureId: 'sig-self',
                        signerId: 'did:key:zSelfGuarantor',
                        signature: 'sig-self-val',
                        signatureTime: '2026-01-01T00:00:00Z',
                        role: 'guarantor',
                    },
                ],
            },
        });

        const { unmount } = render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        expect(await screen.findByText(/Alice Issuer/)).toBeInTheDocument();
        expect(screen.queryByTestId('claim-at-guarantor-btn')).not.toBeInTheDocument();
        unmount();

        // Positive control: adding a distinct guarantor enables claim while excluding self
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'active',
            isExpired: false,
            voucher: {
                ...mockAnchoredDetails.voucher,
                signatures: [
                    {
                        voucherId: 'v-12345678-abcd',
                        signatureId: 'sig-self',
                        signerId: 'did:key:zSelfGuarantor',
                        signature: 'sig-self-val',
                        signatureTime: '2026-01-01T00:00:00Z',
                        role: 'guarantor',
                        details: { id: 'did:key:zSelfGuarantor', firstName: 'Self', lastName: 'Signer' },
                    },
                    {
                        voucherId: 'v-12345678-abcd',
                        signatureId: 'sig-other',
                        signerId: 'did:key:zOtherGuarantor',
                        signature: 'sig-other-val',
                        signatureTime: '2026-01-01T00:01:00Z',
                        role: 'guarantor',
                        details: { id: 'did:key:zOtherGuarantor', firstName: 'Other', lastName: 'Guarantor' },
                    },
                ],
            },
        });

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const claimBtn = await screen.findByTestId('claim-at-guarantor-btn');
        fireEvent.click(claimBtn);
        expect(screen.getByRole('option', { name: 'Other Guarantor' })).toBeInTheDocument();
        expect(screen.queryByRole('option', { name: /Self Signer/i })).not.toBeInTheDocument();
    });

    it('preserves entered partial claimAmount in GuarantorClaimPanel across VoucherDetailsView re-renders', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'active',
            isExpired: false,
            voucher: {
                ...mockAnchoredDetails.voucher,
                signatures: [
                    {
                        voucherId: 'v-12345678-abcd',
                        signatureId: 'sig-other',
                        signerId: 'did:key:zOtherGuarantor',
                        signature: 'sig-other-val',
                        signatureTime: '2026-01-01T00:01:00Z',
                        role: 'guarantor',
                        details: { id: 'did:key:zOtherGuarantor', firstName: 'Other', lastName: 'Guarantor' },
                    },
                ],
            },
        });

        render(
            <UiModeProvider initialMode="expert">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const claimBtn = await screen.findByTestId('claim-at-guarantor-btn');
        fireEvent.click(claimBtn);

        const amountInput = (await screen.findByTestId('guarantor-claim-amount-input')) as HTMLInputElement;
        fireEvent.change(amountInput, { target: { value: '12.5' } });
        expect(amountInput.value).toBe('12.5');

        const headerCheckBtn = screen.getByRole('button', { name: /Check online status/i });
        fireEvent.click(headerCheckBtn);
        await waitFor(() => {
            expect(settingsService.checkVoucherL2Status).toHaveBeenCalled();
        });
        expect((screen.getByTestId('guarantor-claim-amount-input') as HTMLInputElement).value).toBe('12.5');
    });

    it('pre-fills creator profile in ContactDialog when creator signature has no details', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            voucher: {
                ...mockAnchoredDetails.voucher,
                signatures: [],
            },
        });

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const addCreatorBtn = await screen.findByTestId('creator-manage-contact-btn');
        fireEvent.click(addCreatorBtn);

        const firstNameInput = await screen.findByDisplayValue('Alice');
        expect(firstNameInput).toBeInTheDocument();
        expect(screen.getByDisplayValue('Issuer')).toBeInTheDocument();
    });

    it('claims at guarantor via post without forcing file download and uses role fallback without raw signerId slice', async () => {
        const { save } = await import('@tauri-apps/plugin-dialog');
        vi.mocked(voucherService.createGuarantorClaimBundle).mockResolvedValue({
            bundleId: 'claim-1',
            guarantorId: 'did:key:z6MkNamelessGuarantor123456',
            claimedAmount: '100',
            bundleData: [1, 2, 3],
            postDeposit: {
                depositedTo: 1,
                recipientDepositedTo: 1,
                msgId: 'msg-claim-1',
                errors: [],
            },
        });

        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'active',
            isExpired: false,
            voucher: {
                ...mockAnchoredDetails.voucher,
                signatures: [
                    {
                        voucherId: 'v-12345678-abcd',
                        signatureId: 'sig-nameless',
                        signerId: 'did:key:z6MkNamelessGuarantor123456',
                        signature: 'sig-val',
                        signatureTime: '2026-01-01T00:01:00Z',
                        role: 'guarantor',
                    },
                ],
            },
        });

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        fireEvent.click(await screen.findByTestId('claim-at-guarantor-btn'));
        expect(screen.getByRole('option', { name: 'Guarantor #1' })).toBeInTheDocument();
        expect(screen.queryByText(/did:key:z6MkNameless/)).not.toBeInTheDocument();

        fireEvent.click(screen.getByRole('button', { name: /Create Claim Package/i }));
        const confirmDialog = await screen.findByRole('dialog');
        fireEvent.click(within(confirmDialog).getByRole('button', { name: /Create Claim Package/i }));

        await waitFor(() => {
            expect(voucherService.createGuarantorClaimBundle).toHaveBeenCalledTimes(1);
        });
        expect(save).not.toHaveBeenCalled();
        expect(
            await screen.findByText(/Guarantor claim sent successfully to 1 recipient inbox/i),
        ).toBeInTheDocument();
    });

    it('renders quarantined View Proof button with readable high-contrast rose-600 background', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'quarantined',
        });
        vi.mocked(voucherService.getProofId).mockResolvedValue('proof-conflict-1');

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const viewProofBtn = await screen.findByTestId('view-conflict-proof-btn');
        expect(viewProofBtn.className).toContain('bg-rose-600');
        expect(viewProofBtn.className).toContain('text-white');
        expect(viewProofBtn.className).not.toContain('bg-white/20');
    });

    it('omits redundant equal nominal denominator but keeps it for partial amounts', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValueOnce({
            ...mockAnchoredDetails,
            status: 'active',
            currentAmount: '15.00',
            voucher: {
                ...mockAnchoredDetails.voucher,
                nominalValue: { amount: '15', unit: 'Taler', abbreviation: 'Taler' },
            },
        });

        const firstRender = render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        await waitFor(() => {
            expect(screen.getByText(/^Active$/i)).toBeInTheDocument();
        });
        expect(screen.queryByText('/ 15')).not.toBeInTheDocument();
        firstRender.unmount();

        vi.mocked(voucherService.getDetails).mockResolvedValueOnce({
            ...mockAnchoredDetails,
            status: 'active',
            currentAmount: '5.00',
            voucher: {
                ...mockAnchoredDetails.voucher,
                nominalValue: { amount: '15', unit: 'Taler', abbreviation: 'Taler' },
            },
        });

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        await waitFor(() => {
            expect(screen.getByText(/\/ 15([.,]00)?/)).toBeInTheDocument();
        });
    });

    it('refreshes voucher status live when POST_INBOX_UPDATED and CONFLICTS_UPDATED fire', async () => {
        vi.mocked(voucherService.getDetails)
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'incomplete',
            })
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'active',
            })
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'quarantined',
            });

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        await waitFor(() => {
            expect(screen.getByText(/Incomplete/i)).toBeInTheDocument();
        });

        act(() => {
            emitAppEvent(APP_EVENTS.POST_INBOX_UPDATED);
        });

        await waitFor(() => {
            expect(voucherService.getDetails).toHaveBeenCalledTimes(2);
            expect(screen.getByText(/^Active$/i)).toBeInTheDocument();
        });

        act(() => {
            emitAppEvent(APP_EVENTS.CONFLICTS_UPDATED);
        });

        await waitFor(() => {
            expect(voucherService.getDetails).toHaveBeenCalledTimes(3);
            expect(screen.getByTestId('view-conflict-proof-btn')).toBeInTheDocument();
        });
    });

    it('renders pending reconciliation banner, hides redeem CTA even when expired, and invokes confirmRestoredVoucherUnspent', async () => {
        vi.mocked(voucherService.getDetails)
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'pending_reconciliation',
                isExpired: true,
            })
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'active',
                isExpired: true,
                canCourtesyRedeem: true,
            });
        vi.mocked(voucherService.confirmRestoredVoucherUnspent).mockResolvedValueOnce('active');

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        const banner = await screen.findByTestId('voucher-pending-reconciliation-banner');
        expect(banner).toBeInTheDocument();
        expect(screen.queryByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i })).not.toBeInTheDocument();

        const btn = screen.getByTestId('confirm-restored-unspent-btn');
        fireEvent.click(btn);

        await waitFor(() => {
            expect(voucherService.confirmRestoredVoucherUnspent).toHaveBeenCalledWith(
                mockAnchoredDetails.localInstanceId,
                'pw',
            );
            expect(screen.getByText(/^Active$/i)).toBeInTheDocument();
        });
        expect(screen.getByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i })).toBeInTheDocument();
    });

    it('updates UI cleanly when confirmRestoredVoucherUnspent resolves to expired or incomplete', async () => {
        vi.mocked(voucherService.getDetails)
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'pending_reconciliation',
                isExpired: true,
            })
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'expired',
                isExpired: true,
                canCourtesyRedeem: true,
            })
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'pending_reconciliation',
                isExpired: false,
            })
            .mockResolvedValueOnce({
                ...mockAnchoredDetails,
                status: 'incomplete',
                isExpired: false,
            });
        vi.mocked(voucherService.confirmRestoredVoucherUnspent)
            .mockResolvedValueOnce('expired')
            .mockResolvedValueOnce('incomplete');

        const { unmount } = render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );
        fireEvent.click(await screen.findByTestId('confirm-restored-unspent-btn'));
        await waitFor(() => {
            expect(voucherService.confirmRestoredVoucherUnspent).toHaveBeenCalledWith(
                mockAnchoredDetails.localInstanceId,
                'pw',
            );
            expect(screen.queryByTestId('voucher-pending-reconciliation-banner')).not.toBeInTheDocument();
            expect(screen.getByText(/^Expired$/i)).toBeInTheDocument();
        });
        expect(screen.getByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i })).toBeInTheDocument();
        unmount();

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );
        fireEvent.click(await screen.findByTestId('confirm-restored-unspent-btn'));
        await waitFor(() => {
            expect(voucherService.confirmRestoredVoucherUnspent).toHaveBeenCalledTimes(2);
            expect(screen.queryByTestId('voucher-pending-reconciliation-banner')).not.toBeInTheDocument();
            expect(screen.getByText(/Incomplete/i)).toBeInTheDocument();
        });
        expect(screen.queryByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i })).not.toBeInTheDocument();
    });

    it('hides redeem-at-issuer CTA and courtesy banner and shows grace-ended banner when expired >180d (canCourtesyRedeem=false)', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValue({
            ...mockAnchoredDetails,
            status: 'expired',
            isExpired: true,
            expiredDays: 185,
            pastL2Retention: true,
            canCourtesyRedeem: false,
        });

        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );

        expect(await screen.findByTestId('voucher-expired-grace-ended-banner')).toBeInTheDocument();
        expect(screen.queryByTestId('voucher-expired-courtesy-banner')).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: /Redeem at Issuer|Beim Aussteller einlösen/i })).not.toBeInTheDocument();
    });

    it('hides grace-ended banner on expired pending_reconciliation, archived, or zero-balance vouchers inside grace', async () => {
        vi.mocked(voucherService.getDetails).mockResolvedValueOnce({
            ...mockAnchoredDetails,
            status: 'pending_reconciliation',
            isExpired: true,
            expiredDays: 5,
            canCourtesyRedeem: false,
        });
        const firstRender = render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );
        expect(await screen.findByTestId('voucher-pending-reconciliation-banner')).toBeInTheDocument();
        expect(screen.queryByTestId('voucher-expired-grace-ended-banner')).not.toBeInTheDocument();
        firstRender.unmount();

        vi.mocked(voucherService.getDetails).mockResolvedValueOnce({
            ...mockAnchoredDetails,
            status: 'archived',
            currentAmount: '0',
            isExpired: true,
            expiredDays: 5,
            canCourtesyRedeem: false,
        });
        render(
            <UiModeProvider initialMode="simple">
                <VoucherDetailsView />
            </UiModeProvider>,
        );
        expect(await screen.findByText(/^Archived$/i)).toBeInTheDocument();
        expect(screen.queryByTestId('voucher-expired-grace-ended-banner')).not.toBeInTheDocument();
    });
});
