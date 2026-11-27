import { describe, it, expect, vi, beforeEach } from 'vitest';
import { openUrl } from '@tauri-apps/plugin-opener';
import { isStrictHttpsUrl, openStrictHttpsUrl } from '../externalLinks';

describe('externalLinks strict HTTPS guard', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it('accepts strict credential-free https URLs and calls openUrl on click', async () => {
        expect(isStrictHttpsUrl('https://bio-verband.example/info?a=1')).toBe(true);
        const opened = await openStrictHttpsUrl('https://bio-verband.example/info?a=1');
        expect(opened).toBe(true);
        expect(openUrl).toHaveBeenCalledTimes(1);
        expect(openUrl).toHaveBeenCalledWith('https://bio-verband.example/info?a=1');
    });

    it('blocks non-https schemes, credentials, and malformed hosts without calling openUrl', async () => {
        for (const bad of [
            '',
            null,
            undefined,
            'http://insecure.example/info',
            'javascript:alert(1)',
            'file:///etc/passwd',
            'https://trusted.de@evil.com/phish',
            'https://localhost/seal',
            'https://bio..example',
            'not-a-url',
        ]) {
            expect(isStrictHttpsUrl(bad)).toBe(false);
            const opened = await openStrictHttpsUrl(bad);
            expect(opened).toBe(false);
        }
        expect(openUrl).not.toHaveBeenCalled();
    });
});
