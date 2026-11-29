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
