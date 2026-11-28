// src/components/wot/WotTrustCircleCard.tsx
import React, { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { Users } from 'lucide-react';
import type { WotSummaryDto } from '../../types';

export interface WotTrustCircleCardProps {
    wotSummary: WotSummaryDto | null;
    contactsCount: number;
    compact?: boolean;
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

export const WotTrustCircleCard: React.FC<WotTrustCircleCardProps> = ({
    wotSummary,
    contactsCount,
    compact = false,
}) => {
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

    const innerColors = useMemo(() => {
        const list: string[] = [];
        const maxInner = 12;
        const pushTier = (n: number, color: string) => {
            for (let i = 0; i < n && list.length < maxInner; i++) {
                list.push(color);
            }
        };
        pushTier(closeCount, '#059669'); // close confidant: emerald-600
        pushTier(friendsCount, '#0d9488'); // friend: teal-600
        pushTier(acquaintancesCount, '#0284c7'); // acquaintance: sky-600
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

    if (contactsCount === 0 && totalReachable === 0) {
        return null;
    }

    const tierPills = (
        <div className="flex flex-wrap items-center gap-1.5 text-xs">
            <span
                data-testid="wot-trust-circle-direct"
                className="inline-flex items-center px-2 py-0.5 rounded-full bg-emerald-50 text-emerald-800 border border-emerald-200/70 font-semibold"
            >
                {t('contacts.trustCircleDirect', {
                    count: directTrusted,
                    defaultValue: `${directTrusted} direkt vertraut`,
                })}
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
            ) : !compact ? (
                <span className="text-[11px] text-theme-light">
                    {t(
                        'contacts.trustCircleBuildHint',
                        'Bewerte Kontakte ab Bekannt, damit weitere Menschen über dein Netz erreichbar werden.',
                    )}
                </span>
            ) : null}
        </div>
    );

    if (compact) {
        return (
            <div
                data-testid="wot-trust-circle-compact"
                className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2 rounded-xl bg-white/80 border border-theme-subtle shadow-xs"
            >
                <div className="flex flex-wrap items-center gap-2 min-w-0">
                    <span className="inline-flex items-center justify-center w-6 h-6 rounded-lg bg-emerald-50 border border-emerald-200/70 text-emerald-700 shrink-0">
                        <Users size={13} />
                    </span>
                    <span className="text-[11px] font-black uppercase tracking-wider text-theme-light">
                        {t('contacts.trustCircleCompactTitle', 'Dein Netzwerk')}
                    </span>
                    <span
                        data-testid="wot-trust-circle-total"
                        className="text-xs font-extrabold text-theme-secondary"
                    >
                        {t('contacts.trustCircleTotalPeople', {
                            count: totalReachable,
                            defaultValue: `${totalReachable} erreichbare Menschen`,
                        })}
                    </span>
                </div>
                {tierPills}
            </div>
        );
    }

    return (
        <div
            data-testid="wot-trust-circle-card"
            className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 px-4 py-3.5 rounded-2xl bg-white/80 border border-theme-subtle shadow-xs"
        >
            <div className="flex items-center gap-3.5 min-w-0">
                <div className="w-10 h-10 rounded-xl bg-emerald-50 border border-emerald-200/70 text-emerald-700 flex items-center justify-center shrink-0">
                    <Users size={18} />
                </div>
                <div className="min-w-0 space-y-1">
                    <div className="flex flex-wrap items-baseline gap-2">
                        <span className="text-xs font-black uppercase tracking-wider text-theme-light">
                            {t('contacts.trustCircleTitle', 'Dein Vertrauenskreis')}
                        </span>
                        <span
                            data-testid="wot-trust-circle-total"
                            className="text-sm font-extrabold text-theme-secondary"
                        >
                            {t('contacts.trustCircleTotalPeople', {
                                count: totalReachable,
                                defaultValue: `${totalReachable} erreichbare Menschen`,
                            })}
                        </span>
                    </div>

                    {tierPills}
                </div>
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
