// src/utils/profileDisclosure.ts
//
// Pure helpers for transparent ("What You See Is What You Sign") profile disclosure
// in voucher creation and detached co-signing (guarantor/witness/etc.).

import type { TFunction } from 'i18next';
import type {
    Address,
    CardFieldVisibility,
    CreatorData,
    FrontendMyMarketProfile,
    PublicProfile,
} from '../types';
import { normalizeGeoList } from './geoUtils';
import { formatGeoChipLabel } from './offlineGeoMap';

export interface DisclosedFieldItem {
    key: string;
    label: string;
    value: string;
}

export function createEmptyIdentity(): CreatorData {
    return {
        firstName: '',
        lastName: '',
        address: { street: '', houseNumber: '', zipCode: '', city: '', country: '' },
        organization: '',
        community: '',
        email: '',
        phone: '',
        url: '',
        serviceOffer: '',
        needs: '',
        pictureUrl: '',
        gender: '0',
        geo: [],
    };
}

function deriveServiceOfferFallback(
    profile: PublicProfile | null | undefined,
    marketProfile: FrontendMyMarketProfile | null | undefined,
): string {
    const direct = profile?.serviceOffer?.trim();
    if (direct) return direct;
    const skills = marketProfile?.skills ?? [];
    if (skills.length === 0) return '';
    return skills
        .map((s) => s.title.trim())
        .filter(Boolean)
        .join(', ');
}

function isFieldAllowedByCard(
    visibility: CardFieldVisibility | undefined,
    field: keyof CardFieldVisibility,
): boolean {
    if (!visibility) return true;
    return visibility[field] !== 'nobody';
}

/**
 * Auto-fills creator voucher fields from the user's profile while skipping fields
 * explicitly marked as 'nobody' (private on this device) in the Contact Card.
 */
export function prefillCreatorFromProfile(
    profile: PublicProfile | null | undefined,
    marketProfile?: FrontendMyMarketProfile | null,
): CreatorData {
    const base = createEmptyIdentity();
    if (!profile) return base;

    const vis = marketProfile?.visibility;
    const allowName = isFieldAllowedByCard(vis, 'name');
    const allowOrg = isFieldAllowedByCard(vis, 'organization');
    const allowCommunity = isFieldAllowedByCard(vis, 'community');
    const allowCity = isFieldAllowedByCard(vis, 'city');
    const allowStreet = isFieldAllowedByCard(vis, 'street');
    const allowEmail = isFieldAllowedByCard(vis, 'email');
    const allowPhone = isFieldAllowedByCard(vis, 'phone');
    const allowUrl = isFieldAllowedByCard(vis, 'url');
    const allowPicture = isFieldAllowedByCard(vis, 'picture');
    const allowGender = isFieldAllowedByCard(vis, 'gender');
    const allowCoords = isFieldAllowedByCard(vis, 'coordinates');

    return {
        firstName: allowName ? profile.firstName?.trim() || '' : '',
        lastName: allowName ? profile.lastName?.trim() || '' : '',
        organization: allowOrg ? profile.organization?.trim() || '' : '',
        community: allowCommunity ? profile.community?.trim() || '' : '',
        gender: allowGender && (profile.gender === '1' || profile.gender === '2') ? profile.gender : '0',
        email: allowEmail ? profile.email?.trim() || '' : '',
        phone: allowPhone ? profile.phone?.trim() || '' : '',
        url: allowUrl ? profile.url?.trim() || '' : '',
        pictureUrl: allowPicture ? profile.pictureUrl?.trim() || '' : '',
        serviceOffer: deriveServiceOfferFallback(profile, marketProfile),
        needs: profile.needs?.trim() || '',
        geo: allowCoords && profile.geo && profile.geo.length > 0 ? normalizeGeoList(profile.geo) : [],
        address: {
            street: allowStreet ? profile.address?.street?.trim() || '' : '',
            houseNumber: allowStreet ? profile.address?.houseNumber?.trim() || '' : '',
            zipCode: allowCity ? profile.address?.zipCode?.trim() || '' : '',
            city: allowCity ? profile.address?.city?.trim() || '' : '',
            country: allowCity ? profile.address?.country?.trim() || '' : '',
        },
    };
}

/**
 * Compact auto-fill for co-signers (guarantor, witness, approver, etc.):
 * pre-fills Name, ZIP, City, optional Organization (skipping 'nobody' fields)
 * and Gender only when required by the standard. Private street/phone/email
 * are never auto-dumped onto foreign vouchers.
 */
export function prefillSignerFromProfile(
    profile: PublicProfile | null | undefined,
    marketProfile?: FrontendMyMarketProfile | null,
    requiresGender = false,
): CreatorData {
    const base = createEmptyIdentity();
    if (!profile) return base;

    const vis = marketProfile?.visibility;
    const allowName = isFieldAllowedByCard(vis, 'name');
    const allowOrg = isFieldAllowedByCard(vis, 'organization');
    const allowCity = isFieldAllowedByCard(vis, 'city');

    return {
        ...base,
        firstName: allowName ? profile.firstName?.trim() || '' : '',
        lastName: allowName ? profile.lastName?.trim() || '' : '',
        organization: allowOrg ? profile.organization?.trim() || '' : '',
        gender:
            requiresGender && (profile.gender === '1' || profile.gender === '2')
                ? profile.gender
                : '0',
        address: {
            street: '',
            houseNumber: '',
            zipCode: allowCity ? profile.address?.zipCode?.trim() || '' : '',
            city: allowCity ? profile.address?.city?.trim() || '' : '',
            country: '',
        },
    };
}

/**
 * Explicit user-triggered action ("Aus Profil ausfüllen"): copies all populated
 * fields from the local profile (plus market skills fallback for serviceOffer).
 */
export function fillAllFromProfile(
    profile: PublicProfile | null | undefined,
    marketProfile?: FrontendMyMarketProfile | null,
): CreatorData {
    const base = createEmptyIdentity();
    if (!profile) return base;

    return {
        firstName: profile.firstName?.trim() || '',
        lastName: profile.lastName?.trim() || '',
        organization: profile.organization?.trim() || '',
        community: profile.community?.trim() || '',
        gender: profile.gender === '1' || profile.gender === '2' ? profile.gender : '0',
        email: profile.email?.trim() || '',
        phone: profile.phone?.trim() || '',
        url: profile.url?.trim() || '',
        pictureUrl: profile.pictureUrl?.trim() || '',
        serviceOffer: deriveServiceOfferFallback(profile, marketProfile),
        needs: profile.needs?.trim() || '',
        geo: profile.geo && profile.geo.length > 0 ? normalizeGeoList(profile.geo) : [],
        address: {
            street: profile.address?.street?.trim() || '',
            houseNumber: profile.address?.houseNumber?.trim() || '',
            zipCode: profile.address?.zipCode?.trim() || '',
            city: profile.address?.city?.trim() || '',
            country: profile.address?.country?.trim() || '',
        },
    };
}

/**
 * Clears all optional fields on a creator identity while keeping required name
 * (and required gender when enforced by the standard).
 */
export function clearOptionalCreatorFields(
    current: CreatorData,
    keepGender = false,
): CreatorData {
    return {
        ...createEmptyIdentity(),
        firstName: current.firstName,
        lastName: current.lastName,
        gender: keepGender ? current.gender : '0',
    };
}

/**
 * Explicit user-triggered action in SignRequestView ("Aus Profil ausfüllen"):
 * copies only fields that are directly editable in the signer disclosure editor,
 * avoiding hidden non-editable creator/marketplace fields (serviceOffer, needs, pictureUrl, geo).
 */
export function fillSignerFromProfile(
    profile: PublicProfile | null | undefined,
    requiresGender = false,
): CreatorData {
    const base = createEmptyIdentity();
    if (!profile) return base;

    return {
        ...base,
        firstName: profile.firstName?.trim() || '',
        lastName: profile.lastName?.trim() || '',
        organization: profile.organization?.trim() || '',
        community: profile.community?.trim() || '',
        gender:
            requiresGender && (profile.gender === '1' || profile.gender === '2')
                ? profile.gender
                : '0',
        email: profile.email?.trim() || '',
        phone: profile.phone?.trim() || '',
        url: profile.url?.trim() || '',
        address: {
            street: profile.address?.street?.trim() || '',
            houseNumber: profile.address?.houseNumber?.trim() || '',
            zipCode: profile.address?.zipCode?.trim() || '',
            city: profile.address?.city?.trim() || '',
            country: profile.address?.country?.trim() || '',
            fullAddress: profile.address?.fullAddress?.trim() || '',
        },
    };
}

/**
 * Returns true when at least one signer field other than preserved required gender
 * is populated (so the "Clear fields" button is only shown when it will have an effect).
 */
export function hasClearableSignerFields(data: CreatorData): boolean {
    return sanitizeEmbeddedProfile(data, { includeGender: false }) !== null;
}

/**
 * Clears all signer fields (allowing an anonymous signature), keeping gender
 * only when the standard's rules require it.
 */
export function clearSignerFields(current: CreatorData, keepGender = false): CreatorData {
    return {
        ...createEmptyIdentity(),
        gender: keepGender ? current.gender : '0',
    };
}

/**
 * Trims all address components, builds a clean `fullAddress` without empty comma
 * artifacts (falling back to trimmed `fullAddress` when structured components are
 * empty, mirroring Core's `Address::normalized_non_empty`), and returns `undefined`
 * when every component is empty.
 */
export function buildCleanAddress(address?: Address | null): Address | undefined {
    if (!address) return undefined;
    const street = address.street?.trim() || '';
    const houseNumber = address.houseNumber?.trim() || '';
    const zipCode = address.zipCode?.trim() || '';
    const city = address.city?.trim() || '';
    const country = address.country?.trim() || '';
    const rawFull = address.fullAddress?.trim() || '';

    if (!street && !houseNumber && !zipCode && !city && !country && !rawFull) {
        return undefined;
    }

    const streetLine = [street, houseNumber].filter(Boolean).join(' ');
    const cityLine = [zipCode, city].filter(Boolean).join(' ');
    const computedFull = [streetLine, cityLine, country].filter(Boolean).join(', ');
    const fullAddress = computedFull || rawFull;

    return {
        street,
        houseNumber,
        zipCode,
        city,
        country,
        fullAddress,
    };
}

/**
 * Sanitizes a `CreatorData` object for embedding in a voucher or detached signature.
 * Strips empty strings, omits empty addresses, excludes unused gender values, and
 * returns `null` when no meaningful field remains.
 */
export function sanitizeEmbeddedProfile(
    data: CreatorData,
    options: { includeGender: boolean },
): Partial<PublicProfile> | null {
    const trimOrUndef = (v?: string): string | undefined => {
        const t = v?.trim();
        return t ? t : undefined;
    };

    const firstName = trimOrUndef(data.firstName);
    const lastName = trimOrUndef(data.lastName);
    const organization = trimOrUndef(data.organization);
    const community = trimOrUndef(data.community);
    const address = buildCleanAddress(data.address);
    const gender =
        options.includeGender && (data.gender === '1' || data.gender === '2')
            ? data.gender
            : undefined;
    const email = trimOrUndef(data.email);
    const phone = trimOrUndef(data.phone);
    const url = trimOrUndef(data.url);
    const serviceOffer = trimOrUndef(data.serviceOffer);
    const needs = trimOrUndef(data.needs);
    const pictureUrl = trimOrUndef(data.pictureUrl);
    const geo = normalizeGeoList(data.geo);

    const hasContent = Boolean(
        firstName ||
            lastName ||
            organization ||
            community ||
            address ||
            gender ||
            email ||
            phone ||
            url ||
            serviceOffer ||
            needs ||
            pictureUrl ||
            geo.length > 0,
    );

    if (!hasContent) return null;

    const result: Partial<PublicProfile> = {};
    if (firstName) result.firstName = firstName;
    if (lastName) result.lastName = lastName;
    if (organization) result.organization = organization;
    if (community) result.community = community;
    if (address) result.address = address;
    if (gender) result.gender = gender;
    if (email) result.email = email;
    if (phone) result.phone = phone;
    if (url) result.url = url;
    if (serviceOffer) result.serviceOffer = serviceOffer;
    if (needs) result.needs = needs;
    if (pictureUrl) result.pictureUrl = pictureUrl;
    if (geo.length > 0) result.geo = geo;
    return result;
}

/**
 * Lists human-readable labels for populated fields inside the collapsible
 * "Weitere Angaben" (company, street/country, contact channels) section so Simple
 * Mode never hides embedded fields from the user.
 */
export function listExtendedFieldLabels(data: CreatorData, t: TFunction): string[] {
    const labels: string[] = [];
    if (data.organization?.trim()) labels.push(t('profile.organizationCompany', 'Organisation / Firma'));
    if (data.community?.trim()) labels.push(t('profile.community', 'Gemeinschaft / Gruppe'));
    if (data.address?.street?.trim() || data.address?.houseNumber?.trim()) {
        labels.push(t('profile.street', 'Straße'));
    }
    if (data.address?.country?.trim()) labels.push(t('profile.country', 'Land'));
    if (data.email?.trim()) labels.push(t('profile.publicEmail', 'E-Mail'));
    if (data.phone?.trim()) labels.push(t('profile.publicPhone', 'Telefon'));
    if (data.url?.trim()) labels.push(t('profile.website', 'Website'));
    if (data.needs?.trim()) labels.push(t('voucher.creator.needsShort', 'Bedarf'));
    if (data.pictureUrl?.trim()) labels.push(t('profile.pictureUrl', 'Bild-URL'));
    return labels;
}

/**
 * Builds an exact, human-readable WYSIWYS list directly from `sanitizeEmbeddedProfile`
 * so every field emitted into a voucher or detached signature is guaranteed to be visible.
 */
export function summarizeDisclosedFields(
    data: CreatorData,
    options: { includeGender: boolean },
    t: TFunction,
): DisclosedFieldItem[] {
    const sanitized = sanitizeEmbeddedProfile(data, options);
    if (!sanitized) return [];

    const items: DisclosedFieldItem[] = [];
    const fullName = [sanitized.firstName, sanitized.lastName].filter(Boolean).join(' ');
    if (fullName) {
        items.push({
            key: 'name',
            label: t('voucher.legalNameLabel', 'Name'),
            value: fullName,
        });
    }
    if (sanitized.organization) {
        items.push({
            key: 'organization',
            label: t('profile.organizationCompany', 'Organisation / Firma'),
            value: sanitized.organization,
        });
    }
    if (sanitized.community) {
        items.push({
            key: 'community',
            label: t('profile.community', 'Gemeinschaft / Gruppe'),
            value: sanitized.community,
        });
    }
    if (sanitized.address?.fullAddress) {
        items.push({
            key: 'address',
            label: t('voucher.postalAddressLabel', 'Anschrift / Ort'),
            value: sanitized.address.fullAddress,
        });
    }
    if (sanitized.geo && sanitized.geo.length > 0) {
        items.push({
            key: 'geo',
            label: t('voucher.geoLabel', 'Einlöse-Region'),
            value: sanitized.geo.map((entry) => formatGeoChipLabel(entry, t)).join(' · '),
        });
    }
    if (sanitized.serviceOffer) {
        items.push({
            key: 'serviceOffer',
            label: t('profile.serviceOffer', 'Angebot'),
            value: sanitized.serviceOffer,
        });
    }
    if (sanitized.email) {
        items.push({
            key: 'email',
            label: t('profile.publicEmail', 'E-Mail'),
            value: sanitized.email,
        });
    }
    if (sanitized.phone) {
        items.push({
            key: 'phone',
            label: t('profile.publicPhone', 'Telefon'),
            value: sanitized.phone,
        });
    }
    if (sanitized.url) {
        items.push({
            key: 'url',
            label: t('profile.website', 'Website'),
            value: sanitized.url,
        });
    }
    if (sanitized.gender === '1' || sanitized.gender === '2') {
        items.push({
            key: 'gender',
            label: t('profile.gender', 'Geschlecht'),
            value:
                sanitized.gender === '1'
                    ? t('gender.male', 'Männlich')
                    : t('gender.female', 'Weiblich'),
        });
    }
    if (sanitized.needs) {
        items.push({
            key: 'needs',
            label: t('voucher.creator.needsShort', 'Bedarf'),
            value: sanitized.needs,
        });
    }
    if (sanitized.pictureUrl) {
        items.push({
            key: 'pictureUrl',
            label: t('profile.pictureUrl', 'Bild-URL'),
            value: sanitized.pictureUrl,
        });
    }
    return items;
}
