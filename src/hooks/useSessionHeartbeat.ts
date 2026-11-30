// src/hooks/useSessionHeartbeat.ts
import { useEffect, useRef } from 'react';
import { authService, SessionStatusDto } from '../services/authService';
import { logger } from '../utils/log';
import { stringifyError } from '../utils/errorHelper';

export function useSessionHeartbeat(
    hasCachedSession: boolean,
    onStatusSync: (status: SessionStatusDto) => void,
    lastHeartbeatRef: React.MutableRefObject<number>,
    getSessionGen?: () => number
) {
    const hasCachedSessionRef = useRef(hasCachedSession);
    const getSessionGenRef = useRef(getSessionGen);
    getSessionGenRef.current = getSessionGen;

    // Sync Ref
    useEffect(() => {
        hasCachedSessionRef.current = hasCachedSession;
    }, [hasCachedSession]);

    // Global Activity Listener
    useEffect(() => {
        const handleActivity = () => {
            if (hasCachedSessionRef.current) {
                const now = Date.now();
                if (now - lastHeartbeatRef.current > 2000) {
                    lastHeartbeatRef.current = now;
                    authService.refreshSessionActivity().catch((e) => logger.warn(`Heartbeat failed: ${stringifyError(e)}`));
                }
            }
        };

        window.addEventListener('mousemove', handleActivity);
        window.addEventListener('keydown', handleActivity);
        window.addEventListener('click', handleActivity);
        window.addEventListener('touchstart', handleActivity, { passive: true });
        window.addEventListener('pointerdown', handleActivity, { passive: true });

        return () => {
            window.removeEventListener('mousemove', handleActivity);
            window.removeEventListener('keydown', handleActivity);
            window.removeEventListener('click', handleActivity);
            window.removeEventListener('touchstart', handleActivity);
            window.removeEventListener('pointerdown', handleActivity);
        };
    }, [lastHeartbeatRef]);

    // Polling for Session Status + immediate refresh when returning from mobile background
    useEffect(() => {
        const checkStatus = async () => {
            if (hasCachedSessionRef.current) {
                const expectedGen = getSessionGenRef.current?.();
                try {
                    const status = await authService.getSessionStatus();
                    if (
                        expectedGen !== undefined &&
                        getSessionGenRef.current?.() !== expectedGen
                    ) {
                        return;
                    }
                    if (!status.hasCachedSession) {
                        logger.info("Session background check: Session expired.");
                        onStatusSync(status);
                    }
                } catch (e) {
                    logger.error(`Session check failed: ${stringifyError(e)}`);
                }
            }
        };

        const handleVisibilityChange = () => {
            if (document.visibilityState === 'visible') {
                void checkStatus();
            }
        };

        const interval = setInterval(checkStatus, 10000);
        document.addEventListener('visibilitychange', handleVisibilityChange);
        return () => {
            clearInterval(interval);
            document.removeEventListener('visibilitychange', handleVisibilityChange);
        };
    }, [onStatusSync]);
}
