// src/hooks/useVoucherCreation.ts
import { useState, useEffect, useCallback, useRef } from "react";
import { standardsService } from "../services/standardsService";
import { profileService } from "../services/profileService";
import { marketService } from "../services/marketService";
import { settingsService } from "../services/settingsService";
import { logger } from "../utils/log";
import { stringifyError } from "../utils/errorHelper";
import { 
    VoucherStandardInfo, 
    VoucherStandardDefinition, 
    CreatorData, 
    CollateralData, 
    NewVoucherData,
    ExpectedL2Committee,
    PublicProfile,
    LockProtectionOverviewDto
} from "../types";
import { normalizeGeoList } from "../utils/geoUtils";
import { APP_EVENTS, useAppEvent } from "../utils/appEvents";
import { resolveStandardLocale } from "../utils/standardI18n";

/**
 * Checks whether a parsed standard enforces non-redeemable test vouchers only.
 */
export function isTestOnlyStandard(
    parsedStandard?: VoucherStandardDefinition | null
): boolean {
    if (!parsedStandard) return false;
    if (parsedStandard.immutable?.features?.testOnly) return true;
    const rawName = parsedStandard.immutable?.identity?.name ?? "";
    return rawName.trimStart().toUpperCase().startsWith("TEST");
}

/**
 * Checks whether a voucher standard's immutable custom CEL rules require the creator's own gender.
 * Guarantor-only rules (`s.role != 'creator'`) are handled at countersignature time and return false.
 */
export function standardRequiresCreatorGender(
    parsedStandard?: VoucherStandardDefinition | null
): boolean {
    const customRules = parsedStandard?.immutable?.customRules;
    if (!customRules) return false;
    return Object.values(customRules).some((rule) => {
        const expr = rule.expression;
        if (!expr || !expr.includes("gender")) return false;
        if (expr.includes("creator.gender")) return true;
        return !/role\s*!=\s*['"]creator['"]/.test(expr);
    });
}

/**
 * Formats a concise localized one-sentence summary for a selected voucher standard.
 */
export function getStandardShortSummary(
    parsedStandard: VoucherStandardDefinition | null | undefined,
    language: string,
    amount: string,
    fallback: (name: string, unit: string) => string
): string | null {
    if (!parsedStandard) return null;
    const rawTemplate = resolveStandardLocale(parsedStandard, language)?.description;
    if (rawTemplate && rawTemplate.trim().length > 0) {
        return rawTemplate
            .replace(/\{\{amount\}\}/g, amount.trim() || "1")
            .replace(/\b1 Minuten\b/g, "1 Minute");
    }
    return fallback(
        parsedStandard.immutable.identity.name,
        parsedStandard.immutable.blueprint.unit
    );
}

function mergeProfileIntoCreatorIdentity(
    prev: CreatorData,
    profile: PublicProfile,
    serviceOffer?: string
): CreatorData {
    return {
        ...prev,
        firstName: profile.firstName || prev.firstName,
        lastName: profile.lastName || prev.lastName,
        organization: profile.organization || prev.organization,
        community: profile.community || prev.community,
        gender: profile.gender || prev.gender,
        email: profile.email || prev.email,
        phone: profile.phone || prev.phone,
        url: profile.url || prev.url,
        geo: profile.geo && profile.geo.length > 0 ? normalizeGeoList(profile.geo) : prev.geo,
        serviceOffer: serviceOffer || prev.serviceOffer,
        needs: profile.needs || prev.needs,
        pictureUrl: profile.pictureUrl || prev.pictureUrl,
        address: profile.address
            ? {
                  street: profile.address.street || prev.address.street,
                  houseNumber: profile.address.houseNumber || prev.address.houseNumber,
                  zipCode: profile.address.zipCode || prev.address.zipCode,
                  city: profile.address.city || prev.address.city,
                  country: profile.address.country || prev.address.country,
              }
            : prev.address,
    };
}

export function useVoucherCreation() {
    const [standards, setStandards] = useState<VoucherStandardInfo[]>([]);
    const [selectedStandardId, setSelectedStandardId] = useState<string>("");
    const [parsedStandard, setParsedStandard] = useState<VoucherStandardDefinition | null>(null);
    const [amount, setAmount] = useState("");
    const [validityValue, setValidityValue] = useState<number>(3);
    const [validityUnit, setValidityUnit] = useState<"Y" | "M" | "D">("Y");
    const [nonRedeemable, setNonRedeemable] = useState(true);
    const [allowOfflineOnly, setAllowOfflineOnly] = useState(false);
    const [requiredSignatures, setRequiredSignatures] = useState<Record<string, number>>({});

    const [identity, setIdentity] = useState<CreatorData>({
        firstName: "",
        lastName: "",
        address: { street: "", houseNumber: "", zipCode: "", city: "", country: "" },
        gender: "0",
        geo: [],
    });

    const [collateral, setCollateral] = useState<CollateralData>({
        amount: "",
        unit: "",
        abbreviation: "",
    });

    const [isLoading, setIsLoading] = useState(true);
    const [isParsingStandard, setIsParsingStandard] = useState(false);
    const [errors, setErrors] = useState<Record<string, boolean>>({});
    const [lockOverview, setLockOverview] = useState<LockProtectionOverviewDto | null>(null);
    const isMountedRef = useRef(true);
    const standardParseSeqRef = useRef(0);
    const overviewSeqRef = useRef(0);
    const hasAutoSelectedStandardRef = useRef(false);

    useEffect(() => {
        isMountedRef.current = true;
        return () => {
            isMountedRef.current = false;
        };
    }, []);

    const refreshLockOverview = useCallback(async () => {
        if (typeof settingsService?.getLockProtectionOverview !== 'function') return null;
        const seq = ++overviewSeqRef.current;
        try {
            const res = await settingsService.getLockProtectionOverview();
            if (!isMountedRef.current || seq !== overviewSeqRef.current || !res) return null;
            setLockOverview(res);
            return res;
        } catch {
            // Keep offline-only default if unavailable
            return null;
        }
    }, []);

    useEffect(() => {
        void refreshLockOverview();
    }, [refreshLockOverview]);

    const refreshStandards = useCallback(async () => {
        try {
            const fetchedStandards = await standardsService.getStandards();
            if (!isMountedRef.current) return;
            setStandards(fetchedStandards);
        } catch (e) {
            if (!isMountedRef.current) return;
            logger.error(`Failed to fetch standards: ${stringifyError(e)}`);
        } finally {
            if (isMountedRef.current) setIsLoading(false);
        }
    }, []);

    useEffect(() => {
        void refreshStandards();
    }, [refreshStandards]);

    useAppEvent(APP_EVENTS.STANDARDS_UPDATED, () => {
        void refreshStandards();
    });

    const handleStandardChange = useCallback(async (newId: string) => {
        const seq = ++standardParseSeqRef.current;
        setSelectedStandardId(newId);
        setParsedStandard(null);
        setRequiredSignatures({});
        setErrors(prev => ({ ...prev, standard: false, requiredSignatures: false }));

        const selectedStd = standards.find(s => s.id === newId);
        if (selectedStd) {
            setIsParsingStandard(true);
            try {
                const parsed = await standardsService.parseStandard(selectedStd.content);
                if (!isMountedRef.current || standardParseSeqRef.current !== seq) return;
                setParsedStandard(parsed);
                if (isTestOnlyStandard(parsed)) {
                    setNonRedeemable(true);
                }

                if (parsed.mutable.appConfig.defaultValidityDuration) {
                    const duration = parsed.mutable.appConfig.defaultValidityDuration;
                    const match = duration.match(/P(\d+)([YMD])/);
                    if (match) {
                        setValidityValue(parseInt(match[1], 10));
                        setValidityUnit(match[2] as "Y" | "M" | "D");
                    }
                }
            } catch (e) {
                if (!isMountedRef.current || standardParseSeqRef.current !== seq) return;
                logger.error(`Failed to parse standard: ${stringifyError(e)}`);
                setParsedStandard(null);
            } finally {
                if (isMountedRef.current && standardParseSeqRef.current === seq) {
                    setIsParsingStandard(false);
                }
            }
        } else {
            setIsParsingStandard(false);
            setParsedStandard(null);
        }
    }, [standards]);

    useEffect(() => {
        if (!hasAutoSelectedStandardRef.current && standards.length > 0 && !selectedStandardId) {
            hasAutoSelectedStandardRef.current = true;
            void handleStandardChange(standards[0].id);
        }
    }, [standards, selectedStandardId, handleStandardChange]);

    const syncProfileIdentity = useCallback(async (isActive: () => boolean) => {
        try {
            const profile = await profileService.getProfile();
            if (!isActive()) return;

            let serviceOffer = profile.serviceOffer;
            if (!serviceOffer || serviceOffer.trim() === '') {
                try {
                    const myMarket = await marketService.getMyMarketProfile();
                    if (!isActive()) return;
                    if (myMarket.skills && myMarket.skills.length > 0) {
                        serviceOffer = myMarket.skills.map(s => s.title.trim()).filter(Boolean).join(', ');
                    }
                } catch {
                    // Ignore if market profile cannot be loaded
                }
            }

            if (!isActive()) return;
            setIdentity(prev => mergeProfileIntoCreatorIdentity(prev, profile, serviceOffer));
            logger.info("CreateVoucher: Profile data synchronized.");
        } catch (e) {
            if (!isActive()) return;
            logger.error(`Failed to load profile: ${stringifyError(e)}`);
        }
    }, []);

    const handleLoadProfile = useCallback(async () => {
        await syncProfileIdentity(() => isMountedRef.current);
    }, [syncProfileIdentity]);

    useEffect(() => {
        let active = true;
        void syncProfileIdentity(() => active);
        return () => { active = false; };
    }, [syncProfileIdentity]);

    useEffect(() => {
        const parsed = Number(amount.trim().replace(',', '.'));
        if (amount.trim() && Number.isFinite(parsed) && parsed > 0) {
            setErrors(prev => prev.amount ? { ...prev, amount: false } : prev);
        }
    }, [amount]);

    useEffect(() => {
        if (identity.firstName) {
            setErrors(prev => prev.firstName ? { ...prev, firstName: false } : prev);
        }
    }, [identity.firstName]);

    useEffect(() => {
        if (identity.lastName) {
            setErrors(prev => prev.lastName ? { ...prev, lastName: false } : prev);
        }
    }, [identity.lastName]);

    useEffect(() => {
        if (!standardRequiresCreatorGender(parsedStandard) || identity.gender === "1" || identity.gender === "2") {
            setErrors(prev => prev.gender ? { ...prev, gender: false } : prev);
        }
    }, [parsedStandard, identity.gender]);

    const forcedTestOnly = isTestOnlyStandard(parsedStandard);
    const effectiveNonRedeemable = forcedTestOnly ? true : nonRedeemable;

    useEffect(() => {
        if (forcedTestOnly && !nonRedeemable) {
            setNonRedeemable(true);
        }
    }, [forcedTestOnly, nonRedeemable]);

    const hasOnlineProtection =
        (lockOverview?.readyTrustedCount ?? 0) > 0 || Boolean(lockOverview?.hasOfflineCachedAnchor);
    const requiresOfflineOnlyConfirm = !effectiveNonRedeemable && !hasOnlineProtection;

    useEffect(() => {
        if (!requiresOfflineOnlyConfirm) {
            setAllowOfflineOnly(false);
            setErrors(prev => prev.offlineOnlyConfirm ? { ...prev, offlineOnlyConfirm: false } : prev);
        }
    }, [requiresOfflineOnlyConfirm]);

    useEffect(() => {
        if (allowOfflineOnly) {
            setErrors(prev => prev.offlineOnlyConfirm ? { ...prev, offlineOnlyConfirm: false } : prev);
        }
    }, [allowOfflineOnly]);

    const validate = useCallback(() => {
        const newErrors: Record<string, boolean> = {};
        if (!selectedStandardId) newErrors.standard = true;
        const parsedAmount = Number(amount.trim().replace(',', '.'));
        if (!amount.trim() || !Number.isFinite(parsedAmount) || parsedAmount <= 0) {
            newErrors.amount = true;
        }
        if (!identity.firstName) newErrors.firstName = true;
        if (!identity.lastName) newErrors.lastName = true;
        if (standardRequiresCreatorGender(parsedStandard) && identity.gender !== "1" && identity.gender !== "2") {
            newErrors.gender = true;
        }
        if (requiresOfflineOnlyConfirm && !allowOfflineOnly) {
            newErrors.offlineOnlyConfirm = true;
        }
        const sigRange = parsedStandard?.immutable?.issuance?.additionalSignaturesRange;
        const maxSigs = sigRange?.[1] ?? 0;
        const allowedRoles = parsedStandard?.immutable?.issuance?.allowedSignatureRoles ?? [];
        const sigEntries = Object.entries(requiredSignatures).filter(([, v]) => v !== undefined);
        const hasInvalidSigEntry = sigEntries.some(
            ([role, count]) =>
                !allowedRoles.includes(role) || !Number.isInteger(count) || count < 0,
        );
        const totalReqSigs = sigEntries.reduce((acc, [, count]) => acc + (count > 0 ? count : 0), 0);
        if (hasInvalidSigEntry || (totalReqSigs > 0 && totalReqSigs > maxSigs)) {
            newErrors.requiredSignatures = true;
        }

        setErrors(newErrors);
        return newErrors;
    }, [selectedStandardId, amount, identity, parsedStandard, requiresOfflineOnlyConfirm, allowOfflineOnly, requiredSignatures]);

    const prepareVoucherData = useCallback((
        allowOfflineOnlyOverride?: boolean,
        options?: {
            forceReprobe?: boolean;
            explicitOfflineOnly?: boolean;
            expectedCommitteeOverride?: ExpectedL2Committee | null;
        }
    ): NewVoucherData => {
        const validityDuration = validityValue > 0 ? `P${validityValue}${validityUnit}` : null;
        const { street, houseNumber, zipCode, city, country } = identity.address;
        const fullAddress = `${street} ${houseNumber}, ${zipCode} ${city}, ${country}`.trim();
        const creatorGender = standardRequiresCreatorGender(parsedStandard) ? identity.gender : "0";
        const normalizedAmount = amount.trim().replace(',', '.');
        const normalizedCollateral = collateral.amount.trim().replace(',', '.');
        const effectiveOfflineOnly = allowOfflineOnlyOverride ?? allowOfflineOnly;
        const readyTrustedServers = (lockOverview?.servers ?? []).filter(
            (s) => s.trusted && s.status === 'ok' && Boolean(s.lockPub?.trim())
        );
        const derivedExpectedCommittee: ExpectedL2Committee | null =
            !effectiveNonRedeemable && !effectiveOfflineOnly
                ? lockOverview?.expectedLockPubs &&
                  lockOverview.expectedLockPubs.length > 0 &&
                  (lockOverview.expectedThreshold ?? 0) > 0 &&
                  lockOverview.expectedSource !== 'none'
                    ? {
                          lockPubs: lockOverview.expectedLockPubs,
                          threshold: lockOverview.expectedThreshold ?? 1,
                          source: lockOverview.expectedSource ?? 'live',
                      }
                    : readyTrustedServers.length === 1
                      ? {
                            lockPubs: [readyTrustedServers[0].lockPub],
                            threshold: 1,
                            source: 'live',
                        }
                      : null
                : null;
        const expectedCommittee =
            options?.expectedCommitteeOverride !== undefined
                ? options.expectedCommitteeOverride
                : derivedExpectedCommittee;

        const sigRange = parsedStandard?.immutable?.issuance?.additionalSignaturesRange;
        const minSigs = sigRange?.[0] ?? 0;
        const allowedRoles = parsedStandard?.immutable?.issuance?.allowedSignatureRoles ?? [];
        const cleanedRequiredSignatures: Record<string, number> = {};
        for (const [role, count] of Object.entries(requiredSignatures)) {
            if (allowedRoles.includes(role) && Number.isInteger(count) && count > 0) {
                cleanedRequiredSignatures[role] = count;
            }
        }
        const cleanedEntries = Object.entries(cleanedRequiredSignatures);
        const shouldSendRequiredSignatures =
            cleanedEntries.length > 0 &&
            !(
                allowedRoles.length === 1 &&
                cleanedEntries.length === 1 &&
                cleanedEntries[0][1] <= minSigs
            );

        return {
            validityDuration,
            nonRedeemableTestVoucher: effectiveNonRedeemable,
            nominalValue: { amount: normalizedAmount, unit: parsedStandard?.immutable.blueprint.unit || "Units" },
            collateral: { ...collateral, amount: normalizedCollateral },
            creator: {
                ...identity,
                geo: normalizeGeoList(identity.geo),
                gender: creatorGender,
                address: { ...identity.address, fullAddress }
            },
            layer2Anchor: null,
            allowOfflineOnly: effectiveOfflineOnly,
            expectedCommittee,
            forceReprobe: Boolean(options?.forceReprobe),
            explicitOfflineOnly: Boolean(options?.explicitOfflineOnly ?? effectiveOfflineOnly),
            ...(shouldSendRequiredSignatures
                ? { requiredSignatures: cleanedRequiredSignatures }
                : {}),
        };
    }, [identity, collateral, amount, effectiveNonRedeemable, parsedStandard, validityValue, validityUnit, allowOfflineOnly, lockOverview, requiredSignatures]);

    return {
        standards,
        selectedStandardId,
        parsedStandard,
        isParsingStandard,
        isTestOnlyLocked: forcedTestOnly,
        amount,
        validityValue,
        validityUnit,
        nonRedeemable: effectiveNonRedeemable,
        allowOfflineOnly,
        requiresOfflineOnlyConfirm,
        requiredSignatures,
        identity,
        collateral,
        isLoading,
        errors,
        lockOverview,
        refreshLockOverview,
        setAmount,
        setValidityValue,
        setValidityUnit,
        setNonRedeemable,
        setAllowOfflineOnly,
        setRequiredSignatures,
        setIdentity,
        setCollateral,
        setErrors,
        handleStandardChange,
        handleLoadProfile,
        validate,
        prepareVoucherData,
        setIsLoading
    };
}
