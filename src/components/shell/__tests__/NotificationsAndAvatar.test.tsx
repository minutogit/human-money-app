import { render, screen, fireEvent, waitFor, act } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { UserAvatar } from '../../ui/UserAvatar';
import { NotificationBell } from '../NotificationBell';
import { EventToastStack } from '../EventToastStack';
import { marketService } from '../../../services/marketService';
import { APP_EVENTS, emitAppEvent } from '../../../utils/appEvents';
import { notifyAppNoticesUpdated, showTransientSyncToast } from '../../../utils/syncEvents';

vi.mock('../../../services/marketService');
vi.mock('../../../services/postService', () => ({
    postService: {
        syncPostChannels: vi.fn().mockResolvedValue({
            uploadedTo: 0,
            polledSyncs: 1,
            importedPayments: 0,
            importedReceipts: 0,
            importedSignatures: 0,
            newSignRequests: 0,
            newWotHandshakes: 0,
            newInquiries: 0,
            newInquiryMessages: 0,
            prunedBoxes: 0,
            errors: [],
        }),
    },
}));

const mockNavigate = vi.fn();
vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
    }),
}));

const mockProtectAction = vi.fn(async (action: (pwd: string | null) => Promise<unknown>) => action(null));

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        isAuthenticated: true,
        hasCachedSession: false,
        protectAction: mockProtectAction,
    }),
}));

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (key: string, defaultOrOptions?: string | Record<string, unknown>, options?: Record<string, unknown>) => {
            let text =
                typeof defaultOrOptions === 'string'
                    ? defaultOrOptions
                    : defaultOrOptions && typeof defaultOrOptions.defaultValue === 'string'
                    ? defaultOrOptions.defaultValue
                    : key;
            const vars = (options && typeof options === 'object' ? options : typeof defaultOrOptions === 'object' ? defaultOrOptions : {}) as Record<string, unknown>;
            for (const [k, v] of Object.entries(vars)) {
                text = text.replace(`{{${k}}}`, String(v));
            }
            return text;
        },
    }),
}));

describe('UserAvatar, NotificationBell and EventToastStack', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it('UserAvatar renders pictureUrl image, falls back to icon on error, and omits did:key title', () => {
        const { container, rerender } = render(
            <UserAvatar pictureUrl="data:image/webp;base64,AAA" name="did:key:z6MkSecretDid" size={40} />
        );
        expect(container.innerHTML).not.toContain('did:key:');
        const img = container.querySelector('img');
        expect(img).not.toBeNull();

        fireEvent.error(img as HTMLImageElement);
        expect(container.querySelector('img')).toBeNull();
        expect(container.querySelector('svg')).not.toBeNull();

        rerender(<UserAvatar pictureUrl={null} name="Alice" size={40} />);
        expect(container.querySelector('svg')).not.toBeNull();
        expect(container.firstElementChild?.getAttribute('title')).toBe('Alice');
    });

    it('NotificationBell displays unread badge, opens popover, and marks notices read on click', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        vi.mocked(marketService.getAppNotices).mockResolvedValue({
            lastSyncAt: nowSecs - 120,
            notices: [
                {
                    id: 'n1',
                    kind: 'payment',
                    createdAt: nowSecs - 60,
                    read: false,
                    importedPayments: 2,
                    importedReceipts: 0,
                    importedSignatures: 0,
                    newSignRequests: 0,
                    newWotHandshakes: 0,
                    newMessageThreads: 0,
                    newThreadMessages: 0,
                    importedCards: 0,
                    newAds: 0,
                },
            ],
        });
        vi.mocked(marketService.markAppNoticesRead).mockResolvedValue({
            lastSyncAt: nowSecs - 120,
            notices: [],
        });

        render(<NotificationBell />);

        const badge = await screen.findByTestId('notification-bell-badge');
        expect(badge).toHaveTextContent('1');

        fireEvent.click(screen.getByTestId('notification-bell-button'));
        expect(await screen.findByTestId('notification-bell-popover')).toBeInTheDocument();
        expect(screen.getByText('Zahlung über Sync empfangen')).toBeInTheDocument();

        fireEvent.click(screen.getByText('Zahlung über Sync empfangen'));
        await waitFor(() => {
            expect(mockProtectAction).toHaveBeenCalled();
            expect(marketService.markAppNoticesRead).toHaveBeenCalledWith('n1', undefined);
            expect(mockNavigate).toHaveBeenCalledWith({ view: 'wallet' });
        });
    });

    it('NotificationBell clears notices through protectAction when hasCachedSession is false (timeout=0)', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        vi.mocked(marketService.getAppNotices).mockResolvedValue({
            lastSyncAt: nowSecs - 60,
            notices: [
                {
                    id: 'n-t0',
                    kind: 'payment',
                    createdAt: nowSecs - 30,
                    read: false,
                    importedPayments: 1,
                    importedReceipts: 0,
                    importedSignatures: 0,
                    newSignRequests: 0,
                    newWotHandshakes: 0,
                    newMessageThreads: 0,
                    newThreadMessages: 0,
                    importedCards: 0,
                    newAds: 0,
                },
            ],
        });
        vi.mocked(marketService.clearAppNotices).mockResolvedValue({
            lastSyncAt: nowSecs - 60,
            notices: [],
        });

        render(<NotificationBell />);

        expect(await screen.findByTestId('notification-bell-badge')).toHaveTextContent('1');
        fireEvent.click(screen.getByTestId('notification-bell-button'));
        const clearBtn = await screen.findByRole('button', { name: /clear|leeren|entfernen/i });
        fireEvent.click(clearBtn);

        await waitFor(() => {
            expect(mockProtectAction).toHaveBeenCalled();
            expect(marketService.clearAppNotices).toHaveBeenCalledWith(undefined);
        });
    });

    it('EventToastStack ignores already-stored notices at startup and only toasts newly arrived ones', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        vi.mocked(marketService.getAppNotices).mockResolvedValueOnce({
            lastSyncAt: nowSecs - 300,
            notices: [
                {
                    id: 'old-notice',
                    kind: 'market',
                    createdAt: nowSecs - 300,
                    read: false,
                    importedPayments: 0,
                    importedReceipts: 0,
                    importedSignatures: 0,
                    newSignRequests: 0,
                    newWotHandshakes: 0,
                    newMessageThreads: 0,
                    newThreadMessages: 0,
                    importedCards: 1,
                    newAds: 2,
                },
            ],
        });

        render(<EventToastStack />);

        // Initial startup notice must NOT pop up as a toast
        await waitFor(() => {
            expect(marketService.getAppNotices).toHaveBeenCalledTimes(1);
        });
        expect(screen.queryByTestId('event-toast-stack')).not.toBeInTheDocument();

        // Now simulate a new sync notice arriving
        vi.mocked(marketService.getAppNotices).mockResolvedValueOnce({
            lastSyncAt: nowSecs,
            notices: [
                {
                    id: 'fresh-notice',
                    kind: 'message',
                    createdAt: nowSecs,
                    read: false,
                    importedPayments: 0,
                    importedReceipts: 0,
                    importedSignatures: 0,
                    newSignRequests: 0,
                    newWotHandshakes: 0,
                    newMessageThreads: 1,
                    newThreadMessages: 0,
                    importedCards: 0,
                    newAds: 0,
                    counterpartyName: 'Berta',
                },
            ],
        });

        await act(async () => {
            notifyAppNoticesUpdated();
        });

        expect(await screen.findByText('Neue Nachricht')).toBeInTheDocument();
        expect(screen.getByText('Von Berta')).toBeInTheDocument();

        // Transient manual sync toast also displays
        await act(async () => {
            showTransientSyncToast({ message: 'Alles aktuell – keine neuen Einträge.' });
        });
        expect(screen.getByText('Alles aktuell – keine neuen Einträge.')).toBeInTheDocument();
    });

    it('NotificationBell hides badge when no unread notices exist and closes popover on Escape', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        vi.mocked(marketService.getAppNotices).mockResolvedValue({
            lastSyncAt: nowSecs - 60,
            notices: [],
        });

        render(<NotificationBell />);

        await waitFor(() => {
            expect(marketService.getAppNotices).toHaveBeenCalledTimes(1);
        });
        expect(screen.queryByTestId('notification-bell-badge')).not.toBeInTheDocument();

        fireEvent.click(screen.getByTestId('notification-bell-button'));
        expect(await screen.findByTestId('notification-bell-popover')).toBeInTheDocument();
        expect(screen.getByText('Keine neuen Ereignisse vorhanden.')).toBeInTheDocument();

        fireEvent.keyDown(document, { key: 'Escape' });
        await waitFor(() => {
            expect(screen.queryByTestId('notification-bell-popover')).not.toBeInTheDocument();
        });
    });

    it('NotificationBell routes message notice click to messages view without extra markAppNoticesRead when already read', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        vi.mocked(marketService.getAppNotices).mockResolvedValue({
            lastSyncAt: nowSecs - 30,
            notices: [
                {
                    id: 'n-msg-read',
                    kind: 'message',
                    createdAt: nowSecs - 10,
                    read: true,
                    importedPayments: 0,
                    importedReceipts: 0,
                    importedSignatures: 0,
                    newSignRequests: 0,
                    newWotHandshakes: 0,
                    newMessageThreads: 1,
                    newThreadMessages: 0,
                    importedCards: 0,
                    newAds: 0,
                    counterpartyName: 'Berta',
                    threadId: 'thr-berta-1',
                },
            ],
        });

        render(<NotificationBell />);

        fireEvent.click(screen.getByTestId('notification-bell-button'));
        expect(await screen.findByText('Neue Nachricht')).toBeInTheDocument();

        fireEvent.click(screen.getByText('Neue Nachricht'));
        expect(marketService.markAppNoticesRead).not.toHaveBeenCalled();
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'messages',
            initialThreadId: 'thr-berta-1',
        });
    });

    it('EventToastStack marks notices read through protectAction on toast open', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        vi.mocked(marketService.getAppNotices)
            .mockResolvedValueOnce({ lastSyncAt: nowSecs - 60, notices: [] })
            .mockResolvedValueOnce({
                lastSyncAt: nowSecs - 10,
                notices: [
                    {
                        id: 'n-toast-1',
                        kind: 'payment',
                        createdAt: nowSecs - 5,
                        read: false,
                        importedPayments: 1,
                        importedReceipts: 0,
                        importedSignatures: 0,
                        newSignRequests: 0,
                        newWotHandshakes: 0,
                        newMessageThreads: 0,
                        newThreadMessages: 0,
                        importedCards: 0,
                        newAds: 0,
                    },
                ],
            });
        vi.mocked(marketService.markAppNoticesRead).mockResolvedValue({
            lastSyncAt: nowSecs - 5,
            notices: [],
        });

        render(<EventToastStack />);

        await waitFor(() => {
            expect(marketService.getAppNotices).toHaveBeenCalledTimes(1);
        });

        await act(async () => {
            notifyAppNoticesUpdated();
        });

        mockProtectAction.mockImplementationOnce(async (action) => action('toast-pw'));
        const viewBtn = await screen.findByRole('button', { name: /Ansehen|View now/i });
        fireEvent.click(viewBtn);

        await waitFor(() => {
            expect(mockProtectAction).toHaveBeenCalled();
            expect(marketService.markAppNoticesRead).toHaveBeenCalledWith('n-toast-1', 'toast-pw');
            expect(mockNavigate).toHaveBeenCalledWith({ view: 'wallet' });
        });
    });

    it('NotificationBell applies snapshot details without extra refetches and ignores unrelated sync events', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        vi.mocked(marketService.getAppNotices).mockResolvedValueOnce({
            lastSyncAt: nowSecs - 60,
            notices: [
                {
                    id: 'n-msg-1',
                    kind: 'message',
                    createdAt: nowSecs - 30,
                    read: false,
                    importedPayments: 0,
                    importedReceipts: 0,
                    importedSignatures: 0,
                    newSignRequests: 0,
                    newWotHandshakes: 0,
                    newMessageThreads: 1,
                    newThreadMessages: 0,
                    importedCards: 0,
                    newAds: 0,
                    counterpartyName: 'Alice',
                    threadId: 'thr-alice-1',
                },
            ],
        });

        render(<NotificationBell />);
        expect(await screen.findByTestId('notification-bell-badge')).toHaveTextContent('1');
        expect(marketService.getAppNotices).toHaveBeenCalledTimes(1);

        // Unrelated POST_INBOX_UPDATED / SYNC_COMPLETED must NOT cause redundant bell refetches
        act(() => {
            emitAppEvent(APP_EVENTS.POST_INBOX_UPDATED);
            emitAppEvent(APP_EVENTS.SYNC_COMPLETED, { source: 'post' });
        });
        expect(marketService.getAppNotices).toHaveBeenCalledTimes(1);

        // Passing snapshot detail clears unread badge immediately with zero additional getAppNotices calls
        act(() => {
            notifyAppNoticesUpdated({
                lastSyncAt: nowSecs,
                notices: [
                    {
                        id: 'n-msg-1',
                        kind: 'message',
                        createdAt: nowSecs - 30,
                        read: true,
                        importedPayments: 0,
                        importedReceipts: 0,
                        importedSignatures: 0,
                        newSignRequests: 0,
                        newWotHandshakes: 0,
                        newMessageThreads: 1,
                        newThreadMessages: 0,
                        importedCards: 0,
                        newAds: 0,
                        counterpartyName: 'Alice',
                        threadId: 'thr-alice-1',
                    },
                ],
            });
        });
        expect(screen.queryByTestId('notification-bell-badge')).not.toBeInTheDocument();
        expect(marketService.getAppNotices).toHaveBeenCalledTimes(1);
    });

    it('EventToastStack automatically closes active notice toast when notice becomes read', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        vi.mocked(marketService.getAppNotices).mockResolvedValueOnce({
            lastSyncAt: nowSecs - 60,
            notices: [],
        });

        render(<EventToastStack />);
        await waitFor(() => {
            expect(marketService.getAppNotices).toHaveBeenCalledTimes(1);
        });

        act(() => {
            notifyAppNoticesUpdated({
                lastSyncAt: nowSecs - 5,
                notices: [
                    {
                        id: 'n-msg-live',
                        kind: 'message',
                        createdAt: nowSecs - 5,
                        read: false,
                        importedPayments: 0,
                        importedReceipts: 0,
                        importedSignatures: 0,
                        newSignRequests: 0,
                        newWotHandshakes: 0,
                        newMessageThreads: 1,
                        newThreadMessages: 0,
                        importedCards: 0,
                        newAds: 0,
                        counterpartyName: 'Alice',
                        threadId: 'thr-live-1',
                    },
                ],
            });
        });
        expect(await screen.findByText('Neue Nachricht')).toBeInTheDocument();

        act(() => {
            notifyAppNoticesUpdated({
                lastSyncAt: nowSecs,
                notices: [
                    {
                        id: 'n-msg-live',
                        kind: 'message',
                        createdAt: nowSecs - 5,
                        read: true,
                        importedPayments: 0,
                        importedReceipts: 0,
                        importedSignatures: 0,
                        newSignRequests: 0,
                        newWotHandshakes: 0,
                        newMessageThreads: 1,
                        newThreadMessages: 0,
                        importedCards: 0,
                        newAds: 0,
                        counterpartyName: 'Alice',
                        threadId: 'thr-live-1',
                    },
                ],
            });
        });
        await waitFor(() => {
            expect(screen.queryByText('Neue Nachricht')).not.toBeInTheDocument();
        });
    });

    it('NotificationBell ignores stale getAppNotices response after newer snapshot event', async () => {
        const nowSecs = Math.floor(Date.now() / 1000);
        let resolveSlowGet!: (res: {
            lastSyncAt: number;
            notices: Array<{
                id: string;
                kind: 'message';
                createdAt: number;
                read: boolean;
                importedPayments: number;
                importedReceipts: number;
                importedSignatures: number;
                newSignRequests: number;
                newWotHandshakes: number;
                newMessageThreads: number;
                newThreadMessages: number;
                importedCards: number;
                newAds: number;
                counterpartyName: string;
                threadId: string;
            }>;
        }) => void;

        vi.mocked(marketService.getAppNotices).mockImplementationOnce(
            () =>
                new Promise((resolve) => {
                    resolveSlowGet = resolve;
                }),
        );

        render(<NotificationBell />);

        // Newer snapshot arrives synchronously while initial getAppNotices is still in flight
        act(() => {
            notifyAppNoticesUpdated({
                lastSyncAt: nowSecs,
                notices: [],
            });
        });

        // Stale in-flight fetch finally resolves with an old unread notice -> MUST be ignored
        await act(async () => {
            resolveSlowGet({
                lastSyncAt: nowSecs - 60,
                notices: [
                    {
                        id: 'n-stale-1',
                        kind: 'message',
                        createdAt: nowSecs - 60,
                        read: false,
                        importedPayments: 0,
                        importedReceipts: 0,
                        importedSignatures: 0,
                        newSignRequests: 0,
                        newWotHandshakes: 0,
                        newMessageThreads: 1,
                        newThreadMessages: 0,
                        importedCards: 0,
                        newAds: 0,
                        counterpartyName: 'Alice',
                        threadId: 'thr-stale',
                    },
                ],
            });
            await Promise.resolve();
        });

        expect(screen.queryByTestId('notification-bell-badge')).not.toBeInTheDocument();
    });
});
