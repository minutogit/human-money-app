import type { TFunction } from "i18next";
import type { LocalizedStandardText, VoucherStandardDefinition } from "../types";

/**
 * Resolves the best-matching `mutable.i18n.<lang>` entry using BCP-47 cascade:
 * exact tag (e.g. `de-AT`) -> primary subtag (`de`) -> `"en"` -> first available entry.
 */
export function resolveStandardLocale(
    standard: VoucherStandardDefinition | null | undefined,
    lang?: string | null
): LocalizedStandardText | undefined {
    const i18n = standard?.mutable?.i18n;
    if (!i18n) return undefined;

    const normalized = (lang ?? "").trim().toLowerCase();
    if (normalized) {
        if (i18n[normalized]) return i18n[normalized];
        const base = normalized.split(/[-_]/)[0];
        if (base && i18n[base]) return i18n[base];
    }

    if (i18n.en) return i18n.en;
    const firstKey = Object.keys(i18n).sort()[0];
    return firstKey ? i18n[firstKey] : undefined;
}

/**
 * Formats the localized unit label for display, falling back to `immutable.blueprint.unit`.
 */
export function formatStandardUnit(
    standard: VoucherStandardDefinition | null | undefined,
    lang?: string | null,
    isPlural = false
): string {
    if (!standard) return "";
    const localeBlock = resolveStandardLocale(standard, lang);
    if (isPlural && localeBlock?.unitPlural?.trim()) {
        return localeBlock.unitPlural;
    }
    if (localeBlock?.unitSingular?.trim()) {
        return localeBlock.unitSingular;
    }
    return standard.immutable.blueprint.unit;
}

/**
 * Returns the compact display abbreviation (`blueprint.abbreviation` if present, else `blueprint.unit`).
 */
export function formatStandardAbbreviation(
    standard: VoucherStandardDefinition | null | undefined
): string {
    if (!standard) return "";
    const abbr = standard.immutable.blueprint.abbreviation?.trim();
    return abbr && abbr.length > 0 ? abbr : standard.immutable.blueprint.unit;
}

/**
 * Replaces uninterpolated template placeholders like `{{amount}}` in standard preview/detail
 * descriptions so UI views do not expose raw Mustache tokens when no specific nominal amount is bound.
 */
export function formatStandardPreviewText(
    text: string | null | undefined,
    amountPlaceholder = '…'
): string | undefined {
    if (!text) return undefined;
    return text.replace(/\{\{\s*amount\s*\}\}/gi, amountPlaceholder);
}

/**
 * Translates standard privacyMode values (`public`, `stealth`, `flexible`) cleanly for UI display.
 */
export function translateStandardPrivacyMode(
    mode: string | null | undefined,
    t: TFunction
): string {
    const normalized = (mode ?? '').trim().toLowerCase();
    if (normalized === 'public') return t('transfer.public', 'Öffentlich');
    if (normalized === 'stealth') return t('transfer.stealth', 'Getarnt');
    if (normalized === 'flexible') return t('standards.privacyFlexible', 'Flexibel');
    return mode ?? '';
}

/**
 * Resolves a localized custom rule message with fallback to `immutable.customRules[ruleId].message`.
 */
export function resolveRuleMessage(
    standard: VoucherStandardDefinition | null | undefined,
    ruleId: string,
    lang?: string | null
): string | undefined {
    const i18n = standard?.mutable?.i18n;
    const normalized = (lang ?? "").trim().toLowerCase();
    const base = normalized.split(/[-_]/)[0];

    const candidates = [normalized, base, "en"].filter(Boolean);
    for (const tag of candidates) {
        const msg = i18n?.[tag]?.ruleMessages?.[ruleId];
        if (msg && msg.trim().length > 0) {
            return msg;
        }
    }

    const fallback = standard?.immutable?.customRules?.[ruleId]?.message;
    return fallback && fallback.trim().length > 0 ? fallback : undefined;
}

/**
 * Formats an ISO-8601 duration token (e.g. `P1Y`, `1Y`, `P10Y`, `P1Y6M`, `P30D`)
 * into localized human-readable text using existing duration unit keys.
 */
export function formatIsoDuration(raw: string, t: TFunction): string {
    const trimmed = raw.trim();
    const match = /^P?(?:(\d+)Y)?(?:(\d+)M)?(?:(\d+)D)?$/i.exec(trimmed);
    if (!match || (!match[1] && !match[2] && !match[3])) {
        return trimmed;
    }

    const parts: string[] = [];
    const pushUnit = (valStr: string | undefined, singularKey: string, singularDef: string, pluralKey: string, pluralDef: string) => {
        if (!valStr) return;
        const n = Number(valStr);
        const unitLabel = n === 1 ? t(singularKey, singularDef) : t(pluralKey, pluralDef);
        parts.push(`${n} ${unitLabel}`);
    };

    pushUnit(match[1], "voucher.basics.year", "Jahr", "voucher.basics.years", "Jahre");
    pushUnit(match[2], "voucher.basics.month", "Monat", "voucher.basics.months", "Monate");
    pushUnit(match[3], "voucher.basics.day", "Tag", "voucher.basics.days", "Tage");

    return parts.join(", ");
}

/**
 * Formats a standard's `validityDurationRange` array into a human-readable range string.
 */
export function formatValidityDurationRange(
    range: string[] | null | undefined,
    t: TFunction
): string {
    if (!range || range.length === 0) {
        return t("standards.unlimitedValidity");
    }
    const formatted = range
        .map((item) => formatIsoDuration(item, t))
        .filter((item) => item.length > 0);
    return formatted.length > 0 ? formatted.join(" – ") : t("standards.unlimitedValidity");
}
