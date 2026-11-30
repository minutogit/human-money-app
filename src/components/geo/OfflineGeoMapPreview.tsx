// src/components/geo/OfflineGeoMapPreview.tsx
import React, { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { GeoCircle } from '../../utils/geoUtils';
import {
    computeViewportForCircles,
    getVisibleOfflineCities,
    getVisibleWorldBorderPaths,
    projectGeoViewport,
    unwrapLonForViewport,
} from '../../utils/offlineGeoMap';

export interface OfflineGeoMapPreviewProps {
    circles: readonly GeoCircle[];
    originAnchors?: ReadonlyArray<{ lat: number; lon: number } | null>;
    compact?: boolean;
    className?: string;
}

const CIRCLE_PALETTE = [
    { stroke: '#0284c7', fill: 'rgba(2, 132, 199, 0.16)' },
    { stroke: '#0d9488', fill: 'rgba(13, 148, 136, 0.16)' },
    { stroke: '#6366f1', fill: 'rgba(99, 102, 241, 0.16)' },
];

const SVG_W = 640;

/**
 * Pure 100% offline SVG overview map rendering 1..3 canonical geo circles over
 * bundled Natural Earth borders and reference cities with zero network requests.
 */
export const OfflineGeoMapPreview: React.FC<OfflineGeoMapPreviewProps> = ({
    circles,
    originAnchors = [],
    compact = false,
    className = '',
}) => {
    const { t } = useTranslation();
    const svgH = compact ? 185 : 230;

    const { projection, borderPaths, visibleCities } = useMemo(() => {
        const vp = computeViewportForCircles(circles, originAnchors, SVG_W / svgH);
        const proj = projectGeoViewport(vp, SVG_W, svgH);
        const borders = getVisibleWorldBorderPaths(vp, proj.project);
        const cities = getVisibleOfflineCities(proj, compact ? 10 : 14);
        return { projection: proj, borderPaths: borders, visibleCities: cities };
    }, [circles, originAnchors, svgH, compact]);

    if (circles.length === 0) {
        return null;
    }

    const scaleBarPx = Math.max(24, Math.min(140, projection.kmToPx(projection.scaleBarKm)));
    const sbX = 12;
    const sbY = svgH - 12;

    const hasVisibleAnchor = originAnchors.some((a) => a !== null);

    return (
        <div className={`space-y-1.5 ${className}`} data-testid="offline-geo-map-preview">
            <div className="relative w-full rounded-xl overflow-hidden border border-theme-subtle bg-slate-100/80">
                <svg
                    viewBox={`0 0 ${SVG_W} ${svgH}`}
                    className="w-full h-auto block select-none"
                    role="img"
                    aria-label={t('profile.geo.mapAriaLabel', 'Offline-Vorschaukarte deiner gewählten Regionen')}
                >
                    <rect x="0" y="0" width={SVG_W} height={svgH} fill="#e0f2fe" fillOpacity="0.45" />

                    {/* Landmass polygons */}
                    <g>
                        {borderPaths.map((d, idx) => (
                            <path
                                key={idx}
                                d={d}
                                fill="#ffffff"
                                fillOpacity="0.92"
                                stroke="#cbd5e1"
                                strokeWidth="1"
                            />
                        ))}
                    </g>

                    {/* Active geo circles */}
                    <g>
                        {circles.map((circle, idx) => {
                            const palette = CIRCLE_PALETTE[idx % CIRCLE_PALETTE.length];
                            const [cx, cy] = projection.project(
                                circle.lat,
                                unwrapLonForViewport(circle.lon, projection.viewport),
                            );
                            const rPx = Math.max(4, projection.kmToPx(circle.radiusKm));
                            const labelX = Math.min(SVG_W - 36, cx + rPx * 0.52);
                            return (
                                <g key={`${circle.lat}:${circle.lon}:${circle.radiusKm}:${idx}`}>
                                    <circle
                                        cx={cx.toFixed(1)}
                                        cy={cy.toFixed(1)}
                                        r={rPx.toFixed(1)}
                                        fill={palette.fill}
                                        stroke={palette.stroke}
                                        strokeWidth="2"
                                    />
                                    <circle cx={cx.toFixed(1)} cy={cy.toFixed(1)} r="2.5" fill={palette.stroke} />
                                    <line
                                        x1={cx.toFixed(1)}
                                        y1={cy.toFixed(1)}
                                        x2={(cx + rPx).toFixed(1)}
                                        y2={cy.toFixed(1)}
                                        stroke={palette.stroke}
                                        strokeWidth="1.2"
                                        strokeDasharray="3 2.5"
                                    />
                                    <text
                                        x={labelX.toFixed(1)}
                                        y={(cy - 5).toFixed(1)}
                                        textAnchor="middle"
                                        fill={palette.stroke}
                                        fontSize="10.5"
                                        fontWeight="700"
                                    >
                                        {`${circle.radiusKm} km`}
                                    </text>
                                </g>
                            );
                        })}
                    </g>

                    {/* Reference cities (collision-filtered) */}
                    <g>
                        {visibleCities.map(({ city, x, y }) => (
                            <g key={`${city.name}-${city.countryCode}-${city.lat}`}>
                                <circle cx={x.toFixed(1)} cy={y.toFixed(1)} r="2" fill="#334155" fillOpacity="0.75" />
                                <text
                                    x={(x + 5).toFixed(1)}
                                    y={(y + 3).toFixed(1)}
                                    fill="#1e293b"
                                    fillOpacity="0.88"
                                    fontSize={city.tier === 1 ? '10.5' : '9.5'}
                                    fontWeight={city.tier === 1 ? '700' : '500'}
                                >
                                    {city.name}
                                </text>
                            </g>
                        ))}
                    </g>

                    {/* Ephemeral origin anchors (shown locally during editing only) */}
                    <g>
                        {originAnchors.map((anchor, idx) => {
                            if (!anchor) return null;
                            const [ax, ay] = projection.project(
                                anchor.lat,
                                unwrapLonForViewport(anchor.lon, projection.viewport),
                            );
                            return (
                                <g key={`anchor-${idx}`}>
                                    <circle
                                        cx={ax.toFixed(1)}
                                        cy={ay.toFixed(1)}
                                        r="4.5"
                                        fill="rgba(217, 119, 6, 0.2)"
                                        stroke="#d97706"
                                        strokeWidth="1.3"
                                        strokeDasharray="2.2 1.8"
                                    />
                                    <circle cx={ax.toFixed(1)} cy={ay.toFixed(1)} r="1.8" fill="#d97706" />
                                </g>
                            );
                        })}
                    </g>

                    {/* Offline badge */}
                    <g>
                        <rect
                            x={SVG_W - 102}
                            y="8"
                            width="94"
                            height="18"
                            rx="5"
                            fill="#ffffff"
                            fillOpacity="0.9"
                            stroke="#cbd5e1"
                            strokeWidth="0.8"
                        />
                        <text
                            x={SVG_W - 55}
                            y="20"
                            textAnchor="middle"
                            fill="#475569"
                            fontSize="9.5"
                            fontWeight="600"
                        >
                            {t('profile.geo.offlineBadge', '100 % offline')}
                        </text>
                    </g>

                    {/* Dynamic scale bar */}
                    <g>
                        <rect
                            x={sbX - 4}
                            y={sbY - 14}
                            width={scaleBarPx + 10}
                            height="19"
                            rx="4"
                            fill="#ffffff"
                            fillOpacity="0.85"
                        />
                        <path
                            d={`M${sbX},${sbY - 3} L${sbX},${sbY} L${(sbX + scaleBarPx).toFixed(1)},${sbY} L${(sbX + scaleBarPx).toFixed(1)},${sbY - 3}`}
                            fill="none"
                            stroke="#0f172a"
                            strokeWidth="1.2"
                        />
                        <text
                            x={(sbX + scaleBarPx / 2).toFixed(1)}
                            y={sbY - 4}
                            textAnchor="middle"
                            fill="#0f172a"
                            fontSize="9.5"
                            fontWeight="600"
                        >
                            {`${projection.scaleBarKm} km`}
                        </text>
                    </g>
                </svg>
            </div>

            {hasVisibleAnchor && (
                <p className="text-[11px] text-theme-light flex items-center gap-1.5">
                    <span className="inline-block w-2.5 h-2.5 rounded-full border border-dashed border-amber-600 shrink-0" />
                    <span>
                        {t(
                            'profile.geo.anchorLegend',
                            'Gestrichelter Punkt = dein lokaler Bezugsort (wird nie gespeichert). Geteilt wird nur der markierte Kreis.',
                        )}
                    </span>
                </p>
            )}
        </div>
    );
};
