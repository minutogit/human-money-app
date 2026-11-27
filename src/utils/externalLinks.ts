import { openUrl } from '@tauri-apps/plugin-opener';
import { logger } from './log';
import { stringifyError } from './errorHelper';

/**
 * Checks whether a URL string is a strict, credential-free HTTPS URL with a valid domain host.
 */
export function isStrictHttpsUrl(url?: string | null): boolean {
    if (!url) return false;
    const trimmed = url.trim();
    if (!trimmed || trimmed.length > 2048 || /\s/.test(trimmed)) return false;
    try {
        const parsed = new URL(trimmed);
        if (parsed.protocol !== 'https:') return false;
        if (parsed.username || parsed.password) return false;
        if (!parsed.hostname || !parsed.hostname.includes('.') || parsed.hostname.includes('..')) {
            return false;
        }
        return true;
    } catch {
        return false;
    }
}

/**
 * Opens an external URL only after strict HTTPS validation on explicit user click.
 */
export async function openStrictHttpsUrl(url?: string | null): Promise<boolean> {
    if (!url || !isStrictHttpsUrl(url)) {
        logger.warn(`Refused to open non-strict-HTTPS URL: ${String(url ?? '')}`);
        return false;
    }
    try {
        const parsed = new URL(url.trim());
        await openUrl(parsed.toString());
        return true;
    } catch (err) {
        logger.warn(`Failed to open HTTPS info URL: ${stringifyError(err)}`);
        return false;
    }
}
