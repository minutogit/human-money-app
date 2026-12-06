// src/hooks/useIntegrityCheck.ts
import { useState, useCallback, useRef } from 'react';
import { integrityService } from '../services/integrityService';
import { logger } from '../utils/log';
import { stringifyError } from '../utils/errorHelper';
import { IntegrityReport } from '../types';

export interface UseIntegrityCheckOptions {
    getSessionGen?: () => number;
}

export function useIntegrityCheck(hookOptions?: UseIntegrityCheckOptions) {
    const [integrityReport, setIntegrityReport] = useState<IntegrityReport | null>(null);
    const getSessionGenRef = useRef(hookOptions?.getSessionGen);
    getSessionGenRef.current = hookOptions?.getSessionGen;

    const resetIntegrity = useCallback(() => {
        setIntegrityReport(null);
    }, []);

    const checkIntegrity = useCallback(async () => {
        const expectedGen = getSessionGenRef.current?.();
        const isCurrent = () =>
            expectedGen === undefined || getSessionGenRef.current?.() === expectedGen;
        try {
            const report = await integrityService.checkIntegrity();
            if (!isCurrent()) return;
            setIntegrityReport(report);
            if (report.type !== 'valid') {
                logger.warn(`Integrity issue detected: ${report.type}`);
            }
        } catch (e) {
            logger.error(`Failed to check integrity: ${stringifyError(e)}`);
        }
    }, []);

    return { integrityReport, checkIntegrity, setIntegrityReport, resetIntegrity };
}
