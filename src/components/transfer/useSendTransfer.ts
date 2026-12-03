// src/components/transfer/useSendTransfer.ts
import { useState, useEffect, useMemo, FormEvent, useReducer, useRef, useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import { voucherService } from '../../services/voucherService';
import { settingsService } from '../../services/settingsService';
import { backupService } from '../../services/backupService';
import { marketService } from '../../services/marketService';
import { protectCommandOptions } from '../../services/commandPolicy';
import { useSession } from '../../context/SessionContext';
import { useNavigation } from '../../context/NavigationContext';
import { useVoucherSelection, parseStrictPositiveDecimal } from '../../hooks/useVoucherSelection';
import { usePrivacyDetection } from '../../hooks/usePrivacyDetection';
import { useRateLimitCooldown } from '../../hooks/useRateLimitCooldown';
import { logger } from '../../utils/log';
import { translateError, stringifyError } from '../../utils/errorHelper';
import {
    formatAmount,
    formatScaledBigInt,
    getDecimalFractionLength,
    parseDecimalToScaledBigInt,
    sumExactDecimalStrings,
} from '../../utils/format';
import { getUnsupportedPaymentRequestVersion, parseHumocoInput } from '../../utils/humocoUri';
import { isExactSameUserId } from '../../utils/userIdHelper';
import { buildStandardDefinitionsToml } from './receive/receiveImportService';
import {
    buildSendDraftKey,
    commitAndDepositTransfer,
    type ConfirmedTransferSnapshot,
    type RoundUpSummary,
    initialSendState,
    resolvePaymentRequestInput,
    sendReducer,
} from './sendTransferHelpers';
import { loadSendInitialData } from './sendTransferData';
import type { RoundUpOption } from '../../services/transferService';
import type {
    VoucherSummary,
    VoucherStandardInfo,
    Contact,
    TrustStatus,
    AppConfigDto,
    AssetClassSummary,
    VoucherStandardDefinition,
} from '../../types';

export interface RoundUpAnchor {
    contextKey: string;
    baseTarget: string;
    options: RoundUpOption[];
}

export type { RoundUpSummary };

function decimalsEqual(a: string, b: string): boolean {
    const scale = Math.max(getDecimalFractionLength(a, false), getDecimalFractionLength(b, false));
    const sa = parseDecimalToScaledBigInt(a, scale);
    const sb = parseDecimalToScaledBigInt(b, scale);
    return sa !== null && sb !== null && sa === sb;
}

export interface UseSendTransferParams {
    initialRecipientId?: string;
    initialVoucherId?: string;
    initialNote?: string;
    initialPaymentUri?: string;
    initialRecipientGeo?: string[];
    initialEphemeralWotList?: string;
}

function getVoucherStatusName(v: VoucherSummary): string {
    return typeof v.status === 'string' ? v.status : Object.keys(v.status)[0] || '';
}

function trimCanonicalDecimal(value: string): string {
    if (!value.includes('.')) return value;
    return value.replace(/(\.\d*?[1-9])0+$/, '$1').replace(/\.0+$/, '');
}

function computeMaxAvailableForClass(
    vouchers: VoucherSummary[],
    standardUuid: string | null,
    isTest: boolean | null,
    precision: number,
): { exact: string; scaled: bigint; scale: number } | null {
    const active = vouchers.filter((v) => {
        if (getVoucherStatusName(v).toLowerCase() !== 'active') return false;
        if (standardUuid && v.voucherStandardUuid !== standardUuid) return false;
        return true;
    });
    if (active.length === 0) return null;

    const effectiveIsTest =
        isTest !== null
            ? Boolean(isTest)
            : active.some((v) => !v.isTestVoucher)
              ? false
              : Boolean(active[0]?.isTestVoucher);

    const matching = active.filter((v) => Boolean(v.isTestVoucher) === effectiveIsTest);
    if (matching.length === 0) return null;

    const sum = sumExactDecimalStrings(matching.map((v) => v.currentAmount));
    const sumScaled = parseDecimalToScaledBigInt(sum.exact, sum.scale) ?? 0n;
    const capScale = Math.max(0, precision);
    let cappedScaled = sumScaled;
    if (sum.scale > capScale) {
        cappedScaled = sumScaled / 10n ** BigInt(sum.scale - capScale);
    } else if (sum.scale < capScale) {
        cappedScaled = sumScaled * 10n ** BigInt(capScale - sum.scale);
    }
    if (cappedScaled <= 0n) return null;

    return {
        exact: trimCanonicalDecimal(formatScaledBigInt(cappedScaled, capScale)),
        scaled: cappedScaled,
        scale: capScale,
    };
}

function clampTargetAmountToBalance(
    rawAmount: string,
    maxAvailable: { exact: string; scaled: bigint; scale: number } | null,
): string {
    if (!maxAvailable || !rawAmount.trim()) return rawAmount;
    const normalized = rawAmount.trim().replace(',', '.');
    if (!/^\d+(?:\.\d+)?$/.test(normalized)) return rawAmount;
    const inputFrac = getDecimalFractionLength(normalized, false);
    const cmpScale = Math.max(maxAvailable.scale, inputFrac);
    const inputScaled = parseDecimalToScaledBigInt(normalized, cmpScale);
    if (inputScaled === null) return rawAmount;
    const maxAtCmpScale =
        cmpScale > maxAvailable.scale
            ? maxAvailable.scaled * 10n ** BigInt(cmpScale - maxAvailable.scale)
            : maxAvailable.scaled;
    return inputScaled > maxAtCmpScale ? maxAvailable.exact : rawAmount;
}

export function useSendTransfer({
    initialRecipientId,
    initialVoucherId,
    initialNote,
    initialPaymentUri,
    initialRecipientGeo,
    initialEphemeralWotList,
}: UseSendTransferParams = {}) {
    const { t } = useTranslation();
    const { protectAction, profileName } = useSession();
    const { navigate, goBack } = useNavigation();
    const { checkAndTriggerCooldown } = useRateLimitCooldown({ trackCountdown: false });

    const [state, dispatch] = useReducer(sendReducer, initialSendState);
    const [paymentRequestSuccessMsg, setPaymentRequestSuccessMsg] = useState<string | null>(null);
    const [isDataLoaded, setIsDataLoaded] = useState(false);
    const [isEditingSender, setIsEditingSender] = useState(false);

    const appliedInitialUriRef = useRef<string | null>(null);
    const preserveInitialVoucherRef = useRef<boolean>(Boolean(initialVoucherId));
    const paymentSuccessTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
    const reputationSeqRef = useRef(0);
    const autoSelectSeqRef = useRef(0);
    const recipientGenRef = useRef(0);
    const prevProfileRef = useRef(profileName);
    const isMountedRef = useRef(true);

    const [availableVouchers, setAvailableVouchers] = useState<VoucherSummary[]>([]);
    const [voucherStandards, setVoucherStandards] = useState<VoucherStandardInfo[]>([]);
    const [activeAssetClasses, setActiveAssetClasses] = useState<AssetClassSummary[]>([]);
    const [ownUserId, setOwnUserId] = useState('');
    const [trustStatus, setTrustStatus] = useState<TrustStatus>('clean');
    const [appConfig, setAppConfig] = useState<AppConfigDto | null>(null);
    const [contacts, setContacts] = useState<Contact[]>([]);
    const [standardIdToUuidMap, setStandardIdToUuidMap] = useState<Map<string, string>>(new Map());
    const [uuidToPrecisionMap, setUuidToPrecisionMap] = useState<Map<string, number>>(new Map());
    const [standardsDict, setStandardsDict] = useState<Record<string, VoucherStandardDefinition>>({});
    const [isReconcilingL2, setIsReconcilingL2] = useState(false);
    const [clampedHint, setClampedHint] = useState<string | null>(null);
    const [hasPublishedCard, setHasPublishedCard] = useState(false);
    const [sendCardOverride, setSendCardOverride] = useState<boolean | null>(null);
    const [selectionMode, setSelectionMode] = useState<'auto' | 'manual'>(() =>
        initialVoucherId ? 'manual' : 'auto',
    );
    const [isResolvingCard, setIsResolvingCard] = useState(false);
    const [confirmedSnapshot, setConfirmedSnapshot] = useState<ConfirmedTransferSnapshot | null>(null);
    const [recipientGeo, setRecipientGeo] = useState<string[]>(() => initialRecipientGeo ?? []);
    const [ephemeralWotList, setEphemeralWotList] = useState<string | null>(
        () => initialEphemeralWotList ?? null,
    );
    const [courtesyRedeemMeta, setCourtesyRedeemMeta] = useState<{
        localInstanceId: string;
        expiredDays: number;
        pastL2Retention: boolean;
        creatorId: string;
        fullAmount: string;
    } | null>(null);
    const [roundUpAnchor, setRoundUpAnchor] = useState<RoundUpAnchor | null>(null);
    const skipNextDebounceRef = useRef(false);

    const {
        selectedMap,
        toggleVoucher,
        selectSingleVoucher,
        setVoucherAmount,
        selectAmount,
        clearSelection,
        invalidatePreview,
        previewRevision,
        resolvedDraftKey,
        selectionStats,
        currentPlan,
        autoSelectGravitational,
    } = useVoucherSelection(availableVouchers);

    const selectedStandardUuid = useMemo(
        () =>
            state.selectedStandardId
                ? standardIdToUuidMap.get(state.selectedStandardId) || state.selectedStandardId
                : null,
        [state.selectedStandardId, standardIdToUuidMap],
    );

    const roundUpContextKey = useMemo(
        () =>
            JSON.stringify([
                state.recipientId.trim(),
                selectedStandardUuid ?? '',
                state.selectedIsTest,
                recipientGeo,
                Boolean(ephemeralWotList),
            ]),
        [
            state.recipientId,
            selectedStandardUuid,
            state.selectedIsTest,
            recipientGeo,
            ephemeralWotList,
        ],
    );

    const activeRoundUpAnchor = useMemo(
        () =>
            roundUpAnchor &&
            roundUpAnchor.contextKey === roundUpContextKey &&
            selectionMode === 'auto' &&
            !courtesyRedeemMeta
                ? roundUpAnchor
                : null,
        [roundUpAnchor, roundUpContextKey, selectionMode, courtesyRedeemMeta],
    );

    const activeRoundUpSummary = useMemo<RoundUpSummary | null>(() => {
        if (!activeRoundUpAnchor) return null;
        const matched = activeRoundUpAnchor.options.find((opt) =>
            decimalsEqual(opt.amount, state.targetAmountStr),
        );
        if (!matched) return null;
        return {
            baseAmount: activeRoundUpAnchor.baseTarget,
            delta: matched.delta,
            amount: matched.amount,
        };
    }, [activeRoundUpAnchor, state.targetAmountStr]);

    const maxAvailableForSelectedClass = useMemo(() => {
        const effUuid =
            selectedStandardUuid ??
            (activeAssetClasses.find((c) => !c.isTestVoucher) || activeAssetClasses[0])?.standardUuid ??
            null;
        const effIsTest =
            state.selectedStandardId !== null
                ? state.selectedIsTest
                : (activeAssetClasses.find((c) => !c.isTestVoucher) || activeAssetClasses[0])?.isTestVoucher ?? null;
        const precision = effUuid ? (uuidToPrecisionMap.get(effUuid) ?? 4) : 4;
        return computeMaxAvailableForClass(availableVouchers, effUuid, effIsTest, precision);
    }, [
        availableVouchers,
        selectedStandardUuid,
        state.selectedStandardId,
        state.selectedIsTest,
        activeAssetClasses,
        uuidToPrecisionMap,
    ]);

    const currentDraftKey = useMemo(
        () =>
            buildSendDraftKey({
                recipientId: state.recipientId,
                targetAmountStr: state.targetAmountStr,
                standardUuid: selectedStandardUuid,
                isTest: state.selectedIsTest,
                recipientGeo,
                hasEphemeralWot: Boolean(ephemeralWotList),
            }),
        [
            state.recipientId,
            state.targetAmountStr,
            selectedStandardUuid,
            state.selectedIsTest,
            recipientGeo,
            ephemeralWotList,
        ],
    );

    const standardDefinitionsToml = useMemo(
        () => buildStandardDefinitionsToml(voucherStandards),
        [voucherStandards],
    );

    const selectedPrecision = useMemo(() => {
        if (selectedStandardUuid) {
            return uuidToPrecisionMap.get(selectedStandardUuid) ?? 4;
        }
        const fallback = activeAssetClasses.find((c) => !c.isTestVoucher) || activeAssetClasses[0];
        return fallback ? (uuidToPrecisionMap.get(fallback.standardUuid) ?? 4) : 4;
    }, [selectedStandardUuid, activeAssetClasses, uuidToPrecisionMap]);

    const parsedTargetAmount =
        parseStrictPositiveDecimal(state.targetAmountStr, selectedPrecision)?.value ?? NaN;
    const precisionHint = useMemo(() => {
        const trimmed = state.targetAmountStr.trim();
        if (!trimmed) return null;
        if (
            parseStrictPositiveDecimal(trimmed) &&
            !parseStrictPositiveDecimal(trimmed, selectedPrecision)
        ) {
            return t('transfer.tooManyDecimalsHint', {
                precision: selectedPrecision,
                defaultValue: 'Maximal {{precision}} Nachkommastelle(n) für diese Währung möglich.',
            });
        }
        return null;
    }, [state.targetAmountStr, selectedPrecision, t]);

    const isPreviewPending =
        isResolvingCard ||
        (selectionMode === 'auto' &&
            !preserveInitialVoucherRef.current &&
            !isNaN(parsedTargetAmount) &&
            parsedTargetAmount > 0 &&
            Boolean(selectedStandardUuid) &&
            resolvedDraftKey !== currentDraftKey);

    const detectedPrivacy = usePrivacyDetection(
        Array.from(selectedMap.keys()),
        availableVouchers,
        standardsDict,
    );

    useEffect(() => {
        isMountedRef.current = true;
        return () => {
            isMountedRef.current = false;
            if (paymentSuccessTimerRef.current) {
                clearTimeout(paymentSuccessTimerRef.current);
                paymentSuccessTimerRef.current = null;
            }
        };
    }, []);

    useEffect(() => {
        preserveInitialVoucherRef.current = Boolean(initialVoucherId);
        if (initialVoucherId) {
            setSelectionMode('manual');
        }
    }, [initialVoucherId]);

    useEffect(() => {
        if (prevProfileRef.current === profileName) return;
        prevProfileRef.current = profileName;
        autoSelectSeqRef.current += 1;
        reputationSeqRef.current += 1;
        recipientGenRef.current += 1;
        appliedInitialUriRef.current = null;
        preserveInitialVoucherRef.current = Boolean(initialVoucherId);
        setSelectionMode(initialVoucherId ? 'manual' : 'auto');
        setIsResolvingCard(false);
        setConfirmedSnapshot(null);
        clearSelection();
        dispatch({ type: 'RESET', recipientId: initialRecipientId, notes: initialNote });
        setSendCardOverride(null);
        setTrustStatus('clean');
        setPaymentRequestSuccessMsg(null);
        setRoundUpAnchor(null);
        setIsDataLoaded(false);
    }, [profileName, initialRecipientId, initialNote, initialVoucherId, clearSelection]);

    useEffect(() => {
        if (initialRecipientId) dispatch({ type: 'SET_RECIPIENT', id: initialRecipientId });
        if (initialNote) dispatch({ type: 'SET_NOTES', notes: initialNote });
    }, [initialRecipientId, initialNote]);

    useEffect(() => {
        void settingsService.prewarmL2Checkout?.().catch(() => undefined);
    }, []);

    useEffect(() => {
        let active = true;
        loadSendInitialData(initialVoucherId)
            .then((loaded) => {
                if (!active) return;
                setCourtesyRedeemMeta(loaded.courtesyRedeemMeta ?? null);
                setHasPublishedCard(loaded.hasPublishedCard);
                dispatch({ type: 'SET_SENDER_NAME', name: loaded.defaultSenderName });
                setStandardsDict(loaded.standardsDict);
                setStandardIdToUuidMap(loaded.standardIdToUuidMap);
                setUuidToPrecisionMap(loaded.uuidToPrecisionMap);
                setAvailableVouchers(loaded.availableVouchers);
                setVoucherStandards(loaded.voucherStandards);
                setOwnUserId(loaded.ownUserId);
                setAppConfig(loaded.appConfig);
                setContacts(loaded.contacts);
                setActiveAssetClasses(loaded.activeAssetClasses);

                if (initialVoucherId) {
                    const target = loaded.availableVouchers.find(
                        (v) => v.localInstanceId === initialVoucherId,
                    );
                    if (target) {
                        const stdId =
                            [...loaded.standardIdToUuidMap.entries()].find(
                                ([, u]) => u === target.voucherStandardUuid,
                            )?.[0] || target.voucherStandardUuid;
                        dispatch({ type: 'SET_STANDARD', id: stdId, isTest: target.isTestVoucher });
                        dispatch({ type: 'SET_TARGET_AMOUNT', amount: target.currentAmount });
                        selectSingleVoucher(target.localInstanceId, target.currentAmount);
                    }
                } else if (loaded.activeAssetClasses.length > 0) {
                    const firstClass =
                        loaded.activeAssetClasses.find((c) => !c.isTestVoucher) ||
                        loaded.activeAssetClasses[0];
                    const stdId =
                        [...loaded.standardIdToUuidMap.entries()].find(
                            ([, u]) => u === firstClass.standardUuid,
                        )?.[0] || firstClass.standardUuid;
                    dispatch({
                        type: 'SET_STANDARD',
                        id: stdId,
                        isTest: firstClass.isTestVoucher,
                        preserveAmount: true,
                    });
                }
                setIsDataLoaded(true);
            })
            .catch((e) => {
                if (!active) return;
                logger.error(`Failed to fetch data for SendView: ${stringifyError(e)}`);
                dispatch({ type: 'SET_FEEDBACK', msg: `Error: ${translateError(e, t)}` });
            });
        return () => {
            active = false;
        };
    }, [profileName, t, initialVoucherId, selectSingleVoucher]);

    useEffect(() => {
        if (detectedPrivacy === 'stealth') dispatch({ type: 'SET_PRIVACY', mode: 'stealth' });
        else if (detectedPrivacy === 'public') dispatch({ type: 'SET_PRIVACY', mode: 'public' });
        else if (detectedPrivacy === 'flexible' && state.privacyMode === null && appConfig) {
            const privacyDefault = appConfig.securityPolicy.privacyDefault;
            const defaultMode =
                privacyDefault === 'stealth'
                    ? 'stealth'
                    : privacyDefault === 'public'
                      ? 'public'
                      : null;
            dispatch({ type: 'SET_PRIVACY', mode: defaultMode });
        }
    }, [detectedPrivacy, appConfig, state.privacyMode]);

    useEffect(() => {
        const seq = ++reputationSeqRef.current;
        let active = true;
        setTrustStatus('clean');
        if (state.recipientId.length < 10) {
            return;
        }
        const timer = setTimeout(async () => {
            try {
                const status = await voucherService.checkReputation(state.recipientId);
                if (active && seq === reputationSeqRef.current) setTrustStatus(status);
            } catch (e) {
                logger.error(`Reputation check failed: ${stringifyError(e)}`);
            }
        }, 500);
        return () => {
            active = false;
            clearTimeout(timer);
        };
    }, [state.recipientId]);

    const filteredVouchers = useMemo(() => {
        if (!state.selectedStandardId) return availableVouchers;
        const selectedUuid = standardIdToUuidMap.get(state.selectedStandardId) || state.selectedStandardId;
        if (!selectedUuid) return [];
        return availableVouchers.filter(
            (v) => v.voucherStandardUuid === selectedUuid && (state.selectedIsTest === null || v.isTestVoucher === state.selectedIsTest),
        );
    }, [availableVouchers, state.selectedStandardId, state.selectedIsTest, standardIdToUuidMap]);

    useEffect(() => {
        if (
            selectionMode === 'manual' ||
            preserveInitialVoucherRef.current ||
            isResolvingCard
        ) {
            return;
        }
        const seq = ++autoSelectSeqRef.current;
        let active = true;
        const voucher = filteredVouchers[0];
        const precision = voucher ? (uuidToPrecisionMap.get(voucher.voucherStandardUuid) ?? 4) : 4;
        const parsedAmount = parseStrictPositiveDecimal(state.targetAmountStr, precision);
        if (!parsedAmount || !state.selectedStandardId) {
            if (state.targetAmountStr.trim()) {
                clearSelection();
                setConfirmedSnapshot(null);
            }
            return;
        }
        const amountStr = parsedAmount.normalized;
        const standardUuid = standardIdToUuidMap.get(state.selectedStandardId) || state.selectedStandardId;
        if (!standardUuid) return;
        const draftKey = buildSendDraftKey({
            recipientId: state.recipientId,
            targetAmountStr: state.targetAmountStr,
            standardUuid,
            isTest: state.selectedIsTest,
            recipientGeo,
            hasEphemeralWot: Boolean(ephemeralWotList),
        });
        const runAutoSelect = () => {
            if (!active || seq !== autoSelectSeqRef.current) return;
            autoSelectGravitational(
                amountStr,
                state.recipientId.trim(),
                standardUuid,
                precision,
                state.selectedIsTest,
                draftKey,
                {
                    recipientGeo,
                    ephemeralWotList,
                    standardDefinitionsToml,
                },
            ).catch((e) => {
                if (!active || seq !== autoSelectSeqRef.current) return;
                logger.error(`Gravitational auto-select failed: ${stringifyError(e)}`);
                clearSelection();
                setConfirmedSnapshot(null);
                const translated = translateError(e, t);
                const hasOffenderInClass = filteredVouchers.some((v) => v.trust?.blockedByOffender);
                dispatch({
                    type: 'SET_FEEDBACK',
                    msg: hasOffenderInClass
                        ? t('transfer.offenderSkippedAutoSelectHint', {
                              error: translated,
                              defaultValue:
                                  '{{error}} Gutscheine von gemeldeten Ausstellern werden bei der automatischen Auswahl übersprungen. Gültige aktive Zweige können über „Bestimmte Gutscheine auswählen“ manuell gesendet werden.',
                          })
                        : translated,
                });
            });
        };
        if (skipNextDebounceRef.current) {
            skipNextDebounceRef.current = false;
            runAutoSelect();
            return () => {
                active = false;
            };
        }
        const timer = setTimeout(runAutoSelect, 400);
        return () => {
            active = false;
            clearTimeout(timer);
        };
    }, [
        selectionMode,
        isResolvingCard,
        state.targetAmountStr,
        state.recipientId,
        state.selectedStandardId,
        state.selectedIsTest,
        filteredVouchers,
        standardIdToUuidMap,
        uuidToPrecisionMap,
        recipientGeo,
        ephemeralWotList,
        standardDefinitionsToml,
        previewRevision,
        autoSelectGravitational,
        clearSelection,
        t,
    ]);

    const setRecipient = useCallback(
        (id: string) => {
            recipientGenRef.current += 1;
            setIsResolvingCard(false);
            setConfirmedSnapshot(null);
            setRoundUpAnchor(null);
            setRecipientGeo([]);
            setEphemeralWotList(null);
            if (selectionMode === 'auto') {
                autoSelectSeqRef.current += 1;
                invalidatePreview();
            }
            dispatch({ type: 'SET_RECIPIENT', id });
        },
        [selectionMode, invalidatePreview],
    );

    const clearRecipient = useCallback(() => {
        setRecipient('');
    }, [setRecipient]);

    const handleTargetAmountChange = (valStr: string) => {
        if (courtesyRedeemMeta) {
            setConfirmedSnapshot(null);
            dispatch({ type: 'SET_FEEDBACK', msg: '' });
            dispatch({ type: 'SET_TARGET_AMOUNT', amount: valStr });
            selectSingleVoucher(
                courtesyRedeemMeta.localInstanceId,
                valStr.trim().replace(',', '.') || '0',
            );
            return;
        }
        preserveInitialVoucherRef.current = false;
        autoSelectSeqRef.current += 1;
        setSelectionMode('auto');
        setConfirmedSnapshot(null);
        setRoundUpAnchor(null);
        invalidatePreview();

        let effectiveStdId = state.selectedStandardId;
        let effectiveIsTest = state.selectedIsTest;

        if (!effectiveStdId && activeAssetClasses.length > 0) {
            const preferred = activeAssetClasses.find((c) => !c.isTestVoucher) || activeAssetClasses[0];
            effectiveStdId = [...standardIdToUuidMap.entries()].find(([, u]) => u === preferred.standardUuid)?.[0] || preferred.standardUuid;
            effectiveIsTest = preferred.isTestVoucher;
            dispatch({ type: 'SET_STANDARD', id: effectiveStdId, isTest: effectiveIsTest, preserveAmount: true });
        }

        const effUuid = effectiveStdId ? standardIdToUuidMap.get(effectiveStdId) || effectiveStdId : null;
        const previewPrecision = effUuid ? (uuidToPrecisionMap.get(effUuid) ?? 4) : 4;
        const maxAvail = computeMaxAvailableForClass(
            availableVouchers,
            effUuid,
            effectiveIsTest,
            previewPrecision,
        );
        const effectiveValStr = clampTargetAmountToBalance(valStr, maxAvail);
        if (maxAvail && effectiveValStr !== valStr) {
            setClampedHint(
                t('transfer.amountClampedHint', {
                    max: maxAvail.exact,
                    defaultValue: 'Betrag auf das verfügbare Guthaben ({{max}}) begrenzt.',
                }),
            );
        } else {
            setClampedHint(null);
        }

        dispatch({ type: 'SET_TARGET_AMOUNT', amount: effectiveValStr });
        const parsedPreview = parseStrictPositiveDecimal(effectiveValStr, previewPrecision);
        if (!parsedPreview) {
            clearSelection();
            return;
        }

        if (state.recipientId.trim().length < 10) {
            const match = availableVouchers.find(
                (v) => (!effUuid || v.voucherStandardUuid === effUuid) && (effectiveIsTest === null || v.isTestVoucher === effectiveIsTest),
            );
            if (match) {
                const nextDraftKey = buildSendDraftKey({
                    recipientId: state.recipientId,
                    targetAmountStr: effectiveValStr,
                    standardUuid: effUuid,
                    isTest: effectiveIsTest,
                });
                selectAmount(
                    parsedPreview.value,
                    match.displayCurrency,
                    uuidToPrecisionMap.get(match.voucherStandardUuid) ?? 4,
                    effectiveIsTest,
                    effUuid,
                    nextDraftKey,
                );
            }
        }
    };

    const applyPaymentRequest = useCallback(
        (rawText: string): boolean => {
            const unsupportedVer = getUnsupportedPaymentRequestVersion(rawText);
            if (unsupportedVer !== null) {
                dispatch({
                    type: 'SET_FEEDBACK',
                    msg: t('error.storage.unsupportedFutureFormat', {
                        component: 'humoco://pay',
                        found: unsupportedVer,
                        maxSupported: 1,
                    }),
                });
                return false;
            }
            const res = resolvePaymentRequestInput(rawText, standardIdToUuidMap, voucherStandards, state.selectedStandardId);
            if (!res.matched || !res.to) return false;
            recipientGenRef.current += 1;
            setIsResolvingCard(false);
            preserveInitialVoucherRef.current = false;
            autoSelectSeqRef.current += 1;
            setSelectionMode('auto');
            setConfirmedSnapshot(null);
            setRoundUpAnchor(null);
            invalidatePreview();
            dispatch({ type: 'SET_FEEDBACK', msg: '' });
            dispatch({ type: 'SET_RECIPIENT', id: res.to });
            dispatch({ type: 'SET_NOTES', notes: res.note ?? '' });
            setRecipientGeo(res.geo ?? []);
            if (rawText.trim() !== initialPaymentUri?.trim()) {
                setEphemeralWotList(null);
            }
            if (res.missingStandardName) {
                clearSelection();
                dispatch({ type: 'SET_TARGET_AMOUNT', amount: '' });
                setPaymentRequestSuccessMsg(null);
                dispatch({ type: 'SET_FEEDBACK', msg: t('transfer.paymentRequestStandardMissing', { name: res.missingStandardName }) });
                return true;
            }
            const nextIsTest =
                res.standardId !== undefined
                    ? (res.isTest ?? (res.standardId ? false : null))
                    : state.selectedIsTest;
            if (res.standardId !== undefined) {
                if (res.standardId !== state.selectedStandardId || nextIsTest !== state.selectedIsTest) {
                    clearSelection();
                }
                dispatch({ type: 'SET_STANDARD', id: res.standardId, isTest: nextIsTest, preserveAmount: Boolean(res.amount) });
            }
            const requestAmount = res.amount || '';
            dispatch({ type: 'SET_TARGET_AMOUNT', amount: requestAmount });
            if (!requestAmount) {
                clearSelection();
            }
            if (paymentSuccessTimerRef.current) {
                clearTimeout(paymentSuccessTimerRef.current);
            }
            setPaymentRequestSuccessMsg(t('transfer.paymentRequestApplied'));
            paymentSuccessTimerRef.current = setTimeout(() => {
                paymentSuccessTimerRef.current = null;
                setPaymentRequestSuccessMsg(null);
            }, 3500);
            return true;
        },
        [initialPaymentUri, standardIdToUuidMap, voucherStandards, state.selectedStandardId, state.selectedIsTest, clearSelection, invalidatePreview, t],
    );

    useEffect(() => {
        if (!isDataLoaded || !initialPaymentUri || appliedInitialUriRef.current === initialPaymentUri) return;
        appliedInitialUriRef.current = initialPaymentUri;
        applyPaymentRequest(initialPaymentUri);
    }, [isDataLoaded, initialPaymentUri, applyPaymentRequest]);

    const handleApplyRawCode = async (rawText: string): Promise<boolean> => {
        const trimmed = rawText.trim();
        if (!trimmed) {
            dispatch({ type: 'SET_FEEDBACK', msg: t('transfer.emptyClipboard') });
            return false;
        }
        const unsupportedPayVer = getUnsupportedPaymentRequestVersion(trimmed);
        if (unsupportedPayVer !== null) {
            dispatch({
                type: 'SET_FEEDBACK',
                msg: t('error.storage.unsupportedFutureFormat', {
                    component: 'humoco://pay',
                    found: unsupportedPayVer,
                    maxSupported: 1,
                }),
            });
            return false;
        }
        const parsed = parseHumocoInput(trimmed);
        if (parsed?.kind === 'payment') {
            const ok = applyPaymentRequest(trimmed);
            if (!ok) dispatch({ type: 'SET_FEEDBACK', msg: t('transfer.invalidPaymentRequest') });
            return ok;
        }
        if (parsed?.kind === 'contact') {
            dispatch({ type: 'SET_FEEDBACK', msg: '' });
            setRecipient(parsed.contact.did);
            return true;
        }
        if (parsed?.kind === 'card') {
            const gen = ++recipientGenRef.current;
            setConfirmedSnapshot(null);
            setRoundUpAnchor(null);
            setIsResolvingCard(true);
            if (selectionMode === 'auto') {
                autoSelectSeqRef.current += 1;
                invalidatePreview();
            }
            try {
                const resolved = await marketService.resolveCardRecipient(parsed.payload);
                if (!isMountedRef.current || gen !== recipientGenRef.current) {
                    return false;
                }
                dispatch({ type: 'SET_FEEDBACK', msg: '' });
                dispatch({ type: 'SET_RECIPIENT', id: resolved.recipientId });
                return true;
            } catch (e) {
                if (!isMountedRef.current || gen !== recipientGenRef.current) {
                    return false;
                }
                dispatch({ type: 'SET_RECIPIENT', id: '' });
                clearSelection();
                setConfirmedSnapshot(null);
                dispatch({ type: 'SET_FEEDBACK', msg: translateError(e, t) });
                return false;
            } finally {
                if (isMountedRef.current && gen === recipientGenRef.current) {
                    setIsResolvingCard(false);
                }
            }
        }
        if (parsed?.kind === 'did') {
            dispatch({ type: 'SET_FEEDBACK', msg: '' });
            setRecipient(parsed.did);
            return true;
        }
        dispatch({ type: 'SET_FEEDBACK', msg: t('transfer.invalidPaymentRequest') });
        return false;
    };

    const alertKind = appConfig?.lifecycle.walletSyncAlert?.kind;
    const isSpendBlocked = Boolean(
        appConfig?.lifecycle.pendingRestoreL2Reconciliation ||
            alertKind === 'stale_local_backup' ||
            alertKind === 'fork_detected',
    );

    const handlePrepareTransfer = (e: FormEvent) => {
        e.preventDefault();
        if (isPreviewPending || isResolvingCard) {
            return;
        }
        if (isSpendBlocked) {
            const blockedMsg =
                alertKind === 'fork_detected' || alertKind === 'stale_local_backup'
                    ? t(
                          'transfer.pendingL2ReconciliationStaleDesc',
                          'Auf einem Sync-Dienst wurde ein neuerer oder abweichender Profilstand erkannt. Das Ausgeben von Gutscheinen ist gesperrt, bis du entweder die neuere Sicherung einspielst oder einen Online-Sicherheitsabgleich durchführst.',
                      )
                    : t(
                          'transfer.pendingL2ReconciliationBlocked',
                          'Ausgaben sind vorübergehend gesperrt, bis der Online-Sicherheitsabgleich durchgeführt wurde.',
                      );
            dispatch({ type: 'SET_FEEDBACK', msg: blockedMsg });
            return;
        }
        if (!state.recipientId) {
            dispatch({ type: 'SET_RECIPIENT_ERROR', value: true });
            (document.getElementById('recipientId') || document.querySelector<HTMLElement>('[data-testid="recipient-search-input"]'))?.scrollIntoView?.({ behavior: 'smooth', block: 'center' });
            return;
        }
        if (ownUserId && isExactSameUserId(state.recipientId, ownUserId)) {
            dispatch({
                type: 'SET_FEEDBACK',
                msg: t(
                    'error.transfer.selfTransferNotAllowed',
                    'Übertragungen an genau deine eigene Benutzer-ID sind nicht erlaubt.',
                ),
            });
            return;
        }
        if (courtesyRedeemMeta && !isExactSameUserId(state.recipientId, courtesyRedeemMeta.creatorId)) {
            dispatch({
                type: 'SET_FEEDBACK',
                msg: t(
                    'voucher.courtesyRedeemCreatorOnlyError',
                    'Ein abgelaufener Gutschein kann ausschließlich an den ursprünglichen Ersteller zurückgegeben werden.',
                ),
            });
            return;
        }
        if (courtesyRedeemMeta) {
            const selectedAmt =
                selectedMap.get(courtesyRedeemMeta.localInstanceId) ?? state.targetAmountStr;
            const expiredVoucher = availableVouchers.find(
                (v) => v.localInstanceId === courtesyRedeemMeta.localInstanceId,
            );
            const precision = expiredVoucher
                ? (uuidToPrecisionMap.get(expiredVoucher.voucherStandardUuid) ?? 4)
                : 4;
            const selectedScaled = parseDecimalToScaledBigInt(selectedAmt, precision);
            const fullScaled = parseDecimalToScaledBigInt(courtesyRedeemMeta.fullAmount, precision);
            if (
                !selectedMap.has(courtesyRedeemMeta.localInstanceId) ||
                selectedMap.size !== 1 ||
                selectedScaled === null ||
                fullScaled === null ||
                selectedScaled !== fullScaled
            ) {
                dispatch({
                    type: 'SET_FEEDBACK',
                    msg: t(
                        'voucher.courtesyRedeemFullAmountOnlyError',
                        'Ein abgelaufener Gutschein kann aus Kulanz nur vollständig und ohne Teilung beim Ersteller eingelöst werden.',
                    ),
                });
                return;
            }
        }
        if (selectedMap.size === 0 || (selectionMode === 'auto' && !preserveInitialVoucherRef.current && !currentPlan)) {
            dispatch({ type: 'SET_FEEDBACK', msg: t('transfer.assetSelectionRequired') });
            return;
        }
        if (state.selectedStandardId) {
            const expectedUuid =
                standardIdToUuidMap.get(state.selectedStandardId) || state.selectedStandardId;
            const mismatched = Array.from(selectedMap.keys()).some((vId) => {
                const found = availableVouchers.find((v) => v.localInstanceId === vId);
                return (
                    found &&
                    (found.voucherStandardUuid !== expectedUuid ||
                        (state.selectedIsTest !== null &&
                            Boolean(found.isTestVoucher) !== Boolean(state.selectedIsTest)))
                );
            });
            if (mismatched) {
                clearSelection();
                dispatch({ type: 'SET_TARGET_AMOUNT', amount: '' });
                dispatch({ type: 'SET_FEEDBACK', msg: t('transfer.assetSelectionRequired') });
                return;
            }
        }
        if (detectedPrivacy === 'incompatible' || (detectedPrivacy === 'flexible' && state.privacyMode === null)) {
            dispatch({ type: 'SET_PRIVACY_ERROR', value: true });
            dispatch({ type: 'SET_FEEDBACK', msg: t(detectedPrivacy === 'incompatible' ? 'transfer.privacyConflict' : 'transfer.privacyRequired') });
            return;
        }

        const clonedStats: Record<string, { totalExact: string; count: number }> = {};
        for (const [k, stat] of Object.entries(selectionStats)) {
            clonedStats[k] = { ...stat };
        }
        setConfirmedSnapshot({
            draftKey: currentDraftKey,
            recipientId: state.recipientId,
            selectedMap: new Map(selectedMap),
            selectionStats: clonedStats,
            notes: state.notes,
            sendProfileName: state.sendProfileName,
            customSenderName: state.customSenderName,
            privacyMode: state.privacyMode,
            sendCardOverride,
            roundUpSummary: activeRoundUpSummary ? { ...activeRoundUpSummary } : null,
        });
        dispatch({ type: 'TOGGLE_CONFIRM', value: true });
    };

    const closeConfirm = useCallback(() => {
        setConfirmedSnapshot(null);
        dispatch({ type: 'TOGGLE_CONFIRM', value: false });
    }, []);

    const executeTransfer = async () => {
        const snapshot = confirmedSnapshot;
        if (!snapshot) return;
        dispatch({ type: 'SET_PROCESSING', value: true });
        try {
            const txOutcome = await commitAndDepositTransfer({
                snapshot,
                voucherStandards,
                standardIdToUuidMap,
                protectAction,
                checkAndTriggerCooldown,
                translate: t,
            });
            if (!isMountedRef.current || !txOutcome) return;
            const summaryString = Object.entries(snapshot.selectionStats)
                .map(([currency, stat]) => {
                    const valStr = stat.totalExact;
                    const decimals = Math.min(18, Math.max(2, getDecimalFractionLength(valStr, true)));
                    return `${formatAmount(valStr, decimals)} ${currency}`;
                })
                .join(', ');
            setConfirmedSnapshot(null);
            dispatch({ type: 'TOGGLE_CONFIRM', value: false });
            navigate({
                view: 'transfer_success',
                bundleData: txOutcome.bundleResult.bundleData,
                recipientId: snapshot.recipientId,
                summary: summaryString,
                l2Dispatch: txOutcome.bundleResult.l2Dispatch,
                bundleId: txOutcome.bundleResult.bundleId,
                depositedTo: txOutcome.depositedTo,
                recipientDepositedTo: txOutcome.recipientDepositedTo,
                depositError: txOutcome.depositError,
            });
        } catch (e) {
            if (!isMountedRef.current) return;
            checkAndTriggerCooldown(e);
            logger.error(`Transfer failed: ${stringifyError(e)}`);
            dispatch({ type: 'SET_FEEDBACK', msg: t('transfer.transferFailed', { error: translateError(e, t) }) });
            setConfirmedSnapshot(null);
            dispatch({ type: 'TOGGLE_CONFIRM', value: false });
        } finally {
            if (isMountedRef.current) {
                dispatch({ type: 'SET_PROCESSING', value: false });
            }
        }
    };

    const handleSelectRoundUp = useCallback(
        (amount: string | null) => {
            if (courtesyRedeemMeta) return;
            if (amount === null) {
                if (!activeRoundUpAnchor) return;
                if (
                    activeRoundUpAnchor.baseTarget === state.targetAmountStr ||
                    decimalsEqual(activeRoundUpAnchor.baseTarget, state.targetAmountStr)
                ) {
                    setRoundUpAnchor(null);
                    return;
                }
                preserveInitialVoucherRef.current = false;
                autoSelectSeqRef.current += 1;
                skipNextDebounceRef.current = true;
                setSelectionMode('auto');
                setConfirmedSnapshot(null);
                invalidatePreview();
                dispatch({ type: 'SET_TARGET_AMOUNT', amount: activeRoundUpAnchor.baseTarget });
                setRoundUpAnchor(null);
                return;
            }
            if (
                amount === state.targetAmountStr ||
                (activeRoundUpSummary && decimalsEqual(amount, activeRoundUpSummary.amount))
            ) {
                return;
            }
            const baseTarget =
                activeRoundUpAnchor?.baseTarget ?? currentPlan?.target ?? state.targetAmountStr;
            const options = activeRoundUpAnchor?.options ?? currentPlan?.roundUpOptions ?? [];
            if (options.length === 0) return;
            preserveInitialVoucherRef.current = false;
            autoSelectSeqRef.current += 1;
            skipNextDebounceRef.current = true;
            setSelectionMode('auto');
            setConfirmedSnapshot(null);
            invalidatePreview();
            setRoundUpAnchor({
                contextKey: roundUpContextKey,
                baseTarget,
                options,
            });
            dispatch({ type: 'SET_TARGET_AMOUNT', amount });
        },
        [
            courtesyRedeemMeta,
            activeRoundUpAnchor,
            activeRoundUpSummary,
            currentPlan,
            state.targetAmountStr,
            roundUpContextKey,
            invalidatePreview,
        ],
    );

    const handleReconcileL2 = async () => {
        setIsReconcilingL2(true);
        try {
            await protectAction(async (password) => {
                const res = await backupService.reconcileRestoredWalletL2(password || undefined);
                const refreshedConfig =
                    typeof settingsService.getConfig === 'function'
                        ? await settingsService.getConfig().catch(() => null)
                        : null;
                if (!isMountedRef.current) return;
                if (refreshedConfig) {
                    setAppConfig(refreshedConfig);
                } else if (!res.pendingRestoreL2Reconciliation) {
                    setAppConfig((prev) =>
                        prev
                            ? {
                                  ...prev,
                                  lifecycle: {
                                      ...prev.lifecycle,
                                      pendingRestoreL2Reconciliation: false,
                                      walletSyncAlert:
                                          prev.lifecycle.walletSyncAlert?.kind ===
                                          'stale_local_backup'
                                              ? null
                                              : prev.lifecycle.walletSyncAlert,
                                  },
                              }
                            : prev,
                    );
                }
                if (res.pendingRestoreL2Reconciliation) {
                    dispatch({
                        type: 'SET_FEEDBACK',
                        msg: t(
                            'transfer.pendingL2ReconciliationStillBlocked',
                            'Der Online-Sicherheitsabgleich konnte die Sperre noch nicht aufheben, da ungesicherte Offline-Gutscheine oder ein Konflikt vorliegen. Bitte stelle zuerst die aktuellste Sicherung wieder her.',
                        ),
                    });
                }
            }, protectCommandOptions('reconcile_restored_wallet_l2'));
        } catch (err) {
            if (!isMountedRef.current) return;
            logger.error(`Reconcile failed: ${stringifyError(err)}`);
            dispatch({ type: 'SET_FEEDBACK', msg: translateError(err, t) });
        } finally {
            if (isMountedRef.current) {
                setIsReconcilingL2(false);
            }
        }
    };

    return {
        state, dispatch, navigate, goBack, isDataLoaded,
        paymentRequestSuccessMsg, isEditingSender, setIsEditingSender,
        availableVouchers, filteredVouchers, activeAssetClasses, ownUserId, trustStatus,
        appConfig, contacts, standardIdToUuidMap, uuidToPrecisionMap,
        isReconcilingL2, isSpendBlocked, hasPublishedCard, sendCardOverride, setSendCardOverride,
        selectedMap, selectionStats, currentPlan, detectedPrivacy,
        roundUpAnchor: activeRoundUpAnchor, activeRoundUpSummary, handleSelectRoundUp,
        isResolvingCard, isPreviewPending, confirmedSnapshot, closeConfirm,
        recipientGeo, ephemeralWotList, courtesyRedeemMeta,
        maxAvailableAmount: maxAvailableForSelectedClass?.exact,
        hasOffenderVouchersInClass: filteredVouchers.some((v) => Boolean(v.trust?.blockedByOffender)),
        hasSelectedOffenderVoucher: Array.from(selectedMap.keys()).some((id) =>
            Boolean(availableVouchers.find((v) => v.localInstanceId === id)?.trust?.blockedByOffender),
        ),
        profileName,
        amountHint: precisionHint || clampedHint,
        setRecipient, clearRecipient,
        applyPaymentRequest, handleApplyRawCode, handleTargetAmountChange,
        handleVoucherToggle: (v: VoucherSummary) => {
            preserveInitialVoucherRef.current = false;
            autoSelectSeqRef.current += 1;
            setSelectionMode('manual');
            setConfirmedSnapshot(null);
            setRoundUpAnchor(null);
            dispatch({ type: 'SET_FEEDBACK', msg: '' });
            toggleVoucher(v.localInstanceId, v.currentAmount);
        },
        handleAmountChange: (id: string, amt: string) => {
            preserveInitialVoucherRef.current = false;
            autoSelectSeqRef.current += 1;
            setSelectionMode('manual');
            setConfirmedSnapshot(null);
            setRoundUpAnchor(null);
            dispatch({ type: 'SET_FEEDBACK', msg: '' });
            setVoucherAmount(id, amt);
        },
        handleStandardSelect: (id: string | null, isTest: boolean | null) => {
            preserveInitialVoucherRef.current = false;
            autoSelectSeqRef.current += 1;
            setSelectionMode('auto');
            setConfirmedSnapshot(null);
            setRoundUpAnchor(null);
            invalidatePreview();
            if (id !== state.selectedStandardId || isTest !== state.selectedIsTest) {
                clearSelection();
            }
            dispatch({ type: 'SET_STANDARD', id, isTest });
        },
        handlePrepareTransfer, executeTransfer, handleReconcileL2,
    };
}
