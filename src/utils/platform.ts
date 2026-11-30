// src/utils/platform.ts

function resolveUserAgent(userAgent?: string): string {
    if (typeof userAgent === 'string') {
        return userAgent;
    }
    return typeof navigator !== 'undefined' && typeof navigator.userAgent === 'string'
        ? navigator.userAgent
        : '';
}

export function isAndroidPlatform(userAgent?: string): boolean {
    return /Android/i.test(resolveUserAgent(userAgent));
}

export function isIosPlatform(userAgent?: string): boolean {
    return /iPhone|iPad|iPod/i.test(resolveUserAgent(userAgent));
}

export function isMobilePlatform(userAgent?: string): boolean {
    return isAndroidPlatform(userAgent) || isIosPlatform(userAgent);
}
