import { act, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { WalletView } from '../WalletView';
import { voucherService } from '../../../services/voucherService';
import { APP_EVENTS, emitAppEvent } from '../../../utils/appEvents';
import type { VoucherSummary } from '../../../types';

const mockNavigate = vi.fn();
const mockGoBack = vi.fn();

const mockT = (key: string) => key;
vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: mockT,
    }),
}));

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        protectAction: vi.fn(async (cb: () => Promise<unknown>) => cb()),
    }),
}));

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
        goBack: mockGoBack,
        appState: { view: 'wallet' },
    }),
}));

vi.mock('../../../services/voucherService', () => ({
    voucherService: {
        getSummaries: vi.fn(),
        getEndorsementOverview: vi.fn().mockResolvedValue({
            ownIncompleteDraftsCount: 0,
            groups: [],
        }),
        getUserId: vi.fn().mockResolvedValue('did:key:z6MkBob'),
    },
}));

vi.mock('../../../services/settingsService', () => ({
    settingsService: {
        getConfig: vi.fn().mockResolvedValue(null),
    },
}));

vi.mock('../../../services/profileService', () => ({
    profileService: {
        getProfile: vi.fn().mockResolvedValue(null),
    },
}));

vi.mock('../../../services/standardsService', () => ({
    standardsService: {
        getStandards: vi.fn().mockResolvedValue([]),
        parseStandard: vi.fn(),
    },
}));

describe('WalletView live background refresh', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it('reloads vouchers automatically when POST_INBOX_UPDATED fires while already open', async () => {
        const incomingVoucher: VoucherSummary = {
            localInstanceId: 'v-new-40',
            status: 'active',
            validUntil: '2027-01-01T00:00:00Z',
            creatorId: 'did:key:z6MkAlice',
            description: 'Test gutschein',
            currentAmount: '40',
            unit: 'Taler',
            rawStandardName: 'TEST-Taler',
            voucherStandardUuid: 'std-1',
            transactionCount: 2,
            signaturesCount: 1,
            hasCollateral: false,
            creatorFirstName: 'Alice',
            isTestVoucher: true,
            displayCurrency: 'FreeTaler',
            displayStandardName: 'TEST-Taler',
            allowPartialTransfers: true,
        };

        vi.mocked(voucherService.getSummaries)
            .mockResolvedValueOnce([])
            .mockResolvedValueOnce([incomingVoucher]);

        render(<WalletView />);

        await waitFor(() => {
            expect(voucherService.getSummaries).toHaveBeenCalledTimes(1);
        });
        expect(screen.queryByText('TEST-Taler')).not.toBeInTheDocument();

        act(() => {
            emitAppEvent(APP_EVENTS.POST_INBOX_UPDATED);
        });

        await waitFor(() => {
            expect(voucherService.getSummaries).toHaveBeenCalledTimes(2);
            expect(screen.getAllByText('TEST-Taler').length).toBeGreaterThan(0);
        });
    });
});
