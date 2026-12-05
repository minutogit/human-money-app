/**
 * Helper functions for handling bare `did:key:...` User IDs.
 */

const DID_KEY_PREFIX = "did:key:";

/**
 * Extracts a human-readable display name from a User ID (`did:key:zABC...` -> `zABC...`).
 */
export function extractDisplayName(userId: string): string {
    if (!userId) return "Unknown";

    if (userId.startsWith(DID_KEY_PREFIX)) {
        const key = userId.substring(DID_KEY_PREFIX.length);
        return key.substring(0, 8);
    }

    return userId;
}

/**
 * Truncates a User ID for UI display (`did:key:zABC...` -> `did:key:zABC...ABC`).
 */
export function truncateUserId(userId: string): string {
    if (!userId) return "";

    if (userId.startsWith(DID_KEY_PREFIX)) {
        const key = userId.substring(DID_KEY_PREFIX.length);
        if (key.length > 25) {
            return `${DID_KEY_PREFIX}${key.substring(0, 20)}...${key.substring(key.length - 5)}`;
        }
        return userId;
    }

    if (userId.length > 20) {
        return `${userId.substring(0, 10)}...${userId.substring(userId.length - 6)}`;
    }

    return userId;
}

/**
 * Suggests a safe filename based on a User ID (`did:key:zABC...` -> `zABC1234`).
 */
export function suggestFilename(userId: string): string {
    if (!userId) return "transfer";

    if (userId.startsWith(DID_KEY_PREFIX)) {
        const key = userId.substring(DID_KEY_PREFIX.length);
        return key.substring(0, 8).replace(/[^a-z0-9_-]/gi, '_');
    }

    return "transfer";
}

/**
 * Builds a collision-resistant `.transfer` filename using seconds precision and an
 * optional short bundle ID prefix so repeated exports within one minute do not
 * trigger Android SAF `(1)` duplicate suffixes.
 */
export function buildTransferFilename(
    recipientId: string,
    timestamp: Date | string,
    bundleId?: string | null,
): string {
    const recipientName = suggestFilename(recipientId);
    const parsed = timestamp instanceof Date ? timestamp : new Date(timestamp);
    const effectiveDate = Number.isNaN(parsed.getTime()) ? new Date() : parsed;
    const dateTimePart = effectiveDate
        .toISOString()
        .substring(0, 19)
        .replace(/-/g, '')
        .replace('T', '_')
        .replace(/:/g, '');
    const cleanBundleId = (bundleId ?? '').replace(/[^a-zA-Z0-9]/g, '');
    const suffix = cleanBundleId ? `_${cleanBundleId.slice(0, 6)}` : '';
    return `${recipientName}_${dateTimePart}${suffix}.transfer`;
}

/**
 * Returns true when two User IDs match exactly after trimming.
 */
export function isExactSameUserId(a: string, b: string): boolean {
    const ta = (a || "").trim();
    const tb = (b || "").trim();
    return Boolean(ta && tb && ta === tb);
}

/**
 * Returns true when two User IDs refer to the same bare `did:key:...` identity.
 */
export function isSameIdentity(a?: string | null, b?: string | null): boolean {
    if (!a || !b) return false;
    return isExactSameUserId(a, b);
}

/**
 * Finds a matching contact by exact DID.
 */
export function findContactByDid<T extends { did: string }>(
    contacts: readonly T[],
    did?: string | null,
): T | undefined {
    const trimmed = (did || "").trim();
    if (!trimmed) return undefined;
    return contacts.find((c) => isExactSameUserId(c.did, trimmed));
}

/**
 * Looks up a value in a DID-keyed Map by exact DID.
 */
export function findByDidKey<V>(
    map: ReadonlyMap<string, V>,
    did?: string | null,
): V | undefined {
    const trimmed = (did || "").trim();
    if (!trimmed) return undefined;
    return map.get(trimmed);
}
