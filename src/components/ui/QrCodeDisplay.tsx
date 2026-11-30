import React, { useEffect, useState } from 'react';
import { QrCode, X, ZoomIn } from 'lucide-react';
import { useTranslation } from 'react-i18next';

export interface QrCodeDisplayProps {
    /** Backend-rendered QR SVG markup string (or null/undefined when unavailable). */
    svg?: string | null;
    /** Optional raw payload label used as accessible fallback context when svg is omitted. */
    value?: string;
    /** Pixel size (width and height) of the square QR box. Defaults to 256. */
    size?: number;
    /** Background color for the QR surface. Defaults to '#ffffff'. */
    bgColor?: string;
    /** Foreground CSS color inherited by currentColor SVGs. */
    fgColor?: string;
    /** Whether to apply inner quiet-zone padding around the QR SVG. Defaults to true. */
    includeMargin?: boolean;
    /** How to render a valid SVG string: inline DOM SVG or <img> data URI. Defaults to 'inline'. */
    renderAs?: 'inline' | 'img';
    /** Accessible label / alt text describing the QR code. */
    ariaLabel?: string;
    /** Optional caption rendered below the QR container. */
    caption?: React.ReactNode;
    /** Optional custom fallback when no valid SVG is available. */
    fallback?: React.ReactNode;
    /** Additional CSS classes for the outer wrapper. */
    className?: string;
    /** Optional test ID for the outer wrapper. */
    'data-testid'?: string;
    /** Optional test ID for the QR box element. */
    qrTestId?: string;
}

const ALLOWED_QR_SVG_TAGS = new Set([
    'svg',
    'rect',
    'path',
    'circle',
    'g',
    'defs',
    'title',
    'desc',
]);

/**
 * Validates and returns sanitized QR SVG markup (strict tag/attribute allowlist), or `null` if unsafe.
 */
export function sanitizeQrSvg(svg: string | null | undefined): string | null {
    if (typeof svg !== 'string') return null;
    const trimmed = svg.trim();
    if (!trimmed.toLowerCase().includes('<svg')) return null;
    if (typeof DOMParser === 'undefined') {
        const isSafeFallback =
            /<svg[\s>]/i.test(trimmed) &&
            !/<(?:script|foreignObject|iframe|object|embed|style|link|meta)\b/i.test(trimmed) &&
            !/\son[a-z]+\s*=/i.test(trimmed) &&
            !/(?:javascript|vbscript|data):/i.test(trimmed);
        return isSafeFallback ? trimmed : null;
    }
    try {
        const doc = new DOMParser().parseFromString(trimmed, 'image/svg+xml');
        if (doc.querySelector('parsererror')) return null;
        const root = doc.documentElement;
        if (!root || root.tagName.toLowerCase() !== 'svg') return null;
        const all = [root, ...Array.from(root.querySelectorAll('*'))];
        for (const el of all) {
            if (!ALLOWED_QR_SVG_TAGS.has(el.tagName.toLowerCase())) return null;
            for (const attr of Array.from(el.attributes)) {
                const name = attr.name.toLowerCase();
                const val = attr.value.trim().toLowerCase();
                if (name.startsWith('on')) return null;
                if (
                    (name === 'href' || name === 'xlink:href' || name === 'src') &&
                    (val.startsWith('javascript:') || val.startsWith('vbscript:') || val.startsWith('data:'))
                ) {
                    return null;
                }
                if (name === 'style' && /(?:javascript:|expression\s*\(|url\s*\()/i.test(val)) {
                    return null;
                }
            }
        }
        return typeof XMLSerializer !== 'undefined'
            ? new XMLSerializer().serializeToString(root)
            : (root.outerHTML || trimmed);
    } catch {
        return null;
    }
}

/**
 * Pure presentational QR display container styled with the app's card and border tokens.
 * Renders backend-generated SVG markup (inline or as an image data URI) with an accessible fallback.
 */
export const QrCodeDisplay: React.FC<QrCodeDisplayProps> = ({
    svg,
    value,
    size = 256,
    bgColor = '#ffffff',
    fgColor,
    includeMargin = true,
    renderAs = 'inline',
    ariaLabel,
    caption,
    fallback,
    className = '',
    'data-testid': testId,
    qrTestId,
}) => {
    const { t } = useTranslation();
    const [zoomOpen, setZoomOpen] = useState(false);
    const safeSvg = sanitizeQrSvg(svg);
    const hasSvg = Boolean(safeSvg);
    const accessibleLabel =
        ariaLabel ||
        (typeof caption === 'string' && caption.trim() ? caption : undefined) ||
        (value ? `QR Code: ${value}` : 'QR Code');

    useEffect(() => {
        if (!zoomOpen) return;
        const onKeyDown = (e: KeyboardEvent) => {
            if (e.key === 'Escape') setZoomOpen(false);
        };
        window.addEventListener('keydown', onKeyDown);
        return () => window.removeEventListener('keydown', onKeyDown);
    }, [zoomOpen]);

    const renderGraphic = (svgStr: string, large = false) =>
        renderAs === 'img' ? (
            <img
                src={`data:image/svg+xml;utf8,${encodeURIComponent(svgStr)}`}
                alt={accessibleLabel}
                className="w-full h-full object-contain"
            />
        ) : (
            <div
                role="img"
                aria-label={accessibleLabel}
                className={`w-full h-full flex items-center justify-center [&>svg]:w-full [&>svg]:h-full ${large ? 'max-w-[min(85vw,440px)] max-h-[min(85vh,440px)]' : ''}`}
                dangerouslySetInnerHTML={{ __html: svgStr }}
            />
        );

    return (
        <div
            data-testid={testId}
            className={`flex flex-col items-center justify-center gap-3 ${className}`}
        >
            <div
                data-testid={qrTestId}
                style={{
                    width: size,
                    height: size,
                    backgroundColor: bgColor,
                    color: fgColor,
                }}
                onClick={() => {
                    if (hasSvg && safeSvg) setZoomOpen(true);
                }}
                onKeyDown={(e) => {
                    if (hasSvg && safeSvg && (e.key === 'Enter' || e.key === ' ')) {
                        e.preventDefault();
                        setZoomOpen(true);
                    }
                }}
                role={hasSvg && safeSvg ? 'button' : undefined}
                tabIndex={hasSvg && safeSvg ? 0 : undefined}
                title={hasSvg && safeSvg ? t('common.qrZoomHint', 'Click to enlarge QR code') : undefined}
                className={`relative group max-w-full rounded-2xl border border-theme-subtle shadow-sm flex items-center justify-center overflow-hidden ${
                    includeMargin ? 'p-3' : 'p-0'
                } ${hasSvg && safeSvg ? 'cursor-zoom-in' : ''}`}
            >
                {hasSvg && safeSvg ? (
                    <>
                        {renderGraphic(safeSvg)}
                        <span
                            aria-hidden="true"
                            className="pointer-events-none absolute bottom-1.5 right-1.5 p-1 rounded-lg bg-white/90 text-slate-600 shadow-xs opacity-0 group-hover:opacity-100 transition-opacity"
                        >
                            <ZoomIn size={12} />
                        </span>
                    </>
                ) : (
                    fallback ?? (
                        <div
                            role="img"
                            aria-label={accessibleLabel}
                            className="w-full h-full flex flex-col items-center justify-center gap-2 p-4 rounded-xl bg-bg-app/60 text-theme-light/70 text-center"
                        >
                            <QrCode size={Math.max(24, Math.round(size * 0.28))} aria-hidden="true" className="opacity-50" />
                            <span className="text-[11px] font-medium leading-snug">
                                {t('common.qrTooLargeFallback', 'Too much data for a scannable QR code — please copy the link or share as a file.')}
                            </span>
                        </div>
                    )
                )}
            </div>

            {caption && (
                <div className="text-xs text-theme-light text-center max-w-xs leading-relaxed">
                    {caption}
                </div>
            )}

            {zoomOpen && hasSvg && safeSvg && (
                <div
                    role="dialog"
                    aria-modal="true"
                    aria-label={accessibleLabel}
                    data-testid="qr-zoom-overlay"
                    onClick={() => setZoomOpen(false)}
                    className="fixed inset-0 z-[100] bg-black/70 backdrop-blur-sm flex items-center justify-center p-4"
                >
                    <div
                        onClick={(e) => e.stopPropagation()}
                        className="relative bg-white p-6 rounded-3xl shadow-2xl border border-slate-200 flex flex-col items-center gap-3 max-w-[92vw]"
                    >
                        <button
                            type="button"
                            onClick={() => setZoomOpen(false)}
                            aria-label={t('common.close', 'Close')}
                            className="self-end p-1.5 rounded-full bg-slate-100 hover:bg-slate-200 text-slate-700 cursor-pointer"
                        >
                            <X size={18} />
                        </button>
                        <div
                            style={{ backgroundColor: bgColor, color: fgColor }}
                            className="w-[min(82vw,420px)] h-[min(82vw,420px)] p-4 bg-white rounded-2xl flex items-center justify-center"
                        >
                            {renderGraphic(safeSvg, true)}
                        </div>
                    </div>
                </div>
            )}
        </div>
    );
};
