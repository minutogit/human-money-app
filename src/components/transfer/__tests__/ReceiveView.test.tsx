import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import { ReceiveView } from '../ReceiveView';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { VoucherStandardInfo, AppConfigDto } from '../../../types';
import { UiModeProvider } from '../../../context/UiModeContext';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, params?: Record<string, string>) => {
      const translations: Record<string, string> = {
        'transfer.importFile.title': 'Import File',
        'transfer.importFile.description': 'Securely process incoming files.',
        'transfer.importFile.dropZone': 'Drop Transfer File',
        'transfer.importFile.dropZoneHint': 'Support for .transfer, .ask, and .sig files received from trusted parties.',
        'transfer.importFile.selectFile': 'Select File',
        'transfer.importFile.fileDetected': 'File Detected',
        'transfer.importFile.readyToImport': 'Ready to import',
        'transfer.importFile.discard': 'Discard File',
        'transfer.importFile.loading': 'Loading...',
        'transfer.importFile.importButton': 'Import File',
        'transfer.importFile.localProcessing': 'ALL PROCESSING IS PERFORMED LOCALLY ON THIS DEVICE',
        'transfer.importFile.formatTransfer': 'Transfer',
        'transfer.importFile.formatSignatureRequest': 'Signature Request',
        'transfer.importFile.formatSignatureResponse': 'Signature Response',
        'transfer.importFile.formatTransferDesc': 'Accept assets sent to you directly.',
        'transfer.importFile.formatSigReqDesc': 'Sign an asset for a peer.',
        'transfer.importFile.formatSigRespDesc': 'Attach a peer signature.',
        'transfer.importFile.importModalTitleTransfer': 'Import Transfer',
        'transfer.importFile.importModalTitleAsk': 'Import Signature Request',
        'transfer.importFile.importModalTitleSig': 'Import Signature Response',
        'transfer.importFile.typeLabel': `Type: ${params?.fileType || ''}`,
        'transfer.importFile.passwordLabel': 'Payload Password (Optional)',
        'transfer.importFile.passwordPlaceholder': 'Enter access password if required',
        'transfer.importFile.passwordHint': 'Required only if the sender encrypted this specific payload with a password.',
        'transfer.importFile.confirmImport': 'Import',
        'transfer.importFile.syncFromBackup': 'Sync from Backup',
        'transfer.importFile.criticalConflict': 'CRITICAL: Chronological Conflict',
        'transfer.importFile.acceptResponsibility': 'I accept responsibility for potential double-spend conflicts.',
        'transfer.importFile.mandatoryAffirmation': 'Mandatory Affirmation',
        'transfer.importFile.typeToConfirm': 'TYPE "IMPORT" TO CONFIRM',
        'transfer.importFile.importAnyway': 'Import Anyway',
        'transfer.importFile.noPayload': 'No payload selected.',
        'transfer.importFile.unknownFormat': 'Unknown payload format.',
        'transfer.importFile.invalidFileType': 'Invalid file type dropped.',
        'transfer.checkout.fallbackCardTitle': 'L2 PoS Protection Unavailable',
        'transfer.checkout.fallbackNoServersDesc': 'No L2 servers configured.',
        'transfer.checkout.fallbackQuorumDesc': 'Quorum unavailable.',
        'transfer.checkout.fallbackAcceptTrust': 'Accept on Trust Basis (L1 Verified)',
        'transfer.checkout.fallbackCancel': 'Cancel / Reject',
        'transfer.checkout.fallbackNotice': 'Offline transfers protected by SST V5.',
        'transfer.receiveTitle': 'Receive',
        'transfer.myCodeTitle': 'My Code',
        'transfer.myCodeDesc': 'Show QR code',
        'transfer.requestPayment.title': 'Request Payment',
        'transfer.requestPayment.copyButton': 'Copy Request',
        'transfer.requestPayment.copiedButton': 'Copied',
        'transfer.requestPayment.standardLabel': 'Voucher Type',
        'transfer.requestPayment.amountLabel': 'Amount',
        'transfer.requestPayment.amountPlaceholder': '0.00',
        'transfer.requestPayment.noteLabel': 'Note',
        'transfer.requestPayment.notePlaceholder': 'Optional note',
        'transfer.directHandoverToggle': 'Save or hand over file directly',
      };
      return translations[key] || key;
    },
    i18n: { language: 'en' },
  }),
}));

// Mock the Tauri API
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-fs', () => ({
  readFile: vi.fn(),
}));

vi.mock('../../../utils/log', () => ({
  logger: {
    debug: vi.fn(),
    info: vi.fn(),
    warn: vi.fn(),
    error: vi.fn(),
  },
}));

vi.mock('../../../utils/settingsUtils', () => ({
  updateLastUsedDirectory: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('../../../context/SessionContext', () => ({
  useSession: () => ({
    protectAction: vi.fn((callback) => callback('test-password')),
  }),
  useOptionalSession: () => null,
}));

describe('ReceiveView Component (FreeTaler Standard)', () => {
  const mockStandards: VoucherStandardInfo[] = [
    {
      id: 'freetaler_v1',
      displayName: 'FreeTaler',
      content: `name = "FreeTaler"
issuer_name = "Human Money Project"
unit = "Taler"
abbreviation = "Taler"
default_validity_duration = "P1Y"
amount_decimal_places = 4`,
    },
  ];

  const mockConfig: AppConfigDto = {
    uiPreferences: {
      uiMode: 'simple',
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
      sessionTimeoutSeconds: 300,
      privacyDefault: 'public',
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
  };

  const mockOnBack = vi.fn();
  const mockOnReceiveSuccess = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve(mockStandards);
      }
      if (cmd === 'get_app_config') {
        return Promise.resolve(mockConfig);
      }
      if (cmd === 'get_user_id') {
        return Promise.resolve('did:key:z789');
      }
      if (cmd === 'encode_text_qr_svg') {
        return Promise.resolve('<svg data-testid="mock-qr-svg"></svg>');
      }
      if (cmd === 'get_user_profile') {
        return Promise.resolve(null);
      }
      return Promise.resolve(undefined);
    });
  });

  it('renders drop zone and select button when switching to the import tab', async () => {
    render(
      <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
    );

    fireEvent.click(await screen.findByTestId('receive-tab-import'));
    expect(await screen.findByText(/Drop Transfer File/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Select File/i })).toBeInTheDocument();
  });

  it('opens file dialog when select button is clicked and leaves receive_bundle uncalled on cancel', async () => {
    (open as Mock).mockResolvedValueOnce(null);

    render(
      <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
    );

    fireEvent.click(await screen.findByTestId('receive-tab-import'));
    const selectBtn = await screen.findByRole('button', { name: /Select File/i });
    fireEvent.click(selectBtn);

    await waitFor(() => {
      expect(open).toHaveBeenCalledWith(
        expect.objectContaining({
          multiple: false,
          filters: expect.arrayContaining([
            expect.objectContaining({ extensions: expect.arrayContaining(['transfer', 'ask', 'sig']) }),
          ]),
        }),
      );
    });
    expect(invoke).not.toHaveBeenCalledWith('receive_bundle', expect.anything());
  });

  it('calls receive_bundle with correct camelCase arguments when importing a transfer', async () => {
    // 1. Mock file selection
    (open as Mock).mockResolvedValue('/path/to/test.transfer');
    
    // 2. Mock file reading (empty array for simplicity)
    const { readFile } = await import('@tauri-apps/plugin-fs');
    (readFile as Mock).mockResolvedValue(new Uint8Array([1, 2, 3]));

    render(
      <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
    );

    fireEvent.click(await screen.findByTestId('receive-tab-import'));
    // 3. Click Select File
    const selectButton = screen.getByRole('button', { name: /Select File/i });
    selectButton.click();

    // 4. Verify invoke call happens automatically with onlineVerify default
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('receive_bundle', expect.objectContaining({
        forceAcceptToleranceBundle: false,
        bundleData: [1, 2, 3],
        commitMode: 'onlineVerify',
      }));
    });
  });

  it('opens password modal when decryption fails and leaves Import button enabled', async () => {
    // 1. Mock file selection
    (open as Mock).mockResolvedValue('/path/to/test.transfer');
    
    // 2. Mock file reading
    const { readFile } = await import('@tauri-apps/plugin-fs');
    (readFile as Mock).mockResolvedValue(new Uint8Array([1, 2, 3]));

    // 3. Mock receive_bundle to reject with MacError
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve(mockStandards);
      }
      if (cmd === 'get_app_config') {
        return Promise.resolve(mockConfig);
      }
      if (cmd === 'receive_bundle') {
        return Promise.reject(new Error('MacError'));
      }
      return Promise.resolve(undefined);
    });

    render(
      <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
    );

    fireEvent.click(await screen.findByTestId('receive-tab-import'));
    // 4. Click Select File
    const selectButton = screen.getByRole('button', { name: /Select File/i });
    fireEvent.click(selectButton);

    // 5. Assert the password modal opens
    // Title is 'Import Transfer' in translation mock: 'transfer.importFile.importModalTitleTransfer' -> 'Import Transfer'
    const modalTitle = await screen.findByText('Import Transfer');
    expect(modalTitle).toBeInTheDocument();

    // 6. Assert "Import" button (confirmText) is enabled and does not say "Processing..."
    const importButton = screen.getByRole('button', { name: 'Import' });
    expect(importButton).toBeInTheDocument();
    expect(importButton).not.toBeDisabled();
    expect(importButton.textContent).not.toContain('common.processing');
  });

  it('keeps Import button enabled when decryption fails on retry (second wrong password)', async () => {
    // 1. Mock file selection
    (open as Mock).mockResolvedValue('/path/to/test.transfer');
    
    // 2. Mock file reading
    const { readFile } = await import('@tauri-apps/plugin-fs');
    (readFile as Mock).mockResolvedValue(new Uint8Array([1, 2, 3]));

    // 3. Mock receive_bundle to reject with MacError
    let rejectCount = 0;
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve(mockStandards);
      }
      if (cmd === 'get_app_config') {
        return Promise.resolve(mockConfig);
      }
      if (cmd === 'receive_bundle') {
        rejectCount++;
        return Promise.reject(new Error('MacError'));
      }
      return Promise.resolve(undefined);
    });

    render(
      <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
    );

    fireEvent.click(await screen.findByTestId('receive-tab-import'));
    // 4. Click Select File
    const selectButton = screen.getByRole('button', { name: /Select File/i });
    fireEvent.click(selectButton);

    // 5. Wait for password modal to open
    await screen.findByText('Import Transfer');

    // 6. Type a password and click confirm
    const passwordInput = screen.getByPlaceholderText('Enter access password if required');
    fireEvent.change(passwordInput, { target: { value: 'wrong-password' } });

    const importButton = screen.getByRole('button', { name: 'Import' });
    fireEvent.click(importButton);

    // 7. Assert that the call to receive_bundle was attempted twice (once initial, once after clicking import)
    await waitFor(() => {
      expect(rejectCount).toBe(2);
    });

    // 8. Assert modal is still open, Import button is still enabled, and does not show "Processing..."
    const reOpenedModalTitle = screen.getByText('Import Transfer');
    expect(reOpenedModalTitle).toBeInTheDocument();

    const reImportButton = screen.getByRole('button', { name: 'Import' });
    expect(reImportButton).not.toBeDisabled();
    expect(reImportButton.textContent).not.toContain('common.processing');
  });

  it('delegates detached signature attachment directly to backend without guessing standards in frontend', async () => {
    (open as Mock).mockResolvedValue('/path/to/signature.sig');
    const { readFile } = await import('@tauri-apps/plugin-fs');

    const encryptedContainer = {
      ciphertext: 'opaque-encrypted-ciphertext',
      recipients: [{ header: 'eph' }],
      c: 'DetachedSignature',
    };
    const containerBytes = new TextEncoder().encode(JSON.stringify(encryptedContainer));
    (readFile as Mock).mockResolvedValue(containerBytes);

    let attachCallCount = 0;
    let receivedArgs: Record<string, unknown> | undefined;
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve(mockStandards);
      }
      if (cmd === 'get_app_config') {
        return Promise.resolve(mockConfig);
      }
      if (cmd === 'get_user_id') {
        return Promise.resolve('did:key:zTestReceiver123');
      }
      if (cmd === 'process_and_attach_signature') {
        attachCallCount += 1;
        receivedArgs = args;
        return Promise.resolve('inst-1');
      }
      return Promise.resolve(undefined);
    });

    render(
      <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
    );

    fireEvent.click(await screen.findByTestId('receive-tab-import'));
    const selectButton = screen.getByRole('button', { name: /Select File/i });
    fireEvent.click(selectButton);

    await waitFor(() => {
      expect(attachCallCount).toBe(1);
    });
    expect(receivedArgs?.containerBytes).toEqual(Array.from(containerBytes));
    expect(receivedArgs?.standardTomlContent).toBeUndefined();
  });

  it('APP-UX-09 P3 Simple Mode: renders 2 compact tabs without PoS toggle or technical file guides', async () => {
    const { container } = render(
      <UiModeProvider initialMode="simple">
        <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
      </UiModeProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('receive-qr-svg')).toBeInTheDocument();
    });

    expect(screen.getByRole('tablist')).toBeInTheDocument();
    expect(screen.getByTestId('receive-tab-request')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByText('My Code')).toBeInTheDocument();
    expect(screen.queryByRole('checkbox', { name: /PoS Cashier Mode/i })).not.toBeInTheDocument();
    expect(container.textContent).not.toContain('did:key:');

    fireEvent.click(screen.getByTestId('receive-tab-import'));
    expect(screen.getByTestId('receive-tab-import')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('button', { name: /Select File/i })).toBeInTheDocument();
    expect(screen.queryByText(/\.transfer/)).not.toBeInTheDocument();
    expect(screen.queryByText(/\.ask/)).not.toBeInTheDocument();
  });

  it('calls onBack on header back click and shows error when unsupported file type is chosen', async () => {
    (open as Mock).mockResolvedValueOnce('/tmp/readme.txt');
    const { readFile } = await import('@tauri-apps/plugin-fs');
    (readFile as Mock).mockResolvedValueOnce(new TextEncoder().encode('plain text content'));

    render(
      <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
    );

    fireEvent.click(await screen.findByTestId('receive-tab-import'));
    fireEvent.click(await screen.findByRole('button', { name: /Select File/i }));
    expect(await screen.findByText('Invalid file type dropped.')).toBeInTheDocument();

    fireEvent.click(screen.getByTitle(/common\.back|Back|Zurück/i));
    expect(mockOnBack).toHaveBeenCalledTimes(1);
  });

  it('preselects first non-test currency and disables/clears amount when Any Currency is selected', async () => {
    const secondStandard: VoucherStandardInfo = {
      id: 'minuto_v1',
      displayName: 'Minuto',
      content: 'name = "Minuto"\nunit = "Minuten"\namount_decimal_places = 2',
    };
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_standards') return Promise.resolve([...mockStandards, secondStandard]);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v');
      if (cmd === 'encode_text_qr_svg') return Promise.resolve('<svg data-testid="mock-qr-svg"></svg>');
      if (cmd === 'get_user_profile') return Promise.resolve(null);
      return Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} /></UiModeProvider>);

    const select = await screen.findByTestId('payment-request-standard-select') as HTMLSelectElement;
    const amountInput = screen.getByTestId('payment-request-amount-input') as HTMLInputElement;

    // Preselected first non-test standard (freetaler_v1) -> amount enabled
    await waitFor(() => {
      expect(select.value).toBe('freetaler_v1');
    });
    expect(amountInput).not.toBeDisabled();
    fireEvent.change(amountInput, { target: { value: '25' } });
    expect(amountInput.value).toBe('25');
    expect(screen.getByText(/amount=25/)).toBeInTheDocument();

    // Switch to "Any Currency" -> amount disabled, cleared, and omitted from URI/text
    fireEvent.change(select, { target: { value: '' } });
    expect(amountInput).toBeDisabled();
    expect(amountInput.value).toBe('');
    expect(screen.queryByText(/amount=25/)).not.toBeInTheDocument();
  });

  it('auto-switches directly to import tab when droppedFile is provided', async () => {
    render(
      <UiModeProvider initialMode="simple">
        <ReceiveView
          onBack={mockOnBack}
          onReceiveSuccess={mockOnReceiveSuccess}
          droppedFile={{ name: 'payment.transfer', bytes: [1, 2, 3] }}
        />
      </UiModeProvider>,
    );

    expect(await screen.findByTestId('receive-tab-import')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByText('File Detected')).toBeInTheDocument();
    expect(screen.getByText('payment.transfer')).toBeInTheDocument();
  });

  it('preserves entered payment request amount across tab switches without unmounting state', async () => {
    render(
      <UiModeProvider initialMode="simple">
        <ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />
      </UiModeProvider>,
    );

    const amountInput = (await screen.findByTestId('payment-request-amount-input')) as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '42' } });
    expect(amountInput.value).toBe('42');

    fireEvent.click(screen.getByTestId('receive-tab-import'));
    expect(screen.getByTestId('receive-tab-import')).toHaveAttribute('aria-selected', 'true');

    fireEvent.click(screen.getByTestId('receive-tab-request'));
    expect((screen.getByTestId('payment-request-amount-input') as HTMLInputElement).value).toBe('42');
  });

  it('does not open symmetric bundle password prompt when recovery package fails with decrypt error', async () => {
    (open as Mock).mockResolvedValueOnce('/path/to/guardian_assign.hmcrec');
    const { readFile } = await import('@tauri-apps/plugin-fs');
    const recBytes = new TextEncoder().encode(
      JSON.stringify({ c: 'GuardianShare', ciphertext: 'opaque-asymmetric' }),
    );
    (readFile as Mock).mockResolvedValueOnce(recBytes);

    let importRecoveryCalls = 0;
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_standards') return Promise.resolve(mockStandards);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'import_recovery_package') {
        importRecoveryCalls += 1;
        return Promise.reject(new Error('SymmetricEncryption(DecryptionFailed): decrypt failed'));
      }
      return Promise.resolve(undefined);
    });

    render(<ReceiveView onBack={mockOnBack} onReceiveSuccess={mockOnReceiveSuccess} />);
    fireEvent.click(await screen.findByTestId('receive-tab-import'));
    fireEvent.click(screen.getByRole('button', { name: /Select File/i }));

    await waitFor(() => {
      expect(importRecoveryCalls).toBe(1);
    });

    expect(
      await screen.findByText(/SymmetricEncryption\(DecryptionFailed\): decrypt failed/i),
    ).toBeInTheDocument();
    expect(screen.queryByPlaceholderText('Enter access password if required')).not.toBeInTheDocument();
    expect(screen.queryByText('transfer.wotImport.title')).not.toBeInTheDocument();
  });
});
