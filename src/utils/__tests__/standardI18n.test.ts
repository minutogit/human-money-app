import { describe, expect, it } from "vitest";
import {
    formatIsoDuration,
    formatStandardAbbreviation,
    formatStandardUnit,
    formatValidityDurationRange,
    resolveRuleMessage,
    resolveStandardLocale,
} from "../standardI18n";
import type { VoucherStandardDefinition } from "../../types";

function makeStandard(overrides?: Partial<VoucherStandardDefinition>): VoucherStandardDefinition {
    return {
        immutable: {
            identity: {
                uuid: "MINUTO-V1",
                name: "Minuto",
                issuerId: "issuer:1@did:key:z123",
            },
            blueprint: {
                unit: "Minuten",
                abbreviation: "Min",
                collateralType: "personal_guarantee",
            },
            features: {
                allowPartialTransfers: true,
                balancesAreSummable: true,
                testOnly: false,
                amountDecimalPlaces: 0,
                privacyMode: "flexible",
                allowedTTypes: ["init", "transfer"],
            },
            issuance: {
                validityDurationRange: ["P1Y", "P5Y"],
                issuanceMinimumValidityDuration: "P1Y",
                additionalSignaturesRange: [2, 2],
                allowedSignatureRoles: ["guarantor"],
            },
            customRules: {
                gender_balance_male: {
                    expression: "true",
                    message: "Default custom rule fallback",
                },
            },
            ...overrides?.immutable,
        },
        mutable: {
            revision: 1,
            metadata: {
                issuerName: "Issuer",
                keywords: [],
            },
            appConfig: {
                defaultValidityDuration: "P3Y",
            },
            i18n: {
                en: {
                    description: "EN description",
                    footnote: "EN footnote",
                    unitSingular: "Minute",
                    unitPlural: "Minutes",
                    ruleMessages: {
                        gender_balance_male: "Male guarantor needed",
                    },
                },
                de: {
                    description: "DE Beschreibung",
                    footnote: "DE Fußnote",
                    unitSingular: "Minuto",
                    unitPlural: "Minutos",
                    ruleMessages: {
                        gender_balance_male: "Männlicher Bürge erforderlich",
                    },
                },
            },
            ...overrides?.mutable,
        },
    };
}

describe("standardI18n", () => {
    it("resolves BCP-47 variant, base tag, English fallback, and first available locale", () => {
        const std = makeStandard();
        expect(resolveStandardLocale(std, "de-AT")?.description).toBe("DE Beschreibung");
        expect(resolveStandardLocale(std, "de")?.description).toBe("DE Beschreibung");
        expect(resolveStandardLocale(std, "ja")?.description).toBe("EN description");

        const noEn = makeStandard({
            mutable: {
                revision: 1,
                metadata: { issuerName: "Issuer", keywords: [] },
                appConfig: {},
                i18n: {
                    fr: { description: "FR desc", ruleMessages: {} },
                    de: { description: "DE desc", ruleMessages: {} },
                },
            },
        });
        expect(resolveStandardLocale(noEn, "ja")?.description).toBe("DE desc");
    });

    it("formats localized singular/plural units and blueprint abbreviations", () => {
        const std = makeStandard();
        expect(formatStandardUnit(std, "de-AT", false)).toBe("Minuto");
        expect(formatStandardUnit(std, "de-AT", true)).toBe("Minutos");
        expect(formatStandardUnit(std, "ja", true)).toBe("Minutes");
        expect(formatStandardAbbreviation(std)).toBe("Min");

        const noAbbr = makeStandard({
            immutable: {
                ...std.immutable,
                blueprint: { unit: "Taler" },
            },
        });
        expect(formatStandardAbbreviation(noAbbr)).toBe("Taler");
    });

    it("resolves ruleMessages cascade before falling back to customRules.message", () => {
        const std = makeStandard();
        expect(resolveRuleMessage(std, "gender_balance_male", "de-AT")).toBe(
            "Männlicher Bürge erforderlich"
        );
        expect(resolveRuleMessage(std, "gender_balance_male", "ja")).toBe(
            "Male guarantor needed"
        );

        const withoutEnRuleMsg = makeStandard({
            mutable: {
                ...std.mutable,
                i18n: {
                    en: { description: "EN description", ruleMessages: {} },
                },
            },
        });
        expect(resolveRuleMessage(withoutEnRuleMsg, "gender_balance_male", "ja")).toBe(
            "Default custom rule fallback"
        );
    });

    it("formats ISO-8601 validity durations and ranges with localized units and fallbacks", () => {
        const tDe = ((key: string, defaultValue?: string) => {
            const map: Record<string, string> = {
                "voucher.basics.year": "Jahr",
                "voucher.basics.years": "Jahre",
                "voucher.basics.month": "Monat",
                "voucher.basics.months": "Monate",
                "voucher.basics.day": "Tag",
                "voucher.basics.days": "Tage",
                "standards.unlimitedValidity": "Unbegrenzt",
            };
            return map[key] ?? defaultValue ?? key;
        }) as unknown as Parameters<typeof formatIsoDuration>[1];

        expect(formatIsoDuration("P1Y", tDe)).toBe("1 Jahr");
        expect(formatIsoDuration("P10Y", tDe)).toBe("10 Jahre");
        expect(formatIsoDuration("1Y", tDe)).toBe("1 Jahr");
        expect(formatIsoDuration("P1Y6M", tDe)).toBe("1 Jahr, 6 Monate");
        expect(formatIsoDuration("P30D", tDe)).toBe("30 Tage");
        expect(formatIsoDuration("CUSTOM", tDe)).toBe("CUSTOM");

        expect(formatValidityDurationRange(["P1Y", "P10Y"], tDe)).toBe("1 Jahr – 10 Jahre");
        expect(formatValidityDurationRange(["P6M", "P30D"], tDe)).toBe("6 Monate – 30 Tage");
        expect(formatValidityDurationRange([], tDe)).toBe("Unbegrenzt");
        expect(formatValidityDurationRange(undefined, tDe)).toBe("Unbegrenzt");
    });
});
