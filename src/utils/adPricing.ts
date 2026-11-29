// src/utils/adPricing.ts
import type { TFunction } from 'i18next';

/**
 * Translates canonical stored pricing labels (`"Kostenlos"` / `"Free"`) into the active UI language,
 * leaving custom pricing strings (e.g. `"15 FreeTaler"`) untouched.
 */
export function formatAdPricing(pricing: string, t: TFunction): string {
    const normalized = pricing.trim().toLowerCase();
    if (normalized === 'kostenlos' || normalized === 'free') {
        return t('marketplace.priceChipFree', 'Kostenlos');
    }
    return pricing;
}
