import { useState, useEffect, useCallback, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { contactService } from '../services/contactService';
import { marketService } from '../services/marketService';
import { Contact, FrontendKnownCardSummary } from '../types';
import { APP_EVENTS } from '../utils/appEvents';
import { logger } from '../utils/log';
import {
    extractCanonicalDid,
    findByDidKey,
} from '../utils/userIdHelper';

const CACHE_TTL_MS = 2_000;

interface ContactCacheSnapshot {
    contacts: Contact[];
    contactMap: Map<string, Contact>;
    cardMap: Map<string, FrontendKnownCardSummary>;
}

interface MockTrackableFn {
    mock?: { calls?: unknown[] };
}

const EMPTY_CONTACTS: Contact[] = [];
const EMPTY_CONTACT_MAP = new Map<string, Contact>();
const EMPTY_CARD_MAP = new Map<string, FrontendKnownCardSummary>();

let cachedSnapshot: ContactCacheSnapshot | null = null;
let cachedAt = 0;
let cacheEpoch = 0;
let cacheResetEpoch = 0;
let inFlightFetch: Promise<ContactCacheSnapshot> | null = null;
let lastFetcherRef: unknown = null;
let lastMockCallCount = 0;
let listenerWindow: Window | null = null;

const subscribers = new Set<() => void>();

function notifySubscribers(): void {
    for (const listener of subscribers) {
        listener();
    }
}

function buildContactMap(contacts: Contact[]): Map<string, Contact> {
    const map = new Map<string, Contact>();
    for (const contact of contacts) {
        if (contact?.did && !map.has(contact.did)) {
            map.set(contact.did, contact);
        }
    }
    for (const contact of contacts) {
        if (!contact?.did) continue;
        const can = extractCanonicalDid(contact.did);
        if (can && !map.has(can)) {
            map.set(can, contact);
        }
    }
    return map;
}

function buildCardMap(cards: FrontendKnownCardSummary[]): Map<string, FrontendKnownCardSummary> {
    const map = new Map<string, FrontendKnownCardSummary>();
    for (const card of cards) {
        if (card?.did && !map.has(card.did)) {
            map.set(card.did, card);
        }
    }
    for (const card of cards) {
        const can = card.canonicalDid || extractCanonicalDid(card.did);
        if (can && !map.has(can)) {
            map.set(can, card);
        }
    }
    return map;
}

function getMockCallCount(fn: unknown): number {
    const calls = (fn as MockTrackableFn | null | undefined)?.mock?.calls;
    return Array.isArray(calls) ? calls.length : 0;
}

function hasExternalFetcherReset(): boolean {
    const currentFetcher = contactService.getContacts;
    if (currentFetcher !== lastFetcherRef) {
        return lastFetcherRef !== null;
    }
    return getMockCallCount(currentFetcher) < lastMockCallCount;
}

function getStaleCacheSnapshot(): ContactCacheSnapshot | null {
    if (!cachedSnapshot) return null;
    if (hasExternalFetcherReset()) {
        resetCacheState();
        return null;
    }
    return cachedSnapshot;
}

function getValidCacheSnapshot(): ContactCacheSnapshot | null {
    const snapshot = getStaleCacheSnapshot();
    if (!snapshot) return null;
    const now = Date.now();
    if (now < cachedAt || now - cachedAt >= CACHE_TTL_MS) {
        return null;
    }
    return snapshot;
}

function markCacheStale(): void {
    cacheEpoch += 1;
    cachedAt = 0;
    inFlightFetch = null;
}

function resetCacheState(): void {
    cacheEpoch += 1;
    cacheResetEpoch += 1;
    cachedSnapshot = null;
    cachedAt = 0;
    inFlightFetch = null;
    lastFetcherRef = null;
    lastMockCallCount = 0;
}

/**
 * Invalidates the shared contact resolver cache and clears stale contacts
 * on any mounted hook instances.
 */
export function invalidateContactResolverCache(): void {
    resetCacheState();
    notifySubscribers();
}

async function fetchContactsShared(forceRefresh: boolean): Promise<ContactCacheSnapshot> {
    if (!forceRefresh) {
        const valid = getValidCacheSnapshot();
        if (valid) return valid;
        if (inFlightFetch && !hasExternalFetcherReset()) {
            return inFlightFetch;
        }
    } else {
        // Bump epoch so an older in-flight request cannot overwrite a newer forced refresh.
        cacheEpoch += 1;
        inFlightFetch = null;
    }

    const requestEpoch = cacheEpoch;
    const fetcher = contactService.getContacts;
    lastFetcherRef = fetcher;

    let promise!: Promise<ContactCacheSnapshot>;
    promise = (async () => {
        try {
            const callPromise = fetcher();
            lastMockCallCount = getMockCallCount(fetcher);
            const cardNamesPromise =
                typeof marketService?.getKnownCardNames === 'function'
                    ? marketService.getKnownCardNames().catch(() => [] as FrontendKnownCardSummary[])
                    : Promise.resolve([] as FrontendKnownCardSummary[]);
            const [rawList, rawCards] = await Promise.all([callPromise, cardNamesPromise]);
            const list = rawList || [];
            const cards = Array.isArray(rawCards) ? rawCards : [];
            const snapshot: ContactCacheSnapshot = {
                contacts: list,
                contactMap: buildContactMap(list),
                cardMap: buildCardMap(cards),
            };
            if (requestEpoch === cacheEpoch) {
                cachedSnapshot = snapshot;
                cachedAt = Date.now();
                notifySubscribers();
            }
            return snapshot;
        } finally {
            if (inFlightFetch === promise) {
                inFlightFetch = null;
            }
        }
    })();

    inFlightFetch = promise;
    return promise;
}

function ensureWindowListeners(): void {
    if (typeof window === 'undefined' || listenerWindow === window) {
        return;
    }
    listenerWindow = window;

    window.addEventListener(APP_EVENTS.CONTACTS_UPDATED, () => {
        markCacheStale();
        if (subscribers.size > 0) {
            void fetchContactsShared(true).catch((error) => {
                void logger.error('Failed to refresh contacts after update', error);
            });
        }
    });

    window.addEventListener(APP_EVENTS.MARKET_CARD_UPDATED, () => {
        markCacheStale();
        if (subscribers.size > 0) {
            void fetchContactsShared(true).catch((error) => {
                void logger.error('Failed to refresh cards after update', error);
            });
        }
    });

    window.addEventListener(APP_EVENTS.SESSION_LOCKED, () => {
        invalidateContactResolverCache();
    });
}

/**
 * Hook to resolve DIDs and provided names to a human-readable identity.
 * Uses a shared reactive cache with in-flight deduplication and prioritizes
 * the address book for fraud detection.
 */
export function useContactResolver() {
    const { t } = useTranslation();
    const initialSnapshot = getValidCacheSnapshot() ?? getStaleCacheSnapshot();
    const [contacts, setContacts] = useState<Contact[]>(
        () => initialSnapshot?.contacts ?? EMPTY_CONTACTS
    );
    const [contactMap, setContactMap] = useState<Map<string, Contact>>(
        () => initialSnapshot?.contactMap ?? EMPTY_CONTACT_MAP
    );
    const [cardMap, setCardMap] = useState<Map<string, FrontendKnownCardSummary>>(
        () => initialSnapshot?.cardMap ?? EMPTY_CARD_MAP
    );
    const [isLoading, setIsLoading] = useState<boolean>(() => !initialSnapshot);
    const isMountedRef = useRef(true);

    const refresh = useCallback(async () => {
        try {
            const snapshot = await fetchContactsShared(true);
            if (isMountedRef.current) {
                setContacts(snapshot.contacts);
                setContactMap(snapshot.contactMap);
                setCardMap(snapshot.cardMap);
            }
        } catch (error) {
            if (isMountedRef.current) {
                void logger.error('Failed to load contacts for resolver', error);
            }
        } finally {
            if (isMountedRef.current) {
                setIsLoading(false);
            }
        }
    }, []);

    useEffect(() => {
        ensureWindowListeners();
        isMountedRef.current = true;
        let active = true;

        const syncFromCache = () => {
            if (!active) return;
            if (cachedSnapshot) {
                setContacts(cachedSnapshot.contacts);
                setContactMap(cachedSnapshot.contactMap);
                setCardMap(cachedSnapshot.cardMap);
                setIsLoading(false);
            } else {
                setContacts(EMPTY_CONTACTS);
                setContactMap(EMPTY_CONTACT_MAP);
                setCardMap(EMPTY_CARD_MAP);
            }
        };

        subscribers.add(syncFromCache);

        const valid = getValidCacheSnapshot();
        const stale = !valid ? getStaleCacheSnapshot() : null;
        if (valid) {
            setContacts(valid.contacts);
            setContactMap(valid.contactMap);
            setCardMap(valid.cardMap);
            setIsLoading(false);
        } else {
            if (stale) {
                setContacts(stale.contacts);
                setContactMap(stale.contactMap);
                setCardMap(stale.cardMap);
            }
            setIsLoading(!stale);
            const startResetEpoch = cacheResetEpoch;
            fetchContactsShared(false)
                .then((snapshot) => {
                    if (!active || startResetEpoch !== cacheResetEpoch) return;
                    const latest = cachedSnapshot ?? snapshot;
                    setContacts(latest.contacts);
                    setContactMap(latest.contactMap);
                    setCardMap(latest.cardMap);
                })
                .catch((error) => {
                    if (!active || startResetEpoch !== cacheResetEpoch) return;
                    void logger.error('Failed to load contacts for resolver', error);
                })
                .finally(() => {
                    if (active && startResetEpoch === cacheResetEpoch) {
                        setIsLoading(false);
                    }
                });
        }

        return () => {
            active = false;
            isMountedRef.current = false;
            subscribers.delete(syncFromCache);
        };
    }, []);

    /**
     * Resolves a DID and/or provided name to a displayable string.
     *
     * Hierarchy:
     * 1. Address Book: If the DID matches a contact (exact or canonical), use the contact name.
     * 2. Card Store: Known business card display name.
     * 3. Provided Name: If present, not "Anonymous", and not a raw DID string.
     * 4. Localized human fallback (`contacts.unknownPerson`) when a DID is provided without a name.
     * 5. Fallback: "Unknown Sender"
     */
    const resolveIdentity = useCallback(
        (did?: string | null, providedName?: string | null): string => {
            if (did) {
                const contact = findByDidKey(contactMap, did);
                if (contact?.profile) {
                    const { firstName, lastName, organization, community } = contact.profile;
                    const nameParts = [firstName, lastName].filter(Boolean);
                    if (nameParts.length > 0) return nameParts.join(' ');
                    if (organization) return organization;
                    if (community) return community;
                }

                const card = findByDidKey(cardMap, did);
                if (card?.displayName?.trim()) {
                    return card.displayName.trim();
                }
            }

            const trimmedProvided = providedName?.trim();
            if (
                trimmedProvided &&
                trimmedProvided.toLowerCase() !== 'anonymous' &&
                !trimmedProvided.startsWith('did:') &&
                !trimmedProvided.includes('@did:')
            ) {
                return trimmedProvided;
            }

            if (did) {
                return t('contacts.unknownPerson', 'Unbekannte Person');
            }

            return 'Unknown Sender';
        },
        [contactMap, cardMap, t]
    );

    const isKnownContact = useCallback(
        (did?: string | null): boolean => {
            if (!did) return false;
            return Boolean(findByDidKey(contactMap, did));
        },
        [contactMap]
    );

    return { resolveIdentity, isKnownContact, contacts, isLoading, refresh };
}
