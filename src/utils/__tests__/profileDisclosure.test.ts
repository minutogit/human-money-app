import { describe, it, expect } from 'vitest';
import type { TFunction } from 'i18next';
import {
    buildCleanAddress,
    clearOptionalCreatorFields,
    clearSignerFields,
    fillAllFromProfile,
    listExtendedFieldLabels,
    prefillCreatorFromProfile,
    prefillSignerFromProfile,
    sanitizeEmbeddedProfile,
    summarizeDisclosedFields,
} from '../profileDisclosure';
import type { FrontendMyMarketProfile, PublicProfile } from '../../types';

const mockT = ((key: string, optsOrDefault?: string | { defaultValue?: string }) => {
    if (typeof optsOrDefault === 'string') return optsOrDefault;
    if (optsOrDefault && typeof optsOrDefault === 'object' && optsOrDefault.defaultValue) {
        return optsOrDefault.defaultValue;
    }
    return key;
}) as unknown as TFunction;

const FULL_PROFILE: PublicProfile = {
    id: 'did:key:z6MkAlice',
    firstName: '  Alice ',
    lastName: ' Musterfrau ',
    organization: 'Bäckerei Alice',
    community: 'Regionalnetz',
    email: 'alice@example.org',
    phone: '+49 170 123456',
    url: 'https://alice.example.org',
    serviceOffer: 'Sauerteigbrot',
    needs: 'Holz',
    pictureUrl: 'https://alice.example.org/avatar.png',
    gender: '2',
    geo: ['47.9990:7.8421:10'],
    address: {
        street: 'Musterweg',
        houseNumber: '12',
        zipCode: '79098',
        city: 'Freiburg',
        country: 'DE',
        fullAddress: 'Musterweg 12, 79098 Freiburg, DE',
    },
};

const PRIVATE_CARD: FrontendMyMarketProfile = {
    profile: FULL_PROFILE,
    skills: [{ title: 'Fahrradreparatur', text: '', pricing: '', isRemote: false }],
    ads: [],
    visibility: {
        name: 'everyone',
        organization: 'nobody',
        community: 'nobody',
        city: 'everyone',
        street: 'nobody',
        email: 'nobody',
        phone: 'nobody',
        url: 'nobody',
        picture: 'nobody',
        gender: 'nobody',
        coordinates: 'nobody',
    },
    maxHops: 2,
    validityYears: 2,
    allowInquiries: false,
    published: true,
    qrIsPartial: false,
};

describe('profileDisclosure helpers', () => {
    it('prefillCreatorFromProfile skips fields marked as nobody on the Contact Card', () => {
        const prefilled = prefillCreatorFromProfile(FULL_PROFILE, PRIVATE_CARD);
        expect(prefilled.firstName).toBe('Alice');
        expect(prefilled.lastName).toBe('Musterfrau');
        expect(prefilled.address.zipCode).toBe('79098');
        expect(prefilled.address.city).toBe('Freiburg');
        expect(prefilled.serviceOffer).toBe('Sauerteigbrot');
        // Private ('nobody') fields MUST NOT be pre-filled
        expect(prefilled.address.street).toBe('');
        expect(prefilled.address.houseNumber).toBe('');
        expect(prefilled.email).toBe('');
        expect(prefilled.phone).toBe('');
        expect(prefilled.organization).toBe('');
        expect(prefilled.community).toBe('');
        expect(prefilled.url).toBe('');
        expect(prefilled.gender).toBe('0');
    });

    it('prefillCreatorFromProfile falls back to market skills when serviceOffer is blank', () => {
        const noOfferProfile = { ...FULL_PROFILE, serviceOffer: '' };
        const prefilled = prefillCreatorFromProfile(noOfferProfile, PRIVATE_CARD);
        expect(prefilled.serviceOffer).toBe('Fahrradreparatur');
    });

    it('prefillSignerFromProfile is compact and never auto-dumps private street, phone, or email', () => {
        const compactNoGender = prefillSignerFromProfile(FULL_PROFILE, null, false);
        expect(compactNoGender.firstName).toBe('Alice');
        expect(compactNoGender.lastName).toBe('Musterfrau');
        expect(compactNoGender.organization).toBe('Bäckerei Alice');
        expect(compactNoGender.address.zipCode).toBe('79098');
        expect(compactNoGender.address.city).toBe('Freiburg');
        expect(compactNoGender.address.street).toBe('');
        expect(compactNoGender.email).toBe('');
        expect(compactNoGender.phone).toBe('');
        expect(compactNoGender.gender).toBe('0');

        const compactWithGender = prefillSignerFromProfile(FULL_PROFILE, PRIVATE_CARD, true);
        expect(compactWithGender.gender).toBe('2');
        expect(compactWithGender.organization).toBe('');
    });

    it('fillAllFromProfile loads all fields explicitly and clear helpers preserve only required fields', () => {
        const full = fillAllFromProfile(FULL_PROFILE, PRIVATE_CARD);
        expect(full.address.street).toBe('Musterweg');
        expect(full.email).toBe('alice@example.org');
        expect(full.phone).toBe('+49 170 123456');

        const clearedCreator = clearOptionalCreatorFields(full, false);
        expect(clearedCreator.firstName).toBe('Alice');
        expect(clearedCreator.lastName).toBe('Musterfrau');
        expect(clearedCreator.address.street).toBe('');
        expect(clearedCreator.address.city).toBe('');
        expect(clearedCreator.email).toBe('');
        expect(clearedCreator.gender).toBe('0');

        const clearedSigner = clearSignerFields(full, true);
        expect(clearedSigner.firstName).toBe('');
        expect(clearedSigner.lastName).toBe('');
        expect(clearedSigner.address.city).toBe('');
        expect(clearedSigner.gender).toBe('2');
    });

    it('buildCleanAddress and sanitizeEmbeddedProfile eliminate empty comma artifacts and collapse empty payloads', () => {
        expect(
            buildCleanAddress({
                street: '  ',
                houseNumber: '',
                zipCode: '',
                city: '',
                country: '',
            }),
        ).toBeUndefined();

        const partial = buildCleanAddress({
            street: '',
            houseNumber: '',
            zipCode: ' 79098 ',
            city: ' Freiburg ',
            country: '',
        });
        expect(partial?.fullAddress).toBe('79098 Freiburg');

        const cleared = clearSignerFields(fillAllFromProfile(FULL_PROFILE), false);
        expect(sanitizeEmbeddedProfile(cleared, { includeGender: false })).toBeNull();

        const genderOnly = clearSignerFields(fillAllFromProfile(FULL_PROFILE), true);
        expect(sanitizeEmbeddedProfile(genderOnly, { includeGender: true })).toEqual({
            gender: '2',
        });
    });

    it('listExtendedFieldLabels and summarizeDisclosedFields accurately reflect every embedded field', () => {
        const full = fillAllFromProfile(FULL_PROFILE);
        const extended = listExtendedFieldLabels(full, mockT);
        expect(extended).toContain('Straße');
        expect(extended).toContain('E-Mail');
        expect(extended).toContain('Telefon');
        expect(extended).toContain('Organisation / Firma');

        const summary = summarizeDisclosedFields(full, { includeGender: true }, mockT);
        const keys = summary.map((item) => item.key);
        expect(keys).toEqual(
            expect.arrayContaining(['name', 'organization', 'address', 'serviceOffer', 'email', 'phone', 'url', 'gender']),
        );
    });
});
