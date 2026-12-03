// src/components/wot/WotTrustCircleCard.tsx
import React, { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, Users } from 'lucide-react';
import type { WotSummaryDto } from '../../types';

export interface WotTrustCircleCardProps {
    wotSummary: WotSummaryDto | null;
    contactsCount: number;
    defaultOpen?: boolean;
}

export interface WotNetworkPillProps {
    wotSummary: WotSummaryDto | null;
    contactsCount: number;
    isOpen: boolean;
    onToggle: () => void;
}

export interface WotTrustCircleDetailsProps {
    wotSummary: WotSummaryDto | null;
    contactsCount: number;
    className?: string;
}

interface OrbitNode {
    x: number;
    y: number;
    fill: string;
}

function buildOrbitNodes(
    count: number,
    cx: number,
    cy: number,
    radius: number,
    colors: string[],
    angleOffset: number,
): OrbitNode[] {
    if (count <= 0) return [];
    const nodes: OrbitNode[] = [];
    for (let i = 0; i < count; i++) {
        const angle = angleOffset + (2 * Math.PI * i) / count;
        nodes.push({
            x: Number((cx + radius * Math.cos(angle)).toFixed(2)),
            y: Number((cy + radius * Math.sin(angle)).toFixed(2)),
            fill: colors[i] ?? '#0ea5e9',
        });
    }
    return nodes;
}

function useTrustCircleData(wotSummary: WotSummaryDto | null, contactsCount: number) {
    const { t } = useTranslation();

    const directTrusted = wotSummary?.ratedContactsCount ?? 0;
    const hasTierSplit =
        wotSummary?.friendsOfFriendsCount !== undefined ||
        wotSummary?.furtherReachableCount !== undefined;
    const friendsOfFriends = wotSummary?.friendsOfFriendsCount ?? 0;
    const furtherReachable = wotSummary?.furtherReachableCount ?? 0;
    const extendedReachable =
        wotSummary?.extendedReachableCount ??
        (hasTierSplit ? friendsOfFriends + furtherReachable : 0);
    const totalReachable = wotSummary?.reachableNetworkCount ?? directTrusted;

    const closeCount = wotSummary?.closeConfidantsCount ?? 0;
    const friendsCount = wotSummary?.friendsCount ?? 0;
    const acquaintancesCount =
        wotSummary?.acquaintancesCount ??
        Math.max(0, directTrusted - closeCount - friendsCount);

    const isHidden = contactsCount === 0 && totalReachable === 0;

    const innerColors = useMemo(() => {
        const list: string[] = [];
        const maxInner = 12;
        const pushTier = (n: number, color: string) => {
            for (let i = 0; i < n && list.length < maxInner; i++) {
                list.push(color);
            }
        };
        pushTier(closeCount, '#059669');
        pushTier(friendsCount, '#0d9488');
        pushTier(acquaintancesCount, '#0284c7');
        return list;
    }, [closeCount, friendsCount, acquaintancesCount]);

    const innerNodes = useMemo(
        () => buildOrbitNodes(innerColors.length, 60, 44, 21, innerColors, -Math.PI / 2),
        [innerColors],
    );

    const outerDotCount = Math.min(16, extendedReachable);
    const outerNodes = useMemo(
        () =>
            buildOrbitNodes(
                outerDotCount,
                60,
                44,
                36,
                Array.from({ length: outerDotCount }, () => '#94a3b8'),
                -Math.PI / 3,
            ),
        [outerDotCount],
    );

    const totalLabel = t('contacts.trustCircleTotalPeople', {
        count: totalReachable,
        defaultValue: `${totalReachable} erreichbare Menschen`,
    });

    const directLabel = t('contacts.trustCircleDirect', {
        count: directTrusted,
        defaultValue: `${directTrusted} direkt vertraut`,
    });

    const summaryTooltip = useMemo(() => {
        const parts = [directLabel];
        if (hasTierSplit && extendedReachable > 0) {
            if (friendsOfFriends > 0) {
                parts.push(
                    t('contacts.trustCircleFriendsOfFriends', {
                        count: friendsOfFriends,
                        defaultValue: `+${friendsOfFriends} Freundesfreunde`,
                    }),
                );
            }
            if (furtherReachable > 0) {
                parts.push(
                    t('contacts.trustCircleFurtherReach', {
                        count: furtherReachable,
                        defaultValue: `+${furtherReachable} 3.+ Stufe`,
                    }),
                );
            }
        } else if (extendedReachable > 0) {
            parts.push(
                t('contacts.trustCircleExtended', {
                    count: extendedReachable,
                    defaultValue: `+${extendedReachable} über Kontakte erreichbar`,
                }),
            );
        } else {
            parts.push(
                t(
                    'contacts.trustCircleBuildHint',
                    'Bewerte Kontakte ab Bekannt, damit weitere Menschen über dein Netz erreichbar werden.',
                ),
            );
        }
        return `${totalLabel}: ${parts.join(' · ')}`;
    }, [
        directLabel,
        extendedReachable,
        friendsOfFriends,
        furtherReachable,
        hasTierSplit,
        t,
        totalLabel,
    ]);

    return {
        isHidden,
        directTrusted,
        hasTierSplit,
        friendsOfFriends,
        furtherReachable,
        extendedReachable,
        totalReachable,
        totalLabel,
        directLabel,
        summaryTooltip,
        innerNodes,
        outerNodes,
    };
}

const TrustCircleBody: React.FC<{
    data: ReturnType<typeof useTrustCircleData>;
}> = ({ data }) => {
    const { t } = useTranslation();
    const {
        hasTierSplit,
        friendsOfFriends,
        furtherReachable,
        extendedReachable,
        directLabel,
        innerNodes,
        outerNodes,
    } = data;

    return (
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
            <div className="flex flex-wrap items-center gap-1.5 text-xs min-w-0">
                <span
                    data-testid="wot-trust-circle-direct"
                    className="inline-flex items-center px-2 py-0.5 rounded-full bg-emerald-50 text-emerald-800 border border-emerald-200/70 font-semibold"
                >
                    {directLabel}
                </span>
                {hasTierSplit && extendedReachable > 0 ? (
                    <>
                        {friendsOfFriends > 0 && (
                            <span
                                data-testid="wot-trust-circle-hop2"
                                className="inline-flex items-center px-2 py-0.5 rounded-full bg-sky-50 text-sky-800 border border-sky-200/80 font-semibold"
                            >
                                {t('contacts.trustCircleFriendsOfFriends', {
                                    count: friendsOfFriends,
                                    defaultValue: `+${friendsOfFriends} Freundesfreunde`,
                                })}
                            </span>
                        )}
                        {furtherReachable > 0 && (
                            <span
                                data-testid="wot-trust-circle-hop3"
                                className="inline-flex items-center px-2 py-0.5 rounded-full bg-slate-100 text-slate-700 border border-slate-200 font-semibold"
                            >
                                {t('contacts.trustCircleFurtherReach', {
                                    count: furtherReachable,
                                    defaultValue: `+${furtherReachable} 3.+ Stufe`,
                                })}
                            </span>
                        )}
                    </>
                ) : extendedReachable > 0 ? (
                    <span
                        data-testid="wot-trust-circle-extended"
                        className="inline-flex items-center px-2 py-0.5 rounded-full bg-slate-100 text-slate-700 border border-slate-200 font-semibold"
                    >
                        {t('contacts.trustCircleExtended', {
                            count: extendedReachable,
                            defaultValue: `+${extendedReachable} über Kontakte erreichbar`,
                        })}
                    </span>
                ) : (
                    <span className="text-[11px] text-theme-light">
                        {t(
                            'contacts.trustCircleBuildHint',
                            'Bewerte Kontakte ab Bekannt, damit weitere Menschen über dein Netz erreichbar werden.',
                        )}
                    </span>
                )}
            </div>

            <div className="shrink-0 self-center sm:self-auto">
                <svg
                    data-testid="wot-mini-graphic"
                    width="120"
                    height="88"
                    viewBox="0 0 120 88"
                    aria-hidden="true"
                    className="overflow-visible"
                >
                    <circle
                        cx="60"
                        cy="44"
                        r="36"
                        fill="none"
                        stroke="#cbd5e1"
                        strokeWidth="1"
                        strokeDasharray="3 3"
                        opacity={outerNodes.length > 0 ? 0.85 : 0.35}
                    />
                    <circle
                        cx="60"
                        cy="44"
                        r="21"
                        fill="none"
                        stroke="#99f6e4"
                        strokeWidth="1.25"
                        opacity={innerNodes.length > 0 ? 0.9 : 0.45}
                    />

                    {innerNodes.map((node, idx) => (
                        <line
                            key={`edge-${idx}`}
                            x1="60"
                            y1="44"
                            x2={node.x}
                            y2={node.y}
                            stroke={node.fill}
                            strokeOpacity="0.35"
                            strokeWidth="1.25"
                        />
                    ))}

                    {outerNodes.map((node, idx) => (
                        <circle
                            key={`outer-${idx}`}
                            cx={node.x}
                            cy={node.y}
                            r="2.4"
                            fill={node.fill}
                            opacity="0.75"
                        />
                    ))}

                    {innerNodes.map((node, idx) => (
                        <circle
                            key={`inner-${idx}`}
                            cx={node.x}
                            cy={node.y}
                            r="3.8"
                            fill={node.fill}
                            stroke="#ffffff"
                            strokeWidth="1.2"
                        />
                    ))}

                    <circle
                        cx="60"
                        cy="44"
                        r="6.5"
                        fill="#0f766e"
                        stroke="#ffffff"
                        strokeWidth="2"
                    />
                </svg>
            </div>
        </div>
    );
};

/**
 * Ultra-compact inline pill for the Marketplace tab row.
 */
export const WotNetworkPill: React.FC<WotNetworkPillProps> = ({
    wotSummary,
    contactsCount,
    isOpen,
    onToggle,
}) => {
    const { t } = useTranslation();
    const data = useTrustCircleData(wotSummary, contactsCount);
    if (data.isHidden) return null;

    return (
        <button
            type="button"
            onClick={onToggle}
            aria-expanded={isOpen}
            title={data.summaryTooltip}
            aria-label={`${t('contacts.trustCircleCompactTitle', 'Dein Netzwerk')}: ${data.summaryTooltip}`}
            data-testid="wot-trust-circle-compact"
            className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[11px] font-bold border transition-all cursor-pointer ${
                isOpen
                    ? 'bg-emerald-50 border-emerald-300 text-emerald-800 shadow-xs'
                    : 'bg-white/80 border-theme-subtle text-theme-secondary hover:border-emerald-300 hover:bg-emerald-50/50'
            }`}
        >
            <Users size={12} className="text-emerald-700 shrink-0" />
            <span data-testid="wot-trust-circle-total" className="tabular-nums">
                {data.totalReachable}
            </span>
            <ChevronDown
                size={12}
                className={`text-theme-light transition-transform duration-200 ${
                    isOpen ? 'rotate-180' : ''
                }`}
            />
        </button>
    );
};

/**
 * Expandable breakdown panel paired with `WotNetworkPill` in the Marketplace view.
 */
export const WotTrustCircleDetails: React.FC<WotTrustCircleDetailsProps> = ({
    wotSummary,
    contactsCount,
    className = '',
}) => {
    const { t } = useTranslation();
    const data = useTrustCircleData(wotSummary, contactsCount);
    if (data.isHidden) return null;

    return (
        <div
            data-testid="wot-trust-circle-details"
            className={`px-4 py-3 rounded-2xl bg-white/80 border border-theme-subtle shadow-xs space-y-2 ${className}`}
        >
            <div className="flex flex-wrap items-baseline gap-2">
                <span className="text-[11px] font-black uppercase tracking-wider text-theme-light">
                    {t('contacts.trustCircleCompactTitle', 'Dein Netzwerk')}
                </span>
                <span className="text-xs font-extrabold text-theme-secondary">
                    {data.totalLabel}
                </span>
            </div>
            <TrustCircleBody data={data} />
        </div>
    );
};

/**
 * Collapsible Trust Circle summary card (collapsed by default so contact lists stay front-and-center).
 */
export const WotTrustCircleCard: React.FC<WotTrustCircleCardProps> = ({
    wotSummary,
    contactsCount,
    defaultOpen = false,
}) => {
    const { t } = useTranslation();
    const [isOpen, setIsOpen] = useState(defaultOpen);
    const data = useTrustCircleData(wotSummary, contactsCount);

    if (data.isHidden) {
        return null;
    }

    return (
        <div
            data-testid="wot-trust-circle-card"
            className="rounded-2xl bg-white/80 border border-theme-subtle shadow-xs overflow-hidden"
        >
            <button
                type="button"
                onClick={() => setIsOpen((prev) => !prev)}
                aria-expanded={isOpen}
                title={data.summaryTooltip}
                data-testid="wot-trust-circle-toggle"
                className="w-full flex items-center justify-between gap-3 px-4 py-2.5 text-left hover:bg-bg-app/40 transition-colors cursor-pointer"
            >
                <div className="flex items-center gap-2.5 min-w-0">
                    <span className="w-7 h-7 rounded-lg bg-emerald-50 border border-emerald-200/70 text-emerald-700 flex items-center justify-center shrink-0">
                        <Users size={15} />
                    </span>
                    <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5 min-w-0">
                        <span className="text-[11px] font-black uppercase tracking-wider text-theme-light">
                            {t('contacts.trustCircleTitle', 'Dein Vertrauenskreis')}
                        </span>
                        <span
                            data-testid="wot-trust-circle-total"
                            className="text-xs font-extrabold text-theme-secondary"
                        >
                            {data.totalLabel}
                        </span>
                    </div>
                </div>
                <ChevronDown
                    size={16}
                    className={`text-theme-light shrink-0 transition-transform duration-200 ${
                        isOpen ? 'rotate-180' : ''
                    }`}
                />
            </button>

            {isOpen && (
                <div
                    data-testid="wot-trust-circle-details"
                    className="px-4 pb-3.5 pt-2 border-t border-theme-subtle/60"
                >
                    <TrustCircleBody data={data} />
                </div>
            )}
        </div>
    );
};
