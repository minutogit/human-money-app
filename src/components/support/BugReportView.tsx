// src/components/BugReportView.tsx
import React, { useState, useEffect, useCallback, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { openUrl } from '@tauri-apps/plugin-opener';
import { settingsService } from '../../services/settingsService';
import { PageLayout } from '../ui/PageLayout';
import { Card } from '../ui/Card';
import { Button } from '../ui/Button';
import { AlertBanner } from '../ui/AlertBanner';
import { Terminal, Copy, ExternalLink, Check, Loader2, Bug } from 'lucide-react';
import { logger, setFrontendDebugLogging } from '../../utils/log';
import { translateError } from '../../utils/errorHelper';
import { useCopyFeedback } from '../../hooks/useCopyFeedback';

interface BugReportViewProps {
    onBack: () => void;
}

export const BugReportView: React.FC<BugReportViewProps> = ({ onBack }) => {
    const { t } = useTranslation();
    const [logs, setLogs] = useState<string>('');
    const [isLoading, setIsLoading] = useState<boolean>(true);
    const [isLoadingDebug, setIsLoadingDebug] = useState<boolean>(true);
    const [error, setError] = useState<string>('');
    const [actionError, setActionError] = useState<string>('');
    const [debugEnabled, setDebugEnabled] = useState<boolean>(false);
    const [isTogglingDebug, setIsTogglingDebug] = useState<boolean>(false);
    const mountedRef = useRef<boolean>(true);
    const toggleSeqRef = useRef<number>(0);
    const { copied, copyText } = useCopyFeedback();

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
        };
    }, []);

    const loadLogs = useCallback(async () => {
        logger.debug("BugReportView: Fetching application logs.");
        const latestLogs = await settingsService.getLatestLogs();
        return latestLogs;
    }, []);

    useEffect(() => {
        let active = true;
        const loadLogsOnMount = async () => {
            try {
                const latestLogs = await loadLogs();
                if (active) setLogs(latestLogs);
            } catch (err) {
                if (active) {
                    logger.error('Failed to fetch logs', err);
                    setError(translateError(err, t));
                }
            } finally {
                if (active) setIsLoading(false);
            }
        };
        const loadDebugStateOnMount = async () => {
            try {
                const enabled = await settingsService.getDebugLogging();
                if (active && toggleSeqRef.current === 0 && typeof enabled === 'boolean') {
                    setDebugEnabled(enabled);
                    setFrontendDebugLogging(enabled);
                }
            } catch {
                // Non-critical: debug toggle keeps default false if status lookup fails
            } finally {
                if (active) setIsLoadingDebug(false);
            }
        };
        void loadLogsOnMount();
        void loadDebugStateOnMount();
        return () => {
            active = false;
        };
    }, [loadLogs, t]);

    const handleToggleDebug = async () => {
        if (isTogglingDebug || isLoadingDebug) return;
        const next = !debugEnabled;
        toggleSeqRef.current += 1;
        setIsTogglingDebug(true);
        setActionError('');
        try {
            const confirmed = await settingsService.setDebugLogging(next);
            const resolved = typeof confirmed === 'boolean' ? confirmed : next;
            setFrontendDebugLogging(resolved);
            if (mountedRef.current) {
                setDebugEnabled(resolved);
            }
            const latestLogs = await loadLogs().catch(() => null);
            if (mountedRef.current && typeof latestLogs === 'string') {
                setLogs(latestLogs);
            }
        } catch (err) {
            logger.error('Failed to toggle debug logging', err);
            if (mountedRef.current) {
                setActionError(translateError(err, t));
            }
        } finally {
            if (mountedRef.current) {
                setIsTogglingDebug(false);
            }
        }
    };

    const handleCopy = async () => {
        const success = await copyText(logs);
        if (!success) {
            setActionError(t('common.copyError'));
            return;
        }
        setActionError('');
    };

    const handleOpenGithub = async () => {
        setActionError('');
        try {
            await openUrl('https://github.com/minutogit/human-money-app/issues/new');
        } catch (err) {
            logger.error('Failed to open GitHub issues link', err);
            setActionError(translateError(err, t));
        }
    };

    return (
        <PageLayout
            title={t('common.bugReportTitle')}
            description={t('common.bugReportDescription')}
            onBack={onBack}
        >
            <div className="max-w-4xl mx-auto space-y-6 animate-in fade-in slide-in-from-bottom-4 duration-500 pb-10">
                {/* Privacy Warning Banner */}
                <AlertBanner variant="warning" title={t('common.bugReportWarnTitle')}>
                    {t('common.bugReportWarnDesc')}
                </AlertBanner>

                {/* Session-only Debug Diagnostics Toggle */}
                <Card className="p-4 sm:p-5">
                    <div className="flex items-start sm:items-center justify-between gap-4">
                        <div className="space-y-1">
                            <div className="flex flex-wrap items-center gap-2">
                                <Bug size={16} className="text-theme-primary shrink-0" />
                                <span className="font-bold text-sm text-theme-secondary">
                                    {t('common.bugReportDebugToggleTitle')}
                                </span>
                                {debugEnabled && (
                                    <span className="px-2 py-0.5 rounded-full text-[10px] font-bold uppercase tracking-wider bg-amber-100 text-amber-800 dark:bg-amber-900/40 dark:text-amber-200">
                                        {t('common.bugReportDebugActiveBadge')}
                                    </span>
                                )}
                            </div>
                            <p className="text-xs text-theme-light leading-relaxed">
                                {t('common.bugReportDebugToggleDesc')}
                            </p>
                        </div>
                        <button
                            type="button"
                            role="switch"
                            aria-checked={debugEnabled}
                            aria-label={t('common.bugReportDebugToggleTitle')}
                            disabled={isTogglingDebug || isLoadingDebug}
                            onClick={handleToggleDebug}
                            className={`relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent transition-colors focus:outline-none focus:ring-2 focus:ring-theme-primary/40 disabled:opacity-50 ${
                                debugEnabled
                                    ? 'bg-theme-primary'
                                    : 'bg-slate-300 dark:bg-slate-700'
                            }`}
                        >
                            <span
                                className={`pointer-events-none inline-block h-5 w-5 transform rounded-full bg-white shadow transition duration-200 ${
                                    debugEnabled ? 'translate-x-5' : 'translate-x-0'
                                }`}
                            />
                        </button>
                    </div>
                </Card>

                {/* Log Viewer Card */}
                <Card 
                    header={
                        <div className="flex items-center justify-between w-full">
                            <div className="flex items-center gap-2">
                                <Terminal size={18} className="text-theme-primary" />
                                <span className="font-black text-xs uppercase tracking-widest">{t('common.bugReportLabel')}</span>
                            </div>
                            {logs && !isLoading && !error && (
                                <Button 
                                    onClick={handleCopy} 
                                    variant={copied ? "primary" : "outline"} 
                                    className="px-4 py-2 text-xs font-black uppercase tracking-widest gap-2 flex items-center transition-all"
                                >
                                    {copied ? <Check size={14} /> : <Copy size={14} />}
                                    {copied ? t('common.copied') : t('common.bugReportCopyButton')}
                                </Button>
                            )}
                        </div>
                    }
                >
                    {isLoading ? (
                        <div className="flex flex-col items-center justify-center py-20 space-y-4">
                            <Loader2 className="w-8 h-8 text-theme-primary animate-spin" />
                            <p className="text-xs font-bold text-theme-light uppercase tracking-widest animate-pulse">{t('common.loadingLogs', 'Loading Logs...')}</p>
                        </div>
                    ) : error ? (
                        <div className="p-8 text-center space-y-2">
                            <p className="font-black text-rose-500">{t('common.bugReportErrorTitle')}</p>
                            <p className="text-xs text-theme-light">{error}</p>
                        </div>
                    ) : (
                        <div className="relative rounded-2xl border border-theme-subtle bg-slate-950 p-5 font-mono text-[11px] text-slate-300 leading-relaxed overflow-auto max-h-[350px] shadow-inner select-text max-w-full">
                            <pre className="whitespace-pre-wrap break-all">{logs || t('common.noLogsRecorded', 'No logs recorded.')}</pre>
                        </div>
                    )}
                </Card>

                {actionError && (
                    <AlertBanner variant="danger" title={t('common.error', 'Fehler')}>
                        {actionError}
                    </AlertBanner>
                )}

                {/* External Actions Card */}
                {!isLoading && !error && (
                    <div className="flex justify-center pt-4">
                        <Button
                            onClick={handleOpenGithub}
                            className="px-8 py-5 rounded-3xl shadow-premium text-lg gap-2 inline-flex items-center group transition-all"
                        >
                            <ExternalLink size={20} className="group-hover:translate-x-0.5 group-hover:-translate-y-0.5 transition-transform duration-300" />
                            {t('common.bugReportOpenIssue')}
                        </Button>
                    </div>
                )}
            </div>
        </PageLayout>
    );
};
