import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import { BugReportView } from '../BugReportView';
import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import { writeText as tauriWriteText } from '@tauri-apps/plugin-clipboard-manager';
import { setFrontendDebugLogging } from '../../../utils/log';

// Mock the Tauri opener plugin
vi.mock('@tauri-apps/plugin-opener', () => ({
  openUrl: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('../../../utils/log', () => ({
  logger: {
    debug: vi.fn(),
    info: vi.fn(),
    warn: vi.fn(),
    error: vi.fn(),
  },
  setFrontendDebugLogging: vi.fn(),
}));

describe('BugReportView Component', () => {
  const mockOnBack = vi.fn();
  const mockLogs = '2026-05-25 INFO: Application started\n2026-05-25 WARN: Low memory';
  const writeTextMock = vi.fn().mockResolvedValue(undefined);

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as Mock).mockReset();
    
    // Setup clipboard mock
    Object.assign(navigator, {
      clipboard: {
        writeText: writeTextMock,
      },
    });
    writeTextMock.mockClear();
  });

  it('renders loading state initially and then shows logs', async () => {
    let resolveLogs!: (val: string) => void;
    (invoke as Mock).mockImplementationOnce(
      () => new Promise<string>((resolve) => {
        resolveLogs = resolve;
      }),
    );

    render(<BugReportView onBack={mockOnBack} />);

    // Verify loading indicator is displayed first
    expect(screen.getByText(/Loading Logs.../i)).toBeInTheDocument();

    resolveLogs(mockLogs);

    // Verify logs and elements are rendered after fetching
    await waitFor(() => {
      const preElement = screen.getByText((content, element) => {
        return element?.tagName.toLowerCase() === 'pre' && content.includes('Application started');
      });
      expect(preElement).toBeInTheDocument();
      expect(preElement.textContent).toBe(mockLogs);
    });

    expect(screen.getByText('Report a Bug')).toBeInTheDocument();
    expect(screen.getByText('Privacy Warning')).toBeInTheDocument();
  });

  it('invokes get_latest_logs on mount', async () => {
    (invoke as Mock).mockResolvedValue(mockLogs);

    render(<BugReportView onBack={mockOnBack} />);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('get_latest_logs');
    });
  });

  it('handles errors when fetching logs', async () => {
    (invoke as Mock).mockRejectedValue(new Error('Failed to read logs'));

    render(<BugReportView onBack={mockOnBack} />);

    await waitFor(() => {
      expect(screen.getByText('Failed to load logs')).toBeInTheDocument();
    });
  });

  it('copies logs to clipboard when copy button is clicked', async () => {
    (invoke as Mock).mockResolvedValue(mockLogs);

    render(<BugReportView onBack={mockOnBack} />);

    // Wait for logs to load
    const copyButton = await screen.findByRole('button', { name: /Copy Logs/i });

    fireEvent.click(copyButton);

    expect(tauriWriteText).toHaveBeenCalledWith(mockLogs);
    
    // Check that button shows "Copied!" feedback
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Copied!/i })).toBeInTheDocument();
    });
  });

  it('opens github issues URL when open issue button is clicked', async () => {
    (invoke as Mock).mockResolvedValue(mockLogs);

    render(<BugReportView onBack={mockOnBack} />);

    const openIssueButton = await screen.findByRole('button', { name: /Open GitHub Issue/i });

    fireEvent.click(openIssueButton);

    expect(openUrl).toHaveBeenCalledWith('https://github.com/minutogit/human-money-app/issues/new');
  });

  it('calls onBack when the back button is clicked', async () => {
    (invoke as Mock).mockResolvedValue(mockLogs);

    render(<BugReportView onBack={mockOnBack} />);

    // PageLayout rendering header back button is a button with Title="Back"
    const backButton = await screen.findByTitle('Back');
    fireEvent.click(backButton);

    expect(mockOnBack).toHaveBeenCalled();
  });

  it('handles empty logs fallback and surfaces openUrl failure without crashing', async () => {
    (invoke as Mock).mockResolvedValue('');
    vi.mocked(openUrl).mockRejectedValueOnce(new Error('browser launch failed'));

    render(<BugReportView onBack={mockOnBack} />);

    expect(await screen.findByText(/No logs recorded\./i)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Copy Logs/i })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /Open GitHub Issue/i }));
    await waitFor(() => {
      expect(screen.getByText(/browser launch failed/i)).toBeInTheDocument();
    });
  });

  it('loads debug logging status, toggles it on, and refreshes logs', async () => {
    let debugState = false;
    let fetchCount = 0;
    (invoke as Mock).mockImplementation(async (cmd: string, args?: { enabled?: boolean }) => {
      if (cmd === 'get_latest_logs') {
        fetchCount += 1;
        return fetchCount === 1 ? mockLogs : `${mockLogs}\nDEBUG: details`;
      }
      if (cmd === 'get_debug_logging') {
        return debugState;
      }
      if (cmd === 'set_debug_logging') {
        debugState = Boolean(args?.enabled);
        return debugState;
      }
      return undefined;
    });

    render(<BugReportView onBack={mockOnBack} />);

    const toggle = await screen.findByRole('switch', {
      name: /Detailed diagnostics log/i,
    });
    await waitFor(() => {
      expect(toggle).toHaveAttribute('aria-checked', 'false');
    });

    fireEvent.click(toggle);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('set_debug_logging', { enabled: true });
      expect(toggle).toHaveAttribute('aria-checked', 'true');
      expect(screen.getByText('Active (until restart)')).toBeInTheDocument();
    });

    await waitFor(() => {
      expect(screen.getByText(/DEBUG: details/)).toBeInTheDocument();
    });
  });

  it('hydrates initial active debug status from backend and toggles it off', async () => {
    (invoke as Mock).mockImplementation(async (cmd: string, args?: { enabled?: boolean }) => {
      if (cmd === 'get_latest_logs') return mockLogs;
      if (cmd === 'get_debug_logging') return true;
      if (cmd === 'set_debug_logging') return Boolean(args?.enabled);
      return undefined;
    });

    render(<BugReportView onBack={mockOnBack} />);

    const toggle = await screen.findByRole('switch', {
      name: /Detailed diagnostics log/i,
    });
    await waitFor(() => {
      expect(toggle).toHaveAttribute('aria-checked', 'true');
      expect(screen.getByText('Active (until restart)')).toBeInTheDocument();
      expect(setFrontendDebugLogging).toHaveBeenCalledWith(true);
    });

    fireEvent.click(toggle);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('set_debug_logging', { enabled: false });
      expect(toggle).toHaveAttribute('aria-checked', 'false');
      expect(setFrontendDebugLogging).toHaveBeenCalledWith(false);
    });
  });

  it('still hydrates debug toggle when loading logs fails', async () => {
    (invoke as Mock).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_latest_logs') throw new Error('log read failed');
      if (cmd === 'get_debug_logging') return true;
      return undefined;
    });

    render(<BugReportView onBack={mockOnBack} />);

    await waitFor(() => {
      expect(screen.getByText('Failed to load logs')).toBeInTheDocument();
    });
    const toggle = screen.getByRole('switch', {
      name: /Detailed diagnostics log/i,
    });
    await waitFor(() => {
      expect(toggle).toHaveAttribute('aria-checked', 'true');
      expect(setFrontendDebugLogging).toHaveBeenCalledWith(true);
    });
  });

  it('surfaces an error banner if toggling debug logging fails without flipping state', async () => {
    (invoke as Mock).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_latest_logs') return mockLogs;
      if (cmd === 'get_debug_logging') return false;
      if (cmd === 'set_debug_logging') throw new Error('toggle failed');
      return undefined;
    });

    render(<BugReportView onBack={mockOnBack} />);

    const toggle = await screen.findByRole('switch', {
      name: /Detailed diagnostics log/i,
    });
    await waitFor(() => {
      expect(toggle).not.toBeDisabled();
    });
    fireEvent.click(toggle);

    await waitFor(() => {
      expect(screen.getByText(/toggle failed/i)).toBeInTheDocument();
    });
    expect(toggle).toHaveAttribute('aria-checked', 'false');
  });
});
