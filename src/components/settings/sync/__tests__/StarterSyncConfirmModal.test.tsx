import { describe, it, expect, vi, beforeEach } from 'vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { StarterSyncConfirmModal } from '../StarterSyncConfirmModal';

const {
    connectStarterSyncMock,
    connectSyncFromListMock,
    cancelSyncConnectMock,
    protectActionMock,
    listenMock,
} = vi.hoisted(() => ({
    connectStarterSyncMock: vi.fn(),
    connectSyncFromListMock: vi.fn(),
    cancelSyncConnectMock: vi.fn(),
    protectActionMock: vi.fn(),
    listenMock: vi.fn(),
}));

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (_key: string, opts?: string | { defaultValue?: string; count?: number }) => {
            let txt = typeof opts === 'string' ? opts : opts?.defaultValue ?? _key;
            if (typeof opts === 'object' && opts?.count !== undefined) {
                txt = txt.replace('{{count}}', String(opts.count));
            }
            return txt;
        },
    }),
}));

vi.mock('@tauri-apps/api/event', () => ({
    listen: listenMock,
}));

vi.mock('../../../../context/SessionContext', () => ({
    useOptionalSession: () => ({
        protectAction: protectActionMock,
    }),
}));

vi.mock('../../../../services/marketService', () => ({
    marketService: {
        connectStarterSync: connectStarterSyncMock,
        connectSyncFromList: connectSyncFromListMock,
        cancelSyncConnect: cancelSyncConnectMock,
    },
}));

describe('StarterSyncConfirmModal', () => {
    beforeEach(() => {
        connectStarterSyncMock.mockReset();
        connectSyncFromListMock.mockReset();
        cancelSyncConnectMock.mockReset();
        protectActionMock.mockReset();
        listenMock.mockReset();
        listenMock.mockResolvedValue(() => {});
        protectActionMock.mockImplementation(async (cb: (pwd: string | null) => Promise<unknown>) => cb('secret'));
        connectStarterSyncMock.mockResolvedValue({
            writeUrl: 'https://starter.example.org/sync.php',
            readUrl: 'https://starter.example.org/d',
            dropPub: 'aa'.repeat(32),
            accessPubkey: 'bb'.repeat(32),
            authorizedChannels: ['post', 'card', 'wot', 'backup'],
            isStarterSync: true,
        });
        connectSyncFromListMock.mockResolvedValue({
            writeUrl: 'https://list1.example.org/sync.php',
            readUrl: 'https://list1.example.org/d',
            dropPub: 'cc'.repeat(32),
            accessPubkey: 'dd'.repeat(32),
            authorizedChannels: ['post', 'card', 'wot', 'backup'],
            isStarterSync: false,
        });
    });

    it('shows the honest starter warning notice before any connection call and requires protectAction first', async () => {
        const onConnected = vi.fn();
        const onClose = vi.fn();

        render(
            <StarterSyncConfirmModal
                isOpen={true}
                onClose={onClose}
                onConnected={onConnected}
            />,
        );

        expect(connectStarterSyncMock).not.toHaveBeenCalled();
        const notice = screen.getByTestId('starter-sync-confirm-content');
        expect(notice).toHaveTextContent('90 Tagen ohne Nutzung');
        expect(notice).toHaveTextContent('Unbekannte Betreiber');
        expect(notice).toHaveTextContent('Gemeinschaftsserver nutzen');

        fireEvent.click(screen.getByTestId('starter-sync-confirm-btn'));

        await waitFor(() => {
            expect(protectActionMock).toHaveBeenCalledWith(expect.any(Function), {
                requireFullAccess: true,
            });
            expect(connectStarterSyncMock).toHaveBeenCalledWith('secret', undefined);
            expect(onConnected).toHaveBeenCalledTimes(1);
            expect(onClose).toHaveBeenCalledTimes(1);
        });
    });

    it('supports custom .json sync list confirmation and invokes connectSyncFromList', async () => {
        const onConnected = vi.fn();

        render(
            <StarterSyncConfirmModal
                isOpen={true}
                onClose={vi.fn()}
                onConnected={onConnected}
                listMode={{
                    listUrl: 'https://verein.example/sync-list.json',
                    title: 'Vereins-Liste',
                    serverCount: 3,
                    verifiedManifest: false,
                }}
            />,
        );

        const content = screen.getByTestId('sync-list-confirm-content');
        expect(content).toHaveTextContent('Vereins-Liste');
        expect(content).toHaveTextContent('3 Sync-Dienste in Liste');
        expect(content).toHaveTextContent('Externe Community-Liste');

        fireEvent.click(screen.getByTestId('starter-sync-confirm-btn'));

        await waitFor(() => {
            expect(connectSyncFromListMock).toHaveBeenCalledWith(
                'https://verein.example/sync-list.json',
                'secret',
                false,
            );
            expect(onConnected).toHaveBeenCalledTimes(1);
        });
    });

    it('calls cancelSyncConnect, suppresses red error banner on user cancel, and renders highLoadFallback progress', async () => {
        let progressCb: ((ev: { payload: unknown }) => void) | undefined;
        listenMock.mockImplementation(async (_evName: string, cb: (ev: { payload: unknown }) => void) => {
            progressCb = cb;
            return () => {};
        });
        let rejectConnect: (err: unknown) => void = () => {};
        connectStarterSyncMock.mockReturnValue(new Promise((_r, rej) => { rejectConnect = rej; }));

        render(
            <StarterSyncConfirmModal
                isOpen={true}
                onClose={vi.fn()}
            />,
        );

        fireEvent.click(screen.getByTestId('starter-sync-confirm-btn'));
        await waitFor(() => {
            expect(screen.getByTestId('starter-sync-progress-box')).toBeInTheDocument();
        });
        expect(typeof progressCb).toBe('function');
        progressCb!({
            payload: {
                phase: 'solving_pow',
                serverHost: 'slow.example.org',
                difficultyBits: 25,
                attempt: 1,
                total: 1,
                highLoadFallback: true,
            },
        });
        expect(await screen.findByTestId('starter-sync-high-load-notice')).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('starter-sync-cancel-btn'));
        await waitFor(() => {
            expect(cancelSyncConnectMock).toHaveBeenCalledTimes(1);
        });
        rejectConnect({ code: 'error.sync.cancelled', message: 'Sync connection cancelled' });
        await waitFor(() => {
            expect(screen.queryByTestId('starter-sync-error-box')).not.toBeInTheDocument();
        });
    });
});
