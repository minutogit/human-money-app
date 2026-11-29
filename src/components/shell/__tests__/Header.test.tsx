import { render, screen } from '@testing-library/react';
import { describe, it, expect, vi } from 'vitest';
import { Header, resolveHeaderTitleKey } from '../Header';

let mockView = 'logged_in';

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        appState: { view: mockView },
        navigate: vi.fn(),
        setSidebarOpen: vi.fn(),
    }),
}));

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        isAuthenticated: true,
    }),
}));

vi.mock('../NotificationBell', () => ({
    NotificationBell: () => <div data-testid="mock-notification-bell" />,
}));

vi.mock('../StatusChip', () => ({
    StatusChip: () => <div data-testid="mock-status-chip" />,
}));

vi.mock('../../profile/QuickContactModal', () => ({
    QuickContactModal: () => null,
}));

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (key: string) => key,
    }),
}));

describe('Header Component', () => {
    it('renders localized messages title instead of appName fallback for messages view', () => {
        mockView = 'messages';
        render(<Header />);

        const heading = screen.getByRole('heading', { level: 1 });
        expect(heading).toHaveTextContent('sidebar.messages');
        expect(heading).not.toHaveTextContent('common.appName');
    });

    it('resolves status-aware Header title keys for unconfirmed, replay, and quarantined receive_success views', () => {
        const basePayload = {
            senderId: 'did:key:zSender',
            transferSummary: { summableAmounts: { Taler: '10' }, countableItems: {} },
            involvedVouchers: ['v1'],
        };
        expect(resolveHeaderTitleKey({
            view: 'receive_success',
            payload: { ...basePayload, newlyCommitted: false },
        })).toBe('transfer.checkout.pendingTrustTitle');
        expect(resolveHeaderTitleKey({
            view: 'receive_success',
            payload: { ...basePayload, isReplay: true },
        })).toBe('transfer.checkout.replayTitle');
        expect(resolveHeaderTitleKey({
            view: 'receive_success',
            payload: { ...basePayload, isReplay: true, verifiableConflicts: { v1: [] } },
        })).toBe('transfer.receiveSuccess.securityWarning');
    });
});
