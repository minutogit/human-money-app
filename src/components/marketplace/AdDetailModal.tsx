// src/components/marketplace/AdDetailModal.tsx
import React from 'react';
import { useTranslation } from 'react-i18next';
import {
    ArrowRight,
    Calendar,
    Clock,
    Edit3,
    Globe,
    Image as ImageIcon,
    ImageOff,
    MapPin,
    MessageSquare,
    Tag,
} from 'lucide-react';
import { AD_CATEGORY_LABEL_KEYS, Ad } from '../../types';
import type { ResolvedCreatorBalance } from '../../hooks/useCreatorBalances';
import { formatEventDateTime, getAdKindBadgeClass } from '../../utils/adEventFormat';
import { formatAdPricing } from '../../utils/adPricing';
import { truncateUserId } from '../../utils/userIdHelper';
import { CreatorBalanceBadge } from '../common/CreatorBalanceBadge';
import { Advanced } from '../ui/Advanced';
import { Button } from '../ui/Button';
import { ModalShell } from '../ui/ModalShell';
import { TrustBadge } from '../ui/TrustBadge';
import { UserAvatar } from '../ui/UserAvatar';

export interface AdTrustDto {
    score: number;
    trustPercent: number;
    isOwnVoucher: boolean;
    blockedByOffender: boolean;
    additionalPathsCount: number;
    viaGuarantor: boolean;
    bestPathNames: string[];
}

export interface AdDetailModalProps {
    isOpen: boolean;
    onClose: () => void;
    ad: Ad;
    ownerDid: string;
    displayName: string;
    ownerPictureUrl?: string | null;
    trustDto: AdTrustDto | null;
    kindLabel: string;
    effectiveDaysLeft: number;
    isEvent: boolean;
    isExpiringSoon: boolean;
    locationLabel: string;
    isOwn?: boolean;
    allowInquiries?: boolean;
    creatorBalance?: ResolvedCreatorBalance | null;
    imageUri: string | null;
    imageFailed: boolean;
    isImageLoading: boolean;
    shouldAutoLoad: boolean;
    isWifiBlocked: boolean;
    manualLoadRequested: boolean;
    onRequestManualLoad: () => void;
    onImageError: () => void;
    onEditOwnAd?: (ad: Ad) => void;
    onInquire?: (ad: Ad, ownerDid: string, ownerName: string) => void;
    onPay?: (ownerDid: string) => void;
    onOwnerClick?: (ownerDid: string, isOwn?: boolean) => void;
}

export const AdDetailModal: React.FC<AdDetailModalProps> = ({
    isOpen,
    onClose,
    ad,
    ownerDid,
    displayName,
    ownerPictureUrl,
    trustDto,
    kindLabel,
    effectiveDaysLeft,
    isEvent,
    isExpiringSoon,
    locationLabel,
    isOwn,
    allowInquiries,
    creatorBalance,
    imageUri,
    imageFailed,
    isImageLoading,
    shouldAutoLoad,
    isWifiBlocked,
    manualLoadRequested,
    onRequestManualLoad,
    onImageError,
    onEditOwnAd,
    onInquire,
    onPay,
    onOwnerClick,
}) => {
    const { t, i18n } = useTranslation();

    const showInquireBtn = Boolean(
        !isOwn && (ad.allowInquiries ?? allowInquiries ?? true) && onInquire,
    );
    const showPayBtn = Boolean(!isOwn && onPay);
    const showEditBtn = Boolean(isOwn && onEditOwnAd);

    const expiryDateString = new Date(ad.expiresAt * 1000).toLocaleDateString();

    const ownerContent = (
        <div className="flex items-center justify-between gap-3 w-full">
            <div className="flex items-center gap-2.5 min-w-0">
                <UserAvatar
                    size={36}
                    pictureUrl={ownerPictureUrl}
                    name={displayName}
                    rounded="full"
                />
                <div className="min-w-0 text-left">
                    <span className="text-sm font-bold text-theme-secondary group-hover:text-theme-primary truncate block transition-colors">
                        {displayName}
                    </span>
                    <Advanced>
                        <span className="text-[11px] font-mono text-theme-light truncate block">
                            {truncateUserId(ownerDid)}
                        </span>
                    </Advanced>
                </div>
                {!isOwn && <TrustBadge trust={trustDto} size="sm" binaryTrust />}
            </div>
            {onOwnerClick && (
                <span className="inline-flex items-center gap-1 text-xs font-semibold text-theme-primary shrink-0">
                    <span>
                        {isOwn
                            ? t('marketplace.myOfferBtn', 'Mein Angebot')
                            : t('marketplace.viewPersonCard', 'Visitenkarte ansehen')}
                    </span>
                    <ArrowRight size={13} />
                </span>
            )}
        </div>
    );

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={onClose}
            maxWidth="lg"
            title={
                <div className="flex items-center gap-1.5 flex-wrap pb-2.5 border-b border-theme-subtle/40">
                    <span
                        className={`inline-flex items-center px-2.5 py-0.5 rounded-full text-[11px] font-bold uppercase tracking-wider ${getAdKindBadgeClass(ad.kind)}`}
                        data-testid="ad-detail-kind-badge"
                    >
                        {kindLabel}
                    </span>
                    {ad.category && ad.category !== 'other' && (
                        <span
                            className="inline-flex items-center px-2 py-0.5 rounded-full text-[11px] font-semibold bg-bg-app text-theme-secondary border border-theme-subtle"
                            data-testid="ad-detail-category-badge"
                        >
                            {t(AD_CATEGORY_LABEL_KEYS[ad.category])}
                        </span>
                    )}
                    {isOwn && (
                        <span
                            className="inline-flex items-center px-2.5 py-0.5 rounded-full text-[11px] font-bold bg-amber-50 text-amber-800 border border-amber-200"
                            data-testid="ad-detail-own-badge"
                        >
                            {t('marketplace.myAdBadge', 'Mein Inserat')}
                        </span>
                    )}
                    {ad.isRemote ? (
                        <span
                            className="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-[11px] font-semibold bg-indigo-50 text-indigo-700 border border-indigo-200"
                            data-testid="ad-detail-remote-badge"
                        >
                            <Globe size={11} />
                            <span>{t('marketplace.remoteBadge', 'Ortsunabhängig')}</span>
                        </span>
                    ) : locationLabel ? (
                        <span
                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-medium bg-bg-app text-theme-light border border-theme-subtle"
                            data-testid="ad-detail-location-badge"
                        >
                            <MapPin size={11} className="shrink-0" />
                            <span>{locationLabel}</span>
                        </span>
                    ) : null}
                    {isEvent && ad.eventAt && (
                        <span
                            className="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-xs font-semibold bg-violet-50 text-violet-800 border border-violet-200"
                            data-testid="ad-detail-event-date-badge"
                        >
                            <Calendar size={12} className="text-violet-600 shrink-0" />
                            <span>{formatEventDateTime(ad.eventAt, ad.eventAllDay, i18n.language)}</span>
                        </span>
                    )}
                </div>
            }
            footer={
                <div className="flex flex-wrap items-center justify-end gap-2 w-full">
                    {isOwn ? (
                        <>
                            <Button size="sm" variant="secondary" onClick={onClose}>
                                {t('common.close', 'Schließen')}
                            </Button>
                            {showEditBtn && onEditOwnAd && (
                                <Button
                                    size="sm"
                                    variant="primary"
                                    onClick={() => {
                                        onClose();
                                        onEditOwnAd(ad);
                                    }}
                                    className="flex items-center gap-1.5"
                                    data-testid="ad-edit-own-btn"
                                >
                                    <Edit3 size={14} />
                                    <span>{t('common.edit', 'Bearbeiten')}</span>
                                </Button>
                            )}
                        </>
                    ) : (
                        <>
                            {!showInquireBtn && !showPayBtn && (
                                <Button size="sm" variant="secondary" onClick={onClose}>
                                    {t('common.close', 'Schließen')}
                                </Button>
                            )}
                            {showInquireBtn && onInquire && (
                                <Button
                                    size="sm"
                                    variant="outline"
                                    onClick={() => {
                                        onClose();
                                        onInquire(ad, ownerDid, displayName);
                                    }}
                                    className="flex items-center gap-1.5"
                                >
                                    <MessageSquare size={14} />
                                    <span>{t('marketplace.inquireBtn', 'Anfragen')}</span>
                                </Button>
                            )}
                            {showPayBtn && onPay && (
                                <Button
                                    size="sm"
                                    variant="primary"
                                    onClick={() => {
                                        onClose();
                                        onPay(ownerDid);
                                    }}
                                    className="flex items-center gap-1"
                                >
                                    <span>{t('marketplace.payBtn', 'Gutschein senden')}</span>
                                    <ArrowRight size={14} />
                                </Button>
                            )}
                        </>
                    )}
                </div>
            }
        >
            <div className="space-y-3.5">
                <h2 className="text-lg font-bold text-theme-secondary leading-snug break-words">
                    {ad.title}
                </h2>
                {ad.imageToken && (
                    imageUri && !imageFailed ? (
                        <img
                            src={imageUri}
                            alt={ad.title}
                            data-testid="ad-detail-image"
                            className="w-full max-h-[50vh] object-contain rounded-2xl bg-bg-app border border-theme-subtle/50"
                            onError={onImageError}
                        />
                    ) : imageFailed ? (
                        <div
                            data-testid="ad-detail-image-unavailable"
                            className="flex items-center gap-2 px-3 py-2.5 rounded-xl bg-bg-app border border-theme-subtle/60 text-theme-light text-xs"
                        >
                            <ImageOff size={15} className="shrink-0 text-theme-light/70" />
                            <span>{t('marketplace.imageUnavailable', 'Bild nicht mehr verfügbar')}</span>
                        </div>
                    ) : !shouldAutoLoad && !manualLoadRequested ? (
                        <div
                            data-testid="ad-detail-image-placeholder"
                            className="flex flex-col sm:flex-row sm:items-center justify-between gap-2.5 p-3.5 rounded-xl bg-bg-app border border-theme-subtle text-xs text-theme-light"
                        >
                            <div className="flex items-center gap-2.5 min-w-0">
                                <div className="w-9 h-9 rounded-lg bg-theme-primary/10 text-theme-primary flex items-center justify-center shrink-0">
                                    <ImageIcon size={17} />
                                </div>
                                <span className="leading-snug">
                                    {isWifiBlocked
                                        ? t('marketplace.imageWifiOnlyHint')
                                        : t('marketplace.imageDeferredHint')}
                                </span>
                            </div>
                            <Button
                                type="button"
                                size="xs"
                                variant="outline"
                                onClick={onRequestManualLoad}
                                data-testid="ad-card-load-image-btn"
                                className="shrink-0 self-start sm:self-auto"
                            >
                                {t('marketplace.loadImageBtn')}
                            </Button>
                        </div>
                    ) : isImageLoading ? (
                        <div
                            data-testid="ad-detail-image-loading"
                            className="h-48 w-full rounded-2xl bg-bg-app animate-pulse border border-theme-subtle/50"
                            aria-hidden="true"
                        />
                    ) : null
                )}

                {ad.text && (
                    <p
                        data-testid="ad-detail-text"
                        className="text-sm text-theme-secondary leading-relaxed whitespace-pre-line break-words"
                    >
                        {ad.text}
                    </p>
                )}

                {(ad.pricing || (!isOwn && creatorBalance && creatorBalance.activeCount > 0)) && (
                    <div className="flex flex-wrap items-center gap-2">
                        {ad.pricing && (
                            <div className="inline-flex items-center gap-1.5 px-3 py-1 rounded-xl bg-theme-primary/5 text-theme-primary text-xs font-semibold border border-theme-primary/10">
                                <Tag size={13} />
                                <span>{formatAdPricing(ad.pricing, t)}</span>
                            </div>
                        )}
                        {!isOwn && <CreatorBalanceBadge balance={creatorBalance} />}
                    </div>
                )}

                {!isEvent && (
                    <div
                        className={`flex items-center gap-1.5 text-xs ${
                            isExpiringSoon ? 'text-amber-700 font-semibold' : 'text-theme-light'
                        }`}
                    >
                        <Clock size={13} className="shrink-0" />
                        <span>
                            {t('marketplace.daysLeftTooltip', 'Gültig bis {{date}} (noch {{days}} Tage)', {
                                date: expiryDateString,
                                days: effectiveDaysLeft,
                            })}
                        </span>
                    </div>
                )}

                <div className="pt-3 border-t border-theme-subtle/50">
                    {onOwnerClick ? (
                        <button
                            type="button"
                            onClick={() => {
                                onClose();
                                if (isOwn) {
                                    onOwnerClick(ownerDid, true);
                                } else {
                                    onOwnerClick(ownerDid);
                                }
                            }}
                            data-testid="ad-detail-owner-btn"
                            className="w-full p-2.5 -mx-2.5 rounded-xl hover:bg-bg-app transition-colors group cursor-pointer"
                            title={isOwn ? t('marketplace.myOfferBtn', 'Mein Angebot') : t('marketplace.viewPersonCard', 'Visitenkarte ansehen')}
                        >
                            {ownerContent}
                        </button>
                    ) : (
                        <div className="py-1">{ownerContent}</div>
                    )}
                </div>
            </div>
        </ModalShell>
    );
};
