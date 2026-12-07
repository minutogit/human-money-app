import { openUrl } from '@tauri-apps/plugin-opener';
import type { TFunction } from 'i18next';
import { logger } from './log';
import { stringifyError } from './errorHelper';
import { copyToClipboard } from './clipboard';
import { showTransientSyncToast } from './syncEvents';

const PRINTABLE_ASCII_NO_WS_REGEX = /^[\x21-\x7E]+$/;
const DNS_LABEL_REGEX = /^[a-zA-Z0-9](?:[a-zA-Z0-9-]*[a-zA-Z0-9])?$/;
// Query/fragment/header characters excluded from email targets to block mailto injection.
const UNSAFE_EMAIL_CHARS_REGEX = /[?&#/\\,;<>'"`!]/;
const SAFE_EMAIL_LOCAL_REGEX = /^[a-zA-Z0-9._%+-]{1,64}$/;
const SAFE_PHONE_CHARS_REGEX = /^[0-9+\-().\s]+$/;

function hasControlChar(value: string, includeSpace: boolean): boolean {
    const minPrintable = includeSpace ? 0x21 : 0x20;
    for (let i = 0; i < value.length; i += 1) {
        const code = value.charCodeAt(i);
        if (code < minPrintable || code === 0x7f) {
            return true;
        }
    }
    return false;
}

export type ExternalTargetKind = 'url' | 'email' | 'phone';

export interface NormalizedExternalTarget {
    uri: string;
    copyValue: string;
}

/**
 * Checks whether a URL string is a strict, credential-free ASCII HTTPS URL with a valid domain host.
 */
export function isStrictHttpsUrl(url?: string | null): boolean {
    if (!url) return false;
    const trimmed = url.trim();
    if (!trimmed || trimmed.length > 2048 || !PRINTABLE_ASCII_NO_WS_REGEX.test(trimmed)) {
        return false;
    }
    try {
        const parsed = new URL(trimmed);
        if (parsed.protocol !== 'https:') return false;
        if (parsed.username || parsed.password) return false;
        if (!parsed.hostname || !parsed.hostname.includes('.')) return false;
        const labels = parsed.hostname.split('.');
        if (labels.some((lbl) => !DNS_LABEL_REGEX.test(lbl))) {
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

/**
 * Validates and normalizes an external contact target (`url`, `email`, or `phone`)
 * into a safe URI for `@tauri-apps/plugin-opener` without header/USSD injection vectors.
 */
export function normalizeExternalTarget(
    raw: string | null | undefined,
    kind: ExternalTargetKind,
): NormalizedExternalTarget | null {
    if (typeof raw !== 'string') return null;
    const trimmed = raw.trim();
    if (!trimmed) return null;

    if (kind === 'url') {
        if (trimmed.length > 2048 || !PRINTABLE_ASCII_NO_WS_REGEX.test(trimmed)) {
            return null;
        }
        const hasScheme = /^[a-zA-Z][a-zA-Z\d+.-]*:/.test(trimmed);
        const candidate = hasScheme ? trimmed : `https://${trimmed}`;
        try {
            const parsed = new URL(candidate);
            if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return null;
            if (parsed.username || parsed.password || !parsed.hostname) return null;
            if (!hasScheme) {
                const labels = parsed.hostname.split('.');
                if (labels.length < 2 || labels.some((lbl) => !DNS_LABEL_REGEX.test(lbl))) {
                    return null;
                }
            }
            const normalizedUrl = parsed.toString();
            return { uri: normalizedUrl, copyValue: normalizedUrl };
        } catch {
            return null;
        }
    }

    if (kind === 'email') {
        if (trimmed.length < 3 || trimmed.length > 254) return null;
        // Block whitespace, control chars, query/fragment injection (`?`, `&`, `#`), quotes, slashes
        if (hasControlChar(trimmed, true) || UNSAFE_EMAIL_CHARS_REGEX.test(trimmed)) return null;
        const atIdx = trimmed.indexOf('@');
        if (atIdx <= 0 || atIdx !== trimmed.lastIndexOf('@')) return null;
        const local = trimmed.slice(0, atIdx);
        const domain = trimmed.slice(atIdx + 1);
        if (!SAFE_EMAIL_LOCAL_REGEX.test(local)) return null;
        if (domain.startsWith('.') || domain.endsWith('.') || !domain.includes('.')) return null;
        const labels = domain.split('.');
        if (labels.length < 2 || labels.some((lbl) => !DNS_LABEL_REGEX.test(lbl))) {
            return null;
        }
        return { uri: `mailto:${trimmed}`, copyValue: trimmed };
    }

    // kind === 'phone'
    if (trimmed.length > 32) return null;
    if (hasControlChar(trimmed, false)) return null;
    // Block USSD / DTMF special characters and non-phone punctuation strictly
    if (!SAFE_PHONE_CHARS_REGEX.test(trimmed)) return null;
    const firstPlus = trimmed.indexOf('+');
    if (firstPlus > 0 || (firstPlus === 0 && trimmed.indexOf('+', 1) !== -1)) {
        return null;
    }
    const compact = trimmed.replace(/[\s\-().]+/g, '');
    const digitsOnly = compact.startsWith('+') ? compact.slice(1) : compact;
    if (digitsOnly.length < 3 || digitsOnly.length > 20 || !/^\d+$/.test(digitsOnly)) {
        return null;
    }
    return { uri: `tel:${compact}`, copyValue: trimmed };
}

/**
 * Opens an external URL, mailto:, or tel: link via the native system handler.
 * Never navigates the in-app WebView; falls back to copying the clean target and showing a toast.
 */
export async function openExternalTarget(
    raw: string | null | undefined,
    kind: ExternalTargetKind,
    t?: TFunction,
): Promise<'opened' | 'copied' | 'invalid'> {
    const normalized = normalizeExternalTarget(raw, kind);
    if (!normalized) {
        logger.warn(`Refused unsafe external ${kind} target: ${String(raw ?? '')}`);
        return 'invalid';
    }
    try {
        await openUrl(normalized.uri);
        return 'opened';
    } catch (err) {
        logger.warn(`Failed to open external ${kind} target (${normalized.uri}): ${stringifyError(err)}`);
        const copied = await copyToClipboard(normalized.copyValue);
        if (copied) {
            const msg = t
                ? t('common.externalLinkCopiedFallback', {
                      value: normalized.copyValue,
                      defaultValue:
                          'Konnte nicht direkt geöffnet werden – in die Zwischenablage kopiert: {{value}}',
                  })
                : `Copied to clipboard: ${normalized.copyValue}`;
            showTransientSyncToast({ message: msg, variant: 'info' });
            return 'copied';
        }
        return 'invalid';
    }
}
