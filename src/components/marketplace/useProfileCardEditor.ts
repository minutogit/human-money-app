// src/components/marketplace/useProfileCardEditor.ts
import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
    CardFieldVisibility,
    FieldAudience,
    FrontendMyMarketProfile,
    FrontendSaveMyMarketProfileRequest,
    FrontendUserProfile,
    Skill,
} from '../../types';
import {
    CoordinatePrecision,
    geocodeAddress,
    getCurrentLocation,
    normalizeGeoList,
    parseGeoCircle,
    roundCoordinates,
} from '../../utils/geoUtils';
import { compressAvatarToWebpDataUri } from '../../utils/imageCompression';
import { translateError } from '../../utils/errorHelper';

export type CardPresetId = 'private' | 'local' | 'business';

export const CARD_VISIBILITY_PRESETS: Record<CardPresetId, CardFieldVisibility> = {
    private: {
        name: 'everyone',
        city: 'everyone',
        coordinates: 'everyone',
        organization: 'contacts',
        community: 'contacts',
        email: 'contacts',
        phone: 'contacts',
        picture: 'contacts',
        url: 'contacts',
        street: 'nobody',
        gender: 'nobody',
    },
    local: {
        name: 'everyone',
        organization: 'everyone',
        community: 'everyone',
        city: 'everyone',
        picture: 'everyone',
        url: 'everyone',
        coordinates: 'everyone',
        street: 'contacts',
        email: 'contacts',
        phone: 'contacts',
        gender: 'nobody',
    },
    business: {
        name: 'everyone',
        organization: 'everyone',
        community: 'everyone',
        city: 'everyone',
        picture: 'everyone',
        url: 'everyone',
        email: 'everyone',
        phone: 'everyone',
        coordinates: 'everyone',
        street: 'contacts',
        gender: 'nobody',
    },
};

const VISIBILITY_KEYS: (keyof CardFieldVisibility)[] = [
    'name',
    'organization',
    'community',
    'city',
    'street',
    'email',
    'phone',
    'coordinates',
    'gender',
    'url',
    'picture',
];

export function detectCardPreset(vis: CardFieldVisibility): CardPresetId | 'custom' {
    for (const id of ['local', 'private', 'business'] as const) {
        const preset = CARD_VISIBILITY_PRESETS[id];
        if (VISIBILITY_KEYS.every((k) => vis[k] === preset[k])) {
            return id;
        }
    }
    return 'custom';
}

function clampStreetVisibility(vis: CardFieldVisibility): CardFieldVisibility {
    return {
        ...vis,
        street: vis.street === 'everyone' ? 'contacts' : vis.street,
    };
}

function formatGeoCircleCenterCoords(entry: string | undefined): string | undefined {
    const circle = entry ? parseGeoCircle(entry) : null;
    return circle ? `${circle.lat.toFixed(2)}, ${circle.lon.toFixed(2)}` : undefined;
}

function roundProfileCoordinatesIfPublic(
    profile: FrontendUserProfile,
    coordinatesAudience: FieldAudience,
): FrontendUserProfile {
    if (coordinatesAudience !== 'everyone' || !profile.coordinates?.trim()) {
        return profile;
    }
    const rounded = roundCoordinates(profile.coordinates, 2);
    return rounded ? { ...profile, coordinates: rounded } : profile;
}

export function hasPublicCardContent(
    profile: FrontendUserProfile | undefined,
    visibility: CardFieldVisibility | undefined,
    skills: Skill[] | undefined,
    ads: FrontendMyMarketProfile['ads'] | undefined,
    nowSecs: number = Math.floor(Date.now() / 1000),
): boolean {
    if (skills && skills.length > 0) {
        return true;
    }
    if (ads && ads.some((a) => a.published && a.expiresAt > nowSecs)) {
        return true;
    }
    if (!profile) {
        return false;
    }
    const isVis = (aud: FieldAudience | undefined) => aud === undefined || aud !== 'nobody';
    const hasName = Boolean(profile.firstName?.trim() || profile.lastName?.trim()) && isVis(visibility?.name);
    const hasOrg = Boolean(profile.organization?.trim()) && isVis(visibility?.organization);
    const hasCommunity = Boolean(profile.community?.trim()) && isVis(visibility?.community);
    const hasCity = Boolean(profile.address?.city?.trim() || profile.address?.zipCode?.trim() || profile.address?.country?.trim()) && isVis(visibility?.city);
    const hasStreet = Boolean(profile.address?.street?.trim()) && isVis(visibility?.street);
    const hasEmail = Boolean(profile.email?.trim()) && isVis(visibility?.email);
    const hasPhone = Boolean(profile.phone?.trim()) && isVis(visibility?.phone);
    const hasUrl = Boolean(profile.url?.trim()) && isVis(visibility?.url);
    const hasPicture = Boolean(profile.pictureUrl?.trim()) && isVis(visibility?.picture);
    const hasGender = Boolean(profile.gender?.trim()) && isVis(visibility?.gender);
    const hasCoords = Boolean(profile.coordinates?.trim()) && isVis(visibility?.coordinates);

    return (
        hasName ||
        hasOrg ||
        hasCommunity ||
        hasCity ||
        hasStreet ||
        hasEmail ||
        hasPhone ||
        hasUrl ||
        hasPicture ||
        hasGender ||
        hasCoords
    );
}

interface UseProfileCardEditorParams {
    isOpen: boolean;
    myProfile: FrontendMyMarketProfile;
    onSave: (req: FrontendSaveMyMarketProfileRequest) => Promise<void>;
    onClose: () => void;
}

export function useProfileCardEditor({
    isOpen,
    myProfile,
    onSave,
    onClose,
}: UseProfileCardEditorParams) {
    const { t } = useTranslation();

    const [profile, setProfile] = useState<FrontendUserProfile>(myProfile.profile);
    const [visibility, setVisibility] = useState<CardFieldVisibility>(() =>
        clampStreetVisibility(myProfile.visibility),
    );
    const [skills, setSkills] = useState<Skill[]>(myProfile.skills || []);
    const [allowInquiries, setAllowInquiries] = useState<boolean>(myProfile.allowInquiries);
    const [published, setPublished] = useState<boolean>(myProfile.published);
    const [previewPerspective, setPreviewPerspective] = useState<'contact' | 'forwarded'>('contact');
    const [isSaving, setIsSaving] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [coordPrecision, setCoordPrecision] = useState<CoordinatePrecision>(2);
    const [isLocating, setIsLocating] = useState(false);
    const [geoError, setGeoError] = useState<string | null>(null);
    const wasOpenRef = useRef(false);
    const loadedDidRef = useRef<string | null>(null);
    const coordsManuallyEditedRef = useRef(false);
    const coordsAutoSyncedFromGeoRef = useRef(false);
    const isSavingRef = useRef(false);

    // Synchronize initial state only on open transition or DID switch so background syncs do not wipe edits.
    useEffect(() => {
        if (!isOpen) {
            wasOpenRef.current = false;
            return;
        }
        const currentDid = myProfile.profile.id ?? null;
        if (wasOpenRef.current && loadedDidRef.current === currentDid) {
            return;
        }
        wasOpenRef.current = true;
        loadedDidRef.current = currentDid;
        const clampedVis = clampStreetVisibility(myProfile.visibility);
        const initialProfile = roundProfileCoordinatesIfPublic(
            { ...myProfile.profile, geo: normalizeGeoList(myProfile.profile.geo) },
            clampedVis.coordinates,
        );
        const initialCoords = initialProfile.coordinates?.trim() || '';
        const initialGeoCenter = formatGeoCircleCenterCoords(initialProfile.geo?.[0]);
        coordsManuallyEditedRef.current = false;
        coordsAutoSyncedFromGeoRef.current =
            !initialCoords || (Boolean(initialGeoCenter) && initialCoords === initialGeoCenter);
        setProfile(initialProfile);
        setVisibility(clampedVis);
        setSkills(myProfile.skills || []);
        setAllowInquiries(myProfile.allowInquiries);
        setPublished(myProfile.published);
        setPreviewPerspective('contact');
        if (clampedVis.coordinates !== 'contacts') {
            setCoordPrecision(2);
        }
        setGeoError(null);
        setError(null);
    }, [myProfile, isOpen]);

    const applyPreset = (presetId: CardPresetId) => {
        const nextVis = { ...CARD_VISIBILITY_PRESETS[presetId] };
        setVisibility(nextVis);
        if (nextVis.coordinates === 'everyone') {
            setCoordPrecision(2);
            setProfile((prev) => roundProfileCoordinatesIfPublic(prev, 'everyone'));
        }
    };

    const updateVisibility = (key: keyof CardFieldVisibility, val: FieldAudience) => {
        const sanitizedVal: FieldAudience = key === 'street' && val === 'everyone' ? 'contacts' : val;
        setVisibility((prev) => ({ ...prev, [key]: sanitizedVal }));
        if (key === 'coordinates' && sanitizedVal !== 'contacts') {
            setCoordPrecision(2);
            if (sanitizedVal === 'everyone') {
                setProfile((prev) => roundProfileCoordinatesIfPublic(prev, 'everyone'));
            }
        }
    };

    // Cycle visibility: everyone -> contacts -> nobody -> everyone (street only cycles contacts <-> nobody).
    const cycleVisibility = (key: keyof CardFieldVisibility) => {
        const order: FieldAudience[] =
            key === 'street' ? ['contacts', 'nobody'] : ['everyone', 'contacts', 'nobody'];
        const idx = order.indexOf(visibility[key]);
        const nextIdx = idx === -1 ? 0 : (idx + 1) % order.length;
        updateVisibility(key, order[nextIdx]);
    };

    const handlePrecisionChange = (newPrecision: CoordinatePrecision) => {
        const effectivePrecision: CoordinatePrecision =
            visibility.coordinates === 'contacts' ? newPrecision : 2;
        setCoordPrecision(effectivePrecision);
        if (profile.coordinates?.trim()) {
            const rounded = roundCoordinates(profile.coordinates, effectivePrecision);
            if (rounded) {
                setProfile((prev) => ({ ...prev, coordinates: rounded }));
            }
        }
    };

    const resolveCoordinatesWith = async (fetcher: () => Promise<string>) => {
        setIsLocating(true);
        setGeoError(null);
        const targetVisibility: FieldAudience =
            visibility.coordinates === 'contacts' ? 'contacts' : 'everyone';
        const effectivePrecision: CoordinatePrecision =
            targetVisibility === 'contacts' ? coordPrecision : 2;
        try {
            const rawCoords = await fetcher();
            coordsManuallyEditedRef.current = true;
            coordsAutoSyncedFromGeoRef.current = false;
            const rounded = roundCoordinates(rawCoords, effectivePrecision) || rawCoords;
            setProfile((prev) => ({ ...prev, coordinates: rounded }));
            setVisibility((prev) => ({ ...prev, coordinates: targetVisibility }));
            if (targetVisibility !== 'contacts') {
                setCoordPrecision(2);
            }
        } catch (err) {
            setGeoError(translateError(err, t));
        } finally {
            setIsLocating(false);
        }
    };

    const handleGeoChange = (nextGeo: string[]) => {
        const normalized = normalizeGeoList(nextGeo);
        setProfile((prev) => {
            let nextCoords = prev.coordinates;
            if (
                !coordsManuallyEditedRef.current &&
                visibility.coordinates !== 'nobody' &&
                (coordsAutoSyncedFromGeoRef.current || !prev.coordinates?.trim())
            ) {
                nextCoords = normalized.length > 0 ? (formatGeoCircleCenterCoords(normalized[0]) ?? prev.coordinates) : undefined;
                coordsAutoSyncedFromGeoRef.current = true;
            }
            return { ...prev, geo: normalized, coordinates: nextCoords };
        });
    };

    const handleCoordinatesChange = (nextCoords: string) => {
        coordsManuallyEditedRef.current = true;
        coordsAutoSyncedFromGeoRef.current = false;
        setProfile((prev) => ({ ...prev, coordinates: nextCoords }));
    };

    const handleFetchGps = () => {
        return resolveCoordinatesWith(() => getCurrentLocation(6));
    };

    const handleGeocodeAddress = () => {
        const effectivePrecision: CoordinatePrecision =
            visibility.coordinates === 'contacts' ? coordPrecision : 2;
        const addr = profile.address || {};
        if (effectivePrecision <= 2) {
            return resolveCoordinatesWith(() =>
                geocodeAddress(
                    { zipCode: addr.zipCode, city: addr.city, country: addr.country },
                    2,
                    { coarseOnly: true },
                ),
            );
        }
        return resolveCoordinatesWith(() => geocodeAddress(addr, 6, { coarseOnly: false }));
    };

    const handleHideCityAndZip = () => updateVisibility('city', 'nobody');

    const handleAvatarFile = async (file: File) => {
        try {
            const webpDataUri = await compressAvatarToWebpDataUri(file);
            setProfile((prev) => ({ ...prev, pictureUrl: webpDataUri }));
        } catch (err) {
            setError(translateError(err, t));
        }
    };

    const handleAddSkill = () => {
        if (skills.length >= 8) return;
        setSkills([...skills, { title: '', text: '', pricing: '', isRemote: false }]);
    };

    const handleRemoveSkill = (index: number) => {
        setSkills(skills.filter((_, i) => i !== index));
    };

    const handleMoveSkill = (index: number, direction: 'up' | 'down') => {
        const target = direction === 'up' ? index - 1 : index + 1;
        if (target < 0 || target >= skills.length) return;
        const copy = [...skills];
        const [removed] = copy.splice(index, 1);
        copy.splice(target, 0, removed);
        setSkills(copy);
    };

    const handleSkillChange = <K extends keyof Skill>(index: number, field: K, value: Skill[K]) => {
        setSkills(skills.map((s, i) => (i === index ? { ...s, [field]: value } : s)));
    };

    const handleSubmit = async (e?: React.FormEvent) => {
        e?.preventDefault();
        if (isSavingRef.current) return;
        setError(null);

        for (const s of skills) {
            if (!s.title.trim()) {
                setError(t('marketplace.errorSkillTitleRequired', 'Jede Fähigkeit benötigt einen Titel'));
                return;
            }
            if (s.title.trim().length > 60) {
                setError(t('marketplace.errorSkillTitleTooLong', 'Titel einer Fähigkeit darf maximal 60 Zeichen lang sein'));
                return;
            }
            if (s.text && s.text.trim().length > 160) {
                setError(t('marketplace.errorSkillTextTooLong', 'Beschreibung einer Fähigkeit darf maximal 160 Zeichen lang sein'));
                return;
            }
            if (s.pricing && s.pricing.trim().length > 40) {
                setError(t('marketplace.errorPricingTooLong', 'Maximal {{max}} Zeichen erlaubt', { max: 40 }));
                return;
            }
        }

        isSavingRef.current = true;
        setIsSaving(true);
        try {
            let finalProfile: FrontendUserProfile = { ...profile };
            const finalVisibility = clampStreetVisibility(visibility);
            const finalGeo = normalizeGeoList(finalProfile.geo);

            // Sync auto-managed marketplace coordinates only from the already-jittered geo circle center
            // (never unjittered, never silent network Nominatim call on save, cleared when geo is removed).
            if (
                !coordsManuallyEditedRef.current &&
                finalVisibility.coordinates !== 'nobody' &&
                (coordsAutoSyncedFromGeoRef.current || !finalProfile.coordinates?.trim())
            ) {
                finalProfile = {
                    ...finalProfile,
                    coordinates: finalGeo.length > 0 ? formatGeoCircleCenterCoords(finalGeo[0]) : undefined,
                };
            }

            if (published && !hasPublicCardContent(finalProfile, finalVisibility, skills, myProfile.ads)) {
                setError(
                    t(
                        'error.market.emptyCard',
                        'Bitte trage zuerst mindestens ein sichtbares Profilfeld, eine Fähigkeit oder ein aktives Inserat ein, bevor du die Visitenkarte veröffentlichst.',
                    ),
                );
                return;
            }

            finalProfile = roundProfileCoordinatesIfPublic(finalProfile, finalVisibility.coordinates);
            finalProfile = {
                ...finalProfile,
                geo: finalGeo,
            };

            await onSave({
                profile: finalProfile,
                visibility: finalVisibility,
                skills: skills.map((s) => ({
                    title: s.title.trim(),
                    text: s.text?.trim() || undefined,
                    pricing: s.pricing?.trim() || undefined,
                    isRemote: s.isRemote ?? false,
                })),
                maxHops: myProfile.maxHops,
                validityYears: myProfile.validityYears ?? 2,
                allowInquiries,
                published,
            });
            onClose();
        } catch (err) {
            setError(translateError(err, t));
        } finally {
            isSavingRef.current = false;
            setIsSaving(false);
        }
    };

    return {
        profile,
        setProfile,
        visibility,
        skills,
        allowInquiries,
        setAllowInquiries,
        published,
        setPublished,
        previewPerspective,
        setPreviewPerspective,
        isSaving,
        error,
        coordPrecision,
        isLocating,
        geoError,
        applyPreset,
        cycleVisibility,
        handlePrecisionChange,
        handleGeoChange,
        handleCoordinatesChange,
        handleFetchGps,
        handleGeocodeAddress,
        handleHideCityAndZip,
        handleAvatarFile,
        handleAddSkill,
        handleRemoveSkill,
        handleMoveSkill,
        handleSkillChange,
        handleSubmit,
    };
}
