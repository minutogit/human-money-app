import { describe, it, expect, vi, beforeEach } from 'vitest';
import { openUrl } from '@tauri-apps/plugin-opener';
import { isStrictHttpsUrl, openStrictHttpsUrl } from '../externalLinks';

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
