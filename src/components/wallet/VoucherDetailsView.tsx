// src/components/wallet/VoucherDetailsView.tsx
import { Fragment, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
    Shield,
    History,
    FileSignature,
    AlertCircle,
    Info,
    CheckCircle2,
    Clock,
    ShieldAlert,
    Store,
} from 'lucide-react';
import type { VoucherStatus } from '../../types';
import { useNavigation } from '../../context/NavigationContext';
import { marketService } from '../../services/marketService';
import { getMissingProfileHint, getRequiredSignatureProgress } from '../../utils/signatureHints';
import { findContactByDid, isExactSameUserId, isSameIdentity } from '../../utils/userIdHelper';
import { resolveStandardLocale } from '../../utils/standardI18n';
import { Card } from '../ui/Card';
import { HelpIcon } from '../ui/HelpIcon';
import { PageLayout } from '../ui/PageLayout';
import { PageLoadingState, PageErrorState } from '../ui/PageState';
import { AlertBanner } from '../ui/AlertBanner';
import { InfoRow } from '../ui/InfoRow';
import { Advanced } from '../ui/Advanced';
import { TechId } from '../ui/TechId';
import { CreatorSection } from '../voucher/CreatorSection';
import { PolicySection } from '../voucher/PolicySection';
import { TimelineSection } from '../voucher/TimelineSection';
import { GuarantorClaimPanel } from './GuarantorClaimPanel';
import {
    VoucherActionsPanel,
    VoucherHeaderActions,
    type VoucherStatusInfo,
} from './VoucherActionsPanel';
import { useVoucherDetails } from './useVoucherDetails';
import { VoucherDetailsModals } from './VoucherDetailsModals';

function getStatusInfo(status: VoucherStatus, t: (key: string) => string): VoucherStatusInfo {
    const statusKey = typeof status === 'string' ? status : Object.keys(status)[0] || 'unknown';
    switch (statusKey) {
        case 'active':
            return { id: 'active', label: t('voucher.statusActive'), color: 'text-emerald-600', bgColor: 'bg-emerald-50', icon: CheckCircle2 };
        case 'archived':
            return { id: 'archived', label: t('voucher.statusArchived'), color: 'text-gray-600', bgColor: 'bg-gray-50', icon: History };
        case 'incomplete':
            return { id: 'incomplete', label: t('voucher.statusIncomplete'), color: 'text-amber-600', bgColor: 'bg-amber-50', icon: Clock };
        case 'quarantined':
            return { id: 'quarantined', label: t('voucher.statusQuarantined'), color: 'text-rose-600', bgColor: 'bg-rose-50', icon: ShieldAlert };
        case 'endorsed':
            return { id: 'endorsed', label: t('voucher.statusEndorsed'), color: 'text-indigo-600', bgColor: 'bg-indigo-50', icon: FileSignature };
        case 'expired':
            return { id: 'expired', label: t('voucher.statusExpired'), color: 'text-orange-600', bgColor: 'bg-orange-50', icon: Clock };
        case 'pending_reconciliation':
            return { id: 'pending_reconciliation', label: t('voucher.statusPendingReconciliation'), color: 'text-amber-700', bgColor: 'bg-amber-50', icon: Clock };
        default:
            return { id: 'unknown', label: t('voucher.statusUnknown'), color: 'text-gray-600', bgColor: 'bg-gray-50', icon: Info };
    }
}

export function VoucherDetailsView() {
    const { t } = useTranslation();
    const { appState } = useNavigation();
    const voucherId = appState.view === 'voucher_details' ? appState.voucherId : '';
    const state = useVoucherDetails(voucherId);
    const [creatorMarketPerson, setCreatorMarketPerson] = useState<{
        did: string;
        activeAdsCount: number;
    } | null>(null);

    const creatorIdForMarket = state.details?.voucher?.creator?.id;
    const ownIdForMarket = state.ownUserId;
    const trustIsOwnVoucher = Boolean(state.details?.trust?.isOwnVoucher);
    useEffect(() => {
        let active = true;
        if (
            !creatorIdForMarket ||
            trustIsOwnVoucher ||
            isSameIdentity(creatorIdForMarket, ownIdForMarket) ||
            typeof marketService?.getMarketView !== 'function'
        ) {
            setCreatorMarketPerson(null);
            return () => {
                active = false;
            };
        }
        marketService
            .getMarketView()
            .then((snapshot) => {
                if (!active) return;
                const match = (snapshot?.people || []).find((p) =>
                    isExactSameUserId(p.did, creatorIdForMarket),
                );
                if (match) {
                    setCreatorMarketPerson({
                        did: match.did,
                        activeAdsCount: match.activeAds?.length ?? 0,
                    });
                } else {
                    setCreatorMarketPerson(null);
                }
            })
            .catch(() => {
                if (active) setCreatorMarketPerson(null);
            });
        return () => {
            active = false;
        };
    }, [creatorIdForMarket, ownIdForMarket, trustIsOwnVoucher]);

    const rawSignatures = state.details?.voucher?.signatures;
    const guarantorSignatures = useMemo(
        () =>
            (rawSignatures || []).filter(
                (s) => s.role === 'guarantor' && s.signerId && !isSameIdentity(s.signerId, state.ownUserId),
            ),
        [rawSignatures, state.ownUserId],
    );

    if (state.isLoading) {
        return (
            <PageLayout title={t('voucher.detailsTitle')} onBack={state.goBack}>
                <PageLoadingState message={t('common.loading')} />
            </PageLayout>
        );
    }

    if (state.errorMsg || !state.details || !state.details.voucher) {
        return (
            <PageLayout title={t('voucher.detailsTitle')} onBack={state.goBack}>
                <PageErrorState message={state.errorMsg || t('voucher.notFound')} />
            </PageLayout>
        );
    }

    const { details } = state;
    const voucher = details.voucher;
    const statusInfo = getStatusInfo(details.status, t);
    const targetUuid = voucher.voucherStandard.uuid;
    const matchedStandard =
        state.parsedStandards[targetUuid] ||
        Object.values(state.parsedStandards).find((s) => s.immutable.identity.uuid === targetUuid);

    const localizedStandard = resolveStandardLocale(matchedStandard, state.i18n.language);
    const rawDescription = localizedStandard?.description || '';
    const standardDescription = rawDescription
        .replace(/\{\{amount\}\}/g, voucher.nominalValue.amount || '1')
        .replace(/\b1 Minuten\b/g, '1 Minute');
    const standardFootnote = localizedStandard?.footnote || '';
    const allowPartialTransfers = matchedStandard?.immutable?.features?.allowPartialTransfers ?? false;

    const signatureHint =
        statusInfo.id === 'incomplete' && state.userProfile && matchedStandard
            ? getMissingProfileHint(matchedStandard, state.userProfile, t)
            : null;

    const signatureProgress = getRequiredSignatureProgress(voucher, matchedStandard, t);
    const guarantorProgress = statusInfo.id === 'incomplete' ? signatureProgress.summary : null;

    const isOwnVoucher =
        Boolean(details.trust?.isOwnVoucher) ||
        isSameIdentity(voucher.creator.id, state.ownUserId);
    const isEndorsed = statusInfo.id === 'endorsed';
    const isExpired = statusInfo.id === 'expired' || Boolean(details.isExpired);
    const canCourtesyRedeem = Boolean(details.canCourtesyRedeem);
    const hasTerminalTx = voucher.transactions.some(
        (tx) => tx.tType === 'redeem' || tx.tType === 'claim',
    );
    const hasRemainingBalance = Number.parseFloat(details.currentAmount || '0') > 0;
    const showExpiredGraceEndedBanner =
        isExpired &&
        !isOwnVoucher &&
        !isEndorsed &&
        !canCourtesyRedeem &&
        (statusInfo.id === 'active' || statusInfo.id === 'expired') &&
        !hasTerminalTx &&
        hasRemainingBalance;
    const canRedeemAtIssuer =
        statusInfo.id !== 'pending_reconciliation' &&
        ((statusInfo.id === 'active' && !isExpired) || (isExpired && canCourtesyRedeem)) &&
        !isOwnVoucher &&
        !isEndorsed &&
        Boolean(voucher.creator.id);
    const canClaimAtGuarantor =
        statusInfo.id === 'active' && !details.isExpired && !isOwnVoucher && guarantorSignatures.length > 0;
    const formatDateTime = (iso?: string) => (iso ? new Date(iso).toLocaleString() : t('common.na'));

    return (
        <PageLayout
            title={t('voucher.detailsTitle')}
            description={details.displayStandardName}
            onBack={state.goBack}
            actions={
                <VoucherHeaderActions
                    statusId={statusInfo.id}
                    canRedeemAtIssuer={canRedeemAtIssuer}
                    canClaimAtGuarantor={canClaimAtGuarantor}
                    isCheckingL2={state.isCheckingL2}
                    showJson={state.showJson}
                    onRedeemAtIssuer={() =>
                        state.navigate({
                            view: 'send_vouchers',
                            initialRecipientId: voucher.creator.id,
                            initialVoucherId: details.localInstanceId,
                            initialNote: t('voucher.redeemNoteDefault', {
                                voucherId: voucher.voucherId.slice(0, 8),
                            }),
                        })
                    }
                    onToggleClaimPanel={() => {
                        state.setClaimFeedback(null);
                        state.setClaimPanelOpen((prev) => !prev);
                    }}
                    onCheckL2Status={state.handleCheckL2Status}
                    onToggleJson={() => state.setShowJson((prev) => !prev)}
                />
            }
        >
            <div className="max-w-5xl mx-auto space-y-6">
                <VoucherActionsPanel
                    details={details}
                    statusInfo={statusInfo}
                    isQuarantined={state.isQuarantined}
                    proofId={state.proofId}
                    signatureImportFeedback={state.signatureImportFeedback}
                    onDismissSignatureFeedback={() => state.setSignatureImportFeedback(null)}
                    savedAskFilePath={state.savedAskFilePath}
                    onDismissSavedAskPath={() => state.setSavedAskFilePath(null)}
                    l2Status={state.l2Status}
                    l2Error={state.l2Error}
                    signatureHint={signatureHint}
                    guarantorProgress={guarantorProgress}
                    showJson={state.showJson}
                    onViewProof={(id) =>
                        state.navigate({ view: 'conflict_details', proofId: id, previousView: appState })
                    }
                    onOpenExportModal={() => state.setShowExportModal(true)}
                    onImportSignatureFile={state.handleImportSignatureFile}
                />

                {statusInfo.id === 'pending_reconciliation' && (
                    <AlertBanner
                        variant="warning"
                        data-testid="voucher-pending-reconciliation-banner"
                        icon={<Clock size={18} className="text-amber-600" />}
                        title={t('voucher.pendingReconciliationTitle')}
                    >
                        <div className="space-y-3 text-xs leading-relaxed">
                            <p>{t('voucher.pendingReconciliationDesc')}</p>
                            {state.confirmUnspentError && (
                                <p className="text-rose-700 font-semibold">{state.confirmUnspentError}</p>
                            )}
                            <div>
                                <button
                                    type="button"
                                    data-testid="confirm-restored-unspent-btn"
                                    disabled={state.isConfirmingUnspent}
                                    onClick={state.handleConfirmRestoredUnspent}
                                    className="px-3 py-1.5 rounded-xl bg-amber-600 text-white font-bold hover:bg-amber-700 disabled:opacity-60 transition-colors cursor-pointer"
                                >
                                    {t('voucher.confirmUnspentBtn')}
                                </button>
                            </div>
                        </div>
                    </AlertBanner>
                )}

                {isEndorsed && (
                    <AlertBanner
                        variant="info"
                        data-testid="voucher-endorsed-record-banner"
                        icon={<CheckCircle2 size={18} className="text-sky-600" />}
                        title={t('voucher.statusEndorsed')}
                    >
                        <p className="text-xs leading-relaxed">
                            {t('voucher.endorsedRecordBanner')}
                        </p>
                    </AlertBanner>
                )}

                {isExpired && !isOwnVoucher && !isEndorsed && canCourtesyRedeem && (
                    <AlertBanner
                        variant="info"
                        data-testid="voucher-expired-courtesy-banner"
                        icon={<Clock size={18} className="text-sky-600" />}
                        title={t('voucher.expiredCourtesyTitle', 'Gültigkeitsdatum überschritten')}
                    >
                        <div className="space-y-1 text-xs leading-relaxed">
                            <p>
                                {t('voucher.expiredCourtesyDesc', {
                                    days: details.expiredDays ?? 0,
                                    defaultValue:
                                        'Dieser Gutschein ist seit {{days}} Tagen abgelaufen. Eine Weitergabe an Dritte oder Inanspruchnahme von Bürgen ist nicht mehr möglich, er kann jedoch weiterhin aus Kulanz vollständig beim Ersteller eingelöst oder umgetauscht werden.',
                                })}
                            </p>
                            {details.pastL2Retention && (
                                <p className="text-amber-800 font-medium">
                                    {t(
                                        'voucher.expiredCourtesyPastRetention',
                                        'Hinweis: Das Online-Prüffenster ist bereits abgelaufen.',
                                    )}
                                </p>
                            )}
                        </div>
                    </AlertBanner>
                )}

                {showExpiredGraceEndedBanner && (
                    <AlertBanner
                        variant="warning"
                        data-testid="voucher-expired-grace-ended-banner"
                        icon={<Clock size={18} className="text-amber-600" />}
                        title={t('voucher.expiredCourtesyTitle', 'Gültigkeitsdatum überschritten')}
                    >
                        <p className="text-xs leading-relaxed">
                            {t('voucher.expiredCourtesyEndedDesc', {
                                days: details.expiredDays ?? 0,
                                defaultValue:
                                    'Dieser Gutschein ist seit {{days}} Tagen abgelaufen. Die 180-tägige Kulanzfrist ist abgelaufen, sodass er nicht mehr eingelöst werden kann.',
                            })}
                        </p>
                    </AlertBanner>
                )}

                {creatorMarketPerson && (
                    <div
                        data-testid="voucher-creator-market-banner"
                        className="p-3.5 rounded-2xl bg-emerald-50/70 border border-emerald-200 flex flex-wrap items-center justify-between gap-3"
                    >
                        <div className="flex items-center gap-2 text-xs text-emerald-900 font-medium">
                            <Store size={15} className="text-emerald-600 shrink-0" />
                            <span>
                                {creatorMarketPerson.activeAdsCount > 0
                                    ? t('voucher.creatorHasMarketOffers', {
                                          count: creatorMarketPerson.activeAdsCount,
                                          defaultValue:
                                              'Der Ersteller hat aktuell {{count}} aktive Angebote im Marktplatz.',
                                      })
                                    : t(
                                          'voucher.creatorHasMarketCard',
                                          'Visitenkarte des Erstellers im Marktplatz verfügbar.',
                                      )}
                            </span>
                        </div>
                        <button
                            type="button"
                            data-testid="voucher-creator-market-link"
                            onClick={() =>
                                state.navigate({
                                    view: 'marketplace',
                                    selectedDid: creatorMarketPerson.did,
                                })
                            }
                            className="px-3 py-1 rounded-xl bg-white border border-emerald-300 text-xs font-bold text-emerald-800 hover:bg-emerald-100/60 transition-colors cursor-pointer"
                        >
                            {t('voucher.viewCreatorOffersBtn', 'Angebote ansehen')}
                        </button>
                    </div>
                )}

                {state.claimFeedback && (
                    <AlertBanner
                        variant={state.claimFeedback.type}
                        onDismiss={() => state.setClaimFeedback(null)}
                    >
                        {state.claimFeedback.msg}
                    </AlertBanner>
                )}

                {state.claimPanelOpen && canClaimAtGuarantor && (
                    <GuarantorClaimPanel
                        details={details}
                        guarantorSignatures={guarantorSignatures}
                        allowPartialTransfers={allowPartialTransfers}
                        config={state.config}
                        protectAction={state.protectAction}
                        findMatchingStandardToml={state.findMatchingStandardToml}
                        onClose={() => state.setClaimPanelOpen(false)}
                        onFeedback={state.setClaimFeedback}
                        onRefreshDetails={state.refreshDetails}
                    />
                )}

                <div className="grid grid-cols-1 lg:grid-cols-3 gap-6">
                    <div className="lg:col-span-2 space-y-6">
                        <CreatorSection
                            creator={voucher.creator}
                            trustStatus={state.trustStatus}
                            isOwnVoucher={isOwnVoucher}
                            isContact={state.contacts.some((c) =>
                                isExactSameUserId(c.did, voucher.creator.id),
                            )}
                            onManageContact={() => {
                                state.setPendingContactDID(voucher.creator.id);
                                state.setExistingContact(
                                    findContactByDid(state.contacts, voucher.creator.id) || null,
                                );
                                state.setShowContactDialog(true);
                            }}
                        />
                        <PolicySection description={standardDescription} footnote={standardFootnote} />
                        <TimelineSection
                            signatures={voucher.signatures}
                            transactions={voucher.transactions}
                            displayCurrency={details.displayCurrency}
                            onRemoveSignature={state.setShowRemoveSignatureModal}
                            voucherStatus={details.status}
                        />
                    </div>

                    <div className="space-y-6">
                        {!isOwnVoucher && !details.trust?.blockedByOffender && (
                            <Card
                                className="border-none shadow-premium"
                                header={
                                    <div className="flex items-center justify-between w-full">
                                        <div className="flex items-center gap-2">
                                            <Shield size={16} className="text-theme-primary" />
                                            <span className="font-black text-xs uppercase tracking-widest">
                                                {t('voucher.trustCardTitle')}
                                            </span>
                                        </div>
                                        <HelpIcon topic="voucherTrust" size={13} />
                                    </div>
                                }
                            >
                                <div className="text-xs">
                                    {details.trust &&
                                    details.trust.shortestHops != null &&
                                    details.trust.trustPercent > 0 ? (
                                        <div>
                                            <p className="text-[10px] font-black uppercase text-theme-light mb-1.5">
                                                {t('voucher.trustPathLabel')}
                                            </p>
                                            <p className="font-medium text-theme-secondary flex items-center flex-wrap gap-1 leading-relaxed">
                                                {[
                                                    t('voucher.trustPathYou'),
                                                    ...(details.trust.bestPathNames || []),
                                                    `${voucher.creator.firstName || ''} ${voucher.creator.lastName || ''}`.trim() ||
                                                        t('voucher.trustPathIssuer'),
                                                ].map((entry, idx) => (
                                                    <Fragment key={`${idx}-${entry}`}>
                                                        {idx > 0 ? ' → ' : null}
                                                        {entry.startsWith('did:') || entry.includes('@did:') ? (
                                                            <Advanced
                                                                fallback={t('contacts.unknownPerson', 'Unbekannte Person')}
                                                            >
                                                                {entry}
                                                            </Advanced>
                                                        ) : (
                                                            entry
                                                        )}
                                                    </Fragment>
                                                ))}
                                            </p>
                                        </div>
                                    ) : (
                                        <p className="text-theme-light italic text-xs leading-relaxed">
                                            {t('voucher.trustNoPathHint')}
                                        </p>
                                    )}
                                </div>
                            </Card>
                        )}

                        <Card
                            className="border-none shadow-premium"
                            header={
                                <div className="flex items-center gap-2">
                                    <Info size={16} className="text-theme-primary" />
                                    <span className="font-black text-xs uppercase tracking-widest">
                                        {t('voucher.detailsHeader')}
                                    </span>
                                </div>
                            }
                        >
                            <div className="space-y-6">
                                <Advanced>
                                    <InfoRow label={t('voucher.idLabel')} icon={Shield}>
                                        <TechId value={voucher.voucherId} kind="voucher" />
                                    </InfoRow>
                                </Advanced>
                                <InfoRow label={t('voucher.issueDateLabel')} icon={Clock}>
                                    {formatDateTime(voucher.creationDate)}
                                </InfoRow>
                                <InfoRow label={t('voucher.validUntilLabel')} icon={AlertCircle}>
                                    {formatDateTime(voucher.validUntil || undefined)}
                                </InfoRow>
                                {voucher.requiredSignatures &&
                                    Object.keys(voucher.requiredSignatures).length > 0 &&
                                    signatureProgress.summary && (
                                        <InfoRow
                                            label={t(
                                                'voucher.details.requiredSignaturesLabel',
                                                'Required signatures',
                                            )}
                                            icon={FileSignature}
                                        >
                                            <span data-testid="voucher-details-required-signatures">
                                                {signatureProgress.summary}
                                            </span>
                                        </InfoRow>
                                    )}
                                <div className="pt-4 border-t border-theme-subtle/30 grid grid-cols-2 gap-4">
                                    <div className="text-center p-3 bg-theme-subtle/10 rounded-2xl">
                                        <p className="text-[9px] font-black uppercase text-theme-light mb-1">
                                            {t('voucher.divisibleLabel')}
                                        </p>
                                        <p className="text-xs font-bold">
                                            {allowPartialTransfers
                                                ? t('voucher.divisibleYes')
                                                : t('voucher.divisibleNo')}
                                        </p>
                                    </div>
                                    <div className="text-center p-3 bg-theme-subtle/10 rounded-2xl">
                                        <p className="text-[9px] font-black uppercase text-theme-light mb-1">
                                            {t('voucher.collateralLabel')}
                                        </p>
                                        <p className="text-xs font-bold">
                                            {voucher.collateral?.amount
                                                ? `${voucher.collateral.amount} ${voucher.collateral.abbreviation || voucher.collateral.unit}`
                                                : t('voucher.noCollateral')}
                                        </p>
                                    </div>
                                </div>
                            </div>
                        </Card>

                        {Boolean(voucher.layer2Anchor) &&
                            (state.l2Status?.status === 'offline' ||
                                state.l2Status?.status === 'no_servers' ||
                                state.l2Status?.status === 'inconclusive') && (
                                <AlertBanner
                                    variant="warning"
                                    data-testid="voucher-l2-unreachable-banner"
                                    icon={<AlertCircle size={18} className="text-amber-600" />}
                                    title={t(
                                        'voucher.l2UnreachableTitle',
                                        'Online-Absicherung derzeit nicht erreichbar'
                                    )}
                                >
                                    <div className="space-y-2.5 text-xs leading-relaxed">
                                        <p>{t('voucher.l2UnreachableDesc')}</p>
                                        <ul className="list-disc pl-4 space-y-1">
                                            <li>{t('voucher.l2UnreachableStepRetry')}</li>
                                            <li>{t('voucher.l2UnreachableStepOffline')}</li>
                                            <li>{t('voucher.l2UnreachableStepExchange')}</li>
                                        </ul>
                                        <div className="flex flex-wrap gap-2 pt-1">
                                            <button
                                                type="button"
                                                data-testid="voucher-l2-recheck-btn"
                                                disabled={state.isCheckingL2}
                                                onClick={state.handleCheckL2Status}
                                                className="px-3 py-1.5 rounded-xl text-xs font-bold bg-white/90 hover:bg-white text-amber-900 border border-amber-300 transition-colors disabled:opacity-50 cursor-pointer"
                                            >
                                                {state.isCheckingL2
                                                    ? t('voucher.checkingL2Status')
                                                    : t('voucher.l2UnreachableRecheckBtn')}
                                            </button>
                                            {canRedeemAtIssuer && (
                                                <button
                                                    type="button"
                                                    data-testid="voucher-l2-return-issuer-btn"
                                                    onClick={() =>
                                                        state.navigate({
                                                            view: 'send_vouchers',
                                                            initialRecipientId: voucher.creator.id,
                                                            initialVoucherId: details.localInstanceId,
                                                            initialNote: t('voucher.l2UnreachableReturnNote', {
                                                                voucherId: voucher.voucherId.slice(0, 8),
                                                            }),
                                                        })
                                                    }
                                                    className="px-3 py-1.5 rounded-xl text-xs font-bold bg-amber-600 hover:bg-amber-700 text-white transition-colors cursor-pointer"
                                                >
                                                    {t('voucher.l2UnreachableReturnIssuerBtn')}
                                                </button>
                                            )}
                                        </div>
                                    </div>
                                </AlertBanner>
                            )}
                    </div>
                </div>
            </div>

            <VoucherDetailsModals
                voucherId={voucherId}
                voucher={voucher}
                config={state.config}
                contacts={state.contacts}
                protectAction={state.protectAction}
                showExportModal={state.showExportModal}
                missingSignaturesSummary={guarantorProgress}
                onCloseExportModal={() => state.setShowExportModal(false)}
                onConfigRefresh={state.setConfig}
                onAskSaved={state.setSavedAskFilePath}
                pendingSigImport={state.pendingSigImport}
                sigContainerPassword={state.sigContainerPassword}
                sigPasswordError={state.sigPasswordError}
                onSigContainerPasswordChange={state.setSigContainerPassword}
                onSigPasswordError={state.setSigPasswordError}
                onExecuteSigAttachment={state.executeSignatureAttachment}
                onCancelSigImport={() => {
                    state.setPendingSigImport(null);
                    state.setSigContainerPassword('');
                    state.setSigPasswordError('');
                }}
                showContactDialog={state.showContactDialog}
                pendingContactDID={state.pendingContactDID}
                existingContact={state.existingContact}
                onCloseContactDialog={() => {
                    state.setShowContactDialog(false);
                    state.setPendingContactDID(null);
                    state.setExistingContact(null);
                }}
                onContactsUpdated={state.setContacts}
                onRefreshDetails={state.refreshDetails}
                showRemoveSignatureModal={state.showRemoveSignatureModal}
                isRemovingSignature={state.isRemovingSignature}
                onConfirmRemoveSignature={state.handleRemoveSignature}
                onCancelRemoveSignature={() => state.setShowRemoveSignatureModal(null)}
            />
        </PageLayout>
    );
}
