// src/hooks/useVoucherCreation.ts
import { useState, useEffect, useCallback, useRef } from "react";
import { standardsService } from "../services/standardsService";
import { profileService } from "../services/profileService";
import { marketService } from "../services/marketService";
import { settingsService } from "../services/settingsService";
import { contactService } from "../services/contactService";
import { logger } from "../utils/log";
import { stringifyError } from "../utils/errorHelper";
import { 
    VoucherStandardInfo, 
    VoucherStandardDefinition, 
    CreatorData, 
    CollateralData, 
    NewVoucherData,
    ExpectedL2Committee,
    LockProtectionOverviewDto,
    Contact
} from "../types";
import { normalizeGeoList } from "../utils/geoUtils";
import {
    buildCleanAddress,
    clearOptionalCreatorFields,
    createEmptyIdentity,
    fillAllFromProfile,
    prefillCreatorFromProfile,
} from "../utils/profileDisclosure";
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
    const [cosignerDids, setCosignerDids] = useState<string[]>([]);
    const [contacts, setContacts] = useState<Contact[]>([]);

    const [identity, setIdentity] = useState<CreatorData>(() => createEmptyIdentity());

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

    useEffect(() => {
        if (typeof contactService?.getContacts !== 'function') return;
        void Promise.resolve(contactService.getContacts())
            .then((list) => {
                if (isMountedRef.current && Array.isArray(list)) {
                    setContacts(list);
                }
            })
            .catch(() => {});
    }, []);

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
        setCosignerDids([]);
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

    const syncProfileIdentity = useCallback(async (isActive: () => boolean, mode: 'prefill' | 'full') => {
        try {
            const [profile, myMarket] = await Promise.all([
                profileService.getProfile(),
                typeof marketService?.getMyMarketProfile === 'function'
                    ? marketService.getMyMarketProfile().catch(() => null)
                    : Promise.resolve(null),
            ]);
            if (!isActive()) return;

            const next =
                mode === 'full'
                    ? fillAllFromProfile(profile, myMarket)
                    : prefillCreatorFromProfile(profile, myMarket);
            setIdentity(next);
            logger.info(`CreateVoucher: Profile data synchronized (${mode}).`);
        } catch (e) {
            if (!isActive()) return;
            logger.error(`Failed to load profile: ${stringifyError(e)}`);
        }
    }, []);

    const handleLoadProfile = useCallback(async () => {
        await syncProfileIdentity(() => isMountedRef.current, 'full');
    }, [syncProfileIdentity]);

    const handleClearOptionalFields = useCallback(() => {
        setIdentity((prev) =>
            clearOptionalCreatorFields(prev, standardRequiresCreatorGender(parsedStandard)),
        );
    }, [parsedStandard]);

    useEffect(() => {
        let active = true;
        void syncProfileIdentity(() => active, 'prefill');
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
        const cleanAddress = buildCleanAddress(identity.address);
        const creatorGender = standardRequiresCreatorGender(parsedStandard) ? identity.gender : "0";
        const trimOrUndef = (v?: string) => {
            const t = v?.trim();
            return t ? t : undefined;
        };
        const normalizedAmount = amount.trim().replace(',', '.');
        const normalizedCollateral = collateral.amount.trim().replace(',', '.');
        const effectiveOfflineOnly = allowOfflineOnlyOverride ?? allowOfflineOnly;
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
        const requiresCosignatures =
            !effectiveNonRedeemable &&
            (cosignerDids.length > 0 || minSigs > 0 || cleanedEntries.length > 0);
        const readyTrustedServers = (lockOverview?.servers ?? []).filter(
            (s) => s.trusted && s.status === 'ok' && Boolean(s.lockPub?.trim())
        );
        const derivedExpectedCommittee: ExpectedL2Committee | null =
            !effectiveNonRedeemable && !effectiveOfflineOnly && !requiresCosignatures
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

        return {
            validityDuration,
            nonRedeemableTestVoucher: effectiveNonRedeemable,
            nominalValue: { amount: normalizedAmount, unit: parsedStandard?.immutable.blueprint.unit || "Units" },
            collateral: { ...collateral, amount: normalizedCollateral },
            creator: {
                firstName: identity.firstName.trim(),
                lastName: identity.lastName.trim(),
                organization: trimOrUndef(identity.organization),
                community: trimOrUndef(identity.community),
                email: trimOrUndef(identity.email),
                phone: trimOrUndef(identity.phone),
                url: trimOrUndef(identity.url),
                serviceOffer: trimOrUndef(identity.serviceOffer),
                needs: trimOrUndef(identity.needs),
                pictureUrl: trimOrUndef(identity.pictureUrl),
                geo: normalizeGeoList(identity.geo),
                gender: creatorGender,
                address: cleanAddress,
            },
            layer2Anchor: null,
            allowOfflineOnly: effectiveOfflineOnly,
            expectedCommittee,
            forceReprobe: Boolean(options?.forceReprobe),
            explicitOfflineOnly: Boolean(options?.explicitOfflineOnly ?? effectiveOfflineOnly),
            ...(shouldSendRequiredSignatures
                ? { requiredSignatures: cleanedRequiredSignatures }
                : {}),
            ...(cosignerDids.length > 0 ? { cosignerDids } : {}),
        };
    }, [identity, collateral, amount, effectiveNonRedeemable, parsedStandard, validityValue, validityUnit, allowOfflineOnly, lockOverview, requiredSignatures, cosignerDids]);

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
        cosignerDids,
        contacts,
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
        setCosignerDids,
        setIdentity,
        setCollateral,
        setErrors,
        handleStandardChange,
        handleLoadProfile,
        handleClearOptionalFields,
        validate,
        prepareVoucherData,
        setIsLoading
    };
}
