// src/components/TransferSuccessView.tsx
import { useState, useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { revealItemInDir } from '@tauri-apps/plugin-opener';
import { logger } from '../../utils/log';
import { Button } from '../ui/Button';
import { ConfirmationModal } from '../ui/ConfirmationModal';
import { Advanced } from '../ui/Advanced';
import { AdvancedDisclosure } from '../ui/AdvancedDisclosure';
import { TechId, formatShortFingerprint } from '../ui/TechId';
import { AppConfigDto, IntentDispatchObservation } from '../../types';
import { canRevealInDir, saveBytesToFile } from '../../utils/fileIo';
import { useSession } from '../../context/SessionContext';
import { settingsService } from '../../services/settingsService';
import { postService } from '../../services/postService';
import { marketService } from '../../services/marketService';
import { useContactResolver } from '../../hooks/useContactResolver';
import { 
    Download, 
    Share2, 
    ShieldCheck, 
    User,
    ArrowUpRight,
    FolderOpen,
    CheckCircle2,
    AlertTriangle,
    RefreshCw,
    UploadCloud
} from 'lucide-react';
import { buildTransferFilename, findContactByDid } from '../../utils/userIdHelper';
import { hasTransferSyncCapability } from '../../utils/syncCapability';
import { stringifyError, translateError } from '../../utils/errorHelper';

interface TransferSuccessViewProps {
    bundleData: number[];
    recipientId: string;
    summary: string;
    l2Dispatch?: IntentDispatchObservation[];
    bundleId?: string;
    initialDepositedTo?: number;
    initialRecipientDepositedTo?: number;
    depositError?: string;
    onDone: () => void;
}

export function TransferSuccessView({
    bundleData,
    recipientId,
    summary,
    l2Dispatch,
    bundleId,
    initialDepositedTo = 0,
    initialRecipientDepositedTo,
    depositError,
    onDone
}: TransferSuccessViewProps) {
    const { t } = useTranslation();
    const { protectAction } = useSession();
    const [feedback, setFeedback] = useState('');
    const [isSaving, setIsSaving] = useState(false);
    const [savedFilePath, setSavedFilePath] = useState<string | null>(null);
    const [hasExportedFile, setHasExportedFile] = useState(false);
    const [confirmUnsavedClose, setConfirmUnsavedClose] = useState(false);
    const [config, setConfig] = useState<AppConfigDto | null>(null);
    const [hasOwnSync, setHasOwnSync] = useState(false);

    // Dual-Delivery post state (§6.3): only recipientDepositedTo > 0 means recipient inbox actually received it
    const [depositedTo, setDepositedTo] = useState<number>(initialDepositedTo);
    const [recipientDeliveredTo, setRecipientDeliveredTo] = useState<number>(
        initialRecipientDepositedTo !== undefined ? initialRecipientDepositedTo : initialDepositedTo
    );
    const [isRedepositing, setIsRedepositing] = useState(false);
    const [redepositError, setRedepositError] = useState<string | null>(depositError || null);

    const { resolveIdentity, contacts } = useContactResolver();
    const resolvedRecipientName = resolveIdentity(recipientId);
    const hasResolvedRecipientName =
        Boolean(recipientId) &&
        resolvedRecipientName !== t('contacts.unknownPerson', 'Unbekannte Person') &&
        resolvedRecipientName !== 'Unknown Sender';
    const safeRecipientDisplayName = hasResolvedRecipientName
        ? resolvedRecipientName
        : formatShortFingerprint(recipientId);

    const recipientContact = findContactByDid(contacts, recipientId);
    const canUseSync = hasTransferSyncCapability(config, recipientContact, hasOwnSync);
    const showPendingSyncCard = Boolean(
        bundleId && (canUseSync || Boolean(redepositError) || depositedTo > 0),
    );

    const isSyncedToRecipient = recipientDeliveredTo > 0;
    const isOwnCopyOnly = recipientDeliveredTo === 0 && depositedTo > 0 && !redepositError;

    const heroDescription = isSyncedToRecipient
        ? t('transfer.success.descriptionDelivered')
        : isOwnCopyOnly
          ? t('transfer.success.descriptionOwnCopyOnly')
          : t('transfer.success.description');

    useEffect(() => {
        let active = true;
        async function fetchConfig() {
            try {
                const [currentConfig, syncOverview] = await Promise.all([
                    settingsService.getConfig().catch(() => null),
                    typeof marketService?.getSyncOverviewStatus === 'function'
                        ? Promise.resolve(marketService.getSyncOverviewStatus()).catch(() => null)
                        : Promise.resolve(null),
                ]);
                if (!active) return;
                setConfig(currentConfig);
                setHasOwnSync(Boolean(syncOverview?.hasOwnSync));
            } catch (e) {
                void logger.error("Failed to load config in TransferSuccessView", e);
            }
        }
        fetchConfig();
        return () => { active = false; };
    }, []);

    // SST-V4 Invariant: Retry ONLY calls depositTransferToPost(bundleId), NEVER create_transfer_bundle!
    const handleRetryDeposit = async () => {
        if (!bundleId) return;
        setIsRedepositing(true);
        setRedepositError(null);
        try {
            const res = await protectAction(async (password) => {
                return await postService.depositTransferToPost(bundleId, password || undefined);
            });
            if (res) {
                setDepositedTo(res.depositedTo);
                const nextRecipientDelivered =
                    res.recipientDepositedTo !== undefined ? res.recipientDepositedTo : res.depositedTo;
                setRecipientDeliveredTo(nextRecipientDelivered);
                if (nextRecipientDelivered > 0) {
                    setFeedback(t('transfer.depositedInPostSuccess'));
                } else if (res.depositedTo > 0) {
                    setFeedback(
                        t(
                            'history.redepositOwnCopyOnly',
                            'Nur als eigene Kopie gesichert – Empfänger hat keinen aktiven Sync-Dienst.',
                        ),
                    );
                }
                if (res.errors && res.errors.length > 0) {
                    setRedepositError(res.errors.map((e) => translateError(e, t)).join('; '));
                }
            }
        } catch (e) {
            setRedepositError(translateError(e, t));
        } finally {
            setIsRedepositing(false);
        }
    };

    async function handleSaveFile() {
        setIsSaving(true);
        setFeedback('');

        try {
            const suggestedFilename = buildTransferFilename(recipientId, new Date(), bundleId);

            const saved = await saveBytesToFile(bundleData, {
                defaultFilename: suggestedFilename,
                filters: [{
                    name: t('transfer.success.fileFilter'),
                    extensions: ['transfer']
                }],
                uiPreferences: config?.uiPreferences,
                protectAction,
            });

            if (saved) {
                setHasExportedFile(true);
                if (saved.path) {
                    setSavedFilePath(saved.path);
                    logger.info("Successfully saved transfer bundle.");
                    if (config) {
                        settingsService.getConfig().then(setConfig).catch(() => {});
                    }
                }
                setFeedback(t('transfer.success.synced'));
            }
        } catch (e) {
            setFeedback(translateError(e, t));
        } finally {
            setIsSaving(false);
        }
    }

    const handoverContent = (
        <div className="space-y-4 w-full flex flex-col items-center">
            <div className="w-full p-5 bg-blue-50/50 border border-blue-100 rounded-3xl flex items-start gap-4 text-left">
                <div className="p-2 bg-white rounded-xl shadow-sm text-blue-500">
                    <Share2 size={20} />
                </div>
                <div className="space-y-1">
                    <h4 className="text-xs font-black text-blue-900 uppercase tracking-widest">
                        {isSyncedToRecipient
                            ? t('transfer.success.optionalFileTitle')
                            : t('transfer.success.nextStep')}
                    </h4>
                    <p className="text-xs text-blue-800/80 font-medium leading-relaxed">
                        {isSyncedToRecipient
                            ? t('transfer.success.optionalFileDesc')
                            : t('transfer.success.nextStepDesc')}
                    </p>
                </div>
            </div>

            <Button
                size="lg"
                onClick={handleSaveFile}
                disabled={isSaving}
                data-testid="save-transfer-file-button"
                className="w-full max-w-sm py-4 rounded-3xl shadow-premium-lg text-base font-bold gap-2"
            >
                {isSaving ? <Download className="animate-bounce" size={20} /> : <Download size={20} />}
                {isSaving ? t('transfer.success.savingFile') : t('transfer.success.saveFile')}
            </Button>

            {canRevealInDir(savedFilePath) && (
                <Button
                    variant="secondary"
                    onClick={() => {
                        revealItemInDir(savedFilePath).catch((err) => {
                            logger.error(`Failed to reveal item in dir: ${stringifyError(err)}`);
                        });
                    }}
                    className="w-full max-w-sm py-3 rounded-2xl text-xs font-bold gap-2 animate-in fade-in duration-200"
                >
                    <FolderOpen size={16} />
                    {t('transfer.success.revealInFolder')}
                </Button>
            )}
        </div>
    );

    return (
        <div className="flex flex-col items-center justify-center min-h-[80vh] py-12 px-4 animate-in fade-in zoom-in-95 duration-500">
            <div className="w-full max-w-xl space-y-8">
                {/* Status Hero */}
                <div className="text-center space-y-4">
                    <div className="relative inline-block">
                        <div className="p-6 rounded-[32px] bg-emerald-500 text-white shadow-premium-lg animate-bounce-subtle">
                            <ArrowUpRight size={64} />
                        </div>
                        <div className="absolute -bottom-2 -right-2 bg-white p-1.5 rounded-full shadow-md">
                            <div className="bg-emerald-500 w-4 h-4 rounded-full border-2 border-white"></div>
                        </div>
                    </div>
                    <div className="space-y-1">
                        {isSyncedToRecipient ? (
                            <h1 data-testid="delivered-to-heading" className="text-3xl font-black text-theme-primary tracking-tight">
                                {t('transfer.success.deliveredTo', { name: safeRecipientDisplayName })}
                            </h1>
                        ) : (
                            <h1 className="text-3xl font-black text-theme-primary tracking-tight">{t('transfer.success.title')}</h1>
                        )}
                        <p data-testid="transfer-hero-subtitle" className="text-theme-light font-medium">{heroDescription}</p>
                    </div>
                </div>

                {/* Transfer Info Card */}
                <div className="bg-white border border-theme-subtle rounded-[40px] p-8 shadow-premium space-y-8">
                    {/* Amount Hero */}
                    <div className="text-center space-y-2">
                        <span className="text-[10px] font-black uppercase tracking-[0.2em] text-theme-light">{t('transfer.success.totalAmount')}</span>
                        <div className="text-4xl font-black text-theme-primary tracking-tighter">
                            {summary}
                        </div>
                    </div>

                    <div className="space-y-4">
                        <div className="space-y-2">
                            <span className="text-[9px] font-black uppercase tracking-widest text-theme-light flex items-center gap-1.5 px-1">
                                <User size={10} /> {t('transfer.confirmRecipient')}
                            </span>
                            <div className="p-4 bg-theme-subtle/10 rounded-2xl border border-theme-subtle/20 space-y-1.5">
                                <p className="text-sm font-bold text-theme-secondary">
                                    {resolvedRecipientName}
                                </p>
                                <Advanced>
                                    <TechId value={recipientId} kind="did" />
                                </Advanced>
                            </div>
                        </div>

                        {/* Dual-Delivery Post Sync Status (§6.3) */}
                        {isSyncedToRecipient ? (
                            <div data-testid="post-deposit-success-card" className="p-5 bg-emerald-50/80 border border-emerald-200 rounded-3xl space-y-2">
                                <div className="flex items-center gap-2 text-emerald-800 font-bold text-sm">
                                    <CheckCircle2 size={18} className="text-emerald-600 shrink-0" />
                                    <span>{t('transfer.depositedInPostSuccess')}</span>
                                </div>
                                <p className="text-xs text-emerald-700 font-medium leading-relaxed">
                                    {t('transfer.depositedInPostDesc', { count: recipientDeliveredTo })}
                                </p>
                                {redepositError && (
                                    <p className="text-xs text-amber-800 font-medium leading-relaxed">
                                        {t('transfer.depositedPartialWarning', { details: redepositError })}
                                    </p>
                                )}
                            </div>
                        ) : showPendingSyncCard ? (
                            <div data-testid="post-deposit-retry-card" className="p-5 bg-amber-50/80 border border-amber-200 rounded-3xl space-y-3">
                                <div className="flex items-center gap-2 text-amber-900 font-bold text-sm">
                                    <AlertTriangle size={18} className="text-amber-600 shrink-0" />
                                    <span>
                                        {isOwnCopyOnly
                                            ? t('transfer.depositOwnCopyOnlyTitle')
                                            : t('transfer.depositPendingTitle')}
                                    </span>
                                </div>
                                <p className="text-xs text-amber-800/80 font-medium leading-relaxed">
                                    {redepositError ||
                                        (isOwnCopyOnly
                                            ? t('transfer.depositOwnCopyOnlyDesc')
                                            : t('transfer.depositPendingDesc'))}
                                </p>
                                <Button
                                    variant="outline"
                                    size="sm"
                                    disabled={isRedepositing}
                                    onClick={handleRetryDeposit}
                                    data-testid="retry-deposit-button"
                                    className="w-full text-xs font-bold gap-2 border-amber-300 text-amber-900 hover:bg-amber-100/50"
                                >
                                    {isRedepositing ? <RefreshCw size={14} className="animate-spin" /> : <UploadCloud size={14} />}
                                    {isRedepositing ? t('transfer.depositing') : t('transfer.retryDepositButton')}
                                </Button>
                            </div>
                        ) : null}

                        <Advanced>
                            {l2Dispatch && l2Dispatch.length > 0 && (() => {
                                const isAnyDispatched = l2Dispatch.some(obs => obs.httpStatus === 200 || obs.httpStatus === 201);

                                if (isAnyDispatched) {
                                    return (
                                        <div className="p-5 bg-emerald-50/60 border border-emerald-200 rounded-3xl space-y-3">
                                            <div className="flex items-center justify-between">
                                                <span className="text-[10px] font-black uppercase tracking-widest text-emerald-900 flex items-center gap-1.5">
                                                    <ShieldCheck size={14} className="text-emerald-600" />
                                                    {t('transfer.l2DispatchedTitle')}
                                                </span>
                                                <span className="text-[9px] font-bold px-2 py-0.5 rounded-full bg-emerald-100 text-emerald-800">
                                                    {l2Dispatch.length} {l2Dispatch.length === 1 ? t('transfer.l2ProtectionEntry') : t('transfer.l2ProtectionEntries')}
                                                </span>
                                            </div>
                                            <p className="text-xs text-emerald-900/80 font-medium leading-relaxed">
                                                {t('transfer.l2DispatchedDesc')}
                                            </p>
                                            <div className="space-y-1.5 pt-1">
                                                {l2Dispatch.map((obs, idx) => (
                                                    <div key={`${obs.localInstanceId}-${idx}`} className="flex items-center justify-between text-xs p-2.5 bg-white/80 rounded-xl border border-emerald-100">
                                                        <span className="font-mono text-[11px] text-theme-light truncate max-w-[220px]" title={obs.localInstanceId}>
                                                            {obs.localInstanceId.slice(0, 16)}...
                                                        </span>
                                                        <span className={`text-[10px] font-bold px-2 py-0.5 rounded ${obs.httpStatus && obs.httpStatus >= 200 && obs.httpStatus < 300 ? 'bg-emerald-100 text-emerald-800' : 'bg-amber-100 text-amber-800'}`}>
                                                            {obs.httpStatus ? `HTTP ${obs.httpStatus}` : obs.status}
                                                        </span>
                                                    </div>
                                                ))}
                                            </div>
                                            <p className="text-[10px] text-theme-light/70 italic border-t border-emerald-200/60 pt-2">
                                                {t('transfer.l2TransportDisclaimer')}
                                            </p>
                                        </div>
                                    );
                                }

                                return (
                                    <div className="p-5 bg-slate-50 border border-slate-200 rounded-3xl space-y-3">
                                        <div className="flex items-center justify-between">
                                            <span className="text-[10px] font-black uppercase tracking-widest text-theme-secondary flex items-center gap-1.5">
                                                <ShieldCheck size={14} className="text-theme-primary" />
                                                {t('transfer.l2PreparedOfflineTitle')}
                                            </span>
                                            <span className="text-[9px] font-bold px-2 py-0.5 rounded-full bg-slate-200 text-slate-700">
                                                {l2Dispatch.length} {l2Dispatch.length === 1 ? t('transfer.l2ProtectionEntry') : t('transfer.l2ProtectionEntries')}
                                            </span>
                                        </div>
                                        <p className="text-xs text-theme-light font-medium leading-relaxed">
                                            {t('transfer.l2PreparedOfflineDesc')}
                                        </p>
                                        <div className="space-y-1.5 pt-1">
                                            {l2Dispatch.map((obs, idx) => (
                                                <div key={`${obs.localInstanceId}-${idx}`} className="flex items-center justify-between text-xs p-2.5 bg-white rounded-xl border border-slate-100">
                                                    <span className="font-mono text-[11px] text-theme-light truncate max-w-[220px]" title={obs.localInstanceId}>
                                                        {obs.localInstanceId.slice(0, 16)}...
                                                    </span>
                                                    <span className="text-[10px] font-bold px-2 py-0.5 rounded bg-slate-100 text-slate-700">
                                                        {obs.status}
                                                    </span>
                                                </div>
                                            ))}
                                        </div>
                                    </div>
                                );
                            })()}
                        </Advanced>
                    </div>
                </div>

                {/* 100% Offline & Direct Sharing Action Controls */}
                <div className="flex flex-col items-center gap-3">
                    {recipientDeliveredTo > 0 ? (
                        <div className="w-full">
                            <AdvancedDisclosure
                                title={t('transfer.directHandoverTitle')}
                                toggleTestId="direct-handover-toggle"
                            >
                                {handoverContent}
                            </AdvancedDisclosure>
                        </div>
                    ) : (
                        handoverContent
                    )}

                    <Button
                        variant="secondary"
                        onClick={() => {
                            if (recipientDeliveredTo === 0 && !hasExportedFile && !savedFilePath) {
                                setConfirmUnsavedClose(true);
                                return;
                            }
                            onDone();
                        }}
                        className="w-full max-w-sm py-3 rounded-2xl text-xs font-black uppercase tracking-widest mt-2"
                    >
                        {t('transfer.success.finish')}
                    </Button>

                    {feedback && (
                        <p className="text-xs font-bold text-emerald-600 flex items-center gap-2 animate-in slide-in-from-bottom-2">
                            <ShieldCheck size={14} />
                            {feedback}
                        </p>
                    )}
                </div>
            </div>

            <ConfirmationModal
                isOpen={confirmUnsavedClose}
                onCancel={() => setConfirmUnsavedClose(false)}
                onConfirm={() => {
                    setConfirmUnsavedClose(false);
                    onDone();
                }}
                title={t('transfer.success.unsavedCloseTitle', 'Zahlungsdatei noch nicht gespeichert')}
                description={t(
                    'transfer.success.unsavedCloseDesc',
                    'Das Empfänger-Postfach wurde nicht automatisch erreicht und du hast die .transfer-Datei noch nicht gespeichert. Du findest den Vorgang zwar jederzeit wieder in der Transaktionshistorie, solltest die Datei aber an den Empfänger weitergeben. Trotzdem schließen?'
                )}
                confirmText={t('transfer.success.unsavedCloseConfirm', 'Verstanden & schließen')}
                confirmVariant="danger"
            />
        </div>
    );
}
