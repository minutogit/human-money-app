// src/components/marketplace/AdCard.tsx
import React, { useState, useEffect, useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { MessageSquare, ArrowRight, Clock, Calendar, Tag, ChevronDown, ChevronUp, Globe, ImageOff, Image as ImageIcon, Edit3, MapPin, EyeOff } from 'lucide-react';
import { UserAvatar } from '../ui/UserAvatar';
import { AD_CATEGORY_LABEL_KEYS, Ad, FrontendEntrySource, FrontendTrustTier } from '../../types';
import { Button } from '../ui/Button';
import { Advanced } from '../ui/Advanced';
import { TrustBadge } from '../ui/TrustBadge';
import { truncateUserId } from '../../utils/userIdHelper';
import { isMeteredOrCellularConnection } from '../../utils/networkStatus';
import { formatEventDateTime, getAdKindBadgeClass } from '../../utils/adEventFormat';
import { formatAdPricing } from '../../utils/adPricing';
import { marketService } from '../../services/marketService';
import type { ResolvedCreatorBalance } from '../../hooks/useCreatorBalances';
import { CreatorBalanceBadge } from '../common/CreatorBalanceBadge';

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
    onMutePerson?: (ownerDid: string, ownerName: string) => void;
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
    onMutePerson,
}) => {
    const { t, i18n } = useTranslation();
    const [isExpanded, setIsExpanded] = useState(false);

    const imageToken = ad.imageToken;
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

    useEffect(() => {
        if (!imageToken) {
            setImageUri(null);
            setImageFailed(false);
            return;
        }

        const cacheKey = `${ownerDid}:${imageToken}`;
        if (adImageCache.has(cacheKey)) {
            const cached = adImageCache.get(cacheKey);
            if (cached) {
                setImageUri(cached);
                setImageFailed(false);
                return;
            }
        }

        if (!shouldAutoLoad && !manualLoadRequested) {
            setImageUri(null);
            setImageFailed(false);
            return;
        }

        let isMounted = true;
        marketService
            .getAdImage(ownerDid, imageToken)
            .then((res) => {
                if (res) {
                    setAdImageCacheEntry(cacheKey, res);
                }
                if (!isMounted) return;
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
                setImageUri(null);
                setImageFailed(true);
            });

        return () => {
            isMounted = false;
        };
    }, [ownerDid, imageToken, shouldAutoLoad, manualLoadRequested]);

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

    const trustDto = useMemo(() => {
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

    return (
        <div
            className="p-4 sm:p-5 rounded-2xl bg-white border border-theme-subtle hover:border-theme-primary/30 transition-all duration-200 shadow-xs flex flex-col justify-between gap-4"
            data-testid={`ad-card-${ad.id}`}
        >
            <div className="space-y-3">
                {/* Header row: Kind badge + Remote badge + Days left badge */}
                <div className="flex items-center justify-between gap-2 flex-wrap">
                    <div className="flex items-center gap-1.5 flex-wrap">
                        <span
                            className={`inline-flex items-center px-2.5 py-1 rounded-full text-[11px] font-bold uppercase tracking-wider ${getAdKindBadgeClass(ad.kind)}`}
                            data-testid="ad-kind-badge"
                        >
                            {kindLabel}
                        </span>
                        {ad.category && ad.category !== 'other' && (
                            <span
                                className="inline-flex items-center px-2 py-0.5 rounded-full text-[11px] font-semibold bg-bg-app text-theme-secondary border border-theme-subtle"
                                data-testid="ad-category-badge"
                            >
                                {t(AD_CATEGORY_LABEL_KEYS[ad.category])}
                            </span>
                        )}
                        {isOwn && (
                            <span
                                className="inline-flex items-center px-2.5 py-1 rounded-full text-[11px] font-bold bg-amber-50 text-amber-800 border border-amber-200"
                                data-testid="ad-own-badge"
                            >
                                {t('marketplace.myAdBadge', 'Mein Inserat')}
                            </span>
                        )}
                        {ad.isRemote ? (
                            <span
                                className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-[11px] font-semibold bg-indigo-50 text-indigo-700 border border-indigo-200"
                                data-testid="ad-remote-badge"
                            >
                                <Globe size={11} />
                                <span>{t('marketplace.remoteBadge', 'Ortsunabhängig')}</span>
                            </span>
                        ) : locationLabel ? (
                            <span
                                className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-medium bg-bg-app text-theme-light border border-theme-subtle"
                                data-testid="ad-location-badge"
                            >
                                <MapPin size={11} className="shrink-0" />
                                <span>{locationLabel}</span>
                            </span>
                        ) : null}
                    </div>

                    {isEvent && ad.eventAt ? (
                        <span
                            className="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-xs font-semibold bg-violet-50 text-violet-800 border border-violet-200"
                            data-testid="ad-event-date-badge"
                        >
                            <Calendar size={12} className="text-violet-600 shrink-0" />
                            <span>{formatEventDateTime(ad.eventAt, ad.eventAllDay, i18n.language)}</span>
                        </span>
                    ) : (
                        <span
                            className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs font-semibold ${
                                isExpiringSoon
                                    ? 'bg-amber-50 text-amber-800 border border-amber-200'
                                    : 'bg-bg-app text-theme-light border border-theme-subtle'
                            }`}
                            title={t('marketplace.daysLeftTooltip', 'Gültig bis {{date}} (noch {{days}} Tage)', {
                                date: new Date(ad.expiresAt * 1000).toLocaleDateString(),
                                days: effectiveDaysLeft,
                            })}
                        >
                            <Clock size={12} className={isExpiringSoon ? 'text-amber-600' : 'text-theme-light'} />
                            <span>
                                {effectiveDaysLeft === 1
                                    ? t('marketplace.oneDayLeft', 'noch 1 Tag')
                                    : t('marketplace.daysLeft', 'noch {{count}} Tage', { count: effectiveDaysLeft })}
                            </span>
                        </span>
                    )}
                </div>

                {/* Ad Image / Deferred Placeholder / Graceful Degradation */}
                {imageToken && (
                    imageUri && !imageFailed ? (
                        <img
                            src={imageUri}
                            alt={ad.title}
                            data-testid="ad-card-image"
                            className="w-full max-h-56 object-cover rounded-xl border border-theme-subtle/50"
                            onError={() => setImageFailed(true)}
                        />
                    ) : imageFailed ? (
                        <div
                            data-testid="ad-card-image-unavailable"
                            className="flex items-center gap-2 px-3 py-2 rounded-xl bg-bg-app border border-theme-subtle/60 text-theme-light text-xs"
                        >
                            <ImageOff size={14} className="shrink-0 text-theme-light/70" />
                            <span>{t('marketplace.imageUnavailable', 'Bild nicht mehr verfügbar')}</span>
                        </div>
                    ) : !shouldAutoLoad && !manualLoadRequested ? (
                        <div
                            data-testid="ad-card-image-placeholder"
                            className="flex flex-col sm:flex-row sm:items-center justify-between gap-2.5 p-3 rounded-xl bg-bg-app border border-theme-subtle text-xs text-theme-light"
                        >
                            <div className="flex items-center gap-2.5 min-w-0">
                                <div className="w-8 h-8 rounded-lg bg-theme-primary/10 text-theme-primary flex items-center justify-center shrink-0">
                                    <ImageIcon size={16} />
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
                                onClick={() => setManualLoadedKey(imageCacheKey)}
                                data-testid="ad-card-load-image-btn"
                                className="shrink-0 self-start sm:self-auto"
                            >
                                {t('marketplace.loadImageBtn')}
                            </Button>
                        </div>
                    ) : null
                )}

                {/* Title */}
                <h3 className="text-base font-bold text-theme-secondary leading-snug break-words">
                    {ad.title}
                </h3>

                {/* Text (expandable) */}
                {ad.text && (
                    <div className="text-xs text-theme-light leading-relaxed">
                        <p className={`break-words ${!isExpanded ? 'line-clamp-2' : ''}`}>
                            {ad.text}
                        </p>
                        {ad.text.length > 90 && (
                            <button
                                type="button"
                                onClick={() => setIsExpanded(!isExpanded)}
                                className="text-theme-primary hover:underline text-[11px] font-semibold mt-1 inline-flex items-center gap-0.5"
                            >
                                <span>{isExpanded ? t('common.showLess', 'Weniger anzeigen') : t('common.showMore', 'Mehr anzeigen')}</span>
                                {isExpanded ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
                            </button>
                        )}
                    </div>
                )}

                {/* Pricing badge & passive creator balance pull */}
                {(ad.pricing || (!isOwn && creatorBalance)) && (
                    <div className="flex flex-wrap items-center gap-1.5">
                        {ad.pricing && (
                            <div className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-xl bg-theme-primary/5 text-theme-primary text-xs font-semibold border border-theme-primary/10">
                                <Tag size={12} />
                                <span>{formatAdPricing(ad.pricing, t)}</span>
                            </div>
                        )}
                        {!isOwn && <CreatorBalanceBadge balance={creatorBalance} />}
                    </div>
                )}
            </div>

            {/* Footer row: Owner name + Trust badge, and Action buttons */}
            <div className="pt-3 border-t border-theme-subtle/40 flex flex-wrap items-center justify-between gap-3">
                <button
                    type="button"
                    onClick={() => (isOwn ? onOwnerClick?.(ownerDid, true) : onOwnerClick?.(ownerDid))}
                    className="flex items-center gap-2 group text-left min-w-0"
                    title={isOwn ? t('marketplace.myOfferBtn', 'Mein Angebot') : t('marketplace.viewPersonCard', 'Visitenkarte ansehen')}
                >
                    <UserAvatar
                        size={28}
                        pictureUrl={ownerPictureUrl}
                        name={displayName}
                        rounded="full"
                    />
                    <div className="min-w-0">
                        <span className="text-xs font-bold text-theme-secondary group-hover:text-theme-primary truncate block transition-colors">
                            {displayName}
                        </span>
                        <Advanced>
                            <span className="text-[10px] font-mono text-theme-light truncate block">
                                {truncateUserId(ownerDid)}
                            </span>
                        </Advanced>
                    </div>
                    {!isOwn && <TrustBadge trust={trustDto} size="sm" binaryTrust />}
                </button>

                <div className="flex items-center gap-2 shrink-0 ml-auto">
                    {isOwn ? (
                        onEditOwnAd && (
                            <Button
                                size="xs"
                                variant="outline"
                                onClick={() => onEditOwnAd(ad)}
                                className="flex items-center gap-1.5"
                                data-testid="ad-edit-own-btn"
                            >
                                <Edit3 size={13} />
                                <span>{t('common.edit', 'Bearbeiten')}</span>
                            </Button>
                        )
                    ) : (
                        <>
                            {onMutePerson && (
                                <button
                                    type="button"
                                    onClick={() => onMutePerson(ownerDid, displayName)}
                                    title={t('marketplace.mutePersonBtn', 'Person ausblenden')}
                                    aria-label={t('marketplace.mutePersonBtn', 'Person ausblenden')}
                                    data-testid="ad-mute-person-btn"
                                    className="p-1.5 rounded-lg text-theme-light hover:text-rose-700 hover:bg-rose-50 transition-colors cursor-pointer"
                                >
                                    <EyeOff size={14} />
                                </button>
                            )}
                            {(ad.allowInquiries ?? allowInquiries ?? true) && onInquire && (
                                <Button
                                    size="xs"
                                    variant="outline"
                                    onClick={() => onInquire(ad, ownerDid, displayName)}
                                    className="flex items-center gap-1.5"
                                >
                                    <MessageSquare size={13} />
                                    <span>{t('marketplace.inquireBtn', 'Anfragen')}</span>
                                </Button>
                            )}
                            {onPay && (
                                <Button
                                    size="xs"
                                    variant="primary"
                                    onClick={() => onPay(ownerDid)}
                                    className="flex items-center gap-1"
                                >
                                    <span>{t('marketplace.payBtn', 'Bezahlen')}</span>
                                    <ArrowRight size={13} />
                                </Button>
                            )}
                        </>
                    )}
                </div>
            </div>
        </div>
    );
};
