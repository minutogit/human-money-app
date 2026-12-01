import type { AppConfigDto, Contact } from '../types';

interface SyncEndpointCandidate {
    writeUrl?: string | null;
    readUrl?: string | null;
    enabled?: boolean;
    status?: string | null;
    authorizedChannels?: string[] | null;
}

function normalizeSyncUrl(url?: string | null): string {
    return (url ?? '').trim().replace(/\/+$/, '').toLowerCase();
}

function buildDisabledUrlSet(disabledSyncUrls?: string[] | null): Set<string> {
    const out = new Set<string>();
    for (const url of disabledSyncUrls ?? []) {
        const normalized = normalizeSyncUrl(url);
        if (normalized) {
            out.add(normalized);
        }
    }
    return out;
}

function isEligiblePostEndpoint(
    endpoint: SyncEndpointCandidate,
    options: { requireEnabled?: boolean; disabledSet?: Set<string> } = {},
): boolean {
    if (options.requireEnabled && !endpoint.enabled) {
        return false;
    }

    const status = endpoint.status?.trim().toLowerCase();
    if (status === 'revoked' || status === 'pending_auth') {
        return false;
    }

    const writeUrl = normalizeSyncUrl(endpoint.writeUrl);
    if (!writeUrl) {
        return false;
    }

    if (options.disabledSet) {
        if (options.disabledSet.has(writeUrl)) {
            return false;
        }
        const readUrl = normalizeSyncUrl(endpoint.readUrl);
        if (readUrl && options.disabledSet.has(readUrl)) {
            return false;
        }
    }

    const channels = endpoint.authorizedChannels;
    if (channels && channels.length > 0 && !channels.includes('post')) {
        return false;
    }

    return true;
}

/**
 * Returns true when the contact's card advertises at least one writable, non-revoked
 * sync endpoint eligible for Post delivery.
 */
export function hasContactPostSync(contact?: Contact | null): boolean {
    return Boolean(contact?.syncs?.some((s) => isEligiblePostEndpoint(s)));
}

/**
 * Returns true when the local wallet has at least one active Post-capable sync
 * endpoint (either an operator-configured own sync server, a selected marketplace sync,
 * or an enabled non-disabled public sync authorized for the `post` channel).
 *
 * Defaults to `true` when `config` has not loaded yet so initial renders or partial
 * test fixtures do not spuriously hide retry affordances.
 */
export function hasLocalPostSync(
    config: AppConfigDto | null | undefined,
    hasOwnSync = false,
): boolean {
    if (hasOwnSync) {
        return true;
    }
    if (!config?.securityPolicy) {
        return true;
    }

    const disabledSet = buildDisabledUrlSet(config.securityPolicy.disabledSyncUrls);
    const marketHasSync = (config.securityPolicy.marketSelectedSyncs ?? []).some((s) =>
        isEligiblePostEndpoint(s, { disabledSet }),
    );
    if (marketHasSync) {
        return true;
    }

    return (config.securityPolicy.publicSyncs ?? []).some((s) =>
        isEligiblePostEndpoint(s, { requireEnabled: true, disabledSet }),
    );
}

/**
 * Returns true when either a local sync service or the recipient's contact card
 * advertises an active sync endpoint capable of Post deposit/delivery.
 */
export function hasTransferSyncCapability(
    config: AppConfigDto | null | undefined,
    recipientContact?: Contact | null,
    hasOwnSync = false,
): boolean {
    if (hasContactPostSync(recipientContact)) {
        return true;
    }
    return hasLocalPostSync(config, hasOwnSync);
}
