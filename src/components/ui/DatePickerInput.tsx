// src/components/ui/DatePickerInput.tsx
import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { Calendar, ChevronLeft, ChevronRight } from 'lucide-react';
import { pad2 } from '../../utils/adEventFormat';
import { registerBackHandler } from '../../utils/mobileBackHandler';

export interface DatePickerInputProps {
    id?: string;
    value: string;
    min?: string;
    max?: string;
    onChange: (value: string) => void;
    required?: boolean;
    disabled?: boolean;
    ariaLabel?: string;
    className?: string;
    'data-testid'?: string;
}

interface YearMonthDay {
    year: number;
    month: number; // 0-indexed (0..11)
    day: number;
}

interface PopoverCoords {
    left: number;
    top: number;
}

const POPOVER_WIDTH = 280;
const ESTIMATED_POPOVER_HEIGHT = 304;
const VIEWPORT_MARGIN = 8;

function parseIsoDate(raw?: string): YearMonthDay | null {
    if (!raw) return null;
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(raw.trim());
    if (!match) return null;
    const year = Number(match[1]);
    const month = Number(match[2]) - 1;
    const day = Number(match[3]);
    const check = new Date(year, month, day);
    if (
        check.getFullYear() !== year ||
        check.getMonth() !== month ||
        check.getDate() !== day
    ) {
        return null;
    }
    return { year, month, day };
}

function formatIsoDate(year: number, month: number, day: number): string {
    return `${year}-${pad2(month + 1)}-${pad2(day)}`;
}

function toMonthKey(year: number, month: number): number {
    return year * 12 + month;
}

function getTodayIso(): string {
    const now = new Date();
    return formatIsoDate(now.getFullYear(), now.getMonth(), now.getDate());
}

/**
 * Custom date input (`YYYY-MM-DD`) with a portal-rendered month calendar popover.
 * Closes reliably on outside click, day selection, Escape (without closing parent modals),
 * Android back button, and external scroll events.
 */
export const DatePickerInput: React.FC<DatePickerInputProps> = ({
    id,
    value,
    min,
    max,
    onChange,
    required = false,
    disabled = false,
    ariaLabel,
    className = '',
    'data-testid': dataTestId,
}) => {
    const { t, i18n } = useTranslation();
    const locale = i18n.language || 'de';
    const resolvedAriaLabel = ariaLabel ?? t('marketplace.adEventDateLabel', 'Datum');

    const triggerRef = useRef<HTMLDivElement>(null);
    const popoverRef = useRef<HTMLDivElement>(null);

    const [isOpen, setIsOpen] = useState(false);
    const [coords, setCoords] = useState<PopoverCoords>({ left: VIEWPORT_MARGIN, top: VIEWPORT_MARGIN });

    const todayIso = getTodayIso();
    const parsedValue = useMemo(() => parseIsoDate(value), [value]);
    const parsedMin = useMemo(() => parseIsoDate(min), [min]);
    const parsedMax = useMemo(() => parseIsoDate(max), [max]);
    const minIso = useMemo(
        () => (parsedMin ? formatIsoDate(parsedMin.year, parsedMin.month, parsedMin.day) : null),
        [parsedMin]
    );
    const maxIso = useMemo(
        () => (parsedMax ? formatIsoDate(parsedMax.year, parsedMax.month, parsedMax.day) : null),
        [parsedMax]
    );
    const parsedToday = useMemo(() => parseIsoDate(todayIso)!, [todayIso]);

    const initialMonth = useMemo(() => {
        if (parsedValue) return { year: parsedValue.year, month: parsedValue.month };
        if (parsedMin && toMonthKey(parsedToday.year, parsedToday.month) < toMonthKey(parsedMin.year, parsedMin.month)) {
            return { year: parsedMin.year, month: parsedMin.month };
        }
        return { year: parsedToday.year, month: parsedToday.month };
    }, [parsedValue, parsedMin, parsedToday]);

    const [viewYear, setViewYear] = useState(initialMonth.year);
    const [viewMonth, setViewMonth] = useState(initialMonth.month);

    const updatePosition = useCallback(() => {
        const el = triggerRef.current;
        if (!el || typeof window === 'undefined') return;
        const rect = el.getBoundingClientRect();
        const maxLeft = Math.max(VIEWPORT_MARGIN, window.innerWidth - POPOVER_WIDTH - VIEWPORT_MARGIN);
        const left = Math.min(Math.max(VIEWPORT_MARGIN, rect.left), maxLeft);
        const spaceBelow = window.innerHeight - rect.bottom;
        const shouldFlipAbove = spaceBelow < ESTIMATED_POPOVER_HEIGHT && rect.top > spaceBelow;
        const rawTop = shouldFlipAbove
            ? rect.top - ESTIMATED_POPOVER_HEIGHT - 6
            : rect.bottom + 6;
        const maxTop = Math.max(
            VIEWPORT_MARGIN,
            window.innerHeight - ESTIMATED_POPOVER_HEIGHT - VIEWPORT_MARGIN
        );
        const top = Math.min(Math.max(VIEWPORT_MARGIN, rawTop), maxTop);
        setCoords({ left, top });
    }, []);

    const openPopover = useCallback(() => {
        if (disabled || isOpen) return;
        setViewYear(initialMonth.year);
        setViewMonth(initialMonth.month);
        updatePosition();
        setIsOpen(true);
    }, [disabled, isOpen, initialMonth.month, initialMonth.year, updatePosition]);

    const togglePopover = useCallback(() => {
        if (disabled) return;
        if (isOpen) {
            setIsOpen(false);
        } else {
            openPopover();
        }
    }, [disabled, isOpen, openPopover]);

    useEffect(() => {
        if (disabled) {
            setIsOpen(false);
        }
    }, [disabled]);

    useEffect(() => {
        if (!isOpen || disabled) return;

        const handleOutside = (event: Event) => {
            const target = event.target as Node | null;
            if (!target) return;
            if (triggerRef.current?.contains(target) || popoverRef.current?.contains(target)) {
                return;
            }
            setIsOpen(false);
        };

        const handleKeyDown = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                event.preventDefault();
                event.stopImmediatePropagation();
                setIsOpen(false);
            }
        };

        const handleScroll = (event: Event) => {
            const target = event.target as Node | null;
            if (target && popoverRef.current?.contains(target)) {
                return;
            }
            setIsOpen(false);
        };

        const handleResize = () => updatePosition();

        document.addEventListener('pointerdown', handleOutside, true);
        document.addEventListener('mousedown', handleOutside, true);
        document.addEventListener('click', handleOutside, true);
        window.addEventListener('keydown', handleKeyDown, true);
        window.addEventListener('scroll', handleScroll, true);
        window.addEventListener('resize', handleResize);
        const unregisterBack = registerBackHandler(() => {
            setIsOpen(false);
            return true;
        });

        return () => {
            document.removeEventListener('pointerdown', handleOutside, true);
            document.removeEventListener('mousedown', handleOutside, true);
            document.removeEventListener('click', handleOutside, true);
            window.removeEventListener('keydown', handleKeyDown, true);
            window.removeEventListener('scroll', handleScroll, true);
            window.removeEventListener('resize', handleResize);
            unregisterBack();
        };
    }, [isOpen, disabled, updatePosition]);

    const weekdayLabels = useMemo(() => {
        const fmt = new Intl.DateTimeFormat(locale, { weekday: 'short' });
        // 2024-01-01 is a Monday
        return Array.from({ length: 7 }, (_, idx) =>
            fmt.format(new Date(2024, 0, 1 + idx)).replace(/\.$/, '')
        );
    }, [locale]);

    const monthHeading = useMemo(
        () =>
            new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric' }).format(
                new Date(viewYear, viewMonth, 1)
            ),
        [locale, viewYear, viewMonth]
    );
    const prevMonthLabel = useMemo(
        () =>
            new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric' }).format(
                new Date(viewYear, viewMonth - 1, 1)
            ),
        [locale, viewYear, viewMonth]
    );
    const nextMonthLabel = useMemo(
        () =>
            new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric' }).format(
                new Date(viewYear, viewMonth + 1, 1)
            ),
        [locale, viewYear, viewMonth]
    );

    const canGoPrevMonth =
        !parsedMin || toMonthKey(viewYear, viewMonth) > toMonthKey(parsedMin.year, parsedMin.month);
    const canGoNextMonth =
        !parsedMax || toMonthKey(viewYear, viewMonth) < toMonthKey(parsedMax.year, parsedMax.month);

    const handlePrevMonth = () => {
        if (!canGoPrevMonth) return;
        if (viewMonth === 0) {
            setViewYear((y) => y - 1);
            setViewMonth(11);
        } else {
            setViewMonth((m) => m - 1);
        }
    };

    const handleNextMonth = () => {
        if (!canGoNextMonth) return;
        if (viewMonth === 11) {
            setViewYear((y) => y + 1);
            setViewMonth(0);
        } else {
            setViewMonth((m) => m + 1);
        }
    };

    const calendarCells = useMemo(() => {
        const firstDayOfWeek = (new Date(viewYear, viewMonth, 1).getDay() + 6) % 7; // Monday = 0
        const daysInMonth = new Date(viewYear, viewMonth + 1, 0).getDate();
        const cells: Array<{ day: number; iso: string; disabled: boolean } | null> = [];

        for (let i = 0; i < firstDayOfWeek; i += 1) {
            cells.push(null);
        }
        for (let day = 1; day <= daysInMonth; day += 1) {
            const iso = formatIsoDate(viewYear, viewMonth, day);
            const isBeforeMin = Boolean(minIso && iso < minIso);
            const isAfterMax = Boolean(maxIso && iso > maxIso);
            cells.push({
                day,
                iso,
                disabled: isBeforeMin || isAfterMax,
            });
        }
        return cells;
    }, [viewYear, viewMonth, minIso, maxIso]);

    const popoverContent =
        isOpen && !disabled ? (
            <div
                ref={popoverRef}
                role="dialog"
                aria-modal="false"
                aria-label={resolvedAriaLabel}
                data-testid="date-picker-popover"
                style={{
                    position: 'fixed',
                    left: `${coords.left}px`,
                    top: `${coords.top}px`,
                    width: `${POPOVER_WIDTH}px`,
                }}
                className="z-[130] max-h-[calc(100dvh-16px)] overflow-y-auto rounded-2xl bg-white border border-theme-subtle shadow-2xl p-3 select-none"
            >
                <div className="flex items-center justify-between gap-2 pb-2 mb-2 border-b border-theme-subtle/70">
                    <button
                        type="button"
                        onClick={handlePrevMonth}
                        disabled={!canGoPrevMonth}
                        aria-label={prevMonthLabel}
                        data-testid="date-picker-prev-month"
                        className="p-1.5 rounded-lg text-theme-secondary hover:bg-theme-primary/10 hover:text-theme-primary disabled:opacity-30 disabled:pointer-events-none transition-colors cursor-pointer"
                    >
                        <ChevronLeft size={16} />
                    </button>
                    <span
                        className="text-xs font-extrabold text-theme-secondary capitalize"
                        data-testid="date-picker-month-heading"
                    >
                        {monthHeading}
                    </span>
                    <button
                        type="button"
                        onClick={handleNextMonth}
                        disabled={!canGoNextMonth}
                        aria-label={nextMonthLabel}
                        data-testid="date-picker-next-month"
                        className="p-1.5 rounded-lg text-theme-secondary hover:bg-theme-primary/10 hover:text-theme-primary disabled:opacity-30 disabled:pointer-events-none transition-colors cursor-pointer"
                    >
                        <ChevronRight size={16} />
                    </button>
                </div>

            <div className="grid grid-cols-7 gap-1 mb-1 text-center">
                {weekdayLabels.map((label, idx) => (
                    <span
                        key={`${label}-${idx}`}
                        className="text-[10px] font-bold uppercase text-theme-light py-1"
                    >
                        {label}
                    </span>
                ))}
            </div>

            <div className="grid grid-cols-7 gap-1">
                {calendarCells.map((cell, idx) => {
                    if (!cell) {
                        return <span key={`empty-${idx}`} aria-hidden="true" />;
                    }
                    const isSelected = value === cell.iso;
                    const isToday = todayIso === cell.iso;
                    return (
                        <button
                            key={cell.iso}
                            type="button"
                            disabled={cell.disabled}
                            data-testid={`date-picker-day-${cell.iso}`}
                            onClick={() => {
                                onChange(cell.iso);
                                setIsOpen(false);
                            }}
                            aria-pressed={isSelected}
                            className={`h-8 rounded-lg text-xs font-semibold transition-colors ${
                                cell.disabled
                                    ? 'text-theme-placeholder/40 cursor-not-allowed'
                                    : isSelected
                                      ? 'bg-theme-primary text-white font-bold shadow-xs cursor-pointer'
                                      : isToday
                                        ? 'border border-theme-primary/50 text-theme-primary hover:bg-theme-primary/10 cursor-pointer'
                                        : 'text-theme-secondary hover:bg-theme-primary/10 hover:text-theme-primary cursor-pointer'
                            }`}
                        >
                            {cell.day}
                        </button>
                    );
                })}
            </div>
        </div>
    ) : null;

    return (
        <div ref={triggerRef} className="relative w-full">
            <input
                id={id}
                type="text"
                inputMode="text"
                pattern="\d{4}-\d{2}-\d{2}"
                placeholder="YYYY-MM-DD"
                autoComplete="off"
                value={value}
                required={required}
                disabled={disabled}
                onChange={(e) => onChange(e.target.value)}
                onClick={openPopover}
                data-testid={dataTestId}
                className={`w-full px-4 py-3 pr-10 bg-white border border-theme-subtle rounded-xl text-theme-secondary shadow-inner-soft transition-all duration-300 focus:outline-none focus:ring-2 focus:ring-theme-primary/20 focus:border-theme-primary focus:bg-white placeholder-theme-placeholder/50 text-base sm:text-sm ${className}`}
            />
            <button
                type="button"
                disabled={disabled}
                onClick={togglePopover}
                aria-label={resolvedAriaLabel}
                aria-haspopup="dialog"
                aria-expanded={isOpen && !disabled}
                data-testid="date-picker-trigger"
                className="absolute right-2.5 top-1/2 -translate-y-1/2 p-1.5 rounded-lg text-theme-light hover:text-theme-primary hover:bg-theme-primary/10 transition-colors cursor-pointer disabled:opacity-40"
            >
                <Calendar size={16} />
            </button>

            {popoverContent && typeof document !== 'undefined' && document.body
                ? createPortal(popoverContent, document.body)
                : popoverContent}
        </div>
    );
};
