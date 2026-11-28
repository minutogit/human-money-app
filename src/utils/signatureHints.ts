import { TFunction } from "i18next";
import { PublicProfile, Voucher, VoucherStandardDefinition } from "../types";

/**
 * Mapping of CEL field references to human-readable display names
 * and corresponding PublicProfile properties.
 */
export const PROFILE_FIELD_MAPPINGS: Record<string, { label: string; checkFn: (profile: PublicProfile) => boolean }> = {
    'gender': {
        label: 'Gender',
        checkFn: (profile) => !!profile.gender && profile.gender.trim() !== ''
    },
    'address': {
        label: 'Address',
        checkFn: (profile) => !!profile.address && (
            !!profile.address.street?.trim() ||
            !!profile.address.city?.trim() ||
            !!profile.address.zipCode?.trim()
        )
    },
    'coordinates': {
        label: 'Coordinates',
        checkFn: (profile) => !!profile.coordinates && profile.coordinates.trim() !== ''
    },
    'geo': {
        label: 'Geo Region',
        checkFn: (profile) => Array.isArray(profile.geo) && profile.geo.length > 0
    },
    'email': {
        label: 'Email',
        checkFn: (profile) => !!profile.email && profile.email.trim() !== ''
    },
    'phone': {
        label: 'Phone',
        checkFn: (profile) => !!profile.phone && profile.phone.trim() !== ''
    },
    'organization': {
        label: 'Organization',
        checkFn: (profile) => !!profile.organization && profile.organization.trim() !== ''
    },
    'community': {
        label: 'Community',
        checkFn: (profile) => !!profile.community && profile.community.trim() !== ''
    },
    'url': {
        label: 'Website',
        checkFn: (profile) => !!profile.url && profile.url.trim() !== ''
    },
    'serviceOffer': {
        label: 'Service Offer',
        checkFn: (profile) => !!profile.serviceOffer && profile.serviceOffer.trim() !== ''
    },
    'needs': {
        label: 'Needs',
        checkFn: (profile) => !!profile.needs && profile.needs.trim() !== ''
    }
};

/**
 * Format field name to Title Case (e.g. someCustomField -> Some Custom Field)
 */
export function formatFieldName(field: string): string {
    const result = field
        .replace(/([A-Z])/g, ' $1') // insert a space before all caps
        .replace(/[_-]+/g, ' ')     // replace underscores/hyphens with spaces
        .trim();
    return result
        .split(/\s+/)
        .map(word => word.charAt(0).toUpperCase() + word.slice(1))
        .join(' ');
}

/**
 * Extracts CEL field references from a custom rule expression.
 * Uses robust string-based pattern matching to find references like:
 * - s.details.gender
 * - s.details.address
 * - has(s.details.field)
 */
function extractFieldReferences(expression: string): string[] {
    const fields: string[] = [];
    
    // Matches .details.fieldName or s.details.fieldName
    // We look for anything that follows '.details.'
    const detailsPattern = /\.details\.(\w+)/g;
    let match;
    while ((match = detailsPattern.exec(expression)) !== null) {
        const field = match[1];
        if (!fields.includes(field)) {
            fields.push(field);
        }
    }
    
    return fields;
}

/**
 * Main function to generate a profile hint based on voucher standard content.
 * 
 * @param standard - The parsed voucher standard definition
 * @param currentProfile - The user's current PublicProfile
 * @param t - The translation function
 * @returns A compact hint string describing missing profile fields, or null if no hints
 */
export function getMissingProfileHint(
    standard: VoucherStandardDefinition,
    currentProfile: PublicProfile | null,
    t: TFunction
): string | null {
    if (!currentProfile) {
        return null; // Return null instead of a message to avoid noise when no profile is loaded
    }
    
    // Collect all field references from all rules
    const allFields = new Set<string>();
    
    // Check custom rules in immutable zone
    if (standard.immutable.customRules) {
        for (const rule of Object.values(standard.immutable.customRules)) {
            const fields = extractFieldReferences(rule.expression);
            fields.forEach(f => allFields.add(f));
        }
    }
    
    // Check which fields are missing or empty in the profile
    const missingFields: string[] = [];
    for (const field of allFields) {
        const mapping = PROFILE_FIELD_MAPPINGS[field];
        let isMissing = false;
        
        if (mapping) {
            isMissing = !mapping.checkFn(currentProfile);
        } else {
            // Fallback for custom fields
            const value = (currentProfile as unknown as Record<string, unknown>)[field];
            isMissing = value === undefined || value === null || (
                typeof value === 'string' ? value.trim() === '' : !value
            );
        }
        
        if (isMissing) {
            const fallbackLabel = formatFieldName(field);
            const translatedLabel = t(`profile.field.${field}`, { defaultValue: fallbackLabel });
            missingFields.push(translatedLabel);
        }
    }
    
    if (missingFields.length === 0) {
        return null; // All required fields are present
    }
    
    // Generate a compact hint string
    const prefix = t('voucher.hint.prefix', { defaultValue: "This standard likely checks for: " });
    const andStr = t('voucher.hint.connectorAnd', { defaultValue: " and " });
    const commaStr = t('voucher.hint.connectorComma', { defaultValue: ", " });
    
    if (missingFields.length === 1) {
        return `${prefix}${missingFields[0]}`;
    } else if (missingFields.length === 2) {
        return `${prefix}${missingFields[0]}${andStr}${missingFields[1]}`;
    } else {
        const lastField = missingFields.pop();
        return `${prefix}${missingFields.join(commaStr)}${andStr}${lastField}`;
    }
}

/**
 * Localizes rule validation messages from the core/standard definitions.
 * 
 * @param message - The raw message from the core/standard definition
 * @param t - The translation function
 * @returns The localized message if a translation exists, otherwise the original message
 */
export function translateRuleMessage(message: string, t: TFunction): string {
    if (message === "According to ISO 5218, exactly one male (1) guarantor is required.") {
        return t("voucher.rule.genderBalanceMale", { defaultValue: message });
    }
    if (message === "According to ISO 5218, exactly one female (2) guarantor is required.") {
        return t("voucher.rule.genderBalanceFemale", { defaultValue: message });
    }
    return message;
}

/**
 * Localizes gentle hint messages generated dynamically by the core library.
 * 
 * @param hint - The raw gentle hint from the core
 * @param t - The translation function
 * @returns The localized gentle hint if a translation pattern matches, otherwise the original hint
 */
export function translateGentleHint(hint: string, t: TFunction): string {
    const match = hint.match(/^Note: An open rule checks for your (.+)$/);
    if (match) {
        const field = match[1]; // e.g. "gender", "first_name", "last_name", etc.
        
        // Map snake_case or standard core keywords to camelCase keys for localization lookup
        const keywordMap: Record<string, string> = {
            'gender': 'gender',
            'location': 'geo',
            'geo': 'geo',
            'coordinates': 'coordinates',
            'age': 'age',
            'first_name': 'firstName',
            'last_name': 'lastName',
            'email': 'email',
            'phone': 'phone',
            'organization': 'organization',
            'community': 'community',
            'url': 'url',
            'website': 'url',
        };
        const mappedField = keywordMap[field] || field;
        
        // Lookup the translation of the field
        const fallbackLabel = formatFieldName(mappedField);
        const fieldLabel = t(`profile.field.${mappedField}`, {
            defaultValue: t(`profile.${mappedField}`, {
                defaultValue: fallbackLabel
            })
        });
        
        return t("voucher.signRequest.openRuleCheck", {
            field: fieldLabel,
            defaultValue: `Note: An open rule checks for your ${field}`
        });
    }
    return hint;
}

export interface RoleSignatureProgressItem {
    role: string;
    label: string;
    current: number;
    required: number;
    satisfied: boolean;
}

export interface RequiredSignatureProgress {
    items: RoleSignatureProgressItem[];
    summary: string | null;
    allSatisfied: boolean;
}

export type SignatureRoleCategory = "liability" | "authorization" | "verification" | "custody" | "custom";

export interface RoleMeta {
    role: string;
    category: SignatureRoleCategory;
    carriesLiability: boolean;
    isKnown: boolean;
    descriptionKey: string;
}

const CANONICAL_ROLE_META: Record<string, RoleMeta> = {
    guarantor: {
        role: "guarantor",
        category: "liability",
        carriesLiability: true,
        isKnown: true,
        descriptionKey: "voucher.roleDesc.guarantor",
    },
    approver: {
        role: "approver",
        category: "authorization",
        carriesLiability: false,
        isKnown: true,
        descriptionKey: "voucher.roleDesc.approver",
    },
    witness: {
        role: "witness",
        category: "verification",
        carriesLiability: false,
        isKnown: true,
        descriptionKey: "voucher.roleDesc.witness",
    },
    auditor: {
        role: "auditor",
        category: "verification",
        carriesLiability: false,
        isKnown: true,
        descriptionKey: "voucher.roleDesc.auditor",
    },
    trustee: {
        role: "trustee",
        category: "custody",
        carriesLiability: false,
        isKnown: true,
        descriptionKey: "voucher.roleDesc.trustee",
    },
    notary: {
        role: "notary",
        category: "verification",
        carriesLiability: false,
        isKnown: true,
        descriptionKey: "voucher.roleDesc.notary",
    },
};

const CANONICAL_ROLE_LABEL_KEYS: Record<string, string> = {
    guarantor: "voucher.role.guarantor",
    approver: "voucher.role.approver",
    witness: "voucher.role.witness",
    auditor: "voucher.role.auditor",
    trustee: "voucher.role.trustee",
    notary: "voucher.role.notary",
};

/**
 * Returns structured semantic metadata (liability, category, explanation key)
 * for a canonical or custom co-signer role.
 */
export function getRoleMeta(role: string): RoleMeta {
    const normalized = role.trim().toLowerCase();
    return (
        CANONICAL_ROLE_META[normalized] ?? {
            role: normalized || role,
            category: "custom",
            carriesLiability: false,
            isKnown: false,
            descriptionKey: "voucher.roleCustomHint",
        }
    );
}

/**
 * Translates a signature role identifier (e.g. `guarantor`, `approver`, `witness`, `auditor`, `trustee`, `notary`).
 */
export function translateSignatureRole(role: string, t: TFunction): string {
    const normalized = role.trim().toLowerCase();
    const key = CANONICAL_ROLE_LABEL_KEYS[normalized] ?? `voucher.role.${normalized || role}`;
    return t(key, { defaultValue: formatFieldName(normalized || role) });
}

/**
 * Computes per-role signature progress for a voucher against its optional per-voucher
 * `requiredSignatures` map and standard issuance bounds.
 */
export function getRequiredSignatureProgress(
    voucher: Pick<Voucher, "signatures" | "requiredSignatures">,
    standard: VoucherStandardDefinition | null | undefined,
    t: TFunction,
): RequiredSignatureProgress {
    const nonCreatorSigs = (voucher.signatures || []).filter((s) => s.role !== "creator");
    const minRequired = standard?.immutable?.issuance?.additionalSignaturesRange?.[0] ?? 0;
    const reqEntries = Object.entries(voucher.requiredSignatures || {})
        .filter(([, count]) => typeof count === "number" && Number.isFinite(count) && count > 0)
        .sort(([a], [b]) => a.localeCompare(b));

    if (reqEntries.length > 0) {
        const items: RoleSignatureProgressItem[] = reqEntries.map(([role, required]) => {
            const current = nonCreatorSigs.filter((s) => s.role === role).length;
            return {
                role,
                label: translateSignatureRole(role, t),
                current,
                required,
                satisfied: current >= required,
            };
        });
        const totalRoleRequired = reqEntries.reduce((acc, [, c]) => acc + c, 0);
        if (minRequired > totalRoleRequired) {
            items.push({
                role: "_total",
                label: t("voucher.signaturesTotalLabel", {
                    defaultValue: "Additional signatures (total)",
                }),
                current: nonCreatorSigs.length,
                required: minRequired,
                satisfied: nonCreatorSigs.length >= minRequired,
            });
        }
        const allSatisfied = items.every((i) => i.satisfied);
        const summary =
            items.length === 1 && items[0].role === "guarantor"
                ? t("voucher.guarantorStatusCount", {
                      current: items[0].current,
                      required: items[0].required,
                  })
                : items.map((i) => `${i.label}: ${i.current} / ${i.required}`).join(", ");
        return { items, summary, allSatisfied };
    }

    const customRules = standard?.immutable?.customRules || {};
    const hasMale = Object.values(customRules).some((r) => r.expression?.includes("gender == '1'"));
    const hasFemale = Object.values(customRules).some((r) => r.expression?.includes("gender == '2'"));
    if (hasMale && hasFemale && minRequired === 2) {
        const m = nonCreatorSigs.filter((s) => s.details?.gender === "1").length;
        const f = nonCreatorSigs.filter((s) => s.details?.gender === "2").length;
        let summary: string;
        if (m >= 1 && f >= 1) summary = t("voucher.guarantorStatusBothPresent");
        else if (m >= 1) summary = t("voucher.guarantorStatusMaleDoneFemaleMissing");
        else if (f >= 1) summary = t("voucher.guarantorStatusFemaleDoneMaleMissing");
        else summary = t("voucher.guarantorStatusBothMissing");
        return { items: [], summary, allSatisfied: m >= 1 && f >= 1 };
    }

    if (minRequired > 0) {
        const allowedRoles = standard?.immutable?.issuance?.allowedSignatureRoles || [];
        const singleRole = allowedRoles.length === 1 ? allowedRoles[0] : "guarantor";
        const current = nonCreatorSigs.length;
        const satisfied = current >= minRequired;
        const label = translateSignatureRole(singleRole, t);
        const summary =
            singleRole === "guarantor"
                ? t("voucher.guarantorStatusCount", { current, required: minRequired })
                : `${current} / ${minRequired} ${label}`;
        return {
            items: [
                {
                    role: singleRole,
                    label,
                    current,
                    required: minRequired,
                    satisfied,
                },
            ],
            summary,
            allSatisfied: satisfied,
        };
    }

    return { items: [], summary: null, allSatisfied: true };
}

