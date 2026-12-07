import React from 'react';
import { render, screen } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { ErrorBoundary } from '../ErrorBoundary';
import i18n from '../../../i18n';
import { logger } from '../../../utils/log';

vi.mock('../../../utils/log', () => ({
  logger: {
    debug: vi.fn(),
    info: vi.fn(),
    warn: vi.fn(),
    error: vi.fn(),
  },
}));

function ExplodingChild(): React.ReactNode {
  throw new Error('render boom');
}

describe('ErrorBoundary', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('renders children normally when no error is thrown', () => {
    render(
      <ErrorBoundary>
        <div>Healthy content</div>
      </ErrorBoundary>,
    );
    expect(screen.getByText('Healthy content')).toBeInTheDocument();
    expect(logger.error).not.toHaveBeenCalled();
  });

  it('logs uncaught render errors via logger.error and shows recovery fallback UI', () => {
    const consoleErrorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      render(
        <ErrorBoundary>
          <ExplodingChild />
        </ErrorBoundary>,
      );

      expect(screen.getByText('Unexpected Error')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Reload App' })).toBeInTheDocument();
      expect(logger.error).toHaveBeenCalledTimes(1);
      expect(logger.error).toHaveBeenCalledWith(
        expect.stringContaining('[ReactErrorBoundary] Render crash'),
        expect.objectContaining({ message: 'render boom' }),
      );
    } finally {
      consoleErrorSpy.mockRestore();
    }
  });

  it('renders localized German fallback UI when i18n language is set to de', async () => {
    const prevLang = i18n.language;
    const consoleErrorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      await i18n.changeLanguage('de');
      render(
        <ErrorBoundary>
          <ExplodingChild />
        </ErrorBoundary>,
      );

      expect(screen.getByText('Unerwarteter Fehler')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'App neu laden' })).toBeInTheDocument();
    } finally {
      await i18n.changeLanguage(prevLang);
      consoleErrorSpy.mockRestore();
    }
  });
});
