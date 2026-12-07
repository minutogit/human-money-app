// src/components/marketplace/MineTab.tsx
import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
    User,
    Edit3,
    Plus,
    Clock,
    Calendar,
    Tag,
    Trash2,
    RefreshCw,
    AlertCircle,
    ChevronDown,
    ChevronUp,
    MessageSquare,
} from 'lucide-react';
import {
    FrontendMyAd,
    FrontendMyMarketProfile,
    FrontendPostInboxSummary,
} from '../../types';
import { Button } from '../ui/Button';
import { ConfirmationModal } from '../ui/ConfirmationModal';
import { Advanced } from '../ui/Advanced';
import { MyProfileCard } from '../profile/MyProfileCard';
import { formatEventDateTime, getAdKindBadgeClass } from '../../utils/adEventFormat';
import { formatAdPricing } from '../../utils/adPricing';

export interface MineTabProps {
    myProfile: FrontendMyMarketProfile;
    inbox: FrontendPostInboxSummary;
    onOpenProfileEditor: () => void;
    onOpenShareCard: () => void;
    onTogglePublished: (published: boolean) => Promise<void>;
    onCreateAd: () => void;
    onEditAd: (ad: FrontendMyAd) => void;
    onToggleAdPublished?: (ad: FrontendMyAd, published: boolean) => Promise<void> | void;
    onRenewAd: (ad: FrontendMyAd) => void;
    onQuickRenewAd?: (ad: FrontendMyAd) => Promise<void> | void;
    onDeleteAd: (id: string) => Promise<void>;
    onOpenAdMessages?: (adId: string) => void;
}

export const MineTab: React.FC<MineTabProps> = ({
    myProfile,
    inbox,
    onOpenProfileEditor,
    onOpenShareCard,
    onTogglePublished,
    onCreateAd,
    onEditAd,
    onToggleAdPublished,
    onRenewAd,
    onQuickRenewAd,
    onDeleteAd,
    onOpenAdMessages,
}) => {
    const { t, i18n } = useTranslation();
    const [isExpiredOpen, setIsExpiredOpen] = useState(false);
    const [confirmDeleteAdId, setConfirmDeleteAdId] = useState<string | null>(null);
    const [isDeletingAd, setIsDeletingAd] = useState(false);

    // Separate draft, published active, and expired ads
    const draftAds = myProfile.ads.filter((a) => !a.published);
    const publishedAds = myProfile.ads.filter((a) => a.published && a.status === 'active');
    const expiredAds = myProfile.ads.filter((a) => a.published && a.status === 'expired');
    const expiringPublishedCount = publishedAds.filter(
        (ad) => ad.kind !== 'event' && ad.daysLeft <= 14,
    ).length;

    const renderKindBadge = (ad: FrontendMyAd) => {
        const kindLabel =
            ad.kind === 'offer'
                ? t('marketplace.adKindOffer', 'Angebot')
                : ad.kind === 'request'
                    ? t('marketplace.adKindRequest', 'Gesuch')
                    : t('marketplace.adKindEvent', 'Termin');
        return (
            <span
                className={`inline-flex items-center px-2 py-0.5 rounded-full text-[10px] font-bold uppercase tracking-wider ${getAdKindBadgeClass(ad.kind)}`}
            >
                {kindLabel}
            </span>
        );
    };

    const renderTimingBadge = (ad: FrontendMyAd) => {
        const isEvent = ad.kind === 'event';
        if (isEvent && ad.eventAt) {
            return (
                <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs font-semibold bg-violet-50 text-violet-800 border border-violet-200">
                    <Calendar size={11} className="text-violet-600" />
                    <span>{formatEventDateTime(ad.eventAt, ad.eventAllDay, i18n.language)}</span>
                </span>
            );
        }
        const isExpiringSoon = !isEvent && ad.daysLeft <= 14;
        return (
            <span
                className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs font-semibold ${
                    isExpiringSoon
                        ? 'bg-amber-50 text-amber-800 border border-amber-200'
                        : 'bg-bg-app text-theme-light border border-theme-subtle'
                }`}
            >
                <Clock size={11} className={isExpiringSoon ? 'text-amber-600' : 'text-theme-light'} />
                <span>
                    {ad.daysLeft === 1
                        ? t('marketplace.oneDayLeft', 'noch 1 Tag')
                        : t('marketplace.daysLeft', 'noch {{count}} Tage', {
                              count: ad.daysLeft,
                          })}
                </span>
            </span>
        );
    };

    const threads = inbox.messageThreads || [];
    const renderAdMessagesPill = (adId: string) => {
        const matching = threads.filter(
            (thread) => thread.context.kind === 'ad' && thread.context.adId === adId,
        );
        if (matching.length === 0) return null;
        const unread = matching.filter((thread) => thread.unread).length;
        return (
            <button
                type="button"
                data-testid={`ad-messages-pill-${adId}`}
                onClick={() => onOpenAdMessages?.(adId)}
                title={t('marketplace.openAdMessagesTooltip', 'Nachrichten zu diesem Inserat öffnen')}
                className={`inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-[11px] font-bold border transition-colors cursor-pointer ${
                    unread > 0
                        ? 'bg-theme-primary text-white border-theme-primary'
                        : 'bg-theme-primary/10 text-theme-primary border-theme-primary/25 hover:bg-theme-primary/20'
                }`}
            >
                <MessageSquare size={11} />
                <span>
                    {unread > 0
                        ? `${matching.length} · ${unread} ${t('common.newBadge', 'Neu')}`
                        : matching.length}
                </span>
            </button>
        );
    };

    return (
        <div className="space-y-8">
            {/* ======================================================== */}
            {/* (a) Meine Visitenkarte                                  */}
            {/* ======================================================== */}
            <div className="space-y-3">
                <div className="flex items-center justify-between">
                    <div>
                        <h3 className="text-xs font-black uppercase tracking-wider text-theme-secondary flex items-center gap-2">
                            <User size={14} className="text-theme-primary" />
                            <span>{t('marketplace.myBusinessCardTitle', 'Meine Visitenkarte')}</span>
                        </h3>
                        <p className="text-[11px] text-theme-light mt-0.5">
                            {t('marketplace.myBusinessCardSubtitle', 'Was ich dauerhaft anbiete')}
                        </p>
                    </div>
                </div>

                <MyProfileCard
                    myProfile={myProfile}
                    onEdit={onOpenProfileEditor}
                    onShare={onOpenShareCard}
                    onTogglePublished={onTogglePublished}
                />
            </div>

            {/* ======================================================== */}
            {/* (b) Meine Inserate                                      */}
            {/* ======================================================== */}
            <div className="space-y-4">
                <div className="flex items-center justify-between gap-2 flex-wrap">
                    <div className="flex items-center gap-2 flex-wrap">
                        <h3 className="text-xs font-black uppercase tracking-wider text-theme-secondary flex items-center gap-2">
                            <Tag size={14} className="text-theme-primary" />
                            <span>{t('marketplace.myAdsTitle', 'Meine Inserate')}</span>
                            <span className="text-theme-light font-normal">({publishedAds.length + draftAds.length})</span>
                        </h3>
                        {expiringPublishedCount > 0 && (
                            <span
                                data-testid="mine-expiring-ads-chip"
                                className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-semibold bg-amber-50 text-amber-800 border border-amber-200/80"
                            >
                                <Clock size={11} className="text-amber-600 shrink-0" />
                                <span>
                                    {expiringPublishedCount === 1
                                        ? t('marketplace.expiringAdsChipSingle', '1 läuft bald ab')
                                        : t('marketplace.expiringAdsChip', '{{count}} laufen bald ab', {
                                              count: expiringPublishedCount,
                                          })}
                                </span>
                            </span>
                        )}
                    </div>
                    <Button
                        size="xs"
                        variant="primary"
                        onClick={onCreateAd}
                        className="flex items-center gap-1"
                        data-testid="create-ad-btn"
                    >
                        <Plus size={14} />
                        <span>{t('marketplace.createAdBtn', 'Inserat aufgeben')}</span>
                    </Button>
                </div>

                {!myProfile.published && publishedAds.length > 0 && (
                    <div
                        className="p-3.5 rounded-2xl bg-amber-50 border border-amber-200 text-xs text-amber-900 flex items-start gap-2.5"
                        data-testid="ads-hidden-card-unpublished-hint"
                    >
                        <AlertCircle size={15} className="text-amber-600 shrink-0 mt-0.5" />
                        <span className="leading-relaxed">
                            {t(
                                'marketplace.adsHiddenBecauseCardUnpublishedHint',
                                'Deine Visitenkarte ist aktuell auf „Nur lokal“ gestellt. Deine Inserate sind für andere erst sichtbar, wenn du deine Visitenkarte veröffentlichst.',
                            )}
                        </span>
                    </div>
                )}

                {publishedAds.length === 0 && draftAds.length === 0 && (
                    <div className="p-6 rounded-2xl bg-bg-app border border-theme-subtle text-center space-y-2">
                        <p className="text-xs text-theme-light">
                            {t('marketplace.noOwnActiveAds', 'Aktuell hast du keine aktiven Inserate auf der Pinnwand.')}
                        </p>
                    </div>
                )}

                {publishedAds.length > 0 && (
                    <div className="space-y-3" data-testid="published-ads-section">
                        {draftAds.length > 0 && (
                            <div className="flex items-center gap-1.5 text-[11px] font-bold uppercase tracking-wider text-emerald-800">
                                <span className="w-2 h-2 rounded-full bg-emerald-500" />
                                <span>{t('marketplace.publishedAdsSection', 'Veröffentlicht')}</span>
                                <span className="text-theme-light font-normal">({publishedAds.length})</span>
                            </div>
                        )}
                        {publishedAds.map((ad) => {
                            const isEvent = ad.kind === 'event';
                            const isExpiringSoon = !isEvent && ad.daysLeft <= 14;
                            return (
                                <div
                                    key={ad.id}
                                    className={`p-4 sm:p-5 rounded-2xl flex flex-col lg:flex-row items-start lg:items-center justify-between gap-4 shadow-xs border ${
                                        isExpiringSoon
                                            ? 'bg-amber-50/35 border-amber-300/80'
                                            : 'bg-white border-theme-subtle'
                                    }`}
                                    data-testid={`my-active-ad-${ad.id}`}
                                >
                                    <div className="space-y-1.5 min-w-0 flex-1 w-full">
                                        <div className="flex items-center gap-2 flex-wrap">
                                            {renderKindBadge(ad)}
                                            <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-bold bg-emerald-50 text-emerald-700 border border-emerald-200">
                                                <span className="w-1.5 h-1.5 rounded-full bg-emerald-500" />
                                                <span>{t('marketplace.publishedBadge', 'Veröffentlicht')}</span>
                                            </span>
                                            {renderTimingBadge(ad)}
                                            {ad.pricing && (
                                                <span className="inline-flex items-center px-2 py-0.5 rounded-full text-[10px] font-bold bg-theme-primary/10 text-theme-primary">
                                                    {formatAdPricing(ad.pricing, t)}
                                                </span>
                                            )}
                                        </div>

                                        <h4 className="text-sm font-bold text-theme-secondary truncate max-w-lg">
                                            {ad.title}
                                        </h4>
                                        {ad.text && (
                                            <p className="text-xs text-theme-light line-clamp-1 max-w-lg">
                                                {ad.text}
                                            </p>
                                        )}
                                    </div>

                                    {/* Action buttons */}
                                    <div className="flex items-center gap-2 flex-wrap w-full lg:w-auto lg:justify-end">
                                        {renderAdMessagesPill(ad.id)}
                                        {onToggleAdPublished && (
                                            <Button
                                                size="xs"
                                                variant="outline"
                                                onClick={() => onToggleAdPublished(ad, false)}
                                                className="flex items-center gap-1"
                                                data-testid={`unpublish-ad-${ad.id}`}
                                            >
                                                <span>{t('marketplace.pauseAdBtn', 'Pausieren')}</span>
                                            </Button>
                                        )}
                                        <Button
                                            size="xs"
                                            variant="outline"
                                            onClick={() => onEditAd(ad)}
                                            className="flex items-center gap-1"
                                        >
                                            <Edit3 size={13} />
                                            <span>{t('marketplace.editBtn', 'Bearbeiten')}</span>
                                        </Button>
                                        {!isEvent && (
                                            <>
                                                <Button
                                                    size="xs"
                                                    variant="outline"
                                                    onClick={() => (onQuickRenewAd ? onQuickRenewAd(ad) : onRenewAd(ad))}
                                                    className={`flex items-center gap-1 ${
                                                        isExpiringSoon
                                                            ? 'border-amber-300 bg-amber-50/70 text-amber-900 hover:bg-amber-100'
                                                            : ''
                                                    }`}
                                                    data-testid={`quick-renew-ad-${ad.id}`}
                                                >
                                                    <RefreshCw size={13} />
                                                    <span>{t('marketplace.quickRenew90Btn', '+90 Tage')}</span>
                                                </Button>
                                                <Advanced>
                                                    <Button
                                                        size="xs"
                                                        variant="outline"
                                                        onClick={() => onRenewAd(ad)}
                                                        className="flex items-center gap-1"
                                                        data-testid={`custom-renew-ad-${ad.id}`}
                                                    >
                                                        <Clock size={13} />
                                                        <span>{t('marketplace.renewBtn', 'Verlängern')}</span>
                                                    </Button>
                                                </Advanced>
                                            </>
                                        )}
                                        <Button
                                            size="xs"
                                            variant="outline"
                                            onClick={() => setConfirmDeleteAdId(ad.id)}
                                            className="text-rose-600 hover:bg-rose-50 border-rose-200"
                                            title={t('marketplace.deleteBtn', 'Löschen')}
                                        >
                                            <Trash2 size={13} />
                                        </Button>
                                    </div>
                                </div>
                            );
                        })}
                    </div>
                )}

                {draftAds.length > 0 && (
                    <div className="space-y-3" data-testid="draft-ads-section">
                        <div className="flex items-center gap-1.5 text-[11px] font-bold uppercase tracking-wider text-slate-600">
                            <span className="w-2 h-2 rounded-full bg-slate-400" />
                            <span>{t('marketplace.draftAdsSection', 'Entwürfe (nur lokal)')}</span>
                            <span className="text-theme-light font-normal">({draftAds.length})</span>
                        </div>
                        {draftAds.map((ad) => {
                            const isExpiredEventDraft = ad.kind === 'event' && ad.status === 'expired';
                            return (
                                <div
                                    key={ad.id}
                                    className="p-4 sm:p-5 rounded-2xl bg-slate-50/80 border border-dashed border-slate-300 flex flex-col lg:flex-row items-start lg:items-center justify-between gap-4"
                                    data-testid={`my-draft-ad-${ad.id}`}
                                >
                                    <div className="space-y-1.5 min-w-0 flex-1 w-full">
                                        <div className="flex items-center gap-2 flex-wrap">
                                            {renderKindBadge(ad)}
                                            <span
                                                className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-bold bg-slate-200/80 text-slate-700 border border-slate-300"
                                                data-testid={`ad-draft-badge-${ad.id}`}
                                            >
                                                <span className="w-1.5 h-1.5 rounded-full bg-slate-500" />
                                                <span>{t('marketplace.adDraftBadge', 'Entwurf · Nur lokal')}</span>
                                            </span>
                                            {renderTimingBadge(ad)}
                                            {ad.pricing && (
                                                <span className="inline-flex items-center px-2 py-0.5 rounded-full text-[10px] font-bold bg-theme-primary/10 text-theme-primary">
                                                    {formatAdPricing(ad.pricing, t)}
                                                </span>
                                            )}
                                        </div>

                                        <h4 className="text-sm font-bold text-theme-secondary truncate max-w-lg">
                                            {ad.title}
                                        </h4>
                                        {ad.text && (
                                            <p className="text-xs text-theme-light line-clamp-1 max-w-lg">
                                                {ad.text}
                                            </p>
                                        )}
                                    </div>

                                    {/* Draft actions */}
                                    <div className="flex items-center gap-2 flex-wrap w-full lg:w-auto lg:justify-end">
                                        {renderAdMessagesPill(ad.id)}
                                        {isExpiredEventDraft ? (
                                            <Button
                                                size="xs"
                                                variant="primary"
                                                onClick={() => onEditAd(ad)}
                                                className="flex items-center gap-1"
                                                data-testid={`publish-ad-${ad.id}`}
                                            >
                                                <Edit3 size={13} />
                                                <span>{t('marketplace.rescheduleBtn', 'Neu ansetzen')}</span>
                                            </Button>
                                        ) : (
                                            onToggleAdPublished && (
                                                <Button
                                                    size="xs"
                                                    variant="primary"
                                                    onClick={() => onToggleAdPublished(ad, true)}
                                                    className="flex items-center gap-1"
                                                    data-testid={`publish-ad-${ad.id}`}
                                                >
                                                    <span>{t('marketplace.publishAdBtn', 'Veröffentlichen')}</span>
                                                </Button>
                                            )
                                        )}
                                        <Button
                                            size="xs"
                                            variant="outline"
                                            onClick={() => onEditAd(ad)}
                                            className="flex items-center gap-1"
                                        >
                                            <Edit3 size={13} />
                                            <span>{t('marketplace.editBtn', 'Bearbeiten')}</span>
                                        </Button>
                                        <Button
                                            size="xs"
                                            variant="outline"
                                            onClick={() => setConfirmDeleteAdId(ad.id)}
                                            className="text-rose-600 hover:bg-rose-50 border-rose-200"
                                            title={t('marketplace.deleteBtn', 'Löschen')}
                                        >
                                            <Trash2 size={13} />
                                        </Button>
                                    </div>
                                </div>
                            );
                        })}
                    </div>
                )}

                {/* Collapsible Expired Ads */}
                {expiredAds.length > 0 && (
                    <div className="border border-theme-subtle rounded-2xl overflow-hidden bg-bg-app/40">
                        <button
                            type="button"
                            onClick={() => setIsExpiredOpen(!isExpiredOpen)}
                            className="w-full p-4 flex items-center justify-between text-left text-xs font-bold text-theme-secondary hover:bg-bg-app transition-colors"
                        >
                            <span className="flex items-center gap-2">
                                <AlertCircle size={15} className="text-theme-light" />
                                <span>{t('marketplace.expiredAdsSection', 'Abgelaufen ({{count}})', { count: expiredAds.length })}</span>
                            </span>
                            {isExpiredOpen ? <ChevronUp size={16} /> : <ChevronDown size={16} />}
                        </button>

                        {isExpiredOpen && (
                            <div className="p-4 pt-0 space-y-3">
                                {expiredAds.map((ad) => (
                                    <div
                                        key={ad.id}
                                        className="p-3.5 rounded-xl bg-white border border-theme-subtle flex flex-col sm:flex-row items-start sm:items-center justify-between gap-3 text-xs opacity-75"
                                    >
                                        <div className="min-w-0">
                                            <div className="flex items-center gap-2">
                                                <span className="text-[10px] font-bold uppercase text-slate-500">
                                                    {ad.kind === 'offer'
                                                        ? t('marketplace.adKindOffer', 'Angebot')
                                                        : ad.kind === 'request'
                                                            ? t('marketplace.adKindRequest', 'Gesuch')
                                                            : t('marketplace.adKindEvent', 'Termin')}
                                                </span>
                                                <h5 className="font-bold text-theme-secondary truncate max-w-sm">
                                                    {ad.title}
                                                </h5>
                                            </div>
                                        </div>
                                        <div className="flex items-center gap-2 self-end sm:self-auto shrink-0">
                                            {renderAdMessagesPill(ad.id)}
                                            {ad.kind === 'event' ? (
                                                <Button
                                                    size="xs"
                                                    variant="outline"
                                                    onClick={() => onEditAd(ad)}
                                                    className="flex items-center gap-1"
                                                    data-testid={`edit-expired-ad-${ad.id}`}
                                                >
                                                    <Edit3 size={12} />
                                                    <span>{t('marketplace.rescheduleBtn', 'Neu ansetzen')}</span>
                                                </Button>
                                            ) : (
                                                <>
                                                    <Button
                                                        size="xs"
                                                        variant="outline"
                                                        onClick={() => (onQuickRenewAd ? onQuickRenewAd(ad) : onRenewAd(ad))}
                                                        className="flex items-center gap-1"
                                                        data-testid={`quick-renew-ad-${ad.id}`}
                                                    >
                                                        <RefreshCw size={12} />
                                                        <span>{t('marketplace.quickRenew90Btn', '+90 Tage')}</span>
                                                    </Button>
                                                    <Advanced>
                                                        <Button
                                                            size="xs"
                                                            variant="outline"
                                                            onClick={() => onRenewAd(ad)}
                                                            className="flex items-center gap-1"
                                                            data-testid={`custom-renew-ad-${ad.id}`}
                                                        >
                                                            <Clock size={12} />
                                                            <span>{t('marketplace.republishBtn', 'Erneut veröffentlichen')}</span>
                                                        </Button>
                                                    </Advanced>
                                                </>
                                            )}
                                            <Button
                                                size="xs"
                                                variant="outline"
                                                onClick={() => setConfirmDeleteAdId(ad.id)}
                                                className="text-rose-600 hover:bg-rose-50"
                                            >
                                                <Trash2 size={12} />
                                            </Button>
                                        </div>
                                    </div>
                                ))}
                            </div>
                        )}
                    </div>
                )}
            </div>

            <ConfirmationModal
                isOpen={confirmDeleteAdId !== null}
                title={t('marketplace.deleteBtn', 'Löschen')}
                description={t('common.deleteConfirm', 'Diesen Eintrag wirklich dauerhaft löschen?')}
                confirmText={t('marketplace.deleteBtn', 'Löschen')}
                cancelText={t('common.cancel', 'Abbrechen')}
                confirmVariant="danger"
                isProcessing={isDeletingAd}
                onCancel={() => setConfirmDeleteAdId(null)}
                onConfirm={async () => {
                    if (!confirmDeleteAdId) return;
                    setIsDeletingAd(true);
                    try {
                        await onDeleteAd(confirmDeleteAdId);
                        setConfirmDeleteAdId(null);
                    } finally {
                        setIsDeletingAd(false);
                    }
                }}
            />
        </div>
    );
};
