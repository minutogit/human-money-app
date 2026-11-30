import { afterEach, describe, expect, it, vi } from 'vitest';
import { handleMobileBack, registerBackHandler } from '../mobileBackHandler';

describe('mobileBackHandler', () => {
    const cleanups: Array<() => void> = [];

    afterEach(() => {
        while (cleanups.length > 0) {
            const fn = cleanups.pop();
            fn?.();
        }
    });

    it('invokes handlers in LIFO order and stops at the first handler returning true', () => {
        const callOrder: string[] = [];
        cleanups.push(
            registerBackHandler(() => {
                callOrder.push('base');
                return true;
            }),
        );
        cleanups.push(
            registerBackHandler(() => {
                callOrder.push('modal');
                return true;
            }),
        );

        expect(handleMobileBack()).toBe(true);
        expect(callOrder).toEqual(['modal']);
    });

    it('falls through to outer handler when topmost returns false, and returns false when none handle', () => {
        const outer = vi.fn(() => true);
        const innerPassThrough = vi.fn(() => false);

        const unregOuter = registerBackHandler(outer);
        const unregInner = registerBackHandler(innerPassThrough);
        cleanups.push(unregOuter, unregInner);

        expect(handleMobileBack()).toBe(true);
        expect(innerPassThrough).toHaveBeenCalledTimes(1);
        expect(outer).toHaveBeenCalledTimes(1);

        unregInner();
        unregOuter();
        // Idempotent second cleanup must not throw or corrupt stack
        unregOuter();

        expect(handleMobileBack()).toBe(false);
    });

    it('exposes window.__humocoHandleBack and prevents default on humoco:mobile-back when handled', () => {
        expect(typeof window.__humocoHandleBack).toBe('function');

        const unhandledEv = new CustomEvent('humoco:mobile-back', { cancelable: true });
        window.dispatchEvent(unhandledEv);
        expect(unhandledEv.defaultPrevented).toBe(false);

        const unreg = registerBackHandler(() => true);
        cleanups.push(unreg);

        const handledEv = new CustomEvent('humoco:mobile-back', { cancelable: true });
        window.dispatchEvent(handledEv);
        expect(handledEv.defaultPrevented).toBe(true);
        expect(window.__humocoHandleBack?.()).toBe(true);
    });
});
