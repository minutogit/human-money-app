import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
    ArrowLeftRight,
    ChevronDown,
    ChevronRight,
    Clock,
    ExternalLink,
    Info,
    Scale,
    ShieldCheck,
    Users,
} from "lucide-react";
import { voucherService } from "../../services/voucherService";
import { useNavigation } from "../../context/NavigationContext";
import {
    EndorsementCounterpartySummary,
    EndorsementGroup,
    EndorsementOverview,
    EndorsementVoucherEntry,
} from "../../types";
import { translateSignatureRole } from "../../utils/signatureHints";
import { formatDate } from "../../utils/format";
import { stringifyError, translateError } from "../../utils/errorHelper";
import { AlertBanner } from "../ui/AlertBanner";
import { Button } from "../ui/Button";
import { Card } from "../ui/Card";
import { Advanced } from "../ui/Advanced";
import { TechId } from "../ui/TechId";

type PillTone = "success" | "warning" | "info" | "neutral";

function TonePill({ tone, children }: { tone: PillTone; children: ReactNode }) {
    const toneClass: Record<PillTone, string> = {
        success: "bg-emerald-100 text-emerald-800 border-emerald-200",
        warning: "bg-amber-100 text-amber-900 border-amber-200",
        info: "bg-sky-100 text-sky-900 border-sky-200",
        neutral: "bg-slate-100 text-slate-700 border-slate-200",
    };
    return (
        <span
            className={`inline-flex items-center px-2 py-0.5 rounded-full text-[11px] font-bold border ${toneClass[tone]}`}
        >
            {children}
        </span>
    );
}

interface EndorsementsTabProps {
    externalState?: {
        loading: boolean;
        overview: EndorsementOverview | null;
        error: string | null;
    };
    onOpenVoucherDetails?: (localInstanceId: string) => void;
}

function classifySignedDecimal(raw: string): { sign: -1 | 0 | 1; abs: string } {
    const trimmed = raw.trim();
    if (!trimmed) return { sign: 0, abs: "0" };
    const neg = trimmed.startsWith("-");
    const abs = neg ? trimmed.slice(1) : trimmed;
    if (/^0(?:\.0+)?$/.test(abs)) {
        return { sign: 0, abs: "0" };
    }
    return { sign: neg ? -1 : 1, abs };
}

function standardKey(g: Pick<EndorsementGroup, "standardUuid" | "isTestVoucher">): string {
    return `${g.standardUuid}::${g.isTestVoucher ? "test" : "real"}`;
}

export function EndorsementsTab({ externalState, onOpenVoucherDetails }: EndorsementsTabProps) {
    const { t } = useTranslation();
    const { navigate, appState } = useNavigation();

    const [localOverview, setLocalOverview] = useState<EndorsementOverview | null>(null);
    const [localLoading, setLocalLoading] = useState(externalState === undefined);
    const [localErrorMsg, setLocalErrorMsg] = useState<string>("");

    const [activeOnly, setActiveOnly] = useState<boolean>(true);
    const [viewMode, setViewMode] = useState<"person" | "expiry">("person");
    const [selectedStandardKey, setSelectedStandardKey] = useState<string>("");
    const [selectedRole, setSelectedRole] = useState<string>("");
    const [expandedCounterparties, setExpandedCounterparties] = useState<Record<string, boolean>>({});

    useEffect(() => {
        if (externalState !== undefined) {
            return;
        }
        let active = true;
        setLocalLoading(true);
        voucherService
            .getEndorsementOverview()
            .then((res) => {
                if (!active) return;
                setLocalOverview(res);
                setLocalErrorMsg("");
            })
            .catch((e) => {
                if (!active) return;
                setLocalErrorMsg(translateError(e, t) || stringifyError(e));
            })
            .finally(() => {
                if (active) setLocalLoading(false);
            });
        return () => {
            active = false;
        };
    }, [externalState, t]);

    const overview = externalState !== undefined ? externalState.overview : localOverview;
    const loading = externalState !== undefined ? externalState.loading : localLoading;
    const errorMsg = externalState !== undefined ? (externalState.error ?? "") : localErrorMsg;

    const groups = useMemo(() => overview?.groups ?? [], [overview]);

    const uniqueStandards = useMemo(() => {
        const seen = new Map<
            string,
            {
                key: string;
                standardUuid: string;
                displayStandardName: string;
                displayCurrency: string;
                isTestVoucher: boolean;
                roles: string[];
            }
        >();
        for (const g of groups) {
            const k = standardKey(g);
            const existing = seen.get(k);
            if (!existing) {
                seen.set(k, {
                    key: k,
                    standardUuid: g.standardUuid,
                    displayStandardName: g.displayStandardName,
                    displayCurrency: g.displayCurrency,
                    isTestVoucher: g.isTestVoucher,
                    roles: [g.role],
                });
            } else if (!existing.roles.includes(g.role)) {
                existing.roles.push(g.role);
            }
        }
        return Array.from(seen.values());
    }, [groups]);

    const effectiveStandardKey = useMemo(() => {
        if (uniqueStandards.some((s) => s.key === selectedStandardKey)) {
            return selectedStandardKey;
        }
        return uniqueStandards[0]?.key ?? "";
    }, [uniqueStandards, selectedStandardKey]);

    const groupsForStandard = useMemo(
        () => groups.filter((g) => standardKey(g) === effectiveStandardKey),
        [groups, effectiveStandardKey],
    );

    const selectedGroup: EndorsementGroup | undefined = useMemo(() => {
        return (
            groupsForStandard.find((g) => g.role === selectedRole) ??
            groupsForStandard[0]
        );
    }, [groupsForStandard, selectedRole]);

    const openVoucher = (localInstanceId: string) => {
        if (onOpenVoucherDetails) {
            onOpenVoucherDetails(localInstanceId);
        } else {
            navigate({ view: "voucher_details", voucherId: localInstanceId, previousView: appState });
        }
    };

    const toggleCounterparty = (keyHex: string) => {
        setExpandedCounterparties((prev) => ({
            ...prev,
            [keyHex]: !prev[keyHex],
        }));
    };

    const summaryStats = useMemo(() => {
        if (!selectedGroup) {
            return { givenAmount: "0", givenCount: 0, receivedAmount: "0", receivedCount: 0 };
        }
        if (activeOnly) {
            return {
                givenAmount: selectedGroup.givenActiveTotal,
                givenCount: selectedGroup.givenActiveCount,
                receivedAmount: selectedGroup.receivedActiveTotal,
                receivedCount: selectedGroup.receivedActiveCount,
            };
        }
        return {
            givenAmount: selectedGroup.givenAllTotal,
            givenCount: selectedGroup.givenAllCount,
            receivedAmount: selectedGroup.receivedAllTotal,
            receivedCount: selectedGroup.receivedAllCount,
        };
    }, [selectedGroup, activeOnly]);

    const visibleCounterparties = useMemo(() => {
        if (!selectedGroup) return [];
        return selectedGroup.counterparties
            .map((cp) => {
                const filteredEntries = activeOnly
                    ? cp.entries.filter((e) => e.status === "active")
                    : cp.entries;
                return { cp, filteredEntries };
            })
            .filter(({ filteredEntries }) => filteredEntries.length > 0);
    }, [selectedGroup, activeOnly]);

    const visibleExpiryEntries = useMemo(() => {
        if (!selectedGroup) return [];
        const base = activeOnly
            ? selectedGroup.allEntries.filter((e) => e.status === "active")
            : [...selectedGroup.allEntries];
        return base.sort((a, b) => {
            const ta = Date.parse(a.validUntil);
            const tb = Date.parse(b.validUntil);
            if (Number.isFinite(ta) && Number.isFinite(tb) && ta !== tb) {
                return ta - tb;
            }
            return a.validUntil.localeCompare(b.validUntil);
        });
    }, [selectedGroup, activeOnly]);

    if (loading) {
        return (
            <div
                data-testid="endorsements-loading-state"
                className="py-12 text-center text-sm font-medium text-theme-light animate-pulse"
            >
                {t("common.loading")}
            </div>
        );
    }

    if (errorMsg) {
        return (
            <AlertBanner variant="error" data-testid="endorsements-error-banner">
                {errorMsg}
            </AlertBanner>
        );
    }

    const ownDraftsCount = overview?.ownIncompleteDraftsCount ?? 0;

    if (groups.length === 0) {
        return (
            <div className="space-y-4">
                {ownDraftsCount > 0 && (
                    <AlertBanner variant="info" data-testid="endorsements-drafts-banner">
                        {t("wallet.endorsements.draftsPendingBanner", { count: ownDraftsCount })}
                    </AlertBanner>
                )}
                <div
                    data-testid="endorsements-empty-state"
                    className="text-center py-16 px-6 bg-white/50 rounded-3xl border-2 border-dashed border-theme-subtle/50 space-y-3"
                >
                    <Scale size={32} className="mx-auto text-theme-light opacity-60" />
                    <h3 className="text-lg font-bold text-theme-primary">
                        {t("wallet.endorsements.emptyTitle")}
                    </h3>
                    <p className="text-sm text-theme-light max-w-md mx-auto">
                        {t("wallet.endorsements.emptyDesc")}
                    </p>
                </div>
            </div>
        );
    }

    const renderEntryStatusBadge = (entry: EndorsementVoucherEntry) => {
        if (entry.isQuarantined) {
            return <TonePill tone="warning">{t("voucher.statusQuarantined")}</TonePill>;
        }
        if (entry.status === "draft") {
            return <TonePill tone="warning">{t("wallet.endorsements.draftBadge")}</TonePill>;
        }
        if (entry.isFullyRedeemed) {
            return <TonePill tone="neutral">{t("wallet.endorsements.settledBadge")}</TonePill>;
        }
        if (entry.status === "expiredOrSettled") {
            return <TonePill tone="neutral">{t("wallet.endorsements.expiredOrSettledBadge")}</TonePill>;
        }
        return <TonePill tone="success">{t("voucher.statusActive")}</TonePill>;
    };

    const computeCounterpartyMetrics = (cp: EndorsementCounterpartySummary) => {
        if (activeOnly) {
            return {
                givenAmount: cp.givenActiveAmount,
                givenCount: cp.givenActiveCount,
                receivedAmount: cp.receivedActiveAmount,
                receivedCount: cp.receivedActiveCount,
                netBalance: cp.netActiveBalance,
            };
        }
        return {
            givenAmount: cp.givenAllAmount,
            givenCount: cp.givenAllCount,
            receivedAmount: cp.receivedAllAmount,
            receivedCount: cp.receivedAllCount,
            netBalance: cp.netAllBalance,
        };
    };

    return (
        <div className="space-y-6" data-testid="endorsements-tab-content">
            {ownDraftsCount > 0 && (
                <AlertBanner variant="info" data-testid="endorsements-drafts-banner">
                    {t("wallet.endorsements.draftsPendingBanner", { count: ownDraftsCount })}
                </AlertBanner>
            )}

            {(uniqueStandards.length > 1 || groupsForStandard.length > 0) && (
                <Card className="p-4 space-y-3">
                    {uniqueStandards.length > 1 && (
                        <div className="flex flex-wrap items-center gap-2">
                            <span className="text-[11px] font-black uppercase tracking-wider text-theme-light mr-1">
                                {t("voucher.standardLabel")}:
                            </span>
                            {uniqueStandards.map((std) => {
                                const isSelected = std.key === effectiveStandardKey;
                                return (
                                    <button
                                        key={std.key}
                                        type="button"
                                        data-testid={`endorsement-std-${std.key}`}
                                        onClick={() => {
                                            setSelectedStandardKey(std.key);
                                            setSelectedRole(std.roles[0] ?? "");
                                        }}
                                        className={`inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full text-xs font-bold transition-all border ${
                                            isSelected
                                                ? "bg-theme-primary text-white border-theme-primary shadow-sm"
                                                : "bg-white text-theme-secondary border-theme-subtle hover:border-theme-primary/40"
                                        }`}
                                    >
                                        <span>{std.displayStandardName}</span>
                                        {std.isTestVoucher && (
                                            <span className="px-1.5 py-0.5 rounded bg-amber-100 text-amber-800 text-[9px] font-black uppercase">
                                                {t("voucher.mode.test")}
                                            </span>
                                        )}
                                        {std.roles.length > 1 && !isSelected && (
                                            <span className="text-[10px] opacity-75">
                                                {t("wallet.endorsements.otherRoleCount", { count: std.roles.length - 1 })}
                                            </span>
                                        )}
                                    </button>
                                );
                            })}
                        </div>
                    )}

                    {groupsForStandard.length > 0 && (
                        <div className={`flex flex-wrap items-center justify-between gap-3 ${uniqueStandards.length > 1 ? 'pt-2 border-t border-theme-subtle/40' : ''}`}>
                            {groupsForStandard.length > 1 ? (
                                <div className="flex flex-wrap items-center gap-2">
                                    <span className="text-[11px] font-black uppercase tracking-wider text-theme-light mr-1">
                                        {t("wallet.endorsements.roleFilterLabel")}
                                    </span>
                                    {groupsForStandard.map((g) => {
                                        const isSelected = selectedGroup?.role === g.role;
                                        return (
                                            <button
                                                key={g.role}
                                                type="button"
                                                data-testid={`endorsement-role-${g.role}`}
                                                onClick={() => setSelectedRole(g.role)}
                                                className={`inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full text-xs font-bold transition-all border ${
                                                    isSelected
                                                        ? g.carriesLiability
                                                            ? "bg-amber-600 text-white border-amber-600 shadow-sm"
                                                            : "bg-sky-700 text-white border-sky-700 shadow-sm"
                                                        : "bg-white text-theme-secondary border-theme-subtle hover:border-theme-primary/40"
                                                }`}
                                            >
                                                <ShieldCheck size={12} />
                                                <span>{translateSignatureRole(g.role, t)}</span>
                                            </button>
                                        );
                                    })}
                                </div>
                            ) : (
                                <div className="flex items-center gap-2 text-xs font-bold text-theme-secondary">
                                    <ShieldCheck size={13} className="text-theme-primary" />
                                    <span>{translateSignatureRole(groupsForStandard[0].role, t)}</span>
                                </div>
                            )}

                        <div className="flex flex-wrap items-center gap-2">
                            <button
                                type="button"
                                data-testid="endorsements-active-toggle"
                                aria-pressed={activeOnly}
                                onClick={() => setActiveOnly((v) => !v)}
                                className={`inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full text-xs font-bold border transition-all ${
                                    activeOnly
                                        ? "bg-emerald-50 text-emerald-800 border-emerald-300"
                                        : "bg-white text-theme-light border-theme-subtle"
                                }`}
                            >
                                <span>{activeOnly ? "✓" : "○"}</span>
                                <span>{t("wallet.endorsements.activeOnlyToggle")}</span>
                            </button>

                            <div className="inline-flex rounded-full bg-theme-subtle/30 p-0.5 border border-theme-subtle/50">
                                <button
                                    type="button"
                                    data-testid="endorsements-view-person"
                                    onClick={() => setViewMode("person")}
                                    className={`inline-flex items-center gap-1 px-3 py-1 rounded-full text-xs font-bold transition-all ${
                                        viewMode === "person"
                                            ? "bg-white text-theme-primary shadow-sm"
                                            : "text-theme-light hover:text-theme-secondary"
                                    }`}
                                >
                                    <Users size={12} />
                                    <span>{t("wallet.endorsements.viewByPerson")}</span>
                                </button>
                                <button
                                    type="button"
                                    data-testid="endorsements-view-expiry"
                                    onClick={() => setViewMode("expiry")}
                                    className={`inline-flex items-center gap-1 px-3 py-1 rounded-full text-xs font-bold transition-all ${
                                        viewMode === "expiry"
                                            ? "bg-white text-theme-primary shadow-sm"
                                            : "text-theme-light hover:text-theme-secondary"
                                    }`}
                                >
                                    <Clock size={12} />
                                    <span>{t("wallet.endorsements.viewByExpiry")}</span>
                                </button>
                            </div>
                        </div>
                    </div>
                    )}
                </Card>
            )}

            {/* 2-Card Reciprocity Scale */}
            {selectedGroup && (
                <div className="space-y-2.5">
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                        <Card
                            data-testid="endorsement-summary-given"
                            className={`p-5 border-l-4 ${
                                selectedGroup.carriesLiability ? "border-l-amber-500" : "border-l-sky-500"
                            }`}
                        >
                            <div className="text-xs font-bold uppercase tracking-wider text-theme-light">
                                {selectedGroup.carriesLiability
                                    ? t("wallet.endorsements.givenCardLabelLiability")
                                    : t("wallet.endorsements.givenCardLabelNonLiability")}
                            </div>
                            <div className="mt-1.5 text-2xl font-black text-theme-primary tabular-nums">
                                {selectedGroup.carriesLiability
                                    ? `${summaryStats.givenAmount} ${selectedGroup.displayCurrency}`
                                    : t("wallet.endorsements.voucherCount", { count: summaryStats.givenCount })}
                            </div>
                            <div className="mt-1 text-xs font-medium text-theme-secondary">
                                {selectedGroup.carriesLiability
                                    ? t("wallet.endorsements.voucherCount", { count: summaryStats.givenCount })
                                    : `${summaryStats.givenAmount} ${selectedGroup.displayCurrency}`}
                            </div>
                        </Card>

                        <Card
                            data-testid="endorsement-summary-received"
                            className="p-5 border-l-4 border-l-emerald-500"
                        >
                            <div className="text-xs font-bold uppercase tracking-wider text-theme-light">
                                {selectedGroup.carriesLiability
                                    ? t("wallet.endorsements.receivedCardLabelLiability")
                                    : t("wallet.endorsements.receivedCardLabelNonLiability")}
                            </div>
                            <div className="mt-1.5 text-2xl font-black text-theme-primary tabular-nums">
                                {selectedGroup.carriesLiability
                                    ? `${summaryStats.receivedAmount} ${selectedGroup.displayCurrency}`
                                    : t("wallet.endorsements.voucherCount", { count: summaryStats.receivedCount })}
                            </div>
                            <div className="mt-1 text-xs font-medium text-theme-secondary">
                                {selectedGroup.carriesLiability
                                    ? t("wallet.endorsements.voucherCount", { count: summaryStats.receivedCount })
                                    : `${summaryStats.receivedAmount} ${selectedGroup.displayCurrency}`}
                            </div>
                        </Card>
                    </div>

                    <div className="flex items-start gap-2 px-3 py-2 rounded-xl bg-theme-surface/60 text-[11px] text-theme-light leading-relaxed">
                        <Info size={14} className="shrink-0 mt-0.5" />
                        <span>
                            {selectedGroup.carriesLiability
                                ? t("wallet.endorsements.liabilityScopeNote")
                                : t("wallet.endorsements.nonLiabilityScopeNote")}
                        </span>
                    </div>
                </div>
            )}

            {/* Main List: By Person or By Expiry */}
            {selectedGroup && viewMode === "person" && (
                <div className="space-y-3" data-testid="endorsements-person-list">
                    {visibleCounterparties.length === 0 ? (
                        <div className="p-8 text-center text-sm text-theme-light bg-white/40 rounded-2xl border border-theme-subtle/40">
                            {t("wallet.endorsements.filterNoMatches")}
                        </div>
                    ) : (
                        visibleCounterparties.map(({ cp, filteredEntries }) => {
                            const metrics = computeCounterpartyMetrics(cp);
                            let reciprocitySign: -1 | 0 | 1;
                            let diffLabel: string;
                            let givenPct: number;

                            if (selectedGroup.carriesLiability) {
                                // Align with Core's net balance convention (`received - given`):
                                // negative => you give more; positive => you receive more.
                                const netInfo = classifySignedDecimal(metrics.netBalance);
                                reciprocitySign = netInfo.sign;
                                diffLabel = `${netInfo.abs} ${selectedGroup.displayCurrency}`;
                                const givenNum = Number(metrics.givenAmount);
                                const receivedNum = Number(metrics.receivedAmount);
                                const totalNum = givenNum + receivedNum;
                                givenPct =
                                    Number.isFinite(givenNum) &&
                                    Number.isFinite(receivedNum) &&
                                    totalNum > 0
                                        ? Math.trunc((givenNum / totalNum) * 100)
                                        : 50;
                            } else {
                                const netCount = metrics.receivedCount - metrics.givenCount;
                                reciprocitySign = netCount === 0 ? 0 : netCount < 0 ? -1 : 1;
                                diffLabel = t("wallet.endorsements.voucherCount", {
                                    count: Math.abs(netCount),
                                });
                                const totalCount = metrics.givenCount + metrics.receivedCount;
                                givenPct =
                                    totalCount > 0
                                        ? Math.trunc((metrics.givenCount * 100) / totalCount)
                                        : 50;
                            }
                            const isExpanded = Boolean(expandedCounterparties[cp.counterpartyKeyHex]);

                            let reciprocityBadge: ReactNode;
                            if (reciprocitySign === 0) {
                                reciprocityBadge = (
                                    <TonePill tone="success">{t("wallet.endorsements.balancedLabel")}</TonePill>
                                );
                            } else if (reciprocitySign < 0) {
                                reciprocityBadge = (
                                    <TonePill tone="warning">
                                        {t("wallet.endorsements.netMoreGiven", { amount: diffLabel })}
                                    </TonePill>
                                );
                            } else {
                                reciprocityBadge = (
                                    <TonePill tone="info">
                                        {t("wallet.endorsements.netMoreReceived", { amount: diffLabel })}
                                    </TonePill>
                                );
                            }

                            return (
                                <Card key={cp.counterpartyKeyHex} className="overflow-hidden">
                                    <div className="p-4 hover:bg-theme-surface/40 transition-colors space-y-3">
                                        <div className="flex flex-wrap items-center justify-between gap-2">
                                            <div className="flex flex-wrap items-center gap-2 min-w-0 flex-1">
                                                <button
                                                    type="button"
                                                    data-testid={`counterparty-toggle-${cp.counterpartyKeyHex}`}
                                                    onClick={() => toggleCounterparty(cp.counterpartyKeyHex)}
                                                    className="flex items-center gap-2 min-w-0 text-left font-bold text-sm text-theme-primary hover:underline"
                                                >
                                                    {isExpanded ? <ChevronDown size={16} className="shrink-0" /> : <ChevronRight size={16} className="shrink-0" />}
                                                    <span className="break-words">
                                                        {cp.counterpartyName || t("wallet.endorsements.unknownPerson")}
                                                    </span>
                                                </button>
                                                <Advanced>
                                                    <div className="shrink-0">
                                                        <TechId value={cp.counterpartyDid} kind="did" compact truncateMiddle />
                                                    </div>
                                                </Advanced>
                                            </div>
                                            {reciprocityBadge}
                                        </div>

                                        <div className="space-y-1.5">
                                            <div className="flex items-center justify-between text-xs font-semibold text-theme-secondary tabular-nums">
                                                <span>
                                                    {t("wallet.endorsements.givenDirectionLabel")}:{" "}
                                                    {selectedGroup.carriesLiability
                                                        ? `${metrics.givenAmount} ${selectedGroup.displayCurrency}`
                                                        : t("wallet.endorsements.voucherCount", { count: metrics.givenCount })}
                                                </span>
                                                <ArrowLeftRight size={12} className="text-theme-light" />
                                                <span>
                                                    {t("wallet.endorsements.receivedDirectionLabel")}:{" "}
                                                    {selectedGroup.carriesLiability
                                                        ? `${metrics.receivedAmount} ${selectedGroup.displayCurrency}`
                                                        : t("wallet.endorsements.voucherCount", { count: metrics.receivedCount })}
                                                </span>
                                            </div>
                                            <div className="h-2 w-full rounded-full bg-emerald-200/80 overflow-hidden flex">
                                                <div
                                                    className="h-full bg-amber-400 transition-all"
                                                    style={{ width: `${givenPct}%` }}
                                                />
                                            </div>
                                        </div>
                                    </div>

                                    {isExpanded && (
                                        <div className="border-t border-theme-subtle/40 bg-theme-surface/30 divide-y divide-theme-subtle/30">
                                            {filteredEntries.map((entry) => (
                                                <div
                                                    key={`${entry.localInstanceId}-${entry.direction}-${entry.role}-${entry.counterpartyDid}`}
                                                    className="p-3.5 flex flex-wrap items-center justify-between gap-3"
                                                >
                                                    <div className="space-y-1 min-w-0">
                                                        <div className="flex flex-wrap items-center gap-2">
                                                            <TonePill tone={entry.direction === "given" ? "warning" : "info"}>
                                                                {entry.direction === "given"
                                                                    ? t("wallet.endorsements.givenDirectionLabel")
                                                                    : t("wallet.endorsements.receivedDirectionLabel")}
                                                            </TonePill>
                                                            <span className="text-xs font-black text-theme-primary tabular-nums">
                                                                {entry.nominalAmount} {selectedGroup.displayCurrency}
                                                            </span>
                                                            {renderEntryStatusBadge(entry)}
                                                            <span className="text-[11px] text-theme-light">
                                                                {t("wallet.endorsements.validUntilShort", {
                                                                    date: formatDate(entry.validUntil),
                                                                })}
                                                            </span>
                                                        </div>
                                                        {entry.statement && (
                                                            <p className="text-xs italic text-theme-secondary">
                                                                &ldquo;{entry.statement}&rdquo;
                                                            </p>
                                                        )}
                                                    </div>
                                                    <Button
                                                        variant="outline"
                                                        size="sm"
                                                        data-testid={`open-endorsement-${entry.localInstanceId}`}
                                                        onClick={() => openVoucher(entry.localInstanceId)}
                                                        className="gap-1.5"
                                                    >
                                                        <span>{t("wallet.endorsements.openDetails")}</span>
                                                        <ExternalLink size={12} />
                                                    </Button>
                                                </div>
                                            ))}
                                        </div>
                                    )}
                                </Card>
                            );
                        })
                    )}
                </div>
            )}

            {selectedGroup && viewMode === "expiry" && (
                <div className="space-y-2.5" data-testid="endorsements-expiry-list">
                    {visibleExpiryEntries.length === 0 ? (
                        <div className="p-8 text-center text-sm text-theme-light bg-white/40 rounded-2xl border border-theme-subtle/40">
                            {t("wallet.endorsements.filterNoMatches")}
                        </div>
                    ) : (
                        visibleExpiryEntries.map((entry) => (
                            <Card
                                key={`${entry.localInstanceId}-${entry.direction}-${entry.role}-${entry.counterpartyDid}`}
                                className="p-4 flex flex-wrap items-center justify-between gap-3"
                            >
                                <div className="space-y-1 min-w-0">
                                    <div className="flex flex-wrap items-center gap-2">
                                        <TonePill tone={entry.direction === "given" ? "warning" : "info"}>
                                            {entry.direction === "given"
                                                ? t("wallet.endorsements.givenDirectionLabel")
                                                : t("wallet.endorsements.receivedDirectionLabel")}
                                        </TonePill>
                                        <span className="font-bold text-sm text-theme-primary">
                                            {entry.counterpartyName || t("wallet.endorsements.unknownPerson")}
                                        </span>
                                        <span className="text-xs font-black text-theme-secondary tabular-nums">
                                            {entry.nominalAmount} {selectedGroup.displayCurrency}
                                        </span>
                                        {renderEntryStatusBadge(entry)}
                                    </div>
                                    <div className="text-xs text-theme-light">
                                        {t("wallet.endorsements.validUntilShort", {
                                            date: formatDate(entry.validUntil),
                                        })}
                                    </div>
                                    {entry.statement && (
                                        <p className="text-xs italic text-theme-secondary">
                                            &ldquo;{entry.statement}&rdquo;
                                        </p>
                                    )}
                                </div>
                                <Button
                                    variant="outline"
                                    size="sm"
                                    data-testid={`open-expiry-endorsement-${entry.localInstanceId}-${entry.counterpartyDid}`}
                                    onClick={() => openVoucher(entry.localInstanceId)}
                                    className="gap-1.5"
                                >
                                    <span>{t("wallet.endorsements.openDetails")}</span>
                                    <ExternalLink size={12} />
                                </Button>
                            </Card>
                        ))
                    )}
                </div>
            )}
        </div>
    );
}
