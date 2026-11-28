import type { TFunction } from 'i18next';

const PREDEFINED_CONTACT_TAG_KEYS: Record<string, string> = {
    Friends: 'contacts.tagFriends',
    Business: 'contacts.tagBusiness',
    Favorites: 'contacts.tagFavorites',
};

const PREDEFINED_CONTACT_TAG_FALLBACKS: Record<string, string> = {
    Friends: 'Freunde',
    Business: 'Geschäftlich',
    Favorites: 'Favoriten',
};

/**
 * Localizes predefined contact tags for UI display while keeping stored
 * canonical keys backwards-compatible across saved contacts.
 */
export function localizeContactTag(tag: string, t: TFunction): string {
    const key = PREDEFINED_CONTACT_TAG_KEYS[tag];
    if (!key) return tag;
    return t(key, PREDEFINED_CONTACT_TAG_FALLBACKS[tag] || tag);
}
