// src/components/settings/IdentityRecoveryCard.tsx
import React, { useState, useEffect, useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import { ShieldCheck, FileText, Users, Trash2, UserCheck, Download, Upload } from 'lucide-react';
import { RecoveryProtectionStatusDto } from '../../types';
import { Card } from '../ui/Card';
import { Button } from '../ui/Button';
import { AlertBanner } from '../ui/AlertBanner';
import { ConfirmationModal } from '../ui/ConfirmationModal';
import { GuardianSetupModal } from '../auth/GuardianSetupModal';
import { EmergencyKitModal } from '../auth/EmergencyKitModal';
import { useSession } from '../../context/SessionContext';
import { recoveryService } from '../../services/recoveryService';
import { translateError } from '../../utils/errorHelper';
import { openFileAsBytes, saveBytesToFile } from '../../utils/fileIo';
import { isAndroidPlatform } from '../../utils/platform';

export const IdentityRecoveryCard: React.FC = () => {
    const { t } = useTranslation();
    const { protectAction } = useSession();
    const isAndroid = isAndroidPlatform();

    const [protectionStatus, setProtectionStatus] = useState<RecoveryProtectionStatusDto | null>(null);
    const [isManageExpanded, setIsManageExpanded] = useState(false);
    const [isGuardianSetupOpen, setIsGuardianSetupOpen] = useState(false);
    const [isEmergencyKitOpen, setIsEmergencyKitOpen] = useState(false);
    const [isRevokingGuardians, setIsRevokingGuardians] = useState(false);
    const [isRevokeModalOpen, setIsRevokeModalOpen] = useState(false);
    const [revokeFeedback, setRevokeFeedback] = useState<{ type: 'error' | 'success'; text: string } | null>(null);
    const [exportingGuardianDid, setExportingGuardianDid] = useState<string | null>(null);
    const [isImportingRecoveryFile, setIsImportingRecoveryFile] = useState(false);

    const loadProtectionStatus = useCallback(async () => {
        if (typeof recoveryService?.getRecoveryProtectionStatus !== 'function') return;
        try {
            const st = await recoveryService.getRecoveryProtectionStatus();
            setProtectionStatus(st);
        } catch {
            // ignore
        }
    }, []);

    useEffect(() => {
        loadProtectionStatus();
    }, [loadProtectionStatus]);

    const handleOpenEmergencyKit = () => {
        setIsEmergencyKitOpen(true);
    };

    const handleOpenGuardianSetup = () => {
        setIsGuardianSetupOpen(true);
    };

    const handleRevokeGuardians = async () => {
        setIsRevokingGuardians(true);
        setRevokeFeedback(null);
        try {
            await protectAction(async (pwd) => {
                await recoveryService.revokeSocialRecovery(pwd || '');
            }, { requireFullAccess: true });
            setRevokeFeedback({ type: 'success', text: t('backup.revokeGuardiansSuccess') });
            await loadProtectionStatus();
        } catch (err) {
            setRevokeFeedback({ type: 'error', text: translateError(err, t) });
        } finally {
            setIsRevokingGuardians(false);
            setIsRevokeModalOpen(false);
        }
    };

    const handleExportGuardianPackage = async (guardianDid: string) => {
        setExportingGuardianDid(guardianDid);
        setRevokeFeedback(null);
        try {
            const exported = await protectAction(
                async (pwd) => {
                    return await recoveryService.exportGuardianSharePackage(
                        guardianDid,
                        pwd || undefined,
                    );
                },
                { requireFullAccess: true },
            );
            if (!exported) return;
            const saved = await saveBytesToFile(exported.packageBytes, {
                defaultFilename: exported.suggestedFilename || 'recovery_share.hmcrec',
                filters: [
                    {
                        name: t('transfer.importFile.recoveryFilter', {
                            defaultValue: 'Wiederherstellungs-Paket (.hmcrec)',
                        }),
                        extensions: ['hmcrec'],
                    },
                ],
                protectAction,
            });
            if (saved) {
                setRevokeFeedback({
                    type: 'success',
                    text: t('backup.exportGuardianShareSuccess', {
                        name: exported.guardianDisplayName || guardianDid,
                    }),
                });
            }
        } catch (err) {
            setRevokeFeedback({ type: 'error', text: translateError(err, t) });
        } finally {
            setExportingGuardianDid(null);
        }
    };

    const handleImportRecoveryAckOrAssign = async () => {
        setIsImportingRecoveryFile(true);
        setRevokeFeedback(null);
        try {
            const file = await openFileAsBytes({
                filters: [
                    {
                        name: t('transfer.importFile.recoveryFilter', {
                            defaultValue: 'Wiederherstellungs-Paket (.hmcrec)',
                        }),
                        extensions: ['hmcrec'],
                    },
                ],
                protectAction,
            });
            if (!file) return;
            const imported = await protectAction(
                async (pwd) => {
                    return await recoveryService.importRecoveryPackage(
                        file.bytes,
                        pwd || undefined,
                    );
                },
                { requireFullAccess: true },
            );
            if (!imported) return;
            await loadProtectionStatus();
            if (imported.kind === 'guardian_ack') {
                setRevokeFeedback({
                    type: 'success',
                    text: t('backup.recoveryAckImportedDesc', {
                        confirmed: imported.confirmedCount ?? 0,
                        threshold: imported.requiredThreshold ?? 0,
                    }),
                });
            } else {
                const saved =
                    imported.ackPackageBytes && imported.ackPackageBytes.length > 0
                        ? await saveBytesToFile(imported.ackPackageBytes, {
                              defaultFilename:
                                  imported.suggestedAckFilename || 'recovery_ack.hmcrec',
                              filters: [
                                  {
                                      name: t('transfer.importFile.recoveryFilter', {
                                          defaultValue: 'Wiederherstellungs-Paket (.hmcrec)',
                                      }),
                                      extensions: ['hmcrec'],
                                  },
                              ],
                              protectAction,
                          })
                        : null;
                setRevokeFeedback({
                    type: 'success',
                    text: saved
                        ? t('backup.recoveryAckExportedFeedback', {
                              filename: imported.suggestedAckFilename || 'recovery_ack.hmcrec',
                          })
                        : t('backup.recoveryShareImportedDesc', {
                              name: imported.ownerName || imported.ownerDid || '',
                          }),
                });
            }
        } catch (err) {
            setRevokeFeedback({ type: 'error', text: translateError(err, t) });
        } finally {
            setIsImportingRecoveryFile(false);
        }
    };

    return (
        <div id="settings-recovery-section" className="space-y-6">
            <Card
                header={
                    <div className="flex flex-wrap items-center justify-between gap-2 w-full">
                        <div className="flex items-center gap-2 min-w-0">
                            <ShieldCheck size={18} className="text-theme-primary shrink-0" />
                            <span
                                data-testid="identity-recovery-header-title"
                                className="font-black text-xs uppercase tracking-widest break-words leading-snug"
                            >
                                {t('backup.socialRecoveryTitle')}
                            </span>
                        </div>
                        <div className="flex flex-wrap items-center gap-2 shrink-0">
                            <span
                                data-testid="identity-recovery-status-badge"
                                className={`text-[10px] font-bold px-2 py-0.5 rounded-full ${
                                    protectionStatus?.hasIdentityRecovery
                                        ? 'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300'
                                        : 'bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-300'
                                }`}
                            >
                                {protectionStatus?.hasIdentityRecovery
                                    ? t('backup.emergencyKitConfirmedBadge')
                                    : t('backup.emergencyKitNotConfirmedBadge')}
                            </span>
                            {protectionStatus?.hasIdentityRecovery && (
                                <Button
                                    type="button"
                                    size="xs"
                                    variant="outline"
                                    data-testid="identity-recovery-manage-toggle"
                                    onClick={() => setIsManageExpanded((prev) => !prev)}
                                >
                                    {isManageExpanded
                                        ? t('common.showLess', 'Weniger anzeigen')
                                        : t('settings.manage', 'Verwalten')}
                                </Button>
                            )}
                        </div>
                    </div>
                }
            >
                <div className="space-y-6">
                {protectionStatus?.hasIdentityRecovery && !isManageExpanded ? (
                    <div className="space-y-2 text-xs text-theme-secondary" data-testid="identity-recovery-compact-summary">
                        <p className="text-theme-light">
                            {protectionStatus.guardians && protectionStatus.guardians.length > 0
                                ? `${t('backup.socialRecoveryStatusLabel')}: ${protectionStatus.confirmedGuardiansCount ?? 0}/${protectionStatus.guardians.length}`
                                : t('backup.emergencyKitStatusLabel')}
                        </p>
                    </div>
                ) : (
                    <>
                    <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
                        {/* Emergency Sheet Card */}
                        <div className="p-4 rounded-2xl border border-theme-subtle bg-bg-surface flex flex-col justify-between space-y-4">
                            <div className="space-y-2">
                                <div className="flex items-center justify-between">
                                    <div className="flex items-center gap-2">
                                        <FileText size={16} className="text-theme-primary" />
                                        <h4 className="text-xs font-bold text-theme-secondary">
                                            {t('backup.emergencyKitStatusLabel')}
                                        </h4>
                                    </div>
                                    <span
                                        className={`text-[9px] font-bold px-2 py-0.5 rounded-full ${
                                            protectionStatus?.emergencySheetConfirmedAt
                                                ? 'bg-emerald-100 text-emerald-800'
                                                : 'bg-slate-100 text-slate-600'
                                        }`}
                                    >
                                        {protectionStatus?.emergencySheetConfirmedAt
                                            ? t('backup.emergencyKitConfirmedBadge')
                                            : t('backup.emergencyKitNotConfirmedBadge')}
                                    </span>
                                </div>
                                <p className="text-[11px] text-theme-light leading-relaxed">
                                    {isAndroid
                                        ? t('backup.emergencyKitDescAndroid')
                                        : t('backup.emergencyKitDesc')}
                                </p>
                            </div>
                            <Button
                                type="button"
                                variant="secondary"
                                onClick={handleOpenEmergencyKit}
                                className="w-full text-xs py-2 gap-1.5"
                            >
                                <FileText size={14} />
                                <span>
                                    {isAndroid
                                        ? t('backup.emergencyKitOpenButtonAndroid')
                                        : t('backup.emergencyKitPrintButton')}
                                </span>
                            </Button>
                        </div>

                        {/* Social Recovery / Guardians Card */}
                        <div className="p-4 rounded-2xl border border-theme-subtle bg-bg-surface flex flex-col justify-between space-y-4">
                            <div className="space-y-2">
                                <div className="flex items-center justify-between">
                                    <div className="flex items-center gap-2">
                                        <Users size={16} className="text-theme-primary" />
                                        <h4 className="text-xs font-bold text-theme-secondary">
                                            {t('backup.socialRecoveryStatusLabel')}
                                        </h4>
                                    </div>
                                    <span
                                        className={`text-[9px] font-bold px-2 py-0.5 rounded-full ${
                                            protectionStatus?.guardians &&
                                            protectionStatus.guardians.length > 0 &&
                                            (protectionStatus.confirmedGuardiansCount ?? 0) >= protectionStatus.requiredThreshold
                                                ? 'bg-emerald-100 text-emerald-800'
                                                : protectionStatus?.guardians && protectionStatus.guardians.length > 0
                                                ? 'bg-amber-100 text-amber-800'
                                                : 'bg-slate-100 text-slate-600'
                                        }`}
                                    >
                                        {protectionStatus?.guardians && protectionStatus.guardians.length > 0
                                            ? `${protectionStatus.confirmedGuardiansCount ?? 0}/${protectionStatus.guardians.length} (${protectionStatus.requiredThreshold} ${t('backup.guardiansThresholdRequiredShort')})`
                                            : t('backup.emergencyKitNotConfirmedBadge')}
                                    </span>
                                </div>
                                <p className="text-[11px] text-theme-light leading-relaxed">
                                    {t('backup.socialRecoveryDesc')}
                                </p>
                            </div>
                            <div className="flex flex-wrap gap-2">
                                <Button
                                    type="button"
                                    variant="secondary"
                                    onClick={handleOpenGuardianSetup}
                                    className="flex-1 text-xs py-2 gap-1.5"
                                >
                                    <Users size={14} />
                                    <span>{t('backup.manageGuardiansButton')}</span>
                                </Button>
                                {protectionStatus?.guardians && protectionStatus.guardians.length > 0 && (
                                    <>
                                        <Button
                                            type="button"
                                            variant="outline"
                                            size="sm"
                                            data-testid="import-recovery-ack-btn"
                                            disabled={isImportingRecoveryFile}
                                            onClick={() => void handleImportRecoveryAckOrAssign()}
                                            className="text-xs py-2 gap-1.5"
                                        >
                                            <Upload size={14} />
                                            <span>{t('backup.importRecoveryAckButton')}</span>
                                        </Button>
                                        <Button
                                            type="button"
                                            variant="danger"
                                            onClick={() => setIsRevokeModalOpen(true)}
                                            className="text-xs py-2 px-3"
                                            title={t('backup.revokeGuardiansButton')}
                                        >
                                            <Trash2 size={14} />
                                        </Button>
                                    </>
                                )}
                            </div>
                        </div>
                    </div>

                    {/* Guardian Health Status List */}
                    {protectionStatus?.guardians && protectionStatus.guardians.length > 0 && (
                        <div className="space-y-2 pt-2 border-t border-theme-subtle/50">
                            <h5 className="text-[10px] font-black uppercase tracking-wider text-theme-light">
                                {t('backup.emergencyKitGuardianNames')}
                            </h5>
                            <div className="grid grid-cols-1 lg:grid-cols-2 gap-2">
                                {protectionStatus.guardians.map((g) => {
                                    const isConfirmed = g.status.status === 'confirmed';
                                    const isStale = g.isStale90d;
                                    return (
                                        <div
                                            key={g.userId}
                                            className="p-2.5 rounded-xl border border-theme-subtle/70 bg-bg-app flex flex-col gap-2 text-xs"
                                        >
                                            <div className="flex items-center justify-between gap-2">
                                                <div className="min-w-0 pr-2">
                                                    <p className="font-bold text-theme-secondary truncate">
                                                        {g.displayName || g.userId.slice(0, 16) + '...'}
                                                    </p>
                                                    <p className="text-[10px] text-theme-light font-mono truncate">
                                                        {g.userId.slice(0, 20)}...
                                                    </p>
                                                </div>
                                                <span
                                                    className={`text-[9px] font-bold px-2 py-0.5 rounded-full shrink-0 ${
                                                        isStale
                                                            ? 'bg-amber-100 text-amber-800'
                                                            : isConfirmed
                                                            ? 'bg-emerald-100 text-emerald-800'
                                                            : 'bg-slate-100 text-slate-600'
                                                    }`}
                                                >
                                                    {isStale
                                                        ? t('backup.guardianStatusStale90d')
                                                        : isConfirmed
                                                        ? t('backup.guardianStatusConfirmed')
                                                        : t('backup.guardianStatusPending')}
                                                </span>
                                            </div>
                                            {!isConfirmed && (
                                                <Button
                                                    type="button"
                                                    variant="outline"
                                                    size="xs"
                                                    data-testid={`export-guardian-share-btn-${g.userId}`}
                                                    disabled={exportingGuardianDid === g.userId}
                                                    onClick={() => void handleExportGuardianPackage(g.userId)}
                                                    className="w-full justify-center gap-1.5"
                                                >
                                                    <Download size={12} />
                                                    <span>{t('backup.exportGuardianShareButton')}</span>
                                                </Button>
                                            )}
                                        </div>
                                    );
                                })}
                            </div>
                        </div>
                    )}
                    </>
                )}

                    {/* Help contacts recover section */}
                    {(!protectionStatus?.hasIdentityRecovery ||
                        isManageExpanded ||
                        (protectionStatus?.guardianWards && protectionStatus.guardianWards.length > 0)) && (
                    <div className="space-y-3 pt-2 border-t border-theme-subtle/50">
                        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2">
                            <div className="space-y-0.5">
                                <h5 className="text-xs font-bold text-theme-secondary flex items-center gap-1.5">
                                    <UserCheck size={14} className="text-theme-primary" />
                                    {t('backup.guardianWardsSectionTitle')}
                                </h5>
                                <p className="text-[11px] text-theme-light">
                                    {t('backup.guardianWardsSectionDesc')}
                                </p>
                            </div>
                            <Button
                                type="button"
                                variant="secondary"
                                size="sm"
                                data-testid="settings-open-guardian-release-btn"
                                onClick={() =>
                                    window.dispatchEvent(new CustomEvent('humoco:open-guardian-release'))
                                }
                                className="text-xs shrink-0 gap-1.5"
                            >
                                <UserCheck size={14} />
                                <span>{t('backup.helpContactRecoveryBtn')}</span>
                            </Button>
                        </div>

                        {protectionStatus?.guardianWards && protectionStatus.guardianWards.length > 0 && (
                            <div className="grid grid-cols-1 lg:grid-cols-2 gap-2">
                                {protectionStatus.guardianWards.map((ward) => (
                                    <div
                                        key={ward.ownerDid}
                                        className="p-2.5 rounded-xl border border-theme-subtle/70 bg-bg-app flex items-center justify-between gap-2 text-xs"
                                    >
                                        <div className="min-w-0">
                                            <p className="font-bold text-theme-secondary truncate">
                                                {ward.ownerDisplayName}
                                            </p>
                                            <p className="text-[10px] text-theme-light">
                                                {t('backup.wardThresholdInfo', {
                                                    threshold: ward.thresholdM,
                                                    total: ward.totalN,
                                                })}
                                            </p>
                                        </div>
                                        <Button
                                            type="button"
                                            variant="secondary"
                                            size="xs"
                                            onClick={() =>
                                                window.dispatchEvent(
                                                    new CustomEvent('humoco:open-guardian-release', {
                                                        detail: { ownerDid: ward.ownerDid },
                                                    })
                                                )
                                            }
                                        >
                                            {t('backup.addressBookOpenRelease')}
                                        </Button>
                                    </div>
                                ))}
                            </div>
                        )}
                    </div>
                    )}

                    {revokeFeedback && (
                        <AlertBanner variant={revokeFeedback.type}>{revokeFeedback.text}</AlertBanner>
                    )}
                </div>
            </Card>

            <GuardianSetupModal
                isOpen={isGuardianSetupOpen}
                initialGuardianDids={protectionStatus?.guardians?.map((g) => g.userId)}
                initialThresholdM={protectionStatus?.requiredThreshold}
                initialQuestionIds={protectionStatus?.questionIds ?? undefined}
                onClose={() => {
                    setIsGuardianSetupOpen(false);
                    loadProtectionStatus();
                }}
            />

            <EmergencyKitModal
                isOpen={isEmergencyKitOpen}
                onClose={() => {
                    setIsEmergencyKitOpen(false);
                    loadProtectionStatus();
                }}
            />

            <ConfirmationModal
                isOpen={isRevokeModalOpen}
                title={t('backup.revokeGuardiansButton')}
                description={t(
                    'backup.revokeGuardiansConfirmDesc',
                    'Alle hinterlegten Vertrauenskontakte verlieren ihre Freigabe-Berechtigung für dieses Profil. Du kannst danach jederzeit neue Kontakte einrichten.',
                )}
                confirmVariant="danger"
                confirmText={t('backup.revokeGuardiansButton')}
                isProcessing={isRevokingGuardians}
                onConfirm={handleRevokeGuardians}
                onCancel={() => setIsRevokeModalOpen(false)}
            />
        </div>
    );
};

export default IdentityRecoveryCard;
