// src/utils/syncUrl.ts

/**
 * Formats a sync endpoint URL to show its host and non-default port (e.g. `127.0.0.1:18082`)
 * so multiple sync instances sharing a host on different ports stay distinguishable.
 */
export function formatSyncHostLabel(rawUrl: string): string {
    const trimmed = rawUrl.trim();
    if (!trimmed) return '';
    try {
        const parsed = new URL(trimmed);
        return parsed.host || parsed.hostname || trimmed;
    } catch {
        return trimmed;
    }
}

/**
 * Returns true if the URL path (ignoring query/fragment) ends in `.json`
 * (e.g. a community `humoco-sync-list-v1` or signed manifest endpoint).
 */
export function isSyncListJsonUrl(rawUrl: string): boolean {
    const trimmed = rawUrl.trim();
    if (!trimmed) return false;
    const withoutQueryOrHash = trimmed.split(/[?#]/)[0] || '';
    return /\.json$/i.test(withoutQueryOrHash.replace(/\/+$/, ''));
}

/**
 * Formats a sync endpoint URL for clean human-friendly display and sharing by
 * omitting the redundant trailing `/sync.php` suffix while preserving `.json` lists
 * and subpaths (e.g. `https://sync.example.org/sync.php` -> `https://sync.example.org`).
 */
export function formatShortSyncUrl(rawUrl: string): string {
    const trimmed = rawUrl.trim();
    if (!trimmed) return '';
    if (isSyncListJsonUrl(trimmed)) {
        return trimmed;
    }
    try {
        const parsed = new URL(trimmed);
        const cleanPath = parsed.pathname.replace(/\/+$/, '');
        if (cleanPath === '/sync.php') {
            parsed.pathname = '/';
            return parsed.origin;
        }
        if (cleanPath.endsWith('/sync.php')) {
            parsed.pathname = cleanPath.slice(0, -'/sync.php'.length);
            return `${parsed.origin}${parsed.pathname}`;
        }
        return parsed.toString().replace(/\/+$/, '');
    } catch {
        return trimmed.replace(/\/sync\.php\/?$/i, '');
    }
}
