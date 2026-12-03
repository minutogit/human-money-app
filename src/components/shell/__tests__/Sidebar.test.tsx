import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { Sidebar } from '../Sidebar';
import { UiModeProvider } from '../../../context/UiModeContext';
import { integrityService } from '../../../services/integrityService';
import { postService } from '../../../services/postService';
import { profileService } from '../../../services/profileService';
import * as syncEvents from '../../../utils/syncEvents';

vi.mock('../../../services/integrityService');
vi.mock('../../../services/postService');
vi.mock('../../../services/profileService');
vi.mock('@tauri-apps/plugin-log', () => ({
    error: vi.fn(),
}));

const mockNavigate = vi.fn();
const mockSetSidebarOpen = vi.fn();

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
        appVersion: '0.5.1',
        appState: { view: 'logged_in' },
        isSidebarOpen: true,
        setSidebarOpen: mockSetSidebarOpen,
    }),
}));

const mockNotifyLogout = vi.fn();
const mockLockSession = vi.fn();
const mockProtectAction = vi.fn().mockResolvedValue(undefined);
let mockSessionState = {
    isAuthenticated: true,
    hasCachedSession: true,
    sessionTimeoutSeconds: 300 as number | null,
    profileName: 'Alice',
    notifyLogout: mockNotifyLogout,
    protectAction: mockProtectAction,
    lockSession: mockLockSession,
};

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => mockSessionState,
    useOptionalSession: () => null,
}));

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (key: string, defaultOrOptions?: string | Record<string, unknown>) => {
            if (typeof defaultOrOptions === 'string') return defaultOrOptions;
            return key;
        },
    }),
}));

describe('Sidebar Component', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        localStorage.clear();
        mockSessionState = {
            isAuthenticated: true,
            hasCachedSession: true,
            sessionTimeoutSeconds: 300,
            profileName: 'Alice',
            notifyLogout: mockNotifyLogout,
            protectAction: mockProtectAction,
            lockSession: mockLockSession,
        };
        vi.mocked(integrityService.getDoubleSpendConflicts).mockResolvedValue([]);
        vi.mocked(profileService.getUserId).mockResolvedValue('did:key:z6MkAlice');
    });

    it('renders 5+3 simple navigation including wallet, without duplicate appName, Mehr disclosure, or user DID by default', () => {
        render(<Sidebar openClaimsCount={0} />);

        // 5 main entries in Simple mode
        expect(screen.getByText('Übersicht')).toBeInTheDocument();
        expect(screen.getByText('dashboard.title')).toBeInTheDocument();
        expect(screen.getByText('wallet.title')).toBeInTheDocument();
        expect(screen.getByText('history.transactionHistory')).toBeInTheDocument();

        expect(screen.getByText('Menschen')).toBeInTheDocument();
        expect(screen.getByText('contacts.addressBook')).toBeInTheDocument();
        expect(screen.getByText('marketplace.title')).toBeInTheDocument();

        // Expert-only & duplicate elements hidden in Simple mode
        expect(screen.queryByText('common.appName')).not.toBeInTheDocument();
        expect(screen.queryByTestId('sidebar-more-toggle')).not.toBeInTheDocument();
        expect(screen.queryByTestId('sidebar-user-id')).not.toBeInTheDocument();

        // 4 fixed footer entries: Help, Settings, Bug Report, Logout
        const helpBtn = screen.getByTestId('sidebar-help-button');
        expect(helpBtn).toBeInTheDocument();
        expect(screen.getByTestId('sidebar-settings-button')).toBeInTheDocument();
        const bugBtn = screen.getByTestId('sidebar-bug-report-button');
        expect(bugBtn).toBeInTheDocument();
        expect(screen.getByTestId('sidebar-logout-button')).toBeInTheDocument();

        fireEvent.click(bugBtn);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'bug_report' });

        fireEvent.click(helpBtn);
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'help_center',
            previousView: { view: 'logged_in' },
        });
        expect(mockSetSidebarOpen).toHaveBeenCalledWith(false);

        // Old group keys should NOT exist
        expect(screen.queryByText('common.sidebarActions')).not.toBeInTheDocument();
        expect(screen.queryByText('common.sidebarRecords')).not.toBeInTheDocument();
        expect(screen.queryByText('common.sidebarSecurity')).not.toBeInTheDocument();
    });

    it('renders expert navigation including wallet, user TechId, and collapsible "Mehr" without duplicate help item', async () => {
        render(
            <UiModeProvider initialMode="expert">
                <Sidebar openClaimsCount={0} />
            </UiModeProvider>
        );

        expect(screen.getByText('wallet.title')).toBeInTheDocument();
        expect(screen.queryByText('common.appName')).not.toBeInTheDocument();

        await waitFor(() => {
            expect(screen.getByTestId('sidebar-user-id')).toBeInTheDocument();
        });
        expect(screen.getByTestId('tech-id-value')).toHaveTextContent('did:key:z6MkAlice');
        expect(screen.getByTestId('tech-id-value')).toHaveClass('text-[9px]');

        // By default collapsed
        expect(screen.queryByTestId('sidebar-more-content')).not.toBeInTheDocument();

        // Click toggle
        const toggleBtn = screen.getByTestId('sidebar-more-toggle');
        fireEvent.click(toggleBtn);

        // Now open (Help and Bug Report live permanently in footer, not duplicated here)
        expect(screen.getByTestId('sidebar-more-content')).toBeInTheDocument();
        expect(screen.getByTestId('sidebar-more-item-conflicts')).toBeInTheDocument();
        expect(screen.queryByTestId('sidebar-more-item-help')).not.toBeInTheDocument();
        expect(screen.queryByTestId('sidebar-more-item-bug')).not.toBeInTheDocument();
        expect(screen.getByTestId('sidebar-more-item-support')).toBeInTheDocument();
        expect(localStorage.getItem('humoco_sidebar_more_open')).toBe('true');

        // Click toggle again to close
        fireEvent.click(toggleBtn);
        expect(screen.queryByTestId('sidebar-more-content')).not.toBeInTheDocument();
        expect(localStorage.getItem('humoco_sidebar_more_open')).toBe('false');
    });

    it('hides top-level Konflikte when openClaimsCount is 0 in both modes', () => {
        render(
            <UiModeProvider initialMode="expert">
                <Sidebar openClaimsCount={0} />
            </UiModeProvider>
        );

        expect(screen.queryByTestId('sidebar-conflict-top-entry')).not.toBeInTheDocument();
        expect(screen.queryByTestId('sidebar-more-indicator-dot')).not.toBeInTheDocument();
    });

    it('renders top-level Konflikte in simple mode even without "Mehr" disclosure when openClaimsCount > 0', () => {
        render(<Sidebar openClaimsCount={3} />);

        const topConflictEntry = screen.getByTestId('sidebar-conflict-top-entry');
        expect(topConflictEntry).toBeInTheDocument();
        expect(topConflictEntry).toHaveTextContent('3');
        expect(screen.queryByTestId('sidebar-more-toggle')).not.toBeInTheDocument();

        fireEvent.click(topConflictEntry);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'conflict_list' });
        expect(mockSetSidebarOpen).toHaveBeenCalledWith(false);
    });

    it('promotes Konflikte to top-level without duplicating it in "Mehr" in expert mode when openClaimsCount > 0', () => {
        render(
            <UiModeProvider initialMode="expert">
                <Sidebar openClaimsCount={3} />
            </UiModeProvider>
        );

        // Top-level Konflikte entry visible
        const topConflictEntry = screen.getByTestId('sidebar-conflict-top-entry');
        expect(topConflictEntry).toBeInTheDocument();
        expect(topConflictEntry).toHaveTextContent('3');

        // No redundant indicator dot or duplicate item inside 'Mehr'
        expect(screen.queryByTestId('sidebar-more-indicator-dot')).not.toBeInTheDocument();
        fireEvent.click(screen.getByTestId('sidebar-more-toggle'));
        expect(screen.queryByTestId('sidebar-more-item-conflicts')).not.toBeInTheDocument();

        // Clicking top-level entry navigates to conflict_list
        fireEvent.click(topConflictEntry);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'conflict_list' });
        expect(mockSetSidebarOpen).toHaveBeenCalledWith(false);
    });

    it('navigates to settings and logout correctly', () => {
        render(<Sidebar openClaimsCount={0} />);

        const settingsBtn = screen.getByTestId('sidebar-settings-button');
        fireEvent.click(settingsBtn);
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'settings' });

        const logoutBtn = screen.getByTestId('sidebar-logout-button');
        vi.mocked(profileService.logout).mockResolvedValue(undefined);
        fireEvent.click(logoutBtn);
        expect(mockNotifyLogout).toHaveBeenCalled();
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'needs_login' });
    });

    it('unlocks locked profile click when sessionTimeoutSeconds !== 0, and opens editor when timeout is 0', () => {
        const openSpy = vi.spyOn(syncEvents, 'openOwnProfileEditor').mockImplementation(() => {});
        try {
            mockSessionState = {
                ...mockSessionState,
                isAuthenticated: true,
                hasCachedSession: false,
                sessionTimeoutSeconds: 300,
            };
            const { rerender } = render(<Sidebar openClaimsCount={0} />);
            fireEvent.click(screen.getByTestId('sidebar-profile-button'));
            expect(mockProtectAction).toHaveBeenCalledTimes(1);
            expect(openSpy).not.toHaveBeenCalled();

            mockProtectAction.mockClear();
            mockSessionState = {
                ...mockSessionState,
                isAuthenticated: true,
                hasCachedSession: false,
                sessionTimeoutSeconds: 0,
            };
            rerender(<Sidebar openClaimsCount={0} />);
            fireEvent.click(screen.getByTestId('sidebar-profile-button'));
            expect(openSpy).toHaveBeenCalledTimes(1);
            expect(mockProtectAction).not.toHaveBeenCalled();
        } finally {
            openSpy.mockRestore();
        }
    });

    it('restores persisted Mehr open state in expert mode and routes support and bug items', () => {
        localStorage.setItem('humoco_sidebar_more_open', 'true');
        render(
            <UiModeProvider initialMode="expert">
                <Sidebar openClaimsCount={0} />
            </UiModeProvider>
        );

        expect(screen.getByTestId('sidebar-more-content')).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('sidebar-more-item-support'));
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'support' });
        expect(mockSetSidebarOpen).toHaveBeenCalledWith(false);

        fireEvent.click(screen.getByTestId('sidebar-bug-report-button'));
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'bug_report' });
        expect(mockSetSidebarOpen).toHaveBeenCalledTimes(2);
    });

    it('renders single-line middle-truncated DID in sidebar and UiModeToggle in footer', async () => {
        const longDid = 'did:key:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7vAbCdEfGhIjKlMnOpQrSt';
        vi.mocked(profileService.getUserId).mockResolvedValueOnce(longDid);

        render(
            <UiModeProvider initialMode="expert">
                <Sidebar openClaimsCount={0} />
            </UiModeProvider>
        );

        await waitFor(() => {
            expect(screen.getByTestId('sidebar-user-id')).toBeInTheDocument();
        });
        const idNode = screen.getByTestId('tech-id-value');
        expect(idNode).toHaveTextContent('did:key:z6Mk…OpQrSt');
        expect(idNode).toHaveAttribute('title', longDid);
        const toggle = screen.getByTestId('ui-mode-toggle');
        expect(toggle).toBeInTheDocument();
        expect(screen.getByTestId('ui-mode-simple')).toHaveAttribute('title');
        expect(screen.getByTestId('ui-mode-expert')).toHaveAttribute('title');
        // Version badge and compact mode switcher share the single horizontal footer row
        expect(toggle.parentElement?.className).toContain('justify-between');
        expect(toggle.parentElement?.textContent).toContain('common.version');
    });

    it('shows unread messages badge on Messages nav item and navigates to messages view', async () => {
        vi.mocked(postService.getPostInboxSummary).mockResolvedValue({
            pendingSignRequests: [],
            pendingWotHandshakes: [],
            messageThreads: [
                {
                    threadId: 't1',
                    counterpartyDid: 'did:key:z1',
                    counterpartyName: 'Bob',
                    context: { kind: 'direct' },
                    messages: [],
                    createdAt: 1000,
                    updatedAt: 1000,
                    unread: true,
                    replySyncs: [],
                    isContact: true,
                },
                {
                    threadId: 't2',
                    counterpartyDid: 'did:key:z2',
                    counterpartyName: 'Clara',
                    context: { kind: 'ad', adId: 'ad1', adTitle: 'Rad' },
                    messages: [],
                    createdAt: 1000,
                    updatedAt: 1000,
                    unread: true,
                    replySyncs: [],
                    isContact: false,
                },
                {
                    threadId: 't3',
                    counterpartyDid: 'did:key:z3',
                    counterpartyName: 'Dan',
                    context: { kind: 'direct' },
                    messages: [],
                    createdAt: 1000,
                    updatedAt: 1000,
                    unread: false,
                    replySyncs: [],
                    isContact: true,
                },
            ],
            unacknowledgedPayments: [],
        });

        render(<Sidebar openClaimsCount={0} />);

        const badge = await screen.findByTestId('sidebar-unread-messages-badge');
        expect(badge).toHaveTextContent('2');

        fireEvent.click(screen.getByRole('button', { name: /Nachrichten|Messages/i }));
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'messages' });
    });

    it('renders profile avatar directly inside sidebar profile button at 44px without an uncentered wrapper', () => {
        render(<Sidebar openClaimsCount={0} />);

        const profileBtn = screen.getByTestId('sidebar-profile-button');
        const avatarContainer = profileBtn.firstElementChild as HTMLElement | null;
        expect(avatarContainer).not.toBeNull();
        expect(avatarContainer).toHaveAttribute('aria-hidden', 'true');
        expect(avatarContainer).toHaveStyle({ width: '44px', height: '44px' });
        expect(avatarContainer?.className).toContain('inline-flex');
        expect(avatarContainer?.className).toContain('ring-2');
    });

    it('invokes lockSession with showLockScreen=true and closes drawer on manual lock click', () => {
        render(<Sidebar openClaimsCount={0} />);

        fireEvent.click(screen.getByTestId('sidebar-lock-session-btn'));
        expect(mockSetSidebarOpen).toHaveBeenCalledWith(false);
        expect(mockLockSession).toHaveBeenCalledWith({ showLockScreen: true });
    });
});
