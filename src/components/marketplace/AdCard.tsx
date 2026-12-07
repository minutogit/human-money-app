// src/components/marketplace/AdCard.tsx
import React, { useState, useEffect, useMemo, useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import {
    Calendar,
    ChevronRight,
    Clock,
    Globe,
    Image as ImageIcon,
    ImageOff,
    MapPin,
    Tag,
} from 'lucide-react';
import { UserAvatar } from '../ui/UserAvatar';
import { AD_CATEGORY_LABEL_KEYS, Ad, FrontendEntrySource, FrontendTrustTier } from '../../types';
import { TrustBadge } from '../ui/TrustBadge';
import { isMeteredOrCellularConnection } from '../../utils/networkStatus';
import { formatEventDateTime, getAdKindBadgeClass } from '../../utils/adEventFormat';
import { formatAdPricing } from '../../utils/adPricing';
import { marketService } from '../../services/marketService';
import type { ResolvedCreatorBalance } from '../../hooks/useCreatorBalances';
import { CreatorBalanceBadge } from '../common/CreatorBalanceBadge';
import { AdDetailModal, type AdTrustDto } from './AdDetailModal';

const MAX_AD_IMAGE_CACHE_ENTRIES = 128;
const adImageCache = new Map<string, string | null>();

export function clearAdImageCache(): void {
    adImageCache.clear();
}

function setAdImageCacheEntry(key: string, value: string | null): void {
    if (adImageCache.has(key)) {
        adImageCache.delete(key);
    } else if (adImageCache.size >= MAX_AD_IMAGE_CACHE_ENTRIES) {
        const oldestKey = adImageCache.keys().next().value;
        if (oldestKey !== undefined) {
            adImageCache.delete(oldestKey);
        }
    }
    adImageCache.set(key, value);
}

export function resolveAuthorHops(sources?: FrontendEntrySource[]): number {
    if (!sources || sources.length === 0) return 99;
    return Math.min(
        ...sources.map((s) => (s.kind === 'card' ? s.hops : 1))
    );
}

interface UseAdImageParams {
    ownerDid: string;
    imageToken?: string | null;
    isOwn?: boolean;
    authorHops?: number;
    mediaAutoLoadMaxHops: number;
    wifiOnly: boolean;
}

function useAdImage({
    ownerDid,
    imageToken,
    isOwn,
    authorHops,
    mediaAutoLoadMaxHops,
    wifiOnly,
}: UseAdImageParams) {
    const effectiveAuthorHops = isOwn ? 0 : (authorHops ?? 1);
    const isWifiBlocked = Boolean(!isOwn && wifiOnly && isMeteredOrCellularConnection());
    const shouldAutoLoad = Boolean(
        isOwn || (!isWifiBlocked && effectiveAuthorHops <= mediaAutoLoadMaxHops)
    );
    const imageCacheKey = imageToken ? `${ownerDid}:${imageToken}` : null;
    const [manualLoadedKey, setManualLoadedKey] = useState<string | null>(null);
    const manualLoadRequested = Boolean(imageCacheKey && manualLoadedKey === imageCacheKey);

    const [imageUri, setImageUri] = useState<string | null>(() => {
        if (!imageToken) return null;
        return adImageCache.get(`${ownerDid}:${imageToken}`) ?? null;
    });
    const [imageFailed, setImageFailed] = useState<boolean>(() => {
        if (!imageToken) return false;
        const cached = adImageCache.get(`${ownerDid}:${imageToken}`);
        return cached === null && adImageCache.has(`${ownerDid}:${imageToken}`);
    });
    const [isImageLoading, setIsImageLoading] = useState<boolean>(false);

    useEffect(() => {
        if (!imageToken) {
            setImageUri(null);
            setImageFailed(false);
            setIsImageLoading(false);
            return;
        }

        const cacheKey = `${ownerDid}:${imageToken}`;
        if (adImageCache.has(cacheKey)) {
            const cached = adImageCache.get(cacheKey);
            if (cached) {
                setImageUri(cached);
                setImageFailed(false);
                setIsImageLoading(false);
                return;
            }
        }

        if (!shouldAutoLoad && !manualLoadRequested) {
            setImageUri(null);
            setImageFailed(false);
            setIsImageLoading(false);
            return;
        }

        let isMounted = true;
        setImageUri(null);
        setImageFailed(false);
        setIsImageLoading(true);
        marketService
            .getAdImage(ownerDid, imageToken)
            .then((res) => {
                if (res) {
                    setAdImageCacheEntry(cacheKey, res);
                }
                if (!isMounted) return;
                setIsImageLoading(false);
                if (res) {
                    setImageUri(res);
                    setImageFailed(false);
                } else {
                    setImageUri(null);
                    setImageFailed(true);
                }
            })
            .catch(() => {
                if (!isMounted) return;
                setIsImageLoading(false);
                setImageUri(null);
                setImageFailed(true);
            });

        return () => {
            isMounted = false;
        };
    }, [ownerDid, imageToken, shouldAutoLoad, manualLoadRequested]);

    const requestManualLoad = useCallback(() => {
        if (imageCacheKey) {
            setManualLoadedKey(imageCacheKey);
        }
    }, [imageCacheKey]);

    const markImageFailed = useCallback(() => {
        setImageFailed(true);
    }, []);

    return {
        imageUri,
        imageFailed,
        isImageLoading,
        shouldAutoLoad,
        isWifiBlocked,
        manualLoadRequested,
        requestManualLoad,
        markImageFailed,
    };
}

export interface AdCardProps {
    ad: Ad;
    ownerDid: string;
    ownerName: string;
    ownerPictureUrl?: string | null;
    trust?: FrontendTrustTier;
    daysLeft?: number;
    allowInquiries?: boolean;
    isOwn?: boolean;
    mediaAutoLoadMaxHops?: number;
    wifiOnly?: boolean;
    authorHops?: number;
    ownerCity?: string | null;
    distanceKm?: number | null;
    creatorBalance?: ResolvedCreatorBalance | null;
    onEditOwnAd?: (ad: Ad) => void;
    onInquire?: (ad: Ad, ownerDid: string, ownerName: string) => void;
    onPay?: (ownerDid: string) => void;
    onOwnerClick?: (ownerDid: string, isOwn?: boolean) => void;
}

export const AdCard: React.FC<AdCardProps> = ({
    ad,
    ownerDid,
    ownerName,
    ownerPictureUrl,
    trust,
    daysLeft,
    allowInquiries,
    isOwn,
    mediaAutoLoadMaxHops = 2,
    wifiOnly = false,
    authorHops,
    ownerCity,
    distanceKm,
    creatorBalance,
    onEditOwnAd,
    onInquire,
    onPay,
    onOwnerClick,
}) => {
    const { t, i18n } = useTranslation();
    const [isDetailOpen, setIsDetailOpen] = useState(false);

    const imageToken = ad.imageToken;
    const {
        imageUri,
        imageFailed,
        isImageLoading,
        shouldAutoLoad,
        isWifiBlocked,
        manualLoadRequested,
        requestManualLoad,
        markImageFailed,
    } = useAdImage({
        ownerDid,
        imageToken,
        isOwn,
        authorHops,
        mediaAutoLoadMaxHops,
        wifiOnly,
    });

    const nowSecs = Math.floor(Date.now() / 1000);
    const effectiveDaysLeft =
        daysLeft !== undefined
            ? daysLeft
            : ad.expiresAt > nowSecs
            ? Math.ceil((ad.expiresAt - nowSecs) / 86400)
            : 0;

    const isEvent = ad.kind === 'event';
    const isExpiringSoon = !isEvent && effectiveDaysLeft <= 14;
    const kindLabel =
        ad.kind === 'offer'
            ? t('marketplace.adKindOffer', 'Angebot')
            : ad.kind === 'request'
                ? t('marketplace.adKindRequest', 'Gesuch')
                : t('marketplace.adKindEvent', 'Termin');

    const trimmedName = ownerName.trim();
    const displayName =
        trimmedName && !trimmedName.startsWith('did:key:') && !trimmedName.includes('@did:key:')
            ? trimmedName
            : t('marketplace.unknownPerson', 'Unbekannte Person');

    const trimmedCity = !ad.isRemote ? ownerCity?.trim() || '' : '';
    const formattedDistance =
        !ad.isRemote && distanceKm != null && Number.isFinite(distanceKm)
            ? distanceKm < 1
                ? '< 1 km'
                : `~${Math.round(distanceKm)} km`
            : '';
    const locationLabel =
        trimmedCity && formattedDistance
            ? `${trimmedCity} · ${formattedDistance}`
            : trimmedCity || formattedDistance;

    const trustDto = useMemo<AdTrustDto | null>(() => {
        if (!trust) return null;
        return {
            score: trust === 'trusted' ? 0.85 : 0,
            trustPercent: trust === 'trusted' ? 85 : 0,
            isOwnVoucher: false,
            blockedByOffender: false,
            additionalPathsCount: 0,
            viaGuarantor: false,
            bestPathNames: [],
        };
    }, [trust]);

    const hasActiveCreatorBalance = Boolean(!isOwn && creatorBalance && creatorBalance.activeCount > 0);
    const hasTagsRow = Boolean(
        ad.pricing || ad.isRemote || locationLabel || hasActiveCreatorBalance,
    );

    const handleCloseDetail = useCallback(() => setIsDetailOpen(false), []);

    const handleCardKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
        if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            setIsDetailOpen(true);
        }
    };

    return (
        <>
            <div
                role="button"
                tabIndex={0}
                aria-haspopup="dialog"
                onClick={() => setIsDetailOpen(true)}
                onKeyDown={handleCardKeyDown}
                className="p-3 rounded-2xl bg-white border border-theme-subtle hover:border-theme-primary/40 hover:shadow-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-theme-primary/40 transition-all duration-150 shadow-xs cursor-pointer flex flex-col justify-between gap-2.5 text-left"
                data-testid={`ad-card-${ad.id}`}
            >
                <div className="space-y-2">
                    {/* Top meta row: Kind + Category + Own badges on left, Event date or Days left on right */}
                    <div className="flex items-center justify-between gap-1.5 flex-wrap">
                        <div className="flex items-center gap-1 flex-wrap">
                            <span
                                className={`inline-flex items-center px-2 py-0.5 rounded-full text-[10px] font-bold uppercase tracking-wider ${getAdKindBadgeClass(ad.kind)}`}
                                data-testid="ad-kind-badge"
                            >
                                {kindLabel}
                            </span>
                            {ad.category && ad.category !== 'other' && (
                                <span
                                    className="inline-flex items-center px-2 py-0.5 rounded-full text-[10px] font-semibold bg-bg-app text-theme-secondary border border-theme-subtle"
                                    data-testid="ad-category-badge"
                                >
                                    {t(AD_CATEGORY_LABEL_KEYS[ad.category])}
                                </span>
                            )}
                            {isOwn && (
                                <span
                                    className="inline-flex items-center px-2 py-0.5 rounded-full text-[10px] font-bold bg-amber-50 text-amber-800 border border-amber-200"
                                    data-testid="ad-own-badge"
                                >
                                    {t('marketplace.myAdBadge', 'Mein Inserat')}
                                </span>
                            )}
                        </div>

                        {isEvent && ad.eventAt ? (
                            <span
                                className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-semibold bg-violet-50 text-violet-800 border border-violet-200"
                                data-testid="ad-event-date-badge"
                            >
                                <Calendar size={11} className="text-violet-600 shrink-0" />
                                <span>{formatEventDateTime(ad.eventAt, ad.eventAllDay, i18n.language)}</span>
                            </span>
                        ) : (
                            <span
                                className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded-full text-[10px] font-semibold ${
                                    isExpiringSoon
                                        ? 'bg-amber-50 text-amber-800 border border-amber-200'
                                        : 'bg-bg-app text-theme-light border border-theme-subtle'
                                }`}
                                title={t('marketplace.daysLeftTooltip', 'Gültig bis {{date}} (noch {{days}} Tage)', {
                                    date: new Date(ad.expiresAt * 1000).toLocaleDateString(),
                                    days: effectiveDaysLeft,
                                })}
                            >
                                <Clock size={10} className={isExpiringSoon ? 'text-amber-600' : 'text-theme-light'} />
                                <span>
                                    {effectiveDaysLeft === 1
                                        ? t('marketplace.oneDayLeft', 'noch 1 Tag')
                                        : t('marketplace.daysLeft', 'noch {{count}} Tage', { count: effectiveDaysLeft })}
                                </span>
                            </span>
                        )}
                    </div>

                    {/* Middle preview row: Title + concise text + tags on left, compact square thumbnail on right */}
                    <div className="flex items-start justify-between gap-2.5 min-w-0">
                        <div className="min-w-0 flex-1 space-y-1">
                            <h3 className="text-sm font-bold text-theme-secondary leading-snug line-clamp-2 break-words">
                                {ad.title}
                            </h3>

                            {ad.text && (
                                <p className="text-xs text-theme-light leading-snug line-clamp-2 break-words">
                                    {ad.text}
                                </p>
                            )}

                            {hasTagsRow && (
                                <div className="flex flex-wrap items-center gap-1 pt-0.5">
                                    {ad.pricing && (
                                        <div className="inline-flex items-center gap-1 px-2 py-0.5 rounded-lg bg-theme-primary/5 text-theme-primary text-[11px] font-semibold border border-theme-primary/10">
                                            <Tag size={11} />
                                            <span>{formatAdPricing(ad.pricing, t)}</span>
                                        </div>
                                    )}
                                    {ad.isRemote ? (
                                        <span
                                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-semibold bg-indigo-50 text-indigo-700 border border-indigo-200"
                                            data-testid="ad-remote-badge"
                                        >
                                            <Globe size={10} />
                                            <span>{t('marketplace.remoteBadge', 'Ortsunabhängig')}</span>
                                        </span>
                                    ) : locationLabel ? (
                                        <span
                                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-medium bg-bg-app text-theme-light border border-theme-subtle"
                                            data-testid="ad-location-badge"
                                        >
                                            <MapPin size={10} className="shrink-0" />
                                            <span>{locationLabel}</span>
                                        </span>
                                    ) : null}
                                    {!isOwn && <CreatorBalanceBadge balance={creatorBalance} />}
                                </div>
                            )}
                        </div>

                        {imageToken && (
                            imageUri && !imageFailed ? (
                                <img
                                    src={imageUri}
                                    alt={ad.title}
                                    data-testid="ad-card-image"
                                    className="w-16 h-16 sm:w-[72px] sm:h-[72px] object-cover rounded-xl border border-theme-subtle/50 shrink-0"
                                    onError={markImageFailed}
                                />
                            ) : imageFailed ? (
                                <div
                                    data-testid="ad-card-image-unavailable"
                                    title={t('marketplace.imageUnavailable', 'Bild nicht mehr verfügbar')}
                                    aria-label={t('marketplace.imageUnavailable', 'Bild nicht mehr verfügbar')}
                                    className="w-16 h-16 sm:w-[72px] sm:h-[72px] rounded-xl bg-bg-app border border-theme-subtle/60 text-theme-light/70 flex items-center justify-center shrink-0"
                                >
                                    <ImageOff size={18} />
                                </div>
                            ) : !shouldAutoLoad && !manualLoadRequested ? (
                                <div
                                    data-testid="ad-card-image-placeholder"
                                    title={
                                        isWifiBlocked
                                            ? t('marketplace.imageWifiOnlyHint')
                                            : t('marketplace.imageDeferredHint')
                                    }
                                    aria-label={
                                        isWifiBlocked
                                            ? t('marketplace.imageWifiOnlyHint')
                                            : t('marketplace.imageDeferredHint')
                                    }
                                    className="w-16 h-16 sm:w-[72px] sm:h-[72px] rounded-xl bg-bg-app border border-theme-subtle text-theme-primary/70 flex items-center justify-center shrink-0"
                                >
                                    <ImageIcon size={18} />
                                </div>
                            ) : isImageLoading ? (
                                <div
                                    className="w-16 h-16 sm:w-[72px] sm:h-[72px] rounded-xl bg-bg-app border border-theme-subtle/50 animate-pulse shrink-0"
                                    aria-hidden="true"
                                />
                            ) : null
                        )}
                    </div>
                </div>

                {/* Compact footer row: Avatar + Display name + Trust badge + Detail affordance */}
                <div className="pt-2 border-t border-theme-subtle/40 flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 min-w-0">
                        <UserAvatar
                            size={20}
                            pictureUrl={ownerPictureUrl}
                            name={displayName}
                            rounded="full"
                        />
                        <span className="text-[11px] font-semibold text-theme-secondary truncate">
                            {displayName}
                        </span>
                        {!isOwn && <TrustBadge trust={trustDto} size="sm" binaryTrust />}
                    </div>
                    <ChevronRight size={14} className="text-theme-light shrink-0" aria-hidden="true" />
                </div>
            </div>

            {isDetailOpen && (
                <AdDetailModal
                    isOpen={isDetailOpen}
                    onClose={handleCloseDetail}
                    ad={ad}
                    ownerDid={ownerDid}
                    displayName={displayName}
                    ownerPictureUrl={ownerPictureUrl}
                    trustDto={trustDto}
                    kindLabel={kindLabel}
                    effectiveDaysLeft={effectiveDaysLeft}
                    isEvent={isEvent}
                    isExpiringSoon={isExpiringSoon}
                    locationLabel={locationLabel}
                    isOwn={isOwn}
                    allowInquiries={allowInquiries}
                    creatorBalance={creatorBalance}
                    imageUri={imageUri}
                    imageFailed={imageFailed}
                    isImageLoading={isImageLoading}
                    shouldAutoLoad={shouldAutoLoad}
                    isWifiBlocked={isWifiBlocked}
                    manualLoadRequested={manualLoadRequested}
                    onRequestManualLoad={requestManualLoad}
                    onImageError={markImageFailed}
                    onEditOwnAd={onEditOwnAd}
                    onInquire={onInquire}
                    onPay={onPay}
                    onOwnerClick={onOwnerClick}
                />
            )}
        </>
    );
};
