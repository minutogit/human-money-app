import React from 'react';
import i18n from '../../i18n';
import { logger } from '../../utils/log';

interface ErrorBoundaryProps {
    children: React.ReactNode;
}

interface ErrorBoundaryState {
    hasError: boolean;
}

/**
 * Top-level crash safety net for unexpected React render/lifecycle errors.
 * Logs the error + compact component stack to the backend and offers a safe reload.
 */
export class ErrorBoundary extends React.Component<ErrorBoundaryProps, ErrorBoundaryState> {
    constructor(props: ErrorBoundaryProps) {
        super(props);
        this.state = { hasError: false };
    }

    static getDerivedStateFromError(): ErrorBoundaryState {
        return { hasError: true };
    }

    componentDidCatch(error: Error, info: React.ErrorInfo): void {
        const componentLine = info.componentStack
            ? info.componentStack
                  .split('\n')
                  .map((line) => line.trim())
                  .filter(Boolean)
                  .slice(0, 2)
                  .join(' <- ')
                  .slice(0, 300)
            : '';
        const prefix = componentLine
            ? `[ReactErrorBoundary] Render crash (${componentLine})`
            : '[ReactErrorBoundary] Render crash';
        void logger.error(prefix, error);
    }

    render(): React.ReactNode {
        if (this.state.hasError) {
            return (
                <div className="min-h-screen flex items-center justify-center p-6 bg-slate-50 text-slate-900">
                    <div className="max-w-md w-full rounded-2xl border border-slate-200 bg-white p-6 shadow-sm space-y-4 text-center">
                        <h1 className="text-lg font-bold">
                            {i18n.t('common.unexpectedErrorTitle', { defaultValue: 'Unexpected Error' })}
                        </h1>
                        <p className="text-sm text-slate-600">
                            {i18n.t('common.unexpectedErrorDesc', {
                                defaultValue:
                                    'The view encountered an unexpected problem and the error has been recorded in the local diagnostics log.',
                            })}
                        </p>
                        <button
                            type="button"
                            onClick={() => window.location.reload()}
                            className="px-4 py-2 rounded-xl bg-slate-900 text-white text-sm font-semibold hover:bg-slate-800 transition-colors cursor-pointer"
                        >
                            {i18n.t('common.reloadApp', { defaultValue: 'Reload App' })}
                        </button>
                    </div>
                </div>
            );
        }

        return this.props.children;
    }
}
