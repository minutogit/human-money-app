// src/components/voucher/CreatorIdentityForm.tsx

import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
    UserCircle,
    Mail,
    Phone,
    Globe,
    Briefcase,
    Heart,
    ChevronDown,
    ChevronUp,
    Info,
    Edit3,
    Building2,
    Eraser,
} from "lucide-react";
import { Card } from "../ui/Card";
import { Input } from "../ui/Input";
import { Button } from "../ui/Button";
import { Disclosure } from "../ui/Disclosure";
import { HelpIcon } from "../ui/HelpIcon";
import { ExpertTabsLayout } from "../ui/ExpertTabsLayout";
import { CreatorData } from "../../types";
import { GeoRegionEditor } from "../geo/GeoRegionEditor";
import {
    listExtendedFieldLabels,
    summarizeDisclosedFields,
} from "../../utils/profileDisclosure";

interface CreatorIdentityFormProps {
    identity: CreatorData;
    onIdentityChange: (identity: CreatorData) => void;
    onLoadProfile: () => void;
    onClearOptionalFields?: () => void;
    errors: Record<string, boolean>;
    firstNameRef: React.RefObject<HTMLInputElement | null>;
    lastNameRef: React.RefObject<HTMLInputElement | null>;
    requiresGender?: boolean;
    genderRef?: React.RefObject<HTMLSelectElement | null>;
}

export function CreatorIdentityForm({
    identity,
    onIdentityChange,
    onLoadProfile,
    onClearOptionalFields,
    errors,
    firstNameRef,
    lastNameRef,
    requiresGender = false,
    genderRef,
}: CreatorIdentityFormProps) {
    const { t } = useTranslation();
    const [isNeedsExpanded, setIsNeedsExpanded] = useState(false);
    const [isEditingSimple, setIsEditingSimple] = useState(false);

    const handleChange = (field: string, value: string) => {
        onIdentityChange({ ...identity, [field]: value });
    };

    const handleAddressChange = (field: string, value: string) => {
        onIdentityChange({
            ...identity,
            address: { ...identity.address, [field]: value },
        });
    };

    const hasCompleteName = Boolean(identity.firstName.trim() && identity.lastName.trim());
    const showInlineEditor =
        isEditingSimple || !hasCompleteName || Boolean(errors.firstName || errors.lastName);
    const displaySummary = [
        `${identity.firstName.trim()} ${identity.lastName.trim()}`.trim(),
        identity.address?.city?.trim(),
    ]
        .filter(Boolean)
        .join(", ");

    const extendedLabels = listExtendedFieldLabels(identity, t);
    const disclosedItems = summarizeDisclosedFields(
        identity,
        { includeGender: requiresGender },
        t,
    );
    const extraDisclosedItems = disclosedItems.filter((item) => item.key !== "name");
    const hasAnyOptionalField =
        extraDisclosedItems.length > 0 || (identity.geo?.length ?? 0) > 0;
    const missingZipAndCity =
        !identity.address?.zipCode?.trim() && !identity.address?.city?.trim();

    const renderActionButtons = (compact = false) => (
        <div className="flex flex-wrap items-center gap-2">
            <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={onLoadProfile}
                data-testid="creator-load-profile-btn"
                className={
                    compact
                        ? "rounded-xl px-2.5 h-8 text-[9px] uppercase tracking-widest"
                        : "rounded-xl px-3 h-8 text-[9px] uppercase tracking-widest"
                }
            >
                {t("voucher.creator.syncFromProfile")}
            </Button>
            {onClearOptionalFields && hasAnyOptionalField && (
                <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={onClearOptionalFields}
                    data-testid="creator-clear-optional-btn"
                    className="rounded-xl px-2.5 h-8 text-[9px] uppercase tracking-widest gap-1"
                >
                    <Eraser size={12} />
                    <span>{t("voucher.creator.clearOptional", "Optionale Felder leeren")}</span>
                </Button>
            )}
        </div>
    );

    const renderGenderField = () => {
        if (!requiresGender) return null;
        return (
            <div className="space-y-2">
                <label
                    htmlFor="creator-gender"
                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                >
                    {t("profile.gender")}
                </label>
                <select
                    id="creator-gender"
                    data-testid="creator-gender-select"
                    ref={genderRef}
                    value={identity.gender}
                    onChange={(e) => handleChange("gender", e.target.value)}
                    className={`w-full bg-white border rounded-xl px-4 py-3 text-xs font-bold text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft appearance-none ${errors.gender ? "border-rose-500" : "border-theme-subtle"}`}
                >
                    <option value="1">{t("gender.male")}</option>
                    <option value="2">{t("gender.female")}</option>
                    <option value="0">{t("gender.notKnown")}</option>
                    <option value="9">{t("gender.notApplicable")}</option>
                </select>
                <p className="text-[11px] text-theme-light">
                    {t(
                        "voucher.creator.genderRequiredHint",
                        "Für diesen Gutscheintyp wegen der Bürgen-Regeln erforderlich.",
                    )}
                </p>
            </div>
        );
    };

    const simpleContent = (
        <Card
            header={
                <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                        <UserCircle size={18} className="text-theme-primary" />
                        <span className="font-black text-xs uppercase tracking-widest text-theme-primary">
                            {t("voucher.creator.yourDetails")}
                        </span>
                        <HelpIcon topic="voucherDisclosure" size={14} />
                    </div>
                    {showInlineEditor && renderActionButtons(true)}
                </div>
            }
        >
            <div className="space-y-4">
                {!showInlineEditor ? (
                    <div
                        className="space-y-3 p-3.5 rounded-2xl bg-bg-app/60 border border-theme-subtle"
                        data-testid="creator-profile-summary"
                    >
                        <div className="flex flex-wrap items-center justify-between gap-3">
                            <span className="text-sm font-medium text-theme-secondary">
                                {t("voucher.creator.profileAdoptedLine", {
                                    summary: displaySummary,
                                    defaultValue: "Deine Angaben ({{summary}}) werden übernommen",
                                })}
                            </span>
                            <div className="flex flex-wrap items-center gap-2">
                                {onClearOptionalFields && hasAnyOptionalField && (
                                    <Button
                                        type="button"
                                        variant="outline"
                                        size="sm"
                                        onClick={onClearOptionalFields}
                                        data-testid="creator-clear-optional-btn"
                                        className="gap-1.5 text-xs"
                                    >
                                        <Eraser size={13} />
                                        <span>
                                            {t(
                                                "voucher.creator.clearOptionalShort",
                                                "Optionale leeren",
                                            )}
                                        </span>
                                    </Button>
                                )}
                                <Button
                                    type="button"
                                    variant="outline"
                                    size="sm"
                                    onClick={() => setIsEditingSimple(true)}
                                    data-testid="creator-profile-edit-btn"
                                    className="gap-1.5"
                                >
                                    <Edit3 size={14} />
                                    <span>{t("common.edit", "Bearbeiten")}</span>
                                </Button>
                            </div>
                        </div>

                        {extraDisclosedItems.length > 0 && (
                            <div
                                data-testid="creator-summary-extra-fields"
                                className="flex flex-wrap gap-1.5 pt-2 border-t border-theme-subtle/60"
                            >
                                {extraDisclosedItems.map((item) => (
                                    <span
                                        key={item.key}
                                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-white border border-theme-subtle text-[11px] text-theme-secondary"
                                    >
                                        <span className="font-bold text-theme-light">
                                            {item.label}:
                                        </span>
                                        <span className="font-medium truncate max-w-[220px]">
                                            {item.value}
                                        </span>
                                    </span>
                                ))}
                            </div>
                        )}
                    </div>
                ) : (
                    <div className="space-y-4" data-testid="creator-simple-editor">
                        <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                            <div className="space-y-2">
                                <label
                                    htmlFor="creator-first-name"
                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                >
                                    {t("voucher.creator.firstNameRequired")}
                                </label>
                                <Input
                                    id="creator-first-name"
                                    ref={firstNameRef}
                                    value={identity.firstName}
                                    onChange={(e) => handleChange("firstName", e.target.value)}
                                    className={errors.firstName ? "border-rose-500" : ""}
                                />
                            </div>
                            <div className="space-y-2">
                                <label
                                    htmlFor="creator-last-name"
                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                >
                                    {t("voucher.creator.lastNameRequired")}
                                </label>
                                <Input
                                    id="creator-last-name"
                                    ref={lastNameRef}
                                    value={identity.lastName}
                                    onChange={(e) => handleChange("lastName", e.target.value)}
                                    className={errors.lastName ? "border-rose-500" : ""}
                                />
                            </div>
                        </div>

                        <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                            <div className="space-y-2">
                                <label
                                    htmlFor="creator-zip"
                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                >
                                    {t("voucher.creator.zipRecommended", "PLZ (empfohlen)")}
                                </label>
                                <Input
                                    id="creator-zip"
                                    value={identity.address.zipCode || ""}
                                    onChange={(e) => handleAddressChange("zipCode", e.target.value)}
                                />
                            </div>
                            <div className="md:col-span-2 space-y-2">
                                <label
                                    htmlFor="creator-city"
                                    className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                >
                                    {t("voucher.creator.cityRecommended", "Ort (empfohlen)")}
                                </label>
                                <Input
                                    id="creator-city"
                                    value={identity.address.city || ""}
                                    onChange={(e) => handleAddressChange("city", e.target.value)}
                                />
                            </div>
                        </div>

                        {missingZipAndCity && (
                            <p className="text-[11px] text-theme-light flex items-center gap-1.5">
                                <Info size={13} className="shrink-0 text-theme-primary" />
                                <span>
                                    {t(
                                        "voucher.creator.locationAcceptHint",
                                        "Mit PLZ und Ort erkennen Empfänger sofort, wo dein Gutschein gilt.",
                                    )}
                                </span>
                            </p>
                        )}

                        <div className="space-y-2">
                            <label
                                htmlFor="creator-service-offer"
                                className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1.5"
                            >
                                <Briefcase size={10} />
                                {t(
                                    "voucher.creator.shortOfferLabel",
                                    "Kurz-Angebot / Leistung (empfohlen)",
                                )}
                            </label>
                            <Input
                                id="creator-service-offer"
                                value={identity.serviceOffer || ""}
                                onChange={(e) => handleChange("serviceOffer", e.target.value)}
                                placeholder={t("voucher.creator.serviceOfferPlaceholder")}
                            />
                        </div>

                        <Disclosure
                            title={
                                <span className="text-xs font-bold text-theme-secondary">
                                    {t(
                                        "voucher.creator.moreDetailsTitle",
                                        "Weitere Angaben auf dem Gutschein (Firma, Anschrift & Kontakt)",
                                    )}
                                </span>
                            }
                            subtitle={
                                extendedLabels.length > 0
                                    ? t("voucher.creator.moreDetailsActiveSubtitle", {
                                          fields: extendedLabels.join(", "),
                                          defaultValue: "Enthalten: {{fields}}",
                                      })
                                    : t(
                                          "voucher.creator.moreDetailsSubtitle",
                                          "Optional – besonders sinnvoll für Selbstständige & Läden",
                                      )
                            }
                            badge={
                                extendedLabels.length > 0 ? (
                                    <span className="px-2 py-0.5 rounded-full bg-theme-primary/10 text-theme-primary text-[10px] font-black">
                                        {extendedLabels.length}
                                    </span>
                                ) : undefined
                            }
                            icon={<Building2 size={14} className="text-theme-primary" />}
                            defaultOpen={extendedLabels.length > 0}
                            toggleTestId="creator-extended-toggle"
                            contentTestId="creator-extended-content"
                            className="border border-theme-subtle rounded-2xl overflow-hidden bg-white/50"
                            buttonClassName="w-full flex items-center justify-between gap-3 p-3.5 bg-slate-50/70 hover:bg-slate-100/70 transition-colors text-left cursor-pointer"
                            contentClassName="p-4 border-t border-theme-subtle bg-white space-y-4"
                        >
                            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                                <div className="space-y-2">
                                    <label
                                        htmlFor="creator-org-simple"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                    >
                                        {t("profile.organizationCompany")}
                                    </label>
                                    <Input
                                        id="creator-org-simple"
                                        value={identity.organization || ""}
                                        onChange={(e) =>
                                            handleChange("organization", e.target.value)
                                        }
                                        placeholder={t("common.optional")}
                                    />
                                </div>
                                <div className="space-y-2">
                                    <label
                                        htmlFor="creator-community-simple"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                    >
                                        {t("profile.community")}
                                    </label>
                                    <Input
                                        id="creator-community-simple"
                                        value={identity.community || ""}
                                        onChange={(e) => handleChange("community", e.target.value)}
                                        placeholder={t("common.optional")}
                                    />
                                </div>
                            </div>

                            <div className="grid grid-cols-1 sm:grid-cols-4 gap-4">
                                <div className="sm:col-span-2 space-y-2">
                                    <label
                                        htmlFor="creator-street-simple"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                    >
                                        {t("profile.street")}
                                    </label>
                                    <Input
                                        id="creator-street-simple"
                                        value={identity.address.street || ""}
                                        onChange={(e) =>
                                            handleAddressChange("street", e.target.value)
                                        }
                                    />
                                </div>
                                <div className="space-y-2">
                                    <label
                                        htmlFor="creator-house-simple"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                    >
                                        {t("profile.houseNumber")}
                                    </label>
                                    <Input
                                        id="creator-house-simple"
                                        value={identity.address.houseNumber || ""}
                                        onChange={(e) =>
                                            handleAddressChange("houseNumber", e.target.value)
                                        }
                                    />
                                </div>
                                <div className="space-y-2">
                                    <label
                                        htmlFor="creator-country-simple"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                                    >
                                        {t("profile.country")}
                                    </label>
                                    <Input
                                        id="creator-country-simple"
                                        value={identity.address.country || ""}
                                        onChange={(e) =>
                                            handleAddressChange("country", e.target.value)
                                        }
                                    />
                                </div>
                            </div>

                            <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                                <div className="space-y-2">
                                    <label
                                        htmlFor="creator-email-simple"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1"
                                    >
                                        <Mail size={10} /> {t("profile.publicEmail")}
                                    </label>
                                    <Input
                                        id="creator-email-simple"
                                        type="email"
                                        value={identity.email || ""}
                                        onChange={(e) => handleChange("email", e.target.value)}
                                    />
                                </div>
                                <div className="space-y-2">
                                    <label
                                        htmlFor="creator-phone-simple"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1"
                                    >
                                        <Phone size={10} /> {t("profile.publicPhone")}
                                    </label>
                                    <Input
                                        id="creator-phone-simple"
                                        type="tel"
                                        value={identity.phone || ""}
                                        onChange={(e) => handleChange("phone", e.target.value)}
                                    />
                                </div>
                                <div className="space-y-2">
                                    <label
                                        htmlFor="creator-url-simple"
                                        className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1"
                                    >
                                        <Globe size={10} /> {t("profile.website")}
                                    </label>
                                    <Input
                                        id="creator-url-simple"
                                        value={identity.url || ""}
                                        onChange={(e) => handleChange("url", e.target.value)}
                                        placeholder={t("profile.websitePlaceholder")}
                                    />
                                </div>
                            </div>

                            {(identity.needs?.trim() || identity.pictureUrl?.trim()) && (
                                <div className="grid grid-cols-1 md:grid-cols-2 gap-4 pt-2 border-t border-theme-subtle/40">
                                    {identity.needs?.trim() && (
                                        <div className="space-y-2">
                                            <label
                                                htmlFor="creator-needs-simple"
                                                className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1"
                                            >
                                                <Heart size={10} />{" "}
                                                {t("voucher.creator.needsShort", "Bedarf")}
                                            </label>
                                            <Input
                                                id="creator-needs-simple"
                                                value={identity.needs || ""}
                                                onChange={(e) =>
                                                    handleChange("needs", e.target.value)
                                                }
                                            />
                                        </div>
                                    )}
                                    {identity.pictureUrl?.trim() && (
                                        <div className="space-y-2">
                                            <label
                                                htmlFor="creator-picture-simple"
                                                className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1"
                                            >
                                                <UserCircle size={10} /> {t("profile.pictureUrl")}
                                            </label>
                                            <Input
                                                id="creator-picture-simple"
                                                value={identity.pictureUrl || ""}
                                                onChange={(e) =>
                                                    handleChange("pictureUrl", e.target.value)
                                                }
                                            />
                                        </div>
                                    )}
                                </div>
                            )}
                        </Disclosure>

                        {hasCompleteName && (
                            <div className="flex justify-end">
                                <Button
                                    type="button"
                                    variant="secondary"
                                    size="sm"
                                    onClick={() => setIsEditingSimple(false)}
                                    data-testid="creator-profile-done-btn"
                                >
                                    {t("common.done", "Fertig")}
                                </Button>
                            </div>
                        )}
                    </div>
                )}

                {renderGenderField()}

                <GeoRegionEditor
                    geo={identity.geo || []}
                    onChange={(nextGeo) => onIdentityChange({ ...identity, geo: nextGeo })}
                    addressForShortcut={identity.address}
                    compact
                />
            </div>
        </Card>
    );

    const expertContent = (
        <Card
            header={
                <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                        <UserCircle size={18} className="text-theme-primary" />
                        <span className="font-black text-xs uppercase tracking-widest text-theme-primary">
                            {t("voucher.creator.yourDetails")}
                        </span>
                        <HelpIcon topic="voucherDisclosure" size={14} />
                    </div>
                    {renderActionButtons(false)}
                </div>
            }
        >
            <div className="space-y-8">
                {/* Personal Details Section */}
                <div className="space-y-4">
                    <h4 className="text-[10px] font-black text-theme-primary uppercase tracking-widest">
                        {t("voucher.creator.personalDetails")}
                    </h4>
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                        <div className="space-y-2">
                            <label
                                htmlFor="creator-first-name"
                                className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                            >
                                {t("voucher.creator.firstNameRequired")}
                            </label>
                            <Input
                                id="creator-first-name"
                                ref={firstNameRef}
                                value={identity.firstName}
                                onChange={(e) => handleChange("firstName", e.target.value)}
                                className={errors.firstName ? "border-rose-500" : ""}
                            />
                        </div>
                        <div className="space-y-2">
                            <label
                                htmlFor="creator-last-name"
                                className="text-[10px] font-black text-theme-light uppercase tracking-widest"
                            >
                                {t("voucher.creator.lastNameRequired")}
                            </label>
                            <Input
                                id="creator-last-name"
                                ref={lastNameRef}
                                value={identity.lastName}
                                onChange={(e) => handleChange("lastName", e.target.value)}
                                className={errors.lastName ? "border-rose-500" : ""}
                            />
                        </div>
                    </div>
                    <div
                        className={`grid grid-cols-1 gap-4 ${requiresGender ? "md:grid-cols-3" : "md:grid-cols-2"}`}
                    >
                        {renderGenderField()}
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                                {t("profile.community")}
                            </label>
                            <Input
                                value={identity.community || ""}
                                onChange={(e) => handleChange("community", e.target.value)}
                                placeholder={t("common.optional")}
                            />
                        </div>
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                                {t("profile.organizationCompany")}
                            </label>
                            <Input
                                value={identity.organization || ""}
                                onChange={(e) => handleChange("organization", e.target.value)}
                                placeholder={t("common.optional")}
                            />
                        </div>
                    </div>
                </div>

                {/* Address & Location Section */}
                <div className="border-t border-theme-subtle/40 pt-6 space-y-4">
                    <h4 className="text-[10px] font-black text-theme-primary uppercase tracking-widest">
                        {t("voucher.creator.addressSection")}
                    </h4>
                    <div className="grid grid-cols-4 gap-4">
                        <div className="col-span-3 space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                                {t("profile.street")}
                            </label>
                            <Input
                                value={identity.address.street || ""}
                                onChange={(e) => handleAddressChange("street", e.target.value)}
                            />
                        </div>
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                                {t("profile.houseNumber")}
                            </label>
                            <Input
                                value={identity.address.houseNumber || ""}
                                onChange={(e) =>
                                    handleAddressChange("houseNumber", e.target.value)
                                }
                            />
                        </div>
                    </div>
                    <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                                {t("profile.zipCode")}
                            </label>
                            <Input
                                value={identity.address.zipCode || ""}
                                onChange={(e) => handleAddressChange("zipCode", e.target.value)}
                            />
                        </div>
                        <div className="col-span-1 md:col-span-2 space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                                {t("profile.city")}
                            </label>
                            <Input
                                value={identity.address.city || ""}
                                onChange={(e) => handleAddressChange("city", e.target.value)}
                            />
                        </div>
                    </div>
                    <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest">
                                {t("profile.country")}
                            </label>
                            <Input
                                value={identity.address.country || ""}
                                onChange={(e) => handleAddressChange("country", e.target.value)}
                            />
                        </div>
                    </div>
                    <GeoRegionEditor
                        geo={identity.geo || []}
                        onChange={(nextGeo) => onIdentityChange({ ...identity, geo: nextGeo })}
                        addressForShortcut={identity.address}
                        compact
                    />
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-6 pt-4 border-t border-theme-subtle/40">
                    <div className="space-y-6">
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1.5">
                                <Mail size={10} /> {t("profile.publicEmail")}
                            </label>
                            <Input
                                type="email"
                                value={identity.email || ""}
                                onChange={(e) => handleChange("email", e.target.value)}
                            />
                        </div>
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1.5">
                                <Phone size={10} /> {t("profile.publicPhone")}
                            </label>
                            <Input
                                type="tel"
                                value={identity.phone || ""}
                                onChange={(e) => handleChange("phone", e.target.value)}
                            />
                        </div>
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1.5">
                                <Globe size={10} /> {t("profile.website")}
                            </label>
                            <Input
                                value={identity.url || ""}
                                onChange={(e) => handleChange("url", e.target.value)}
                                placeholder={t("profile.websitePlaceholder")}
                            />
                        </div>
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1.5">
                                <UserCircle size={10} /> {t("profile.pictureUrl")}
                            </label>
                            <Input
                                value={identity.pictureUrl || ""}
                                onChange={(e) => handleChange("pictureUrl", e.target.value)}
                                placeholder={t("profile.pictureUrlPlaceholder")}
                            />
                        </div>
                    </div>
                    <div className="space-y-6">
                        <div className="space-y-2">
                            <label className="text-[10px] font-black text-theme-light uppercase tracking-widest flex items-center gap-1.5">
                                <Briefcase size={10} /> {t("profile.serviceOffer")}
                            </label>
                            <textarea
                                value={identity.serviceOffer || ""}
                                onChange={(e) => handleChange("serviceOffer", e.target.value)}
                                className="w-full bg-white border border-theme-subtle rounded-2xl px-4 py-3 text-xs font-medium text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft transition-all min-h-[140px]"
                                placeholder={t("voucher.creator.serviceOfferPlaceholder")}
                            />
                        </div>
                        <div className="border border-theme-subtle rounded-2xl p-4 bg-bg-app/40 space-y-3">
                            <button
                                type="button"
                                onClick={() => setIsNeedsExpanded(!isNeedsExpanded)}
                                className="w-full flex items-center justify-between text-left text-xs font-bold text-theme-secondary hover:text-theme-primary transition-colors"
                            >
                                <span className="flex items-center gap-1.5">
                                    <Heart size={14} className="text-theme-primary" />
                                    <span>
                                        {t(
                                            "voucher.creator.needsLabel",
                                            "Was ich im Gegenzug gebrauchen kann (optional)",
                                        )}
                                    </span>
                                </span>
                                {isNeedsExpanded ? (
                                    <ChevronUp size={16} />
                                ) : (
                                    <ChevronDown size={16} />
                                )}
                            </button>
                            {isNeedsExpanded && (
                                <div className="pt-2 animate-in fade-in duration-200">
                                    <textarea
                                        value={identity.needs || ""}
                                        onChange={(e) => handleChange("needs", e.target.value)}
                                        className="w-full bg-white border border-theme-subtle rounded-2xl px-4 py-3 text-xs font-medium text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none shadow-inner-soft transition-all min-h-[100px]"
                                        placeholder={t("voucher.creator.needsPlaceholder")}
                                    />
                                </div>
                            )}
                        </div>
                    </div>
                </div>

                {/* Bottom hint for profile unification */}
                <div className="mt-6 pt-4 border-t border-theme-subtle/50 flex items-center gap-2 text-xs text-theme-light">
                    <Info size={15} className="shrink-0 text-theme-primary" />
                    <span>
                        {t(
                            "voucher.creator.voucherOnlyHint",
                            "Änderungen hier gelten nur für diesen Gutschein. Dein Profil bearbeitest du im Marktplatz.",
                        )}
                    </span>
                </div>
            </div>
        </Card>
    );

    return (
        <ExpertTabsLayout
            simpleContent={simpleContent}
            expertContent={expertContent}
        />
    );
}
