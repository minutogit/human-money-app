import { useState, useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { standardsService } from '../../services/standardsService';
import { VoucherStandardInfo, VoucherStandardDefinition } from '../../types';
import { Button } from '../ui/Button';
import { Card } from '../ui/Card';
import { ConfirmationModal } from '../ui/ConfirmationModal';
import { ExportStandardModal } from './ExportStandardModal';
import { ImportStandardModal } from './ImportStandardModal';
import { StandardDetailsModal } from './StandardDetailsModal';
import { FileCode, Download, Trash2, Plus, ShieldCheck, CheckCircle2, Eye } from 'lucide-react';
import { logger } from '../../utils/log';
import { isBackendError, translateError } from '../../utils/errorHelper';
import { openFileAsBytes } from '../../utils/fileIo';
import { Advanced } from '../ui/Advanced';
import { useOptionalSession } from '../../context/SessionContext';
import { formatStandardPreviewText, resolveStandardLocale } from '../../utils/standardI18n';

export function StandardsManager() {
    const { t, i18n } = useTranslation();
    const session = useOptionalSession();
    const [standards, setStandards] = useState<VoucherStandardInfo[]>([]);
    const [isLoading, setIsLoading] = useState(true);
    const [error, setError] = useState('');
    const [successMsg, setSuccessMsg] = useState('');
    const [lastImportedId, setLastImportedId] = useState<string | null>(null);

    // Modal States
    const [detailsTarget, setDetailsTarget] = useState<VoucherStandardInfo | null>(null);
    const [definitionsMap, setDefinitionsMap] = useState<Record<string, VoucherStandardDefinition>>({});
    const [exportTarget, setExportTarget] = useState<{ id: string; name: string } | null>(null);
    const [deleteTarget, setDeleteTarget] = useState<VoucherStandardInfo | null>(null);
    const [isDeleting, setIsDeleting] = useState(false);
    const [importModalData, setImportModalData] = useState<{
        containerBytes: number[];
        definition?: VoucherStandardDefinition;
    } | null>(null);

    const loadStandards = async () => {
        setIsLoading(true);
        setError('');
        try {
            const list = await standardsService.getStandards();
            setStandards(list);

            const defs: Record<string, VoucherStandardDefinition> = {};
            await Promise.all(
                list.map(async (std) => {
                    try {
                        const parsed = await standardsService.parseStandard(std.content);
                        defs[std.id] = parsed;
                    } catch {
                        // silently ignore parse errors so loading never fails
                    }
                })
            );
            setDefinitionsMap(defs);
        } catch (e) {
            setError(translateError(e, t));
        } finally {
            setIsLoading(false);
        }
    };

    useEffect(() => {
        let active = true;
        const fetch = async () => {
            setIsLoading(true);
            setError('');
            try {
                const list = await standardsService.getStandards();
                if (!active) return;
                setStandards(list);

                const defs: Record<string, VoucherStandardDefinition> = {};
                await Promise.all(
                    list.map(async (std) => {
                        try {
                            const parsed = await standardsService.parseStandard(std.content);
                            if (active) defs[std.id] = parsed;
                        } catch {
                            // silently ignore parse errors so loading never fails
                        }
                    })
                );
                if (active) setDefinitionsMap(defs);
            } catch (e) {
                if (active) setError(translateError(e, t));
            } finally {
                if (active) setIsLoading(false);
            }
        };
        fetch();
        return () => {
            active = false;
        };
    }, [t]);

    const handleImportClick = async () => {
        setError('');
        setSuccessMsg('');
        setLastImportedId(null);
        try {
            const opened = await openFileAsBytes({
                filters: [{ name: t('standards.formatDesc'), extensions: ['standard', 'toml'] }],
            });

            if (opened) {
                const { bytes } = opened;
                try {
                    const def = await standardsService.inspectStandardFile(bytes, null);
                    setImportModalData({ containerBytes: bytes, definition: def });
                } catch (inspectErr) {
                    const isPasswordPromptNeeded =
                        isBackendError(inspectErr) &&
                        (inspectErr.code === 'error.auth.passwordRequired' ||
                            inspectErr.code === 'error.auth.invalidPassword');
                    if (isPasswordPromptNeeded) {
                        setImportModalData({ containerBytes: bytes });
                    } else {
                        setError(translateError(inspectErr, t));
                    }
                }
            }
        } catch (e) {
            setError(translateError(e, t));
        }
    };

    const handleDeleteConfirm = async () => {
        if (!deleteTarget) return;
        setIsDeleting(true);
        setError('');
        setSuccessMsg('');
        setLastImportedId(null);
        try {
            if (session?.protectAction) {
                await session.protectAction(
                    async (walletPwd) => {
                        await standardsService.deleteStandard(deleteTarget.id, walletPwd);
                    },
                    { requireFullAccess: true }
                );
            } else {
                await standardsService.deleteStandard(deleteTarget.id, null);
            }
            logger.info(`Deleted standard ${deleteTarget.id}`);
            setSuccessMsg(t('standards.deleteSuccess', { name: deleteTarget.displayName, defaultValue: `Standard '${deleteTarget.displayName}' wurde gelöscht.` }));
            await loadStandards();
        } catch (e) {
            const translated = translateError(e, t);
            if (translated.includes("in use") || translated.includes("VoucherStandardInUse") || translated.includes("still in use")) {
                setError(t('standards.inUseError'));
            } else {
                setError(translated);
            }
        } finally {
            setIsDeleting(false);
            setDeleteTarget(null);
        }
    };

    return (
        <div className="space-y-8 animate-in fade-in slide-in-from-bottom-4 duration-500">
            {/* Header Actions */}
            <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 p-6 bg-gradient-to-br from-theme-primary/5 via-theme-primary/10 to-transparent rounded-3xl border border-theme-primary/15 shadow-sm">
                <div>
                    <h3 className="text-lg font-black text-theme-primary tracking-tight">{t('standards.title')}</h3>
                    <p className="text-xs text-theme-light font-medium mt-0.5">{t('standards.description')}</p>
                </div>
                <Button
                    onClick={handleImportClick}
                    className="flex items-center gap-2 px-5 py-3 shadow-md hover:shadow-lg transition-all"
                >
                    <Plus size={16} />
                    <span>{t('standards.import')}</span>
                </Button>
            </div>

            {/* Status Messages */}
            {error && (
                <div className="p-4 bg-rose-500/10 border border-rose-500/20 text-rose-600 rounded-2xl text-xs font-bold animate-shake">
                    {error}
                </div>
            )}
            {successMsg && (
                <div className="p-4 bg-emerald-500/10 border border-emerald-500/20 text-emerald-600 rounded-2xl text-xs font-bold animate-fade-in flex items-center gap-2">
                    <CheckCircle2 size={16} />
                    <span>
                        {successMsg}
                        {lastImportedId && (
                            <Advanced>
                                {' '}
                                ({lastImportedId})
                            </Advanced>
                        )}
                    </span>
                </div>
            )}

            {/* Standards List */}
            {isLoading ? (
                <div className="py-12 text-center text-xs font-black uppercase text-theme-light tracking-widest animate-pulse">
                    {t('common.loading')}
                </div>
            ) : standards.length === 0 ? (
                <div className="py-12 text-center bg-white/40 rounded-3xl border border-theme-subtle">
                    <FileCode size={36} className="mx-auto text-theme-light mb-3 opacity-40" />
                    <p className="text-sm font-bold text-theme-secondary">{t('standards.noStandardsFound', 'Keine Gutschein-Standards gefunden.')}</p>
                </div>
            ) : (
                <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
                    {standards.map((std) => {
                        const def = definitionsMap[std.id];
                        const previewDesc = formatStandardPreviewText(
                            resolveStandardLocale(def, i18n.language)?.description,
                        );
                        const unit = def?.immutable?.blueprint?.unit;
                        const revision = def?.mutable?.revision;
                        const isTestOnly = def?.immutable?.features?.testOnly;

                        return (
                            <Card key={std.id} className="relative overflow-hidden flex flex-col justify-between p-5 sm:p-6">
                                <div
                                    className="space-y-3 cursor-pointer group"
                                    onClick={() => setDetailsTarget(std)}
                                >
                                    <div className="flex flex-col sm:flex-row sm:items-start justify-between gap-2.5">
                                        <div className="flex items-center gap-3 min-w-0 flex-1">
                                            <div className="p-3 bg-theme-primary/10 text-theme-primary rounded-2xl group-hover:scale-105 transition-transform shrink-0">
                                                <ShieldCheck size={24} />
                                            </div>
                                            <div className="min-w-0 flex-1">
                                                <h4 className="text-base font-black text-theme-primary tracking-tight break-words group-hover:text-theme-primary-hover transition-colors">
                                                    {std.displayName}
                                                </h4>
                                                <Advanced>
                                                    <p className="text-[10px] font-mono text-theme-light truncate max-w-[180px]">
                                                        {std.id}
                                                    </p>
                                                </Advanced>
                                            </div>
                                        </div>
                                        <div className="flex items-center gap-1.5 flex-wrap sm:justify-end min-w-0">
                                            {unit && (
                                                <span className="text-[10px] font-black uppercase tracking-wider bg-emerald-500/10 text-emerald-700 px-2.5 py-1 rounded-full border border-emerald-500/20">
                                                    {unit}
                                                </span>
                                            )}
                                            {isTestOnly && (
                                                <span className="text-[10px] font-black uppercase tracking-wider bg-amber-500/10 text-amber-800 px-2.5 py-1 rounded-full border border-amber-500/20">
                                                    {t('voucher.mode.test')}
                                                </span>
                                            )}
                                            {revision !== undefined && (
                                                <span className="text-[10px] font-black uppercase tracking-wider bg-slate-500/10 text-theme-secondary px-2.5 py-1 rounded-full border border-slate-300/60">
                                                    v{revision}
                                                </span>
                                            )}
                                            <Advanced>
                                                <span className="text-[10px] font-black uppercase tracking-wider bg-theme-primary/10 text-theme-primary px-2.5 py-1 rounded-full border border-theme-primary/20">
                                                    TOML
                                                </span>
                                            </Advanced>
                                        </div>
                                    </div>
                                    {previewDesc && (
                                        <p className="text-xs text-theme-light line-clamp-2 leading-relaxed">
                                            {previewDesc}
                                        </p>
                                    )}
                                </div>

                                {/* Actions */}
                                <div className="flex flex-wrap items-center gap-2 pt-6 mt-4 border-t border-slate-100">
                                    <Button
                                        variant="outline"
                                        onClick={() => setDetailsTarget(std)}
                                        className="flex-1 min-w-[7rem] flex items-center justify-center gap-2 text-xs py-2.5"
                                    >
                                        <Eye size={14} />
                                        <span>{t('standards.detailsButton')}</span>
                                    </Button>

                                    <Button
                                        variant="secondary"
                                        onClick={() => setExportTarget({ id: std.id, name: std.displayName })}
                                        className="flex-1 min-w-[7rem] flex items-center justify-center gap-2 text-xs py-2.5"
                                    >
                                        <Download size={14} />
                                        <span>{t('standards.export')}</span>
                                    </Button>

                                    <button
                                        onClick={() => setDeleteTarget(std)}
                                        className="p-2.5 shrink-0 rounded-xl border border-rose-200 text-rose-500 hover:bg-rose-50 hover:border-rose-300 transition-all cursor-pointer"
                                        title={t('standards.delete')}
                                    >
                                        <Trash2 size={16} />
                                    </button>
                                </div>
                            </Card>
                        );
                    })}
                </div>
            )}

            {/* Standard Details Modal */}
            {detailsTarget && (
                <StandardDetailsModal
                    isOpen={true}
                    standard={detailsTarget}
                    definition={definitionsMap[detailsTarget.id] || null}
                    onClose={() => setDetailsTarget(null)}
                />
            )}

            {/* Export Modal */}
            {exportTarget && (
                <ExportStandardModal
                    isOpen={true}
                    standardId={exportTarget.id}
                    standardName={exportTarget.name}
                    onClose={() => setExportTarget(null)}
                    onSuccess={() => {
                        setLastImportedId(null);
                        setSuccessMsg(t('standards.exportSuccess', 'Standard erfolgreich exportiert.'));
                        setExportTarget(null);
                    }}
                />
            )}

            {/* Import Modal */}
            {importModalData && (
                <ImportStandardModal
                    isOpen={true}
                    containerBytes={importModalData.containerBytes}
                    initialDefinition={importModalData.definition}
                    onClose={() => setImportModalData(null)}
                    onSuccess={(importedId) => {
                        setLastImportedId(importedId);
                        setSuccessMsg(t('standards.importSuccess'));
                        setImportModalData(null);
                        loadStandards();
                    }}
                />
            )}

            {/* Delete Confirmation Modal */}
            {deleteTarget && (
                <ConfirmationModal
                    isOpen={true}
                    title={t('standards.delete')}
                    description={
                        <div className="space-y-3 pt-2 text-left">
                            <p className="text-xs font-bold text-theme-primary">{t('standards.deleteConfirm')}</p>
                            <div className="p-3 bg-slate-50 rounded-xl border border-slate-200 text-xs">
                                <span className="font-bold text-theme-primary block">{deleteTarget.displayName}</span>
                                <Advanced>
                                    <span className="text-[10px] font-mono text-theme-light">{deleteTarget.id}</span>
                                </Advanced>
                            </div>
                        </div>
                    }
                    confirmText={t('standards.delete')}
                    onConfirm={handleDeleteConfirm}
                    onCancel={() => setDeleteTarget(null)}
                    isProcessing={isDeleting}
                    confirmVariant="danger"
                />
            )}
        </div>
    );
}
