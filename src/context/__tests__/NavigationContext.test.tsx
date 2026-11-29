import { render, screen, act, waitFor } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import {
  NavigationProvider,
  useNavigation,
  useOptionalNavigation,
} from '../NavigationContext';
import { AppState } from '../../types';
import { profileService } from '../../services/profileService';
import { authService } from '../../services/authService';

vi.mock('@tauri-apps/api/app', () => ({
  getVersion: vi.fn().mockResolvedValue('0.3.0'),
}));

const mockNotifyLogin = vi.fn();
vi.mock('../SessionContext', () => ({
  useSession: () => ({
    notifyLogin: mockNotifyLogin,
  }),
}));

vi.mock('../../services/profileService', () => ({
  profileService: {
    getProfile: vi.fn(),
  },
}));

vi.mock('../../services/authService', () => ({
  authService: {
    listProfiles: vi.fn(),
  },
}));

function NavigationConsumer() {
  const {
    appState,
    navigate,
    navigateToSettingsSection,
    goBack,
    isSidebarOpen,
    setSidebarOpen,
    appVersion,
    checkProfile,
  } = useNavigation();

  return (
    <div>
      <div data-testid="current-view">{appState.view}</div>
      <div data-testid="voucher-id">
        {'voucherId' in appState ? appState.voucherId : ''}
      </div>
      <div data-testid="initial-section">
        {'initialSection' in appState && appState.initialSection ? appState.initialSection : ''}
      </div>
      <div data-testid="sidebar-open">{String(isSidebarOpen)}</div>
      <div data-testid="app-version">{appVersion}</div>

      <button onClick={() => navigate({ view: 'wallet' })}>Nav Wallet</button>
      <button
        onClick={() =>
          navigate({ view: 'voucher_details', voucherId: 'voucher-123' })
        }
      >
        Nav Voucher Details
      </button>
      <button onClick={() => navigate({ view: 'settings' })}>Nav Settings</button>
      <button onClick={() => navigateToSettingsSection('backup')}>Nav Settings Backup</button>
      <button onClick={() => navigate({ view: 'transaction_history' })}>Nav History</button>
      <button onClick={() => navigate({ view: 'logged_in' })}>Nav Logged In</button>
      <button onClick={() => navigate({ view: 'needs_login' })}>Nav Needs Login</button>
      <button onClick={() => navigate({ view: 'restore_backup' })}>Nav Restore Backup</button>
      <button
        onClick={() =>
          navigate({
            view: 'voucher_details',
            voucherId: 'voucher-456',
            previousView: { view: 'wallet' },
          })
        }
      >
        Nav Voucher Details With Prev
      </button>
      <button onClick={() => goBack()}>Go Back</button>
      <button onClick={() => setSidebarOpen(true)}>Open Sidebar</button>
      <button onClick={() => setSidebarOpen(false)}>Close Sidebar</button>
      <button onClick={() => void checkProfile()}>Run Check Profile</button>
    </div>
  );
}

describe('NavigationContext', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    (profileService.getProfile as Mock).mockResolvedValue({
      id: 'did:key:zUser123',
      firstName: 'Alice',
    });
    (authService.listProfiles as Mock).mockResolvedValue([]);
  });

  it('initializes appVersion and automatically sets logged_in when profile session is active', async () => {
    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
      expect(screen.getByTestId('app-version')).toHaveTextContent('0.3.0');
    });

    expect(mockNotifyLogin).toHaveBeenCalledWith('Alice');
  });

  it('sets needs_login on mount when no active session profile exists', async () => {
    (profileService.getProfile as Mock).mockRejectedValue(new Error('No session'));

    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('needs_login');
    });

    expect(authService.listProfiles).toHaveBeenCalledTimes(1);
  });

  it('manages multi-step navigation history stack and falls back to logged_in when empty', async () => {
    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
    });

    // Step 1: Navigate to 'wallet'
    await act(async () => {
      screen.getByText('Nav Wallet').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');

    // Step 2: Navigate to 'voucher_details'
    await act(async () => {
      screen.getByText('Nav Voucher Details').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('voucher_details');
    expect(screen.getByTestId('voucher-id')).toHaveTextContent('voucher-123');

    // Step 3: Navigate to 'settings'
    await act(async () => {
      screen.getByText('Nav Settings').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('settings');

    // Step 4: Go Back -> should return to 'voucher_details'
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('voucher_details');
    expect(screen.getByTestId('voucher-id')).toHaveTextContent('voucher-123');

    // Step 5: Go Back -> should return to 'wallet'
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');

    // Step 6: Go Back -> should return to 'logged_in'
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');

    // Step 7: Go Back on empty stack -> should stay/fallback to 'logged_in'
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
  });

  it('resets the history stack cleanly when navigating to logged_in, needs_login, or loading', async () => {
    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
    });

    // Build some history
    await act(async () => {
      screen.getByText('Nav Wallet').click();
    });
    await act(async () => {
      screen.getByText('Nav Settings').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('settings');

    // Navigate to logged_in (resets history stack)
    await act(async () => {
      screen.getByText('Nav Logged In').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');

    // Going back should not return to settings or wallet; stack is empty, falls back to logged_in
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');

    // Test needs_login reset as well
    await act(async () => {
      screen.getByText('Nav Wallet').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');

    await act(async () => {
      screen.getByText('Nav Needs Login').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('needs_login');

    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
  });

  it('supports explicit previousView compatibility without leaving duplicate entries on the stack', async () => {
    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
    });

    // Navigate to 'wallet'
    await act(async () => {
      screen.getByText('Nav Wallet').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');

    // Navigate to voucher_details with previousView = { view: 'wallet' }
    await act(async () => {
      screen.getByText('Nav Voucher Details With Prev').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('voucher_details');
    expect(screen.getByTestId('voucher-id')).toHaveTextContent('voucher-456');

    // Go back once -> returns to 'wallet' and cleans duplicate wallet entry from stack
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');

    // Next go back -> returns to 'logged_in' directly (not a second wallet entry!)
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
  });

  it('does not duplicate history entries when repeatedly navigating to the same view', async () => {
    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
    });

    // Navigate to wallet
    await act(async () => {
      screen.getByText('Nav Wallet').click();
    });
    // Navigate to wallet again
    await act(async () => {
      screen.getByText('Nav Wallet').click();
    });

    // Navigate to settings
    await act(async () => {
      screen.getByText('Nav Settings').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('settings');

    // First back goes to wallet
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');

    // Second back goes directly to logged_in, not duplicate wallet
    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
  });

  it('caps history stack to maximum 20 entries preventing unbounded growth', async () => {
    let navContext!: ReturnType<typeof useNavigation>;
    function Inspector() {
      navContext = useNavigation();
      return <div data-testid="view">{navContext.appState.view}</div>;
    }

    render(
      <NavigationProvider>
        <Inspector />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('view')).toHaveTextContent('logged_in');
    });

    // Push 25 alternating views
    await act(async () => {
      for (let i = 0; i < 25; i++) {
        const viewName: AppState['view'] = i % 2 === 0 ? 'wallet' : 'settings';
        navContext.navigate({ view: viewName } as AppState);
      }
    });

    // Exactly 20 previous entries are retained before falling back to logged_in on the 21st pop.
    for (let i = 0; i < 20; i++) {
      await act(async () => {
        navContext.goBack();
      });
    }
    expect(['wallet', 'settings']).toContain(navContext.appState.view);

    await act(async () => {
      navContext.goBack();
    });
    expect(navContext.appState.view).toBe('logged_in');
  });

  it('controls sidebar open and closed state', async () => {
    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('sidebar-open')).toHaveTextContent('false');
    });

    await act(async () => {
      screen.getByText('Open Sidebar').click();
    });
    expect(screen.getByTestId('sidebar-open')).toHaveTextContent('true');

    await act(async () => {
      screen.getByText('Close Sidebar').click();
    });
    expect(screen.getByTestId('sidebar-open')).toHaveTextContent('false');
  });

  it('throws an error when useNavigation is used outside of NavigationProvider', () => {
    function InvalidConsumer() {
      useNavigation();
      return null;
    }

    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      expect(() => render(<InvalidConsumer />)).toThrow(
        'useNavigation must be used within a NavigationProvider'
      );
    } finally {
      errorSpy.mockRestore();
    }
  });

  it('returns null when useOptionalNavigation is used outside of NavigationProvider', () => {
    let capturedContext: unknown = 'init';
    function OptionalConsumer() {
      capturedContext = useOptionalNavigation();
      return null;
    }

    render(<OptionalConsumer />);
    expect(capturedContext).toBeNull();
  });

  it('does not overwrite non-loading startup navigation when async checkProfile finishes later', async () => {
    let resolveProfiles!: (val: unknown[]) => void;
    (profileService.getProfile as Mock).mockRejectedValue(new Error('No active session'));
    (authService.listProfiles as Mock).mockReturnValue(
      new Promise((resolve) => {
        resolveProfiles = resolve;
      })
    );

    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    expect(screen.getByTestId('current-view')).toHaveTextContent('loading');

    await act(async () => {
      screen.getByText('Nav Wallet').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');

    await act(async () => {
      resolveProfiles([]);
    });

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');
    });
  });

  it('navigateToSettingsSection navigates with exact initialSection and records history', async () => {
    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
    });

    await act(async () => {
      screen.getByText('Nav Settings Backup').click();
    });

    expect(screen.getByTestId('current-view')).toHaveTextContent('settings');
    expect(screen.getByTestId('initial-section')).toHaveTextContent('backup');

    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
  });

  it('resolves profileName and folderName from listProfiles on auto-login and falls back to needs_login when listProfiles fails', async () => {
    (authService.listProfiles as Mock).mockResolvedValueOnce([
      { userId: 'did:key:zUser123', profileName: 'Alice Profile', folderName: 'alice_dir' },
    ]);

    const first = render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(mockNotifyLogin).toHaveBeenCalledWith('Alice Profile', 'alice_dir');
    });
    first.unmount();

    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      (profileService.getProfile as Mock).mockRejectedValueOnce(new Error('No session'));
      (authService.listProfiles as Mock).mockRejectedValueOnce(new Error('IO failure'));

      render(
        <NavigationProvider>
          <NavigationConsumer />
        </NavigationProvider>
      );

      await waitFor(() => {
        expect(screen.getByTestId('current-view')).toHaveTextContent('needs_login');
      });
    } finally {
      errorSpy.mockRestore();
    }
  });

  it('keeps pre-auth history within pre-auth views but clears it when crossing to authenticated views', async () => {
    (profileService.getProfile as Mock).mockRejectedValueOnce(new Error('No session'));

    render(
      <NavigationProvider>
        <NavigationConsumer />
      </NavigationProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('current-view')).toHaveTextContent('needs_login');
    });

    // Positive control: pre-auth -> pre-auth retains back navigation to needs_login.
    await act(async () => {
      screen.getByText('Nav Restore Backup').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('restore_backup');

    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('needs_login');

    // Invariant: restore_backup -> wallet (crossing pre-auth boundary) must clear pre-auth history,
    // so goBack from wallet goes to logged_in rather than leaking back to restore_backup.
    await act(async () => {
      screen.getByText('Nav Restore Backup').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('restore_backup');

    await act(async () => {
      screen.getByText('Nav Wallet').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('wallet');

    await act(async () => {
      screen.getByText('Go Back').click();
    });
    expect(screen.getByTestId('current-view')).toHaveTextContent('logged_in');
  });
});
