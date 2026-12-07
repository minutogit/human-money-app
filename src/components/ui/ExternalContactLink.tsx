import React from 'react';
import { useTranslation } from 'react-i18next';
import { ExternalTargetKind, normalizeExternalTarget, openExternalTarget } from '../../utils/externalLinks';

export interface ExternalContactLinkProps {
    kind: ExternalTargetKind;
    value: string;
    className?: string;
    children?: React.ReactNode;
    stopPropagation?: boolean;
    testId?: string;
}

/**
 * Renders validated external HTTP(S), email, or phone contact targets as an accessible
 * native-opener button, never a raw HTML anchor tag inside the Tauri WebView.
 * Invalid/unsafe values are rendered as inert non-interactive text.
 */
export const ExternalContactLink: React.FC<ExternalContactLinkProps> = ({
    kind,
    value,
    className = 'text-theme-primary hover:underline text-left cursor-pointer',
    children,
    stopPropagation = false,
    testId,
}) => {
    const { t } = useTranslation();
    const normalized = normalizeExternalTarget(value, kind);

    if (!normalized) {
        return <span className="text-left break-all">{children ?? value}</span>;
    }

    return (
        <button
            type="button"
            data-testid={testId}
            onClick={(e) => {
                if (stopPropagation) {
                    e.stopPropagation();
                }
                void openExternalTarget(value, kind, t);
            }}
            className={className}
        >
            {children ?? normalized.copyValue}
        </button>
    );
};
