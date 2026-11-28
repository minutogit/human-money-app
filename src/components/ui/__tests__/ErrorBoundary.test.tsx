import React from 'react';
import { render, screen } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { ErrorBoundary } from '../ErrorBoundary';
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
});
