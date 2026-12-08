// src/components/marketplace/AdEditorModal.tsx
import React, { useState, useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { Tag, HandHeart, Search, Calendar, Upload, Trash2 } from 'lucide-react';
import { AD_CATEGORIES, AD_CATEGORY_LABEL_KEYS, Ad, AdCategory, AdKind, FrontendAdInput, FrontendMyAd } from '../../types';
import { ModalShell } from '../ui/ModalShell';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { DatePickerInput } from '../ui/DatePickerInput';
import { SegmentedTabs } from '../ui/SegmentedTabs';
import { Advanced } from '../ui/Advanced';
import { AdvancedDisclosure } from '../ui/AdvancedDisclosure';
import { marketService } from '../../services/marketService';
import { compressAdImageToWebpDataUri } from '../../utils/imageCompression';
import { translateError } from '../../utils/errorHelper';
import {
    MAX_ADS_PER_CARD,
    MAX_AD_TEXT_CHARS,
    offsetDaysDateInputValue,
    parseEventInputsToTimestamp,
    toEventDateInputValue,
    toEventTimeInputValue,
} from '../../utils/adEventFormat';
import { isFreePricingLabel } from '../../utils/adPricing';

type PriceMode = 'none' | 'free' | 'negotiable' | 'minuto' | 'freetaler' | 'freetext';

const parsePricingPreset = (raw?: string | null): { mode: PriceMode; amount: string; customText: string } => {
    const trimmed = (raw || '').trim();
    if (!trimmed) return { mode: 'none', amount: '', customText: '' };
    if (isFreePricingLabel(trimmed)) {
        return { mode: 'free', amount: '', customText: '' };
    }
    const lower = trimmed.toLowerCase();
    if (
        lower === 'vb' ||
        lower === 'verhandlungsbasis' ||
        lower === 'negotiable' ||
        lower === 'a convenir' ||
        lower === 'trattabile'
    ) {
        return { mode: 'negotiable', amount: '', customText: '' };
    }
    const minutoMatch = trimmed.match(/^([0-9]+(?:[.,][0-9]+)?)\s*Minuto$/i);
    if (minutoMatch) {
        return { mode: 'minuto', amount: minutoMatch[1], customText: '' };
    }
    const ftMatch = trimmed.match(/^([0-9]+(?:[.,][0-9]+)?)\s*FreeTaler$/i);
    if (ftMatch) {
        return { mode: 'freetaler', amount: ftMatch[1], customText: '' };
    }
    return { mode: 'freetext', amount: '', customText: trimmed };
};

export interface AdEditorModalProps {
    isOpen: boolean;
    onClose: () => void;
    editingAd?: Ad | FrontendMyAd | null;
    activeAdsCount?: number;
    maxAds?: number;
    allowInquiries?: boolean;
    onSave: (input: FrontendAdInput) => Promise<void>;
    ownerDid?: string;
    mediaMaxBytes?: number;
    mediaMaxCount?: number;
    mediaUsedCount?: number;
    cardPublished?: boolean;
}

export const AdEditorModal: React.FC<AdEditorModalProps> = ({
    isOpen,
    onClose,
    editingAd,
    activeAdsCount,
    maxAds = MAX_ADS_PER_CARD,
    allowInquiries: allowInquiriesProp,
    onSave,
    ownerDid,
    mediaMaxBytes,
    mediaMaxCount,
    mediaUsedCount,
    cardPublished = true,
}) => {
    const { t } = useTranslation();

    const targetAd = editingAd ?? null;
    const isEditMode = !!targetAd;
    const isLimitReached = !isEditMode && activeAdsCount !== undefined && activeAdsCount >= maxAds;

    const [kind, setKind] = useState<AdKind>('offer');
    const [category, setCategory] = useState<AdCategory>('other');
    const [title, setTitle] = useState('');
    const [text, setText] = useState('');
    const [pricing, setPricing] = useState('');
    const [priceMode, setPriceMode] = useState<PriceMode>('none');
    const [priceAmount, setPriceAmount] = useState('');
    const [durationDays, setDurationDays] = useState<number>(90);
    const [eventDate, setEventDate] = useState('');
    const [eventTime, setEventTime] = useState('');
    const [isRemote, setIsRemote] = useState<boolean>(false);
    const [publishNow, setPublishNow] = useState<boolean>(false);
    const [isSaving, setIsSaving] = useState(false);
    const [isCompressingImage, setIsCompressingImage] = useState(false);
    const [error, setError] = useState<string | null>(null);

    const [imagePreviewUri, setImagePreviewUri] = useState<string | null>(null);
    const [imageWebpDataUri, setImageWebpDataUri] = useState<string | null | undefined>(undefined);
    const fileInputRef = useRef<HTMLInputElement | null>(null);
    const errorBannerRef = useRef<HTMLDivElement | null>(null);
    const sessionSeqRef = useRef(0);
    const imageOpSeqRef = useRef(0);
    const prevSessionKeyRef = useRef<string | null>(null);

    useEffect(() => {
        if (error) {
            errorBannerRef.current?.scrollIntoView?.({ behavior: 'smooth', block: 'nearest' });
        }
    }, [error]);

    const sessionKey = isOpen ? (targetAd ? `edit:${targetAd.id}` : 'create') : null;

    useEffect(() => {
        if (sessionKey === prevSessionKeyRef.current) return;
        prevSessionKeyRef.current = sessionKey;

        sessionSeqRef.current += 1;
        const opSeq = ++imageOpSeqRef.current;

        if (fileInputRef.current) {
            fileInputRef.current.value = '';
        }
        setIsSaving(false);
        setIsCompressingImage(false);
        setError(null);
        setImageWebpDataUri(undefined);
        setImagePreviewUri(null);

        if (isOpen && targetAd) {
            const parsed = parsePricingPreset(targetAd.pricing);
            setKind(targetAd.kind);
            setCategory(targetAd.category ?? 'other');
            setTitle(targetAd.title);
            setText(targetAd.text || '');
            setPricing(targetAd.pricing || '');
            setPriceMode(parsed.mode);
            setPriceAmount(parsed.amount);
            setDurationDays(90);
            if (targetAd.kind === 'event' && targetAd.eventAt) {
                setEventDate(toEventDateInputValue(targetAd.eventAt, targetAd.eventAllDay));
                setEventTime(toEventTimeInputValue(targetAd.eventAt, targetAd.eventAllDay));
            } else {
                setEventDate('');
                setEventTime('');
            }
            setIsRemote(targetAd.isRemote ?? false);

            if (targetAd.imageToken) {
                marketService
                    .getAdImage(ownerDid || '', targetAd.imageToken)
                    .then((uri) => {
                        if (imageOpSeqRef.current === opSeq) {
                            setImagePreviewUri(uri);
                        }
                    })
                    .catch(() => {
                        if (imageOpSeqRef.current === opSeq) {
                            setImagePreviewUri(null);
                        }
                    });
            }
        } else {
            setKind('offer');
            setCategory('other');
            setTitle('');
            setText('');
            setPricing('');
            setPriceMode('none');
            setPriceAmount('');
            setDurationDays(90);
            setEventDate('');
            setEventTime('');
            setIsRemote(false);
        }
        setPublishNow(false);
    }, [sessionKey, isOpen, targetAd, ownerDid]);

    const handleImageFileChange = async (e: React.ChangeEvent<HTMLInputElement>) => {
        const file = e.target.files?.[0];
        if (!file) return;
        const opSeq = ++imageOpSeqRef.current;
        setIsCompressingImage(true);
        try {
            const maxBytes = mediaMaxBytes || 102400;
            const webpDataUri = await compressAdImageToWebpDataUri(file, maxBytes);
            if (imageOpSeqRef.current !== opSeq) return;
            setImagePreviewUri(webpDataUri);
            setImageWebpDataUri(webpDataUri);
        } catch (err) {
            if (imageOpSeqRef.current !== opSeq) return;
            setError(err instanceof Error ? err.message : String(err));
        } finally {
            e.target.value = '';
            if (imageOpSeqRef.current === opSeq) {
                setIsCompressingImage(false);
            }
        }
    };

    const handleRemoveImage = () => {
        imageOpSeqRef.current += 1;
        setIsCompressingImage(false);
        setImagePreviewUri(null);
        setImageWebpDataUri(null);
        if (fileInputRef.current) {
            fileInputRef.current.value = '';
        }
    };

    const titleCharCount = title.trim().length;
    const textCharCount = text.trim().length;
    const pricingCharCount = pricing.trim().length;

    const handleSubmit = async (e: React.FormEvent) => {
        e.preventDefault();
        setError(null);

        const trimmedTitle = title.trim();
        if (!trimmedTitle) {
            setError(t('marketplace.errorTitleRequired', 'Titel ist erforderlich'));
            return;
        }
        if (trimmedTitle.length > 80) {
            setError(t('marketplace.errorTitleTooLong', 'Maximal {{max}} Zeichen erlaubt', { max: 80 }));
            return;
        }
        if (text.trim().length > MAX_AD_TEXT_CHARS) {
            setError(
                t('marketplace.errorTextTooLong', 'Maximal {{max}} Zeichen erlaubt', {
                    max: MAX_AD_TEXT_CHARS,
                }),
            );
            return;
        }
        if (pricing.trim().length > 40) {
            setError(t('marketplace.errorPricingTooLong', 'Maximal {{max}} Zeichen erlaubt', { max: 40 }));
            return;
        }

        let eventFields: { eventAt?: number; eventAllDay?: boolean } | undefined;
        if (kind === 'event') {
            const parsedEvent = parseEventInputsToTimestamp(eventDate, eventTime);
            if (!parsedEvent) {
                setError(t('marketplace.errorEventDateRequired', 'Bitte wähle ein gültiges Termindatum.'));
                return;
            }
            const nowSecs = Math.floor(Date.now() / 1000);
            const maxEventSecs = nowSecs + 180 * 86_400;
            if (parsedEvent.eventAt > maxEventSecs) {
                setError(t('marketplace.errorEventDateTooFar', 'Der Termin darf maximal 180 Tage in der Zukunft liegen.'));
                return;
            }
            const isUnchangedEventTimestamp =
                isEditMode &&
                targetAd?.kind === 'event' &&
                targetAd.eventAt === parsedEvent.eventAt &&
                Boolean(targetAd.eventAllDay) === parsedEvent.eventAllDay;
            const effectiveExpiry = parsedEvent.eventAllDay
                ? parsedEvent.eventAt + 64_800
                : isUnchangedEventTimestamp
                    ? parsedEvent.eventAt + 6 * 3_600
                    : parsedEvent.eventAt;
            if (effectiveExpiry <= nowSecs) {
                setError(t('marketplace.errorEventDatePast', 'Der Termin muss in der Zukunft liegen.'));
                return;
            }
            eventFields = {
                eventAt: parsedEvent.eventAt,
                eventAllDay: parsedEvent.eventAllDay,
            };
        }

        const submitSession = sessionSeqRef.current;
        const shouldPublishOnCreate = !isEditMode && publishNow && cardPublished && !isLimitReached;
        setIsSaving(true);
        try {
            await onSave({
                id: targetAd?.id,
                kind,
                category,
                title: trimmedTitle,
                text: text.trim() || undefined,
                pricing: pricing.trim() || undefined,
                durationDays,
                allowInquiries: targetAd ? (allowInquiriesProp ?? targetAd.allowInquiries) : (allowInquiriesProp ?? true),
                isRemote,
                ...(!isEditMode ? { published: shouldPublishOnCreate } : {}),
                ...(eventFields ?? {}),
                ...(imageWebpDataUri !== undefined ? { imageWebpDataUri } : {}),
            });
            if (sessionSeqRef.current === submitSession) {
                onClose();
            }
        } catch (err) {
            if (sessionSeqRef.current !== submitSession) return;
            setError(translateError(err, t));
        } finally {
            if (sessionSeqRef.current === submitSession) {
                setIsSaving(false);
            }
        }
    };

    const formatExpiryDate = (timestampSecs: number) => {
        return new Date(timestampSecs * 1000).toLocaleDateString();
    };

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={onClose}
            maxWidth="md"
            title={
                <div className="flex items-center gap-2.5">
                    <div className="w-9 h-9 rounded-xl bg-theme-primary/10 text-theme-primary flex items-center justify-center">
                        <Tag size={18} />
                    </div>
                    <div>
                        <h2 className="text-base font-bold text-theme-secondary">
                            {isEditMode
                                ? t('marketplace.editAdTitle', 'Inserat bearbeiten')
                                : t('marketplace.createAdTitle', 'Inserat aufgeben')}
                        </h2>
                        <p className="text-xs text-theme-light">
                            {t('marketplace.adModalSubtitle', 'Befristeter Eintrag auf der Pinnwand')}
                        </p>
                    </div>
                </div>
            }
        >
            <form onSubmit={handleSubmit} className="space-y-5 pt-2">
                {isLimitReached && (
                    <div className="text-xs p-3 rounded-xl bg-amber-50 text-amber-800 border border-amber-200">
                        {t('marketplace.adLimitReached', 'Du hast das Limit von {{limit}} aktiven Inseraten erreicht. Bitte lösche oder lasse ein altes Inserat auslaufen.', { limit: maxAds })}
                    </div>
                )}

                {error && (
                    <div
                        ref={errorBannerRef}
                        role="alert"
                        className="text-xs p-3 rounded-xl bg-rose-50 text-rose-800 border border-rose-200 font-medium"
                    >
                        {error}
                    </div>
                )}

                {/* 1. Kind selection: three tiles */}
                <div className="space-y-1.5">
                    <label className="text-[11px] font-black text-theme-light uppercase tracking-wider block">
                        {t('marketplace.adKindLabel', 'Art des Inserats')}
                    </label>
                    <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
                        <button
                            type="button"
                            onClick={() => setKind('offer')}
                            className={`p-3 rounded-2xl border text-left transition-all flex items-start gap-2.5 min-w-0 ${
                                kind === 'offer'
                                    ? 'bg-emerald-50/70 border-emerald-400 text-emerald-950 ring-2 ring-emerald-500/20'
                                    : 'bg-white border-theme-subtle text-theme-secondary hover:border-theme-primary/30'
                            }`}
                            data-testid="ad-kind-offer-btn"
                        >
                            <div className={`p-2 rounded-xl shrink-0 ${kind === 'offer' ? 'bg-emerald-200/60 text-emerald-800' : 'bg-bg-app text-theme-light'}`}>
                                <HandHeart size={17} />
                            </div>
                            <div className="min-w-0 flex-1">
                                <div className="text-xs font-bold">{t('marketplace.adKindOffer', 'Angebot')}</div>
                                <div className="text-[10px] text-theme-light mt-0.5 leading-snug break-words">
                                    {t('marketplace.adKindOfferDesc', 'Etwas anbieten, helfen oder teilen')}
                                </div>
                            </div>
                        </button>

                        <button
                            type="button"
                            onClick={() => setKind('request')}
                            className={`p-3 rounded-2xl border text-left transition-all flex items-start gap-2.5 min-w-0 ${
                                kind === 'request'
                                    ? 'bg-sky-50/70 border-sky-400 text-sky-950 ring-2 ring-sky-500/20'
                                    : 'bg-white border-theme-subtle text-theme-secondary hover:border-theme-primary/30'
                            }`}
                            data-testid="ad-kind-request-btn"
                        >
                            <div className={`p-2 rounded-xl shrink-0 ${kind === 'request' ? 'bg-sky-200/60 text-sky-800' : 'bg-bg-app text-theme-light'}`}>
                                <Search size={17} />
                            </div>
                            <div className="min-w-0 flex-1">
                                <div className="text-xs font-bold">{t('marketplace.adKindRequest', 'Gesuch')}</div>
                                <div className="text-[10px] text-theme-light mt-0.5 leading-snug break-words">
                                    {t('marketplace.adKindRequestDesc', 'Hilfe, Werkzeug oder Rat suchen')}
                                </div>
                            </div>
                        </button>

                        <button
                            type="button"
                            onClick={() => setKind('event')}
                            className={`p-3 rounded-2xl border text-left transition-all flex items-start gap-2.5 min-w-0 ${
                                kind === 'event'
                                    ? 'bg-violet-50/70 border-violet-400 text-violet-950 ring-2 ring-violet-500/20'
                                    : 'bg-white border-theme-subtle text-theme-secondary hover:border-theme-primary/30'
                            }`}
                            data-testid="ad-kind-event-btn"
                        >
                            <div className={`p-2 rounded-xl shrink-0 ${kind === 'event' ? 'bg-violet-200/60 text-violet-800' : 'bg-bg-app text-theme-light'}`}>
                                <Calendar size={17} />
                            </div>
                            <div className="min-w-0 flex-1">
                                <div className="text-xs font-bold">{t('marketplace.adKindEvent', 'Termin')}</div>
                                <div className="text-[10px] text-theme-light mt-0.5 leading-snug break-words">
                                    {t('marketplace.adKindEventDesc', 'Treffen, Markt oder Veranstaltung')}
                                </div>
                            </div>
                        </button>
                    </div>
                </div>

                {/* 1a. Category selection */}
                <div className="space-y-1.5">
                    <label
                        htmlFor="ad-category-select"
                        className="text-[11px] font-black text-theme-light uppercase tracking-wider block"
                    >
                        {t('marketplace.adCategoryLabel', 'Kategorie')}
                    </label>
                    <select
                        id="ad-category-select"
                        value={category}
                        onChange={(e) => setCategory(e.target.value as AdCategory)}
                        data-testid="ad-category-select"
                        className="w-full px-3 py-2 rounded-xl text-xs font-medium bg-white border border-theme-subtle text-theme-secondary focus:outline-none focus:ring-2 focus:ring-theme-primary/30 cursor-pointer"
                    >
                        {AD_CATEGORIES.map((cat) => (
                            <option key={cat} value={cat}>
                                {t(AD_CATEGORY_LABEL_KEYS[cat])}
                            </option>
                        ))}
                    </select>
                </div>

                {/* 1b. Event date & optional time */}
                {kind === 'event' && (
                    <div className="p-3.5 rounded-2xl bg-violet-50/40 border border-violet-200/80 space-y-2.5">
                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                            <div className="space-y-1">
                                <label
                                    htmlFor="ad-event-date"
                                    className="text-[11px] font-black text-theme-light uppercase tracking-wider block"
                                >
                                    {t('marketplace.adEventDateLabel', 'Datum')}
                                </label>
                                <DatePickerInput
                                    id="ad-event-date"
                                    value={eventDate}
                                    min={offsetDaysDateInputValue(0)}
                                    max={offsetDaysDateInputValue(180)}
                                    onChange={setEventDate}
                                    required
                                    data-testid="ad-event-date-input"
                                />
                            </div>
                            <div className="space-y-1">
                                <label
                                    htmlFor="ad-event-time"
                                    className="text-[11px] font-black text-theme-light uppercase tracking-wider block"
                                >
                                    {t('marketplace.adEventTimeLabel', 'Uhrzeit (optional)')}
                                </label>
                                <Input
                                    id="ad-event-time"
                                    type="time"
                                    value={eventTime}
                                    onChange={(e) => setEventTime(e.target.value)}
                                    data-testid="ad-event-time-input"
                                />
                            </div>
                        </div>
                        <p className="text-[11px] text-theme-light leading-snug">
                            {t('marketplace.adEventAutoExpiryHint', 'Der Termin wird nach dem Veranstaltungstag automatisch von der Pinnwand entfernt.')}
                        </p>
                    </div>
                )}

                {/* 2. Title with counter */}
                <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                        <label className="text-[11px] font-black text-theme-light uppercase tracking-wider block">
                            {t('marketplace.adTitleLabel', 'Titel')}
                        </label>
                        <span className={`text-[10px] ${titleCharCount > 80 ? 'text-rose-600 font-bold' : 'text-theme-light'}`}>
                            {titleCharCount} / 80
                        </span>
                    </div>
                    <Input
                        value={title}
                        onChange={(e) => setTitle(e.target.value)}
                        placeholder={kind === 'offer'
                            ? t('marketplace.adTitlePlaceholderOffer', 'z. B. Brennholz, Fahrrad-Hilfe')
                            : kind === 'request'
                                ? t('marketplace.adTitlePlaceholderRequest', 'z. B. Suche Leiter für Samstag')
                                : t('marketplace.adTitlePlaceholderEvent', 'z. B. Minuto-Stammtisch im Café')}
                        maxLength={80}
                        required
                        data-testid="ad-title-input"
                    />
                </div>

                {/* 3. Text with counter */}
                <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                        <label className="text-[11px] font-black text-theme-light uppercase tracking-wider block">
                            {t('marketplace.adTextLabel', 'Beschreibung (optional)')}
                        </label>
                        <span className={`text-[10px] ${textCharCount > MAX_AD_TEXT_CHARS ? 'text-rose-600 font-bold' : 'text-theme-light'}`}>
                            {textCharCount} / {MAX_AD_TEXT_CHARS}
                        </span>
                    </div>
                    <textarea
                        value={text}
                        onChange={(e) => setText(e.target.value)}
                        placeholder={t('marketplace.adTextPlaceholder', 'Beschreibe kurz und verständlich, worum es geht...')}
                        className="w-full bg-white border border-theme-subtle rounded-2xl px-4 py-3 text-xs font-medium text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft transition-all min-h-[90px] resize-y"
                        maxLength={MAX_AD_TEXT_CHARS}
                        data-testid="ad-text-input"
                    />
                </div>

                {/* 4. Pricing Chips & Optional Expert Free-Text */}
                <div className="space-y-2">
                    <div className="flex items-center justify-between">
                        <label className="text-[11px] font-black text-theme-light uppercase tracking-wider block">
                            {t('marketplace.adPricingLabel', 'Preis / Richtwert (optional)')}
                        </label>
                        <Advanced>
                            <span className={`text-[10px] ${pricingCharCount > 40 ? 'text-rose-600 font-bold' : 'text-theme-light'}`}>
                                {pricingCharCount} / 40
                            </span>
                        </Advanced>
                    </div>

                    <div className="flex flex-wrap gap-1.5">
                        <button
                            type="button"
                            onClick={() => {
                                if (priceMode === 'free') {
                                    setPriceMode('none');
                                    setPricing('');
                                } else {
                                    setPriceMode('free');
                                    setPriceAmount('');
                                    setPricing(t('marketplace.priceChipFree', 'Kostenlos'));
                                }
                            }}
                            className={`px-3 py-1.5 rounded-xl text-xs font-bold border transition-all cursor-pointer ${
                                priceMode === 'free'
                                    ? 'bg-theme-primary text-white border-theme-primary'
                                    : 'bg-white text-theme-secondary border-theme-subtle hover:border-theme-primary/40'
                            }`}
                            data-testid="price-chip-free"
                        >
                            {t('marketplace.priceChipFree', 'Kostenlos')}
                        </button>
                        <button
                            type="button"
                            onClick={() => {
                                if (priceMode === 'negotiable') {
                                    setPriceMode('none');
                                    setPricing('');
                                } else {
                                    setPriceMode('negotiable');
                                    setPriceAmount('');
                                    setPricing(t('marketplace.priceChipNegotiable', 'VB'));
                                }
                            }}
                            className={`px-3 py-1.5 rounded-xl text-xs font-bold border transition-all cursor-pointer ${
                                priceMode === 'negotiable'
                                    ? 'bg-theme-primary text-white border-theme-primary'
                                    : 'bg-white text-theme-secondary border-theme-subtle hover:border-theme-primary/40'
                            }`}
                            data-testid="price-chip-negotiable"
                        >
                            {t('marketplace.priceChipNegotiable', 'VB')}
                        </button>
                        <button
                            type="button"
                            onClick={() => {
                                if (priceMode === 'minuto') {
                                    setPriceMode('none');
                                    setPriceAmount('');
                                    setPricing('');
                                } else {
                                    setPriceMode('minuto');
                                    const amt = priceAmount.trim();
                                    setPricing(amt ? `${amt} Minuto` : '');
                                }
                            }}
                            className={`px-3 py-1.5 rounded-xl text-xs font-bold border transition-all cursor-pointer ${
                                priceMode === 'minuto'
                                    ? 'bg-theme-primary text-white border-theme-primary'
                                    : 'bg-white text-theme-secondary border-theme-subtle hover:border-theme-primary/40'
                            }`}
                            data-testid="price-chip-minuto"
                        >
                            {t('marketplace.priceChipMinuto', 'Minuto')}
                        </button>
                        <button
                            type="button"
                            onClick={() => {
                                if (priceMode === 'freetaler') {
                                    setPriceMode('none');
                                    setPriceAmount('');
                                    setPricing('');
                                } else {
                                    setPriceMode('freetaler');
                                    const amt = priceAmount.trim();
                                    setPricing(amt ? `${amt} FreeTaler` : '');
                                }
                            }}
                            className={`px-3 py-1.5 rounded-xl text-xs font-bold border transition-all cursor-pointer ${
                                priceMode === 'freetaler'
                                    ? 'bg-theme-primary text-white border-theme-primary'
                                    : 'bg-white text-theme-secondary border-theme-subtle hover:border-theme-primary/40'
                            }`}
                            data-testid="price-chip-freetaler"
                        >
                            {t('marketplace.priceChipFreetaler', 'FreeTaler')}
                        </button>
                        <Advanced>
                            <button
                                type="button"
                                onClick={() => setPriceMode('freetext')}
                                className={`px-3 py-1.5 rounded-xl text-xs font-bold border transition-all cursor-pointer ${
                                    priceMode === 'freetext'
                                        ? 'bg-theme-primary text-white border-theme-primary'
                                        : 'bg-white text-theme-secondary border-theme-subtle hover:border-theme-primary/40'
                                }`}
                                data-testid="price-chip-freetext"
                            >
                                {t('marketplace.priceChipFreetext', 'Freitext')}
                            </button>
                        </Advanced>
                    </div>

                    {(priceMode === 'minuto' || priceMode === 'freetaler') && (
                        <div className="flex items-center gap-2">
                            <Input
                                value={priceAmount}
                                onChange={(e) => {
                                    const val = e.target.value;
                                    setPriceAmount(val);
                                    const unit = priceMode === 'minuto' ? 'Minuto' : 'FreeTaler';
                                    setPricing(val.trim() ? `${val.trim()} ${unit}` : '');
                                }}
                                placeholder={t('marketplace.adPriceAmountPlaceholder', 'z. B. 10')}
                                className="max-w-[160px]"
                                data-testid="ad-price-amount-input"
                            />
                            <span className="text-xs font-bold text-theme-secondary">
                                {priceMode === 'minuto' ? 'Minuto' : 'FreeTaler'}
                            </span>
                        </div>
                    )}

                    {priceMode === 'freetext' && pricing.trim() && (
                        <div className="flex items-center justify-between gap-2 px-3 py-1.5 rounded-xl bg-slate-50 border border-theme-subtle text-xs text-theme-secondary">
                            <span className="truncate font-medium">{pricing}</span>
                            <button
                                type="button"
                                onClick={() => {
                                    setPriceMode('none');
                                    setPriceAmount('');
                                    setPricing('');
                                }}
                                className="text-theme-light hover:text-rose-600 font-bold px-1 cursor-pointer"
                                title={t('common.clear', 'Zurücksetzen')}
                                data-testid="price-chip-custom-clear"
                            >
                                ×
                            </button>
                        </div>
                    )}

                    <Advanced>
                        <Input
                            value={pricing}
                            onChange={(e) => {
                                setPriceMode('freetext');
                                setPricing(e.target.value);
                            }}
                            placeholder={t('marketplace.adPricingPlaceholder', 'z. B. 10 Minuto / 1 Std. oder VB')}
                            maxLength={40}
                            data-testid="ad-pricing-input"
                        />
                    </Advanced>
                </div>

                {/* 5. Duration: Expert mode only for Offer/Request (Events expire automatically after event date) */}
                {kind !== 'event' && (
                    <Advanced>
                    <div className="space-y-1.5">
                        <label className="text-[11px] font-black text-theme-light uppercase tracking-wider block">
                            {t('marketplace.adDurationLabel', 'Laufzeit')}
                        </label>
                        {!isEditMode ? (
                            <div className="space-y-2">
                                <SegmentedTabs<string>
                                    fullWidth
                                    activeTab={String(durationDays)}
                                    onChange={(tab) => setDurationDays(Number(tab))}
                                    tabs={[
                                        { id: '30', label: t('marketplace.duration30Days', '30 Tage') },
                                        { id: '90', label: t('marketplace.duration90Days', '90 Tage (Standard)') },
                                        { id: '180', label: t('marketplace.duration180Days', '180 Tage') },
                                    ]}
                                />
                                <p className="text-[11px] text-theme-light leading-snug">
                                    {t('marketplace.adDurationHint', 'Du kannst dein Inserat jederzeit vor oder nach Ablauf beliebig oft verlängern.')}
                                </p>
                            </div>
                        ) : (
                            <div className="p-3 rounded-xl bg-bg-app border border-theme-subtle flex items-center gap-2 text-xs text-theme-secondary">
                                <Calendar size={15} className="text-theme-primary shrink-0" />
                                <span>
                                    {t(
                                        'marketplace.adEditingDurationInfo',
                                        'Restlaufzeit: noch {{days}} Tage (bis {{date}}). Eine Verlängerung ist nach dem Speichern per Klick auf „Verlängern“ möglich.',
                                        {
                                            days: Math.max(
                                                0,
                                                Math.ceil(
                                                    ((targetAd?.expiresAt || 0) * 1000 - Date.now()) /
                                                        86_400_000,
                                                ),
                                            ),
                                            date: formatExpiryDate(targetAd?.expiresAt || 0),
                                        },
                                    )}
                                </span>
                            </div>
                        )}
                    </div>
                    </Advanced>
                )}

                {/* 6. More details (Image Upload + Is Remote) */}
                <AdvancedDisclosure
                    title={t('marketplace.adMoreDetailsTitle', 'Weitere Angaben (Bild & Online)')}
                    isCustom={Boolean(imagePreviewUri || targetAd?.imageToken || isRemote)}
                    toggleTestId="ad-more-details-toggle"
                    contentTestId="ad-more-details-content"
                >
                    <div className="space-y-4">
                        {/* Image upload section (optional) */}
                        <div className="space-y-1.5">
                            <div className="flex items-center justify-between">
                                <label className="text-[11px] font-black text-theme-light uppercase tracking-wider block">
                                    {t('marketplace.adImageLabel', 'Inseratsbild (optional)')}
                                </label>
                                <span className="text-[10px] font-semibold text-theme-light" data-testid="media-quota-badge">
                                    {(() => {
                                        const hadSavedImage = Boolean(targetAd?.imageToken);
                                        const effectiveUsed = Math.max(
                                            0,
                                            (mediaUsedCount ?? 0) +
                                                (!hadSavedImage && typeof imageWebpDataUri === 'string' ? 1 : 0) -
                                                (hadSavedImage && imageWebpDataUri === null ? 1 : 0),
                                        );
                                        return t('marketplace.mediaQuotaStatus', '{{used}} von {{max}} Bildern belegt', {
                                            used: effectiveUsed,
                                            max: mediaMaxCount ?? MAX_ADS_PER_CARD,
                                        });
                                    })()}
                                </span>
                            </div>

                            <div className="p-3 rounded-2xl bg-bg-app/50 border border-theme-subtle space-y-3">
                                <input
                                    ref={fileInputRef}
                                    type="file"
                                    accept="image/*"
                                    data-testid="ad-image-file-input"
                                    onChange={handleImageFileChange}
                                    className="hidden"
                                />

                                {imagePreviewUri ? (
                                    <div className="space-y-2">
                                        <div className="rounded-xl overflow-hidden border border-theme-subtle max-h-48 bg-white flex items-center justify-center">
                                            <img
                                                src={imagePreviewUri}
                                                alt="Ad preview"
                                                className="w-full max-h-48 object-cover rounded-xl"
                                            />
                                        </div>
                                        <div className="flex items-center gap-2">
                                            <Button
                                                type="button"
                                                size="xs"
                                                variant="outline"
                                                onClick={() => fileInputRef.current?.click()}
                                                className="flex items-center gap-1.5"
                                            >
                                                <Upload size={13} />
                                                <span>{t('marketplace.adImageUpload', 'Bild auswählen')}</span>
                                            </Button>
                                            <Button
                                                type="button"
                                                size="xs"
                                                variant="secondary"
                                                data-testid="ad-image-remove-btn"
                                                onClick={handleRemoveImage}
                                                className="flex items-center gap-1.5"
                                            >
                                                <Trash2 size={13} />
                                                <span>{t('marketplace.adImageRemove', 'Bild entfernen')}</span>
                                            </Button>
                                        </div>
                                    </div>
                                ) : (
                                    <div className="flex items-center gap-3">
                                        <Button
                                            type="button"
                                            size="xs"
                                            variant="outline"
                                            onClick={() => fileInputRef.current?.click()}
                                            className="flex items-center gap-1.5"
                                        >
                                            <Upload size={13} />
                                            <span>{t('marketplace.adImageUpload', 'Bild auswählen')}</span>
                                        </Button>
                                        <span className="text-[10px] text-theme-light leading-snug">
                                            {t('marketplace.adImageHint', 'Max. 800×800 Pixel, WebP komprimiert (max. 100 KB).')}
                                        </span>
                                    </div>
                                )}
                            </div>
                        </div>

                        {/* Is remote toggle */}
                        <div>
                            <label className="flex items-start gap-3 p-3 rounded-xl bg-bg-app/50 border border-theme-subtle cursor-pointer hover:bg-bg-app transition-colors">
                                <input
                                    type="checkbox"
                                    checked={isRemote}
                                    onChange={(e) => setIsRemote(e.target.checked)}
                                    className="mt-0.5 rounded text-theme-primary focus:ring-theme-primary"
                                    data-testid="ad-is-remote-checkbox"
                                />
                                <div className="min-w-0">
                                    <span className="text-xs font-bold text-theme-secondary block">
                                        {t('marketplace.adIsRemoteLabel', 'Ortsunabhängig / Online / Versand (überregional sichtbar)')}
                                    </span>
                                    <span className="text-[11px] text-theme-light block mt-0.5 leading-snug">
                                        {t('marketplace.adIsRemoteDesc', 'Dieses Inserat wird auch bei regionaler Filterung als ortsunabhängig angezeigt.')}
                                    </span>
                                </div>
                            </label>
                        </div>
                    </div>
                </AdvancedDisclosure>

                {/* 7. Publish immediately toggle (on create only; defaults to local draft) */}
                {!isEditMode && (
                    <label
                        className={`flex items-start gap-3 p-3.5 rounded-2xl border transition-colors ${
                            !cardPublished || isLimitReached
                                ? 'bg-slate-50/80 border-slate-200 cursor-not-allowed opacity-80'
                                : publishNow
                                    ? 'bg-emerald-50/60 border-emerald-300 cursor-pointer'
                                    : 'bg-slate-50/80 border-theme-subtle cursor-pointer hover:bg-bg-app'
                        }`}
                    >
                        <input
                            type="checkbox"
                            checked={publishNow && cardPublished && !isLimitReached}
                            disabled={!cardPublished || isLimitReached}
                            onChange={(e) => setPublishNow(e.target.checked)}
                            className="mt-0.5 rounded accent-theme-primary"
                            data-testid="ad-publish-now-checkbox"
                        />
                        <div className="min-w-0">
                            <span className="text-xs font-bold text-theme-secondary block">
                                {t('marketplace.adPublishNowLabel', 'Direkt veröffentlichen')}
                            </span>
                            <span className="text-[11px] text-theme-light block mt-0.5 leading-snug">
                                {!cardPublished
                                    ? t(
                                          'marketplace.adPublishNowCardUnpublishedHint',
                                          'Wird zunächst lokal als Entwurf gespeichert. Anschließend kannst du es zusammen mit deiner Visitenkarte veröffentlichen.',
                                      )
                                    : isLimitReached
                                        ? t(
                                              'marketplace.adPublishNowLimitHint',
                                              'Das Limit von {{limit}} veröffentlichten Inseraten ist erreicht. Du kannst dieses Inserat aber als Entwurf speichern.',
                                              { limit: maxAds },
                                          )
                                        : publishNow
                                            ? t(
                                                  'marketplace.adPublishNowActiveHint',
                                                  'Das Inserat wird direkt auf der Pinnwand veröffentlicht.',
                                              )
                                            : t(
                                                  'marketplace.adPublishNowHint',
                                                  'Standardmäßig wird das Inserat erst einmal lokal als Entwurf gespeichert.',
                                              )}
                            </span>
                        </div>
                    </label>
                )}

                {/* Footer buttons */}
                <div className="flex flex-wrap items-center justify-end gap-2 pt-3 border-t border-theme-subtle/50">
                    <Button variant="secondary" size="sm" type="button" onClick={onClose} disabled={isSaving}>
                        {t('common.cancel', 'Abbrechen')}
                    </Button>
                    <Button
                        variant="primary"
                        size="sm"
                        type="submit"
                        data-testid="ad-submit-button"
                        disabled={isSaving || isCompressingImage || !title.trim() || (publishNow && isLimitReached)}
                    >
                        {isSaving
                            ? t('common.saving', 'Speichern...')
                            : isEditMode
                                ? t('common.save', 'Speichern')
                                : publishNow && cardPublished && !isLimitReached
                                    ? t('marketplace.saveAndPublishBtn', 'Speichern & Veröffentlichen')
                                    : t('marketplace.saveAsDraftBtn', 'Als Entwurf speichern')}
                    </Button>
                </div>
            </form>
        </ModalShell>
    );
};
