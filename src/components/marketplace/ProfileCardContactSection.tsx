// src/components/marketplace/ProfileCardContactSection.tsx
import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Globe, Mail, MapPin, Plus, Search, X } from 'lucide-react';
import { CardFieldVisibility, FrontendUserProfile } from '../../types';
import { Advanced } from '../ui/Advanced';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { CoordinatePrecision, isValidGeohash, MAX_GEO_ENTRIES } from '../../utils/geoUtils';
import { GeoLifeMode } from './useProfileCardEditor';
import { VisibilityCycleButton } from './ProfileCardVisibilitySection';

export interface ProfileCardContactSectionProps {
    profile: FrontendUserProfile;
    visibility: CardFieldVisibility;
    coordPrecision: CoordinatePrecision;
    geoMode?: GeoLifeMode;
    wideGeoPrecision?: 2 | 3;
    isLocating: boolean;
    geoError: string | null;
    allowInquiries: boolean;
    onProfileChange: React.Dispatch<React.SetStateAction<FrontendUserProfile>>;
    onCycleVisibility: (key: keyof CardFieldVisibility) => void;
    onPrecisionChange: (precision: CoordinatePrecision) => void;
    onGeoModeChange?: (mode: GeoLifeMode) => void;
    onWideGeoPrecisionChange?: (precision: 2 | 3) => void;
    onAddGeoFromCityOrInput?: (rawHash?: string) => void;
    onRemoveGeo?: (hash: string) => void;
    onCoordinatesChange?: (coordinates: string) => void;
    onFetchGps: () => void;
    onGeocodeAddress: () => void;
    onHideCityAndZip?: () => void;
    onAllowInquiriesChange: (allow: boolean) => void;
}

/**
 * Address, 4-life-situation Geo region setup, Expert-mode GPS coordinate precision/lookup, and contact channel section.
 */
export const ProfileCardContactSection: React.FC<ProfileCardContactSectionProps> = ({
    profile,
    visibility,
    coordPrecision,
    geoMode = 'none',
    wideGeoPrecision = 2,
    isLocating,
    geoError,
    allowInquiries,
    onProfileChange,
    onCycleVisibility,
    onPrecisionChange,
    onGeoModeChange,
    onWideGeoPrecisionChange,
    onAddGeoFromCityOrInput,
    onRemoveGeo,
    onCoordinatesChange,
    onFetchGps,
    onGeocodeAddress,
    onHideCityAndZip,
    onAllowInquiriesChange,
}) => {
    const { t } = useTranslation();
    const [manualGeoInput, setManualGeoInput] = useState('');

    return (
        <>
            <div className="space-y-4 pt-4 border-t border-theme-subtle/60">
                <div className="flex items-center justify-between border-b border-theme-subtle pb-2">
                    <h3 className="text-xs font-black uppercase tracking-wider text-theme-secondary flex items-center gap-2">
                        <MapPin size={14} className="text-theme-primary" />
                        <span>{t('marketplace.sectionAddress', 'Adresse')}</span>
                    </h3>
                </div>

                <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                        <label className="text-[11px] font-bold text-theme-secondary">
                            {t('profile.city', 'Ort & PLZ')}
                        </label>
                        <VisibilityCycleButton field="city" visibility={visibility} onCycle={onCycleVisibility} />
                    </div>
                    <div className="grid grid-cols-3 gap-2">
                        <Input
                            placeholder={t('profile.zipCode', 'PLZ')}
                            value={profile.address?.zipCode || ''}
                            maxLength={20}
                            onChange={(e) =>
                                onProfileChange({
                                    ...profile,
                                    address: { ...profile.address, zipCode: e.target.value },
                                })
                            }
                        />
                        <div className="col-span-2">
                            <Input
                                placeholder={t('profile.city', 'Ort')}
                                value={profile.address?.city || ''}
                                maxLength={80}
                                onChange={(e) =>
                                    onProfileChange({
                                        ...profile,
                                        address: { ...profile.address, city: e.target.value },
                                    })
                                }
                            />
                        </div>
                    </div>
                </div>

                <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                        <label className="text-[11px] font-bold text-theme-secondary">
                            {t('profile.street', 'Straße & Hausnummer')}
                        </label>
                        <VisibilityCycleButton field="street" visibility={visibility} onCycle={onCycleVisibility} />
                    </div>
                    <div className="grid grid-cols-3 gap-2">
                        <div className="col-span-2">
                            <Input
                                placeholder={t('profile.street', 'Straße')}
                                value={profile.address?.street || ''}
                                maxLength={100}
                                onChange={(e) =>
                                    onProfileChange({
                                        ...profile,
                                        address: { ...profile.address, street: e.target.value },
                                    })
                                }
                            />
                        </div>
                        <Input
                            placeholder={t('profile.houseNumber', 'Nr.')}
                            value={profile.address?.houseNumber || ''}
                            maxLength={20}
                            onChange={(e) =>
                                onProfileChange({
                                    ...profile,
                                    address: { ...profile.address, houseNumber: e.target.value },
                                })
                            }
                        />
                    </div>
                </div>

                {/* 4-life-situation ManualGeo payment routing region setup */}
                <div className="p-3 rounded-2xl bg-bg-app/50 border border-theme-subtle space-y-2.5" data-testid="profile-geo-section">
                    <div className="flex items-center justify-between gap-2">
                        <span className="text-[11px] font-bold text-theme-secondary flex items-center gap-1.5">
                            <Globe size={13} className="text-theme-primary" />
                            {t('profile.geo.title', 'Einlöse-Regionen für Zahlungen')}
                        </span>
                        <span className="text-[10px] text-theme-light">
                            {profile.geo && profile.geo.length > 0 ? (
                                <>
                                    {t('profile.geo.selectedCount', '{{count}} Region(en)', {
                                        count: profile.geo.length,
                                    })}
                                    <Advanced>
                                        <span className="font-mono"> ({profile.geo.join(', ')})</span>
                                    </Advanced>
                                </>
                            ) : (
                                t('profile.geo.noneSelectedShort', 'Keine Region')
                            )}
                        </span>
                    </div>
                    <p className="text-[11px] text-theme-light leading-snug">
                        {t(
                            'profile.geo.hint',
                            'Hilft Zahlenden beim Auswählen passender Gutscheine aus deiner Region (grobe Rasterzellen, kein genauer Standort).',
                        )}
                    </p>
                    <div className="grid grid-cols-2 sm:grid-cols-4 gap-1.5">
                        {([
                            ['single', t('profile.geo.modeSingle', 'Mein Wohnort')],
                            ['commuter', t('profile.geo.modeCommuter', 'Pendler / Mobil')],
                            ['wide', t('profile.geo.modeWide', 'Überregional')],
                            ['none', t('profile.geo.modeNone', 'Kein Ort / Digital')],
                        ] as const).map(([mode, label]) => (
                            <button
                                key={mode}
                                type="button"
                                data-testid={`geo-mode-${mode}`}
                                onClick={() => onGeoModeChange?.(mode)}
                                className={`px-2.5 py-1.5 rounded-xl text-[11px] font-semibold border transition-colors cursor-pointer ${
                                    geoMode === mode
                                        ? 'bg-theme-primary text-white border-theme-primary'
                                        : 'bg-white text-theme-secondary border-theme-subtle hover:border-theme-primary/40'
                                }`}
                            >
                                {label}
                            </button>
                        ))}
                    </div>

                    {geoMode !== 'none' && (
                        <div className="space-y-2 pt-1">
                            {geoMode === 'wide' && onWideGeoPrecisionChange && (
                                <div className="inline-flex items-center gap-1.5" data-testid="geo-wide-precision-toggle">
                                    {([
                                        [2, t('profile.geo.wideLen2', 'Großraum (~600 km)')],
                                        [3, t('profile.geo.wideLen3', 'Region (~80 km)')],
                                    ] as const).map(([prec, precLabel]) => (
                                        <button
                                            key={prec}
                                            type="button"
                                            data-testid={`geo-wide-len-${prec}`}
                                            onClick={() => onWideGeoPrecisionChange(prec)}
                                            className={`px-2 py-1 rounded-lg text-[10px] font-semibold border transition-colors cursor-pointer ${
                                                wideGeoPrecision === prec
                                                    ? 'bg-theme-primary/15 text-theme-primary border-theme-primary/40'
                                                    : 'bg-white text-theme-light border-theme-subtle'
                                            }`}
                                        >
                                            {precLabel}
                                        </button>
                                    ))}
                                </div>
                            )}

                            {profile.geo && profile.geo.length > 0 && (
                                <div className="flex flex-wrap gap-1.5" data-testid="profile-geo-chips">
                                    {profile.geo.map((hash, idx) => (
                                        <span
                                            key={hash}
                                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-theme-primary/10 text-theme-primary text-[11px] font-bold"
                                        >
                                            <span>
                                                {t('profile.geo.regionChipLabel', 'Region {{index}}', {
                                                    index: idx + 1,
                                                })}
                                            </span>
                                            <Advanced>
                                                <span className="font-mono opacity-80">({hash})</span>
                                            </Advanced>
                                            {onRemoveGeo && (
                                                <button
                                                    type="button"
                                                    onClick={() => onRemoveGeo(hash)}
                                                    aria-label={t('profile.geo.removeRegion', 'Region entfernen')}
                                                    className="hover:text-rose-600 cursor-pointer"
                                                >
                                                    <X size={11} />
                                                </button>
                                            )}
                                        </span>
                                    ))}
                                </div>
                            )}

                            <div className="flex flex-wrap items-center gap-2">
                                {onAddGeoFromCityOrInput && (
                                    <Button
                                        type="button"
                                        size="xs"
                                        variant="outline"
                                        disabled={
                                            isLocating ||
                                            (!profile.address?.city?.trim() && !profile.address?.zipCode?.trim()) ||
                                            (geoMode === 'commuter' && (profile.geo?.length ?? 0) >= MAX_GEO_ENTRIES)
                                        }
                                        onClick={() => onAddGeoFromCityOrInput()}
                                        data-testid="geo-derive-city-btn"
                                    >
                                        <Search size={12} className="text-theme-primary mr-1" />
                                        {t('profile.geo.deriveFromCity', 'Region aus Ort übernehmen')}
                                    </Button>
                                )}

                                <Advanced>
                                    <div className="flex items-center gap-1.5">
                                        <Input
                                            value={manualGeoInput}
                                            onChange={(e) => setManualGeoInput(e.target.value)}
                                            placeholder="u33d"
                                            maxLength={5}
                                            className="w-24 text-xs font-mono"
                                            data-testid="profile-geo-input"
                                        />
                                        <Button
                                            type="button"
                                            size="xs"
                                            variant="outline"
                                            data-testid="add-geo-chip-btn"
                                            disabled={
                                                !isValidGeohash(manualGeoInput) ||
                                                (geoMode === 'commuter' && (profile.geo?.length ?? 0) >= MAX_GEO_ENTRIES)
                                            }
                                            onClick={() => {
                                                const normalized = manualGeoInput.trim().toLowerCase();
                                                if (!isValidGeohash(normalized)) return;
                                                if (geoMode === 'commuter') {
                                                    onAddGeoFromCityOrInput?.(normalized);
                                                } else {
                                                    onProfileChange({ ...profile, geo: [normalized] });
                                                }
                                                setManualGeoInput('');
                                            }}
                                        >
                                            <Plus size={12} />
                                        </Button>
                                    </div>
                                </Advanced>
                            </div>

                            {isLocating && (
                                <p
                                    data-testid="profile-geo-locating"
                                    className="text-[11px] text-theme-light italic"
                                >
                                    {t('profile.locatingInProgress', 'Wird ermittelt...')}
                                </p>
                            )}

                            {geoError && (
                                <p
                                    data-testid="profile-geo-error"
                                    className="text-xs text-rose-600 bg-rose-50 p-2 rounded-lg border border-rose-200"
                                >
                                    {geoError}
                                </p>
                            )}
                        </div>
                    )}
                </div>

                {geoMode === 'none' && isLocating && (
                    <p
                        data-testid="profile-geo-locating"
                        className="text-[11px] text-theme-light italic"
                    >
                        {t('profile.locatingInProgress', 'Wird ermittelt...')}
                    </p>
                )}

                {geoMode === 'none' && geoError && (
                    <p
                        data-testid="profile-geo-error"
                        className="text-xs text-rose-600 bg-rose-50 p-2 rounded-lg border border-rose-200"
                    >
                        {geoError}
                    </p>
                )}

                <Advanced>
                    <div className="space-y-2">
                        <div className="flex items-center justify-between">
                            <label className="text-[11px] font-bold text-theme-secondary">
                                {t('profile.coordinates', 'GPS-Koordinaten')}
                            </label>
                            <VisibilityCycleButton field="coordinates" visibility={visibility} onCycle={onCycleVisibility} />
                        </div>

                        <div className="flex flex-col sm:flex-row gap-2">
                            <div className="flex-1">
                                <Input
                                    placeholder="z. B. 48.14, 11.58"
                                    value={profile.coordinates || ''}
                                    maxLength={60}
                                    onChange={(e) =>
                                        onCoordinatesChange
                                            ? onCoordinatesChange(e.target.value)
                                            : onProfileChange({
                                                  ...profile,
                                                  coordinates: e.target.value,
                                              })
                                    }
                                    data-testid="profile-coordinates-input"
                                />
                            </div>
                            <select
                                value={coordPrecision}
                                onChange={(e) => onPrecisionChange(Number(e.target.value) as CoordinatePrecision)}
                                className="px-2.5 py-1.5 rounded-xl text-xs font-medium bg-white border border-theme-subtle text-theme-secondary shrink-0 focus:outline-none focus:ring-2 focus:ring-theme-primary/30 cursor-pointer"
                                data-testid="coord-precision-select"
                                title={t('profile.coordPrecisionTooltip', 'Genauigkeit der Koordinaten')}
                            >
                                <option value={2}>{t('profile.coordPrecision2', 'Ungefähr (~1 km, empfohlen)')}</option>
                                <option value={3} disabled={visibility.coordinates !== 'contacts'}>
                                    {t('profile.coordPrecision3', 'Mittel – Nachbarschaft (~100 m)')}
                                </option>
                                <option value={4} disabled={visibility.coordinates !== 'contacts'}>
                                    {t('profile.coordPrecision4', 'Exakt – Adresse (~10 m)')}
                                </option>
                            </select>
                        </div>

                        <div className="flex flex-wrap items-center gap-2">
                            <Button
                                type="button"
                                size="xs"
                                variant="outline"
                                disabled={isLocating}
                                onClick={onFetchGps}
                                data-testid="fetch-gps-btn"
                                className="flex items-center gap-1.5"
                            >
                                <MapPin size={12} className="text-theme-primary" />
                                <span>{t('profile.gpsButton', 'GPS')}</span>
                            </Button>

                            <Button
                                type="button"
                                size="xs"
                                variant="outline"
                                disabled={isLocating || (!profile.address?.city?.trim() && !profile.address?.zipCode?.trim())}
                                onClick={onGeocodeAddress}
                                data-testid="geocode-address-btn"
                                className="flex items-center gap-1.5"
                            >
                                <Search size={12} className="text-theme-primary" />
                                <span>{t('profile.autoAddressButton', 'Aus Ort ermitteln')}</span>
                            </Button>
                        </div>

                        {coordPrecision === 2 ? (
                            <div className="space-y-1.5">
                                <p
                                    className="text-[11px] text-theme-light leading-relaxed"
                                    data-testid="coord-coarse-osm-note"
                                >
                                    {t(
                                        'marketplace.coordCoarseOsmNote',
                                        'Bei „Aus Ort ermitteln“ im ~1-km-Modus werden nur PLZ, Ort und Land bei OpenStreetMap abgefragt (ohne Straße/Hausnummer).',
                                    )}
                                </p>
                                <div
                                    className="p-2.5 rounded-xl bg-sky-500/10 border border-sky-500/20 text-sky-950 text-xs leading-relaxed flex flex-col gap-2"
                                    data-testid="coord-coarse-hint"
                                >
                                    <span>
                                        {t(
                                            'marketplace.coordCoarseInaccuracyHint',
                                            'ℹ️ Hinweis (~1 km): Aus Ort/PLZ ermittelte oder gerundete Koordinaten können ungenau sein. Wenn Koordinaten eingetragen sind, kannst du PLZ und Ort ausblenden.',
                                        )}
                                    </span>
                                    {profile.coordinates?.trim() && visibility.city !== 'nobody' && onHideCityAndZip && (
                                        <div>
                                            <Button
                                                type="button"
                                                size="xs"
                                                variant="outline"
                                                onClick={onHideCityAndZip}
                                                data-testid="hide-city-zip-btn"
                                            >
                                                {t('marketplace.hideCityAndZipBtn', 'PLZ & Ort ausblenden')}
                                            </Button>
                                        </div>
                                    )}
                                </div>
                            </div>
                        ) : (
                            <div
                                className="p-2.5 rounded-xl bg-amber-500/10 border border-amber-500/25 text-amber-950 text-xs leading-relaxed"
                                data-testid="coord-osm-precise-notice"
                            >
                                {t(
                                    'marketplace.coordOsmPreciseNotice',
                                    'ℹ️ Hinweis (OpenStreetMap): Wenn du bei diesem kleineren Radius „Aus Ort ermitteln“ wählst, werden auch Straße und Hausnummer zur genauen Koordinatensuche an OpenStreetMap (Nominatim) übertragen.',
                                )}
                            </div>
                        )}

                        {(!profile.coordinates?.trim() || visibility.coordinates === 'nobody') && (
                            <div
                                className="p-2.5 rounded-xl bg-amber-500/10 border border-amber-500/20 text-amber-950 text-xs leading-relaxed"
                                data-testid="coordinates-recommended-hint"
                            >
                                {t(
                                    'marketplace.coordinatesRecommendedHint',
                                    '💡 Empfohlen für lokale Angebote: Trage deinen ungefähren Standort (~1 km Schutz) ein, damit Nachbarn deine Angebote im Umkreis finden können.',
                                )}
                            </div>
                        )}
                    </div>
                </Advanced>
            </div>

            <div className="space-y-4 pt-4 border-t border-theme-subtle/60">
                <div className="flex items-center justify-between border-b border-theme-subtle pb-2">
                    <h3 className="text-xs font-black uppercase tracking-wider text-theme-secondary flex items-center gap-2">
                        <Mail size={14} className="text-theme-primary" />
                        <span>{t('marketplace.sectionContact', 'Kontakt')}</span>
                    </h3>
                </div>

                <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                        <label className="text-[11px] font-bold text-theme-secondary">
                            {t('profile.email', 'E-Mail')}
                        </label>
                        <VisibilityCycleButton field="email" visibility={visibility} onCycle={onCycleVisibility} />
                    </div>
                    <Input
                        type="email"
                        placeholder="name@beispiel.de"
                        value={profile.email || ''}
                        maxLength={100}
                        onChange={(e) => onProfileChange({ ...profile, email: e.target.value })}
                    />
                </div>

                <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                        <label className="text-[11px] font-bold text-theme-secondary">
                            {t('profile.phone', 'Telefon')}
                        </label>
                        <VisibilityCycleButton field="phone" visibility={visibility} onCycle={onCycleVisibility} />
                    </div>
                    <Input
                        type="tel"
                        placeholder="+49 ..."
                        value={profile.phone || ''}
                        maxLength={40}
                        onChange={(e) => onProfileChange({ ...profile, phone: e.target.value })}
                    />
                </div>

                <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                        <label className="text-[11px] font-bold text-theme-secondary">
                            {t('profile.url', 'Webseite')}
                        </label>
                        <VisibilityCycleButton field="url" visibility={visibility} onCycle={onCycleVisibility} />
                    </div>
                    <Input
                        placeholder="https://..."
                        value={profile.url || ''}
                        maxLength={200}
                        onChange={(e) => onProfileChange({ ...profile, url: e.target.value })}
                    />
                </div>

                <label className="flex items-start gap-3 p-3 rounded-xl bg-bg-app/50 border border-theme-subtle cursor-pointer hover:bg-bg-app transition-colors">
                    <input
                        type="checkbox"
                        checked={allowInquiries}
                        onChange={(e) => onAllowInquiriesChange(e.target.checked)}
                        className="mt-0.5 rounded text-theme-primary focus:ring-theme-primary cursor-pointer"
                        data-testid="profile-allow-inquiries-checkbox"
                    />
                    <div className="min-w-0">
                        <span className="text-xs font-bold text-theme-secondary block">
                            {t('marketplace.allowInquiriesLabel', 'Anfragen erlauben')}
                        </span>
                        <span className="text-[11px] text-theme-light block mt-0.5 leading-snug">
                            {t(
                                'marketplace.profileAllowInquiriesDesc',
                                'Andere können dir über ihren Sync-Dienst eine Nachricht oder Reservierungsanfrage senden (gilt für alle deine Inserate).',
                            )}
                        </span>
                    </div>
                </label>
            </div>
        </>
    );
};
