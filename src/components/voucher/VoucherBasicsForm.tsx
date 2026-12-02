// src/components/voucher/VoucherBasicsForm.tsx

import { useTranslation } from "react-i18next";
import { Coins, AlertCircle, FlaskConical, FileSignature, Clock, ShieldCheck, WifiOff } from "lucide-react";
import { Card } from "../ui/Card";
import { Input } from "../ui/Input";
import { HelpIcon } from "../ui/HelpIcon";
import { Advanced } from "../ui/Advanced";
import { Disclosure } from "../ui/Disclosure";
import { VoucherStandardInfo, VoucherStandardDefinition, LockProtectionOverviewDto, Contact } from "../../types";
import { getStandardShortSummary } from "../../hooks/useVoucherCreation";
import { translateSignatureRole } from "../../utils/signatureHints";

interface VoucherBasicsFormProps {
    standards: VoucherStandardInfo[];
    selectedStandardId: string;
    onStandardChange: (id: string) => void;
    amount: string;
    onAmountChange: (val: string) => void;
    validityValue: number;
    onValidityValueChange: (val: number) => void;
    validityUnit: "Y" | "M" | "D";
    onValidityUnitChange: (unit: "Y" | "M" | "D") => void;
    nonRedeemable: boolean;
    isTestOnlyLocked?: boolean;
    onNonRedeemableChange: (val: boolean) => void;
    allowOfflineOnly?: boolean;
    onAllowOfflineOnlyChange?: (val: boolean) => void;
    offlineOnlyConfirmRef?: React.RefObject<HTMLInputElement | null>;
    isLoading: boolean;
    errors: Record<string, boolean>;
    standardRef: React.RefObject<HTMLSelectElement | null>;
    amountRef: React.RefObject<HTMLInputElement | null>;
    parsedStandard?: VoucherStandardDefinition | null;
    onManageStandards?: () => void;
    lockOverview?: LockProtectionOverviewDto | null;
    requiredSignatures?: Record<string, number>;
    onRequiredSignaturesChange?: (val: Record<string, number>) => void;
    contacts?: Contact[];
    cosignerDids?: string[];
    onCosignerDidsChange?: (dids: string[]) => void;
}

export function VoucherBasicsForm({
    standards,
    selectedStandardId,
    onStandardChange,
    amount,
    onAmountChange,
    validityValue,
    onValidityValueChange,
    validityUnit,
    onValidityUnitChange,
    nonRedeemable,
    isTestOnlyLocked = false,
    onNonRedeemableChange,
    allowOfflineOnly = false,
    onAllowOfflineOnlyChange,
    offlineOnlyConfirmRef,
    isLoading,
    errors,
    standardRef,
    amountRef,
    parsedStandard,
    onManageStandards,
    lockOverview = null,
    requiredSignatures = {},
    onRequiredSignaturesChange,
    contacts = [],
    cosignerDids = [],
    onCosignerDidsChange,
}: VoucherBasicsFormProps) {
    const { t, i18n } = useTranslation();

    const additionalSignaturesRange = parsedStandard?.immutable?.issuance?.additionalSignaturesRange;
    const minGuarantors = additionalSignaturesRange && additionalSignaturesRange[0] !== undefined ? additionalSignaturesRange[0] : 0;
    const maxGuarantors = additionalSignaturesRange && additionalSignaturesRange[1] !== undefined ? additionalSignaturesRange[1] : 0;
    const allowedSignatureRoles = parsedStandard?.immutable?.issuance?.allowedSignatureRoles ?? [];
    const customRules = parsedStandard?.immutable?.customRules || {};
    const hasGenderMale = Object.values(customRules).some(r => r.expression?.includes("gender == '1'"));
    const hasGenderFemale = Object.values(customRules).some(r => r.expression?.includes("gender == '2'"));
    const shortSummary = getStandardShortSummary(
        parsedStandard,
        i18n.language || "de",
        amount,
        (name, unit) => t("voucher.basics.standardFallbackSummary", { name, unit })
    );
    const validityUnitLabel =
        validityValue === 1
            ? validityUnit === "Y"
                ? t("voucher.basics.year", "Jahr")
                : validityUnit === "M"
                  ? t("voucher.basics.month", "Monat")
                  : t("voucher.basics.day", "Tag")
            : validityUnit === "Y"
              ? t("voucher.basics.years")
              : validityUnit === "M"
                ? t("voucher.basics.months")
                : t("voucher.basics.days");

    const validitySection = (
        <Disclosure
            title={
                <span className="text-xs font-bold text-theme-secondary">
                    {t('voucher.basics.validityDuration')}
                </span>
            }
            subtitle={`${validityValue} ${validityUnitLabel}`}
            icon={<Clock size={14} className="text-theme-primary" />}
            toggleTestId="voucher-validity-toggle"
            contentTestId="voucher-validity-content"
            className="border border-theme-subtle rounded-2xl overflow-hidden bg-white/50"
            buttonClassName="w-full flex items-center justify-between gap-3 p-3.5 bg-slate-50/70 hover:bg-slate-100/70 transition-colors text-left cursor-pointer"
            contentClassName="p-3.5 border-t border-theme-subtle bg-white"
        >
            <div className="flex gap-2">
                <Input 
                    type="number" 
                    value={validityValue} 
                    onChange={(e) => onValidityValueChange(parseInt(e.target.value, 10) || 0)}
                    className="w-1/2 font-bold text-sm"
                />
                <select 
                    value={validityUnit} 
                    onChange={(e) => onValidityUnitChange(e.target.value as "Y" | "M" | "D")}
                    className="w-1/2 bg-white border border-theme-subtle rounded-xl px-4 py-3 text-sm font-bold text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft appearance-none transition-all"
                >
                    <option value="Y">{validityValue === 1 ? t('voucher.basics.year', 'Jahr') : t('voucher.basics.years')}</option>
                    <option value="M">{validityValue === 1 ? t('voucher.basics.month', 'Monat') : t('voucher.basics.months')}</option>
                    <option value="D">{validityValue === 1 ? t('voucher.basics.day', 'Tag') : t('voucher.basics.days')}</option>
                </select>
            </div>
        </Disclosure>
    );

    const hasLiveOnline = (lockOverview?.readyTrustedCount ?? 0) > 0;
    const hasOfflineCached = Boolean(lockOverview?.hasOfflineCachedAnchor);
    const anchorSelectorSection = !nonRedeemable ? (
        hasLiveOnline || hasOfflineCached ? (
            <Advanced>
                <div className="space-y-2 p-4 rounded-3xl border border-theme-subtle bg-white/70">
                    <div className="flex items-center justify-between gap-2">
                        <span className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                            {t('voucher.basics.l2AnchorLabel', 'Online Lock Protection')}
                        </span>
                        <HelpIcon topic="l2Protection" size={14} />
                    </div>
                    <p
                        data-testid="voucher-auto-lock-notice"
                        className="text-[11px] text-emerald-900 bg-emerald-50 border border-emerald-200 rounded-xl p-2.5 flex items-start gap-2 font-medium"
                    >
                        <ShieldCheck size={14} className="shrink-0 mt-0.5 text-emerald-600" />
                        <span>
                            {hasLiveOnline
                                ? t(
                                      'voucher.basics.l2AutoProtectedLive',
                                      'Automatic online double-spend protection is active ({{count}} trusted services).',
                                      { count: lockOverview?.readyTrustedCount ?? 0 }
                                  )
                                : t(
                                      'voucher.basics.l2AutoProtectedCached',
                                      'Automatic online double-spend protection will use your pre-warmed protection set.'
                                  )}
                        </span>
                    </p>
                </div>
            </Advanced>
        ) : (
            <div className="space-y-2 p-4 rounded-3xl border border-theme-subtle bg-white/70">
                <Advanced>
                    <div className="flex items-center justify-between gap-2">
                        <span className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                            {t('voucher.basics.l2AnchorLabel', 'Online Lock Protection')}
                        </span>
                        <HelpIcon topic="l2Protection" size={14} />
                    </div>
                </Advanced>
                <div
                    data-testid="voucher-offline-only-notice"
                    className={`text-[11px] rounded-xl p-2.5 space-y-2 border transition-all ${
                        errors.offlineOnlyConfirm
                            ? 'text-rose-900 bg-rose-50 border-rose-500 ring-2 ring-rose-500/20'
                            : 'text-amber-800 bg-amber-50 border-amber-200'
                    }`}
                >
                    <p className="flex items-start gap-2 font-medium">
                        <WifiOff
                            size={14}
                            className={`shrink-0 mt-0.5 ${
                                errors.offlineOnlyConfirm ? 'text-rose-600' : 'text-amber-600'
                            }`}
                        />
                        <Advanced
                            fallback={
                                <span>
                                    {t(
                                        'voucher.basics.l2AnchorOfflineOnlySimple',
                                        'No online protection services are available right now. This voucher will be issued offline-only.'
                                    )}
                                </span>
                            }
                        >
                            <span>
                                {t(
                                    'voucher.basics.l2AnchorOfflineOnlyWarning',
                                    'No lock servers selected (N = 0). Protected offline via SST V5 signatures, without live double-spend locks.'
                                )}
                            </span>
                        </Advanced>
                    </p>
                    {onAllowOfflineOnlyChange && (
                        <label className="flex items-start gap-2 pt-1 border-t border-amber-200/70 cursor-pointer select-none">
                            <input
                                ref={offlineOnlyConfirmRef}
                                type="checkbox"
                                data-testid="voucher-confirm-offline-only"
                                checked={allowOfflineOnly}
                                disabled={isLoading}
                                onChange={(e) => onAllowOfflineOnlyChange(e.target.checked)}
                                className="mt-0.5 rounded border-amber-400 text-theme-primary focus:ring-theme-primary"
                            />
                            <Advanced
                                fallback={
                                    <span className="font-semibold leading-snug">
                                        {t(
                                            'voucher.basics.l2ConfirmOfflineOnlySimple',
                                            'I understand and want to issue this voucher without live online protection.'
                                        )}
                                    </span>
                                }
                            >
                                <span className="font-semibold leading-snug">
                                    {t(
                                        'voucher.basics.l2ConfirmOfflineOnly',
                                        'I understand and want to issue this voucher offline-only (N = 0, without live double-spend protection).'
                                    )}
                                </span>
                            </Advanced>
                        </label>
                    )}
                </div>
            </div>
        )
    ) : null;

    return (
        <Card header={
            <div className="flex items-center gap-2">
                <Coins size={18} className="text-theme-primary" />
                <span className="font-black text-xs uppercase tracking-widest text-theme-primary">{t('voucher.detailsHeader')}</span>
            </div>
        }>
            <div className="grid grid-cols-1 lg:grid-cols-3 gap-8">
                <div className="lg:col-span-2 space-y-6">
                    <div className="space-y-3">
                        <div className="space-y-2">
                            <div className="flex items-center justify-between gap-2">
                                <label htmlFor="voucher-type" className="text-[10px] font-black text-theme-light uppercase tracking-widest">{t('voucher.create.voucherType')}</label>
                                {onManageStandards && (
                                    <Advanced>
                                        <button
                                            type="button"
                                            onClick={onManageStandards}
                                            data-testid="manage-standards-button"
                                            className="text-[11px] font-bold text-theme-primary hover:underline cursor-pointer"
                                        >
                                            {t('voucher.basics.manageStandards', 'Standards verwalten')}
                                        </button>
                                    </Advanced>
                                )}
                            </div>
                            <select 
                                id="voucher-type"
                                ref={standardRef}
                                value={selectedStandardId} 
                                onChange={(e) => onStandardChange(e.target.value)} 
                                disabled={isLoading || standards.length === 0} 
                                className={`w-full bg-white border rounded-2xl px-4 py-3.5 text-sm font-bold text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft appearance-none transition-all ${errors.standard ? 'border-rose-500' : 'border-theme-subtle'}`}
                            >
                                <option value="">{t('voucher.basics.selectType')}</option>
                                {standards.map(s => (
                                    <option key={s.id} value={s.id}>{s.displayName}</option>
                                ))}
                            </select>
                            {shortSummary && (
                                <p
                                    className="text-xs text-theme-secondary leading-relaxed px-1"
                                    data-testid="standard-short-description"
                                >
                                    {shortSummary}
                                </p>
                            )}
                        </div>

                        {maxGuarantors > 0 && allowedSignatureRoles.length > 0 && (() => {
                            const isFixedSingleRole =
                                minGuarantors === maxGuarantors && allowedSignatureRoles.length === 1;
                            const isSingleRole = allowedSignatureRoles.length === 1;
                            const totalSelected = allowedSignatureRoles.reduce((acc, role) => {
                                const fallback = isSingleRole ? minGuarantors : 0;
                                return acc + (requiredSignatures[role] ?? fallback);
                            }, 0);
                            const hasMissingKeySelection = cosignerDids.some((did) => {
                                const c = contacts.find((item) => item.did === did);
                                return c ? !c.cosignerVetoPub?.trim() : true;
                            });
                            const cosignerSelectorBlock =
                                !nonRedeemable &&
                                onCosignerDidsChange &&
                                (minGuarantors > 0 || totalSelected > 0) ? (
                                    <div
                                        data-testid="cosigner-contact-selector"
                                        className="mt-2.5 pt-2.5 border-t border-amber-500/20 space-y-1.5"
                                    >
                                        <p className="text-[11px] font-bold text-amber-950">
                                            {t('voucher.basics.cosignerSelectorLabel', 'Planned co-signers (optional)')}
                                        </p>
                                        <p className="text-[10px] text-amber-800/80 leading-snug">
                                            {t(
                                                'voucher.basics.cosignerSelectorHint',
                                                'Includes their lock services and protection key directly at creation.'
                                            )}
                                        </p>
                                        {contacts.length === 0 ? (
                                            <p
                                                data-testid="cosigner-no-contacts-hint"
                                                className="text-[10px] font-medium text-amber-900 bg-amber-100/70 border border-amber-300/60 rounded-lg px-2 py-1.5 leading-snug"
                                            >
                                                {t(
                                                    'voucher.basics.cosignerNoContactsForOnline',
                                                    'No contacts with a co-signer protection key yet. Add a contact first to issue this voucher with online protection.'
                                                )}
                                            </p>
                                        ) : (
                                            <>
                                                <div className="max-h-32 overflow-y-auto space-y-1 pr-1">
                                                    {contacts.map((contact) => {
                                                        const isSelected = cosignerDids.includes(contact.did);
                                                        const displayName =
                                                            [contact.profile?.firstName, contact.profile?.lastName]
                                                                .filter(Boolean)
                                                                .join(' ')
                                                                .trim() || `${contact.did.slice(0, 18)}…`;
                                                        const hasVetoPub = Boolean(contact.cosignerVetoPub?.trim());
                                                        const disabled =
                                                            isLoading || (!isSelected && cosignerDids.length >= 4);
                                                        return (
                                                            <label
                                                                key={contact.did}
                                                                className={`flex items-center justify-between gap-2 rounded-lg px-2 py-1 text-[11px] border bg-white/70 ${
                                                                    disabled
                                                                        ? 'opacity-50 cursor-not-allowed'
                                                                        : 'cursor-pointer hover:bg-white'
                                                                } border-amber-200/70`}
                                                            >
                                                                <span className="flex items-center gap-2 min-w-0">
                                                                    <input
                                                                        type="checkbox"
                                                                        checked={isSelected}
                                                                        disabled={disabled}
                                                                        onChange={(e) => {
                                                                            if (e.target.checked) {
                                                                                onCosignerDidsChange([
                                                                                    ...cosignerDids,
                                                                                    contact.did,
                                                                                ]);
                                                                            } else {
                                                                                onCosignerDidsChange(
                                                                                    cosignerDids.filter(
                                                                                        (d) => d !== contact.did
                                                                                    )
                                                                                );
                                                                            }
                                                                        }}
                                                                        className="rounded border-amber-400 text-theme-primary focus:ring-theme-primary"
                                                                    />
                                                                    <span className="font-semibold text-amber-950 truncate">
                                                                        {displayName}
                                                                    </span>
                                                                </span>
                                                                <span
                                                                    className={`shrink-0 text-[10px] font-bold px-1.5 py-0.5 rounded ${
                                                                        hasVetoPub
                                                                            ? 'bg-emerald-100 text-emerald-800'
                                                                            : 'bg-amber-100 text-amber-800'
                                                                    }`}
                                                                >
                                                                    {hasVetoPub
                                                                        ? t('voucher.basics.cosignerReadyBadge', 'Protected')
                                                                        : t('voucher.basics.cosignerNoVetoBadge', 'No key')}
                                                                </span>
                                                            </label>
                                                        );
                                                    })}
                                                </div>
                                                {cosignerDids.length === 0 && (
                                                    <p
                                                        data-testid="cosigner-selection-required-hint"
                                                        className="text-[10px] text-amber-900 bg-amber-100/60 border border-amber-300/50 rounded-lg px-2 py-1 leading-snug"
                                                    >
                                                        {t(
                                                            'voucher.basics.cosignerSelectionRequiredForOnline',
                                                            'Select at least one planned co-signer for online protection, or confirm offline-only issuance.'
                                                        )}
                                                    </p>
                                                )}
                                                {cosignerDids.length > 0 && hasMissingKeySelection && (
                                                    <p
                                                        data-testid="cosigner-missing-veto-key-hint"
                                                        className="text-[10px] text-amber-950 bg-amber-100 border border-amber-400/60 rounded-lg px-2 py-1 leading-snug"
                                                    >
                                                        {t(
                                                            'voucher.basics.cosignerMissingVetoKeyWarning',
                                                            'A selected co-signer has not shared a protection key yet — ask them to refresh their contact card.'
                                                        )}
                                                    </p>
                                                )}
                                            </>
                                        )}
                                    </div>
                                ) : null;
                            if (isFixedSingleRole) {
                                return (
                                    <div
                                        data-testid="required-signatures-readonly"
                                        className="p-3.5 bg-amber-500/[0.08] border border-amber-500/20 rounded-2xl flex items-start gap-3 text-amber-900 animate-in fade-in duration-300"
                                    >
                                        <FileSignature size={18} className="text-amber-600 shrink-0 mt-0.5" />
                                        <div className="flex-1 text-xs leading-relaxed">
                                            <p className="font-bold text-amber-950">
                                                {t('voucher.basics.guarantorRequiredTitle')}
                                            </p>
                                            <p className="text-amber-800/90 text-[11px] mt-0.5">
                                                {hasGenderMale && hasGenderFemale && minGuarantors === 2
                                                    ? t('voucher.basics.guarantorRequirementMinuto')
                                                    : t('voucher.basics.guarantorRequirementGeneric', { count: minGuarantors })}
                                            </p>
                                            {cosignerSelectorBlock}
                                        </div>
                                    </div>
                                );
                            }

                            const stepperContent = (
                                <div className="space-y-3">
                                    <p className="text-amber-800/90 text-[11px] leading-relaxed">
                                        {t('voucher.basics.requiredSignaturesRangeHint', {
                                            min: minGuarantors,
                                            max: maxGuarantors,
                                            defaultValue:
                                                'Standard allows {{min}}–{{max}} additional signatures. The voucher becomes active only once these requirements are met.',
                                        })}
                                    </p>
                                    <div className="space-y-2">
                                        {allowedSignatureRoles.map((role) => {
                                            const roleMin = isSingleRole ? minGuarantors : 0;
                                            const currentVal = requiredSignatures[role] ?? roleMin;
                                            const otherSum = totalSelected - currentVal;
                                            const roleMax = Math.max(roleMin, maxGuarantors - otherSum);
                                            const updateCount = (next: number) => {
                                                const clamped = Math.max(roleMin, Math.min(roleMax, next));
                                                onRequiredSignaturesChange?.({
                                                    ...requiredSignatures,
                                                    [role]: clamped,
                                                });
                                            };
                                            return (
                                                <div
                                                    key={role}
                                                    className="flex items-center justify-between gap-3 bg-white/80 border border-amber-200/70 rounded-xl px-3 py-2"
                                                >
                                                    <span className="text-xs font-bold text-amber-950">
                                                        {translateSignatureRole(role, t)}
                                                    </span>
                                                    <div className="flex items-center gap-2">
                                                        <button
                                                            type="button"
                                                            data-testid={`required-sig-dec-${role}`}
                                                            disabled={isLoading || currentVal <= roleMin}
                                                            onClick={() => updateCount(currentVal - 1)}
                                                            className="w-7 h-7 rounded-lg border border-amber-300 bg-white text-amber-900 font-bold text-sm disabled:opacity-40 cursor-pointer"
                                                        >
                                                            -
                                                        </button>
                                                        <span
                                                            data-testid={`required-sig-count-${role}`}
                                                            className="w-8 text-center text-sm font-black text-amber-950"
                                                        >
                                                            {currentVal}
                                                        </span>
                                                        <button
                                                            type="button"
                                                            data-testid={`required-sig-inc-${role}`}
                                                            disabled={isLoading || currentVal >= roleMax}
                                                            onClick={() => updateCount(currentVal + 1)}
                                                            className="w-7 h-7 rounded-lg border border-amber-300 bg-white text-amber-900 font-bold text-sm disabled:opacity-40 cursor-pointer"
                                                        >
                                                            +
                                                        </button>
                                                    </div>
                                                </div>
                                            );
                                        })}
                                    </div>
                                    {errors.requiredSignatures && (
                                        <p className="text-[11px] font-bold text-rose-600">
                                            {t('voucher.basics.requiredSignaturesOverflowError', {
                                                max: maxGuarantors,
                                                defaultValue: 'Total required signatures cannot exceed {{max}}.',
                                            })}
                                        </p>
                                    )}
                                </div>
                            );

                            return (
                                <div
                                    data-testid="required-signatures-card"
                                    className="p-3.5 bg-amber-500/[0.08] border border-amber-500/20 rounded-2xl flex items-start gap-3 text-amber-900 animate-in fade-in duration-300"
                                >
                                    <FileSignature size={18} className="text-amber-600 shrink-0 mt-0.5" />
                                    <div className="flex-1 text-xs leading-relaxed space-y-2">
                                        <p className="font-bold text-amber-950">
                                            {minGuarantors > 0
                                                ? t('voucher.basics.guarantorRequiredTitle')
                                                : t('voucher.basics.optionalSignaturesTitle', 'Require additional signatures')}
                                        </p>
                                        {stepperContent}
                                        {cosignerSelectorBlock}
                                    </div>
                                </div>
                            );
                        })()}
                    </div>

                    <div className="space-y-4">
                        <div className="space-y-2">
                            <label htmlFor="voucher-amount" className="text-[10px] font-black text-theme-light uppercase tracking-widest">{t('voucher.basics.amountLabel')}</label>
                            <Input 
                                id="voucher-amount"
                                ref={amountRef}
                                type="number"
                                min="0"
                                step="any"
                                value={amount} 
                                onChange={(e) => onAmountChange(e.target.value.replace(',', '.'))} 
                                placeholder="0.00"
                                className={`font-bold text-sm ${errors.amount ? 'border-rose-500' : ''}`}
                            />
                        </div>
                        <Advanced>{validitySection}</Advanced>
                    </div>
                </div>
                
                <div className="flex flex-col justify-center space-y-3">
                    <div className="flex items-center gap-1.5 pl-1">
                        <span className="text-[10px] font-black text-theme-light uppercase tracking-widest">{t('voucher.basics.modeHeader')}</span>
                        <HelpIcon topic="voucherMode" size={13} />
                    </div>
                    
                    <div className="bg-theme-secondary/[0.04] border border-theme-subtle/50 p-1.5 rounded-[24px] flex gap-1 shadow-inner-soft">
                        <button
                            type="button"
                            disabled={isLoading}
                            onClick={() => onNonRedeemableChange(true)}
                            data-testid="voucher-mode-test"
                            className={`flex-1 flex items-center justify-center gap-2 py-3 px-4 rounded-[18px] text-xs font-black tracking-wider uppercase transition-all duration-300 tap-bounce cursor-pointer ${
                                nonRedeemable
                                    ? 'bg-white text-emerald-600 shadow-premium border border-emerald-100/50 scale-[1.02]'
                                    : 'text-theme-light hover:text-theme-secondary hover:bg-white/40'
                            }`}
                        >
                            <FlaskConical size={14} />
                            <span>{t('voucher.mode.test')}</span>
                        </button>
                        
                        <button
                            type="button"
                            disabled={isLoading || isTestOnlyLocked}
                            onClick={() => onNonRedeemableChange(false)}
                            data-testid="voucher-mode-real"
                            className={`flex-1 flex items-center justify-center gap-2 py-3 px-4 rounded-[18px] text-xs font-black tracking-wider uppercase transition-all duration-300 ${
                                isTestOnlyLocked
                                    ? 'opacity-40 cursor-not-allowed text-theme-light'
                                    : 'tap-bounce cursor-pointer ' +
                                      (!nonRedeemable
                                          ? 'bg-white text-rose-600 shadow-premium border border-rose-100/50 scale-[1.02]'
                                          : 'text-theme-light hover:text-theme-secondary hover:bg-white/40')
                            }`}
                        >
                            <AlertCircle size={14} />
                            <span>{t('voucher.mode.real')}</span>
                        </button>
                    </div>

                    {isTestOnlyLocked && (
                        <p
                            data-testid="voucher-test-only-lock-hint"
                            className="text-[11px] font-medium text-emerald-900 bg-emerald-50 border border-emerald-200 rounded-2xl px-3 py-2 flex items-start gap-2"
                        >
                            <FlaskConical size={14} className="shrink-0 mt-0.5 text-emerald-600" />
                            <span>
                                {t(
                                    'voucher.mode.testOnlyStandardLocked',
                                    'This standard is restricted to non-redeemable test vouchers.'
                                )}
                            </span>
                        </p>
                    )}
                    
                    <div className={`p-4 rounded-3xl border text-xs font-medium leading-relaxed transition-all duration-300 shadow-sm ${
                        nonRedeemable 
                            ? 'bg-emerald-500/[0.03] border-emerald-500/20 text-emerald-800' 
                            : 'bg-rose-500/[0.03] border-rose-500/20 text-rose-800'
                    }`}>
                        {nonRedeemable ? (
                            <div className="space-y-1 animate-in fade-in duration-350">
                                <p className="font-bold flex items-center gap-1.5 text-emerald-900">
                                    <FlaskConical size={12} className="text-emerald-600" /> {t('voucher.mode.testTitle')}
                                </p>
                                <p className="text-emerald-700/80 leading-normal text-[11px]">
                                    {t('voucher.mode.testDescription')}
                                </p>
                            </div>
                        ) : (
                            <div className="space-y-1 animate-in fade-in duration-350">
                                <p className="font-bold flex items-center gap-1.5 text-rose-900">
                                    <AlertCircle size={12} className="text-rose-600" /> {t('voucher.mode.realTitle')}
                                </p>
                                <p className="text-rose-700/80 leading-normal text-[11px]">
                                    {t('voucher.mode.realDescription')}
                                </p>
                            </div>
                        )}
                    </div>

                    {anchorSelectorSection}
                </div>
            </div>
        </Card>
    );
}
