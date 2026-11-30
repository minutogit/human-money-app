import { describe, expect, it } from 'vitest';
import { isAndroidPlatform, isIosPlatform, isMobilePlatform } from '../platform';

describe('platform detection', () => {
    it('detects Android user agents without misclassifying desktop Linux', () => {
        const androidUa =
            'Mozilla/5.0 (Linux; Android 15; Pixel 8) AppleWebKit/537.36 Chrome/131.0.0.0 Mobile Safari/537.36';
        const desktopLinuxUa =
            'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36';

        expect(isAndroidPlatform(androidUa)).toBe(true);
        expect(isIosPlatform(androidUa)).toBe(false);
        expect(isMobilePlatform(androidUa)).toBe(true);

        expect(isAndroidPlatform(desktopLinuxUa)).toBe(false);
        expect(isIosPlatform(desktopLinuxUa)).toBe(false);
        expect(isMobilePlatform(desktopLinuxUa)).toBe(false);
    });

    it('detects iOS user agents and handles empty user agents safely', () => {
        const iosUa =
            'Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148';

        expect(isIosPlatform(iosUa)).toBe(true);
        expect(isAndroidPlatform(iosUa)).toBe(false);
        expect(isMobilePlatform(iosUa)).toBe(true);

        expect(isAndroidPlatform('')).toBe(false);
        expect(isIosPlatform('')).toBe(false);
        expect(isMobilePlatform('')).toBe(false);
    });
});
