// src/utils/mobileBackHandler.ts

export type MobileBackHandler = () => boolean;

declare global {
    interface Window {
        __humocoHandleBack?: () => boolean;
    }
}

const backHandlers: MobileBackHandler[] = [];
let bridgeInstalled = false;

/**
 * Registers a LIFO back-button handler. Return `true` from the handler when
 * it consumed the back action (e.g., closed a modal or navigated back), or
 * `false` to fall through to the next outer handler / OS exit.
 */
export function registerBackHandler(handler: MobileBackHandler): () => void {
    backHandlers.push(handler);
    let active = true;
    return () => {
        if (!active) return;
        active = false;
        const idx = backHandlers.lastIndexOf(handler);
        if (idx >= 0) {
            backHandlers.splice(idx, 1);
        }
    };
}

/**
 * Invokes registered back handlers in LIFO order (topmost UI layer first).
 * Returns `true` if any handler handled the back navigation.
 */
export function handleMobileBack(): boolean {
    for (let i = backHandlers.length - 1; i >= 0; i -= 1) {
        if (backHandlers[i]()) {
            return true;
        }
    }
    return false;
}

export function installMobileBackBridge(): void {
    if (typeof window === 'undefined') return;
    window.__humocoHandleBack = handleMobileBack;
    if (bridgeInstalled) return;
    bridgeInstalled = true;
    window.addEventListener('humoco:mobile-back', (event: Event) => {
        if (handleMobileBack()) {
            event.preventDefault();
        }
    });
}

installMobileBackBridge();
