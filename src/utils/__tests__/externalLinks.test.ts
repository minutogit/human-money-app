import { describe, it, expect, vi, beforeEach } from 'vitest';
import { openUrl } from '@tauri-apps/plugin-opener';
import {
    isStrictHttpsUrl,
    normalizeExternalTarget,
    openExternalTarget,
    openStrictHttpsUrl,
} from '../externalLinks';
import { copyToClipboard } from '../clipboard';
import { TRANSIENT_SYNC_TOAST_EVENT } from '../syncEvents';

vi.mock('../clipboard', () => ({
    copyToClipboard: vi.fn().mockResolvedValue(true),
}));

describe('externalLinks strict HTTPS guard', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it('accepts strict credential-free https URLs including exact 2048-byte boundary', async () => {
        expect(isStrictHttpsUrl('https://bio-verband.example/info?a=1')).toBe(true);
        const prefix = 'https://example.org/';
        const exact2048 = `${prefix}${'a'.repeat(2048 - prefix.length)}`;
        expect(exact2048.length).toBe(2048);
        expect(isStrictHttpsUrl(exact2048)).toBe(true);

        const opened = await openStrictHttpsUrl('https://bio-verband.example/info?a=1');
        expect(opened).toBe(true);
        expect(openUrl).toHaveBeenCalledTimes(1);
        expect(openUrl).toHaveBeenCalledWith('https://bio-verband.example/info?a=1');
    });

    it('blocks non-https schemes, credentials, >2048 bytes, non-ASCII, and malformed hosts without calling openUrl', async () => {
        const prefix = 'https://example.org/';
        const over2049 = `${prefix}${'a'.repeat(2049 - prefix.length)}`;
        expect(over2049.length).toBe(2049);

        for (const bad of [
            '',
            null,
            undefined,
            over2049,
            'http://insecure.example/info',
            'javascript:alert(1)',
            'file:///etc/passwd',
            'https://trusted.de@evil.com/phish',
            'https://localhost/seal',
            'https://bio..example',
            'https://.example.com',
            'https://example.com.',
            'https://-bad.example',
            'https://bad-.example',
            'https://biö-verband.example',
            'https://a.b<script>',
            'not-a-url',
        ]) {
            expect(isStrictHttpsUrl(bad)).toBe(false);
            const opened = await openStrictHttpsUrl(bad);
            expect(opened).toBe(false);
        }
        expect(openUrl).not.toHaveBeenCalled();
    });

    it('returns false cleanly if openUrl rejects', async () => {
        vi.mocked(openUrl).mockRejectedValueOnce(new Error('opener failed'));
        const opened = await openStrictHttpsUrl('https://bio-verband.example/info');
        expect(opened).toBe(false);
        expect(openUrl).toHaveBeenCalledTimes(1);
    });
});

describe('normalizeExternalTarget and openExternalTarget', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(copyToClipboard).mockResolvedValue(true);
    });

    it('accepts safe email addresses and rejects header/query/percent-encoded injection attempts', async () => {
        expect(normalizeExternalTarget(' alice.bob+shop@example.org ', 'email')).toEqual({
            uri: 'mailto:alice.bob+shop@example.org',
            copyValue: 'alice.bob+shop@example.org',
        });

        for (const badEmail of [
            'alice@example.org?cc=evil@attacker.org',
            'alice@example.org&subject=hi',
            'alice@example.org#frag',
            'alice%0d%0aBcc%3aattacker@example.org',
            'alice%3fsubject%3dphish@example.org',
            'alice\nbcc:evil@x.com@example.org',
            'alice\rbcc:evil@x.com@example.org',
            'alice @example.org',
            'a@b@example.org',
            'alice@localhost',
            'alice@.example.org',
        ]) {
            expect(normalizeExternalTarget(badEmail, 'email')).toBeNull();
            expect(await openExternalTarget(badEmail, 'email')).toBe('invalid');
        }
        expect(openUrl).not.toHaveBeenCalled();
    });

    it('validates url targets cleanly for http(s), bare multi-label domains, and unsafe strings', async () => {
        expect(normalizeExternalTarget('  HTTPS://example.org/shop  ', 'url')).toEqual({
            uri: 'https://example.org/shop',
            copyValue: 'https://example.org/shop',
        });
        expect(normalizeExternalTarget('imkerei.example.org', 'url')).toEqual({
            uri: 'https://imkerei.example.org/',
            copyValue: 'https://imkerei.example.org/',
        });

        for (const badUrl of [
            'javascript:alert(1)',
            'file:///etc/passwd',
            'https://user:pass@example.org',
            'localhost',
            'not-a-domain',
            'https://bad host/path',
        ]) {
            expect(normalizeExternalTarget(badUrl, 'url')).toBeNull();
            expect(await openExternalTarget(badUrl, 'url')).toBe('invalid');
        }
        expect(openUrl).not.toHaveBeenCalled();
    });

    it('accepts safe phone numbers and blocks USSD/DTMF special sequences', async () => {
        expect(normalizeExternalTarget(' +49 (170) 123-4567 ', 'phone')).toEqual({
            uri: 'tel:+491701234567',
            copyValue: '+49 (170) 123-4567',
        });

        for (const badPhone of [
            '*100#',
            '#31#01701234567',
            '+491701234567;wait',
            '0170/12345',
            '12+3456',
            '12',
            'abc1234',
        ]) {
            expect(normalizeExternalTarget(badPhone, 'phone')).toBeNull();
            expect(await openExternalTarget(badPhone, 'phone')).toBe('invalid');
        }
        expect(openUrl).not.toHaveBeenCalled();
    });

    it('opens valid mailto/tel/url via openUrl and falls back to clipboard + toast if opener fails', async () => {
        expect(await openExternalTarget('marta@dorf.example', 'email')).toBe('opened');
        expect(openUrl).toHaveBeenCalledWith('mailto:marta@dorf.example');

        expect(await openExternalTarget('+49 761 1234', 'phone')).toBe('opened');
        expect(openUrl).toHaveBeenCalledWith('tel:+497611234');

        const events: CustomEvent[] = [];
        const listener = (e: Event) => events.push(e as CustomEvent);
        window.addEventListener(TRANSIENT_SYNC_TOAST_EVENT, listener);
        try {
            vi.mocked(openUrl).mockRejectedValueOnce(new Error('no mail client'));
            const result = await openExternalTarget('marta@dorf.example', 'email');
            expect(result).toBe('copied');
            expect(copyToClipboard).toHaveBeenCalledWith('marta@dorf.example');
            expect(events).toHaveLength(1);
            expect(events[0].detail.message).toContain('marta@dorf.example');
        } finally {
            window.removeEventListener(TRANSIENT_SYNC_TOAST_EVENT, listener);
        }
    });
});
