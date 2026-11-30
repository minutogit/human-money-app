// src/components/geo/OfflineGeoMapPreview.tsx
import React, { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { LocateFixed, Minus, Plus } from 'lucide-react';
import { GeoCircle } from '../../utils/geoUtils';
import {
    computeViewportForCircles,
    getVisibleOfflineCities,
    getVisibleWorldBorderPaths,
    MAX_ZOOM_LAT_SPAN,
    MIN_ZOOM_LAT_SPAN,
    projectGeoViewport,
    unwrapLonForViewport,
    zoomGeoViewport,
} from '../../utils/offlineGeoMap';

export interface OfflineGeoMapPreviewProps {
    circles: readonly GeoCircle[];
    originAnchors?: ReadonlyArray<{ lat: number; lon: number } | null>;
    compact?: boolean;
    height?: number;
    colorIndex?: number;
    showAnchorLegend?: boolean;
    className?: string;
}

export const GEO_CIRCLE_PALETTE = [
    { stroke: '#0284c7', fill: 'rgba(2, 132, 199, 0.16)' },
    { stroke: '#0d9488', fill: 'rgba(13, 148, 136, 0.16)' },
    { stroke: '#6366f1', fill: 'rgba(99, 102, 241, 0.16)' },
] as const;

const SVG_W = 640;
const ZOOM_STEPS = [0.25, 0.5, 1, 2, 4, 8] as const;
const DEFAULT_ZOOM_INDEX = 2;

function serializeCirclesKey(circles: readonly GeoCircle[]): string {
    return circles.map((c) => `${c.lat}:${c.lon}:${c.radiusKm}`).join('|');
}

function serializeAnchorsKey(anchors?: ReadonlyArray<{ lat: number; lon: number } | null>): string {
    if (!anchors || anchors.length === 0) return '';
    return anchors.map((a) => (a ? `${a.lat}:${a.lon}` : '')).join('|');
}

/**
 * Pure 100% offline SVG overview map rendering 1..3 canonical geo circles over
 * bundled Natural Earth borders and GeoNames reference cities with interactive
 * button zoom and zero network requests.
 */
const OfflineGeoMapPreviewImpl: React.FC<OfflineGeoMapPreviewProps> = ({
    circles,
    originAnchors = [],
    compact = false,
    height,
    colorIndex = 0,
    showAnchorLegend = true,
    className = '',
}) => {
    const { t } = useTranslation();
    const svgH = height ?? (compact ? 185 : 230);
    const [zoomIndex, setZoomIndex] = useState<number>(DEFAULT_ZOOM_INDEX);

    const circlesKey = serializeCirclesKey(circles);
    useEffect(() => {
        setZoomIndex(DEFAULT_ZOOM_INDEX);
    }, [circlesKey]);

    const zoomFactor = ZOOM_STEPS[zoomIndex] ?? 1;

    const { projection, borderPaths, visibleCities } = useMemo(() => {
        const aspect = SVG_W / svgH;
        const baseVp = computeViewportForCircles(circles, originAnchors, aspect);
        const vp = zoomGeoViewport(baseVp, zoomFactor, aspect);
        const proj = projectGeoViewport(vp, SVG_W, svgH);
        const borders = getVisibleWorldBorderPaths(vp, proj.project);
        const maxLabels = zoomFactor > 1 ? (compact ? 12 : 16) : compact ? 10 : 14;
        const cities = getVisibleOfflineCities(proj, maxLabels);
        return { projection: proj, borderPaths: borders, visibleCities: cities };
    }, [circles, originAnchors, svgH, compact, zoomFactor]);

    if (circles.length === 0) {
        return null;
    }

    const latSpan = projection.viewport.latMax - projection.viewport.latMin;
    const canZoomIn = zoomIndex < ZOOM_STEPS.length - 1 && latSpan > MIN_ZOOM_LAT_SPAN + 1e-4;
    const canZoomOut = zoomIndex > 0 && latSpan < MAX_ZOOM_LAT_SPAN - 1e-4;

    const scaleBarPx = Math.max(24, Math.min(140, projection.kmToPx(projection.scaleBarKm)));
    const sbX = 12;
    const sbY = svgH - 12;

    const hasVisibleAnchor = originAnchors.some((a) => a !== null);

    return (
        <div className={`space-y-1.5 ${className}`} data-testid="offline-geo-map-preview">
            <div className="relative w-full rounded-xl overflow-hidden border border-theme-subtle bg-slate-100/80">
                {/* Compact overlay zoom controls (no wheel/drag scroll hijacking) */}
                <div className="absolute top-2 left-2 z-10 flex items-center gap-1 bg-white/90 backdrop-blur-xs border border-slate-200 rounded-lg p-0.5 shadow-2xs">
                    <button
                        type="button"
                        data-testid="geo-map-zoom-in"
                        disabled={!canZoomIn}
                        onClick={() => setZoomIndex((idx) => Math.min(ZOOM_STEPS.length - 1, idx + 1))}
                        aria-label={t('profile.geo.zoomIn', 'Hineinzoomen')}
                        title={t('profile.geo.zoomIn', 'Hineinzoomen')}
                        className="p-1 rounded-md text-slate-700 hover:bg-slate-100 disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer transition-colors"
                    >
                        <Plus size={13} />
                    </button>
                    <button
                        type="button"
                        data-testid="geo-map-zoom-out"
                        disabled={!canZoomOut}
                        onClick={() => setZoomIndex((idx) => Math.max(0, idx - 1))}
                        aria-label={t('profile.geo.zoomOut', 'Herauszoomen')}
                        title={t('profile.geo.zoomOut', 'Herauszoomen')}
                        className="p-1 rounded-md text-slate-700 hover:bg-slate-100 disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer transition-colors"
                    >
                        <Minus size={13} />
                    </button>
                    {zoomIndex !== DEFAULT_ZOOM_INDEX && (
                        <button
                            type="button"
                            data-testid="geo-map-zoom-reset"
                            onClick={() => setZoomIndex(DEFAULT_ZOOM_INDEX)}
                            aria-label={t('profile.geo.zoomReset', 'Ansicht zurücksetzen')}
                            title={t('profile.geo.zoomReset', 'Ansicht zurücksetzen')}
                            className="p-1 rounded-md text-theme-primary hover:bg-theme-primary/10 cursor-pointer transition-colors"
                        >
                            <LocateFixed size={13} />
                        </button>
                    )}
                </div>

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
                            const palette = GEO_CIRCLE_PALETTE[(idx + colorIndex) % GEO_CIRCLE_PALETTE.length];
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
                            <g key={`${city.name}-${city.countryCode}-${city.lat}-${city.lon}`}>
                                <circle cx={x.toFixed(1)} cy={y.toFixed(1)} r="2" fill="#334155" fillOpacity="0.75" />
                                <text
                                    x={(x + 5).toFixed(1)}
                                    y={(y + 3).toFixed(1)}
                                    fill="#1e293b"
                                    fillOpacity="0.88"
                                    fontSize={city.tier === 1 ? '10.5' : city.tier === 4 ? '9' : '9.5'}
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
                            data-testid="geo-map-scale-label"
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

            {showAnchorLegend && hasVisibleAnchor && (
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

export const OfflineGeoMapPreview = React.memo(
    OfflineGeoMapPreviewImpl,
    (prev, next) =>
        prev.compact === next.compact &&
        prev.height === next.height &&
        prev.colorIndex === next.colorIndex &&
        prev.showAnchorLegend === next.showAnchorLegend &&
        prev.className === next.className &&
        serializeCirclesKey(prev.circles) === serializeCirclesKey(next.circles) &&
        serializeAnchorsKey(prev.originAnchors) === serializeAnchorsKey(next.originAnchors),
);
