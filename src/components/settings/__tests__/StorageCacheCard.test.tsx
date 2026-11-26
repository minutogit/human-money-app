// src/components/settings/__tests__/StorageCacheCard.test.tsx
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { StorageCacheCard } from '../StorageCacheCard';
import { settingsService } from '../../../services/settingsService';
import { APP_EVENTS } from '../../../utils/appEvents';

let mockAccessMode: 'full' | 'dailyPay' = 'full';
const mockProtectAction = vi.fn(
    async <T,>(cb: (pw: string | null) => Promise<T>): Promise<T | void> => cb('pw-secret'),
);

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (key: string, opts?: Record<string, unknown>) =>
            opts && typeof opts.count !== 'undefined' ? `${key}:${opts.count}` : key,
    }),
}));

vi.mock('../../../context/SessionContext', () => ({
    useOptionalSession: () => ({
        accessMode: mockAccessMode,
        protectAction: mockProtectAction,
    }),
}));

vi.mock('../../../services/settingsService', () => ({
    settingsService: {
        getStorageUsageSummary: vi.fn(),
        clearLocalCache: vi.fn(),
    },
}));

describe('StorageCacheCard', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mockAccessMode = 'full';
    });

    it('renders sealed and cache storage metrics and clears cache on click', async () => {
        const getSummary = vi
            .mocked(settingsService.getStorageUsageSummary)
            .mockResolvedValueOnce({
                sealedBytes: 2048,
                sealedFileCount: 12,
                deviceStateBytes: 512,
                cacheBytes: 5 * 1024 * 1024,
                cacheFileCount: 8,
            })
            .mockResolvedValueOnce({
                sealedBytes: 2048,
                sealedFileCount: 12,
                deviceStateBytes: 512,
                cacheBytes: 0,
                cacheFileCount: 0,
            });
        const clearCache = vi.mocked(settingsService.clearLocalCache).mockResolvedValueOnce(8);
        const onCardUpdated = vi.fn();
        window.addEventListener(APP_EVENTS.MARKET_CARD_UPDATED, onCardUpdated);

        render(<StorageCacheCard />);

        await waitFor(() => {
            expect(screen.getByTestId('storage-sealed-bytes')).toHaveTextContent('2.00 KB');
            expect(screen.getByTestId('storage-cache-bytes')).toHaveTextContent('5.00 MB');
        });

        const clearBtn = screen.getByTestId('clear-local-cache-btn');
        fireEvent.click(clearBtn);

        await waitFor(() => {
            expect(clearCache).toHaveBeenCalledWith('pw-secret');
            expect(getSummary).toHaveBeenCalledTimes(2);
            expect(screen.getByTestId('storage-cache-bytes')).toHaveTextContent('0 B');
            expect(screen.getByRole('status')).toHaveTextContent('settings.storageCacheCleared:8');
            expect(onCardUpdated).toHaveBeenCalled();
        });

        window.removeEventListener(APP_EVENTS.MARKET_CARD_UPDATED, onCardUpdated);
    });

    it('does not show success status when protectAction is cancelled and renders errors cleanly', async () => {
        vi.mocked(settingsService.getStorageUsageSummary).mockResolvedValueOnce({
            sealedBytes: 1024,
            sealedFileCount: 5,
            deviceStateBytes: 256,
            cacheBytes: 4096,
            cacheFileCount: 2,
        });
        mockProtectAction.mockResolvedValueOnce(undefined);

        render(<StorageCacheCard />);

        await waitFor(() => {
            expect(screen.getByTestId('storage-cache-bytes')).toHaveTextContent('4.00 KB');
        });

        fireEvent.click(screen.getByTestId('clear-local-cache-btn'));
        await waitFor(() => {
            expect(mockProtectAction).toHaveBeenCalledTimes(1);
        });
        expect(screen.queryByRole('status')).toBeNull();
        expect(screen.queryByRole('alert')).toBeNull();

        mockProtectAction.mockRejectedValueOnce(new Error('clear failed'));
        fireEvent.click(screen.getByTestId('clear-local-cache-btn'));
        await waitFor(() => {
            expect(screen.getByRole('alert')).toHaveTextContent(
                'settings.storageCacheClearFailed',
            );
        });
    });
});
