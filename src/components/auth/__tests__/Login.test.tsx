import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import { Login } from '../Login';
import { invoke } from '@tauri-apps/api/core';
import { ProfileInfo } from '../../../types';

const mockNavigate = vi.fn();
vi.mock('../../../context/NavigationContext', () => ({
  useNavigation: () => ({
    navigate: mockNavigate,
    goBack: vi.fn(),
    appState: { view: 'needs_login' },
  }),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-log', () => ({
  info: vi.fn(),
  error: vi.fn(),
}));

vi.mock('../../../utils/log', () => ({
  logger: {
    info: vi.fn(),
    error: vi.fn(),
  },
}));

describe('Login Component', () => {
  const mockProfiles: ProfileInfo[] = [
    { profileName: 'Test Profile 1', folderName: 'profile1' },
    { profileName: 'Test Profile 2', folderName: 'profile2' },
  ];

  const mockOnLoginSuccess = vi.fn();
  const mockOnSwitchToCreate = vi.fn();
  const mockOnSwitchToRestoreBackup = vi.fn();
  const mockOnSwitchToReset = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') {
        return Promise.resolve(mockProfiles);
      }
      if (cmd === 'get_local_instance_id') {
        return Promise.resolve('test-instance-id');
      }
      if (cmd === 'login') {
        return Promise.resolve(true);
      }
      return Promise.resolve(undefined);
    });
  });

  it('renders profile dropdown and password field', async () => {
    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    await waitFor(() => {
      expect(screen.getByLabelText(/Select Profile/i)).toBeInTheDocument();
      expect(screen.getByLabelText(/Password/i)).toBeInTheDocument();
    });
  });

  it('disables login button when password is empty', async () => {
    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    await waitFor(() => {
      const loginButton = screen.getByRole('button', { name: /Login/i });
      expect(loginButton).toBeDisabled();
    });
  });

  it('shows navigation buttons for creating, opening/restoring, and forgot password', async () => {
    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    await waitFor(() => {
      expect(screen.getByText(/CREATE NEW (PROFILE|WALLET)/i)).toBeInTheDocument();
      expect(screen.getByText(/OPEN \/ RESTORE EXISTING PROFILE/i)).toBeInTheDocument();
      expect(screen.getByText(/Forgot password\?/i)).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText(/OPEN \/ RESTORE EXISTING PROFILE/i));
    expect(mockOnSwitchToRestoreBackup).toHaveBeenCalled();

    fireEvent.click(screen.getByText(/Forgot password\?/i));
    expect(mockOnSwitchToReset).toHaveBeenCalled();
  });

  it('calls onLoginSuccess on valid credentials', async () => {
    const onSuccess = vi.fn();
    render(
      <Login
        onLoginSuccess={onSuccess}
        onSwitchToCreate={() => {}}
        onSwitchToRestoreBackup={() => {}}
        onSwitchToReset={() => {}}
      />
    );

    const passwordInput = await screen.findByLabelText(/Password/i);
    const loginButton = screen.getByRole('button', { name: /Login/i });

    fireEvent.change(passwordInput, { target: { value: 'password123' } });

    await waitFor(() => {
      expect(loginButton).not.toBeDisabled();
    });

    fireEvent.click(loginButton);

    await waitFor(
      () => {
        expect(invoke).toHaveBeenCalledWith('login', {
          folderName: 'profile1',
          password: 'password123',
          cleanupOnLogin: true,
          localInstanceId: 'test-instance-id',
        });
        expect(onSuccess).toHaveBeenCalledWith('Test Profile 1', 'profile1');
      },
      { timeout: 3000 }
    );
  });

  it('shows error message inside password prompt modal when verifyProfilePassword fails', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') {
        return Promise.resolve(mockProfiles);
      }
      if (cmd === 'get_local_instance_id') {
        return Promise.resolve('test-instance-id');
      }
      if (cmd === 'verify_profile_password') {
        return Promise.reject(new Error('Invalid password'));
      }
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const trashButton = await screen.findByTitle(/Delete Profile/i);
    fireEvent.click(trashButton);

    const passwordInput = await screen.findByLabelText(/(Profile|Wallet) Password/i);
    const verifyButton = screen.getByRole('button', { name: /Verify/i });

    fireEvent.change(passwordInput, { target: { value: 'wrong-password' } });
    fireEvent.click(verifyButton);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('verify_profile_password', {
        folderName: 'profile1',
        password: 'wrong-password',
      });
      expect(screen.getByText(/Authentication Error: Invalid password/i)).toBeInTheDocument();
      expect(invoke).not.toHaveBeenCalledWith('delete_profile', expect.anything());
    });
  });

  it('shows calm handover UI when login fails with supersededByHandover', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') {
        return Promise.resolve(mockProfiles);
      }
      if (cmd === 'get_local_instance_id') {
        return Promise.resolve('test-instance-id');
      }
      if (cmd === 'login') {
        return Promise.reject({
          code: 'error.security.supersededByHandover',
          message: 'Wallet superseded by handover',
          details: { targetEpoch: '3' },
        });
      }
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const passwordInput = await screen.findByLabelText(/Password/i);
    const loginButton = screen.getByRole('button', { name: /Login/i });

    fireEvent.change(passwordInput, { target: { value: 'password123' } });
    await waitFor(() => expect(loginButton).not.toBeDisabled());
    fireEvent.click(loginButton);

    await waitFor(() => {
      expect(screen.getByText(/(Profile|Wallet) Active on Another Device/i)).toBeInTheDocument();
      expect(screen.getByText(/Payments on this device are paused/i)).toBeInTheDocument();
      expect(screen.queryByText(/Epoch 3/i)).not.toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Switch Profile/i })).toBeInTheDocument();
      expect(mockOnLoginSuccess).not.toHaveBeenCalled();
    });
  });

  it('shows clone security alert UI when login fails with concurrentCloneDetected and navigates via onSwitchToRestoreBackup', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') {
        return Promise.resolve(mockProfiles);
      }
      if (cmd === 'get_local_instance_id') {
        return Promise.resolve('test-instance-id');
      }
      if (cmd === 'login') {
        return Promise.reject({
          code: 'error.security.concurrentCloneDetected',
          message: 'Concurrent clone detected',
        });
      }
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const passwordInput = await screen.findByLabelText(/Password/i);
    const loginButton = screen.getByRole('button', { name: /Login/i });

    fireEvent.change(passwordInput, { target: { value: 'password123' } });
    await waitFor(() => expect(loginButton).not.toBeDisabled());
    fireEvent.click(loginButton);

    await waitFor(() => {
      expect(screen.getByText(/Multi-Device Conflict Detected/i)).toBeInTheDocument();
      expect(mockOnLoginSuccess).not.toHaveBeenCalled();
    });

    fireEvent.click(
      screen.getByRole('button', {
        name: /Recover (Profile|Wallet) with (Seed Phrase|Recovery Words)/i,
      })
    );
    expect(mockOnSwitchToRestoreBackup).toHaveBeenCalled();
  });

  it('retains password on deviceMismatch so handoverToThisDevice submits non-empty password', async () => {
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'list_profiles') return Promise.resolve(mockProfiles);
      if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
      if (cmd === 'login') {
        return Promise.reject({
          code: 'error.auth.deviceMismatch',
          message: 'Device Mismatch',
        });
      }
      if (cmd === 'handover_to_this_device') return Promise.resolve(args);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:zAlice');
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const passwordInput = await screen.findByLabelText(/Password/i);
    const loginButton = screen.getByRole('button', { name: /Login/i });

    fireEvent.change(passwordInput, { target: { value: 'SecretPass-1' } });
    await waitFor(() => expect(loginButton).not.toBeDisabled());
    fireEvent.click(loginButton);

    const handoverBtn = await screen.findByRole('button', { name: /Perform Device Handover|Geräteübergabe durchführen/i });
    expect(handoverBtn).not.toBeDisabled();
    fireEvent.click(handoverBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'handover_to_this_device',
        expect.objectContaining({
          password: 'SecretPass-1',
        })
      );
    });
  });

  it('clears password input and shows verification error when login rejects with wrong password', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') return Promise.resolve(mockProfiles);
      if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
      if (cmd === 'login') return Promise.reject(new Error('Wrong password'));
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const passwordInput = await screen.findByLabelText(/Password/i);
    const loginButton = screen.getByRole('button', { name: /Login/i });

    fireEvent.change(passwordInput, { target: { value: 'WrongSecret-1' } });
    await waitFor(() => expect(loginButton).not.toBeDisabled());
    fireEvent.click(loginButton);

    await waitFor(() => {
      expect(screen.getByText('Verification Failure: Wrong password')).toBeInTheDocument();
      expect(passwordInput).toHaveValue('');
      expect(mockOnLoginSuccess).not.toHaveBeenCalled();
    });
  });

  it('handles PIN login failure counter and falls back to master password on pinWipedMaxAttempts', async () => {
    let pinAttempts = 0;
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') return Promise.resolve(mockProfiles);
      if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
      if (cmd === 'get_profile_pin_status') {
        return Promise.resolve({
          enabled: true,
          scope: 'dailyPay',
          failedAttempts: 0,
          maxAttempts: 5,
          remainingAttempts: 5,
        });
      }
      if (cmd === 'login_with_pin') {
        pinAttempts += 1;
        if (pinAttempts === 1) {
          return Promise.reject({
            code: 'error.auth.invalidPin',
            message: 'Invalid PIN',
            details: { remaining: '4' },
          });
        }
        return Promise.reject({
          code: 'error.auth.pinWipedMaxAttempts',
          message: 'PIN slot wiped',
        });
      }
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const pinInput = await screen.findByTestId('login-pin-input');
    const submitBtn = screen.getByRole('button', { name: /Login/i });

    // 1st failed attempt: decrements counter, clears PIN, stays in PIN mode
    fireEvent.change(pinInput, { target: { value: '111111' } });
    fireEvent.click(submitBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('login_with_pin', {
        folderName: 'profile1',
        pin: '111111',
        cleanupOnLogin: true,
        localInstanceId: 'test-instance-id',
      });
      expect(screen.getByText('Incorrect PIN. 4 attempt(s) remaining.')).toBeInTheDocument();
      expect(pinInput).toHaveValue('');
      expect(screen.getByTestId('login-pin-input')).toBeInTheDocument();
    });

    // Final attempt wipes PIN slot and switches auth mode back to master password
    fireEvent.change(screen.getByTestId('login-pin-input'), { target: { value: '222222' } });
    fireEvent.click(screen.getByRole('button', { name: /Login/i }));

    await waitFor(() => {
      expect(
        screen.getByText(
          'PIN removed after 5 failed attempts for your security. Please sign in with your master password.'
        )
      ).toBeInTheDocument();
      expect(screen.queryByTestId('login-pin-input')).not.toBeInTheDocument();
      expect(screen.getByLabelText(/Password/i)).toBeInTheDocument();
      expect(mockOnLoginSuccess).not.toHaveBeenCalled();
    });
  });

  it('keeps reclaim modal open and displays inline reclaimError when handover fails, then closes on success', async () => {
    let handoverCalls = 0;
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') return Promise.resolve(mockProfiles);
      if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
      if (cmd === 'login') {
        return Promise.reject({
          code: 'error.security.supersededByHandover',
          message: 'Superseded',
          details: { targetEpoch: '5' },
        });
      }
      if (cmd === 'handover_to_this_device') {
        handoverCalls += 1;
        if (handoverCalls === 1) {
          return Promise.reject(new Error('Wrong reclaim password'));
        }
        return Promise.resolve(undefined);
      }
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z6MkRecoveredUser');
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const passwordInput = await screen.findByLabelText(/Password/i);
    fireEvent.change(passwordInput, { target: { value: 'InitialPass1' } });
    fireEvent.click(screen.getByRole('button', { name: /Login/i }));

    // Superseded modal opens
    const toggleBtn = await screen.findByText(/Reactivate Profile on This Device/i);
    fireEvent.click(toggleBtn);

    const reclaimInputs = await screen.findAllByPlaceholderText('Enter Access Password');
    const reclaimInput = reclaimInputs[reclaimInputs.length - 1];
    fireEvent.change(reclaimInput, { target: { value: 'WrongReclaimPass1' } });

    const reclaimBtn = await screen.findByRole('button', { name: /Reclaim Profile on This Device/i });
    expect(reclaimBtn).not.toBeDisabled();
    fireEvent.click(reclaimBtn);

    // On failure, modal must remain open and display inline reclaimError inside modal
    await waitFor(() => {
      expect(handoverCalls).toBe(1);
      expect(screen.getByRole('button', { name: /Reclaim Profile on This Device/i })).toBeInTheDocument();
      expect(screen.getByTestId('reclaim-error-banner')).toHaveTextContent(/Wrong reclaim password/i);
    });

    // Positive baseline: second attempt succeeds, closes reclaim modal and displays PostHandoverSuccessModal
    fireEvent.click(screen.getByRole('button', { name: /Reclaim Profile on This Device/i }));
    await waitFor(() => {
      expect(handoverCalls).toBe(2);
      expect(screen.queryByRole('button', { name: /Reclaim Profile on This Device/i })).toBeNull();
      expect(screen.queryByText('did:key:z6MkRecoveredUser')).toBeNull();
      expect(screen.getByTestId('tech-id-value')).toHaveTextContent('…edUser');
    });
  });

  it('routes form Enter submit to handoverToThisDevice instead of login when showHandoverUI is active', async () => {
    let loginCount = 0;
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') return Promise.resolve(mockProfiles);
      if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
      if (cmd === 'login') {
        loginCount += 1;
        return Promise.reject({
          code: 'error.auth.deviceMismatch',
          message: 'Device Mismatch',
        });
      }
      if (cmd === 'handover_to_this_device') return Promise.resolve(undefined);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z6MkHandoverUser');
      return Promise.resolve(undefined);
    });

    const { container } = render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const passwordInput = await screen.findByLabelText(/Password/i);
    fireEvent.change(passwordInput, { target: { value: 'SecretPass123' } });
    fireEvent.click(screen.getByRole('button', { name: /Login/i }));

    await waitFor(() => {
      expect(
        screen.getByRole('button', { name: /Perform Device Handover|Geräteübergabe durchführen/i })
      ).toBeInTheDocument();
    });

    // Submitting form via Enter key while handover UI is active must call handover_to_this_device, not login
    const form = container.querySelector('form');
    expect(form).not.toBeNull();
    fireEvent.submit(form!);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('handover_to_this_device', {
        folderName: 'profile1',
        password: 'SecretPass123',
        localInstanceId: 'test-instance-id',
      });
      expect(screen.queryByText('did:key:z6MkHandoverUser')).toBeNull();
      expect(screen.getByTestId('tech-id-value')).toHaveTextContent('…erUser');
    });
    expect(loginCount).toBe(1);
  });

  it('renders error alert above submit button so feedback stays visible in 800x780 viewports', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') return Promise.resolve(mockProfiles);
      if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
      if (cmd === 'login') {
        return Promise.reject({
          code: 'error.auth.invalidPassword',
          message: 'Storage Error: Authentication failed: Invalid password or recovery identity.',
        });
      }
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const passwordInput = await screen.findByLabelText(/Password/i);
    fireEvent.change(passwordInput, { target: { value: 'WrongPassword!' } });
    const submitBtn = screen.getByRole('button', { name: /Login|Sign In|Anmelden/i });
    fireEvent.click(submitBtn);

    const alertEl = await screen.findByRole('alert');
    expect(
      Boolean(alertEl.compareDocumentPosition(submitBtn) & Node.DOCUMENT_POSITION_FOLLOWING),
    ).toBe(true);
  });

  it('renames selected local profile via modal, updates list, and displays errors on failure', async () => {
    let shouldFail = false;
    (invoke as Mock).mockImplementation((cmd: string, args?: { folderName?: string; newName?: string }) => {
      if (cmd === 'list_profiles') return Promise.resolve(mockProfiles);
      if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
      if (cmd === 'rename_profile') {
        if (shouldFail) {
          return Promise.reject(new Error('Profile name cannot be empty'));
        }
        return Promise.resolve({
          folderName: args?.folderName ?? 'profile1',
          profileName: args?.newName ?? 'Renamed',
        });
      }
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const renameBtn = await screen.findByTestId('rename-profile-btn');
    fireEvent.click(renameBtn);

    const input = await screen.findByTestId('rename-profile-input');
    expect(input).toHaveValue('Test Profile 1');
    fireEvent.change(input, { target: { value: 'Main Household' } });
    fireEvent.click(screen.getByTestId('confirm-rename-profile-btn'));

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('rename_profile', {
        folderName: 'profile1',
        newName: 'Main Household',
      });
      expect(screen.getByRole('option', { name: 'Main Household' })).toBeInTheDocument();
    });

    // Error path keeps modal open and surfaces localized failure message
    shouldFail = true;
    fireEvent.click(screen.getByTestId('rename-profile-btn'));
    const input2 = await screen.findByTestId('rename-profile-input');
    fireEvent.change(input2, { target: { value: 'Invalid Target' } });
    fireEvent.click(screen.getByTestId('confirm-rename-profile-btn'));

    await waitFor(() => {
      expect(screen.getByText(/Profile name cannot be empty/i)).toBeInTheDocument();
    });
    expect(screen.getByTestId('rename-profile-input')).toBeInTheDocument();
  });

  it('displays prefix badge only when selected profile userId carries a subaccount prefix', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'list_profiles') {
        return Promise.resolve([
          {
            profileName: 'Privat',
            folderName: 'root_prof',
            userId: 'did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK',
          },
          {
            profileName: 'Firma',
            folderName: 'firma_prof',
            userId: 'firma:abc@did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK',
          },
        ]);
      }
      if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
      return Promise.resolve(undefined);
    });

    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const select = await screen.findByLabelText(/Select Profile/i);
    expect(screen.queryByTestId('login-profile-prefix-badge')).not.toBeInTheDocument();

    fireEvent.change(select, { target: { value: 'firma_prof' } });
    const badge = await screen.findByTestId('login-profile-prefix-badge');
    expect(badge).toHaveTextContent('firma');
  });

  it('clips decorative auth background and renders compact upward language dropdown below the card', async () => {
    render(
      <Login
        onLoginSuccess={mockOnLoginSuccess}
        onSwitchToCreate={mockOnSwitchToCreate}
        onSwitchToRestoreBackup={mockOnSwitchToRestoreBackup}
        onSwitchToReset={mockOnSwitchToReset}
      />
    );

    const bgDecor = await screen.findByTestId('auth-bg-decor');
    expect(bgDecor.className).toContain('overflow-hidden');

    const langTrigger = screen.getByTestId('language-selector-compact');
    expect(langTrigger).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByTestId('language-selector-menu')).not.toBeInTheDocument();

    fireEvent.click(langTrigger);
    expect(langTrigger).toHaveAttribute('aria-expanded', 'true');
    const menu = screen.getByTestId('language-selector-menu');
    expect(menu.className).toContain('bottom-full');
    const options = menu.querySelectorAll('[role="option"]');
    expect(options.length).toBe(5);
    expect(Array.from(options).some((opt) => opt.getAttribute('aria-selected') === 'true')).toBe(true);

    // Escape closes the language dropdown
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByTestId('language-selector-menu')).not.toBeInTheDocument();
  });
});
