// src/types/profile.ts

import { FrontendSyncDescriptor } from './market';

export type MnemonicLanguage =
    | "english"
    | "german"
    | "spanish"
    | "french"
    | "italian"
    | "japanese"
    | "korean"
    | "portuguese"
    | "czech"
    | "chineseSimplified"
    | "chineseTraditional";

export interface ProfileInfo {
    profileName: string;
    folderName: string;
    lastUsed?: string; // ISO 8601 timestamp
    userId?: string;
}

export interface Address {
    street?: string;
    houseNumber?: string;
    zipCode?: string;
    city?: string;
    country?: string;
    fullAddress?: string;
}

export interface PublicProfile {
    id: string;
    firstName?: string;
    lastName?: string;
    organization?: string;
    community?: string;
    address?: Address;
    gender?: string;
    email?: string;
    phone?: string;
    coordinates?: string;
    geo?: string[];
    url?: string;
    serviceOffer?: string;
    needs?: string;
    pictureUrl?: string;
}

export type FrontendUserProfile = PublicProfile;

export interface Contact {
    did: string;
    profile: PublicProfile;
    tags: string[];
    addedAt: string;
    notes?: string;
    trustLevel?: number | null;
    desiredHops?: number | null;
    hasPeerList?: boolean;
    peerListUpdatedAt?: number | null;
    syncs?: FrontendSyncDescriptor[];
    cosignerVetoPub?: string | null;
}

export interface CreatorData {
    firstName: string;
    lastName: string;
    address: Address;
    organization?: string;
    community?: string;
    phone?: string;
    email?: string;
    url?: string;
    gender: string;
    serviceOffer?: string;
    needs?: string;
    geo: string[];
    pictureUrl?: string;
}

export interface FrontendQuickContact {
    did: string;
    name: string;
    syncUrls: string[];
    uri: string;
    qrSvg?: string | null;
}
