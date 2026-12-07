import React from 'react';

export interface ConfirmSummaryListProps {
    children: React.ReactNode;
    className?: string;
    testId?: string;
}

export const ConfirmSummaryList: React.FC<ConfirmSummaryListProps> = ({
    children,
    className = '',
    testId,
}) => (
    <div
        data-testid={testId}
        className={`rounded-2xl border border-theme-subtle bg-bg-app/70 divide-y divide-theme-subtle/70 ${className}`}
    >
        {children}
    </div>
);

export interface ConfirmSummaryRowProps {
    label: React.ReactNode;
    value: React.ReactNode;
    emphasize?: boolean;
    valueClassName?: string;
}

export const ConfirmSummaryRow: React.FC<ConfirmSummaryRowProps> = ({
    label,
    value,
    emphasize = false,
    valueClassName = '',
}) => (
    <div className="flex items-baseline justify-between gap-3 px-4 py-2.5 text-sm">
        <span className="text-theme-light font-medium shrink-0">{label}</span>
        <span
            className={`text-right min-w-0 break-words ${
                emphasize
                    ? 'font-black text-theme-primary'
                    : 'font-semibold text-theme-secondary'
            } ${valueClassName}`}
        >
            {value}
        </span>
    </div>
);

export type ConfirmSummaryCalloutTone = 'info' | 'warning' | 'danger' | 'success';

const CALLOUT_TONE_CLASSES: Record<ConfirmSummaryCalloutTone, string> = {
    info: 'bg-sky-50 border-sky-200 text-sky-900',
    warning: 'bg-amber-50 border-amber-200 text-amber-900',
    danger: 'bg-rose-50 border-rose-200 text-rose-900',
    success: 'bg-emerald-50 border-emerald-200 text-emerald-900',
};

export interface ConfirmSummaryCalloutProps {
    tone?: ConfirmSummaryCalloutTone;
    title?: React.ReactNode;
    children: React.ReactNode;
    className?: string;
    testId?: string;
}

export const ConfirmSummaryCallout: React.FC<ConfirmSummaryCalloutProps> = ({
    tone = 'info',
    title,
    children,
    className = '',
    testId,
}) => (
    <div
        data-testid={testId}
        className={`rounded-2xl border px-3.5 py-2.5 text-xs leading-relaxed ${CALLOUT_TONE_CLASSES[tone]} ${className}`}
    >
        {title && <p className="font-bold mb-1">{title}</p>}
        <div>{children}</div>
    </div>
);
