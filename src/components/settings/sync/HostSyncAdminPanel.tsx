// src/components/settings/sync/HostSyncAdminPanel.tsx
import React, { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
    CheckCircle2,
    Copy,
    Check,
    HardDrive,
    Users,
    Shield,
    RefreshCw,
    FileCode,
    AlertTriangle,
    Trash2,
    Download,
    ExternalLink,
    Share2,
} from 'lucide-react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { FrontendMemberPolicyDto, FrontendSyncAdminStatus } from '../../../types';
import { marketService } from '../../../services/marketService';
import { updateService } from '../../../services/updateService';
import { copyToClipboard } from '../../../utils/clipboard';
import { translateError } from '../../../utils/errorHelper';
import { saveBytesToFile } from '../../../utils/fileIo';
import { formatShortSyncUrl } from '../../../utils/syncUrl';
import { Button } from '../../ui/Button';
import { ConfirmationModal } from '../../ui/ConfirmationModal';
import { PolicyEditor, QuotaEditor } from './QuotaPolicyEditors';
import { SyncShareModal } from './SyncShareModal';
import { HostQuotasState } from './syncHelpers';

const DEFAULT_SYNC_RELEASES_URL = 'https://github.com/minutogit/humoco-sync/releases';

function parseSemver3(raw?: string | null): [number, number, number] | null {
    if (!raw) return null;
    const cleaned = raw.trim().replace(/^v/i, '').split(/[+-]/)[0];
    const parts = cleaned.split('.').map((p) => Number.parseInt(p, 10));
    if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n) || n < 0)) {
        return null;
    }
    return [parts[0], parts[1], parts[2]];
}

function isServerVersionOlder(current?: string | null, latest?: string | null): boolean {
    const cur = parseSemver3(current);
    const lat = parseSemver3(latest);
    if (!cur || !lat) return false;
    for (let i = 0; i < 3; i++) {
        if (lat[i] > cur[i]) return true;
        if (lat[i] < cur[i]) return false;
    }
    return false;
}

export interface HostSyncAdminPanelProps {
    adminStatus: FrontendSyncAdminStatus;
    hostPolicy: FrontendMemberPolicyDto;
    onHostPolicyChange: (updater: (prev: FrontendMemberPolicyDto) => FrontendMemberPolicyDto) => void;
    hostQuotas: HostQuotasState;
    onHostQuotasChange: (updater: (prev: HostQuotasState) => HostQuotasState) => void;
    isUpdatingPolicy: boolean;
    isCopyingRustConfig: boolean;
    isRevokingServer: boolean;
    isDeletingAdmin: boolean;
    onUpdateHostPolicy: () => void;
    onCopyRustConfig: (useWizardPolicy: boolean) => void;
    onRevokeServer: (opts: {
        clearRevocation: boolean;
        graceDays?: '30' | '14' | '0';
        reason?: string;
        replacementUrl?: string;
    }) => Promise<boolean>;
    onDeleteHost: () => Promise<boolean>;
    syncLatestVersion?: string | null;
    syncReleaseUrl?: string | null;
}

/**
 * Displays active hosted sync status, quota/policy administration, revocation controls, and deletion.
 */
export const HostSyncAdminPanel: React.FC<HostSyncAdminPanelProps> = ({
    adminStatus,
    hostPolicy,
    onHostPolicyChange,
    hostQuotas,
    onHostQuotasChange,
    isUpdatingPolicy,
    isCopyingRustConfig,
    isRevokingServer,
    isDeletingAdmin,
    onUpdateHostPolicy,
    onCopyRustConfig,
    onRevokeServer,
    onDeleteHost,
    syncLatestVersion: propSyncLatestVersion,
    syncReleaseUrl: propSyncReleaseUrl,
}) => {
    const { t } = useTranslation();
    const [copiedLink, setCopiedLink] = useState(false);
    const [isShareModalOpen, setIsShareModalOpen] = useState(false);
    const [isDeleteConfirmOpen, setIsDeleteConfirmOpen] = useState(false);
    const [isRevokeModalOpen, setIsRevokeModalOpen] = useState(false);
    const [revokeGraceDays, setRevokeGraceDays] = useState<'30' | '14' | '0'>('30');
    const [revokeReplacementUrl, setRevokeReplacementUrl] = useState('');
    const [revokeReason, setRevokeReason] = useState('');
    const [manifestSyncInfo, setManifestSyncInfo] = useState<{
        syncLatestVersion: string | null;
        syncReleaseUrl: string | null;
    } | null>(null);
    const [isExportingUpdateZip, setIsExportingUpdateZip] = useState(false);
    const [updateZipFeedback, setUpdateZipFeedback] = useState<{
        type: 'success' | 'error';
        message: string;
    } | null>(null);

    useEffect(() => {
        if (propSyncLatestVersion !== undefined) return;
        let mounted = true;
        updateService
            .getUpdateSettings()
            .then((res) => {
                if (mounted) {
                    setManifestSyncInfo({
                        syncLatestVersion: res.syncLatestVersion,
                        syncReleaseUrl: res.syncReleaseUrl,
                    });
                }
            })
            .catch(() => {
                // Non-fatal in offline/mocked environments
            });
        return () => {
            mounted = false;
        };
    }, [propSyncLatestVersion]);

    const effectiveSyncLatestVersion =
        propSyncLatestVersion !== undefined
            ? propSyncLatestVersion
            : manifestSyncInfo?.syncLatestVersion ?? null;
    const effectiveSyncReleaseUrl =
        propSyncReleaseUrl ?? manifestSyncInfo?.syncReleaseUrl ?? DEFAULT_SYNC_RELEASES_URL;
    const showOutdatedSyncNotice = isServerVersionOlder(
        adminStatus.serverVersion,
        effectiveSyncLatestVersion,
    );
    const showPhpUpdateAction = adminStatus.serverRuntime !== 'rust';

    const handleExportSyncUpdateZip = async () => {
        setUpdateZipFeedback(null);
        setIsExportingUpdateZip(true);
        try {
            const bytes = await marketService.exportSyncUpdateZip();
            const res = await saveBytesToFile(bytes, {
                defaultFilename: 'humoco-sync-update.zip',
                filters: [{ name: 'ZIP Archive', extensions: ['zip'] }],
            });
            if (res) {
                setUpdateZipFeedback({
                    type: 'success',
                    message: t('settings.syncHostUpdateZipSaved', {
                        defaultValue:
                            'humoco-sync-update.zip saved (without config.php/.htaccess — safe to unpack over existing webspace files).',
                    }),
                });
            }
        } catch (err) {
            setUpdateZipFeedback({
                type: 'error',
                message: translateError(err, t),
            });
        } finally {
            setIsExportingUpdateZip(false);
        }
    };

    const handleOpenRustSyncRelease = async () => {
        try {
            await openUrl(effectiveSyncReleaseUrl);
        } catch {
            // Silent fallback if opener unavailable
        }
    };

    const usedMb = Math.round(((adminStatus.usedBytes || 0) / 1024 / 1024) * 10) / 10;
    const storageRatio =
        adminStatus.maxTotalStorageMb > 0
            ? (adminStatus.usedBytes || 0) / (adminStatus.maxTotalStorageMb * 1024 * 1024)
            : 0;
    const storagePercent = Math.min(100, Math.round(storageRatio * 100));
    const memberPercent =
        adminStatus.maxMembers > 0
            ? Math.min(100, Math.round(((adminStatus.totalMemberCount || 0) / adminStatus.maxMembers) * 100))
            : 0;

    const handleCopyFriendLink = async () => {
        const shareUrl = formatShortSyncUrl(adminStatus.descriptor.writeUrl || adminStatus.descriptor.readUrl);
        const ok = await copyToClipboard(shareUrl);
        if (ok) {
            setCopiedLink(true);
            setTimeout(() => setCopiedLink(false), 2000);
        }
    };

    const handleSubmitRevoke = async (clearRevocation: boolean) => {
        const ok = await onRevokeServer({
            clearRevocation,
            graceDays: revokeGraceDays,
            reason: revokeReason,
            replacementUrl: revokeReplacementUrl,
        });
        if (ok) setIsRevokeModalOpen(false);
    };

    const handleConfirmDelete = async () => {
        const ok = await onDeleteHost();
        if (ok) setIsDeleteConfirmOpen(false);
    };

    return (
        <div className="space-y-6">
            {adminStatus.softWarning && (
                <div className="p-3.5 bg-amber-50 border border-amber-300 rounded-2xl text-xs text-amber-900 flex items-start gap-2.5">
                    <AlertTriangle size={16} className="text-amber-600 shrink-0 mt-0.5" />
                    <span>{t('settings.syncHostSoftWarning')}</span>
                </div>
            )}

            <div className="p-4 bg-emerald-500/10 border border-emerald-500/20 rounded-2xl flex items-start justify-between gap-3 text-xs">
                <div className="flex items-start gap-2.5 min-w-0">
                    <CheckCircle2 size={18} className="text-emerald-600 mt-0.5 shrink-0" />
                    <div className="min-w-0 space-y-1">
                        <h4 className="font-bold text-emerald-950 text-sm">
                            {t('settings.syncHostActiveTitle')}
                        </h4>
                        <p className="font-mono text-[11px] text-emerald-800 break-all" data-testid="sync-host-primary-url">
                            {adminStatus.descriptor.writeUrl || adminStatus.descriptor.readUrl}
                        </p>
                        {adminStatus.descriptor.writeUrl &&
                            adminStatus.descriptor.readUrl &&
                            adminStatus.descriptor.writeUrl !== adminStatus.descriptor.readUrl && (
                                <p className="font-mono text-[10px] text-emerald-700/90 break-all">
                                    {adminStatus.descriptor.readUrl}
                                </p>
                            )}
                        {adminStatus.serverVersion && (
                            <p
                                data-testid="sync-host-server-version"
                                className="font-mono text-[10px] text-emerald-800/80"
                            >
                                {t('settings.syncHostServerVersionLabel', {
                                    version: adminStatus.serverVersion,
                                    runtime: adminStatus.serverRuntime || 'php',
                                    defaultValue: 'Sync Service: v{{version}} ({{runtime}})',
                                })}
                            </p>
                        )}
                    </div>
                </div>

                <div className="flex items-center gap-2 shrink-0">
                    <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => setIsShareModalOpen(true)}
                        data-testid="sync-host-share-btn"
                        className="gap-1 text-xs shrink-0 bg-white"
                    >
                        <Share2 size={13} />
                        <span>{t('settings.syncShareBtn', 'Teilen')}</span>
                    </Button>
                    <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={handleCopyFriendLink}
                        className="gap-1 text-xs shrink-0 bg-white"
                    >
                        {copiedLink ? <Check size={13} className="text-emerald-600" /> : <Copy size={13} />}
                        <span>{copiedLink ? t('common.copied') : t('settings.syncHostCopyLink')}</span>
                    </Button>
                </div>
            </div>

            {/* Usage statistics */}
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                <div className="p-4 bg-bg-app rounded-2xl border border-theme-subtle space-y-2">
                    <div className="flex justify-between items-center text-xs">
                        <span className="font-bold text-theme-secondary flex items-center gap-1.5">
                            <HardDrive size={14} className="text-theme-primary" />
                            {t('settings.syncHostStorageUsage')}
                        </span>
                        <span className="font-mono text-theme-light">
                            {usedMb} / {adminStatus.maxTotalStorageMb} MB
                        </span>
                    </div>
                    <div className="w-full h-2 rounded-full bg-slate-200 overflow-hidden">
                        <div
                            className={`h-full transition-all ${storageRatio > 0.8 ? 'bg-amber-500' : 'bg-emerald-500'}`}
                            style={{ width: `${storagePercent}%` }}
                        />
                    </div>
                </div>

                <div className="p-4 bg-bg-app rounded-2xl border border-theme-subtle space-y-2">
                    <div className="flex justify-between items-center text-xs">
                        <span className="font-bold text-theme-secondary flex items-center gap-1.5">
                            <Users size={14} className="text-theme-primary" />
                            {t('settings.syncHostMembers')}
                        </span>
                        <span className="font-mono text-theme-light">
                            {adminStatus.totalMemberCount || 0} / {adminStatus.maxMembers}
                        </span>
                    </div>
                    <div className="w-full h-2 rounded-full bg-slate-200 overflow-hidden">
                        <div className="h-full bg-theme-primary transition-all" style={{ width: `${memberPercent}%` }} />
                    </div>
                </div>
            </div>

            {/* Access Rules Editor */}
            <div className="p-4 bg-white rounded-2xl border border-theme-subtle space-y-3">
                <h4 className="text-xs font-bold text-theme-secondary uppercase tracking-wider flex items-center gap-1.5">
                    <Shield size={14} className="text-theme-primary" />
                    <span>{t('settings.syncHostAccessRulesTitle')}</span>
                </h4>

                <PolicyEditor policy={hostPolicy} onChange={onHostPolicyChange} idPrefix="admin" />

                <QuotaEditor
                    maxTotalStorageMb={hostQuotas.maxTotalStorageMb}
                    maxMembers={hostQuotas.maxMembers}
                    maxUserStorageMb={hostQuotas.maxUserStorageMb}
                    onChangeTotalStorage={(val) => onHostQuotasChange((q) => ({ ...q, maxTotalStorageMb: val }))}
                    onChangeMembers={(val) => onHostQuotasChange((q) => ({ ...q, maxMembers: val }))}
                    onChangeUserStorage={(val) => onHostQuotasChange((q) => ({ ...q, maxUserStorageMb: val }))}
                    idPrefix="admin"
                />

                <div className="pt-2">
                    <Button
                        type="button"
                        variant="primary"
                        size="sm"
                        onClick={onUpdateHostPolicy}
                        disabled={isUpdatingPolicy}
                        className="gap-1.5 text-xs"
                    >
                        <RefreshCw size={13} className={isUpdatingPolicy ? 'animate-spin' : ''} />
                        <span>{isUpdatingPolicy ? t('common.updating') : t('settings.syncHostUpdatePolicy')}</span>
                    </Button>
                </div>
            </div>

            {showOutdatedSyncNotice && (
                <div
                    data-testid="sync-host-outdated-banner"
                    className="p-3.5 bg-amber-50 border border-amber-300 rounded-2xl text-xs text-amber-900 space-y-2"
                >
                    <div className="flex items-start gap-2.5">
                        <AlertTriangle size={16} className="text-amber-600 shrink-0 mt-0.5" />
                        <span>
                            {t('settings.syncHostOutdatedNotice', {
                                current: adminStatus.serverVersion,
                                latest: effectiveSyncLatestVersion,
                                defaultValue:
                                    'A newer Sync Server version ({{latest}}) is available (installed: {{current}}).',
                            })}
                        </span>
                    </div>
                </div>
            )}

            {updateZipFeedback && (
                <div
                    data-testid="sync-host-update-zip-feedback"
                    className={`p-3 rounded-2xl border text-xs ${
                        updateZipFeedback.type === 'success'
                            ? 'bg-emerald-50 border-emerald-200 text-emerald-800'
                            : 'bg-rose-50 border-rose-200 text-rose-800'
                    }`}
                >
                    {updateZipFeedback.message}
                </div>
            )}

            {adminStatus.revocation && (
                <div className="p-3.5 bg-amber-50 border border-amber-300 rounded-2xl text-xs text-amber-900 space-y-2">
                    <div className="font-semibold flex items-center justify-between gap-2">
                        <span>
                            {t('settings.syncHostRevokeActiveTitle', 'Abkündigung aktiv')} (
                            {new Date(adminStatus.revocation.effectiveAt * 1000).toLocaleDateString()})
                        </span>
                        <Button
                            type="button"
                            variant="secondary"
                            size="sm"
                            onClick={() => handleSubmitRevoke(true)}
                            disabled={isRevokingServer}
                            className="text-xs"
                        >
                            {t('settings.syncHostRevokeCancel', 'Abkündigung aufheben')}
                        </Button>
                    </div>
                    {adminStatus.revocation.reason && (
                        <p className="text-amber-800">{adminStatus.revocation.reason}</p>
                    )}
                    {adminStatus.revocation.replacement?.writeUrl && (
                        <p className="font-mono text-[11px] break-all text-amber-800">
                            → {adminStatus.revocation.replacement.writeUrl}
                        </p>
                    )}
                </div>
            )}

            {/* Management Actions */}
            <div className="flex flex-wrap items-center gap-2 pt-2 border-t border-theme-subtle/50">
                <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => onCopyRustConfig(false)}
                    disabled={isCopyingRustConfig}
                    className="gap-1.5 text-xs"
                >
                    <FileCode size={13} />
                    <span>{t('settings.syncHostCopyRustConfig')}</span>
                </Button>
                {showPhpUpdateAction && (
                    <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => void handleExportSyncUpdateZip()}
                        disabled={isExportingUpdateZip}
                        data-testid="export-sync-update-zip-button"
                        className="gap-1.5 text-xs"
                    >
                        <Download size={13} />
                        <span>
                            {t(
                                'settings.syncHostExportUpdateZipButton',
                                'PHP-Update-ZIP erzeugen (humoco-sync-update.zip)',
                            )}
                        </span>
                    </Button>
                )}
                <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => void handleOpenRustSyncRelease()}
                    data-testid="sync-host-rust-release-link"
                    className="gap-1.5 text-xs"
                >
                    <ExternalLink size={13} />
                    <span>{t('settings.syncHostRustReleaseButton', 'Rust-Sync-Release')}</span>
                </Button>
                <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    onClick={() => setIsRevokeModalOpen(true)}
                    className="gap-1.5 text-xs"
                >
                    <AlertTriangle size={13} />
                    <span>{t('settings.syncHostRevokeButton', 'Sync-Dienst abkündigen / umziehen')}</span>
                </Button>
                <Button
                    type="button"
                    variant="danger"
                    size="sm"
                    onClick={() => setIsDeleteConfirmOpen(true)}
                    className="gap-1.5 text-xs ml-auto"
                >
                    <Trash2 size={13} />
                    <span>{t('settings.syncHostDelete')}</span>
                </Button>
            </div>

            {isRevokeModalOpen && (
                <div className="p-4 bg-amber-50/70 border border-amber-200 rounded-2xl space-y-3 text-xs">
                    <h4 className="font-bold text-amber-900">
                        {t('settings.syncHostRevokeModalTitle', 'Sync-Dienst abkündigen oder umziehen')}
                    </h4>
                    <div className="space-y-1">
                        <label className="block font-semibold text-theme-secondary">
                            {t('settings.syncHostRevokeGraceLabel', 'Übergangsfrist')}
                        </label>
                        <select
                            value={revokeGraceDays}
                            onChange={(e) => setRevokeGraceDays(e.target.value as '30' | '14' | '0')}
                            className="w-full px-3 py-2 rounded-xl border border-theme-subtle bg-white text-xs"
                        >
                            <option value="30">{t('settings.syncHostRevoke30Days', '30 Tage Übergangsfrist (empfohlen)')}</option>
                            <option value="14">{t('settings.syncHostRevoke14Days', '14 Tage Übergangsfrist')}</option>
                            <option value="0">{t('settings.syncHostRevokeNow', 'Sofort abschalten')}</option>
                        </select>
                    </div>
                    <div className="space-y-1">
                        <label className="block font-semibold text-theme-secondary">
                            {t('settings.syncHostRevokeReplacementLabel', 'Neue Sync-Dienst-Adresse (optional)')}
                        </label>
                        <input
                            type="url"
                            value={revokeReplacementUrl}
                            onChange={(e) => setRevokeReplacementUrl(e.target.value)}
                            placeholder={t('settings.syncHostUrlPlaceholder')}
                            className="w-full px-3 py-2 rounded-xl border border-theme-subtle bg-white text-xs font-mono"
                        />
                    </div>
                    <div className="space-y-1">
                        <label className="block font-semibold text-theme-secondary">
                            {t('settings.syncHostRevokeReasonLabel', 'Grund (optional)')}
                        </label>
                        <input
                            type="text"
                            maxLength={200}
                            value={revokeReason}
                            onChange={(e) => setRevokeReason(e.target.value)}
                            placeholder={t('settings.syncHostRevokeReasonPlaceholder', 'z. B. Umzug auf neue Domain')}
                            className="w-full px-3 py-2 rounded-xl border border-theme-subtle bg-white text-xs"
                        />
                    </div>
                    <div className="flex items-center gap-2 pt-1">
                        <Button
                            type="button"
                            variant="primary"
                            size="sm"
                            onClick={() => handleSubmitRevoke(false)}
                            disabled={isRevokingServer}
                            className="text-xs"
                        >
                            {isRevokingServer
                                ? t('common.saving', 'Speichern…')
                                : t('settings.syncHostRevokeConfirm', 'Abkündigung veröffentlichen')}
                        </Button>
                        <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            onClick={() => setIsRevokeModalOpen(false)}
                            disabled={isRevokingServer}
                            className="text-xs"
                        >
                            {t('common.cancel', 'Abbrechen')}
                        </Button>
                    </div>
                </div>
            )}

            <ConfirmationModal
                isOpen={isDeleteConfirmOpen}
                title={t('settings.syncHostDeleteConfirmTitle')}
                description={t('settings.syncHostDeleteConfirmDesc')}
                confirmVariant="danger"
                confirmText={t('common.delete')}
                isProcessing={isDeletingAdmin}
                onConfirm={handleConfirmDelete}
                onCancel={() => setIsDeleteConfirmOpen(false)}
            />

            <SyncShareModal
                isOpen={isShareModalOpen}
                onClose={() => setIsShareModalOpen(false)}
                syncUrl={adminStatus.descriptor.writeUrl || adminStatus.descriptor.readUrl}
                isTrustCircle={true}
            />
        </div>
    );
};
