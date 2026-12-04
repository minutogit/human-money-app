import React, { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { listen } from '@tauri-apps/api/event';
import { Shield, AlertTriangle, RefreshCw, ListFilter, CheckCircle2 } from 'lucide-react';
import { marketService } from '../../../services/marketService';
import { useOptionalSession } from '../../../context/SessionContext';
import {
    FrontendPublicSyncInfo,
    FrontendSyncConnectProgressEvent,
} from '../../../types/market';
import { translateError } from '../../../utils/errorHelper';
import { notifySyncStatusUpdated } from '../../../utils/syncEvents';
import { Button } from '../../ui/Button';
import { ModalShell } from '../../ui/ModalShell';

export interface SyncListConnectTarget {
    listUrl: string;
    title?: string | null;
    serverCount: number;
    verifiedManifest: boolean;
}

export interface StarterSyncConfirmModalProps {
    isOpen: boolean;
    onClose: () => void;
    onConnected?: (info: FrontendPublicSyncInfo) => Promise<void> | void;
    excludeUrls?: string[];
    listMode?: SyncListConnectTarget | null;
}

export const StarterSyncConfirmModal: React.FC<StarterSyncConfirmModalProps> = ({
    isOpen,
    onClose,
    onConnected,
    excludeUrls,
    listMode = null,
}) => {
    const { t } = useTranslation();
    const session = useOptionalSession();
    const [isConnecting, setIsConnecting] = useState(false);
    const [progress, setProgress] = useState<FrontendSyncConnectProgressEvent | null>(null);
    const [errorMsg, setErrorMsg] = useState<string | null>(null);
    const mountedRef = useRef(true);
    const attemptIdRef = useRef(0);
    const userCancelledRef = useRef(false);

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
        };
    }, []);

    useEffect(() => {
        if (!isOpen) {
            attemptIdRef.current += 1;
            userCancelledRef.current = false;
            setIsConnecting(false);
            setProgress(null);
            setErrorMsg(null);
            return;
        }
    }, [isOpen]);

    useEffect(() => {
        if (!isOpen || !isConnecting) {
            return;
        }
        let cancelled = false;
        let unlistenFn: (() => void) | undefined;
        Promise.resolve(
            listen<FrontendSyncConnectProgressEvent>('humoco://sync-connect-progress', (event) => {
                if (!cancelled && event.payload) {
                    setProgress(event.payload);
                }
            }),
        )
            .then((unlisten) => {
                if (typeof unlisten === 'function') {
                    if (cancelled) {
                        unlisten();
                    } else {
                        unlistenFn = unlisten;
                    }
                }
            })
            .catch(() => {
                // Non-Tauri test environments may not provide an event bridge
            });

        return () => {
            cancelled = true;
            if (unlistenFn) {
                unlistenFn();
            }
        };
    }, [isOpen, isConnecting]);

    const handleConfirmConnect = async () => {
        if (isConnecting) return;
        const myAttemptId = ++attemptIdRef.current;
        userCancelledRef.current = false;
        setErrorMsg(null);
        setProgress(null);
        setIsConnecting(true);

        try {
            const connected = session?.protectAction
                ? await session.protectAction(
                      async (pwd) =>
                          listMode
                              ? await marketService.connectSyncFromList(
                                    listMode.listUrl,
                                    pwd || undefined,
                                    false,
                                )
                              : await marketService.connectStarterSync(
                                    pwd || undefined,
                                    excludeUrls,
                                ),
                      { requireFullAccess: true },
                  )
                : listMode
                  ? await marketService.connectSyncFromList(listMode.listUrl, undefined, false)
                  : await marketService.connectStarterSync(undefined, excludeUrls);

            if (!mountedRef.current || attemptIdRef.current !== myAttemptId || userCancelledRef.current) {
                return;
            }
            if (!connected) {
                setIsConnecting(false);
                return;
            }
            notifySyncStatusUpdated();
            if (onConnected) {
                await onConnected(connected);
            }
            if (!mountedRef.current || attemptIdRef.current !== myAttemptId) {
                return;
            }
            setIsConnecting(false);
            onClose();
        } catch (err) {
            if (!mountedRef.current || attemptIdRef.current !== myAttemptId) {
                return;
            }
            setIsConnecting(false);
            if (!userCancelledRef.current) {
                setErrorMsg(translateError(err, t));
            }
        }
    };

    const handleCancel = async () => {
        if (isConnecting) {
            userCancelledRef.current = true;
            attemptIdRef.current += 1;
            try {
                await marketService.cancelSyncConnect();
            } catch {
                // Best-effort cancellation request
            }
            if (!mountedRef.current) return;
            setIsConnecting(false);
            setProgress(null);
            return;
        }
        onClose();
    };

    const progressPhaseText = (() => {
        if (!progress) {
            return t('settings.starterSyncModal.connectingGeneric', 'Verbindung wird hergestellt …');
        }
        const host = progress.serverHost || '';
        if (progress.phase === 'solving_pow') {
            return t('settings.starterSyncModal.progressSolvingPow', {
                host,
                defaultValue: 'Berechne Registrierungs-Aufgabe für {{host}} …',
            });
        }
        if (progress.phase === 'registering') {
            return t('settings.starterSyncModal.progressRegistering', {
                host,
                defaultValue: 'Schließe Registrierung auf {{host}} ab …',
            });
        }
        return t('settings.starterSyncModal.progressProbing', {
            host,
            attempt: progress.attempt,
            total: progress.total,
            defaultValue: 'Prüfe Sync-Dienst {{attempt}} von {{total}} ({{host}}) …',
        });
    })();

    const title = listMode
        ? t('settings.syncListConfirmModal.title', 'Sync-Liste verbinden?')
        : t('settings.starterSyncModal.title', 'Öffentlichen Starthilfe-Sync nutzen?');

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={isConnecting ? undefined : onClose}
            closeOnEscape={!isConnecting}
            closeOnBackdrop={!isConnecting}
            maxWidth="lg"
            title={
                <span className="flex items-center gap-2">
                    {listMode ? (
                        <ListFilter size={18} className="text-theme-primary shrink-0" />
                    ) : (
                        <Shield size={18} className="text-amber-600 shrink-0" />
                    )}
                    <span>{title}</span>
                </span>
            }
            footer={
                <div className="flex items-center justify-end gap-2">
                    <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => void handleCancel()}
                        data-testid="starter-sync-cancel-btn"
                    >
                        {t('common.cancel', 'Abbrechen')}
                    </Button>
                    {!isConnecting && (
                        <Button
                            type="button"
                            variant="primary"
                            size="sm"
                            onClick={() => void handleConfirmConnect()}
                            data-testid="starter-sync-confirm-btn"
                        >
                            {listMode
                                ? t('settings.syncListConfirmModal.confirm', 'Zufälligen Sync-Dienst verbinden')
                                : t('settings.starterSyncModal.confirm', 'Verstanden & verbinden')}
                        </Button>
                    )}
                </div>
            }
        >
            <div className="space-y-4 text-sm text-theme-secondary">
                {listMode ? (
                    <div className="space-y-3" data-testid="sync-list-confirm-content">
                        <p className="text-xs leading-relaxed">
                            {t(
                                'settings.syncListConfirmModal.intro',
                                'Die App wählt zufällig einen passenden öffentlichen Sync-Dienst aus dieser Liste aus und verbindet dich automatisch. Deine Daten bleiben dabei immer vollständig Ende-zu-Ende-verschlüsselt.',
                            )}
                        </p>
                        <div className="p-3 rounded-xl border border-theme-subtle bg-theme-surface/50 space-y-1.5 text-xs">
                            {listMode.title && (
                                <div className="font-semibold text-theme-primary">{listMode.title}</div>
                            )}
                            <div className="font-mono text-[11px] break-all text-theme-muted">
                                {listMode.listUrl}
                            </div>
                            <div className="flex flex-wrap items-center gap-2 pt-1">
                                <span className="px-2 py-0.5 rounded-full bg-white border border-theme-subtle font-medium">
                                    {t('settings.syncListConfirmModal.serverCount', {
                                        count: listMode.serverCount,
                                        defaultValue: '{{count}} Sync-Dienste in Liste',
                                    })}
                                </span>
                                <span
                                    className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full border font-medium ${
                                        listMode.verifiedManifest
                                            ? 'bg-emerald-50 border-emerald-200 text-emerald-800'
                                            : 'bg-amber-50 border-amber-200 text-amber-900'
                                    }`}
                                >
                                    {listMode.verifiedManifest ? (
                                        <>
                                            <CheckCircle2 size={12} />
                                            <span>
                                                {t(
                                                    'settings.syncListConfirmModal.verifiedBadge',
                                                    'Signiertes Release-Manifest',
                                                )}
                                            </span>
                                        </>
                                    ) : (
                                        <span>
                                            {t(
                                                'settings.syncListConfirmModal.communityBadge',
                                                'Externe Community-Liste',
                                            )}
                                        </span>
                                    )}
                                </span>
                            </div>
                        </div>
                    </div>
                ) : (
                    <div className="space-y-3" data-testid="starter-sync-confirm-content">
                        <p className="text-xs leading-relaxed">
                            {t(
                                'settings.starterSyncModal.intro',
                                'Für einen schnellen Einstieg kannst du dich kostenlos mit einem öffentlichen Starthilfe-Dienst verbinden. Deine Daten bleiben dabei immer vollständig verschlüsselt – der Betreiber kann nichts mitlesen.',
                            )}
                        </p>
                        <div className="p-3.5 rounded-xl border border-amber-200 bg-amber-50/70 space-y-2 text-xs text-amber-950">
                            <div className="font-bold">
                                {t('settings.starterSyncModal.notesHeading', 'Wichtige Hinweise vorab:')}
                            </div>
                            <ul className="list-disc pl-4 space-y-2 leading-relaxed">
                                <li>
                                    <strong>
                                        {t(
                                            'settings.starterSyncModal.instabilityTitle',
                                            'Instabil & nur vorübergehend:',
                                        )}
                                    </strong>{' '}
                                    {t(
                                        'settings.starterSyncModal.instabilityBody',
                                        'Öffentliche Dienste können jederzeit wechseln, ausfallen oder abgeschaltet werden. Der Speicher ist knapp, und Daten sowie Backups werden nach 90 Tagen ohne Nutzung automatisch gelöscht.',
                                    )}
                                </li>
                                <li>
                                    <strong>
                                        {t(
                                            'settings.starterSyncModal.unknownOperatorTitle',
                                            'Unbekannte Betreiber:',
                                        )}
                                    </strong>{' '}
                                    {t(
                                        'settings.starterSyncModal.unknownOperatorBody',
                                        'Du kennst die Betreiber fremder öffentlicher Dienste nicht – das kann im Alltag zu Problemen führen (z. B. unerwartete Ausfälle oder verlorene Online-Backups).',
                                    )}
                                </li>
                                <li>
                                    <strong>
                                        {t(
                                            'settings.starterSyncModal.communityRecTitle',
                                            'Dringende Empfehlung – Gemeinschaftsserver nutzen:',
                                        )}
                                    </strong>{' '}
                                    {t(
                                        'settings.starterSyncModal.communityRecBody',
                                        'Besorge dir möglichst bald einen Sync-Dienst über Freunde, deinen Verein oder eine lokale Gruppe. Solche Gemeinschaftsserver sind auf einfachem Webspace sehr leicht eingerichtet – und du musst das nicht selbst können: Frag einfach jemanden im Bekanntenkreis, der sich ein bisschen mit Webseiten auskennt. Sobald du solche Dienste nutzt, löst die App die Starthilfe ganz automatisch ab.',
                                    )}
                                </li>
                            </ul>
                        </div>
                    </div>
                )}

                {isConnecting && (
                    <div
                        className="p-3 rounded-xl border border-theme-primary/30 bg-theme-surface space-y-1.5 text-xs"
                        data-testid="starter-sync-progress-box"
                    >
                        <div className="flex items-center gap-2 font-medium text-theme-primary">
                            <RefreshCw size={14} className="animate-spin shrink-0" />
                            <span>{progressPhaseText}</span>
                        </div>
                        {progress?.highLoadFallback && (
                            <p
                                className="text-amber-800 font-medium pl-5"
                                data-testid="starter-sync-high-load-notice"
                            >
                                {t(
                                    'settings.starterSyncModal.highLoadNotice',
                                    'Dienst stark ausgelastet, Einrichtung dauert etwas länger …',
                                )}
                            </p>
                        )}
                    </div>
                )}

                {errorMsg && (
                    <div
                        className="p-3 rounded-xl border border-rose-200 bg-rose-50 text-rose-800 text-xs flex items-start gap-2"
                        data-testid="starter-sync-error-box"
                    >
                        <AlertTriangle size={15} className="shrink-0 mt-0.5" />
                        <span>{errorMsg}</span>
                    </div>
                )}
            </div>
        </ModalShell>
    );
};
