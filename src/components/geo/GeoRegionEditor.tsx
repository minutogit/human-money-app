// src/components/geo/GeoRegionEditor.tsx
import React, { useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
    ChevronDown,
    ExternalLink,
    Globe,
    MapPin,
    Navigation,
    Plus,
    RefreshCw,
    Search,
    ShieldCheck,
    X,
} from 'lucide-react';
import { Address } from '../../types';
import { Advanced } from '../ui/Advanced';
import { Button } from '../ui/Button';
import { Disclosure } from '../ui/Disclosure';
import { HelpIcon } from '../ui/HelpIcon';
import { Input } from '../ui/Input';
import {
    applyPrivacyJitter,
    buildOsmCheckUrl,
    DEFAULT_GEO_RADIUS_KM,
    formatGeoCircle,
    GEO_RADIUS_PRESETS,
    GeoCircle,
    getCurrentDeviceCoordinates,
    isValidGeoEntry,
    MAX_GEO_ENTRIES,
    MAX_GEO_RADIUS_KM,
    MIN_GEO_RADIUS_KM,
    NominatimPlaceCandidate,
    normalizeGeoList,
    parseGeoCircle,
    searchPlacesNominatim,
} from '../../utils/geoUtils';
import { openStrictHttpsUrl } from '../../utils/externalLinks';
import {
    findUniqueExactOfflineCity,
    formatGeoChipLabel,
    OfflineCity,
    searchOfflineCities,
} from '../../utils/offlineGeoMap';
import { translateError } from '../../utils/errorHelper';
import { GEO_CIRCLE_PALETTE, OfflineGeoMapPreview } from './OfflineGeoMapPreview';

export interface GeoRegionEditorProps {
    geo: string[];
    onChange: (nextGeo: string[]) => void;
    addressForShortcut?: Address;
    compact?: boolean;
}

const PRESET_LABEL_KEYS: Record<(typeof GEO_RADIUS_PRESETS)[number], { key: string; fallback: string }> = {
    5: { key: 'profile.geo.tierHome', fallback: 'Wohnort (5 km)' },
    20: { key: 'profile.geo.tierRegion', fallback: 'Region (20 km)' },
    80: { key: 'profile.geo.tierSupraregional', fallback: 'Überregional (80 km)' },
    300: { key: 'profile.geo.tierMacro', fallback: 'Großraum (300 km)' },
};

/**
 * Address-independent, offline-first collapsible editor for 0..3 privacy-jittered circular
 * geo regions (`lat:lon:radius_km`) with offline city search, mobile-ready offline GPS,
 * Nominatim disambiguation, zoomable offline SVG preview, and OpenStreetMap check link.
 */
export const GeoRegionEditor: React.FC<GeoRegionEditorProps> = ({
    geo,
    onChange,
    addressForShortcut,
    compact = false,
}) => {
    const { t, i18n } = useTranslation();

    const normalizedEntries = useMemo(() => normalizeGeoList(geo), [geo]);
    const parsedCircles = useMemo(
        () => normalizedEntries.map((entry) => parseGeoCircle(entry)).filter((c): c is GeoCircle => Boolean(c)),
        [normalizedEntries],
    );

    // Ephemeral in-RAM anchors keyed by canonical string so we never persist raw locations
    // and never random-walk when reopening a saved profile.
    const [anchorByEntry, setAnchorByEntry] = useState<Record<string, { lat: number; lon: number; exact: boolean }>>({});
    const [isExpanded, setIsExpanded] = useState<boolean>(() => normalizedEntries.length === 0);
    const userInteractedRef = useRef(false);
    const [showPrivacyInfo, setShowPrivacyInfo] = useState<boolean>(false);
    const [isPickerOpen, setIsPickerOpen] = useState<boolean>(false);
    const [searchQuery, setSearchQuery] = useState('');
    const [defaultRadiusKm, setDefaultRadiusKm] = useState<number>(DEFAULT_GEO_RADIUS_KM);
    const [exactCenter, setExactCenter] = useState<boolean>(false);
    const [onlineCandidates, setOnlineCandidates] = useState<NominatimPlaceCandidate[]>([]);
    const [recognizedNotice, setRecognizedNotice] = useState<{
        label: string;
        exact: boolean;
        publicLabel?: string;
    } | null>(null);
    const [isSearching, setIsSearching] = useState(false);
    const [localError, setLocalError] = useState<string | null>(null);
    const [manualEntryInput, setManualEntryInput] = useState('');
    const [customRadiusDrafts, setCustomRadiusDrafts] = useState<Record<string, string>>({});

    // Async race & unmount protection + latest state refs for in-flight search/GPS completions.
    const isMountedRef = useRef(true);
    const requestSeqRef = useRef(0);
    const abortControllerRef = useRef<AbortController | null>(null);
    const entriesRef = useRef(normalizedEntries);
    const defaultRadiusRef = useRef(defaultRadiusKm);
    const exactCenterRef = useRef(exactCenter);
    entriesRef.current = normalizedEntries;
    defaultRadiusRef.current = defaultRadiusKm;
    exactCenterRef.current = exactCenter;

    useEffect(() => {
        isMountedRef.current = true;
        return () => {
            isMountedRef.current = false;
            abortControllerRef.current?.abort();
            abortControllerRef.current = null;
        };
    }, []);

    useEffect(() => {
        if (!userInteractedRef.current) {
            setIsExpanded(normalizedEntries.length === 0);
        }
    }, [normalizedEntries.length]);

    const handleToggleOpen = (next: boolean) => {
        userInteractedRef.current = true;
        setIsExpanded(next);
    };

    const cancelPendingSearch = () => {
        requestSeqRef.current += 1;
        abortControllerRef.current?.abort();
        abortControllerRef.current = null;
        setIsSearching(false);
    };

    const offlineMatches: OfflineCity[] = useMemo(
        () => searchOfflineCities(searchQuery, 5),
        [searchQuery],
    );

    const originAnchors = useMemo(
        () => normalizedEntries.map((entry) => anchorByEntry[entry] ?? null),
        [normalizedEntries, anchorByEntry],
    );

    const hasAddressShortcut = Boolean(addressForShortcut?.city?.trim() || addressForShortcut?.zipCode?.trim());
    const showPicker = normalizedEntries.length === 0 || isPickerOpen;

    const buildCircleFromAnchor = (
        anchorLat: number,
        anchorLon: number,
        radiusKm: number,
        useExactCenter: boolean = exactCenterRef.current,
    ): string | null => {
        const coords = useExactCenter
            ? { lat: anchorLat, lon: anchorLon }
            : applyPrivacyJitter(anchorLat, anchorLon, radiusKm);
        return formatGeoCircle(coords.lat, coords.lon, radiusKm);
    };

    const addCircleFromAnchor = (
        anchorLat: number,
        anchorLon: number,
        label?: string,
        radiusKm: number = defaultRadiusRef.current,
        useExactOverride?: boolean,
    ) => {
        userInteractedRef.current = true;
        const currentEntries = entriesRef.current;
        if (currentEntries.length >= MAX_GEO_ENTRIES) return;
        const resolvedExact = useExactOverride ?? exactCenterRef.current;
        const formatted = buildCircleFromAnchor(anchorLat, anchorLon, radiusKm, resolvedExact);
        if (!formatted) return;

        const next = normalizeGeoList([...currentEntries, formatted]);
        setAnchorByEntry((prev) => ({
            ...prev,
            [formatted]: { lat: anchorLat, lon: anchorLon, exact: resolvedExact },
        }));
        const publicLabel = !resolvedExact ? formatGeoChipLabel(formatted, t) : undefined;
        onChange(next);
        setSearchQuery('');
        setOnlineCandidates([]);
        setLocalError(null);
        setRecognizedNotice(label ? { label, exact: resolvedExact, publicLabel } : null);
        setExactCenter(false);
        setIsPickerOpen(false);
        setIsExpanded(true);
    };

    const clearDraftForEntry = (rawEntry: string) => {
        setCustomRadiusDrafts((prev) => {
            if (!(rawEntry in prev)) return prev;
            const copy = { ...prev };
            delete copy[rawEntry];
            return copy;
        });
    };

    const handleChangeRadius = (idx: number, nextRadiusKm: number) => {
        if (!Number.isInteger(nextRadiusKm) || nextRadiusKm < MIN_GEO_RADIUS_KM || nextRadiusKm > MAX_GEO_RADIUS_KM) {
            return;
        }
        userInteractedRef.current = true;
        const currentRaw = normalizedEntries[idx];
        const currentCircle = parsedCircles[idx];
        if (!currentRaw || !currentCircle) return;

        const anchor = anchorByEntry[currentRaw];
        const updatedRaw = anchor
            ? buildCircleFromAnchor(anchor.lat, anchor.lon, nextRadiusKm, anchor.exact)
            : formatGeoCircle(currentCircle.lat, currentCircle.lon, nextRadiusKm);
        if (!updatedRaw) return;

        const copy = [...normalizedEntries];
        copy[idx] = updatedRaw;
        const next = normalizeGeoList(copy);
        if (anchor) {
            setAnchorByEntry((prev) => ({ ...prev, [updatedRaw]: anchor }));
        }
        clearDraftForEntry(currentRaw);
        setRecognizedNotice(null);
        onChange(next);
    };

    const handleReroll = (idx: number) => {
        userInteractedRef.current = true;
        const currentRaw = normalizedEntries[idx];
        const currentCircle = parsedCircles[idx];
        if (!currentRaw || !currentCircle) return;
        const anchor = anchorByEntry[currentRaw];
        if (!anchor) return;

        const updatedRaw = buildCircleFromAnchor(anchor.lat, anchor.lon, currentCircle.radiusKm, false);
        if (!updatedRaw) return;

        const copy = [...normalizedEntries];
        copy[idx] = updatedRaw;
        const next = normalizeGeoList(copy);
        setAnchorByEntry((prev) => ({ ...prev, [updatedRaw]: { ...anchor, exact: false } }));
        clearDraftForEntry(currentRaw);
        setRecognizedNotice(null);
        onChange(next);
    };

    const handleRemove = (idx: number) => {
        userInteractedRef.current = true;
        const removedRaw = normalizedEntries[idx];
        const next = normalizedEntries.filter((_, i) => i !== idx);
        if (removedRaw) {
            clearDraftForEntry(removedRaw);
        }
        onChange(next);
        setRecognizedNotice(null);
        if (next.length === 0) {
            setIsExpanded(true);
        }
    };

    const handleOnlineSearch = async (queryOverride?: string) => {
        userInteractedRef.current = true;
        const q = (queryOverride ?? searchQuery).trim();
        if (!q) return;
        const seq = ++requestSeqRef.current;
        abortControllerRef.current?.abort();
        const controller = new AbortController();
        abortControllerRef.current = controller;

        setIsSearching(true);
        setLocalError(null);
        setOnlineCandidates([]);
        try {
            const results = await searchPlacesNominatim(q, {
                language: i18n.language,
                limit: 5,
                signal: controller.signal,
            });
            if (!isMountedRef.current || requestSeqRef.current !== seq) return;
            if (results.length === 0) {
                setLocalError(
                    t('profile.geo.noPlaceFound', 'Kein passender Ort gefunden. Bitte prüfe die Schreibweise oder nimm die nächste größere Stadt.'),
                );
                return;
            }
            if (results.length === 1) {
                addCircleFromAnchor(results[0].lat, results[0].lon, results[0].shortLabel);
                return;
            }
            setOnlineCandidates(results);
        } catch (err) {
            if (!isMountedRef.current || requestSeqRef.current !== seq) return;
            setLocalError(translateError(err, t));
        } finally {
            if (abortControllerRef.current === controller) {
                abortControllerRef.current = null;
            }
            if (isMountedRef.current && requestSeqRef.current === seq) {
                setIsSearching(false);
            }
        }
    };

    const handleUseAddressShortcut = async () => {
        userInteractedRef.current = true;
        if (!addressForShortcut) return;
        const city = addressForShortcut.city?.trim() || '';
        const zip = addressForShortcut.zipCode?.trim() || '';
        const country = addressForShortcut.country?.trim() || '';
        const parts = [city, zip, country].filter(Boolean);
        if (parts.length === 0) return;

        if (city && !zip) {
            const offline = findUniqueExactOfflineCity(city, country);
            if (offline) {
                cancelPendingSearch();
                const label = offline.countryCode ? `${offline.name}, ${offline.countryCode}` : offline.name;
                addCircleFromAnchor(offline.lat, offline.lon, label);
                return;
            }
        }
        await handleOnlineSearch(parts.join(', '));
    };

    const handleUseDeviceGps = async () => {
        userInteractedRef.current = true;
        const seq = ++requestSeqRef.current;
        abortControllerRef.current?.abort();
        abortControllerRef.current = null;

        setIsSearching(true);
        setLocalError(null);
        setOnlineCandidates([]);
        try {
            const coords = await getCurrentDeviceCoordinates();
            if (!isMountedRef.current || requestSeqRef.current !== seq) return;
            addCircleFromAnchor(
                coords.lat,
                coords.lon,
                t('profile.geo.gpsRecognized', 'Aktueller Gerätestandort'),
            );
        } catch (err) {
            if (!isMountedRef.current || requestSeqRef.current !== seq) return;
            setLocalError(translateError(err, t));
        } finally {
            if (isMountedRef.current && requestSeqRef.current === seq) {
                setIsSearching(false);
            }
        }
    };

    const handleAddManualEntry = () => {
        const trimmed = manualEntryInput.trim();
        if (!isValidGeoEntry(trimmed) || entriesRef.current.length >= MAX_GEO_ENTRIES) return;
        userInteractedRef.current = true;
        cancelPendingSearch();
        onChange(normalizeGeoList([...entriesRef.current, trimmed]));
        setManualEntryInput('');
        setLocalError(null);
        setRecognizedNotice(null);
        setIsExpanded(true);
    };

    const collapsedSubtitle =
        !isExpanded && parsedCircles.length > 0 ? (
            <div className="flex flex-wrap items-center gap-1.5 mt-1" data-testid="profile-geo-summary">
                {parsedCircles.map((circle, idx) => {
                    const raw = normalizedEntries[idx];
                    return (
                        <span
                            key={raw || idx}
                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-white border border-theme-subtle text-[11px] font-semibold text-theme-secondary"
                        >
                            <MapPin size={11} className="text-theme-primary shrink-0" />
                            <span>{formatGeoChipLabel(circle, t)}</span>
                            <Advanced>
                                <span className="text-[10px] font-mono text-theme-light">({raw})</span>
                            </Advanced>
                        </span>
                    );
                })}
            </div>
        ) : undefined;

    return (
        <div
            className="rounded-2xl bg-theme-primary/[0.04] border border-theme-primary/25 overflow-hidden"
            data-testid="profile-geo-section"
        >
            <Disclosure
                open={isExpanded}
                onOpenChange={handleToggleOpen}
                toggleTestId="geo-region-disclosure-toggle"
                contentTestId="geo-region-disclosure-content"
                icon={<Globe size={15} className="text-theme-primary" />}
                title={
                    <span className="text-xs font-black uppercase tracking-wider text-theme-secondary">
                        {t('profile.geo.titleShort', 'Wirkungsbereich')}
                    </span>
                }
                badge={
                    <span className="text-[11px] font-semibold text-theme-primary">
                        {normalizedEntries.length > 0
                            ? t('profile.geo.selectedCount', '{{count}} / {{max}} aktiv', {
                                  count: normalizedEntries.length,
                                  max: MAX_GEO_ENTRIES,
                              })
                            : t('profile.geo.recommendedBadge', 'Stark empfohlen')}
                    </span>
                }
                subtitle={collapsedSubtitle}
                headerAccessory={<HelpIcon topic="geoRegion" size={15} />}
                buttonClassName="w-full flex items-center justify-between gap-2 px-3.5 py-2.5 text-left hover:bg-theme-primary/[0.03] transition-colors cursor-pointer"
                contentClassName="px-3.5 pb-3.5 pt-1 space-y-2.5 border-t border-theme-primary/15"
            >
                {/* Compact empty-state line */}
                {normalizedEntries.length === 0 && (
                    <p
                        className="p-2 rounded-xl bg-amber-500/10 border border-amber-500/25 text-amber-950 text-[11px] leading-snug"
                        data-testid="geo-empty-recommendation"
                    >
                        {t(
                            'profile.geo.emptyShortNotice',
                            'Empfohlen für lokale Angebote & Gutscheine — dein Kreis wird automatisch leicht zufällig versetzt.',
                        )}
                    </p>
                )}

                {recognizedNotice && (
                    <p
                        className="text-[11px] text-emerald-700 bg-emerald-50 border border-emerald-200 rounded-lg px-2.5 py-1.5 font-medium"
                        data-testid="geo-recognized-banner"
                    >
                        {recognizedNotice.exact
                            ? t('profile.geo.recognizedPlaceExact', 'Übernommen: {{label}} (exakter Mittelpunkt)', {
                                  label: recognizedNotice.label,
                              })
                            : recognizedNotice.publicLabel
                              ? t(
                                    'profile.geo.recognizedPlaceWithPublic',
                                    'Übernommen: {{label}} — im Inserat/Gutschein sichtbar: {{publicLabel}} (leicht zufällig versetzt).',
                                    {
                                        label: recognizedNotice.label,
                                        publicLabel: recognizedNotice.publicLabel,
                                    },
                                )
                              : t('profile.geo.recognizedPlace', 'Übernommen: {{label}} (leicht versetzt)', {
                                    label: recognizedNotice.label,
                                })}
                    </p>
                )}

                {/* Active region cards */}
                {parsedCircles.length > 0 && (
                    <div className="space-y-2" data-testid="profile-geo-chips">
                        {parsedCircles.map((circle, idx) => {
                            const raw = normalizedEntries[idx];
                            const hasAnchor = Boolean(anchorByEntry[raw]);
                            const palette = GEO_CIRCLE_PALETTE[idx % GEO_CIRCLE_PALETTE.length];
                            const customDraft = customRadiusDrafts[raw] ?? String(circle.radiusKm);
                            const parsedCustomRadius = Number(customDraft);
                            const isValidCustomRadius =
                                Number.isInteger(parsedCustomRadius) &&
                                parsedCustomRadius >= MIN_GEO_RADIUS_KM &&
                                parsedCustomRadius <= MAX_GEO_RADIUS_KM;
                            return (
                                <div
                                    key={raw}
                                    className="p-2.5 rounded-xl bg-white border border-theme-subtle space-y-2 shadow-2xs"
                                    data-testid={`geo-region-card-${idx}`}
                                >
                                    <div className="flex items-center justify-between gap-2">
                                        <div className="flex items-center gap-1.5 min-w-0">
                                            <MapPin size={13} className="shrink-0" style={{ color: palette.stroke }} />
                                            <span className="text-xs font-bold text-theme-secondary truncate">
                                                {formatGeoChipLabel(circle, t)}
                                            </span>
                                            <Advanced>
                                                <span className="text-[11px] font-mono text-theme-light shrink-0">
                                                    ({raw})
                                                </span>
                                            </Advanced>
                                        </div>
                                        <button
                                            type="button"
                                            onClick={() => handleRemove(idx)}
                                            aria-label={t('profile.geo.removeRegion', 'Region entfernen')}
                                            data-testid={`geo-remove-${idx}`}
                                            className="p-1 rounded-lg text-theme-light hover:text-rose-600 hover:bg-rose-50 cursor-pointer shrink-0"
                                        >
                                            <X size={13} />
                                        </button>
                                    </div>

                                    {/* 4 clear radius tiers */}
                                    <div className="grid grid-cols-2 sm:grid-cols-4 gap-1.5">
                                        {GEO_RADIUS_PRESETS.map((presetKm) => {
                                            const active = circle.radiusKm === presetKm;
                                            const meta = PRESET_LABEL_KEYS[presetKm];
                                            return (
                                                <button
                                                    key={presetKm}
                                                    type="button"
                                                    data-testid={`geo-tier-${idx}-${presetKm}`}
                                                    onClick={() => handleChangeRadius(idx, presetKm)}
                                                    className={`px-1.5 py-1.5 rounded-lg text-[10.5px] sm:text-[11px] font-semibold border transition-colors cursor-pointer text-center whitespace-nowrap ${
                                                        active
                                                            ? 'bg-theme-primary text-white border-theme-primary'
                                                            : 'bg-bg-app/60 text-theme-secondary border-theme-subtle hover:border-theme-primary/50'
                                                    }`}
                                                >
                                                    <span>{t(meta.key, meta.fallback)}</span>
                                                </button>
                                            );
                                        })}
                                    </div>

                                    <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
                                        <div className="flex flex-wrap items-center gap-1.5">
                                            {hasAnchor && (
                                                <Button
                                                    type="button"
                                                    size="xs"
                                                    variant="outline"
                                                    data-testid={`geo-reroll-${idx}`}
                                                    onClick={() => handleReroll(idx)}
                                                >
                                                    <RefreshCw size={11} className="mr-1 text-theme-primary" />
                                                    {t('profile.geo.rerollBtn', 'Neu platzieren')}
                                                </Button>
                                            )}
                                            <Button
                                                type="button"
                                                size="xs"
                                                variant="outline"
                                                data-testid={`geo-osm-check-${idx}`}
                                                onClick={() => void openStrictHttpsUrl(buildOsmCheckUrl(circle))}
                                            >
                                                <ExternalLink size={11} className="mr-1 text-theme-primary" />
                                                {t('profile.geo.checkOnOsm', 'Auf OpenStreetMap prüfen')}
                                            </Button>
                                        </div>

                                        <Advanced>
                                            <div className="flex items-center gap-1">
                                                <Input
                                                    type="number"
                                                    min={MIN_GEO_RADIUS_KM}
                                                    max={MAX_GEO_RADIUS_KM}
                                                    value={customDraft}
                                                    onChange={(e) =>
                                                        setCustomRadiusDrafts((prev) => ({
                                                            ...prev,
                                                            [raw]: e.target.value,
                                                        }))
                                                    }
                                                    className="w-16 text-xs font-mono"
                                                    data-testid={`geo-custom-radius-input-${idx}`}
                                                />
                                                <span className="text-[11px] text-theme-light">km</span>
                                                <Button
                                                    type="button"
                                                    size="xs"
                                                    variant="outline"
                                                    disabled={!isValidCustomRadius}
                                                    data-testid={`geo-custom-radius-apply-${idx}`}
                                                    onClick={() => {
                                                        if (isValidCustomRadius) {
                                                            handleChangeRadius(idx, parsedCustomRadius);
                                                        }
                                                    }}
                                                >
                                                    {t('common.apply', 'Übernehmen')}
                                                </Button>
                                            </div>
                                        </Advanced>
                                    </div>

                                    <OfflineGeoMapPreview
                                        circles={[circle]}
                                        originAnchors={[originAnchors[idx] ?? null]}
                                        colorIndex={idx}
                                        compact={compact}
                                        height={parsedCircles.length > 1 ? 155 : compact ? 175 : 210}
                                        showAnchorLegend={false}
                                    />
                                </div>
                            );
                        })}
                        {originAnchors.some((a) => a !== null) && (
                            <p
                                data-testid="geo-anchor-legend"
                                className="text-[11px] text-theme-light flex items-center gap-1.5"
                            >
                                <span className="inline-block w-2.5 h-2.5 rounded-full border border-dashed border-amber-600 shrink-0" />
                                <span>
                                    {t(
                                        'profile.geo.anchorLegend',
                                        'Gestrichelter Punkt = dein lokaler Bezugsort (wird nie gespeichert). Geteilt wird nur der markierte Kreis.',
                                    )}
                                </span>
                            </p>
                        )}
                    </div>
                )}

                {/* Add another region button for commuters */}
                {normalizedEntries.length > 0 && normalizedEntries.length < MAX_GEO_ENTRIES && !isPickerOpen && (
                    <div>
                        <Button
                            type="button"
                            size="xs"
                            variant="outline"
                            data-testid="geo-add-another-btn"
                            onClick={() => setIsPickerOpen(true)}
                        >
                            <Plus size={12} className="mr-1 text-theme-primary" />
                            {t('profile.geo.addAnotherBtn', 'Weiteren Bereich hinzufügen (max. 3)')}
                        </Button>
                    </div>
                )}

                {/* Region picker (offline-first search + mobile offline GPS + optional address shortcut) */}
                {showPicker && normalizedEntries.length < MAX_GEO_ENTRIES && (
                    <div className="p-2.5 rounded-xl bg-white border border-theme-subtle space-y-2.5" data-testid="geo-picker-panel">
                        <div className="flex items-center justify-between gap-2">
                            <span className="text-[11px] font-bold text-theme-secondary">
                                {normalizedEntries.length === 0
                                    ? t('profile.geo.pickFirstTitle', 'Wirkungsbereich festlegen (empfohlen)')
                                    : t('profile.geo.pickAnotherTitle', 'Weiteren Bereich hinzufügen')}
                            </span>
                            {normalizedEntries.length > 0 && (
                                <button
                                    type="button"
                                    onClick={() => {
                                        cancelPendingSearch();
                                        setIsPickerOpen(false);
                                    }}
                                    className="text-[11px] text-theme-light hover:text-theme-secondary cursor-pointer"
                                >
                                    {t('common.cancel', 'Abbrechen')}
                                </button>
                            )}
                        </div>

                        {/* Initial size selector before choosing location */}
                        <div className="grid grid-cols-2 sm:grid-cols-4 gap-1.5">
                            {GEO_RADIUS_PRESETS.map((presetKm) => {
                                const meta = PRESET_LABEL_KEYS[presetKm];
                                return (
                                    <button
                                        key={presetKm}
                                        type="button"
                                        data-testid={`geo-default-tier-${presetKm}`}
                                        onClick={() => setDefaultRadiusKm(presetKm)}
                                        className={`px-1.5 py-1.5 rounded-lg text-[10.5px] sm:text-[11px] font-semibold border transition-colors cursor-pointer text-center whitespace-nowrap ${
                                            defaultRadiusKm === presetKm
                                                ? 'bg-theme-primary/15 text-theme-primary border-theme-primary/50'
                                                : 'bg-bg-app/50 text-theme-light border-theme-subtle'
                                        }`}
                                    >
                                        {t(meta.key, meta.fallback)}
                                    </button>
                                );
                            })}
                        </div>

                        {/* Search input (offline city index runs immediately; online Nominatim only on click) */}
                        <div className="flex flex-col sm:flex-row gap-2">
                            <div className="flex-1">
                                <Input
                                    value={searchQuery}
                                    onChange={(e) => {
                                        cancelPendingSearch();
                                        setSearchQuery(e.target.value);
                                        setOnlineCandidates([]);
                                        setLocalError(null);
                                    }}
                                    placeholder={t('profile.geo.searchPlaceholder', 'Ort oder PLZ eingeben...')}
                                    maxLength={100}
                                    data-testid="geo-place-search-input"
                                />
                            </div>
                            <Button
                                type="button"
                                size="xs"
                                variant="outline"
                                disabled={isSearching || !searchQuery.trim()}
                                onClick={() => void handleOnlineSearch()}
                                className="max-w-full whitespace-normal w-full sm:w-auto justify-center text-center h-auto"
                                data-testid="geo-online-search-btn"
                            >
                                <Search size={12} className="mr-1 shrink-0 text-theme-primary" />
                                {t('profile.geo.onlineSearchBtn', 'Online suchen (OpenStreetMap)')}
                            </Button>
                        </div>

                        {/* Instant offline city matches (0 network requests) */}
                        {offlineMatches.length > 0 && (
                            <div className="space-y-1" data-testid="geo-offline-results">
                                <span className="text-[10px] font-bold uppercase tracking-wider text-theme-light">
                                    {t('profile.geo.offlineMatchesTitle', 'Sofort offline verfügbar')}
                                </span>
                                <div className="flex flex-wrap gap-1.5">
                                    {offlineMatches.map((city) => (
                                        <button
                                            key={`${city.name}-${city.countryCode}-${city.lat}-${city.lon}`}
                                            type="button"
                                            data-testid={`geo-offline-city-${city.name}`}
                                            onClick={() => {
                                                cancelPendingSearch();
                                                addCircleFromAnchor(
                                                    city.lat,
                                                    city.lon,
                                                    city.countryCode ? `${city.name}, ${city.countryCode}` : city.name,
                                                );
                                            }}
                                            className="px-2.5 py-1 rounded-lg bg-bg-app hover:bg-theme-primary/10 border border-theme-subtle hover:border-theme-primary/40 text-xs font-medium text-theme-secondary cursor-pointer"
                                        >
                                            {city.countryCode ? `${city.name} (${city.countryCode})` : city.name}
                                        </button>
                                    ))}
                                </div>
                            </div>
                        )}

                        {/* Nominatim disambiguation candidates */}
                        {onlineCandidates.length > 0 && (
                            <div className="space-y-1" data-testid="geo-online-results">
                                <span className="text-[10px] font-bold uppercase tracking-wider text-theme-light">
                                    {t('profile.geo.selectPlaceTitle', 'Bitte passenden Ort auswählen:')}
                                </span>
                                <div className="space-y-1">
                                    {onlineCandidates.map((cand, idx) => (
                                        <button
                                            key={`${cand.lat}-${cand.lon}-${idx}`}
                                            type="button"
                                            data-testid={`geo-online-candidate-${idx}`}
                                            onClick={() => {
                                                cancelPendingSearch();
                                                addCircleFromAnchor(cand.lat, cand.lon, cand.shortLabel);
                                            }}
                                            className="w-full text-left px-2.5 py-1.5 rounded-lg bg-bg-app/70 hover:bg-theme-primary/10 border border-theme-subtle hover:border-theme-primary/40 text-xs text-theme-secondary cursor-pointer"
                                        >
                                            <span className="font-semibold block truncate">{cand.shortLabel}</span>
                                            <span className="text-[10px] text-theme-light block truncate">{cand.displayName}</span>
                                        </button>
                                    ))}
                                </div>
                            </div>
                        )}

                        {/* Offline GPS + Address Shortcut */}
                        <div className="flex flex-wrap items-center gap-2 pt-0.5 min-w-0">
                            <Button
                                type="button"
                                size="xs"
                                variant="outline"
                                disabled={isSearching}
                                onClick={() => void handleUseDeviceGps()}
                                className="max-w-full whitespace-normal w-full sm:w-auto justify-center text-center h-auto"
                                data-testid="geo-gps-btn"
                            >
                                <Navigation size={12} className="mr-1 shrink-0 text-theme-primary" />
                                {t('profile.geo.useDeviceGpsBtn', 'Aktuellen Standort verwenden (GPS · offline)')}
                            </Button>

                            {hasAddressShortcut && (
                                <Button
                                    type="button"
                                    size="xs"
                                    variant="outline"
                                    disabled={isSearching}
                                    onClick={() => void handleUseAddressShortcut()}
                                    className="max-w-full whitespace-normal w-full sm:w-auto justify-center text-center h-auto"
                                    data-testid="geo-from-address-btn"
                                >
                                    <MapPin size={12} className="mr-1 shrink-0 text-theme-primary" />
                                    {t('profile.geo.deriveFromCity', 'Aus Profil-Adresse übernehmen')}
                                </Button>
                            )}
                        </div>

                        <Advanced>
                            <div className="pt-2 border-t border-theme-subtle/60 space-y-2">
                                <label className="flex items-center gap-2 cursor-pointer text-[11px] text-theme-secondary">
                                    <input
                                        type="checkbox"
                                        checked={exactCenter}
                                        onChange={(e) => setExactCenter(e.target.checked)}
                                        className="rounded text-theme-primary focus:ring-theme-primary cursor-pointer"
                                        data-testid="geo-exact-center-checkbox"
                                    />
                                    <span>
                                        {t(
                                            'profile.geo.exactCenterLabel',
                                            'Ohne Zufalls-Versatz (exakt auf Bezugsort zentrieren, z. B. für öffentliche Geschäfte)',
                                        )}
                                    </span>
                                </label>

                                <div className="flex items-center gap-1.5">
                                    <Input
                                        value={manualEntryInput}
                                        onChange={(e) => setManualEntryInput(e.target.value)}
                                        placeholder="51.11:10.93:5"
                                        maxLength={24}
                                        className="w-40 text-xs font-mono"
                                        data-testid="geo-manual-input"
                                    />
                                    <Button
                                        type="button"
                                        size="xs"
                                        variant="outline"
                                        data-testid="geo-manual-add-btn"
                                        disabled={!isValidGeoEntry(manualEntryInput.trim())}
                                        onClick={handleAddManualEntry}
                                    >
                                        <Plus size={12} className="mr-1" />
                                        {t('profile.geo.addManualBtn', 'Direkt hinzufügen')}
                                    </Button>
                                </div>
                            </div>
                        </Advanced>
                    </div>
                )}

                {isSearching && (
                    <p data-testid="profile-geo-locating" className="text-[11px] text-theme-light italic">
                        {t('profile.locatingInProgress', 'Wird ermittelt...')}
                    </p>
                )}

                {localError && (
                    <p
                        data-testid="profile-geo-error"
                        className="text-xs text-rose-700 bg-rose-50 p-2 rounded-lg border border-rose-200"
                    >
                        {localError}
                    </p>
                )}

                {/* Collapsible 1-line privacy & GPS explanation */}
                <div className="pt-0.5">
                    <button
                        type="button"
                        data-testid="geo-privacy-info-toggle"
                        aria-expanded={showPrivacyInfo}
                        onClick={() => setShowPrivacyInfo((v) => !v)}
                        className="inline-flex items-center gap-1.5 text-[11px] font-medium text-theme-light hover:text-theme-secondary transition-colors cursor-pointer"
                    >
                        <ShieldCheck size={13} className="text-emerald-600 shrink-0" />
                        <span>
                            {t('profile.geo.privacyInfoToggle', 'Wie schützt der Zufalls-Versatz meinen Wohnort?')}
                        </span>
                        <ChevronDown
                            size={12}
                            className={`transition-transform duration-150 ${showPrivacyInfo ? 'rotate-180' : ''}`}
                        />
                    </button>
                    {showPrivacyInfo && (
                        <p
                            data-testid="geo-privacy-info-body"
                            className="mt-1.5 p-2 rounded-xl bg-white/80 border border-theme-subtle text-[11px] text-theme-secondary leading-snug"
                        >
                            {t(
                                'profile.geo.privacyInfoBody',
                                'Dein Kreis wird einmalig leicht zufällig versetzt — von außen lässt sich dein genauer Wohnort nicht ableiten. Empfohlen ist „Wohnort (5 km)“; GPS arbeitet 100 % offline.',
                            )}
                        </p>
                    )}
                </div>
            </Disclosure>
        </div>
    );
};
