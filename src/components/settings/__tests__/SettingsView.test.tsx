import { render, screen, waitFor, fireEvent, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import { SettingsView } from '../SettingsView';
import { UiModeProvider } from '../../../context/UiModeContext';
import { settingsService } from '../../../services/settingsService';
import { recoveryService } from '../../../services/recoveryService';
import { authService } from '../../../services/authService';
import { profileService } from '../../../services/profileService';
import { writeText as tauriWriteText } from '@tauri-apps/plugin-clipboard-manager';
import { AppConfigDto, RecoveryProtectionStatusDto, UiMode } from '../../../types';

const { mockChangeLanguage, mockNavigate } = vi.hoisted(() => ({
  mockChangeLanguage: vi.fn(),
  mockNavigate: vi.fn(),
}));

let mockAppState: { view: string; initialSection?: string } = { view: 'settings' };

vi.mock('../../../context/NavigationContext', () => ({
  useNavigation: () => ({
    appState: mockAppState,
    navigate: mockNavigate,
    navigateToSettingsSection: vi.fn(),
    goBack: vi.fn(),
    isSidebarOpen: false,
    setSidebarOpen: vi.fn(),
    appVersion: '0.3.0',
    checkProfile: vi.fn(),
  }),
  useOptionalNavigation: () => ({
    appState: mockAppState,
    navigate: mockNavigate,
    navigateToSettingsSection: vi.fn(),
    goBack: vi.fn(),
    isSidebarOpen: false,
    setSidebarOpen: vi.fn(),
    appVersion: '0.3.0',
    checkProfile: vi.fn(),
  }),
}));

vi.mock('react-i18next', async () => {
  const enMod = await import('../../../locales/en.json');
  const enTranslations = enMod.default as Record<string, string>;

  const stableT = (key: string, options?: Record<string, unknown>) => {
    let val = enTranslations[key] || key;
    if (options && typeof options === 'object') {
      for (const [k, v] of Object.entries(options)) {
        val = val.replace(new RegExp(`\\{\\{\\s*${k}\\s*\\}\\}`, 'g'), String(v));
      }
    }
    return val;
  };

  return {
    useTranslation: () => ({
      t: stableT,
      i18n: { language: 'en', changeLanguage: mockChangeLanguage },
      ready: true,
    }),
  };
});

// Mock dependencies
vi.mock('../../../services/settingsService', () => ({
  settingsService: {
    getConfig: vi.fn(),
    patchUiPreferences: vi.fn(),
    patchSecurityPolicy: vi.fn(),
    getLockProtectionOverview: vi.fn().mockResolvedValue({
      status: 'none',
      readyTrustedCount: 0,
      servers: [],
      hasOfflineCachedAnchor: false,
      unresolvedIntentsCount: 0,
      pendingRestoreReconciliation: false,
    }),
    setLockServerTrust: vi.fn(),
    refreshLockServers: vi.fn(),
    prewarmL2Checkout: vi.fn().mockResolvedValue(undefined),
    getReachPreset: vi.fn().mockResolvedValue({
      ownListMaxHops: 2,
      cardMaxHops: 2,
      shareMinLevel: 1,
      mediaAutoLoadMaxHops: 2,
      wotShareViaSync: true,
    }),
    getStorageUsageSummary: vi.fn().mockResolvedValue({
      sealedBytes: 2048,
      sealedFileCount: 10,
      deviceStateBytes: 512,
      cacheBytes: 4096,
      cacheFileCount: 3,
    }),
    clearLocalCache: vi.fn().mockResolvedValue(3),
  },
}));

vi.mock('../../../services/recoveryService', () => ({
  recoveryService: {
    getRecoveryProtectionStatus: vi.fn().mockResolvedValue(null),
  },
}));

vi.mock('../../../services/authService', () => ({
  authService: {
    getLocalInstanceId: vi.fn(),
    listProfiles: vi.fn(),
    deleteProfile: vi.fn(),
    getProfilePinStatus: vi.fn().mockResolvedValue({ enabled: false, scope: 'dailyPay' }),
  },
}));

vi.mock('../../../services/profileService', () => ({
  profileService: {
    getUserId: vi.fn(),
  },
}));

vi.mock('../../../services/marketService', () => ({
  marketService: {
    discoverAvailableSyncs: vi.fn().mockResolvedValue([]),
    getSyncAdminStatus: vi.fn().mockResolvedValue(null),
    probePublicSync: vi.fn(),
    savePublicSync: vi.fn(),
    probeContactSyncs: vi.fn().mockResolvedValue([]),
    prepareSyncSetup: vi.fn(),
    getRustSyncConfig: vi.fn().mockResolvedValue(''),
    setCardMaxHops: vi.fn().mockResolvedValue(2),
  },
}));

vi.mock('../../../services/backupService', () => ({
  backupService: {
    getBackupStatus: vi.fn().mockResolvedValue({
      status: 'ok',
      lastBackupAt: null,
      backupDirty: false,
      syncFolder: null,
      changedBlobs: 0,
      syncBackupEnabled: true,
      lastSyncBackupAt: null,
      hasAuthorizedSyncBackupTarget: true,
    }),
    exportBackupFile: vi.fn(),
    markBackupExported: vi.fn(),
    syncBackupFolder: vi.fn(),
  },
}));

const mockProtectAction = vi.fn((callback: (pwd: string | null) => Promise<unknown>) =>
  callback('test-password'),
);
const mockLockSession = vi.fn().mockResolvedValue(undefined);
const mockRefreshSessionStatus = vi.fn().mockResolvedValue(undefined);

vi.mock('../../../context/SessionContext', () => ({
  useSession: vi.fn(() => ({
    protectAction: mockProtectAction,
    lockSession: mockLockSession,
    refreshSessionStatus: mockRefreshSessionStatus,
    accessMode: 'full',
    profileName: 'Alice',
    folderName: 'alice-folder',
    notifyLogout: vi.fn(),
    clearLocks: vi.fn(),
  })),
  useOptionalSession: vi.fn(() => ({
    protectAction: mockProtectAction,
    lockSession: mockLockSession,
    refreshSessionStatus: mockRefreshSessionStatus,
    accessMode: 'full',
    profileName: 'Alice',
    folderName: 'alice-folder',
    notifyLogout: vi.fn(),
    clearLocks: vi.fn(),
  })),
}));

vi.mock('../../standards/StandardsManager', () => ({
  StandardsManager: () => <div data-testid="standards-manager-mock">Standards Manager Mock</div>,
}));

vi.mock('../../../utils/log', () => ({
  logger: {
    info: vi.fn(),
    error: vi.fn(),
  },
}));

describe('SettingsView Component', () => {
  const createMockConfig = (): AppConfigDto => ({
    uiPreferences: {
      uiMode: 'expert',
      lastUsedDirectory: null,
      balanceViewMode: 'spendable',
      marketShowUnknown: true,
      maxStoredCards: 2000,
      marketSendCardOnPayment: false,
      marketSyncEnabled: true,
      shareMinLevel: 1,
      marketPollWifiOnly: false,
      wotShareViaSync: true,
      postAcceptFromContacts: true,
      mediaAutoLoadMaxHops: 2,
    },
    securityPolicy: {
      sessionTimeoutSeconds: 600,
      privacyDefault: 'ask',
      devModeUnlocked: false,
      autoBackupEnabled: true,
      syncBackupEnabled: true,
      backupSyncFolder: null,
      backupProtectionMode: null,
      marketSelectedSyncs: [],
      publicSyncs: [],
    },
    lifecycle: {
      pendingRestoreL2Reconciliation: false,
      backupDirty: false,
      lastBackupAt: null,
      lastSyncBackupAt: null,
    },
  });

  const mockOnBack = vi.fn();
  let currentConfig: AppConfigDto;

  const renderSettingsView = (initialMode: UiMode = 'expert') =>
    render(
      <UiModeProvider initialMode={initialMode}>
        <SettingsView onBack={mockOnBack} />
      </UiModeProvider>
    );

  beforeEach(() => {
    vi.clearAllMocks();
    mockChangeLanguage.mockClear();
    mockNavigate.mockClear();
    mockAppState = { view: 'settings' };
    localStorage.clear();
    currentConfig = createMockConfig();

    (settingsService.getConfig as Mock).mockImplementation(async () => ({
      uiPreferences: { ...currentConfig.uiPreferences },
      securityPolicy: { ...currentConfig.securityPolicy },
      lifecycle: { ...currentConfig.lifecycle },
    }));
    (settingsService.patchUiPreferences as Mock).mockImplementation(
      async (patch: Partial<AppConfigDto['uiPreferences']>) => {
        currentConfig = {
          ...currentConfig,
          uiPreferences: { ...currentConfig.uiPreferences, ...patch },
        };
        return currentConfig.uiPreferences;
      },
    );
    (settingsService.patchSecurityPolicy as Mock).mockImplementation(
      async (patch: Partial<AppConfigDto['securityPolicy']>) => {
        currentConfig = {
          ...currentConfig,
          securityPolicy: { ...currentConfig.securityPolicy, ...patch },
        };
        return currentConfig.securityPolicy;
      },
    );
    (authService.getLocalInstanceId as Mock).mockResolvedValue('test-device-id-1234');
    (authService.listProfiles as Mock).mockResolvedValue([
      { folderName: 'alice-folder', profileName: 'Alice', isEncrypted: true },
    ]);
    (authService.deleteProfile as Mock).mockResolvedValue(undefined);
    (authService.getProfilePinStatus as Mock).mockResolvedValue({ enabled: false, scope: 'dailyPay' });
    (profileService.getUserId as Mock).mockResolvedValue('did:key:z6MkuTestUserId');
  });

  it('renders loading state initially', async () => {
    let resolveConfig!: (cfg: AppConfigDto) => void;
    (settingsService.getConfig as Mock).mockImplementationOnce(
      () => new Promise<AppConfigDto>((resolve) => {
        resolveConfig = resolve;
      }),
    );

    renderSettingsView();
    expect(screen.getByText(/Configuring Environment\.\.\./i)).toBeInTheDocument();

    resolveConfig(createMockConfig());
    await waitFor(() => {
      expect(screen.queryByText(/Configuring Environment\.\.\./i)).not.toBeInTheDocument();
    });
  });

  it('renders 4 tabs and starts on Profile tab', async () => {
    renderSettingsView();

    await waitFor(() => {
      expect(screen.queryByText(/Configuring Environment\.\.\./i)).not.toBeInTheDocument();
    });

    expect(screen.getByText('Profile')).toBeInTheDocument();
    expect(screen.getByText('Security & Backup')).toBeInTheDocument();
    expect(screen.getByText('Sync & Visibility')).toBeInTheDocument();
    expect(screen.getByText('Advanced')).toBeInTheDocument();
    
    // Check that unified profile/business card and Privacy are rendered on Profile tab
    expect(screen.getByRole('button', { name: /Edit business card|Visitenkarte bearbeiten/i })).toBeInTheDocument();
    expect(document.getElementById('settings-privacy-section')).toBeInTheDocument();
  });

  it('clicking each of the 4 tabs displays its respective components in symmetric layout', async () => {
    const user = userEvent.setup();
    renderSettingsView();

    await screen.findByText('Profile');
    expect(screen.getByRole('button', { name: /Edit business card|Visitenkarte bearbeiten/i })).toBeInTheDocument();
    expect(document.getElementById('settings-privacy-section')).toBeInTheDocument();

    // 1. Security & Backup tab (Backup + Identity Recovery + App Access + Danger Zone; no Privacy or Storage duplicate)
    const securityTab = screen.getByText('Security & Backup');
    await user.click(securityTab);
    expect(screen.queryByRole('button', { name: /Edit business card|Visitenkarte bearbeiten/i })).not.toBeInTheDocument();
    expect(document.getElementById('settings-backup-section')).toBeInTheDocument();
    expect(document.getElementById('settings-security-section')).toBeInTheDocument();
    expect(document.getElementById('settings-access-section')).toBeInTheDocument();
    expect(document.getElementById('settings-danger-section')).toBeInTheDocument();
    expect(document.getElementById('settings-privacy-section')).not.toBeInTheDocument();
    expect(document.getElementById('settings-storage-section')).not.toBeInTheDocument();

    // 2. Sync & Visibility tab (includes ReachPresetSelector symmetrically with Simple mode)
    const syncTab = screen.getByText('Sync & Visibility');
    await user.click(syncTab);
    expect(document.getElementById('settings-sync-section')).toBeInTheDocument();
    expect(document.getElementById('settings-reach-section')).toBeInTheDocument();
    expect(screen.getByText('Add Sync Service')).toBeInTheDocument();
    expect(screen.getByText(/Host Own Service/i)).toBeInTheDocument();

    // 3. Advanced tab (Network Protection, Standards, Storage & Cache; no host duplicate)
    const advancedTab = screen.getByText('Advanced');
    await user.click(advancedTab);
    expect(document.getElementById('settings-network-section')).toBeInTheDocument();
    expect(document.getElementById('settings-standards-section')).toBeInTheDocument();
    expect(document.getElementById('settings-storage-section')).toBeInTheDocument();
    expect(document.getElementById('settings-host-section')).not.toBeInTheDocument();
    expect(screen.getByText('Network & Online Voucher Protection')).toBeInTheDocument();
  });

  it('switches to Security & Backup tab and displays backup and access options while Privacy lives on Profile tab', async () => {
    const user = userEvent.setup();
    renderSettingsView();

    await screen.findByText('Profile');
    expect(screen.getByText('Interactive')).toBeInTheDocument();
    expect(screen.getByText('Stealth')).toBeInTheDocument();
    expect(screen.getByText('Public')).toBeInTheDocument();

    const securityTab = screen.getByText('Security & Backup');
    await user.click(securityTab);

    expect(document.getElementById('settings-backup-section')).toBeInTheDocument();
    expect(document.getElementById('settings-access-section')).toBeInTheDocument();
  });

  it('allows copying device ID to clipboard in Advanced tab', async () => {
    const user = userEvent.setup();
    renderSettingsView();

    await screen.findByText('Profile');
    const advancedTab = screen.getByText('Advanced');
    await user.click(advancedTab);

    const copyButton = screen.getByRole('button', { name: /^Copy$/i });
    await user.click(copyButton);

    expect(tauriWriteText).toHaveBeenCalledWith('test-device-id-1234');
  });

  it('saves privacy immediately on Profile tab and saves session timeout (including 0 with lockSession) on Security tab', async () => {
    const user = userEvent.setup();
    renderSettingsView();

    await screen.findByText('Profile');
    expect(screen.queryByRole('button', { name: /Save System Changes/i })).not.toBeInTheDocument();

    const stealthRadio = screen.getByLabelText(/Stealth/i);
    await user.click(stealthRadio);

    await waitFor(() => {
      expect(settingsService.patchSecurityPolicy).toHaveBeenCalledWith(
        { privacyDefault: 'stealth' },
        'test-password'
      );
      expect(mockProtectAction).toHaveBeenCalledWith(expect.any(Function), {
        requireFullAccess: true,
      });
    });

    (settingsService.patchSecurityPolicy as Mock).mockClear();

    const securityTab = screen.getByText('Security & Backup');
    await user.click(securityTab);

    // Typing session timeout does NOT save automatically
    const inputs = screen.getAllByRole('spinbutton');
    expect(inputs.length).toBeGreaterThanOrEqual(1);
    fireEvent.change(inputs[0], { target: { value: '15' } });
    expect(settingsService.patchSecurityPolicy).not.toHaveBeenCalled();

    // Clicking explicit save commits sessionTimeoutSeconds with Full access
    const saveTimeoutBtn = screen.getByTestId('save-timeout-button');
    expect(saveTimeoutBtn).not.toBeDisabled();
    await user.click(saveTimeoutBtn);

    await waitFor(() => {
      expect(settingsService.patchSecurityPolicy).toHaveBeenCalledWith(
        { sessionTimeoutSeconds: 900 },
        'test-password'
      );
      expect(mockProtectAction).toHaveBeenLastCalledWith(expect.any(Function), {
        requireFullAccess: true,
      });
    });

    // Saving 0 minutes persists 0 and immediately locks cached session
    fireEvent.change(inputs[0], { target: { value: '0' } });
    await user.click(saveTimeoutBtn);

    await waitFor(() => {
      expect(settingsService.patchSecurityPolicy).toHaveBeenCalledWith(
        { sessionTimeoutSeconds: 0 },
        'test-password'
      );
      expect(mockLockSession).toHaveBeenCalledWith();
    });
  });

  it('displays error message on failed auto-save', async () => {
    const user = userEvent.setup();
    (settingsService.patchSecurityPolicy as Mock).mockRejectedValue(new Error('Save failed'));
    renderSettingsView();

    await screen.findByText('Profile');

    const stealthRadio = screen.getByLabelText(/Stealth/i);
    await user.click(stealthRadio);

    expect(await screen.findByText(/Failed to save settings: Save failed/i)).toBeInTheDocument();
  });

  it('calls onBack prop when back button clicked', async () => {
    const user = userEvent.setup();
    renderSettingsView();

    await screen.findByText('Profile');
    
    // Find back button in PageLayout
    const backButton = screen.getByRole('button', { name: /Back/i });
    await user.click(backButton);

    expect(mockOnBack).toHaveBeenCalled();
  });

  it('renders unclipped select language selector on Profile tab and allows changing language', async () => {
    const user = userEvent.setup();
    const setItemSpy = vi.spyOn(Storage.prototype, 'setItem');
    try {
      renderSettingsView();

      await screen.findByText('Profile');

      expect(screen.getByText('Language')).toBeInTheDocument();
      const langSelect = screen.getByTestId('language-select') as HTMLSelectElement;
      expect(langSelect.value).toBe('en');

      await user.selectOptions(langSelect, 'de');

      expect(mockChangeLanguage).toHaveBeenCalledWith('de');
      expect(setItemSpy).toHaveBeenCalledWith('app_language', 'de');
    } finally {
      setItemSpy.mockRestore();
    }
  });

  it('opens confirmation modal and purges profile in Gefahrenzone', async () => {
    const user = userEvent.setup();
    renderSettingsView();

    await screen.findByText('Profile');
    const securityTab = screen.getByText('Security & Backup');
    await user.click(securityTab);

    expect(screen.getByText('Danger Zone')).toBeInTheDocument();
    const deleteButton = screen.getByRole('button', { name: /Delete Profile on this Device/i });
    await user.click(deleteButton);

    // Confirmation modal is open; confirm stays disabled until explicit password is entered
    expect(screen.getByText('Delete Profile Permanently?')).toBeInTheDocument();
    expect(screen.getByText(/All local data, vouchers, and settings for this profile will be permanently deleted/i)).toBeInTheDocument();

    const confirmBtn = screen.getByRole('button', { name: /^Delete$/i });
    expect(confirmBtn).toBeDisabled();
    await user.type(screen.getByPlaceholderText(/Enter password/i), 'test-password');
    expect(confirmBtn).not.toBeDisabled();
    await user.click(confirmBtn);

    await waitFor(() => {
      expect(authService.deleteProfile).toHaveBeenCalledWith({
        folderName: 'alice-folder',
        password: 'test-password',
      });
    });
  });

  it('deep-links to Security & Backup when initialSection is backup', async () => {
    mockAppState = { view: 'settings', initialSection: 'backup' };
    renderSettingsView();

    await waitFor(() => {
      expect(screen.queryByText(/Configuring Environment\.\.\./i)).not.toBeInTheDocument();
    });

    // Should be on Security & Backup tab
    expect(document.getElementById('settings-backup-section')).toBeInTheDocument();
  });

  it('deep-links to Sync Service when initialSection is sync', async () => {
    mockAppState = { view: 'settings', initialSection: 'sync' };
    renderSettingsView();

    await waitFor(() => {
      expect(screen.queryByText(/Configuring Environment\.\.\./i)).not.toBeInTheDocument();
    });

    // Should be on Sync Service tab
    expect(document.getElementById('settings-sync-section')).toBeInTheDocument();
  });

  it('deep-links to Advanced when initialSection is network', async () => {
    mockAppState = { view: 'settings', initialSection: 'network' };
    renderSettingsView();

    await waitFor(() => {
      expect(screen.queryByText(/Configuring Environment\.\.\./i)).not.toBeInTheDocument();
    });

    // Should be on Advanced tab
    expect(document.getElementById('settings-network-section')).toBeInTheDocument();
  });

  it('renders unified 6-block symmetric layout in simple mode with diagnostics link and App Access before Sync', async () => {
    const user = userEvent.setup();
    renderSettingsView('simple');

    await waitFor(() => {
      expect(screen.queryByText(/Configuring Environment\.\.\./i)).not.toBeInTheDocument();
    });

    const simpleLayout = screen.getByTestId('simple-blocks-layout');
    expect(simpleLayout).toBeInTheDocument();
    expect(screen.queryByTestId('expert-tabs-layout')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Save System Changes/i })).not.toBeInTheDocument();

    const profileEl = document.getElementById('settings-profile-section')!;
    const securityEl = document.getElementById('settings-security-section')!;
    const accessEl = document.getElementById('settings-access-section')!;
    const syncEl = document.getElementById('settings-sync-section')!;
    const reachEl = document.getElementById('settings-reach-section')!;
    const viewEl = document.getElementById('settings-view-section')!;
    const dangerEl = document.getElementById('settings-danger-section')!;

    expect(profileEl).toBeInTheDocument();
    expect(securityEl).toBeInTheDocument();
    expect(accessEl).toBeInTheDocument();
    expect(syncEl).toBeInTheDocument();
    expect(reachEl).toBeInTheDocument();
    expect(viewEl).toBeInTheDocument();
    expect(dangerEl).toBeInTheDocument();

    // App Access precedes Sync & Visibility, which contains Reach
    expect(Boolean(securityEl.compareDocumentPosition(accessEl) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
    expect(Boolean(accessEl.compareDocumentPosition(syncEl) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
    expect(Boolean(syncEl.contains(reachEl))).toBe(true);
    expect(screen.getByTestId('auto-sync-master-toggle')).toBeInTheDocument();

    await user.click(screen.getByTestId('simple-diagnostics-link'));
    expect(mockNavigate).toHaveBeenCalledWith({ view: 'bug_report' });
  });

  it('toggles all 4 sync channels via auto-sync-master-toggle in simple mode', async () => {
    const user = userEvent.setup();
    renderSettingsView('simple');

    const masterToggle = await screen.findByTestId('auto-sync-master-toggle');
    expect(masterToggle).toBeChecked();

    await user.click(masterToggle);

    await waitFor(() => {
      expect(settingsService.patchSecurityPolicy).toHaveBeenCalledWith(
        { syncBackupEnabled: false },
        'test-password'
      );
      expect(settingsService.patchUiPreferences).toHaveBeenCalledWith(
        {
          postAcceptFromContacts: false,
          marketSyncEnabled: false,
          wotShareViaSync: false,
        },
        'test-password'
      );
      expect(mockProtectAction).toHaveBeenCalledWith(expect.any(Function), {
        requireFullAccess: true,
      });
    });

    await user.click(screen.getByTestId('auto-sync-master-toggle'));

    await waitFor(() => {
      expect(settingsService.patchSecurityPolicy).toHaveBeenCalledWith(
        { syncBackupEnabled: true },
        'test-password'
      );
      expect(settingsService.patchUiPreferences).toHaveBeenCalledWith(
        {
          postAcceptFromContacts: true,
          marketSyncEnabled: true,
          wotShareViaSync: true,
        },
        'test-password'
      );
    });
  });

  it('H3: requires master password for deleteProfile, skips protectAction, and keeps modal open on wrong password', async () => {
    const user = userEvent.setup();
    (authService.deleteProfile as Mock).mockRejectedValueOnce(new Error('Incorrect password'));
    mockAppState = { view: 'settings', initialSection: 'security' };
    renderSettingsView('simple');

    const deleteButton = await screen.findByRole('button', { name: /Delete Profile on this Device/i });
    await user.click(deleteButton);

    expect(screen.getByText('Delete Profile Permanently?')).toBeInTheDocument();
    const confirmBtn = screen.getByRole('button', { name: /^Delete$/i });
    expect(confirmBtn).toBeDisabled();

    const pwInput = screen.getByPlaceholderText(/Enter password/i);
    await user.type(pwInput, 'wrong-secret');
    expect(confirmBtn).not.toBeDisabled();
    await user.click(confirmBtn);

    await waitFor(() => {
      expect(authService.deleteProfile).toHaveBeenCalledWith({
        folderName: 'alice-folder',
        password: 'wrong-secret',
      });
    });
    expect(mockProtectAction).not.toHaveBeenCalled();
    expect(screen.getByText('Delete Profile Permanently?')).toBeInTheDocument();
    expect(screen.getByText(/Incorrect password/i)).toBeInTheDocument();
  });

  it('IdentityRecoveryCard revoke modal displays revocation warning rather than household setup tip', async () => {
    const user = userEvent.setup();
    const statusWithGuardian: RecoveryProtectionStatusDto = {
      hasVoucher: false,
      confirmedGuardiansCount: 1,
      requiredThreshold: 2,
      guardians: [
        {
          userId: 'did:key:zGuardian1',
          displayName: 'Bob Guardian',
          shareIndex: 1,
          status: { status: 'confirmed', ackedAt: 1700000000 },
          assignedAt: 1700000000,
          lastContactedAt: null,
          isStale90d: false,
          updatedAt: 1700000000,
        },
      ],
      emergencySheetConfirmedAt: null,
      hasIdentityRecovery: true,
      syncBackupCount: 0,
      hasSyncBackup: false,
      hasLocalBackup: false,
      hasVoucherBackup: false,
      guardianWards: [],
      questionIds: [0, 1, 2],
    };
    const spy = vi
      .spyOn(recoveryService, 'getRecoveryProtectionStatus')
      .mockResolvedValue(statusWithGuardian);

    try {
      renderSettingsView('simple');

      expect(await screen.findByTestId('identity-recovery-compact-summary')).toBeInTheDocument();
      const manageBtn = screen.getByTestId('identity-recovery-manage-toggle');
      await user.click(manageBtn);

      const revokeBtn = await screen.findByTitle(/Revoke contacts|Kontakte zurückziehen/i);
      await user.click(revokeBtn);

      expect(
        await screen.findByText(/lose their recovery approval permission|verlieren ihre Freigabe-Berechtigung/i)
      ).toBeInTheDocument();
      expect(
        screen.queryByText(/different households|verschiedenen Haushalten/i)
      ).not.toBeInTheDocument();
    } finally {
      spy.mockRestore();
    }
  });

  it('routes initialSection "reach" directly to the Connection/Sync tab in Expert mode', async () => {
    mockAppState = { view: 'settings', initialSection: 'reach' };
    renderSettingsView('expert');

    await waitFor(() => {
      expect(document.getElementById('settings-reach-section')).toBeInTheDocument();
    });
    const connectionTab = screen.getByRole('tab', { name: /Abgleich & Sichtbarkeit|Sync & Visibility/i });
    expect(connectionTab).toHaveAttribute('aria-selected', 'true');
  });

  it('propagates QuickPIN enabled state to SessionTimeoutControl and keeps guardianWards visible when collapsed', async () => {
    (authService.getProfilePinStatus as Mock).mockResolvedValueOnce({
      enabled: true,
      scope: 'dailyPay',
    });
    const statusWithWards: RecoveryProtectionStatusDto = {
      hasVoucher: false,
      confirmedGuardiansCount: 1,
      requiredThreshold: 2,
      guardians: [
        {
          userId: 'did:key:zGuardian1',
          displayName: 'Bob Guardian',
          shareIndex: 1,
          status: { status: 'confirmed', ackedAt: 1700000000 },
          assignedAt: 1700000000,
          lastContactedAt: null,
          isStale90d: false,
          updatedAt: 1700000000,
        },
      ],
      emergencySheetConfirmedAt: null,
      hasIdentityRecovery: true,
      syncBackupCount: 0,
      hasSyncBackup: false,
      hasLocalBackup: false,
      hasVoucherBackup: false,
      guardianWards: [
        {
          ownerDid: 'did:key:zWardAlice',
          ownerDisplayName: 'Carol Ward',
          thresholdM: 2,
          totalN: 3,
          rotationEpoch: 1,
          updatedAt: 1700000000,
        },
      ],
      questionIds: [0, 1, 2],
    };
    const spy = vi
      .spyOn(recoveryService, 'getRecoveryProtectionStatus')
      .mockResolvedValue(statusWithWards);

    try {
      renderSettingsView('simple');

      expect(await screen.findByTestId('identity-recovery-compact-summary')).toBeInTheDocument();
      expect(screen.getByText('Carol Ward')).toBeInTheDocument();
      expect(screen.getByTestId('settings-open-guardian-release-btn')).toBeInTheDocument();
      expect(await screen.findByTestId('timeout-chip-0')).toBeInTheDocument();
    } finally {
      spy.mockRestore();
    }
  });

  it('renders independent marketplace and WoT reach selectors in Settings and clears mismatch hint live when WoT rises to Medium', async () => {
    let dto = {
      ownListMaxHops: 1,
      cardMaxHops: 3,
      shareMinLevel: 1,
      mediaAutoLoadMaxHops: 2,
      wotShareViaSync: true,
    };
    const getReachSpy = vi
      .spyOn(settingsService, 'getReachPreset')
      .mockImplementation(async () => ({ ...dto }));
    const { wotService } = await import('../../../services/wotService');
    const setWotSpy = vi
      .spyOn(wotService, 'setMaxHops')
      .mockImplementation(async (hops: number) => {
        dto = { ...dto, ownListMaxHops: hops };
        return {
          ratedContactsCount: 0,
          verifiedHumansCount: 0,
          closeConfidantsCount: 0,
          importedPeerListsCount: 0,
          ownListVersion: 2,
          ownListMaxHops: hops,
        };
      });

    try {
      renderSettingsView('simple');

      const mktSelector = await screen.findByTestId('reach-selector-marketplace');
      const wotSelector = await screen.findByTestId('reach-selector-wot');

      expect(within(mktSelector).getByTestId('reach-marketplace-wot-hint')).toBeInTheDocument();
      expect(within(wotSelector).getByTestId('reach-wot-marketplace-hint')).toBeInTheDocument();

      fireEvent.click(within(wotSelector).getByTestId('preset-option-medium'));

      await waitFor(() => {
        expect(setWotSpy).toHaveBeenCalledWith(2, 'test-password');
        expect(within(mktSelector).queryByTestId('reach-marketplace-wot-hint')).not.toBeInTheDocument();
        expect(within(wotSelector).queryByTestId('reach-wot-marketplace-hint')).not.toBeInTheDocument();
      });
    } finally {
      getReachSpy.mockRestore();
      setWotSpy.mockRestore();
    }
  });

  it('live-refreshes marketplace mismatch hint in Settings when wotShareViaSync is toggled off via Auto-Sync', async () => {
    let wotSyncEnabled = true;
    const getReachSpy = vi
      .spyOn(settingsService, 'getReachPreset')
      .mockImplementation(async () => ({
        ownListMaxHops: 2,
        cardMaxHops: 3,
        shareMinLevel: 1,
        mediaAutoLoadMaxHops: 2,
        wotShareViaSync: wotSyncEnabled,
      }));
    const patchUiSpy = vi
      .spyOn(settingsService, 'patchUiPreferences')
      .mockImplementation(async (patch) => {
        if (typeof patch.wotShareViaSync === 'boolean') {
          wotSyncEnabled = patch.wotShareViaSync;
        }
        return {
          ...currentConfig.uiPreferences,
          ...patch,
        };
      });

    try {
      const user = userEvent.setup();
      renderSettingsView('simple');

      const mktSelector = await screen.findByTestId('reach-selector-marketplace');
      expect(await within(mktSelector).findByTestId('reach-far-privacy-hint')).toBeInTheDocument();
      expect(within(mktSelector).queryByTestId('reach-marketplace-wot-hint')).not.toBeInTheDocument();

      await user.click(screen.getByTestId('auto-sync-master-toggle'));

      const hint = await within(mktSelector).findByTestId('reach-marketplace-wot-hint');
      expect(hint).toHaveTextContent(/Sync-Einstellungen deaktiviert|turned off in your sync settings/i);
    } finally {
      getReachSpy.mockRestore();
      patchUiSpy.mockRestore();
    }
  });

  it('displays inline error banner in ReachSyncExpertControls when patchUiPreferences rejects', async () => {
    const patchUiSpy = vi
      .spyOn(settingsService, 'patchUiPreferences')
      .mockRejectedValueOnce(new Error('Sync preference write failed'));

    try {
      const user = userEvent.setup();
      renderSettingsView('expert');

      await user.click(await screen.findByText('Sync & Visibility'));
      const shareMinSelect = await screen.findByTestId('reach-share-min-level-select');
      fireEvent.change(shareMinSelect, { target: { value: '2' } });

      const errBanner = await screen.findByTestId('reach-sync-expert-error');
      expect(errBanner).toHaveTextContent(/Sync preference write failed/i);
    } finally {
      patchUiSpy.mockRestore();
    }
  });
});
