// src/utils/adPricing.ts
import type { TFunction } from 'i18next';

export const FREE_PRICING_LABELS: ReadonlySet<string> = new Set([
    'kostenlos',
    'free',
    'gratis',
    'gratuit',
    'gratuito',
]);

export function isFreePricingLabel(pricing: string): boolean {
    return FREE_PRICING_LABELS.has(pricing.trim().toLowerCase());
}

/**
 * Translates localized free-preset pricing labels across all supported locales
 * into the active UI language, leaving custom pricing strings untouched.
 */
export function formatAdPricing(pricing: string, t: TFunction): string {
    if (isFreePricingLabel(pricing)) {
        return t('marketplace.priceChipFree', 'Kostenlos');
    }
    return pricing;
}
