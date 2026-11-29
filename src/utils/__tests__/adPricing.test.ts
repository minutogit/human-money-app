import { describe, it, expect } from 'vitest';
import { formatAdPricing, isFreePricingLabel } from '../adPricing';

describe('adPricing', () => {
    it.each(['Kostenlos', 'Free', 'Gratis', 'Gratuit', 'Gratuito', '  gratis  '])(
        'recognizes and localizes free-preset label %s across all supported UI languages',
        (label) => {
            expect(isFreePricingLabel(label)).toBe(true);
            const t = ((_key: string, _fallback?: string) => 'Gratuit_UI') as unknown as Parameters<
                typeof formatAdPricing
            >[1];
            expect(formatAdPricing(label, t)).toBe('Gratuit_UI');
        },
    );

    it('leaves custom non-free pricing strings untouched', () => {
        expect(isFreePricingLabel('15 FreeTaler')).toBe(false);
        const t = ((_key: string) => 'SHOULD_NOT_BE_CALLED') as unknown as Parameters<
            typeof formatAdPricing
        >[1];
        expect(formatAdPricing('15 FreeTaler', t)).toBe('15 FreeTaler');
    });
});
