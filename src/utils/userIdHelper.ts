/**
 * Helper functions for handling User IDs in both SAI (prefix:checksum@did:key:...)
 * and Root (did:key:...) formats.
 */

const DID_KEY_PREFIX = "did:key:";

/**
 * Extracts a human-readable display name from a User ID.
 * 
 * - SAI: "alice:abc@did:key:zABC..." -> "alice"
 * - Root: "did:key:zABC..." -> "zABC12" (first 6 chars of the key)
 */
export function extractDisplayName(userId: string): string {
    if (!userId) return "Unknown";

    if (userId.includes('@')) {
        return userId.split('@')[0].split(':')[0];
    }

    if (userId.startsWith(DID_KEY_PREFIX)) {
        const key = userId.substring(DID_KEY_PREFIX.length);
        return key.substring(0, 8);
    }

    return userId;
}

/**
 * Truncates a User ID for UI display.
 * 
 * - SAI: "alice:abc@did:key:zABC..." -> "alice:abc@...zABC"
 * - Root: "did:key:zABC..." -> "did:key:zABC...ABC"
 */
export function truncateUserId(userId: string): string {
    if (!userId) return "";

    if (userId.includes('@')) {
        const parts = userId.split('@');
        const prefix = parts[0];
        const key = parts[1];
        if (key.length > 25) {
            const afterDidKey = key.startsWith(DID_KEY_PREFIX) ? key.substring(DID_KEY_PREFIX.length) : key;
            return `${prefix}@${DID_KEY_PREFIX}${afterDidKey.substring(0, 12)}...${key.substring(key.length - 5)}`;
        }
        return userId;
    }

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
 * Suggests a safe filename based on a User ID.
 * 
 * - SAI: "alice:abc@did:key:z..." -> "alice"
 * - Root: "did:key:zABC..." -> "zABC123"
 */
export function suggestFilename(userId: string): string {
    if (!userId) return "transfer";

    if (userId.includes('@')) {
        const namePart = userId.split('@')[0].split(':')[0];
        const sanitized = namePart.replace(/[^a-z0-9_-]/gi, '_');
        if (sanitized) return sanitized;
        const canonical = extractCanonicalDid(userId);
        if (canonical !== userId) {
            return suggestFilename(canonical);
        }
        return "transfer";
    }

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
 * Extracts the subaccount/profile prefix from a prefixed SAI User ID (`prefix:chk@did:key:...`),
 * or returns `null` for prefix-free root DIDs.
 */
export function extractUserIdPrefix(userId: string): string | null {
    const trimmed = (userId || "").trim();
    const atIdx = trimmed.indexOf('@');
    if (atIdx <= 0) return null;
    const prefixPart = trimmed.slice(0, atIdx).split(':')[0].trim();
    return prefixPart || null;
}

/**
 * Extracts the canonical root `did:key:...` part from either a plain DID
 * or an SAI/subaccount User ID (`prefix:checksum@did:key:...`).
 */
export function extractCanonicalDid(userId: string): string {
    const trimmed = (userId || "").trim();
    if (!trimmed) return "";
    const atIdx = trimmed.lastIndexOf('@');
    return atIdx !== -1 ? trimmed.slice(atIdx + 1).trim() : trimmed;
}

/**
 * Returns true when two User IDs refer to the exact same profile (including prefix).
 */
export function isExactSameUserId(a: string, b: string): boolean {
    const ta = (a || "").trim();
    const tb = (b || "").trim();
    return Boolean(ta && tb && ta === tb);
}

/**
 * Returns true when two User IDs share the same underlying root `did:key:...` identity
 * (either identical profile or sibling subaccount/root).
 */
export function isSameRootIdentity(a: string, b: string): boolean {
    const ca = extractCanonicalDid(a);
    const cb = extractCanonicalDid(b);
    return Boolean(ca && cb && ca.startsWith(DID_KEY_PREFIX) && ca === cb);
}

/**
 * Returns true when two User IDs refer to the same identity, either by exact match
 * or by sharing the same canonical root `did:key:...`.
 */
export function isSameIdentity(a?: string | null, b?: string | null): boolean {
    if (!a || !b) return false;
    return isExactSameUserId(a, b) || isSameRootIdentity(a, b);
}

/**
 * Finds a matching contact by exact DID first, falling back to canonical root DID
 * so prefixed IDs (`shop@did:key:...`) and bare root IDs (`did:key:...`) resolve reliably.
 */
export function findContactByDid<T extends { did: string }>(
    contacts: readonly T[],
    did?: string | null,
): T | undefined {
    const trimmed = (did || "").trim();
    if (!trimmed) return undefined;
    return (
        contacts.find((c) => isExactSameUserId(c.did, trimmed)) ??
        contacts.find((c) => isSameRootIdentity(c.did, trimmed))
    );
}

/**
 * Looks up a value in a DID-keyed Map by exact DID first, falling back to canonical root DID.
 */
export function findByDidKey<V>(
    map: ReadonlyMap<string, V>,
    did?: string | null,
): V | undefined {
    const trimmed = (did || "").trim();
    if (!trimmed) return undefined;
    if (map.has(trimmed)) {
        return map.get(trimmed);
    }
    const ca = extractCanonicalDid(trimmed);
    if (ca && map.has(ca)) {
        return map.get(ca);
    }
    for (const [k, v] of map.entries()) {
        if (isSameRootIdentity(k, trimmed)) {
            return v;
        }
    }
    return undefined;
}
