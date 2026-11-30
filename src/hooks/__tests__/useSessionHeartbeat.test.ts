import { renderHook, act } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useSessionHeartbeat } from '../useSessionHeartbeat';
import { authService, type SessionStatusDto } from '../../services/authService';

vi.mock('../../services/authService', () => ({
    authService: {
        refreshSessionActivity: vi.fn().mockResolvedValue(undefined),
        getSessionStatus: vi.fn(),
    },
}));

describe('useSessionHeartbeat', () => {
    const originalVisibilityDescriptor = Object.getOwnPropertyDescriptor(document, 'visibilityState');

    const setVisibilityState = (state: DocumentVisibilityState) => {
        Object.defineProperty(document, 'visibilityState', {
            configurable: true,
            get: () => state,
        });
    };

    beforeEach(() => {
        vi.clearAllMocks();
        vi.useFakeTimers();
        vi.setSystemTime(new Date(10_000));
    });

    afterEach(() => {
        vi.useRealTimers();
        if (originalVisibilityDescriptor) {
            Object.defineProperty(document, 'visibilityState', originalVisibilityDescriptor);
        } else {
            delete (document as { visibilityState?: DocumentVisibilityState }).visibilityState;
        }
    });

    it('refreshes session activity on mobile touchstart and pointerdown events with throttling', () => {
        const lastHeartbeatRef = { current: 0 };
        const onStatusSync = vi.fn();

        const { unmount } = renderHook(() =>
            useSessionHeartbeat(true, onStatusSync, lastHeartbeatRef),
        );

        act(() => {
            window.dispatchEvent(new Event('touchstart'));
        });
        expect(authService.refreshSessionActivity).toHaveBeenCalledTimes(1);

        // Within 2s throttle window -> ignored
        act(() => {
            vi.advanceTimersByTime(1000);
            window.dispatchEvent(new Event('pointerdown'));
        });
        expect(authService.refreshSessionActivity).toHaveBeenCalledTimes(1);

        // Past 2s throttle window -> pointerdown triggers refresh
        act(() => {
            vi.advanceTimersByTime(1500);
            window.dispatchEvent(new Event('pointerdown'));
        });
        expect(authService.refreshSessionActivity).toHaveBeenCalledTimes(2);

        unmount();
        act(() => {
            vi.advanceTimersByTime(5000);
            window.dispatchEvent(new Event('touchstart'));
        });
        expect(authService.refreshSessionActivity).toHaveBeenCalledTimes(2);
    });

    it('immediately checks session status when returning to visible foreground without waiting 10s', async () => {
        const expiredStatus: SessionStatusDto = {
            isUnlocked: false,
            hasCachedSession: false,
            accessMode: 'full',
            baseAccessMode: 'full',
        };
        vi.mocked(authService.getSessionStatus).mockResolvedValue(expiredStatus);

        const lastHeartbeatRef = { current: 0 };
        const onStatusSync = vi.fn();

        renderHook(() => useSessionHeartbeat(true, onStatusSync, lastHeartbeatRef));

        // Returning to hidden state must not trigger status poll
        setVisibilityState('hidden');
        await act(async () => {
            document.dispatchEvent(new Event('visibilitychange'));
        });
        expect(authService.getSessionStatus).not.toHaveBeenCalled();

        // Resuming to visible state triggers immediate session check and syncs lock state
        setVisibilityState('visible');
        await act(async () => {
            document.dispatchEvent(new Event('visibilitychange'));
        });
        expect(authService.getSessionStatus).toHaveBeenCalledTimes(1);
        expect(onStatusSync).toHaveBeenCalledTimes(1);
        expect(onStatusSync).toHaveBeenCalledWith(expiredStatus);
    });
});
